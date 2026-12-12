use std::ffi::OsStr;
use std::io::{self, Write};

use text_policy::{
    Counts, Kind, Length, Profile, ProfileResult, Refusal, Resource, Scan, Unit, Utf8, Verdict,
    escape,
};

use super::{Args, Check, Detail, Status, Target, hn, terminal};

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
        render: impl FnOnce(&mut Self) -> io::Result<()>,
    ) -> Result<(), (u8, String)> {
        let written = render(self);
        if self.exhausted {
            return Err((3, "incomplete (output byte budget exhausted)".into()));
        }
        written.map_err(super::output_error)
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
        " | {} bytes, {} scalars, {} UTF-16 units, {} grapheme clusters",
        counts.bytes, counts.scalars, counts.utf16_units, counts.graphemes
    )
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
    write!(out, "{{\"schema_version\":2,\"operation\":")?;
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

fn length_name(length: text_policy::Length) -> &'static str {
    match length {
        Length::Unit(Unit::Bytes) => "UTF-8 byte limit",
        Length::Unit(Unit::Scalars) => "Unicode scalar limit",
        Length::Unit(Unit::Utf16Units) => "UTF-16 unit limit",
        Length::Unit(Unit::Graphemes) => "grapheme cluster limit",
        Length::XWeighted => "weighted character limit",
        Length::MastodonWeighted => "Mastodon weighted grapheme limit",
        Length::TelegramText => "Telegram cleaned scalar limit",
        Length::YouTubeTags => "YouTube tag list character limit",
        _ => "length limit",
    }
}

fn repaired_text<'a>(
    profile: &'a ProfileResult<'_>,
    args: &Args,
    status: Status,
) -> Option<&'a str> {
    if show_complete_source(args, status) && !profile.repairs.is_empty() {
        profile.output.as_deref()
    } else {
        None
    }
}

fn json_profile(out: &mut impl Write, result: &ProfileResult<'_>) -> io::Result<()> {
    if let Some(preset) = result.preset {
        write!(out, ",\"preset\":")?;
        json_string(out, preset.id)?;
        write!(out, ",\"assurance\":")?;
        json_string(out, preset.assurance.id())?;
    }
    if let Verdict::Refuse(reason) = &result.verdict {
        write!(out, ",\"reason\":")?;
        json_string(out, &reason.to_string())?;
    }
    if let Some(weighted) = result.x_weighted_length {
        write!(out, ",\"x_weighted_length\":{weighted}")?;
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
            "{{\"id\":\"{}\",\"source\":[{},{}]}}",
            repair.rule.id(),
            repair.source.start,
            repair.source.end
        )?;
    }
    write!(out, "],\"exceeded_limits\":[")?;
    for (i, limit) in result.exceeded_limits.iter().enumerate() {
        comma(out, i)?;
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
        write!(out, "}}")?;
    }
    write!(out, "]")
}

pub(super) fn scan(
    out: &mut impl Write,
    args: &Args,
    id: &str,
    file: &OsStr,
    input: &[u8],
    scan: &Scan,
    status: Status,
    profile: Option<(&Profile, &ProfileResult<'_>)>,
) -> io::Result<()> {
    if args.json {
        json_start(out, id, status)?;
        write!(
            out,
            ",\"unicode\":\"{}\",\"emoji\":\"{}\",\"cldr\":\"{}\",\"path\":",
            text_policy::UNICODE_VERSION,
            text_policy::EMOJI_VERSION,
            text_policy::CLDR_VERSION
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
        write!(
            out,
            ",\"omitted_findings\":{},\"findings\":[",
            scan.omitted_findings
        )?;
        for (i, finding) in scan.findings.iter().enumerate() {
            comma(out, i)?;
            write!(
                out,
                "{{\"source\":[{},{}],\"rule\":",
                finding.source.start, finding.source.end,
            )?;
            if let Some(rule) = finding.rule {
                json_string(out, rule.id())?;
            } else {
                write!(out, "null")?;
            }
            write!(out, ",\"name\":")?;
            json_string(out, finding.kind.name())?;
            if let Kind::Scalar { scalar, classes } = finding.kind {
                write!(out, ",\"scalar\":{},\"classes\":[", u32::from(scalar))?;
                for (i, class) in classes.iter().enumerate() {
                    comma(out, i)?;
                    json_string(out, class.name())?;
                }
                write!(out, "]")?;
            }
            if let Kind::StyledCompatibility { scalar, tag } = finding.kind {
                write!(
                    out,
                    ",\"scalar\":{},\"decomposition_tag\":",
                    u32::from(scalar)
                )?;
                json_string(out, tag.name())?;
            }
            write!(out, "}}")?;
        }
        write!(out, "]")?;
        if show_complete_source(args, status) {
            json_source(
                out,
                "source",
                input.get(scan.scanned.clone()).unwrap_or_default(),
            )?;
        }
        if let Some((_, result)) = profile {
            json_profile(out, result)?;
            if let Some(output) = repaired_text(result, args, status) {
                json_source(out, "output", output.as_bytes())?;
            }
        }
        return writeln!(out, "}}");
    }
    let profile = profile.map(|(_, result)| result);
    headline(out, id, status)?;
    if let Some(result) = profile
        && let Verdict::Refuse(reason) = &result.verdict
    {
        write!(out, " ({reason})")?;
    }
    if let Some(counts) = profile.map_or(scan.counts, |result| result.counts.or(scan.counts)) {
        human_counts(out, counts)?;
    } else {
        write!(out, " | {} bytes examined", scan.scanned.end)?;
    }
    if let Some(result) = profile {
        if let Some(count) = result.x_weighted_length {
            write!(out, " | {count} weighted characters")?;
        }
        if let Some((length, count)) = result.destination_length {
            let unit = match length {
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
            write!(out, " | {}{}", preset.assurance, args.assurance_scope())?;
        }
        writeln!(out)?;
        for limit in &result.exceeded_limits {
            write!(
                out,
                "  {} of {} exceeded by {}.",
                length_name(limit.length),
                limit.max,
                limit.over_by,
            )?;
            if let Some(end) = result.fitting_boundary(limit) {
                writeln!(out, " The fitting prefix ends at output byte offset {end}.")?;
            } else {
                writeln!(out, " No output prefix fits this limit.")?;
            }
        }
        for repair in &result.repairs {
            writeln!(
                out,
                "  bytes {}..{}  repaired {}",
                repair.source.start,
                repair.source.end,
                repair.rule.id()
            )?;
        }
    } else {
        writeln!(out)?;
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
        let deciding = profile.and_then(|result| match &result.verdict {
            Verdict::Refuse(Refusal::Rule { finding, .. }) => Some(finding),
            _ => None,
        });
        primary
            .filter(|finding| Some(*finding) != deciding)
            .map_or(&[][..], std::slice::from_ref)
    };
    for finding in selected {
        write!(
            out,
            "  bytes {}..{}  {}",
            finding.source.start,
            finding.source.end,
            finding.kind.name()
        )?;
        if let Kind::Scalar { scalar, classes } = finding.kind {
            write!(out, " (U+{:04X}", u32::from(scalar))?;
            for class in classes.iter() {
                write!(out, ", {}", class.name())?;
            }
            write!(out, ")")?;
        }
        if let Kind::StyledCompatibility { scalar, tag } = finding.kind {
            write!(out, " (U+{:04X}, {})", u32::from(scalar), tag.name())?;
        }
        if let Some(rule) = finding.rule {
            write!(out, " ({})", rule.id())?;
        }
        writeln!(out)?;
    }
    omitted(out, scan.omitted_findings)?;
    if args.detail {
        writeln!(
            out,
            "  Source {}  {}",
            super::quote(file),
            escape(input.get(scan.scanned.clone()).unwrap_or_default())
        )?;
    }
    if let Some(output) = profile.and_then(|result| repaired_text(result, args, status)) {
        writeln!(out, "  Output  {}", escape(output.as_bytes()))?;
    }
    Ok(())
}

pub(super) fn target(
    out: &mut impl Write,
    args: &Args,
    target: &Target,
    file: &OsStr,
    bytes: &[u8],
    check: &Check,
    counts: Option<Counts>,
    examined: usize,
) -> io::Result<()> {
    let source = bytes.get(..examined).unwrap_or_default();
    if args.json {
        json_start(out, target.id(), check.status)?;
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
            Target::CodeBidi => write!(out, ",\"unicode\":\"{}\"", text_policy::UNICODE_VERSION)?,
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
        if show_complete_source(args, check.status) {
            json_source(out, "source", source)?;
        }
        return writeln!(out, "}}");
    }
    headline(out, target.id(), check.status)?;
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
    if args.detail {
        writeln!(out, "  Source {}  {}", super::quote(file), escape(source))?;
    }
    Ok(())
}

pub(super) fn compare(
    out: &mut impl Write,
    args: &Args,
    before: &OsStr,
    after: &OsStr,
    a: &[u8],
    b: &[u8],
    status: Status,
    difference: Option<usize>,
) -> io::Result<()> {
    if args.json {
        json_start(out, "compare", status)?;
        write!(out, ",\"before\":")?;
        json_escaped(out, before.as_encoded_bytes())?;
        write!(out, ",\"after\":")?;
        json_escaped(out, after.as_encoded_bytes())?;
        if let Some(offset) = difference {
            write!(out, ",\"first_difference\":{offset}")?;
        }
        if show_complete_source(args, status) {
            json_source(out, "before_source", a)?;
            json_source(out, "after_source", b)?;
        }
        writeln!(out, "}}")
    } else {
        headline(out, "compare", status)?;
        if let Some(offset) = difference {
            write!(out, " at byte {offset}")?;
        }
        writeln!(out)?;
        if show_complete_source(args, status) {
            writeln!(out, "  Before {}  {}", super::quote(before), escape(a))?;
            writeln!(out, "  After  {}  {}", super::quote(after), escape(b))?;
        }
        Ok(())
    }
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
        writeln!(out, "  {count} findings omitted by the findings budget")
    } else {
        Ok(())
    }
}
