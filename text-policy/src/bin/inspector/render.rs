use std::borrow::Cow;
use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Write};

use text_policy::{
    Counts, Kind, Length, OutputContext, Profile, ProfileResult, Refusal, Resource, Scan,
    SourceText, Unit, Utf8, Verdict, escape,
};

use super::{Args, Check, Detail, Status, Target, hn, names, repaired_warning, terminal};

pub(super) struct Output {
    bytes: Vec<u8>,
    cap: usize,
    exhausted: bool,
}

impl Output {
    pub(super) fn new(cap: usize) -> Self {
        Self {
            bytes: Vec::new(),
            cap,
            exhausted: false,
        }
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(super) fn render(
        &mut self,
        args: &Args,
        id: &str,
        status: Status,
        decision: Option<Decision<'_>>,
        findings_unavailable: bool,
        render: impl Fn(&mut Fields<'_>) -> io::Result<()>,
    ) -> Result<(), (u8, String)> {
        let render_fields = |out: &mut Self, compact| {
            let mut fields = Fields { out, compact };
            render(&mut fields)?;
            fields.retain(|out, compact| {
                if !findings_unavailable {
                    Ok(())
                } else if args.json {
                    write!(out, ",\"findings_complete\":false")
                } else if compact {
                    write!(out, " (findings incomplete)")
                } else {
                    writeln!(
                        out,
                        "  Remaining findings unavailable within the processing budgets."
                    )
                }
            })
        };
        let verdict = |out: &mut Self, compact| {
            if args.json {
                json_start(out, id, status)
            } else if compact {
                headline_verdict(out, id, status)
            } else {
                headline(out, id, status)
            }
        };
        let write_decision = |out: &mut Self, decision: Decision<'_>, field_only| {
            if args.json {
                decision.json(out)
            } else {
                decision.human(out, field_only)
            }
        };
        let end: &[u8] = if args.json { b"}\n" } else { b"\n" };
        let written = (|| {
            verdict(self, false)?;
            if let Some(decision) = decision {
                write_decision(self, decision, false)?;
            }
            render_fields(self, false)?;
            self.write_all(if args.json { end } else { b"" })
        })();
        if !self.exhausted {
            return written.map_err(super::output_error);
        }

        self.bytes.clear();
        self.exhausted = false;
        if let Some(cap) = self.cap.checked_sub(end.len()) {
            let full_cap = std::mem::replace(&mut self.cap, cap);
            let compact = (|| {
                if !self.try_field(0, |out| verdict(out, true))? {
                    return Ok(false);
                }
                if let Some(decision) = decision.map(Decision::abbreviated) {
                    for (decision, field_only) in [
                        (Some(decision), false),
                        (decision.field_only(), true),
                        (decision.without_location(), false),
                    ] {
                        if let Some(decision) = decision
                            && self.try_field(0, |out| write_decision(out, decision, field_only))?
                        {
                            break;
                        }
                    }
                }
                render_fields(self, true)?;
                Ok(true)
            })();
            self.cap = full_cap;
            if compact.map_err(super::output_error)? {
                return self.write_all(end).map_err(super::output_error);
            }
        }
        let mut stderr = io::stderr().lock();
        headline(&mut stderr, id, status)
            .and_then(|()| writeln!(stderr, " (report exceeds output byte budget)"))
            .map_err(super::output_error)
    }

    fn try_field(
        &mut self,
        reserve: usize,
        write: impl FnOnce(&mut Self) -> io::Result<()>,
    ) -> io::Result<bool> {
        let start = self.bytes.len();
        let written = write(self);
        if self.exhausted || (written.is_ok() && reserve > self.cap - self.bytes.len()) {
            self.bytes.truncate(start);
            self.exhausted = false;
            return Ok(false);
        }
        written.map(|()| true)
    }
}

pub(super) struct Fields<'a> {
    out: &'a mut Output,
    compact: bool,
}

impl Fields<'_> {
    fn full(&mut self, write: impl FnOnce(&mut Output) -> io::Result<()>) -> io::Result<()> {
        if self.compact {
            Ok(())
        } else {
            write(self.out)
        }
    }

    fn retain(
        &mut self,
        write: impl FnOnce(&mut Output, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.compact {
            self.out.try_field(0, |out| write(out, true)).map(|_| ())
        } else {
            write(self.out, false)
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Decision<'a> {
    Reason(Reason<'a>, Option<(SourceText, &'a [super::Span])>),
    Difference(usize),
}

#[derive(Clone, Copy)]
pub(super) enum Reason<'a> {
    Rule(&'a str),
    TargetCharacter(&'a str, Kind),
    Refusal(&'a Refusal),
}

impl fmt::Display for Reason<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rule(id) => out.write_str(id),
            Self::TargetCharacter(id, kind) => {
                out.write_str(id)?;
                if let Some(scalar) = kind.scalar() {
                    write!(
                        out,
                        " matched {} (U+{:04X})",
                        names::name(scalar),
                        u32::from(scalar)
                    )?;
                }
                Ok(())
            }
            Self::Refusal(reason) => reason.fmt_with_scalar_names(out, names::opt_name),
        }
    }
}

impl<'a> Decision<'a> {
    pub(super) fn malformed(span: &'a super::Span) -> Self {
        Self::Reason(
            Reason::Rule("malformed_utf8"),
            Some((SourceText::Input, std::slice::from_ref(span))),
        )
    }

    pub(super) fn profile(result: &'a ProfileResult<'_>) -> Option<Self> {
        match &result.verdict {
            Verdict::Refuse(reason) => Some(Self::Reason(
                Reason::Refusal(reason),
                refusal_location(result, reason),
            )),
            Verdict::InvalidUtf8 => result.refusal_source.as_ref().map(Self::malformed),
            _ => None,
        }
    }

    pub(super) fn target(check: &'a Check) -> Option<Self> {
        let (rule, span, character) = check.deciding.as_ref()?;
        Some(Self::Reason(
            character.map_or(Reason::Rule(rule), |kind| {
                Reason::TargetCharacter(rule, kind)
            }),
            Some((SourceText::Input, span.as_slice())),
        ))
    }

    fn abbreviated(self) -> Self {
        match self {
            Self::Reason(
                Reason::Refusal(Refusal::Rule { rule, .. } | Refusal::RepairConflict { rule, .. }),
                location,
            ) => Self::Reason(Reason::Rule(rule.id()), location),
            Self::Reason(Reason::TargetCharacter(rule, _), location) => {
                Self::Reason(Reason::Rule(rule), location)
            }
            Self::Reason(
                Reason::Refusal(Refusal::DestinationText {
                    reason: rule,
                    scalar: Some(_),
                    ..
                }),
                location,
            ) => Self::Reason(Reason::Rule(rule), location),
            _ => self,
        }
    }

    fn field_only(self) -> Option<Self> {
        match self {
            Self::Reason(reason, Some((text, _))) => Some(Self::Reason(reason, Some((text, &[])))),
            _ => None,
        }
    }

    fn without_location(self) -> Option<Self> {
        match self {
            Self::Reason(reason, Some(_)) => Some(Self::Reason(reason, None)),
            _ => None,
        }
    }

    fn json(self, out: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Difference(offset) => write!(out, ",\"first_difference\":{offset}"),
            Self::Reason(reason, location) => {
                write!(out, ",\"reason\":")?;
                json_string(out, &reason.to_string())?;
                if let Some((text, spans)) = location {
                    json_refusal_location(out, text, spans)?;
                }
                Ok(())
            }
        }
    }

    fn human(self, out: &mut impl Write, compact: bool) -> io::Result<()> {
        match self {
            Self::Difference(offset) => write!(out, " at byte {offset}"),
            Self::Reason(reason, location) => {
                write!(out, " ({reason}")?;
                if let Some((text, spans)) = location {
                    if compact && spans.is_empty() {
                        write!(out, " in {text}")?;
                    } else {
                        human_location(out, text, spans)?;
                    }
                }
                write!(out, ")")
            }
        }
    }
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.cap.saturating_sub(self.bytes.len()) {
            self.exhausted = true;
            return Err(io::Error::other("output byte budget exhausted"));
        }
        self.bytes
            .try_reserve(bytes.len())
            .map_err(io::Error::other)?;
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn status_id(status: Status) -> &'static str {
    match status {
        Status::Clear => "pass",
        Status::Invalid => "invalid_utf8",
        Status::Refused => "refused",
        Status::Attention => "attention",
        Status::Unknown => "unknown",
        Status::Different => "different",
        Status::Incomplete(_) => "incomplete",
    }
}

fn limit_id(limit: Resource) -> &'static str {
    match limit {
        Resource::InputBytes => "input_bytes",
        Resource::Work => "work",
        Resource::OutputBytes => "output_bytes",
        _ => "unknown",
    }
}

fn headline(out: &mut impl Write, id: &str, status: Status) -> io::Result<()> {
    write!(out, "{id}: ")?;
    headline_verdict(out, id, status)
}

fn headline_verdict(out: &mut impl Write, id: &str, status: Status) -> io::Result<()> {
    match status {
        Status::Clear if id == "inspect" => write!(out, "valid UTF-8"),
        Status::Clear if id == "compare" => write!(out, "identical bytes"),
        Status::Clear => write!(out, "pass"),
        Status::Invalid => write!(out, "malformed UTF-8"),
        Status::Refused => write!(out, "refused"),
        Status::Attention => write!(out, "attention needed"),
        Status::Unknown => write!(out, "destination behavior uncertain"),
        Status::Different => write!(out, "bytes differ"),
        Status::Incomplete(limit) => write!(out, "incomplete ({limit} budget exhausted)"),
    }
}

fn human_counts(out: &mut impl Write, counts: Counts) -> io::Result<()> {
    write!(
        out,
        " | {} byte{}, {} scalar{}, {} UTF-16 unit{}, {} grapheme cluster{}",
        counts.bytes,
        plural(counts.bytes),
        counts.scalars,
        plural(counts.scalars),
        counts.utf16_units,
        plural(counts.utf16_units),
        counts.graphemes,
        plural(counts.graphemes)
    )
}

pub(super) fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn json_counts(out: &mut impl Write, counts: Option<Counts>) -> io::Result<()> {
    if let Some(counts) = counts {
        write!(
            out,
            "{{\"bytes\":{},\"scalars\":{},\"utf16_units\":{},\"graphemes\":{}}}",
            counts.bytes, counts.scalars, counts.utf16_units, counts.graphemes
        )
    } else {
        write!(out, "null")
    }
}

fn json_string(out: &mut impl Write, value: &str) -> io::Result<()> {
    write!(out, "\"")?;
    for c in value.chars() {
        match c {
            '"' | '\\' => write!(out, "\\{c}")?,
            ' '..='~' => write!(out, "{c}")?,
            _ => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{unit:04X}")?;
                }
            }
        }
    }
    write!(out, "\"")
}

fn json_escaped(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    struct Quoted<W>(W);
    impl<W: Write> Write for Quoted<W> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            for &b in bytes {
                if matches!(b, b'"' | b'\\') {
                    self.0.write_all(b"\\")?;
                }
                self.0.write_all(&[b])?;
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
    write!(out, "\"")?;
    write!(Quoted(&mut *out), "{}", escape(bytes))?;
    write!(out, "\"")
}

fn json_start(out: &mut impl Write, operation: &str, status: Status) -> io::Result<()> {
    write!(out, "{{\"schema_version\":4,\"operation\":")?;
    json_string(out, operation)?;
    write!(out, ",\"status\":\"{}\"", status_id(status))?;
    if let Status::Incomplete(limit) = status {
        write!(out, ",\"limit\":\"{}\"", limit_id(limit))?;
    }
    Ok(())
}

fn show_complete_source(args: &Args, status: Status) -> bool {
    args.detail && !matches!(status, Status::Incomplete(_))
}

struct DetailWork {
    remaining: usize,
    unavailable: bool,
}

impl DetailWork {
    fn new(remaining: usize) -> Self {
        Self {
            remaining,
            unavailable: false,
        }
    }

    fn charge(&mut self, bytes: usize) -> bool {
        if let Some(remaining) = self.remaining.checked_sub(bytes) {
            self.remaining = remaining;
            true
        } else {
            self.unavailable = true;
            false
        }
    }

    fn source<'a>(&mut self, source: Option<&'a [u8]>) -> Option<&'a [u8]> {
        match source {
            Some(bytes) => self.charge(bytes.len()).then_some(bytes),
            None => {
                self.unavailable = true;
                None
            }
        }
    }

    fn finish(&self, fields: &mut Fields<'_>, json: bool) -> io::Result<()> {
        if !self.unavailable {
            return Ok(());
        }
        fields.retain(|out, compact| {
            if json {
                write!(out, ",\"detail_unavailable\":true")
            } else if compact {
                write!(out, " (text detail unavailable)")
            } else {
                writeln!(
                    out,
                    "  Some text detail is unavailable within the processing budgets."
                )
            }
        })
    }
}

fn length_name(length: text_policy::Length) -> &'static str {
    match length {
        Length::Unit(Unit::Bytes) => "UTF-8 byte limit",
        Length::Unit(Unit::Scalars) => "Unicode scalar limit",
        Length::Unit(Unit::Utf16Units) => "UTF-16 unit limit",
        Length::Unit(Unit::Graphemes) => "Grapheme cluster limit",
        Length::XWeighted => "Weighted character limit",
        Length::MastodonWeighted => "Mastodon weighted grapheme limit",
        Length::TelegramText => "Telegram cleaned scalar limit",
        Length::YouTubeTags => "YouTube tag list character limit",
        _ => "Length limit",
    }
}

fn json_text(out: &mut impl Write, text: SourceText) -> io::Result<()> {
    match text {
        SourceText::Input => write!(out, ",\"text\":\"input\""),
        SourceText::MastodonWarning => write!(out, ",\"text\":\"mastodon_warning\""),
        SourceText::YouTubeTag(index) => {
            write!(out, ",\"text\":\"youtube_tag\",\"tag_index\":{index}")
        }
        _ => Err(io::Error::other("unknown source text")),
    }
}

fn field_bytes(out: &mut impl Write, text: SourceText) -> io::Result<()> {
    if text != SourceText::Input {
        write!(out, "{text} ")?;
    }
    write!(out, "bytes")
}

fn refusal_location<'a>(
    result: &'a ProfileResult<'_>,
    reason: &'a Refusal,
) -> Option<(SourceText, &'a [super::Span])> {
    match reason {
        Refusal::Rule { text, .. } | Refusal::DestinationText { text, .. } => {
            Some((*text, result.refusal_source.as_slice()))
        }
        Refusal::RepairConflict { text, .. } => Some((*text, &result.repair_conflict_sources)),
        Refusal::InvalidXCharacter { .. } => {
            Some((SourceText::Input, result.refusal_source.as_slice()))
        }
        Refusal::BlueskyFacet { range, .. } => Some((
            SourceText::Input,
            if range.start < range.end && range.end <= result.scan.scanned.end {
                std::slice::from_ref(range)
            } else {
                &[]
            },
        )),
        Refusal::EmptyXPost
        | Refusal::DestinationMinimum { .. }
        | Refusal::MinLimitNotMet { .. } => Some((SourceText::Input, &[])),
        _ => None,
    }
}

fn human_location(out: &mut impl Write, text: SourceText, spans: &[super::Span]) -> io::Result<()> {
    if spans.is_empty() {
        return write!(out, " in {text} (source location unavailable)");
    }
    write!(out, " at {text} bytes ")?;
    for (i, span) in spans.iter().enumerate() {
        if i != 0 {
            write!(out, ", ")?;
        }
        write!(out, "{}..{}", span.start, span.end)?;
    }
    Ok(())
}

fn json_refusal_location(
    out: &mut impl Write,
    text: SourceText,
    spans: &[super::Span],
) -> io::Result<()> {
    write!(out, ",\"refusal_location\":{{\"spans\":")?;
    if spans.is_empty() {
        write!(out, "null")?;
    } else {
        write!(out, "[")?;
        for (i, span) in spans.iter().enumerate() {
            comma(out, i)?;
            write!(out, "[{},{}]", span.start, span.end)?;
        }
        write!(out, "]")?;
    }
    json_text(out, text)?;
    write!(out, "}}")
}

fn json_profile(out: &mut impl Write, result: &ProfileResult<'_>) -> io::Result<()> {
    if let Some(preset) = result.preset {
        write!(out, ",\"preset\":")?;
        json_string(out, preset.id)?;
        write!(out, ",\"destination_assurance\":")?;
        json_string(out, preset.destination_assurance.id())?;
    }
    if let Some((length, count)) = result.destination_length {
        write!(
            out,
            ",\"destination_length\":{{\"unit\":\"{}\",\"count\":{count}",
            length.id()
        )?;
        write!(out, "}}")?;
    }
    write!(out, ",\"output_counts\":")?;
    json_counts(out, result.counts)?;
    write!(out, ",\"repairs\":[")?;
    for (i, repair) in result.repairs.iter().enumerate() {
        comma(out, i)?;
        write!(
            out,
            "{{\"id\":\"{}\",\"source\":[{},{}]",
            repair.rule.id(),
            repair.source.start,
            repair.source.end
        )?;
        json_text(out, repair.text)?;
        write!(out, "}}")?;
    }
    write!(out, "]")
}

fn report_limits(
    fields: &mut Fields<'_>,
    json: bool,
    result: &ProfileResult<'_>,
) -> io::Result<()> {
    if let Some((length, max)) = result.unavailable_limit_count() {
        fields.retain(|out, compact| {
            if json {
                write!(
                    out,
                    ",\"unavailable_limit_count\":{{\"unit\":\"{}\",\"max\":{max}}}",
                    length.id()
                )
            } else if compact {
                write!(
                    out,
                    " ({} of {max}, final count and fitting prefix unavailable)",
                    length_name(length)
                )
            } else {
                writeln!(
                    out,
                    "  {} of {max} exceeded. Final count and fitting prefix unavailable within the work budget.",
                    length_name(length),
                )
            }
        })?;
    }
    let limits = |compact: bool| {
        result
            .exceeded_limits
            .iter()
            .filter(move |limit| !compact || result.fitting_boundary_unavailable(limit))
    };
    if json {
        return fields.retain(|out, compact| {
            let start = out.bytes.len();
            write!(out, ",\"exceeded_limits\":[")?;
            let mut count = 0;
            for limit in limits(compact) {
                let entry = |out: &mut Output| {
                    comma(out, count)?;
                    json_limit(out, result, limit)
                };
                if compact {
                    count += usize::from(out.try_field(1, entry)?);
                } else {
                    entry(out)?;
                    count += 1;
                }
            }
            if compact && count == 0 {
                out.bytes.truncate(start);
                Ok(())
            } else {
                write!(out, "]")
            }
        });
    }
    for limit in limits(fields.compact) {
        fields.retain(|out, compact| {
            let name = length_name(limit.length);
            let max = limit.max;
            if compact {
                return write!(out, " ({name} of {max}, fitting prefix unavailable)");
            }
            human_limit(out, result, limit)
        })?;
    }
    Ok(())
}

fn json_limit(
    out: &mut impl Write,
    result: &ProfileResult<'_>,
    limit: &text_policy::LimitExceeded,
) -> io::Result<()> {
    write!(
        out,
        "{{\"unit\":\"{}\",\"max\":{},\"over_by\":{},\"last_boundary\":",
        limit.length.id(),
        limit.max,
        limit.over_by
    )?;
    if let Some(end) = result.fitting_boundary(limit) {
        write!(out, "{end}")?;
    } else {
        write!(out, "null")?;
    }
    if let Some(tags) = result.fitting_tags(limit) {
        write!(out, ",\"fitting_tags\":{tags}")?;
    }
    if result.fitting_boundary_unavailable(limit) {
        write!(out, ",\"fitting_boundary_unavailable\":true")?;
    }
    write!(out, "}}")
}

fn human_limit(
    out: &mut impl Write,
    result: &ProfileResult<'_>,
    limit: &text_policy::LimitExceeded,
) -> io::Result<()> {
    write!(
        out,
        "  {} of {} exceeded by {}.",
        length_name(limit.length),
        limit.max,
        limit.over_by
    )?;
    if let Some(end) = result.fitting_boundary(limit) {
        if let Some(tags) = result.fitting_tags(limit) {
            let unit = if tags == 1 { "tag" } else { "tags" };
            writeln!(
                out,
                " A fitting prefix contains {tags} {unit} and ends at candidate byte offset {end}."
            )
        } else {
            writeln!(
                out,
                " A fitting prefix ends at candidate byte offset {end}."
            )
        }
    } else if result.fitting_boundary_unavailable(limit) {
        let reason = if result.refused_candidate.is_none() {
            "because no candidate text was returned"
        } else {
            "within the work budget"
        };
        writeln!(out, " Fitting prefix unavailable {reason}.")
    } else {
        writeln!(
            out,
            " No fitting prefix found before the limit was exceeded."
        )
    }
}

pub(super) fn scan(
    out: &mut Output,
    args: &Args,
    id: &str,
    file: &OsStr,
    input: &[u8],
    scan: &Scan,
    status: Status,
    profile: Option<(&Profile, &ProfileResult<'_>)>,
    warning: Option<&[u8]>,
    remaining: usize,
    decision: Option<Decision<'_>>,
    findings_unavailable: bool,
) -> Result<(), (u8, String)> {
    let result = profile.map(|(_, result)| result);
    let mut detail = DetailWork::new(remaining);
    let complete_detail = show_complete_source(args, status);
    let source = if args.detail {
        let partial = scan.scanned.end < input.len();
        detail.unavailable = partial;
        let examined =
            result.is_none_or(|result| partial || result.source_examined(SourceText::Input));
        let available = examined && (complete_detail || !args.json);
        detail.source(
            input
                .get(scan.scanned.clone())
                .filter(|bytes| available && !(partial && bytes.is_empty())),
        )
    } else {
        None
    };
    let warning = warning.filter(|_| args.detail).and_then(|warning| {
        let examined =
            result.is_some_and(|result| result.source_examined(SourceText::MastodonWarning));
        detail.source((examined && complete_detail).then_some(warning))
    });
    let refused = result.is_some_and(|result| matches!(result.verdict, Verdict::Refuse(_)));
    let output = result.and_then(|result| {
        match result.output.as_ref().or(result.refused_candidate.as_ref()) {
            Some(Cow::Owned(output)) if complete_detail => detail.source(Some(output.as_bytes())),
            _ => None,
        }
    });
    let context = result.and_then(|result| {
        result
            .output_context
            .as_ref()
            .or(result.refused_candidate_context.as_ref())
    });
    let warning_output = repaired_warning(context)
        .filter(|_| complete_detail)
        .and_then(|warning| detail.source(Some(warning.as_bytes())));
    let tag_ranges = match context {
        Some(OutputContext::YouTubeTagRanges(ranges)) => Some(ranges.as_ref()),
        _ => None,
    };
    let human_tags = if output.is_some() && !args.json {
        let ranges = tag_ranges.unwrap_or_default();
        let shown = ranges
            .iter()
            .take_while(|range| detail.charge(range.len().max(1)))
            .count();
        ranges.get(..shown).unwrap_or_default()
    } else {
        &[]
    };
    out.render(args, id, status, decision, findings_unavailable, |fields| {
        fields.full(|out| {
            if args.json {
                let (unicode_ver, emoji_ver, cldr_ver) = bounded_unicode::Edition::latest()
                    .map_or(("none", "none", "none"), |edition| {
                        (
                            edition.unicode_version(),
                            edition.emoji_version(),
                            edition.cldr_version(),
                        )
                    });
                write!(
                    out,
                    ",\"unicode\":\"{unicode_ver}\",\"emoji\":\"{emoji_ver}\",\"cldr\":\"{cldr_ver}\",\"path\":"
                )?;
                json_escaped(out, file.as_encoded_bytes())?;
                let utf8 = match scan.utf8 {
                    Utf8::Valid => "valid",
                    Utf8::Invalid => "invalid",
                    _ => "undecided",
                };
                write!(
                    out,
                    ",\"scanned\":[0,{}],\"utf8\":\"{utf8}\",\"counts\":",
                    scan.scanned.end
                )?;
                json_counts(out, scan.counts)?;
                write!(out, ",\"rules\":[")?;
                if let Some((profile, _)) = profile {
                    for (i, (rule, action)) in profile.rules().enumerate() {
                        comma(out, i)?;
                        write!(
                            out,
                            "{{\"id\":\"{}\",\"action\":\"{}\"}}",
                            rule.id(),
                            action.id()
                        )?;
                    }
                }
                write!(out, "]")?;
                if let Some((profile, _)) = profile {
                    let mut packs = profile.packs().peekable();
                    if packs.peek().is_some() {
                        write!(out, ",\"packs\":[")?;
                        for (i, id) in packs.enumerate() {
                            comma(out, i)?;
                            json_string(out, id)?;
                        }
                        write!(out, "]")?;
                    }
                }
                write!(
                    out,
                    ",\"omitted_findings\":{},\"findings\":[",
                    scan.omitted_findings
                )?;
                for (i, finding) in scan.findings.iter().enumerate() {
                    comma(out, i)?;
                    write!(
                        out,
                        "{{\"source\":[{},{}]",
                        finding.source.start, finding.source.end,
                    )?;
                    json_text(out, finding.text)?;
                    write!(out, ",\"rule\":")?;
                    if let Some(rule) = finding.rule {
                        json_string(out, rule.id())?;
                    } else {
                        write!(out, "null")?;
                    }
                    write!(out, ",\"name\":")?;
                    if let Some(scalar) = finding.kind.scalar() {
                        json_string(out, &names::name(scalar))?;
                        write!(out, ",\"scalar\":{}", u32::from(scalar))?;
                    } else {
                        json_string(out, finding.kind.name())?;
                    }
                    if let Kind::Scalar { classes, .. } = finding.kind {
                        write!(out, ",\"classes\":[")?;
                        for (i, class) in classes.iter().enumerate() {
                            comma(out, i)?;
                            json_string(out, class.name())?;
                        }
                        write!(out, "]")?;
                    }
                    if let Kind::StyledCompatibility { tag, .. } = finding.kind {
                        write!(out, ",\"decomposition_tag\":")?;
                        json_string(out, tag.name())?;
                    }
                    if finding.kind == Kind::IdeographicSpaceContext {
                        write!(out, ",\"kind\":")?;
                        json_string(out, finding.kind.name())?;
                    }
                    write!(out, "}}")?;
                }
                write!(out, "]")?;
                if let Some(source) = source {
                    json_source(out, "source", source)?;
                }
                if let Some(warning) = warning {
                    json_source(out, "warning_source", warning)?;
                }
                if let Some(result) = result {
                    json_profile(out, result)?;
                }
                return Ok(());
            }
            human_scan_headline(out, scan, result)
        })?;
        if let Some(result) = result {
            report_limits(fields, args.json, result)?;
        }
        fields.full(|out| {
            if args.json {
                if let Some(output) = output {
                    let key = if refused {
                        "refused_candidate"
                    } else {
                        "output"
                    };
                    json_source(out, key, output)?;
                    if let Some(ranges) = tag_ranges {
                        let key = if refused {
                            "refused_candidate_tag_ranges"
                        } else {
                            "output_tag_ranges"
                        };
                        write!(out, ",\"{key}\":[")?;
                        for (i, range) in ranges.iter().enumerate() {
                            comma(out, i)?;
                            write!(out, "[{},{}]", range.start, range.end)?;
                        }
                        write!(out, "]")?;
                    }
                }
                if let Some(warning) = warning_output {
                    let key = if refused {
                        "refused_candidate_warning"
                    } else {
                        "warning_output"
                    };
                    json_source(out, key, warning)?;
                }
                return Ok(());
            }
            human_scan_details(
                out,
                args,
                file,
                scan,
                result,
                source,
                warning,
                output,
                warning_output,
                human_tags,
            )
        })?;
        detail.finish(fields, args.json)
    })
}

fn human_scan_headline(
    out: &mut impl Write,
    scan: &Scan,
    profile: Option<&ProfileResult<'_>>,
) -> io::Result<()> {
    if let Some(result) = profile
        && result.counts.is_none()
        && let Some(Cow::Owned(text)) = result.output.as_ref().or(result.refused_candidate.as_ref())
    {
        let label = if result.verdict == Verdict::Pass {
            "output"
        } else {
            "candidate"
        };
        write!(
            out,
            " | {} {label} byte{} | scalar, UTF-16 and grapheme counts unavailable",
            text.len(),
            plural(text.len())
        )?;
    } else if let Some(counts) = profile.map_or(scan.counts, |result| result.counts.or(scan.counts))
    {
        human_counts(out, counts)?;
    } else {
        write!(
            out,
            " | {} byte{} examined",
            scan.scanned.end,
            plural(scan.scanned.end)
        )?;
    }
    if let Some(result) = profile {
        if let Some((length, count)) = result.destination_length {
            let unit = match length {
                Length::XWeighted => "weighted characters",
                Length::MastodonWeighted => "weighted graphemes",
                Length::TelegramText => "scalars after Telegram cleanup",
                Length::YouTubeTags => "YouTube tag list characters",
                Length::Unit(Unit::Scalars) => "scalars after Zulip trimming",
                _ => length.id(),
            };
            write!(out, " | {count} {unit}")?;
        }
        write!(out, " | Unicode {}", result.unicode_version)?;
        if let Some(preset) = result.preset {
            write!(
                out,
                " | {} for destination checks",
                preset.destination_assurance
            )?;
        }
    }
    writeln!(out)
}

fn human_scan_details(
    out: &mut impl Write,
    args: &Args,
    file: &OsStr,
    scan: &Scan,
    profile: Option<&ProfileResult<'_>>,
    source: Option<&[u8]>,
    warning: Option<&[u8]>,
    output: Option<&[u8]>,
    warning_output: Option<&[u8]>,
    tags: &[super::Span],
) -> io::Result<()> {
    if let Some(result) = profile {
        for repair in &result.repairs {
            write!(out, "  ")?;
            field_bytes(out, repair.text)?;
            writeln!(
                out,
                " {}..{}  repaired {}",
                repair.source.start,
                repair.source.end,
                repair.rule.id()
            )?;
        }
    }
    let interesting =
        |finding: &&text_policy::Finding| !matches!(finding.kind, Kind::Scalar { scalar: ' ', .. });
    let prioritized = scan.findings.iter().find(|f| {
        f.rule.is_some() || matches!(f.kind, Kind::MalformedUtf8 | Kind::XInvalidCharacter { .. })
    });
    let primary = prioritized.or_else(|| scan.findings.iter().find(interesting));
    let selected = if args.detail {
        scan.findings.as_slice()
    } else {
        let deciding = profile.and_then(|result| match result.verdict {
            Verdict::Refuse(Refusal::Rule { rule, kind, text }) => {
                Some((rule, kind, text, result.refusal_source.as_ref()?))
            }
            _ => None,
        });
        primary
            .filter(|finding| {
                !deciding.is_some_and(|(rule, kind, text, span)| {
                    finding.rule == Some(rule)
                        && finding.kind == kind
                        && finding.text == text
                        && &finding.source == span
                })
            })
            .map_or(&[][..], std::slice::from_ref)
    };
    for finding in selected {
        write!(out, "  ")?;
        field_bytes(out, finding.text)?;
        write!(out, " {}..{}  ", finding.source.start, finding.source.end)?;
        if let Some(scalar) = finding.kind.scalar() {
            write!(out, "{} (U+{:04X}", names::name(scalar), u32::from(scalar))?;
            if let Kind::Scalar { classes, .. } = finding.kind {
                for class in classes.iter() {
                    write!(out, ", {}", class.name())?;
                }
            }
            if let Kind::StyledCompatibility { tag, .. } = finding.kind {
                write!(out, ", {}", tag.name())?;
            }
            if matches!(
                finding.kind,
                Kind::XInvalidCharacter { .. } | Kind::IdeographicSpaceContext
            ) {
                write!(out, ", {}", finding.kind.name())?;
            }
            write!(out, ")")?;
        } else {
            write!(out, "{}", finding.kind.name())?;
        }
        if let Some(rule) = finding.rule {
            write!(out, " ({})", rule.id())?;
        }
        writeln!(out)?;
    }
    omitted(out, scan.omitted_findings)?;
    if let Some(source) = source {
        writeln!(out, "  Source {}  {}", super::quote(file), escape(source))?;
    }
    if let Some(warning) = warning {
        writeln!(out, "  Content warning  {}", escape(warning))?;
    }
    let refused = profile.is_some_and(|result| matches!(result.verdict, Verdict::Refuse(_)));
    if let Some(output) = output {
        let label = if refused {
            "Refused candidate"
        } else {
            "Output"
        };
        writeln!(out, "  {label}  {}", escape(output))?;
        for (i, range) in tags.iter().enumerate() {
            let tag = output
                .get(range.clone())
                .ok_or_else(|| io::Error::other("invalid output tag range"))?;
            writeln!(out, "  {label} tag {}  \"{}\"", i + 1, escape(tag))?;
        }
    }
    if let Some(warning) = warning_output {
        let label = if refused {
            "Refused candidate content warning"
        } else {
            "Repaired content warning"
        };
        writeln!(out, "  {label}  {}", escape(warning))?;
    }
    Ok(())
}

pub(super) fn target(
    fields: &mut Fields<'_>,
    args: &Args,
    target: &Target,
    file: &OsStr,
    bytes: &[u8],
    check: &Check,
    counts: Option<Counts>,
    examined: usize,
    remaining: usize,
) -> io::Result<()> {
    let mut detail = DetailWork::new(remaining);
    let complete = examined == bytes.len();
    let source = if args.detail {
        detail.source(complete.then_some(bytes))
    } else {
        None
    };
    fields.full(|out| {
        if args.json {
            write!(out, ",\"path\":")?;
            json_escaped(out, file.as_encoded_bytes())?;
            match target {
                Target::Hn(_) => write!(
                    out,
                    ",\"rules_version\":{},\"evidence_date\":\"{}\"",
                    hn::RULES_VERSION,
                    hn::DATE
                )?,
                Target::Terminal => write!(out, ",\"rules_version\":{}", terminal::RULES_VERSION)?,
                Target::CodeBidi => {
                    let unicode_ver = bounded_unicode::Edition::latest()
                        .map_or("none", |edition| edition.unicode_version());
                    write!(out, ",\"unicode\":\"{unicode_ver}\"")?
                }
            }
            write!(out, ",\"scanned\":[0,{examined}],\"counts\":")?;
            json_counts(out, counts)?;
            write!(
                out,
                ",\"omitted_findings\":{},\"findings\":[",
                check.omitted
            )?;
            for (i, finding) in check.findings.iter().enumerate() {
                comma(out, i)?;
                write!(
                    out,
                    "{{\"rule\":\"{}\",\"stage\":\"{}\",\"source\":",
                    finding.rule,
                    finding.stage.id()
                )?;
                if let Some(span) = &finding.source {
                    write!(out, "[{},{}]", span.start, span.end)?;
                } else {
                    write!(out, "null")?;
                }
                write!(out, ",\"message\":")?;
                json_string(out, &finding.message)?;
                if let Detail::Hn {
                    basis,
                    evidence,
                    outcome,
                } = finding.detail
                {
                    write!(
                        out,
                        ",\"basis\":\"{basis}\",\"outcome\":\"{}\",\"reference\":",
                        outcome.name()
                    )?;
                    json_string(out, evidence.reference())?;
                }
                write!(out, "}}")?;
            }
            write!(out, "]")?;
            if let Some(source) = source {
                json_source(out, "source", source)?;
            }
            return Ok(());
        }
        if let Some(counts) = counts {
            human_counts(out, counts)?;
        }
        writeln!(out)?;
        let primary = check.findings.iter().find(|finding| match finding.detail {
            Detail::Hn { outcome, .. } => {
                matches!(
                    (check.status, outcome),
                    (Status::Attention, hn::Outcome::Attention)
                        | (Status::Unknown, hn::Outcome::Unknown)
                )
            }
            Detail::None => true,
        });
        let selected = if args.detail {
            &check.findings[..]
        } else {
            primary.map_or(&[][..], std::slice::from_ref)
        };
        for finding in selected {
            write!(out, "  {}", finding.stage.id())?;
            if let Some(span) = &finding.source {
                write!(out, " bytes {}..{}", span.start, span.end)?;
            }
            writeln!(out, "  {}", escape(finding.message.as_bytes()))?;
            if let Detail::Hn { evidence, .. } = finding.detail {
                writeln!(out, "  {}", evidence.reference())?;
            }
        }
        omitted(out, check.omitted)?;
        if let Some(source) = source {
            writeln!(out, "  Source {}  {}", super::quote(file), escape(source))?;
        }
        Ok(())
    })?;
    detail.finish(fields, args.json)
}

pub(super) fn compare(
    fields: &mut Fields<'_>,
    args: &Args,
    before: &OsStr,
    after: &OsStr,
    a: &[u8],
    b: &[u8],
    status: Status,
    remaining: usize,
) -> io::Result<()> {
    let mut detail = DetailWork::new(remaining);
    let show_source = if show_complete_source(args, status) {
        detail.charge(a.len().saturating_add(b.len()))
    } else {
        detail.unavailable = args.detail;
        false
    };
    fields.full(|out| {
        if args.json {
            write!(out, ",\"before\":")?;
            json_escaped(out, before.as_encoded_bytes())?;
            write!(out, ",\"after\":")?;
            json_escaped(out, after.as_encoded_bytes())?;
            if show_source {
                json_source(out, "before_source", a)?;
                json_source(out, "after_source", b)?;
            }
        } else {
            writeln!(out)?;
            if show_source {
                writeln!(out, "  Before {}  {}", super::quote(before), escape(a))?;
                writeln!(out, "  After  {}  {}", super::quote(after), escape(b))?;
            }
        }
        Ok(())
    })?;
    detail.finish(fields, args.json)
}

fn json_source(out: &mut impl Write, key: &str, bytes: &[u8]) -> io::Result<()> {
    write!(out, ",\"{key}\":")?;
    json_escaped(out, bytes)
}

fn comma(out: &mut impl Write, i: usize) -> io::Result<()> {
    if i > 0 { write!(out, ",") } else { Ok(()) }
}

fn omitted(out: &mut impl Write, count: usize) -> io::Result<()> {
    if count > 0 {
        writeln!(
            out,
            "  {count} finding{} omitted by the findings budget",
            plural(count)
        )
    } else {
        Ok(())
    }
}
