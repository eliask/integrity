//! Portable semantic (`core@1`) and accounting (`text-policy-accounting-v1`) conformance runner.
#![forbid(unsafe_code)]

use std::fmt;

use bounded_unicode::{Edition, Meter};
use text_policy::{
    ACCOUNTING_EDITION, AdmissionRequirements, Attribution, Budget, DecidingTarget, EditMap,
    EncodingErrorKind, Execution, Exhaustion, FindingKind, FitBoundary, IngressDecode, Input,
    Offset, OffsetUnit, Outcome, ParseLimits, PolicyMatcher, PolicySpec, Profile, ProjectedSpan,
    RawReplayRecord, RefusalClass, RefusalReason, RepairConflictCause, RepairImpact, RepairLedger,
    ReportOptions, RuleId, SectionState, SourceEncoding, SourceId, Span, SpanSet, Unit, Workspace,
    decode_ingress, inspect_input,
};

const ORIG: SourceId = SourceId::new(1);

fn ensure(cond: bool, msg: impl FnOnce() -> String) -> Result<(), String> {
    if cond { Ok(()) } else { Err(msg()) }
}

fn ensure_eq<T: PartialEq + fmt::Debug>(actual: &T, expected: &T, ctx: &str) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{ctx}: expected {expected:?}, got {actual:?}"))
    }
}

fn ensure_ne<T: PartialEq + fmt::Debug>(left: &T, right: &T, ctx: &str) -> Result<(), String> {
    if left != right {
        Ok(())
    } else {
        Err(format!("{ctx}: expected distinct values, both {left:?}"))
    }
}

fn vector_parse_limits() -> ParseLimits {
    ParseLimits::new(8 * 1024 * 1024, 32, 100_000, 200_000)
}

fn large_semantic_budget() -> Budget {
    Budget::for_max_input(65_536)
}

fn full_report_options() -> ReportOptions {
    ReportOptions::new()
        .counts(true)
        .findings(64)
        .observations(64)
        .refused_candidate(true)
        .edit_map(true)
}

fn minimal_report_options() -> ReportOptions {
    ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false)
        .edit_map(false)
}

struct TestMeter {
    remaining: u64,
}

#[derive(Debug)]
struct MeterExhausted;

impl Meter for TestMeter {
    type Error = MeterExhausted;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        self.remaining = self.remaining.checked_sub(units).ok_or(MeterExhausted)?;
        Ok(())
    }
}

fn jcs_obj<'a>(
    val: &'a text_policy::JcsValue,
    ctx: &str,
) -> Result<&'a text_policy::JcsObject, String> {
    val.as_object()
        .ok_or_else(|| format!("{ctx}: expected JSON object"))
}

fn jcs_arr<'a>(
    val: &'a text_policy::JcsValue,
    ctx: &str,
) -> Result<&'a [text_policy::JcsValue], String> {
    val.as_array()
        .ok_or_else(|| format!("{ctx}: expected JSON array"))
}

fn jcs_field<'a>(
    obj: &'a text_policy::JcsObject,
    key: &str,
    ctx: &str,
) -> Result<&'a text_policy::JcsValue, String> {
    obj.get(key)
        .ok_or_else(|| format!("{ctx}: missing field {key:?}"))
}

fn jcs_str<'a>(obj: &'a text_policy::JcsObject, key: &str, ctx: &str) -> Result<&'a str, String> {
    jcs_field(obj, key, ctx)?
        .as_str()
        .ok_or_else(|| format!("{ctx}.{key}: expected string"))
}

fn jcs_u64(obj: &text_policy::JcsObject, key: &str, ctx: &str) -> Result<u64, String> {
    jcs_field(obj, key, ctx)?
        .as_u64()
        .ok_or_else(|| format!("{ctx}.{key}: expected integer"))
}

fn jcs_bool(obj: &text_policy::JcsObject, key: &str, ctx: &str) -> Result<bool, String> {
    match jcs_field(obj, key, ctx)? {
        text_policy::JcsValue::Bool(b) => Ok(*b),
        _ => Err(format!("{ctx}.{key}: expected boolean")),
    }
}

fn jcs_opt_u64(obj: &text_policy::JcsObject, key: &str, ctx: &str) -> Result<Option<u64>, String> {
    match jcs_field(obj, key, ctx)? {
        text_policy::JcsValue::Null => Ok(None),
        text_policy::JcsValue::Integer(n) => Ok(Some(n.value())),
        _ => Err(format!("{ctx}.{key}: expected integer or null")),
    }
}

fn contains_key_recursive(val: &text_policy::JcsValue, target: &str) -> bool {
    match val {
        text_policy::JcsValue::Array(items) => items
            .iter()
            .any(|item| contains_key_recursive(item, target)),
        text_policy::JcsValue::Object(obj) => obj
            .iter()
            .any(|(k, v)| k == target || contains_key_recursive(v, target)),
        _ => false,
    }
}

fn parse_span(val: &text_policy::JcsValue, source: SourceId, ctx: &str) -> Result<Span, String> {
    let arr = jcs_arr(val, ctx)?;
    ensure_eq(&arr.len(), &2, ctx)?;
    let start = arr
        .first()
        .and_then(text_policy::JcsValue::as_u64)
        .ok_or_else(|| format!("{ctx}[0]: expected u64"))?;
    let end = arr
        .get(1)
        .and_then(text_policy::JcsValue::as_u64)
        .ok_or_else(|| format!("{ctx}[1]: expected u64"))?;
    Span::new(source, start, end).ok_or_else(|| format!("{ctx}: invalid span [{start}, {end})"))
}

fn parse_opt_span(
    val: &text_policy::JcsValue,
    source: SourceId,
    ctx: &str,
) -> Result<Option<Span>, String> {
    match val {
        text_policy::JcsValue::Null => Ok(None),
        _ => parse_span(val, source, ctx).map(Some),
    }
}

fn parse_range_usize(
    val: &text_policy::JcsValue,
    ctx: &str,
) -> Result<std::ops::Range<usize>, String> {
    let arr = jcs_arr(val, ctx)?;
    ensure_eq(&arr.len(), &2, ctx)?;
    let start_u64 = arr
        .first()
        .and_then(text_policy::JcsValue::as_u64)
        .ok_or_else(|| format!("{ctx}[0]: expected u64"))?;
    let end_u64 = arr
        .get(1)
        .and_then(text_policy::JcsValue::as_u64)
        .ok_or_else(|| format!("{ctx}[1]: expected u64"))?;
    let start = usize::try_from(start_u64).map_err(|_| format!("{ctx}: start overflows usize"))?;
    let end = usize::try_from(end_u64).map_err(|_| format!("{ctx}: end overflows usize"))?;
    Ok(start..end)
}

fn parse_attribution(
    val: &text_policy::JcsValue,
    source: SourceId,
    ctx: &str,
) -> Result<Attribution, String> {
    let obj = jcs_obj(val, ctx)?;
    match jcs_str(obj, "kind", ctx)? {
        "exact" => {
            let span = parse_span(jcs_field(obj, "span", ctx)?, source, ctx)?;
            Ok(Attribution::Exact(span))
        }
        "covering" => {
            let span = parse_span(jcs_field(obj, "span", ctx)?, source, ctx)?;
            Ok(Attribution::Covering(span))
        }
        "disjoint" => {
            let arr = jcs_arr(jcs_field(obj, "spans", ctx)?, ctx)?;
            let mut spans = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                spans.push(parse_span(item, source, &format!("{ctx}.spans[{idx}]"))?);
            }
            let set =
                SpanSet::new(spans).ok_or_else(|| format!("{ctx}: invalid disjoint SpanSet"))?;
            Ok(Attribution::Disjoint(set))
        }
        "unavailable" => Ok(Attribution::Unavailable),
        other => Err(format!("{ctx}: unknown attribution kind {other:?}")),
    }
}

fn parse_encoding(s: &str, ctx: &str) -> Result<SourceEncoding, String> {
    match s {
        "utf-8" => Ok(SourceEncoding::Utf8),
        "utf-16le" => Ok(SourceEncoding::Utf16Le),
        "utf-16be" => Ok(SourceEncoding::Utf16Be),
        "utf-16-native" => Ok(SourceEncoding::Utf16Native),
        other => Err(format!("{ctx}: unknown encoding {other:?}")),
    }
}

fn parse_offset_unit(s: &str, ctx: &str) -> Result<OffsetUnit, String> {
    match s {
        "bytes" => Ok(OffsetUnit::Bytes),
        "utf16-units" => Ok(OffsetUnit::Utf16Units),
        other => Err(format!("{ctx}: unknown offset_unit {other:?}")),
    }
}

fn parse_impact(s: &str, ctx: &str) -> Result<RepairImpact, String> {
    match s {
        "spelling" => Ok(RepairImpact::Spelling),
        "layout" => Ok(RepairImpact::Layout),
        "discarded-whitespace" => Ok(RepairImpact::DiscardedWhitespace),
        other => Err(format!("{ctx}: unknown impact {other:?}")),
    }
}

fn parse_unit(s: &str, ctx: &str) -> Result<Unit, String> {
    s.parse::<Unit>()
        .map_err(|_| format!("{ctx}: unknown unit {s:?}"))
}

fn parse_rule_id(s: &str, ctx: &str) -> Result<RuleId, String> {
    RuleId::from_id(s).ok_or_else(|| format!("{ctx}: unknown rule ID {s:?}"))
}

fn parse_conflict_cause(s: &str, ctx: &str) -> Result<RepairConflictCause, String> {
    match s {
        "changes_grapheme_segmentation" => Ok(RepairConflictCause::ChangesGraphemeSegmentation),
        "splits_grapheme" => Ok(RepairConflictCause::SplitsGrapheme),
        "still_matches" => Ok(RepairConflictCause::StillMatches),
        other => Err(format!("{ctx}: unknown conflict cause {other:?}")),
    }
}

fn parse_encoding_error_kind(s: &str, ctx: &str) -> Result<EncodingErrorKind, String> {
    match s {
        "invalid_utf8" => Ok(EncodingErrorKind::InvalidUtf8),
        "unpaired_high_surrogate" => Ok(EncodingErrorKind::UnpairedHighSurrogate),
        "unpaired_low_surrogate" => Ok(EncodingErrorKind::UnpairedLowSurrogate),
        "odd_utf16_byte_length" => Ok(EncodingErrorKind::OddUtf16ByteLength),
        other => Err(format!("{ctx}: unknown encoding error kind {other:?}")),
    }
}

fn parse_exhaustion(s: &str, ctx: &str) -> Result<Exhaustion, String> {
    match s {
        "input_bytes" => Ok(Exhaustion::InputBytes),
        "output_bytes" => Ok(Exhaustion::OutputBytes),
        "working_storage" => Ok(Exhaustion::WorkingStorage),
        "work" => Ok(Exhaustion::Work),
        "cancelled" => Ok(Exhaustion::Cancelled),
        "allocation_failed" => Ok(Exhaustion::AllocationFailed),
        "internal" => Ok(Exhaustion::Internal),
        other => Err(format!("{ctx}: unknown exhaustion {other:?}")),
    }
}

enum OwnedInput {
    Str(String),
    Utf8Bytes(Vec<u8>),
    Utf16LeBytes(Vec<u8>),
    Utf16BeBytes(Vec<u8>),
    Utf16Units(Vec<u16>),
}

impl OwnedInput {
    fn from_jcs(val: &text_policy::JcsValue, ctx: &str) -> Result<Self, String> {
        let obj = jcs_obj(val, ctx)?;
        match jcs_str(obj, "kind", ctx)? {
            "str" => Ok(Self::Str(jcs_str(obj, "text", ctx)?.to_owned())),
            "repeat_str" => {
                let unit = jcs_str(obj, "unit", ctx)?;
                let count = usize::try_from(jcs_u64(obj, "count", ctx)?)
                    .map_err(|_| format!("{ctx}.count overflows usize"))?;
                Ok(Self::Str(unit.repeat(count)))
            }
            "utf8_bytes" => Ok(Self::Utf8Bytes(parse_byte_vec(
                jcs_field(obj, "bytes", ctx)?,
                ctx,
            )?)),
            "utf16le_bytes" => Ok(Self::Utf16LeBytes(parse_byte_vec(
                jcs_field(obj, "bytes", ctx)?,
                ctx,
            )?)),
            "utf16be_bytes" => Ok(Self::Utf16BeBytes(parse_byte_vec(
                jcs_field(obj, "bytes", ctx)?,
                ctx,
            )?)),
            "utf16_units" => Ok(Self::Utf16Units(parse_u16_vec(
                jcs_field(obj, "units", ctx)?,
                ctx,
            )?)),
            other => Err(format!("{ctx}: unknown input kind {other:?}")),
        }
    }

    fn as_input(&self) -> Input<'_> {
        match self {
            Self::Str(s) => Input::str(s.as_str()),
            Self::Utf8Bytes(b) => Input::utf8_bytes(b.as_slice()),
            Self::Utf16LeBytes(b) => Input::utf16_le_bytes(b.as_slice()),
            Self::Utf16BeBytes(b) => Input::utf16_be_bytes(b.as_slice()),
            Self::Utf16Units(u) => Input::utf16_units(u.as_slice()),
        }
    }
}

fn parse_byte_vec(val: &text_policy::JcsValue, ctx: &str) -> Result<Vec<u8>, String> {
    let arr = jcs_arr(val, ctx)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let n = item
            .as_u64()
            .ok_or_else(|| format!("{ctx}[{idx}]: expected integer"))?;
        let byte = u8::try_from(n).map_err(|_| format!("{ctx}[{idx}]: {n} out of u8 range"))?;
        out.push(byte);
    }
    Ok(out)
}

fn parse_u16_vec(val: &text_policy::JcsValue, ctx: &str) -> Result<Vec<u16>, String> {
    let arr = jcs_arr(val, ctx)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let n = item
            .as_u64()
            .ok_or_else(|| format!("{ctx}[{idx}]: expected integer"))?;
        let unit = u16::try_from(n).map_err(|_| format!("{ctx}[{idx}]: {n} out of u16 range"))?;
        out.push(unit);
    }
    Ok(out)
}

fn load_profile_from_jcs(policy_val: &text_policy::JcsValue, ctx: &str) -> Result<Profile, String> {
    let canonical = policy_val.to_canonical_string();
    let spec = PolicySpec::parse(canonical.as_bytes())
        .map_err(|err| format!("{ctx}: PolicySpec::parse failed: {err}"))?;
    let profile = Profile::from_policy_doc(canonical.as_bytes())
        .map_err(|err| format!("{ctx}: Profile::from_policy_doc failed: {err}"))?;
    let effective = profile
        .effective_policy()
        .map_err(|err| format!("{ctx}: effective_policy failed: {err}"))?;
    let reparsed_spec = PolicySpec::parse(effective.as_bytes())
        .map_err(|err| format!("{ctx}: re-parse effective_policy failed: {err}"))?;
    let reparsed_profile = Profile::from_policy_doc(effective.as_bytes())
        .map_err(|err| format!("{ctx}: reload effective_policy failed: {err}"))?;
    ensure_eq(&reparsed_spec.is_compact(), &false, ctx)?;
    ensure_eq(
        &profile.policy_digest(),
        &reparsed_profile.policy_digest(),
        &format!("{ctx}.effective_policy_digest"),
    )?;
    if !spec.is_compact() {
        ensure_eq(&effective, &canonical, &format!("{ctx}.expanded_roundtrip"))?;
    }
    Ok(profile)
}

fn parse_budget(val: &text_policy::JcsValue, ctx: &str) -> Result<Budget, String> {
    let obj = jcs_obj(val, ctx)?;
    let mut budget = Budget::new()
        .with_input_bytes(jcs_u64(obj, "input_bytes", ctx)?)
        .with_output_bytes(jcs_u64(obj, "output_bytes", ctx)?)
        .with_work(jcs_u64(obj, "work", ctx)?);
    if let Some(ws) = jcs_opt_u64(obj, "working_storage_bytes", ctx)? {
        budget = budget.with_working_storage_bytes(ws);
    }
    if let Some(ow) = jcs_opt_u64(obj, "optional_work", ctx)? {
        budget = budget.with_optional_work(ow);
    }
    if let Some(os) = jcs_opt_u64(obj, "optional_storage_bytes", ctx)? {
        budget = budget.with_optional_storage_bytes(os);
    }
    Ok(budget)
}

fn parse_report_options(val: &text_policy::JcsValue, ctx: &str) -> Result<ReportOptions, String> {
    let obj = jcs_obj(val, ctx)?;
    let findings = usize::try_from(jcs_u64(obj, "findings", ctx)?)
        .map_err(|_| format!("{ctx}.findings overflows usize"))?;
    let observations = usize::try_from(jcs_u64(obj, "observations", ctx)?)
        .map_err(|_| format!("{ctx}.observations overflows usize"))?;
    Ok(ReportOptions::new()
        .counts(jcs_bool(obj, "counts", ctx)?)
        .findings(findings)
        .observations(observations)
        .refused_candidate(jcs_bool(obj, "refused_candidate", ctx)?)
        .edit_map(jcs_bool(obj, "edit_map", ctx)?))
}

fn verify_pass_expectations(
    profile: &Profile,
    input: Input<'_>,
    ev: &text_policy::Evaluation<'_>,
    expected: &text_policy::JcsObject,
    ctx: &str,
) -> Result<(), String> {
    let acc = ev
        .accepted()
        .ok_or_else(|| format!("{ctx}: expected Pass, got {:?}", ev.outcome()))?;
    let expected_output = jcs_str(expected, "output", ctx)?;
    ensure_eq(&acc.as_str(), &expected_output, &format!("{ctx}.output"))?;

    let expected_sig = parse_opt_span(
        jcs_field(expected, "consumed_signature", ctx)?,
        ORIG,
        &format!("{ctx}.consumed_signature"),
    )?;
    ensure_eq(
        &acc.consumed_signature(),
        &expected_sig,
        &format!("{ctx}.consumed_signature"),
    )?;

    if let Some(source_val) = expected.get("source") {
        let source_obj = jcs_obj(source_val, &format!("{ctx}.source"))?;
        let first_src = ev
            .report()
            .sources()
            .first()
            .ok_or_else(|| format!("{ctx}: missing original SourceInfo"))?;
        let exp_enc = parse_encoding(
            jcs_str(source_obj, "encoding", &format!("{ctx}.source"))?,
            ctx,
        )?;
        let exp_unit = parse_offset_unit(
            jcs_str(source_obj, "offset_unit", &format!("{ctx}.source"))?,
            ctx,
        )?;
        ensure_eq(&first_src.encoding(), &exp_enc, &format!("{ctx}.encoding"))?;
        ensure_eq(
            &first_src.offset_unit(),
            &exp_unit,
            &format!("{ctx}.offset_unit"),
        )?;
    }

    let edit_map = acc
        .edit_map()
        .ok_or_else(|| format!("{ctx}: expected EditMap in full report"))?;
    let out_id = edit_map.output_source().id();

    let expected_ledger = jcs_arr(
        jcs_field(expected, "ledger", ctx)?,
        &format!("{ctx}.ledger"),
    )?;
    ensure_eq(
        &acc.ledger().len(),
        &expected_ledger.len(),
        &format!("{ctx}.ledger.len"),
    )?;

    for (idx, (actual_rec, exp_val)) in acc
        .ledger()
        .records()
        .iter()
        .zip(expected_ledger.iter())
        .enumerate()
    {
        let rctx = format!("{ctx}.ledger[{idx}]");
        let exp_obj = jcs_obj(exp_val, &rctx)?;
        let exp_rule = parse_rule_id(jcs_str(exp_obj, "rule", &rctx)?, &rctx)?;
        let exp_impact = parse_impact(jcs_str(exp_obj, "impact", &rctx)?, &rctx)?;
        let exp_range = parse_range_usize(jcs_field(exp_obj, "pass_input_range", &rctx)?, &rctx)?;
        let exp_repl = jcs_str(exp_obj, "replacement", &rctx)?;
        let exp_attr = parse_attribution(jcs_field(exp_obj, "attribution", &rctx)?, ORIG, &rctx)?;
        let exp_final = parse_opt_span(jcs_field(exp_obj, "final_span", &rctx)?, out_id, &rctx)?;

        ensure_eq(&actual_rec.rule(), &exp_rule, &format!("{rctx}.rule"))?;
        ensure_eq(&actual_rec.impact(), &exp_impact, &format!("{rctx}.impact"))?;
        ensure_eq(
            &actual_rec.pass_input_range(),
            &exp_range,
            &format!("{rctx}.pass_input_range"),
        )?;
        ensure_eq(
            &actual_rec.replacement(),
            &exp_repl,
            &format!("{rctx}.replacement"),
        )?;
        ensure_eq(
            actual_rec.attribution(),
            &exp_attr,
            &format!("{rctx}.attribution"),
        )?;
        ensure_eq(
            &actual_rec.final_span(),
            &exp_final,
            &format!("{rctx}.final_span"),
        )?;
    }

    // Verify canonical ledger replay against decoded x.
    let resolved = profile.resolved_policy();
    let decoded = match decode_ingress(
        input,
        resolved.ingress(),
        ORIG,
        SourceId::new(2),
        large_semantic_budget(),
    ) {
        IngressDecode::Decoded(d) => d,
        other => {
            return Err(format!(
                "{ctx}: decode_ingress failed for passing case: {other:?}"
            ));
        }
    };
    let replayed = acc
        .ledger()
        .replay(decoded.text(), resolved)
        .map_err(|err| format!("{ctx}: RepairLedger::replay failed: {err}"))?;
    ensure_eq(
        &replayed.as_str(),
        &expected_output,
        &format!("{ctx}.replay"),
    )?;

    let raw_records: Vec<RawReplayRecord> = acc.ledger().records().iter().map(Into::into).collect();
    let replayed_raw = RepairLedger::replay_raw(&raw_records, decoded.text(), resolved)
        .map_err(|err| format!("{ctx}: RepairLedger::replay_raw failed: {err}"))?;
    ensure_eq(
        &replayed_raw.as_str(),
        &expected_output,
        &format!("{ctx}.replay_raw"),
    )?;

    if let Some(proj_val) = expected.get("edit_map_projections") {
        verify_edit_map_projections(edit_map, out_id, jcs_arr(proj_val, ctx)?, ctx)?;
    }

    if let Some(attr_val) = expected.get("output_attributions") {
        verify_output_attributions(edit_map, jcs_arr(attr_val, ctx)?, ctx)?;
    }

    Ok(())
}

fn verify_edit_map_projections(
    edit_map: &EditMap,
    out_id: SourceId,
    projections: &[text_policy::JcsValue],
    ctx: &str,
) -> Result<(), String> {
    let mut meter = TestMeter { remaining: 1_000 };
    for (idx, item) in projections.iter().enumerate() {
        let pctx = format!("{ctx}.edit_map_projections[{idx}]");
        let obj = jcs_obj(item, &pctx)?;
        let orig_span = parse_span(jcs_field(obj, "original", &pctx)?, ORIG, &pctx)?;
        let projected = edit_map
            .project_span(orig_span, &mut meter)
            .map_err(|err| format!("{pctx}: project_span meter failed: {err:?}"))?;
        let exp_obj = jcs_obj(jcs_field(obj, "expected", &pctx)?, &pctx)?;
        match jcs_str(exp_obj, "kind", &pctx)? {
            "exact" => {
                let exp_span = parse_span(jcs_field(exp_obj, "span", &pctx)?, out_id, &pctx)?;
                ensure_eq(&projected, &ProjectedSpan::Exact(exp_span), &pctx)?;
            }
            "ambiguous" => {
                let exp_span = parse_span(jcs_field(exp_obj, "covering", &pctx)?, out_id, &pctx)?;
                ensure_eq(
                    &projected,
                    &ProjectedSpan::Ambiguous { covering: exp_span },
                    &pctx,
                )?;
            }
            other => return Err(format!("{pctx}: unsupported projection kind {other:?}")),
        }
    }
    Ok(())
}

fn verify_output_attributions(
    edit_map: &EditMap,
    checks: &[text_policy::JcsValue],
    ctx: &str,
) -> Result<(), String> {
    for (idx, item) in checks.iter().enumerate() {
        let actx = format!("{ctx}.output_attributions[{idx}]");
        let obj = jcs_obj(item, &actx)?;
        let range = parse_range_usize(jcs_field(obj, "output", &actx)?, &actx)?;
        let start = Offset::try_from(range.start).map_err(|_| format!("{actx}: start overflow"))?;
        let end = Offset::try_from(range.end).map_err(|_| format!("{actx}: end overflow"))?;
        let actual = edit_map.attribute_output_range(start, end);
        let exp = parse_attribution(jcs_field(obj, "expected", &actx)?, ORIG, &actx)?;
        ensure_eq(&actual, &exp, &actx)?;
    }
    Ok(())
}

fn verify_refuse_expectations(
    ev: &text_policy::Evaluation<'_>,
    expected: &text_policy::JcsObject,
    ctx: &str,
) -> Result<(), String> {
    ensure(ev.accepted().is_none(), || {
        format!("{ctx}: accepted() must be None on Refuse")
    })?;
    let Outcome::Refuse(refused) = ev.outcome() else {
        return Err(format!("{ctx}: expected Refuse, got {:?}", ev.outcome()));
    };

    let dr_obj = jcs_obj(
        jcs_field(expected, "deciding_refusal", ctx)?,
        &format!("{ctx}.deciding_refusal"),
    )?;
    let exp_class_str = jcs_str(dr_obj, "class", &format!("{ctx}.deciding_refusal"))?;
    let (exp_class, exp_target, exp_kind_check) = match exp_class_str {
        "rule" => {
            let matcher_str = jcs_str(dr_obj, "matcher", ctx)?;
            let target = if matcher_str == "repertoire" {
                DecidingTarget::Repertoire
            } else {
                DecidingTarget::Rule(parse_rule_id(matcher_str, ctx)?)
            };
            (RefusalClass::Rule, target, "rule")
        }
        "repair_conflict" => {
            let cause = parse_conflict_cause(jcs_str(dr_obj, "cause", ctx)?, ctx)?;
            let rule = parse_rule_id(jcs_str(dr_obj, "rule", ctx)?, ctx)?;
            (
                RefusalClass::RepairConflict(cause),
                DecidingTarget::Rule(rule),
                "repair_conflict",
            )
        }
        "max_limit_exceeded" => {
            let lim_obj = jcs_obj(jcs_field(dr_obj, "limit", ctx)?, ctx)?;
            let unit = parse_unit(jcs_str(lim_obj, "unit", ctx)?, ctx)?;
            let bound = jcs_u64(lim_obj, "bound", ctx)?;
            (
                RefusalClass::MaxLimitExceeded,
                DecidingTarget::MaxLimit { unit, bound },
                "max_limit_exceeded",
            )
        }
        "min_limit_not_met" => {
            let lim_obj = jcs_obj(jcs_field(dr_obj, "limit", ctx)?, ctx)?;
            let unit = parse_unit(jcs_str(lim_obj, "unit", ctx)?, ctx)?;
            let bound = jcs_u64(lim_obj, "bound", ctx)?;
            (
                RefusalClass::MinLimitNotMet,
                DecidingTarget::MinLimit { unit, bound },
                "min_limit_not_met",
            )
        }
        "invalid_encoding" => (
            RefusalClass::InvalidEncoding,
            DecidingTarget::Absent,
            "invalid_encoding",
        ),
        other => return Err(format!("{ctx}: unknown deciding_refusal class {other:?}")),
    };

    ensure_eq(
        &refused.deciding_refusal().class(),
        &exp_class,
        &format!("{ctx}.deciding_refusal.class"),
    )?;
    ensure_eq(
        refused.deciding_refusal().target(),
        &exp_target,
        &format!("{ctx}.deciding_refusal.target"),
    )?;
    ensure_eq(
        &refused.deciding_refusal().source(),
        &ORIG,
        &format!("{ctx}.deciding_refusal.source"),
    )?;

    let exp_attr = parse_attribution(jcs_field(expected, "attribution", ctx)?, ORIG, ctx)?;
    ensure_eq(
        refused.attribution(),
        &exp_attr,
        &format!("{ctx}.attribution"),
    )?;

    if let Some(sig_val) = expected.get("consumed_signature") {
        let exp_sig = parse_opt_span(sig_val, ORIG, &format!("{ctx}.consumed_signature"))?;
        ensure_eq(
            &refused.consumed_signature(),
            &exp_sig,
            &format!("{ctx}.consumed_signature"),
        )?;
    }

    if let Some(source_val) = expected.get("source") {
        let source_obj = jcs_obj(source_val, &format!("{ctx}.source"))?;
        let first_src = ev
            .report()
            .sources()
            .first()
            .ok_or_else(|| format!("{ctx}: missing original SourceInfo"))?;
        let exp_enc = parse_encoding(
            jcs_str(source_obj, "encoding", &format!("{ctx}.source"))?,
            ctx,
        )?;
        let exp_unit = parse_offset_unit(
            jcs_str(source_obj, "offset_unit", &format!("{ctx}.source"))?,
            ctx,
        )?;
        ensure_eq(&first_src.encoding(), &exp_enc, &format!("{ctx}.encoding"))?;
        ensure_eq(
            &first_src.offset_unit(),
            &exp_unit,
            &format!("{ctx}.offset_unit"),
        )?;
    }

    match (exp_kind_check, refused.reason()) {
        ("rule", RefusalReason::Rule { matcher, kind }) => {
            let expected_matcher = match &exp_target {
                DecidingTarget::Repertoire => PolicyMatcher::Repertoire,
                DecidingTarget::Rule(r) => PolicyMatcher::Rule(*r),
                _ => return Err(format!("{ctx}: internal target mismatch")),
            };
            ensure_eq(matcher, &expected_matcher, &format!("{ctx}.reason.matcher"))?;
            if let Some(mk) = expected.get("match_kind") {
                let mk_str = mk
                    .as_str()
                    .ok_or_else(|| format!("{ctx}.match_kind: expected string"))?;
                if mk_str == "crlf" {
                    ensure_eq(kind, &FindingKind::CrLf, &format!("{ctx}.reason.kind"))?;
                } else {
                    return Err(format!("{ctx}: unknown match_kind {mk_str:?}"));
                }
            }
        }
        ("repair_conflict", RefusalReason::RepairConflict { rule, cause }) => {
            let expected_rule = match &exp_target {
                DecidingTarget::Rule(r) => *r,
                _ => return Err(format!("{ctx}: internal rule target mismatch")),
            };
            let expected_cause = match exp_class {
                RefusalClass::RepairConflict(c) => c,
                _ => return Err(format!("{ctx}: internal conflict class mismatch")),
            };
            ensure_eq(rule, &expected_rule, &format!("{ctx}.reason.rule"))?;
            ensure_eq(cause, &expected_cause, &format!("{ctx}.reason.cause"))?;
        }
        ("max_limit_exceeded", RefusalReason::MaxLimitExceeded(v)) => {
            let DecidingTarget::MaxLimit { unit, bound } = exp_target else {
                return Err(format!("{ctx}: internal limit target mismatch"));
            };
            ensure_eq(&v.unit(), &unit, &format!("{ctx}.max_limit.unit"))?;
            ensure_eq(&v.max(), &bound, &format!("{ctx}.max_limit.max"))?;
            if let Some(over_val) = expected.get("over_by") {
                let over = over_val
                    .as_u64()
                    .ok_or_else(|| format!("{ctx}.over_by: expected u64"))?;
                ensure_eq(&v.over_by(), &over, &format!("{ctx}.over_by"))?;
            }
            if let Some(fb_val) = expected.get("fit_boundary") {
                let fb_obj = jcs_obj(fb_val, &format!("{ctx}.fit_boundary"))?;
                let exp_fb = match jcs_str(fb_obj, "kind", &format!("{ctx}.fit_boundary"))? {
                    "fits_through" => FitBoundary::FitsThrough(jcs_u64(fb_obj, "offset", ctx)?),
                    "no_fit" => FitBoundary::NoFit,
                    "unavailable" => FitBoundary::Unavailable,
                    other => return Err(format!("{ctx}: unknown fit_boundary {other:?}")),
                };
                ensure_eq(&v.fit_boundary(), &exp_fb, &format!("{ctx}.fit_boundary"))?;
            }
        }
        ("min_limit_not_met", RefusalReason::MinLimitNotMet(v)) => {
            let DecidingTarget::MinLimit { unit, bound } = exp_target else {
                return Err(format!("{ctx}: internal min limit target mismatch"));
            };
            ensure_eq(&v.unit(), &unit, &format!("{ctx}.min_limit.unit"))?;
            ensure_eq(&v.min(), &bound, &format!("{ctx}.min_limit.min"))?;
            if let Some(actual_val) = expected.get("actual") {
                let actual = actual_val
                    .as_u64()
                    .ok_or_else(|| format!("{ctx}.actual: expected u64"))?;
                ensure_eq(&v.actual(), &actual, &format!("{ctx}.actual"))?;
            }
        }
        ("invalid_encoding", RefusalReason::InvalidEncoding(failure)) => {
            if let Some(kind_val) = expected.get("encoding_error_kind") {
                let kind_str = kind_val
                    .as_str()
                    .ok_or_else(|| format!("{ctx}.encoding_error_kind: expected string"))?;
                let exp_kind = parse_encoding_error_kind(kind_str, ctx)?;
                ensure_eq(
                    &failure.kind(),
                    &exp_kind,
                    &format!("{ctx}.encoding_error_kind"),
                )?;
            }
            ensure_eq(
                &Attribution::Exact(failure.span()),
                &exp_attr,
                &format!("{ctx}.encoding_failure.span"),
            )?;
        }
        (_, other) => {
            return Err(format!(
                "{ctx}: expected {exp_kind_check} reason, got {other:?}"
            ));
        }
    }

    if let Some(cand_val) = expected.get("diagnostic_candidate") {
        let exp_cand = cand_val
            .as_str()
            .ok_or_else(|| format!("{ctx}.diagnostic_candidate: expected string"))?;
        ensure_eq(
            &refused.diagnostic_candidate(),
            &Some(exp_cand),
            &format!("{ctx}.diagnostic_candidate"),
        )?;
    }

    Ok(())
}

fn verify_report_options_invariance(
    profile: &Profile,
    input: Input<'_>,
    budget: Budget,
    ctx: &str,
) -> Result<(), String> {
    let min_ev = profile.evaluate_with_options(input, budget, &minimal_report_options());
    let full_ev = profile.evaluate_with_options(input, budget, &full_report_options());
    match (min_ev.outcome(), full_ev.outcome()) {
        (Outcome::Pass(a), Outcome::Pass(b)) => {
            ensure_eq(&a.as_str(), &b.as_str(), &format!("{ctx}.opts_pass_text"))?;
            ensure_eq(a.ledger(), b.ledger(), &format!("{ctx}.opts_pass_ledger"))?;
        }
        (Outcome::Refuse(a), Outcome::Refuse(b)) => {
            ensure_eq(
                a.deciding_refusal(),
                b.deciding_refusal(),
                &format!("{ctx}.opts_refuse_tuple"),
            )?;
            ensure_eq(a.reason(), b.reason(), &format!("{ctx}.opts_refuse_reason"))?;
            ensure_eq(
                a.attribution(),
                b.attribution(),
                &format!("{ctx}.opts_refuse_attr"),
            )?;
        }
        (Outcome::Incomplete(a), Outcome::Incomplete(b)) => {
            ensure_eq(a, b, &format!("{ctx}.opts_incomplete"))?;
        }
        (a, b) => {
            return Err(format!(
                "{ctx}: ReportOptions altered outcome: {a:?} vs {b:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn semantic_conformance_suite() -> Result<(), String> {
    let raw = include_bytes!("../spec/vectors/semantic-core-1.json");
    let root = text_policy::JcsValue::parse_with_limits(raw, vector_parse_limits())
        .map_err(|err| format!("parse semantic-core-1.json failed: {err}"))?;
    ensure(!contains_key_recursive(&root, "budget"), || {
        "semantic-core-1.json must not contain any `budget` field".to_owned()
    })?;

    let obj = jcs_obj(&root, "semantic-core-1")?;
    ensure_eq(
        &jcs_u64(obj, "schema", "semantic-core-1")?,
        &1,
        "semantic.schema",
    )?;
    ensure_eq(
        &jcs_str(obj, "kind", "semantic-core-1")?,
        &"semantic-conformance",
        "semantic.kind",
    )?;
    ensure_eq(
        &jcs_str(obj, "semantics", "semantic-core-1")?,
        &"core@1",
        "semantic.semantics",
    )?;
    ensure_eq(
        &jcs_str(obj, "edition", "semantic-core-1")?,
        &Edition::U18_0_2026.id(),
        "semantic.edition",
    )?;
    ensure_eq(
        &jcs_str(obj, "edition_digest", "semantic-core-1")?,
        &Edition::U18_0_2026.digest(),
        "semantic.edition_digest",
    )?;

    let budget = large_semantic_budget();
    let full_opts = full_report_options();

    // 1. Curated evaluation vectors
    let vectors = jcs_arr(jcs_field(obj, "vectors", "semantic-core-1")?, "vectors")?;
    ensure(!vectors.is_empty(), || {
        "vectors must not be empty".to_owned()
    })?;
    for (idx, vec_val) in vectors.iter().enumerate() {
        let vobj = jcs_obj(vec_val, &format!("vectors[{idx}]"))?;
        let id = jcs_str(vobj, "id", &format!("vectors[{idx}]"))?;
        let profile = load_profile_from_jcs(jcs_field(vobj, "policy", id)?, id)?;
        let owned_input = OwnedInput::from_jcs(jcs_field(vobj, "input", id)?, id)?;
        let input = owned_input.as_input();
        let ev = profile.evaluate_with_options(input, budget, &full_opts);
        let expected = jcs_obj(jcs_field(vobj, "expected", id)?, id)?;
        match jcs_str(expected, "outcome", id)? {
            "pass" => verify_pass_expectations(&profile, input, &ev, expected, id)?,
            "refuse" => verify_refuse_expectations(&ev, expected, id)?,
            other => return Err(format!("{id}: unsupported semantic outcome {other:?}")),
        }
        verify_report_options_invariance(&profile, input, budget, id)?;
    }

    // 2. Declared equivalence pairs & counterexamples
    let pairs = jcs_arr(
        jcs_field(obj, "equivalence_pairs", "semantic-core-1")?,
        "equivalence_pairs",
    )?;
    ensure(!pairs.is_empty(), || {
        "equivalence_pairs must not be empty".to_owned()
    })?;
    for (idx, pair_val) in pairs.iter().enumerate() {
        let pobj = jcs_obj(pair_val, &format!("equivalence_pairs[{idx}]"))?;
        let id = jcs_str(pobj, "id", &format!("equivalence_pairs[{idx}]"))?;
        let profile = load_profile_from_jcs(jcs_field(pobj, "policy", id)?, id)?;
        let first_in = OwnedInput::from_jcs(jcs_field(pobj, "first", id)?, id)?;
        let second_in = OwnedInput::from_jcs(jcs_field(pobj, "second", id)?, id)?;
        let ev1 = profile.evaluate_with_options(first_in.as_input(), budget, &full_opts);
        let ev2 = profile.evaluate_with_options(second_in.as_input(), budget, &full_opts);
        let acc1 = ev1
            .accepted()
            .ok_or_else(|| format!("{id}: expected first input to pass"))?;
        let acc2 = ev2
            .accepted()
            .ok_or_else(|| format!("{id}: expected second input to pass"))?;
        match jcs_str(pobj, "relation", id)? {
            "same" => ensure_eq(&acc1.as_str(), &acc2.as_str(), id)?,
            "different" => ensure_ne(&acc1.as_str(), &acc2.as_str(), id)?,
            other => return Err(format!("{id}: unknown equivalence relation {other:?}")),
        }
    }

    // 3. Re-entry counterexamples & idempotence checks
    let reentries = jcs_arr(
        jcs_field(obj, "reentry_cases", "semantic-core-1")?,
        "reentry_cases",
    )?;
    ensure(!reentries.is_empty(), || {
        "reentry_cases must not be empty".to_owned()
    })?;
    for (idx, case_val) in reentries.iter().enumerate() {
        let cobj = jcs_obj(case_val, &format!("reentry_cases[{idx}]"))?;
        let id = jcs_str(cobj, "id", &format!("reentry_cases[{idx}]"))?;
        let profile = load_profile_from_jcs(jcs_field(cobj, "policy", id)?, id)?;
        let owned_input = OwnedInput::from_jcs(jcs_field(cobj, "input", id)?, id)?;
        let ev1 = profile.evaluate_with_options(owned_input.as_input(), budget, &full_opts);
        let first_exp = jcs_obj(jcs_field(cobj, "first_pass", id)?, id)?;
        verify_pass_expectations(
            &profile,
            owned_input.as_input(),
            &ev1,
            first_exp,
            &format!("{id}.first_pass"),
        )?;
        let acc1 = ev1
            .accepted()
            .ok_or_else(|| format!("{id}: expected first pass"))?;
        let re_input = Input::str(acc1.as_str());
        let ev2 = profile.evaluate_with_options(re_input, budget, &full_opts);
        let re_exp = jcs_obj(jcs_field(cobj, "reentry", id)?, id)?;
        match jcs_str(re_exp, "outcome", id)? {
            "pass" => verify_pass_expectations(
                &profile,
                re_input,
                &ev2,
                re_exp,
                &format!("{id}.reentry"),
            )?,
            "refuse" => verify_refuse_expectations(&ev2, re_exp, &format!("{id}.reentry"))?,
            other => return Err(format!("{id}.reentry: unexpected outcome {other:?}")),
        }
    }

    Ok(())
}

fn verify_work_boundary(vobj: &text_policy::JcsObject, id: &str) -> Result<(), String> {
    let profile = load_profile_from_jcs(jcs_field(vobj, "policy", id)?, id)?;
    let owned_input = OwnedInput::from_jcs(jcs_field(vobj, "input", id)?, id)?;
    let input = owned_input.as_input();
    let opts = minimal_report_options();

    let steps = jcs_arr(jcs_field(vobj, "steps", id)?, id)?;
    for (idx, step_val) in steps.iter().enumerate() {
        let sctx = format!("{id}.steps[{idx}]");
        let sobj = jcs_obj(step_val, &sctx)?;
        let budget = parse_budget(jcs_field(sobj, "budget", &sctx)?, &sctx)?;
        let expected = jcs_obj(jcs_field(sobj, "expected", &sctx)?, &sctx)?;
        let ev = profile.evaluate_with_options(input, budget, &opts);
        match jcs_str(expected, "outcome", &sctx)? {
            "incomplete" => {
                ensure(ev.accepted().is_none(), || {
                    format!("{sctx}: Incomplete must never expose Accepted")
                })?;
                let exp_ex = parse_exhaustion(jcs_str(expected, "exhaustion", &sctx)?, &sctx)?;
                ensure_eq(ev.outcome(), &Outcome::Incomplete(exp_ex), &sctx)?;
            }
            "pass" => {
                let acc = ev
                    .accepted()
                    .ok_or_else(|| format!("{sctx}: expected Pass, got {:?}", ev.outcome()))?;
                ensure_eq(
                    &acc.as_str(),
                    &jcs_str(expected, "output", &sctx)?,
                    &format!("{sctx}.output"),
                )?;
                let exp_len = usize::try_from(jcs_u64(expected, "ledger_len", &sctx)?)
                    .map_err(|_| format!("{sctx}: ledger_len overflow"))?;
                ensure_eq(&acc.ledger().len(), &exp_len, &format!("{sctx}.ledger_len"))?;
                let resolved = profile.resolved_policy();
                let decoded = match decode_ingress(
                    input,
                    resolved.ingress(),
                    ORIG,
                    SourceId::new(2),
                    large_semantic_budget(),
                ) {
                    IngressDecode::Decoded(d) => d,
                    other => {
                        return Err(format!("{sctx}: decode_ingress failed: {other:?}"));
                    }
                };
                let replayed = acc
                    .ledger()
                    .replay(decoded.text(), resolved)
                    .map_err(|err| format!("{sctx}: replay failed: {err}"))?;
                ensure_eq(
                    &replayed.as_str(),
                    &jcs_str(expected, "output", &sctx)?,
                    &format!("{sctx}.replay"),
                )?;
            }
            "refuse" => verify_refuse_expectations(&ev, expected, &sctx)?,
            other => return Err(format!("{sctx}: unsupported step outcome {other:?}")),
        }
        verify_report_options_invariance(&profile, input, budget, &sctx)?;
    }
    Ok(())
}

fn verify_work_monotonicity_sweep(vobj: &text_policy::JcsObject, id: &str) -> Result<(), String> {
    let profile = load_profile_from_jcs(jcs_field(vobj, "policy", id)?, id)?;
    let owned_input = OwnedInput::from_jcs(jcs_field(vobj, "input", id)?, id)?;
    let input = owned_input.as_input();
    let base_budget = parse_budget(jcs_field(vobj, "budget", id)?, id)?;
    let work_start = jcs_u64(vobj, "work_start", id)?;
    let work_end = jcs_u64(vobj, "work_end_inclusive", id)?;
    let first_decided = jcs_u64(vobj, "first_decided_work", id)?;
    let exp_ex = parse_exhaustion(jcs_str(vobj, "expected_incomplete_exhaustion", id)?, id)?;
    let exp_refusal = jcs_obj(jcs_field(vobj, "expected_refusal", id)?, id)?;
    let exp_matcher = jcs_str(
        jcs_obj(jcs_field(exp_refusal, "deciding_refusal", id)?, id)?,
        "matcher",
        id,
    )?;
    let exp_rule = parse_rule_id(exp_matcher, id)?;
    let exp_attr = parse_attribution(jcs_field(exp_refusal, "attribution", id)?, ORIG, id)?;

    let option_sets = [
        ("minimal", minimal_report_options()),
        ("default", ReportOptions::new()),
        ("full", full_report_options()),
    ];

    for (label, opts) in &option_sets {
        let mut saw_incomplete = false;
        let mut saw_refuse = false;
        for w in work_start..=work_end {
            let b = base_budget.with_work(w);
            let ev = profile.evaluate_with_options(input, b, opts);
            if w < first_decided {
                ensure(ev.accepted().is_none(), || {
                    format!("{id}/{label} work={w}: Incomplete must not return Accepted")
                })?;
                ensure_eq(
                    ev.outcome(),
                    &Outcome::Incomplete(exp_ex),
                    &format!("{id}/{label} work={w}"),
                )?;
                saw_incomplete = true;
            } else {
                let Outcome::Refuse(refused) = ev.outcome() else {
                    return Err(format!(
                        "{id}/{label} work={w}: expected Refuse, got {:?}",
                        ev.outcome()
                    ));
                };
                ensure_eq(
                    &refused.deciding_refusal().class(),
                    &RefusalClass::Rule,
                    &format!("{id}/{label} work={w}.deciding_refusal.class"),
                )?;
                ensure_eq(
                    refused.deciding_refusal().target(),
                    &DecidingTarget::Rule(exp_rule),
                    &format!("{id}/{label} work={w}.deciding_refusal.target"),
                )?;
                ensure_eq(
                    &refused.deciding_refusal().source(),
                    &ORIG,
                    &format!("{id}/{label} work={w}.deciding_refusal.source"),
                )?;
                ensure_eq(
                    refused.attribution(),
                    &exp_attr,
                    &format!("{id}/{label} work={w}.attribution"),
                )?;
                saw_refuse = true;
            }
        }
        ensure(saw_incomplete && saw_refuse, || {
            format!("{id}/{label}: sweep did not observe both Incomplete and Refuse")
        })?;
    }
    Ok(())
}

fn verify_inspect_input_case(vobj: &text_policy::JcsObject, id: &str) -> Result<(), String> {
    let owned_input = OwnedInput::from_jcs(jcs_field(vobj, "input", id)?, id)?;
    let budget = parse_budget(jcs_field(vobj, "budget", id)?, id)?;
    let opts = parse_report_options(jcs_field(vobj, "report_options", id)?, id)?;
    let expected = jcs_obj(jcs_field(vobj, "expected", id)?, id)?;
    ensure_eq(&jcs_str(expected, "outcome", id)?, &"complete", id)?;

    let text_policy::MeasureOutcome::Complete(report) =
        inspect_input(owned_input.as_input(), budget, &opts)
    else {
        return Err(format!("{id}: expected MeasureOutcome::Complete"));
    };

    let obs_state_obj = jcs_obj(jcs_field(expected, "observations_state", id)?, id)?;
    let exp_obs_state = match jcs_str(obs_state_obj, "state", id)? {
        "complete" => SectionState::Complete,
        "truncated" => SectionState::Truncated,
        "omitted" => SectionState::Omitted,
        "incomplete" => SectionState::Incomplete(parse_exhaustion(
            jcs_str(obs_state_obj, "exhaustion", id)?,
            id,
        )?),
        other => return Err(format!("{id}: unknown observations_state {other:?}")),
    };
    ensure_eq(
        &report.observations_state(),
        &exp_obs_state,
        &format!("{id}.observations_state"),
    )?;

    let exp_ret = usize::try_from(jcs_u64(expected, "retained_observations", id)?)
        .map_err(|_| format!("{id}: retained_observations overflow"))?;
    let exp_omit = usize::try_from(jcs_u64(expected, "omitted_observations", id)?)
        .map_err(|_| format!("{id}: omitted_observations overflow"))?;
    ensure_eq(
        &report.observations().len(),
        &exp_ret,
        &format!("{id}.retained_observations"),
    )?;
    ensure_eq(
        &report.omitted_observations(),
        &exp_omit,
        &format!("{id}.omitted_observations"),
    )?;
    if let Some(first_scalar_val) = expected.get("first_observation_scalar") {
        let s = first_scalar_val
            .as_str()
            .ok_or_else(|| format!("{id}.first_observation_scalar: expected string"))?;
        let mut chars = s.chars();
        let ch = chars
            .next()
            .filter(|_| chars.next().is_none())
            .ok_or_else(|| format!("{id}.first_observation_scalar: expected single char"))?;
        let first_obs = report
            .observations()
            .first()
            .ok_or_else(|| format!("{id}: expected at least one observation"))?;
        ensure_eq(
            &first_obs.scalar(),
            &Some(ch),
            &format!("{id}.first_observation_scalar"),
        )?;
    }
    Ok(())
}

fn verify_working_storage_execution(vobj: &text_policy::JcsObject, id: &str) -> Result<(), String> {
    let profile = load_profile_from_jcs(jcs_field(vobj, "policy", id)?, id)?;
    let owned_input = OwnedInput::from_jcs(jcs_field(vobj, "input", id)?, id)?;
    let exhaust_budget = parse_budget(jcs_field(vobj, "exhaust_budget", id)?, id)?;
    let pass_budget = parse_budget(jcs_field(vobj, "pass_budget", id)?, id)?;
    let expected_output = jcs_str(vobj, "expected_output", id)?;
    let opts = minimal_report_options();

    // Exact boundary check on 64-bit targets where probed byte capacities apply verbatim.
    if cfg!(target_pointer_width = "64") {
        let mut ex_fail = Execution::new(exhaust_budget);
        let h_fail = ex_fail
            .register_source(owned_input.as_input())
            .map_err(|err| format!("{id}: register_source failed at exhaust_budget: {err}"))?;
        let baseline_live = ex_fail.usage().live_working_storage_bytes();
        ensure_eq(
            &baseline_live,
            &jcs_u64(vobj, "expected_reg_live_bytes", id)?,
            &format!("{id}.reg_live_bytes"),
        )?;
        let mut ws_fail = Workspace::new();
        let ev_fail = profile
            .evaluate_into(h_fail, &mut ex_fail, &mut ws_fail, &opts)
            .map_err(|err| format!("{id}: evaluate_into error: {err}"))?;
        ensure_eq(
            ev_fail.outcome(),
            &Outcome::Incomplete(Exhaustion::WorkingStorage),
            &format!("{id}.exhaust_outcome"),
        )?;
        ensure_eq(
            &ex_fail.usage().live_working_storage_bytes(),
            &baseline_live,
            &format!("{id}.no_live_leak_on_exhaust"),
        )?;

        let mut ex_pass = Execution::new(pass_budget);
        let h_pass = ex_pass
            .register_source(owned_input.as_input())
            .map_err(|err| format!("{id}: register_source failed at pass_budget: {err}"))?;
        let mut ws_pass = Workspace::new();
        let ev_pass = profile
            .evaluate_into(h_pass, &mut ex_pass, &mut ws_pass, &opts)
            .map_err(|err| format!("{id}: evaluate_into pass error: {err}"))?;
        let acc = ev_pass.accepted().ok_or_else(|| {
            format!(
                "{id}: expected Pass at pass_budget, got {:?}",
                ev_pass.outcome()
            )
        })?;
        ensure_eq(&acc.as_str(), &expected_output, &format!("{id}.output"))?;
        drop(ev_pass);
        ws_pass.reset();
        ws_pass.release_storage();
        ensure_eq(
            &ex_pass.usage().live_working_storage_bytes(),
            &jcs_u64(vobj, "expected_post_eval_live_bytes", id)?,
            &format!("{id}.post_eval_live_bytes"),
        )?;
        ensure_eq(
            &ex_pass.usage().peak_working_storage_bytes(),
            &jcs_u64(vobj, "expected_peak_bytes", id)?,
            &format!("{id}.peak_bytes"),
        )?;
        ensure_eq(
            &ex_pass.usage().work(),
            &jcs_u64(vobj, "expected_work", id)?,
            &format!("{id}.work"),
        )?;
    }

    // Universal storage monotonicity & zero-leak sweep across all pointer widths.
    let start = jcs_u64(vobj, "sweep_start_bytes", id)?;
    let end = jcs_u64(vobj, "sweep_end_inclusive", id)?;
    let step = usize::try_from(jcs_u64(vobj, "sweep_step", id)?)
        .map_err(|_| format!("{id}: sweep_step overflow"))?;
    let mut saw_incomplete = false;
    let mut saw_pass = false;
    for cap in (start..=end).step_by(step) {
        let mut ex = Execution::new(pass_budget.with_working_storage_bytes(cap));
        let Ok(src) = ex.register_source(owned_input.as_input()) else {
            continue;
        };
        let baseline = ex.usage().live_working_storage_bytes();
        let mut ws = Workspace::new();
        let ev = profile
            .evaluate_into(src, &mut ex, &mut ws, &opts)
            .map_err(|err| format!("{id} cap={cap}: evaluate_into failed: {err}"))?;
        match ev.outcome() {
            Outcome::Incomplete(Exhaustion::WorkingStorage) => {
                ensure(!saw_pass, || {
                    format!("{id} cap={cap}: regressed from Pass to Incomplete(WorkingStorage)")
                })?;
                ensure_eq(
                    &ex.usage().live_working_storage_bytes(),
                    &baseline,
                    &format!("{id} cap={cap}: leaked live storage"),
                )?;
                saw_incomplete = true;
            }
            Outcome::Pass(acc) => {
                ensure_eq(&acc.as_str(), &expected_output, &format!("{id} cap={cap}"))?;
                ensure(ex.usage().peak_working_storage_bytes() <= cap, || {
                    format!("{id} cap={cap}: peak exceeded budget")
                })?;
                saw_pass = true;
            }
            other => {
                return Err(format!(
                    "{id} cap={cap}: unexpected outcome during storage sweep: {other:?}"
                ));
            }
        }
    }
    ensure(saw_incomplete && saw_pass, || {
        format!("{id}: storage sweep did not transition from Incomplete to Pass")
    })?;
    Ok(())
}

fn verify_mandatory_edit_map(vobj: &text_policy::JcsObject, id: &str) -> Result<(), String> {
    let profile = load_profile_from_jcs(jcs_field(vobj, "policy", id)?, id)?;
    let owned_input = OwnedInput::from_jcs(jcs_field(vobj, "input", id)?, id)?;
    let opts = parse_report_options(jcs_field(vobj, "report_options", id)?, id)?;
    let req_edit = AdmissionRequirements::new().with_require_edit_map(true);

    let opt_only_budget = parse_budget(jcs_field(vobj, "optional_only_pass_budget", id)?, id)?;
    let exhaust_req_budget = parse_budget(jcs_field(vobj, "exhaust_required_budget", id)?, id)?;
    let pass_req_budget = parse_budget(jcs_field(vobj, "pass_required_budget", id)?, id)?;

    if cfg!(target_pointer_width = "64") {
        // Without require_edit_map, optional_only_pass_budget suffices for Pass.
        let mut ex_opt = Execution::new(opt_only_budget);
        let h_opt = ex_opt
            .register_source(owned_input.as_input())
            .map_err(|err| format!("{id}: register_source opt failed: {err}"))?;
        let ev_opt = profile
            .evaluate_in(h_opt, &mut ex_opt, &opts)
            .map_err(|err| format!("{id}: evaluate_in opt failed: {err}"))?;
        ensure(ev_opt.accepted().is_some(), || {
            format!("{id}: expected Pass without require_edit_map at opt_only_budget")
        })?;

        // With require_edit_map=true, both opt_only_budget and exhaust_required_budget fail closed.
        for (label, b) in [
            ("opt_only", opt_only_budget),
            ("exhaust_required", exhaust_req_budget),
        ] {
            let mut ex_req_fail = Execution::new(b);
            let h_req_fail = ex_req_fail
                .register_source(owned_input.as_input())
                .map_err(|err| format!("{id}/{label}: register_source failed: {err}"))?;
            let ev_req_fail = profile
                .evaluate_in_with_requirements(h_req_fail, &mut ex_req_fail, &req_edit, &opts)
                .map_err(|err| {
                    format!("{id}/{label}: evaluate_in_with_requirements failed: {err}")
                })?;
            ensure(ev_req_fail.accepted().is_none(), || {
                format!("{id}/{label}: mandatory EditMap exhaustion must not return Pass")
            })?;
            ensure_eq(
                ev_req_fail.outcome(),
                &Outcome::Incomplete(Exhaustion::WorkingStorage),
                &format!("{id}/{label}.outcome"),
            )?;
        }

        let mut ex_pass = Execution::new(pass_req_budget);
        let h_pass = ex_pass
            .register_source(owned_input.as_input())
            .map_err(|err| format!("{id}: register_source pass failed: {err}"))?;
        let ev_pass = profile
            .evaluate_in_with_requirements(h_pass, &mut ex_pass, &req_edit, &opts)
            .map_err(|err| format!("{id}: evaluate_in_with_requirements pass failed: {err}"))?;
        ensure(ev_pass.accepted().is_some(), || {
            format!(
                "{id}: expected Pass at pass_required_budget, got {:?}",
                ev_pass.outcome()
            )
        })?;
        ensure_eq(
            &ev_pass.report().edit_map_state(),
            &SectionState::Complete,
            &format!("{id}.edit_map_state"),
        )?;
        ensure_eq(
            &ex_pass.usage().peak_working_storage_bytes(),
            &jcs_u64(vobj, "expected_peak_bytes", id)?,
            &format!("{id}.peak_bytes"),
        )?;
        ensure_eq(
            &ex_pass.usage().work(),
            &jcs_u64(vobj, "expected_work", id)?,
            &format!("{id}.work"),
        )?;
    } else {
        // Portable check: probe required peak, then verify -1 fails closed when require_edit_map=true.
        let mut probe = Execution::new(Budget::for_max_input(4096));
        let hp = probe
            .register_source(owned_input.as_input())
            .map_err(|err| format!("{id}: probe register_source failed: {err}"))?;
        let evp = profile
            .evaluate_in_with_requirements(hp, &mut probe, &req_edit, &opts)
            .map_err(|err| format!("{id}: probe evaluate_in_with_requirements failed: {err}"))?;
        ensure(evp.accepted().is_some(), || format!("{id}: probe failed"))?;
        let tight = probe.usage().peak_working_storage_bytes().saturating_sub(1);
        let mut ex_tight = Execution::new(pass_req_budget.with_working_storage_bytes(tight));
        let ht = ex_tight
            .register_source(owned_input.as_input())
            .map_err(|err| format!("{id}: tight register_source failed: {err}"))?;
        let evt = profile
            .evaluate_in_with_requirements(ht, &mut ex_tight, &req_edit, &opts)
            .map_err(|err| format!("{id}: tight evaluate_in_with_requirements failed: {err}"))?;
        ensure_eq(
            evt.outcome(),
            &Outcome::Incomplete(Exhaustion::WorkingStorage),
            &format!("{id}.portable_tight"),
        )?;
    }

    Ok(())
}

fn verify_two_field_isolation(vobj: &text_policy::JcsObject, id: &str) -> Result<(), String> {
    let profile_a = load_profile_from_jcs(jcs_field(vobj, "policy_a", id)?, id)?;
    let profile_b = load_profile_from_jcs(jcs_field(vobj, "policy_b", id)?, id)?;
    let input_a = OwnedInput::from_jcs(jcs_field(vobj, "input_a", id)?, id)?;
    let input_b = OwnedInput::from_jcs(jcs_field(vobj, "input_b", id)?, id)?;
    let mut base_budget = parse_budget(jcs_field(vobj, "budget", id)?, id)?;
    let expected_b = jcs_obj(jcs_field(vobj, "expected_b", id)?, id)?;
    let disabled = minimal_report_options();

    if !cfg!(target_pointer_width = "64") {
        // Compute tight mandatory work & storage on non-64-bit targets.
        let mut probe_exec = Execution::new(Budget::for_max_input(4096));
        let ha = probe_exec
            .register_source(input_a.as_input())
            .map_err(|err| format!("{id}: probe ha failed: {err}"))?;
        let hb = probe_exec
            .register_source(input_b.as_input())
            .map_err(|err| format!("{id}: probe hb failed: {err}"))?;
        let _ = profile_a
            .evaluate_in(ha, &mut probe_exec, &disabled)
            .map_err(|err| format!("{id}: probe a failed: {err}"))?;
        let _ = profile_b
            .evaluate_in(hb, &mut probe_exec, &disabled)
            .map_err(|err| format!("{id}: probe b failed: {err}"))?;
        base_budget = base_budget
            .with_work(probe_exec.usage().work())
            .with_working_storage_bytes(probe_exec.usage().peak_working_storage_bytes());
    }

    let option_variants = [
        ("disabled", disabled.clone(), false),
        ("default", ReportOptions::new(), true),
        ("full", full_report_options(), true),
        (
            "partial",
            ReportOptions::new()
                .counts(true)
                .findings(1)
                .observations(2)
                .refused_candidate(false)
                .edit_map(true),
            true,
        ),
    ];

    let pools = jcs_arr(jcs_field(vobj, "optional_pools", id)?, id)?;
    for (opt_label, opts_a, counts_requested) in &option_variants {
        for (p_idx, pool_val) in pools.iter().enumerate() {
            let p_obj = jcs_obj(pool_val, &format!("{id}.optional_pools[{p_idx}]"))?;
            let mut tight = base_budget;
            let ow = jcs_opt_u64(p_obj, "optional_work", id)?;
            let os = jcs_opt_u64(p_obj, "optional_storage_bytes", id)?;
            if let Some(w) = ow {
                tight = tight.with_optional_work(w);
            }
            if let Some(s) = os {
                tight = tight.with_optional_storage_bytes(s);
            }

            let mut exec = Execution::new(tight);
            let ha = exec
                .register_source(input_a.as_input())
                .map_err(|err| format!("{id}/{opt_label}/pool{p_idx}: reg ha failed: {err}"))?;
            let hb = exec
                .register_source(input_b.as_input())
                .map_err(|err| format!("{id}/{opt_label}/pool{p_idx}: reg hb failed: {err}"))?;
            let eva = profile_a
                .evaluate_in(ha, &mut exec, opts_a)
                .map_err(|err| {
                    format!("{id}/{opt_label}/pool{p_idx}: evaluate_in a failed: {err}")
                })?;
            ensure(eva.accepted().is_some(), || {
                format!(
                    "{id}/{opt_label}/pool{p_idx}: field A must pass: {:?}",
                    eva.outcome()
                )
            })?;
            if ow.is_none() && *counts_requested {
                ensure(
                    matches!(eva.report().counts_state(), SectionState::Incomplete(_)),
                    || {
                        format!(
                            "{id}/{opt_label}/pool{p_idx}: expected Incomplete counts_state without optional pool, got {:?}",
                            eva.report().counts_state()
                        )
                    },
                )?;
            }

            let evb = profile_b
                .evaluate_in(hb, &mut exec, &disabled)
                .map_err(|err| {
                    format!("{id}/{opt_label}/pool{p_idx}: evaluate_in b failed: {err}")
                })?;
            let b_ctx = format!("{id}/{opt_label}/pool{p_idx}.field_b");
            match jcs_str(expected_b, "outcome", &b_ctx)? {
                "pass" => {
                    let acc_b = evb.accepted().ok_or_else(|| {
                        format!("{b_ctx}: expected Pass, got {:?}", evb.outcome())
                    })?;
                    ensure_eq(
                        &acc_b.as_str(),
                        &jcs_str(expected_b, "output", &b_ctx)?,
                        &format!("{b_ctx}.output"),
                    )?;
                    let exp_len = usize::try_from(jcs_u64(expected_b, "ledger_len", &b_ctx)?)
                        .map_err(|_| format!("{b_ctx}: ledger_len overflow"))?;
                    ensure_eq(
                        &acc_b.ledger().len(),
                        &exp_len,
                        &format!("{b_ctx}.ledger_len"),
                    )?;
                }
                "refuse" => {
                    let Outcome::Refuse(refused_b) = evb.outcome() else {
                        return Err(format!("{b_ctx}: expected Refuse, got {:?}", evb.outcome()));
                    };
                    let hb_id = SourceId::new(2);
                    let dr = jcs_obj(jcs_field(expected_b, "deciding_refusal", &b_ctx)?, &b_ctx)?;
                    let exp_rule = parse_rule_id(jcs_str(dr, "matcher", &b_ctx)?, &b_ctx)?;
                    ensure_eq(
                        &refused_b.deciding_refusal().class(),
                        &RefusalClass::Rule,
                        &format!("{b_ctx}.deciding_refusal.class"),
                    )?;
                    ensure_eq(
                        refused_b.deciding_refusal().target(),
                        &DecidingTarget::Rule(exp_rule),
                        &format!("{b_ctx}.deciding_refusal.target"),
                    )?;
                    ensure_eq(
                        &refused_b.deciding_refusal().source(),
                        &hb_id,
                        &format!("{b_ctx}.deciding_refusal.source"),
                    )?;
                    let exp_attr = parse_attribution(
                        jcs_field(expected_b, "attribution", &b_ctx)?,
                        hb_id,
                        &b_ctx,
                    )?;
                    ensure_eq(
                        refused_b.attribution(),
                        &exp_attr,
                        &format!("{b_ctx}.attribution"),
                    )?;
                }
                other => return Err(format!("{b_ctx}: unknown expected outcome {other:?}")),
            }
        }
    }

    Ok(())
}

#[test]
fn accounting_conformance_suite() -> Result<(), String> {
    let raw = include_bytes!("../spec/vectors/accounting-v1.json");
    let root = text_policy::JcsValue::parse_with_limits(raw, vector_parse_limits())
        .map_err(|err| format!("parse accounting-v1.json failed: {err}"))?;
    let obj = jcs_obj(&root, "accounting-v1")?;

    ensure_eq(
        &jcs_u64(obj, "schema", "accounting-v1")?,
        &1,
        "accounting.schema",
    )?;
    ensure_eq(
        &jcs_str(obj, "kind", "accounting-v1")?,
        &"accounting-conformance",
        "accounting.kind",
    )?;
    ensure_eq(
        &jcs_str(obj, "accounting_edition", "accounting-v1")?,
        &ACCOUNTING_EDITION,
        "accounting.accounting_edition",
    )?;
    ensure_eq(
        &jcs_str(obj, "semantics", "accounting-v1")?,
        &"core@1",
        "accounting.semantics",
    )?;
    ensure_eq(
        &jcs_str(obj, "edition", "accounting-v1")?,
        &Edition::U18_0_2026.id(),
        "accounting.edition",
    )?;
    ensure_eq(
        &jcs_str(obj, "edition_digest", "accounting-v1")?,
        &Edition::U18_0_2026.digest(),
        "accounting.edition_digest",
    )?;

    let vectors = jcs_arr(jcs_field(obj, "vectors", "accounting-v1")?, "vectors")?;
    ensure(!vectors.is_empty(), || {
        "accounting vectors must not be empty".to_owned()
    })?;

    for (idx, vec_val) in vectors.iter().enumerate() {
        let vobj = jcs_obj(vec_val, &format!("vectors[{idx}]"))?;
        let id = jcs_str(vobj, "id", &format!("vectors[{idx}]"))?;
        match jcs_str(vobj, "kind", id)? {
            "work_boundary" => verify_work_boundary(vobj, id)?,
            "work_monotonicity_sweep" => verify_work_monotonicity_sweep(vobj, id)?,
            "inspect_input" => verify_inspect_input_case(vobj, id)?,
            "working_storage_execution" => verify_working_storage_execution(vobj, id)?,
            "mandatory_edit_map" => verify_mandatory_edit_map(vobj, id)?,
            "two_field_isolation" => verify_two_field_isolation(vobj, id)?,
            other => return Err(format!("{id}: unknown accounting vector kind {other:?}")),
        }
    }

    Ok(())
}
