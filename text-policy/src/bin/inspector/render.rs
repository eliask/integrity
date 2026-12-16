use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Write};

use bounded_unicode::anatomy::DecodeFailure;
use text_policy::{
    Affinity, Attribution, BomMode, Counts, DecidingRefusal, DecidingTarget, Edition,
    EncodingFailure, Evaluation, Exhaustion, FindingKind, FitBoundary, LimitBounds, LimitReport,
    MeasureReport, Offset, OffsetUnit, Outcome, Policy, PolicyFinding, PolicyMatcher, RefusalClass,
    RefusalReason, RepairConflictCause, RepairImpact, RepairRecord, SectionState, SourceEncoding,
    SourceId, SourceInfo, SourceStage, Span, TextObservation, Unit, escape,
};

use super::{Args, Check, RawDiagnostics, RawObservation, Status, Target, names};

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

    pub(super) fn truncate(&mut self, len: usize) {
        self.bytes.truncate(len);
    }

    pub(super) fn render_doc(
        &mut self,
        args: &Args,
        id: &str,
        status: Status,
        decision: Option<Decision<'_>>,
        findings_incomplete: bool,
        render_body: impl Fn(&mut Fields<'_>) -> io::Result<()>,
    ) -> Result<(), (u8, String)> {
        let render_fields = |out: &mut Self, compact| {
            let mut fields = Fields { out, compact };
            render_body(&mut fields)?;
            fields.retain(|out, compact| {
                if !findings_incomplete {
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
        let write_decision = |out: &mut Self, decision: Decision<'_>, omit_loc| {
            if args.json {
                decision.json(out, omit_loc)
            } else {
                decision.human(out, omit_loc)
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
                    for (decision, omit_loc) in [(Some(decision), false), (Some(decision), true)] {
                        if let Some(decision) = decision
                            && self.try_field(0, |out| write_decision(out, decision, omit_loc))?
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

    pub(super) fn try_field(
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

pub(super) struct Fields<'a> {
    out: &'a mut Output,
    compact: bool,
}

impl Fields<'_> {
    pub(super) fn full(
        &mut self,
        write: impl FnOnce(&mut Output) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.compact {
            Ok(())
        } else {
            write(self.out)
        }
    }

    pub(super) fn retain(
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
    Core {
        reason: &'a RefusalReason,
        edition: Edition,
        deciding: &'a DecidingRefusal,
        attribution: &'a Attribution,
        abbreviated: bool,
    },
    Encoding {
        failure: &'a EncodingFailure,
    },
    AnatomyFailure {
        failure: &'a DecodeFailure,
    },
    Terminal {
        rule: &'a str,
        span: Option<&'a super::ByteSpan>,
    },
    Difference(usize),
}

impl<'a> Decision<'a> {
    fn abbreviated(self) -> Self {
        match self {
            Self::Core {
                reason,
                edition,
                deciding,
                attribution,
                ..
            } => Self::Core {
                reason,
                edition,
                deciding,
                attribution,
                abbreviated: true,
            },
            other => other,
        }
    }

    fn json(self, out: &mut impl Write, omit_loc: bool) -> io::Result<()> {
        match self {
            Self::Difference(offset) => write!(out, ",\"first_difference\":{offset}"),
            Self::Encoding { failure } => {
                write!(out, ",\"reason\":")?;
                json_string(out, &failure.to_string())?;
                if !omit_loc {
                    let attr = Attribution::Exact(failure.span());
                    write!(out, ",\"attribution\":")?;
                    json_attribution(out, &attr)?;
                }
                Ok(())
            }
            Self::AnatomyFailure { failure } => {
                write!(out, ",\"reason\":")?;
                json_string(out, &failure.to_string())?;
                if !omit_loc
                    && let Some(s) = Span::new(
                        SourceId::new(1),
                        Offset::try_from(failure.start).unwrap_or(Offset::MAX),
                        Offset::try_from(failure.end).unwrap_or(Offset::MAX),
                    )
                {
                    let attr = Attribution::Exact(s);
                    write!(out, ",\"attribution\":")?;
                    json_attribution(out, &attr)?;
                }
                Ok(())
            }
            Self::Terminal { rule, span } => {
                write!(out, ",\"reason\":")?;
                json_string(out, rule)?;
                if !omit_loc
                    && let Some(span) = span
                    && let Some(s) = Span::new(
                        SourceId::new(1),
                        Offset::try_from(span.start).unwrap_or(Offset::MAX),
                        Offset::try_from(span.end).unwrap_or(Offset::MAX),
                    )
                {
                    let attr = Attribution::Exact(s);
                    write!(out, ",\"attribution\":")?;
                    json_attribution(out, &attr)?;
                }
                Ok(())
            }
            Self::Core {
                reason,
                edition,
                deciding,
                attribution,
                abbreviated,
            } => {
                write!(out, ",\"reason\":")?;
                if abbreviated {
                    json_string(out, &short_reason(reason, edition))?;
                } else {
                    json_string(out, &ReasonFmt(reason, edition).to_string())?;
                }
                write!(out, ",\"deciding_refusal\":")?;
                json_deciding_refusal(out, deciding)?;
                if !omit_loc {
                    write!(out, ",\"attribution\":")?;
                    json_attribution(out, attribution)?;
                }
                Ok(())
            }
        }
    }

    fn human(self, out: &mut impl Write, omit_loc: bool) -> io::Result<()> {
        match self {
            Self::Difference(offset) => write!(out, " at byte {offset}"),
            Self::Encoding { failure } => {
                write!(out, " ({}", failure.kind())?;
                if !omit_loc {
                    write!(
                        out,
                        " at source bytes {}..{}",
                        failure.span().start(),
                        failure.span().end()
                    )?;
                }
                write!(out, ")")
            }
            Self::AnatomyFailure { failure } => {
                write!(out, " ({}", failure.reason)?;
                if !omit_loc {
                    write!(out, " at source bytes {}..{}", failure.start, failure.end)?;
                }
                write!(out, ")")
            }
            Self::Terminal { rule, span } => {
                write!(out, " ({rule}")?;
                if !omit_loc && let Some(span) = span {
                    write!(out, " at source bytes {}..{}", span.start, span.end)?;
                }
                write!(out, ")")
            }
            Self::Core {
                reason,
                edition,
                attribution,
                abbreviated,
                ..
            } => {
                if abbreviated {
                    write!(out, " ({}", short_reason(reason, edition))?;
                } else {
                    write!(out, " ({}", ReasonFmt(reason, edition))?;
                }
                if !omit_loc {
                    human_attribution(out, attribution)?;
                }
                write!(out, ")")
            }
        }
    }
}

pub(super) struct ReasonFmt<'a>(pub(super) &'a RefusalReason, pub(super) Edition);

impl fmt::Display for ReasonFmt<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            RefusalReason::Rule { matcher, kind } => {
                let name = match matcher {
                    PolicyMatcher::Rule(id) => id.as_str(),
                    PolicyMatcher::Repertoire => "repertoire@1",
                    _ => "unknown",
                };
                write!(out, "{name} matched ")?;
                if *kind == FindingKind::TagPayload {
                    let is_invisibles = matches!(
                        matcher,
                        PolicyMatcher::Rule(id) if id.as_str() == "invisibles@1"
                    );
                    return out.write_str(if is_invisibles {
                        "tag payload outside a valid flag that covers the whole grapheme cluster"
                    } else {
                        "tag payload outside a flag or legacy language tag"
                    });
                }
                if let Some(scalar) = kind.scalar() {
                    let tag = match kind {
                        FindingKind::StyledCompatibility { tag, .. } => Some(*tag),
                        _ => None,
                    };
                    let cp = u32::from(scalar);
                    match (names::opt_name(self.1, scalar), tag) {
                        (Some(sname), Some(tag)) => {
                            write!(out, "{sname} (U+{cp:04X}, {})", tag.name())?
                        }
                        (Some(sname), None) => write!(out, "{sname} (U+{cp:04X})")?,
                        (None, Some(tag)) => write!(out, "U+{cp:04X} ({})", tag.name())?,
                        (None, None) => write!(out, "U+{cp:04X}")?,
                    }
                } else {
                    out.write_str(&kind.label(self.1))?;
                }
                match kind {
                    FindingKind::OutsideRepertoire { .. } => {
                        out.write_str(" outside the selected repertoire")?;
                    }
                    FindingKind::IdeographicSpaceContext => {
                        out.write_str(" without an adjacent CJK letter or listed CJK punctuation")?;
                    }
                    FindingKind::Scalar {
                        scalar: scalar @ ('\u{200C}' | '\u{200D}'),
                        ..
                    } if matches!(
                        matcher,
                        PolicyMatcher::Rule(id) if id.as_str() == "invisibles@1"
                    ) =>
                    {
                        out.write_str(concat!(
                            " (requires a listed emoji spelling covering the whole grapheme cluster",
                            " or an immediately preceding character with Canonical_Combining_Class=Virama (9)",
                        ))?;
                        if *scalar == '\u{200C}' {
                            out.write_str(concat!(
                                " or letters of one cursive script on both sides,",
                                " and no space, punctuation or end of text beside it",
                            ))?;
                        }
                        out.write_str(")")?;
                    }
                    _ => {}
                }
                Ok(())
            }
            other => write!(out, "{}", other.describe(self.1)),
        }
    }
}

fn short_reason(reason: &RefusalReason, edition: Edition) -> String {
    match reason {
        RefusalReason::Rule { matcher, .. } => match matcher {
            PolicyMatcher::Rule(id) => id.as_str().to_owned(),
            PolicyMatcher::Repertoire => "repertoire@1".to_owned(),
            _ => "unknown".to_owned(),
        },
        RefusalReason::RepairConflict { rule, .. } => rule.as_str().to_owned(),
        RefusalReason::MaxLimitExceeded(v) => format!("max {} limit exceeded", v.unit().id()),
        RefusalReason::MinLimitNotMet(v) => format!("min {} limit not met", v.unit().id()),
        RefusalReason::InvalidEncoding(f) => f.kind().to_string(),
        _ => reason.describe(edition).to_string(),
    }
}

pub(super) fn exhaustion_id(ex: Exhaustion) -> &'static str {
    match ex {
        Exhaustion::InputBytes => "input_bytes",
        Exhaustion::OutputBytes => "output_bytes",
        Exhaustion::WorkingStorage => "working_storage",
        Exhaustion::Work => "work",
        Exhaustion::AllocationFailed => "allocation_failed",
        Exhaustion::Internal => "internal",
        _ => "unknown",
    }
}

fn json_start(out: &mut impl Write, operation: &str, status: Status) -> io::Result<()> {
    write!(out, "{{\"schema\":5,\"operation\":")?;
    json_string(out, operation)?;
    write!(out, ",\"outcome\":\"{}\"", status.outcome_id())?;
    if let Status::Incomplete(ex) = status {
        write!(out, ",\"exhaustion\":\"{}\"", exhaustion_id(ex))?;
    }
    Ok(())
}

fn headline(out: &mut impl Write, id: &str, status: Status) -> io::Result<()> {
    write!(out, "{id}: ")?;
    headline_verdict(out, id, status)
}

fn headline_verdict(out: &mut impl Write, id: &str, status: Status) -> io::Result<()> {
    match status {
        Status::Clear if id == "inspect" || id == "measure" => write!(out, "valid UTF-8"),
        Status::Clear if id == "compare" => write!(out, "identical bytes"),
        Status::Clear if id == "anatomy" => write!(out, "complete"),
        Status::Clear if id == "explain" => write!(out, "PASS"),
        Status::Clear => write!(out, "pass"),
        Status::Invalid if id == "anatomy" => write!(out, "decode failed"),
        Status::Invalid if id == "explain" => write!(out, "REFUSE"),
        Status::Invalid => write!(out, "malformed UTF-8"),
        Status::Refused if id == "explain" => write!(out, "REFUSE"),
        Status::Refused => write!(out, "refused"),
        Status::Attention => write!(out, "attention needed"),
        Status::Different => write!(out, "bytes differ"),
        Status::Incomplete(ex) if id == "explain" => {
            write!(
                out,
                "INCOMPLETE ({})",
                super::anatomy::exhaustion_hyphen_id(ex)
            )
        }
        Status::Incomplete(ex) => write!(out, "incomplete ({ex})"),
    }
}

pub(super) fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

pub(super) fn human_counts_body(out: &mut impl Write, counts: Counts) -> io::Result<()> {
    write!(
        out,
        "{} byte{}, {} scalar{}, {} UTF-16 unit{}, {} grapheme cluster{}",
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

pub(super) fn human_counts(out: &mut impl Write, counts: Counts) -> io::Result<()> {
    out.write_all(b" | ")?;
    human_counts_body(out, counts)
}

pub(super) fn json_counts(out: &mut impl Write, counts: Option<&Counts>) -> io::Result<()> {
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

pub(super) fn json_string(out: &mut impl Write, value: &str) -> io::Result<()> {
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

pub(super) fn json_escaped(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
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

pub(super) fn json_source(out: &mut impl Write, key: &str, bytes: &[u8]) -> io::Result<()> {
    write!(out, ",\"{key}\":")?;
    json_escaped(out, bytes)
}

pub(super) fn comma(out: &mut impl Write, i: usize) -> io::Result<()> {
    if i > 0 { write!(out, ",") } else { Ok(()) }
}

pub(super) fn show_complete_source(args: &Args, status: Status) -> bool {
    args.detail && !matches!(status, Status::Incomplete(_))
}

pub(super) struct DetailWork {
    pub(super) remaining: usize,
    pub(super) unavailable: bool,
}

impl DetailWork {
    pub(super) fn new(remaining: usize) -> Self {
        Self {
            remaining,
            unavailable: false,
        }
    }

    pub(super) fn charge(&mut self, bytes: usize) -> bool {
        if let Some(remaining) = self.remaining.checked_sub(bytes) {
            self.remaining = remaining;
            true
        } else {
            self.unavailable = true;
            false
        }
    }

    pub(super) fn source<'a>(&mut self, source: Option<&'a [u8]>) -> Option<&'a [u8]> {
        match source {
            Some(bytes) => self.charge(bytes.len()).then_some(bytes),
            None => {
                self.unavailable = true;
                None
            }
        }
    }

    pub(super) fn finish(&self, fields: &mut Fields<'_>, json: bool) -> io::Result<()> {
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

/// Whether a report section lists less than everything it found: truncated at its cap, or cut
/// short by a budget. Unknown states count as short so they never read as complete.
pub(super) fn section_short(state: SectionState) -> bool {
    !matches!(state, SectionState::Complete | SectionState::Omitted)
}

pub(super) fn json_section_state(out: &mut impl Write, state: SectionState) -> io::Result<()> {
    match state {
        SectionState::Incomplete(ex) => write!(out, "{{\"incomplete\":\"{}\"}}", exhaustion_id(ex)),
        other => write!(out, "\"{}\"", other.id()),
    }
}

fn json_encoding(out: &mut impl Write, encoding: SourceEncoding) -> io::Result<()> {
    let s = match encoding {
        SourceEncoding::Utf8 => "utf-8",
        SourceEncoding::Utf16Le => "utf-16le",
        SourceEncoding::Utf16Be => "utf-16be",
        SourceEncoding::Utf16Native => "utf-16",
        _ => "unknown",
    };
    write!(out, "\"{s}\"")
}

fn json_offset_unit(out: &mut impl Write, unit: OffsetUnit) -> io::Result<()> {
    let s = match unit {
        OffsetUnit::Bytes => "bytes",
        OffsetUnit::Utf16Units => "utf16_units",
        _ => "unknown",
    };
    write!(out, "\"{s}\"")
}

fn json_source_stage(out: &mut impl Write, stage: SourceStage) -> io::Result<()> {
    let s = match stage {
        SourceStage::Original => "original",
        SourceStage::Decoded => "decoded",
        SourceStage::Output => "output",
        SourceStage::RefusedCandidate => "refused_candidate",
        _ => "unknown",
    };
    write!(out, "\"{s}\"")
}

pub(super) fn json_sources(out: &mut impl Write, sources: &[SourceInfo]) -> io::Result<()> {
    write!(out, "[")?;
    for (i, info) in sources.iter().enumerate() {
        comma(out, i)?;
        write!(out, "{{\"id\":{},\"encoding\":", info.id().raw())?;
        json_encoding(out, info.encoding())?;
        write!(out, ",\"offset_unit\":")?;
        json_offset_unit(out, info.offset_unit())?;
        write!(out, ",\"stage\":")?;
        json_source_stage(out, info.stage())?;
        write!(out, "}}")?;
    }
    write!(out, "]")
}

pub(super) fn json_attribution(out: &mut impl Write, attr: &Attribution) -> io::Result<()> {
    match attr {
        Attribution::Exact(span) => write!(
            out,
            "{{\"kind\":\"exact\",\"source\":{},\"span\":[{},{}]}}",
            span.source().raw(),
            span.start(),
            span.end()
        ),
        Attribution::Disjoint(spans) => {
            write!(out, "{{\"kind\":\"disjoint\",\"spans\":[")?;
            for (i, span) in spans.spans().iter().enumerate() {
                comma(out, i)?;
                write!(
                    out,
                    "{{\"source\":{},\"span\":[{},{}]}}",
                    span.source().raw(),
                    span.start(),
                    span.end()
                )?;
            }
            write!(out, "]}}")
        }
        Attribution::Covering(span) => write!(
            out,
            "{{\"kind\":\"covering\",\"source\":{},\"span\":[{},{}]}}",
            span.source().raw(),
            span.start(),
            span.end()
        ),
        Attribution::Inserted(anchor) => {
            let aff = match anchor.affinity() {
                Affinity::Left => "left",
                Affinity::Right => "right",
            };
            write!(
                out,
                "{{\"kind\":\"inserted\",\"source\":{},\"offset\":{},\"affinity\":\"{aff}\"}}",
                anchor.source().raw(),
                anchor.offset()
            )
        }
        Attribution::Unavailable => write!(out, "{{\"kind\":\"unavailable\"}}"),
        _ => write!(out, "{{\"kind\":\"unavailable\"}}"),
    }
}

pub(super) fn human_attribution(out: &mut impl Write, attr: &Attribution) -> io::Result<()> {
    match attr {
        Attribution::Exact(span) => write!(
            out,
            " at source {} bytes {}..{}",
            span.source().raw(),
            span.start(),
            span.end()
        ),
        Attribution::Covering(span) => write!(
            out,
            " covering source {} bytes {}..{}",
            span.source().raw(),
            span.start(),
            span.end()
        ),
        Attribution::Disjoint(spans) => {
            write!(out, " at source bytes ")?;
            for (i, span) in spans.spans().iter().enumerate() {
                if i != 0 {
                    write!(out, ", ")?;
                }
                write!(out, "{}..{}", span.start(), span.end())?;
            }
            Ok(())
        }
        Attribution::Inserted(anchor) => write!(
            out,
            " at source {} offset {}",
            anchor.source().raw(),
            anchor.offset()
        ),
        Attribution::Unavailable => write!(out, " (source location unavailable)"),
        _ => write!(out, " (source location unavailable)"),
    }
}

pub(super) fn json_deciding_refusal(
    out: &mut impl Write,
    deciding: &DecidingRefusal,
) -> io::Result<()> {
    let class = match deciding.class() {
        RefusalClass::Rule => "rule",
        RefusalClass::RepairConflict(_) => "repair_conflict",
        RefusalClass::MaxLimitExceeded => "max_limit_exceeded",
        RefusalClass::MinLimitNotMet => "min_limit_not_met",
        RefusalClass::InvalidEncoding => "invalid_encoding",
        _ => "unknown",
    };
    write!(out, "{{\"class\":\"{class}\"")?;
    if let RefusalClass::RepairConflict(cause) = deciding.class() {
        let c = match cause {
            RepairConflictCause::StillMatches => "still_matches",
            RepairConflictCause::SplitsGrapheme => "splits_grapheme",
            RepairConflictCause::ChangesGraphemeSegmentation => "changes_grapheme_segmentation",
            _ => "unknown",
        };
        write!(out, ",\"cause\":\"{c}\"")?;
    }
    write!(out, ",\"target\":")?;
    match deciding.target() {
        DecidingTarget::Rule(id) => {
            write!(out, "{{\"kind\":\"rule\",\"id\":\"{}\"}}", id.as_str())?
        }
        DecidingTarget::Repertoire => write!(out, "{{\"kind\":\"repertoire\"}}")?,
        DecidingTarget::MaxLimit { unit, bound } => {
            write!(
                out,
                "{{\"kind\":\"max_limit\",\"unit\":\"{}\",\"bound\":{bound}}}",
                unit.id()
            )?;
        }
        DecidingTarget::MinLimit { unit, bound } => {
            write!(
                out,
                "{{\"kind\":\"min_limit\",\"unit\":\"{}\",\"bound\":{bound}}}",
                unit.id()
            )?;
        }
        DecidingTarget::Absent => write!(out, "{{\"kind\":\"absent\"}}")?,
        _ => write!(out, "{{\"kind\":\"absent\"}}")?,
    }
    write!(out, ",\"source\":{}}}", deciding.source().raw())
}

/// The label a reader sees for a policy: the preset whose rules it has exactly, or `Custom`.
pub(super) fn policy_label(policy: &Policy) -> &'static str {
    policy.preset().map_or("Custom", |preset| preset.as_str())
}

pub(super) fn json_policy(out: &mut impl Write, policy: &Policy) -> io::Result<()> {
    let ed = policy.edition();
    write!(out, "{{\"semantics\":\"core@1\",\"edition\":")?;
    json_string(out, ed.id())?;
    write!(out, ",\"edition_digest\":")?;
    json_string(out, ed.digest())?;
    write!(
        out,
        ",\"unicode\":\"{}\",\"emoji\":\"{}\",\"cldr\":\"{}\",\"label\":",
        ed.unicode_version(),
        ed.emoji_version(),
        ed.cldr_version()
    )?;
    json_string(out, policy_label(policy))?;
    write!(out, ",\"policy_string\":")?;
    json_string(out, policy.as_str())?;
    write!(out, ",\"repertoire\":")?;
    if let Some(packs) = policy.repertoire().pack_set() {
        write!(out, "{{\"mode\":\"packs\",\"packs\":[")?;
        for (i, pack) in packs.iter().enumerate() {
            comma(out, i)?;
            json_string(out, pack.as_str())?;
        }
        write!(out, "]}}")?;
    } else {
        write!(out, "{{\"mode\":\"unrestricted\"}}")?;
    }
    write!(out, ",\"rules\":[")?;
    for (i, (rule, action)) in policy.rules().enumerate() {
        comma(out, i)?;
        write!(
            out,
            "{{\"id\":\"{}\",\"action\":\"{}\"}}",
            rule.as_str(),
            action.as_str()
        )?;
    }
    write!(out, "],\"limits\":[")?;
    for (i, (unit, bounds)) in policy_limits(policy).enumerate() {
        comma(out, i)?;
        write!(out, "{{\"unit\":\"{}\",\"min\":", unit.id())?;
        match bounds.min {
            Some(min) => write!(out, "{min}")?,
            None => write!(out, "null")?,
        }
        write!(out, ",\"max\":")?;
        match bounds.max {
            Some(max) => write!(out, "{max}")?,
            None => write!(out, "null")?,
        }
        write!(out, "}}")?;
    }
    write!(out, "],\"bom\":\"{}\"}}", policy.bom().as_str())
}

/// The units the policy bounds, in unit order.
fn policy_limits(policy: &Policy) -> impl Iterator<Item = (Unit, LimitBounds)> + '_ {
    [
        Unit::Bytes,
        Unit::Scalars,
        Unit::Utf16Units,
        Unit::Graphemes,
    ]
    .into_iter()
    .map(|unit| (unit, policy.limit(unit)))
    .filter(|(_, bounds)| !bounds.is_empty())
}

/// The policy line of a human report: label, repertoire, edition, limits and BOM handling.
pub(super) fn write_policy_human(out: &mut impl Write, policy: &Policy) -> io::Result<()> {
    write!(out, " | {} (", policy_label(policy))?;
    if let Some(packs) = policy.repertoire().pack_set() {
        for (i, pack) in packs.iter().enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            out.write_all(pack.as_str().as_bytes())?;
        }
    } else {
        out.write_all(b"unrestricted")?;
    }
    write!(out, ") | {}", policy.edition().id())?;
    for (unit, bounds) in policy_limits(policy) {
        write!(out, " | {} ", unit.id())?;
        if let Some(min) = bounds.min {
            write!(out, "{min}")?;
        }
        out.write_all(b"..")?;
        if let Some(max) = bounds.max {
            write!(out, "{max}")?;
        }
    }
    if policy.bom() == BomMode::StripEncodedSignature {
        out.write_all(b" | strips a byte-order mark")?;
    }
    writeln!(out)
}

pub(super) fn json_finding(
    out: &mut impl Write,
    edition: Edition,
    finding: &PolicyFinding,
) -> io::Result<()> {
    write!(out, "{{\"matcher\":")?;
    match finding.matcher() {
        PolicyMatcher::Rule(id) => write!(out, "{{\"kind\":\"rule\",\"id\":\"{}\"}}", id.as_str())?,
        PolicyMatcher::Repertoire => write!(out, "{{\"kind\":\"repertoire\"}}")?,
        _ => write!(out, "{{\"kind\":\"unknown\"}}")?,
    }
    let kind = finding.kind();
    write!(out, ",\"kind\":")?;
    json_string(out, kind_id(kind))?;
    write!(out, ",\"name\":")?;
    if let Some(scalar) = kind.scalar() {
        json_string(out, &names::name(edition, scalar))?;
        write!(out, ",\"scalar\":{}", u32::from(scalar))?;
    } else {
        json_string(out, &kind.label(edition))?;
    }
    if let FindingKind::Scalar { classes, .. } = kind {
        write!(out, ",\"classes\":[")?;
        for (i, class) in classes.iter().enumerate() {
            comma(out, i)?;
            json_string(out, class.name())?;
        }
        write!(out, "]")?;
    }
    if let FindingKind::StyledCompatibility { tag, .. } = kind {
        write!(out, ",\"decomposition_tag\":")?;
        json_string(out, tag.name())?;
    }
    write!(out, ",\"attribution\":")?;
    json_attribution(out, finding.attribution())?;
    write!(out, "}}")
}

fn json_observation(
    out: &mut impl Write,
    edition: Edition,
    obs: &TextObservation,
) -> io::Result<()> {
    write!(out, "{{\"kind\":")?;
    json_string(out, kind_id(obs.kind()))?;
    write!(out, ",\"name\":")?;
    if let Some(scalar) = obs.scalar() {
        json_string(out, &names::name(edition, scalar))?;
        write!(out, ",\"scalar\":{}", u32::from(scalar))?;
    } else {
        json_string(out, &obs.kind().label(edition))?;
    }
    write!(out, ",\"classes\":[")?;
    for (i, class) in obs.classes().iter().enumerate() {
        comma(out, i)?;
        json_string(out, class.name())?;
    }
    write!(out, "],\"attribution\":")?;
    json_attribution(out, obs.attribution())?;
    write!(out, "}}")
}

fn json_raw_observation(
    out: &mut impl Write,
    edition: Edition,
    obs: &RawObservation,
) -> io::Result<()> {
    write!(out, "{{\"kind\":")?;
    json_string(out, kind_id(obs.kind))?;
    write!(out, ",\"name\":")?;
    if let Some(scalar) = obs.kind.scalar() {
        json_string(out, &names::name(edition, scalar))?;
        write!(out, ",\"scalar\":{}", u32::from(scalar))?;
    } else {
        json_string(out, &obs.kind.label(edition))?;
    }
    if let FindingKind::Scalar { classes, .. } = obs.kind {
        write!(out, ",\"classes\":[")?;
        for (i, class) in classes.iter().enumerate() {
            comma(out, i)?;
            json_string(out, class.name())?;
        }
        write!(out, "]")?;
    }
    let attr = Span::new(
        SourceId::new(1),
        Offset::try_from(obs.span.start).unwrap_or(Offset::MAX),
        Offset::try_from(obs.span.end).unwrap_or(Offset::MAX),
    )
    .map_or(Attribution::Unavailable, Attribution::Exact);
    write!(out, ",\"attribution\":")?;
    json_attribution(out, &attr)?;
    write!(out, "}}")
}

fn kind_id(kind: FindingKind) -> &'static str {
    match kind {
        FindingKind::Scalar { .. } => "scalar",
        FindingKind::StyledCompatibility { .. } => "styled_compatibility",
        FindingKind::MalformedUtf8 => "malformed_utf8",
        FindingKind::TagPayload => "tag_payload",
        FindingKind::FlagTagSequence => "flag_tag_sequence",
        FindingKind::LegacyLanguageTag => "legacy_language_tag",
        FindingKind::Emoji => "emoji",
        FindingKind::NonNfc => "non_nfc",
        FindingKind::CrLf => "crlf",
        FindingKind::Cr => "cr",
        FindingKind::HardBreak { .. } => "hard_break",
        FindingKind::LineEndWhitespace => "line_end_whitespace",
        FindingKind::OuterWhitespace => "outer_whitespace",
        FindingKind::RepeatedSpaces => "repeated_spaces",
        FindingKind::OutsideRepertoire { .. } => "outside_repertoire",
        FindingKind::InvalidMarkSequence => "invalid_mark_sequence",
        FindingKind::ExcessiveMarks => "excessive_marks",
        FindingKind::BlankField => "blank_field",
        FindingKind::IdeographicSpaceContext => "ideographic_space_context",
        FindingKind::MixedScriptWord => "mixed_script_word",
        _ => "unknown",
    }
}

pub(super) fn impact_id(impact: RepairImpact) -> &'static str {
    match impact {
        RepairImpact::Spelling => "spelling",
        RepairImpact::Layout => "layout",
        RepairImpact::DiscardedWhitespace => "discarded_whitespace",
        _ => "unknown",
    }
}

fn json_repair(out: &mut impl Write, record: &RepairRecord) -> io::Result<()> {
    let range = record.pass_input_range();
    write!(
        out,
        "{{\"rule\":\"{}\",\"impact\":\"{}\",\"pass_input_range\":[{},{}],\"replacement\":",
        record.rule().as_str(),
        impact_id(record.impact()),
        range.start,
        range.end,
    )?;
    json_escaped(out, record.replacement().as_bytes())?;
    write!(out, ",\"attribution\":")?;
    json_attribution(out, record.attribution())?;
    write!(out, ",\"final_span\":")?;
    if let Some(final_span) = record.final_span() {
        write!(
            out,
            "{{\"source\":{},\"span\":[{},{}]}}",
            final_span.source().raw(),
            final_span.start(),
            final_span.end()
        )?;
    } else {
        write!(out, "null")?;
    }
    write!(out, "}}")
}

pub(super) fn json_limit(out: &mut impl Write, limit: &LimitReport) -> io::Result<()> {
    write!(out, "{{\"unit\":\"{}\",\"min\":", limit.unit().id())?;
    match limit.min() {
        Some(min) => write!(out, "{min}")?,
        None => write!(out, "null")?,
    }
    write!(out, ",\"max\":")?;
    match limit.max() {
        Some(max) => write!(out, "{max}")?,
        None => write!(out, "null")?,
    }
    write!(out, ",\"actual\":")?;
    match limit.actual() {
        Some(actual) => write!(out, "{actual}")?,
        None => write!(out, "null")?,
    }
    write!(out, ",\"fit_boundary\":")?;
    match limit.fit_boundary() {
        FitBoundary::FitsThrough(offset) => {
            write!(out, "{{\"kind\":\"fits_through\",\"offset\":{offset}}}")
        }
        FitBoundary::NoFit => write!(out, "{{\"kind\":\"no_fit\"}}"),
        FitBoundary::Unavailable => write!(out, "{{\"kind\":\"unavailable\"}}"),
        _ => write!(out, "{{\"kind\":\"unavailable\"}}"),
    }?;
    write!(out, "}}")
}

pub(super) fn human_limit(out: &mut impl Write, limit: &LimitReport) -> io::Result<()> {
    let unit = limit.unit().id();
    if let Some(max) = limit.max()
        && let Some(actual) = limit.actual()
        && actual > max
    {
        write!(
            out,
            "  Maximum {unit} limit of {max} exceeded by {}.",
            actual - max
        )?;
        match limit.fit_boundary() {
            FitBoundary::FitsThrough(offset) => writeln!(
                out,
                " A fitting prefix ends at candidate byte offset {offset}."
            ),
            FitBoundary::NoFit => {
                writeln!(
                    out,
                    " No fitting prefix found before the limit was exceeded."
                )
            }
            FitBoundary::Unavailable => writeln!(out, " Fitting prefix unavailable."),
            _ => writeln!(out),
        }?;
    } else if let Some(max) = limit.max()
        && limit.actual().is_none()
        && limit.fit_boundary() == FitBoundary::Unavailable
    {
        writeln!(
            out,
            "  Maximum {unit} limit of {max}: count and fitting prefix unavailable."
        )?;
    }
    if let Some(min) = limit.min()
        && let Some(actual) = limit.actual()
        && actual < min
    {
        writeln!(
            out,
            "  Minimum {unit} limit of {min} not met (actual {actual})."
        )?;
    }
    Ok(())
}

pub(super) fn human_kind_detail(
    out: &mut impl Write,
    edition: Edition,
    kind: FindingKind,
) -> io::Result<()> {
    if let Some(scalar) = kind.scalar() {
        write!(
            out,
            "{} (U+{:04X}",
            names::name(edition, scalar),
            u32::from(scalar)
        )?;
        if let FindingKind::Scalar { classes, .. } = kind {
            for class in classes.iter() {
                write!(out, ", {}", class.name())?;
            }
        }
        if let FindingKind::StyledCompatibility { tag, .. } = kind {
            write!(out, ", {}", tag.name())?;
        }
        if kind == FindingKind::IdeographicSpaceContext {
            write!(out, ", {}", kind.label(edition))?;
        }
        write!(out, ")")
    } else {
        write!(out, "{}", kind.label(edition))
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn evaluation(
    out: &mut Output,
    args: &Args,
    op_name: &str,
    file: &OsStr,
    input: &[u8],
    policy: &Policy,
    eval: &Evaluation<'_>,
    status: Status,
    detail_allowance: usize,
) -> Result<(), (u8, String)> {
    let report = eval.report();
    let findings_incomplete =
        section_short(report.findings_state()) || section_short(report.observations_state());

    let decision = match eval.outcome() {
        Outcome::Refuse(refused) => Some(Decision::Core {
            reason: refused.reason(),
            edition: policy.edition(),
            deciding: refused.deciding_refusal(),
            attribution: refused.attribution(),
            abbreviated: false,
        }),
        _ => None,
    };

    let mut detail = DetailWork::new(detail_allowance);
    let complete_detail = show_complete_source(args, status);
    let source = if args.detail {
        detail.source(complete_detail.then_some(input))
    } else {
        None
    };
    let accepted_output = if complete_detail {
        eval.accepted()
            .and_then(|acc| detail.source(Some(acc.as_str().as_bytes())))
    } else {
        None
    };
    let refused_candidate = if complete_detail {
        match eval.outcome() {
            Outcome::Refuse(refused) => refused
                .diagnostic_candidate()
                .and_then(|cand| detail.source(Some(cand.as_bytes()))),
            _ => None,
        }
    } else {
        None
    };

    out.render_doc(
        args,
        op_name,
        status,
        decision,
        findings_incomplete,
        |fields| {
            fields.full(|out| {
                if args.json {
                    write!(out, ",\"path\":")?;
                    json_escaped(out, file.as_encoded_bytes())?;
                    write!(out, ",\"policy\":")?;
                    json_policy(out, policy)?;
                    write!(out, ",\"sources\":")?;
                    json_sources(out, report.sources())?;
                    write!(out, ",\"sections\":{{\"counts\":")?;
                    json_section_state(out, report.counts_state())?;
                    write!(out, ",\"findings\":")?;
                    json_section_state(out, report.findings_state())?;
                    write!(out, ",\"observations\":")?;
                    json_section_state(out, report.observations_state())?;
                    write!(out, ",\"edit_map\":")?;
                    json_section_state(out, report.edit_map_state())?;
                    write!(out, "}},\"input_counts\":")?;
                    json_counts(out, report.input_counts())?;
                    write!(out, ",\"candidate_counts\":")?;
                    json_counts(out, report.candidate_counts())?;
                    write!(out, ",\"output_counts\":")?;
                    json_counts(out, report.output_counts())?;

                    let sig = match eval.outcome() {
                        Outcome::Pass(acc) => acc.consumed_signature(),
                        Outcome::Refuse(refu) => refu.consumed_signature(),
                        Outcome::Incomplete(_) => None,
                    };
                    write!(out, ",\"consumed_signature\":")?;
                    if let Some(sig) = sig {
                        write!(out, "[{},{}]", sig.start(), sig.end())?;
                    } else {
                        write!(out, "null")?;
                    }

                    write!(
                        out,
                        ",\"omitted_findings\":{},\"findings\":[",
                        report.omitted_findings()
                    )?;
                    for (i, finding) in report.findings().iter().enumerate() {
                        comma(out, i)?;
                        json_finding(out, policy.edition(), finding)?;
                    }
                    write!(out, "]")?;

                    write!(
                        out,
                        ",\"omitted_observations\":{},\"observations\":[",
                        report.omitted_observations()
                    )?;
                    for (i, obs) in report.observations().iter().enumerate() {
                        comma(out, i)?;
                        json_observation(out, policy.edition(), obs)?;
                    }
                    write!(out, "]")?;

                    write!(out, ",\"repairs\":[")?;
                    for (i, rec) in eval.ledger().records().iter().enumerate() {
                        comma(out, i)?;
                        json_repair(out, rec)?;
                    }
                    write!(out, "]")?;
                    return Ok(());
                }

                // Human headline suffix
                if let Some(counts) = report.output_counts().or_else(|| report.input_counts()) {
                    human_counts(out, *counts)?;
                } else {
                    write!(out, " | {} byte{} input", input.len(), plural(input.len()))?;
                }
                if let Some(preset) = policy.preset() {
                    write!(out, " | {}", preset.as_str())?;
                }
                writeln!(out, " | edition {}", policy.edition().id())
            })?;

            // Limits (retained in compact JSON too when non-empty)
            if args.json {
                fields.retain(|out, compact| {
                    let start = out.bytes.len();
                    write!(out, ",\"limits\":[")?;
                    let mut count = 0;
                    for limit in report.limits() {
                        let entry = |out: &mut Output| {
                            comma(out, count)?;
                            json_limit(out, limit)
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
                })?;
            } else {
                for limit in report.limits() {
                    fields.full(|out| human_limit(out, limit))?;
                }
            }

            fields.full(|out| {
                if args.json {
                    if let Some(source) = source {
                        json_source(out, "source", source)?;
                    }
                    if let Some(output) = accepted_output {
                        json_source(out, "output", output)?;
                    }
                    if let Some(cand) = refused_candidate {
                        json_source(out, "refused_candidate", cand)?;
                    }
                    return Ok(());
                }

                for rec in eval.ledger().records() {
                    write!(out, "  ")?;
                    match rec.attribution() {
                        Attribution::Exact(span) => {
                            write!(out, "source {}..{}", span.start(), span.end())?
                        }
                        Attribution::Covering(span) => {
                            write!(out, "source {}..{}", span.start(), span.end())?
                        }
                        _ => write!(out, "source")?,
                    }
                    writeln!(
                        out,
                        "  repaired {} ({})",
                        rec.rule().as_str(),
                        impact_id(rec.impact())
                    )?;
                }

                let selected_findings = if args.detail {
                    report.findings()
                } else {
                    report.findings().get(..1).unwrap_or(&[])
                };
                for finding in selected_findings {
                    write!(out, " ")?;
                    human_attribution(out, finding.attribution())?;
                    write!(out, "  ")?;
                    human_kind_detail(out, policy.edition(), finding.kind())?;
                    match finding.matcher() {
                        PolicyMatcher::Rule(id) => writeln!(out, " ({})", id.as_str())?,
                        PolicyMatcher::Repertoire => writeln!(out, " (repertoire@1)")?,
                        _ => writeln!(out)?,
                    }
                }
                if report.omitted_findings() > 0 {
                    writeln!(
                        out,
                        "  {} finding{} omitted by the findings budget",
                        report.omitted_findings(),
                        plural(report.omitted_findings())
                    )?;
                }
                if args.detail {
                    for obs in report.observations() {
                        write!(out, " ")?;
                        human_attribution(out, obs.attribution())?;
                        write!(out, "  ")?;
                        human_kind_detail(out, policy.edition(), obs.kind())?;
                        writeln!(out)?;
                    }
                    if report.omitted_observations() > 0 {
                        writeln!(
                            out,
                            "  {} observation{} omitted by the findings budget",
                            report.omitted_observations(),
                            plural(report.omitted_observations())
                        )?;
                    }
                }
                if let Some(source) = source {
                    writeln!(out, "  Source {}  {}", super::quote(file), escape(source))?;
                }
                if let Some(output) = accepted_output {
                    writeln!(out, "  Output  {}", escape(output))?;
                }
                if let Some(cand) = refused_candidate {
                    writeln!(out, "  Refused candidate  {}", escape(cand))?;
                }
                Ok(())
            })?;
            detail.finish(fields, args.json)
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn measure_report(
    out: &mut Output,
    args: &Args,
    edition: Edition,
    op_name: &str,
    file: &OsStr,
    input: &[u8],
    report: Option<&MeasureReport>,
    encoding_failure: Option<&EncodingFailure>,
    raw: Option<&RawDiagnostics>,
    status: Status,
    detail_allowance: usize,
) -> Result<(), (u8, String)> {
    let observations_incomplete = report.is_some_and(|r| section_short(r.observations_state()))
        || raw.is_some_and(|r| section_short(r.observations_state));

    let decision = encoding_failure.map(|failure| Decision::Encoding { failure });

    let mut detail = DetailWork::new(detail_allowance);
    let complete_detail = show_complete_source(args, status);
    let raw_complete = raw.is_none_or(|r| r.scanned_end == input.len());
    let source = if args.detail {
        if complete_detail && raw_complete {
            detail.source(Some(input))
        } else {
            detail.unavailable = true;
            None
        }
    } else {
        None
    };

    out.render_doc(
        args,
        op_name,
        status,
        decision,
        observations_incomplete,
        |fields| {
            fields.full(|out| {
                if args.json {
                    write!(out, ",\"path\":")?;
                    json_escaped(out, file.as_encoded_bytes())?;
                    write!(out, ",\"edition\":")?;
                    json_string(out, edition.id())?;
                    write!(out, ",\"edition_digest\":")?;
                    json_string(out, edition.digest())?;
                    write!(
                        out,
                        ",\"unicode\":\"{}\",\"emoji\":\"{}\",\"cldr\":\"{}\"",
                        edition.unicode_version(),
                        edition.emoji_version(),
                        edition.cldr_version()
                    )?;
                    if let Some(report) = report {
                        write!(out, ",\"sources\":")?;
                        json_sources(out, report.sources())?;
                        write!(out, ",\"sections\":{{\"counts\":")?;
                        json_section_state(out, report.counts_state())?;
                        write!(out, ",\"observations\":")?;
                        json_section_state(out, report.observations_state())?;
                        write!(out, "}},\"counts\":")?;
                        json_counts(out, report.counts())?;
                        write!(out, ",\"consumed_signature\":")?;
                        if let Some(sig) = report.consumed_signature() {
                            write!(out, "[{},{}]", sig.start(), sig.end())?;
                        } else {
                            write!(out, "null")?;
                        }
                        write!(
                            out,
                            ",\"omitted_observations\":{},\"observations\":[",
                            report.omitted_observations()
                        )?;
                        for (i, obs) in report.observations().iter().enumerate() {
                            comma(out, i)?;
                            json_observation(out, edition, obs)?;
                        }
                        write!(out, "]")?;
                    } else {
                        let sources = [
                            SourceInfo::new(
                                SourceId::new(1),
                                SourceEncoding::Utf8,
                                OffsetUnit::Bytes,
                                SourceStage::Original,
                            ),
                            SourceInfo::new(
                                SourceId::new(2),
                                SourceEncoding::Utf8,
                                OffsetUnit::Bytes,
                                SourceStage::Decoded,
                            ),
                        ];
                        write!(out, ",\"sources\":")?;
                        json_sources(out, &sources)?;
                        let (obs_state, omitted) = match raw {
                            Some(raw) => (raw.observations_state, raw.omitted_observations),
                            None => (SectionState::Omitted, 0),
                        };
                        write!(out, ",\"sections\":{{\"counts\":")?;
                        json_section_state(
                            out,
                            match status {
                                Status::Incomplete(ex) => SectionState::Incomplete(ex),
                                _ => SectionState::Omitted,
                            },
                        )?;
                        write!(out, ",\"observations\":")?;
                        json_section_state(out, obs_state)?;
                        write!(out, "}},\"counts\":null,\"consumed_signature\":null")?;
                        if let Some(raw) = raw {
                            write!(out, ",\"scanned\":[0,{}]", raw.scanned_end)?;
                        }
                        write!(
                            out,
                            ",\"omitted_observations\":{omitted},\"observations\":["
                        )?;
                        if let Some(raw) = raw {
                            for (i, obs) in raw.observations.iter().enumerate() {
                                comma(out, i)?;
                                json_raw_observation(out, edition, obs)?;
                            }
                        }
                        write!(out, "]")?;
                    }
                    if let Some(source) = source {
                        json_source(out, "source", source)?;
                    }
                    return Ok(());
                }

                if let Some(report) = report {
                    if let Some(counts) = report.counts() {
                        human_counts(out, *counts)?;
                    }
                    writeln!(out, " | edition {}", edition.id())?;
                    let selected = if args.detail {
                        report.observations()
                    } else {
                        let interesting = report
                            .observations()
                            .iter()
                            .find(|obs| obs.scalar() != Some(' '));
                        interesting.map_or(&[][..], std::slice::from_ref)
                    };
                    for obs in selected {
                        write!(out, " ")?;
                        human_attribution(out, obs.attribution())?;
                        write!(out, "  ")?;
                        human_kind_detail(out, edition, obs.kind())?;
                        writeln!(out)?;
                    }
                    if report.omitted_observations() > 0 {
                        writeln!(
                            out,
                            "  {} observation{} omitted by the findings budget",
                            report.omitted_observations(),
                            plural(report.omitted_observations())
                        )?;
                    }
                } else {
                    if let Some(raw) = raw {
                        write!(
                            out,
                            " | {} byte{} examined",
                            raw.scanned_end,
                            plural(raw.scanned_end)
                        )?;
                    }
                    writeln!(out, " | edition {}", edition.id())?;
                    if let Some(raw) = raw {
                        let selected = if args.detail {
                            raw.observations.as_slice()
                        } else {
                            raw.observations
                                .iter()
                                .find(|obs| {
                                    !matches!(obs.kind, FindingKind::Scalar { scalar: ' ', .. })
                                })
                                .map_or(&[][..], std::slice::from_ref)
                        };
                        for obs in selected {
                            write!(out, "  source bytes {}..{}  ", obs.span.start, obs.span.end)?;
                            human_kind_detail(out, edition, obs.kind)?;
                            writeln!(out)?;
                        }
                        if raw.omitted_observations > 0 {
                            writeln!(
                                out,
                                "  {} observation{} omitted by the findings budget",
                                raw.omitted_observations,
                                plural(raw.omitted_observations)
                            )?;
                        }
                    }
                }
                if let Some(source) = source {
                    writeln!(out, "  Source {}  {}", super::quote(file), escape(source))?;
                }
                Ok(())
            })?;
            detail.finish(fields, args.json)
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn terminal(
    out: &mut Output,
    args: &Args,
    target: Target,
    edition: Edition,
    file: &OsStr,
    bytes: &[u8],
    check: &Check,
    examined: usize,
    remaining: usize,
) -> Result<(), (u8, String)> {
    let mut detail = DetailWork::new(remaining);
    let complete = examined == bytes.len();
    let source = if args.detail {
        detail.source(complete.then_some(bytes))
    } else {
        None
    };
    let decision = check
        .deciding
        .as_ref()
        .map(|(rule, span)| Decision::Terminal {
            rule: rule.as_str(),
            span: span.as_ref(),
        });

    out.render_doc(
        args,
        target.id(),
        check.status,
        decision,
        !complete,
        |fields| {
            fields.full(|out| {
                if args.json {
                    let status_label = match check.status {
                        Status::Clear => "pass",
                        Status::Attention => "attention",
                        Status::Invalid => "invalid_utf8",
                        Status::Incomplete(_) => "incomplete",
                        _ => "refused",
                    };
                    write!(out, ",\"status\":\"{status_label}\",\"path\":")?;
                    json_escaped(out, file.as_encoded_bytes())?;
                    write!(out, ",\"edition\":")?;
                    json_string(out, edition.id())?;
                    write!(
                        out,
                        ",\"rules_version\":{},\"scanned\":[0,{examined}],\"omitted_findings\":{},\"findings\":[",
                        super::terminal::RULES_VERSION,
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
                        write!(out, "}}")?;
                    }
                    write!(out, "]")?;
                    if let Some(source) = source {
                        json_source(out, "source", source)?;
                    }
                    return Ok(());
                }

                writeln!(out, " | edition {}", edition.id())?;
                let selected = if args.detail {
                    check.findings.as_slice()
                } else {
                    check.findings.get(..1).unwrap_or(&[])
                };
                for finding in selected {
                    write!(out, "  {}", finding.stage.id())?;
                    if let Some(span) = &finding.source {
                        write!(out, " bytes {}..{}", span.start, span.end)?;
                    }
                    writeln!(out, "  {}", escape(finding.message.as_bytes()))?;
                }
                if check.omitted > 0 {
                    writeln!(
                        out,
                        "  {} finding{} omitted by the findings budget",
                        check.omitted,
                        plural(check.omitted)
                    )?;
                }
                if let Some(source) = source {
                    writeln!(out, "  Source {}  {}", super::quote(file), escape(source))?;
                }
                Ok(())
            })?;
            detail.finish(fields, args.json)
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compare(
    out: &mut Output,
    args: &Args,
    before: &OsStr,
    after: &OsStr,
    a: &[u8],
    b: &[u8],
    status: Status,
    difference: Option<usize>,
    remaining: usize,
) -> Result<(), (u8, String)> {
    let mut detail = DetailWork::new(remaining);
    let show_source = if show_complete_source(args, status) {
        detail.charge(a.len().saturating_add(b.len()))
    } else {
        detail.unavailable = args.detail;
        false
    };
    let decision = difference.map(Decision::Difference);
    out.render_doc(args, "compare", status, decision, false, |fields| {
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
    })
}
