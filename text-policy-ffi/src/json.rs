use std::fmt::{self, Write as _};

use text_policy::{
    Affinity, Anchor, Attribution, Counts, Edition, EncodingErrorKind, EncodingFailure, Evaluation,
    ExecutionUsage, Exhaustion, FindingKind, FitBoundary, LimitReport, Outcome, PolicyMatcher,
    RefusalClass, RefusalReason, RepairConflictCause, RepairImpact, RepairLedger, RepairRecord,
    ScriptsOutcome, SectionState, SourceEncoding, SourceInfo, SourceStage, Span, Unit,
};

use crate::jcs::write_jcs_string;

pub(crate) struct FallibleString {
    buf: String,
}

impl FallibleString {
    pub(crate) const fn new() -> Self {
        Self { buf: String::new() }
    }

    pub(crate) fn try_push_str(&mut self, s: &str) -> Result<(), ()> {
        if s.is_empty() {
            return Ok(());
        }
        let needed = self.buf.len().checked_add(s.len()).ok_or(())?;
        if needed > isize::MAX as usize {
            return Err(());
        }
        if needed > self.buf.capacity() {
            let target = self
                .buf
                .capacity()
                .saturating_mul(2)
                .min(isize::MAX as usize)
                .max(needed)
                .max(64);
            let additional = target.saturating_sub(self.buf.len());
            self.buf.try_reserve_exact(additional).map_err(|_| ())?;
        }
        self.buf.push_str(s);
        Ok(())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.buf
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.buf.as_bytes()
    }

    pub(crate) fn into_string(self) -> String {
        self.buf
    }
}

pub(crate) fn encode_hex_digest(digest: &[u8; 32]) -> Result<[u8; 64], ()> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0u8; 64];
    for (idx, &byte) in digest.iter().enumerate() {
        let hi = usize::from(byte >> 4);
        let lo = usize::from(byte & 0x0f);
        let c_hi = HEX.get(hi).copied().ok_or(())?;
        let c_lo = HEX.get(lo).copied().ok_or(())?;
        let slot_hi = buf.get_mut(idx * 2).ok_or(())?;
        *slot_hi = c_hi;
        let slot_lo = buf.get_mut(idx * 2 + 1).ok_or(())?;
        *slot_lo = c_lo;
    }
    Ok(buf)
}

impl fmt::Write for FallibleString {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.try_push_str(s).map_err(|()| fmt::Error)
    }
}

fn write_str_val(out: &mut FallibleString, s: &str) -> fmt::Result {
    write_jcs_string(s, out)
}

fn write_opt_str_val(out: &mut FallibleString, s: Option<&str>) -> fmt::Result {
    match s {
        Some(v) => write_str_val(out, v),
        None => out.write_str("null"),
    }
}

/// The Unicode name of `scalar` under `edition`: its formal name, a control's Unicode 1.0 name,
/// or a category label such as `PRIVATE USE`. `null` without a scalar or name tables.
fn write_scalar_name(
    out: &mut FallibleString,
    edition: Edition,
    scalar: Option<char>,
) -> fmt::Result {
    let name = scalar.and_then(|scalar| edition.scalar_display_name(scalar));
    write_opt_str_val(out, name.as_deref())
}

fn write_opt_u64(out: &mut FallibleString, val: Option<u64>) -> fmt::Result {
    match val {
        Some(v) => write!(out, "{v}"),
        None => out.write_str("null"),
    }
}

fn write_span_pair(out: &mut FallibleString, start: u64, end: u64) -> fmt::Result {
    write!(out, "[{start},{end}]")
}

fn write_opt_span_pair(out: &mut FallibleString, span: Option<Span>) -> fmt::Result {
    match span {
        Some(s) => write_span_pair(out, s.start(), s.end()),
        None => out.write_str("null"),
    }
}

fn affinity_str(affinity: Affinity) -> &'static str {
    match affinity {
        Affinity::Left => "left",
        Affinity::Right => "right",
    }
}

fn write_anchor(out: &mut FallibleString, anchor: Anchor) -> fmt::Result {
    out.write_str("{\"affinity\":")?;
    write_str_val(out, affinity_str(anchor.affinity()))?;
    write!(
        out,
        ",\"offset\":{},\"source\":{}}}",
        anchor.offset(),
        anchor.source().raw()
    )
}

fn write_attribution(out: &mut FallibleString, attr: &Attribution) -> fmt::Result {
    match attr {
        Attribution::Exact(span) => {
            out.write_str("{\"kind\":\"exact\",\"source\":")?;
            write!(out, "{},\"span\":", span.source().raw())?;
            write_span_pair(out, span.start(), span.end())?;
            out.write_char('}')
        }
        Attribution::Covering(span) => {
            out.write_str("{\"kind\":\"covering\",\"source\":")?;
            write!(out, "{},\"span\":", span.source().raw())?;
            write_span_pair(out, span.start(), span.end())?;
            out.write_char('}')
        }
        Attribution::Disjoint(set) => {
            out.write_str("{\"kind\":\"disjoint\",\"source\":")?;
            write!(out, "{},\"spans\":[", set.source().raw())?;
            for (idx, span) in set.spans().iter().enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                write_span_pair(out, span.start(), span.end())?;
            }
            out.write_str("]}")
        }
        Attribution::Inserted(anchor) => {
            out.write_str("{\"anchor\":")?;
            write_anchor(out, *anchor)?;
            out.write_str(",\"kind\":\"inserted\"}")
        }
        Attribution::Unavailable => out.write_str("{\"kind\":\"unavailable\"}"),
        _ => out.write_str("{\"kind\":\"unavailable\"}"),
    }
}

fn write_attribution_spans_array(out: &mut FallibleString, attr: &Attribution) -> fmt::Result {
    out.write_char('[')?;
    match attr {
        Attribution::Exact(span) | Attribution::Covering(span) => {
            write_span_pair(out, span.start(), span.end())?;
        }
        Attribution::Disjoint(set) => {
            for (idx, span) in set.spans().iter().enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                write_span_pair(out, span.start(), span.end())?;
            }
        }
        Attribution::Inserted(_) | Attribution::Unavailable => {}
        _ => {}
    }
    out.write_char(']')
}

fn encoding_str(encoding: SourceEncoding) -> &'static str {
    match encoding {
        SourceEncoding::Utf8 => "utf-8",
        SourceEncoding::Utf16Le => "utf-16le",
        SourceEncoding::Utf16Be => "utf-16be",
        SourceEncoding::Utf16Native => "utf-16-native",
        _ => "unknown",
    }
}

fn offset_unit_str(unit: OffsetUnitCompat) -> &'static str {
    match unit {
        OffsetUnitCompat::Bytes => "bytes",
        OffsetUnitCompat::Utf16Units => "utf16-units",
        OffsetUnitCompat::Unknown => "unknown",
    }
}

enum OffsetUnitCompat {
    Bytes,
    Utf16Units,
    Unknown,
}

impl From<text_policy::OffsetUnit> for OffsetUnitCompat {
    fn from(value: text_policy::OffsetUnit) -> Self {
        match value {
            text_policy::OffsetUnit::Bytes => Self::Bytes,
            text_policy::OffsetUnit::Utf16Units => Self::Utf16Units,
            _ => Self::Unknown,
        }
    }
}

fn stage_str(stage: SourceStage) -> &'static str {
    match stage {
        SourceStage::Original => "original",
        SourceStage::Decoded => "decoded",
        SourceStage::Candidate => "candidate",
        SourceStage::Output => "output",
        SourceStage::RefusedCandidate => "refused-candidate",
        _ => "unknown",
    }
}

fn exhaustion_str(ex: Exhaustion) -> &'static str {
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

fn encoding_error_kind_str(kind: EncodingErrorKind) -> &'static str {
    match kind {
        EncodingErrorKind::InvalidUtf8 => "invalid_utf8",
        EncodingErrorKind::UnpairedHighSurrogate => "unpaired_high_surrogate",
        EncodingErrorKind::UnpairedLowSurrogate => "unpaired_low_surrogate",
        EncodingErrorKind::OddUtf16ByteLength => "odd_utf16_byte_length",
        _ => "unknown",
    }
}

fn refusal_class_str(class: RefusalClass) -> &'static str {
    match class {
        RefusalClass::Rule => "rule",
        RefusalClass::RepairConflict(_) => "repair_conflict",
        RefusalClass::MaxLimitExceeded => "max_limit_exceeded",
        RefusalClass::MinLimitNotMet => "min_limit_not_met",
        RefusalClass::InvalidEncoding => "invalid_encoding",
        _ => "unknown",
    }
}

fn repair_conflict_cause_str(cause: RepairConflictCause) -> &'static str {
    match cause {
        RepairConflictCause::StillMatches => "still_matches",
        RepairConflictCause::SplitsGrapheme => "splits_grapheme",
        RepairConflictCause::ChangesGraphemeSegmentation => "changes_grapheme_segmentation",
        _ => "unknown",
    }
}

fn repair_impact_str(impact: RepairImpact) -> &'static str {
    match impact {
        RepairImpact::Spelling => "spelling",
        RepairImpact::Layout => "layout",
        RepairImpact::DiscardedWhitespace => "discarded-whitespace",
        _ => "unknown",
    }
}

fn matcher_str(matcher: PolicyMatcher) -> &'static str {
    match matcher {
        PolicyMatcher::Rule(rule) => rule.as_str(),
        PolicyMatcher::Repertoire => "repertoire",
        _ => "unknown",
    }
}

fn unit_str(unit: Unit) -> &'static str {
    unit.id()
}

fn finding_kind_str(kind: FindingKind) -> &'static str {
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

fn write_fit_boundary(out: &mut FallibleString, fb: FitBoundary) -> fmt::Result {
    match fb {
        FitBoundary::FitsThrough(offset) => {
            write!(out, "{{\"kind\":\"fits_through\",\"offset\":{offset}}}")
        }
        FitBoundary::NoFit => out.write_str("{\"kind\":\"no_fit\"}"),
        FitBoundary::Unavailable => out.write_str("{\"kind\":\"unavailable\"}"),
        _ => out.write_str("{\"kind\":\"unavailable\"}"),
    }
}

fn write_section_state(out: &mut FallibleString, state: SectionState) -> fmt::Result {
    out.write_char('{')?;
    if let SectionState::Incomplete(ex) = state {
        out.write_str("\"exhaustion\":")?;
        write_str_val(out, exhaustion_str(ex))?;
        out.write_char(',')?;
    }
    out.write_str("\"kind\":")?;
    write_str_val(out, state.id())?;
    out.write_char('}')
}

fn write_counts(out: &mut FallibleString, counts: Option<&Counts>) -> fmt::Result {
    let Some(c) = counts else {
        return out.write_str("null");
    };
    write!(
        out,
        "{{\"bytes\":{},\"graphemes\":{},\"scalars\":{},\"unicode_version\":",
        c.bytes, c.graphemes, c.scalars
    )?;
    write_str_val(out, c.unicode_version)?;
    write!(out, ",\"utf16_units\":{}}}", c.utf16_units)
}

fn write_source_info(out: &mut FallibleString, src: &SourceInfo) -> fmt::Result {
    out.write_str("{\"encoding\":")?;
    write_str_val(out, encoding_str(src.encoding()))?;
    write!(out, ",\"id\":{},\"offset_unit\":", src.id().raw())?;
    write_str_val(out, offset_unit_str(src.offset_unit().into()))?;
    out.write_str(",\"stage\":")?;
    write_str_val(out, stage_str(src.stage()))?;
    out.write_char('}')
}

fn write_limit_report(out: &mut FallibleString, limit: &LimitReport) -> fmt::Result {
    out.write_str("{\"actual\":")?;
    write_opt_u64(out, limit.actual())?;
    out.write_str(",\"fit_boundary\":")?;
    write_fit_boundary(out, limit.fit_boundary())?;
    out.write_str(",\"max\":")?;
    write_opt_u64(out, limit.max())?;
    out.write_str(",\"min\":")?;
    write_opt_u64(out, limit.min())?;
    out.write_str(",\"unit\":")?;
    write_str_val(out, unit_str(limit.unit()))?;
    out.write_char('}')
}

pub(crate) fn serialize_editions_json() -> Result<FallibleString, ()> {
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        out.write_char('[')?;
        for (idx, edition) in Edition::installed().iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"digest\":")?;
            write_str_val(&mut out, edition.digest())?;
            out.write_str(",\"id\":")?;
            write_str_val(&mut out, edition.id())?;
            out.write_char('}')?;
        }
        out.write_char(']')
    })();
    res.map(|()| out).map_err(|_| ())
}

pub(crate) fn serialize_refusal_json(eval: &Evaluation<'static>) -> Result<FallibleString, ()> {
    let Outcome::Refuse(refused) = eval.outcome() else {
        return Err(());
    };
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        let deciding = refused.deciding_refusal();
        let attr = refused.attribution();
        let mut msg = FallibleString::new();
        write!(
            msg,
            "{}",
            refused.reason().describe(eval.policy().edition())
        )?;

        out.write_str("{\"attribution\":")?;
        write_attribution(&mut out, attr)?;
        out.write_str(",\"class\":")?;
        write_str_val(&mut out, refusal_class_str(deciding.class()))?;

        if let RefusalReason::RepairConflict { rule, cause } = refused.reason() {
            out.write_str(",\"conflict\":{\"cause\":")?;
            write_str_val(&mut out, repair_conflict_cause_str(*cause))?;
            out.write_str(",\"rule\":")?;
            write_str_val(&mut out, rule.as_str())?;
            out.write_char('}')?;
        }

        out.write_str(",\"consumed_signature\":")?;
        write_opt_span_pair(&mut out, refused.consumed_signature())?;
        out.write_str(",\"diagnostic_candidate\":")?;
        write_opt_str_val(&mut out, refused.diagnostic_candidate())?;

        if let RefusalReason::InvalidEncoding(failure) = refused.reason() {
            out.write_str(",\"encoding\":")?;
            write_encoding_failure(&mut out, failure)?;
        }

        match refused.reason() {
            RefusalReason::MaxLimitExceeded(v) => {
                write!(out, ",\"limit\":{{\"bound\":{},\"fit_boundary\":", v.max())?;
                write_fit_boundary(&mut out, v.fit_boundary())?;
                write!(out, ",\"over_by\":{},\"unit\":", v.over_by())?;
                write_str_val(&mut out, unit_str(v.unit()))?;
                out.write_char('}')?;
            }
            RefusalReason::MinLimitNotMet(v) => {
                write!(
                    out,
                    ",\"limit\":{{\"actual\":{},\"bound\":{},\"unit\":",
                    v.actual(),
                    v.min()
                )?;
                write_str_val(&mut out, unit_str(v.unit()))?;
                out.write_char('}')?;
            }
            _ => {}
        }

        if let RefusalReason::Rule { matcher, kind } = refused.reason() {
            out.write_str(",\"match_kind\":")?;
            write_str_val(&mut out, finding_kind_str(*kind))?;
            out.write_str(",\"matcher\":")?;
            write_str_val(&mut out, matcher_str(*matcher))?;
        }

        out.write_str(",\"message\":")?;
        write_str_val(&mut out, msg.as_str())?;

        if let RefusalReason::Rule { kind, .. } = refused.reason()
            && let Some(ch) = kind.scalar()
        {
            out.write_str(",\"name\":")?;
            write_scalar_name(&mut out, eval.policy().edition(), Some(ch))?;
            write!(out, ",\"scalar\":{}", u32::from(ch))?;
        }

        write!(out, ",\"source\":{},\"spans\":", deciding.source().raw())?;
        write_attribution_spans_array(&mut out, attr)?;
        out.write_char('}')
    })();
    res.map(|()| out).map_err(|_| ())
}

fn write_ledger_record(out: &mut FallibleString, rec: &RepairRecord) -> fmt::Result {
    let range = rec.pass_input_range();
    let start = u64::try_from(range.start).map_err(|_| fmt::Error)?;
    let end = u64::try_from(range.end).map_err(|_| fmt::Error)?;
    out.write_str("{\"impact\":")?;
    write_str_val(out, repair_impact_str(rec.impact()))?;
    out.write_str(",\"original_attribution\":")?;
    write_attribution(out, rec.attribution())?;
    out.write_str(",\"output_span\":")?;
    write_opt_span_pair(out, rec.final_span())?;
    out.write_str(",\"pass_range\":")?;
    write_span_pair(out, start, end)?;
    out.write_str(",\"replacement\":")?;
    write_str_val(out, rec.replacement())?;
    out.write_str(",\"rule\":")?;
    write_str_val(out, rec.rule().as_str())?;
    out.write_char('}')
}

pub(crate) fn serialize_ledger_json(ledger: &RepairLedger) -> Result<FallibleString, ()> {
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        out.write_char('[')?;
        for (idx, rec) in ledger.records().iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            write_ledger_record(&mut out, rec)?;
        }
        out.write_char(']')
    })();
    res.map(|()| out).map_err(|_| ())
}

pub(crate) fn serialize_report_json(eval: &Evaluation<'static>) -> Result<FallibleString, ()> {
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        let report = eval.report();
        let policy = eval.policy();
        let consumed_signature = match eval.outcome() {
            Outcome::Pass(acc) => acc.consumed_signature(),
            Outcome::Refuse(refused) => refused.consumed_signature(),
            Outcome::Incomplete(_) => None,
        };
        let diagnostic_candidate = match eval.outcome() {
            Outcome::Refuse(refused) => refused.diagnostic_candidate(),
            Outcome::Pass(_) | Outcome::Incomplete(_) => None,
        };
        let outcome_str = match eval.outcome() {
            Outcome::Pass(_) => "pass",
            Outcome::Refuse(_) => "refuse",
            Outcome::Incomplete(_) => "incomplete",
        };
        let digest_buf = policy
            .policy_digest()
            .map(|digest| encode_hex_digest(&digest))
            .transpose()
            .map_err(|()| fmt::Error)?;
        let policy_digest = match digest_buf.as_ref() {
            Some(buf) => Some(std::str::from_utf8(buf).map_err(|_| fmt::Error)?),
            None => None,
        };

        out.write_str("{\"consumed_signature\":")?;
        write_opt_span_pair(&mut out, consumed_signature)?;

        out.write_str(",\"counts\":{\"candidate\":")?;
        write_counts(&mut out, report.candidate_counts())?;
        out.write_str(",\"input\":")?;
        write_counts(&mut out, report.input_counts())?;
        out.write_str(",\"output\":")?;
        write_counts(&mut out, report.output_counts())?;
        out.write_char('}')?;

        out.write_str(",\"counts_state\":")?;
        write_section_state(&mut out, report.counts_state())?;

        out.write_str(",\"diagnostic_candidate\":")?;
        write_opt_str_val(&mut out, diagnostic_candidate)?;

        out.write_str(",\"edit_map_state\":")?;
        write_section_state(&mut out, report.edit_map_state())?;

        out.write_str(",\"findings\":[")?;
        for (idx, f) in report.findings().iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"attribution\":")?;
            write_attribution(&mut out, f.attribution())?;
            out.write_str(",\"decomposition_tag\":")?;
            let tag = match f.kind() {
                FindingKind::StyledCompatibility { tag, .. } => Some(tag.name()),
                _ => None,
            };
            write_opt_str_val(&mut out, tag)?;
            out.write_str(",\"kind\":")?;
            write_str_val(&mut out, finding_kind_str(f.kind()))?;
            out.write_str(",\"matcher\":")?;
            write_str_val(&mut out, matcher_str(f.matcher()))?;
            out.write_str(",\"name\":")?;
            write_scalar_name(&mut out, policy.edition(), f.kind().scalar())?;
            out.write_str(",\"scalar\":")?;
            write_opt_u64(&mut out, f.kind().scalar().map(|c| u64::from(u32::from(c))))?;
            out.write_char('}')?;
        }
        out.write_char(']')?;

        out.write_str(",\"findings_state\":")?;
        write_section_state(&mut out, report.findings_state())?;

        out.write_str(",\"limits\":[")?;
        for (idx, lim) in report.limits().iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            write_limit_report(&mut out, lim)?;
        }
        out.write_char(']')?;

        out.write_str(",\"observations\":[")?;
        for (idx, obs) in report.observations().iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"attribution\":")?;
            write_attribution(&mut out, obs.attribution())?;
            out.write_str(",\"classes\":[")?;
            for (c_idx, cls) in obs.classes().iter().enumerate() {
                if c_idx > 0 {
                    out.write_char(',')?;
                }
                write_str_val(&mut out, cls.name())?;
            }
            out.write_str("],\"kind\":")?;
            write_str_val(&mut out, finding_kind_str(obs.kind()))?;
            out.write_str(",\"name\":")?;
            write_scalar_name(&mut out, policy.edition(), obs.scalar())?;
            out.write_str(",\"scalar\":")?;
            write_opt_u64(&mut out, obs.scalar().map(|c| u64::from(u32::from(c))))?;
            out.write_char('}')?;
        }
        out.write_char(']')?;

        out.write_str(",\"observations_state\":")?;
        write_section_state(&mut out, report.observations_state())?;

        write!(
            out,
            ",\"omitted_findings\":{},\"omitted_observations\":{},\"outcome\":",
            report.omitted_findings(),
            report.omitted_observations()
        )?;
        write_str_val(&mut out, outcome_str)?;

        out.write_str(",\"policy\":{\"edition\":")?;
        write_str_val(&mut out, policy.edition().id())?;
        out.write_str(",\"edition_digest\":")?;
        write_str_val(&mut out, policy.edition_digest())?;
        out.write_str(",\"field\":")?;
        write_opt_str_val(&mut out, policy.field().map(|f| f.as_str()))?;
        out.write_str(",\"policy_digest\":")?;
        write_opt_str_val(&mut out, policy_digest)?;
        out.write_char('}')?;

        out.write_str(",\"sources\":[")?;
        for (idx, src) in report.sources().iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            write_source_info(&mut out, src)?;
        }
        out.write_char(']')?;

        out.write_str(",\"usage\":")?;
        write_usage(&mut out, report.usage())?;
        out.write_char('}')
    })();
    res.map(|()| out).map_err(|_| ())
}

fn write_usage(out: &mut FallibleString, u: ExecutionUsage) -> fmt::Result {
    write!(
        out,
        "{{\"input_bytes\":{},\"live_optional_storage_bytes\":{},\"live_working_storage_bytes\":{},\"optional_work\":{},\"output_bytes\":{},\"peak_optional_storage_bytes\":{},\"peak_working_storage_bytes\":{},\"work\":{}}}",
        u.input_bytes(),
        u.live_optional_storage_bytes(),
        u.live_working_storage_bytes(),
        u.optional_work(),
        u.output_bytes(),
        u.peak_optional_storage_bytes(),
        u.peak_working_storage_bytes(),
        u.work()
    )
}

fn write_encoding_failure(out: &mut FallibleString, failure: &EncodingFailure) -> fmt::Result {
    out.write_str("{\"kind\":")?;
    write_str_val(out, encoding_error_kind_str(failure.kind()))?;
    write!(
        out,
        ",\"source\":{},\"span\":",
        failure.span().source().raw()
    )?;
    write_span_pair(out, failure.span().start(), failure.span().end())?;
    out.write_char('}')
}

/// `{"counts":[{"scalars":N,"scripts":[{"code":"Thai","name":"Thai"}]}],"edition":...,
/// "encoding":null,"exhaustion":null,"outcome":"complete","usage":{...}}`. A refused or cut-off
/// call has no counts and no usage, with `encoding` or `exhaustion` saying why.
pub(crate) fn serialize_scripts_json(
    edition: Edition,
    outcome: &ScriptsOutcome,
) -> Result<FallibleString, ()> {
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        out.write_str("{\"counts\":[")?;
        if let ScriptsOutcome::Complete(report) = outcome {
            for (idx, count) in report.counts().iter().enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                write!(out, "{{\"scalars\":{},\"scripts\":[", count.scalars())?;
                for (s_idx, script) in count.scripts().iter().enumerate() {
                    if s_idx > 0 {
                        out.write_char(',')?;
                    }
                    out.write_str("{\"code\":")?;
                    write_str_val(&mut out, script.code())?;
                    out.write_str(",\"name\":")?;
                    write_str_val(&mut out, script.name())?;
                    out.write_char('}')?;
                }
                out.write_str("]}")?;
            }
        }
        out.write_str("],\"edition\":")?;
        write_str_val(&mut out, edition.id())?;
        out.write_str(",\"encoding\":")?;
        match outcome {
            ScriptsOutcome::InvalidEncoding(failure) => write_encoding_failure(&mut out, failure)?,
            _ => out.write_str("null")?,
        }
        out.write_str(",\"exhaustion\":")?;
        match outcome {
            ScriptsOutcome::Incomplete(ex) => write_str_val(&mut out, exhaustion_str(*ex))?,
            _ => out.write_str("null")?,
        }
        out.write_str(",\"outcome\":")?;
        write_str_val(
            &mut out,
            match outcome {
                ScriptsOutcome::Complete(_) => "complete",
                ScriptsOutcome::InvalidEncoding(_) => "invalid-encoding",
                ScriptsOutcome::Incomplete(_) => "incomplete",
            },
        )?;
        out.write_str(",\"usage\":")?;
        match outcome {
            ScriptsOutcome::Complete(report) => write_usage(&mut out, report.usage())?,
            _ => out.write_str("null")?,
        }
        out.write_char('}')
    })();
    res.map(|()| out).map_err(|_| ())
}
