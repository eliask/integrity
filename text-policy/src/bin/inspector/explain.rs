use std::ffi::OsStr;
use std::io::{self, Write};
use std::ops::Range;

use text_policy::{
    Attribution, DecidingRefusal, DecidingTarget, Evaluation, Outcome, PolicyIdentity,
    PolicyMatcher, RefusalClass, RepairRecord, ReportOptions, ResolvedPolicy, Span, escape,
};

use super::anatomy::{exhaustion_hyphen_id, format_hex, write_hex};
use super::render::{
    Decision, DetailWork, Output, ReasonFmt, comma, human_attribution, human_counts_body,
    human_kind_detail, human_limit, impact_id, json_attribution, json_counts,
    json_deciding_refusal, json_escaped, json_finding, json_limit, json_policy, json_section_state,
    json_source, json_sources, json_string, plural, section_short,
};
use super::{Args, ByteSpan, InputEncoding, Profile, Status, remaining_detail_budget};

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let next = idx.saturating_add(ch.len_utf8());
        if next > max_bytes {
            break;
        }
        end = next;
    }
    end
}

fn span_overlaps_range(span: &Span, range: &ByteSpan) -> bool {
    if span.source().raw() != 1 {
        return false;
    }
    let Ok(start) = usize::try_from(span.start()) else {
        return false;
    };
    let Ok(end) = usize::try_from(span.end()) else {
        return false;
    };
    if range.start == range.end {
        false
    } else if start == end {
        start >= range.start && start < range.end
    } else {
        start < range.end && end > range.start
    }
}

fn attribution_in_range(attr: &Attribution, range: &ByteSpan) -> Option<bool> {
    match attr {
        Attribution::Exact(span) | Attribution::Covering(span) => {
            if span.source().raw() == 1 {
                Some(span_overlaps_range(span, range))
            } else {
                None
            }
        }
        Attribution::Disjoint(set) => {
            if set.source().raw() == 1 {
                Some(set.spans().iter().any(|s| span_overlaps_range(s, range)))
            } else {
                None
            }
        }
        Attribution::Inserted(anchor) => {
            if anchor.source().raw() == 1 {
                let Ok(off) = usize::try_from(anchor.offset()) else {
                    return None;
                };
                Some(range.start < range.end && off >= range.start && off <= range.end)
            } else {
                None
            }
        }
        Attribution::Unavailable | _ => None,
    }
}

fn original_hex_for_attribution(attr: &Attribution, input: &[u8]) -> Option<String> {
    match attr {
        Attribution::Exact(span) | Attribution::Covering(span) => {
            if span.source().raw() != 1 {
                return None;
            }
            let range = span.as_usize_range()?;
            let slice = input.get(range)?;
            Some(format_hex(slice))
        }
        Attribution::Disjoint(set) => {
            if set.source().raw() != 1 {
                return None;
            }
            let mut joined = String::new();
            for (i, span) in set.spans().iter().enumerate() {
                if i > 0 {
                    joined.push_str(" | ");
                }
                let range = span.as_usize_range()?;
                let slice = input.get(range)?;
                joined.push_str(&format_hex(slice));
            }
            Some(joined)
        }
        Attribution::Inserted(_) | Attribution::Unavailable | _ => None,
    }
}

fn deciding_target_label(deciding: &DecidingRefusal) -> String {
    match deciding.target() {
        DecidingTarget::Rule(id) => id.as_str().to_owned(),
        DecidingTarget::Repertoire => "repertoire@1".to_owned(),
        DecidingTarget::MaxLimit { unit, bound } => format!("max {}={bound}", unit.id()),
        DecidingTarget::MinLimit { unit, bound } => format!("min {}={bound}", unit.id()),
        DecidingTarget::Absent => match deciding.class() {
            RefusalClass::InvalidEncoding => "encoding".to_owned(),
            _ => "absent".to_owned(),
        },
        _ => "unknown".to_owned(),
    }
}

fn write_original_span_summary(out: &mut impl Write, attr: &Attribution) -> io::Result<()> {
    match attr {
        Attribution::Exact(span) => write!(out, "[{}..{})", span.start(), span.end()),
        Attribution::Covering(span) => write!(out, "covering [{}..{})", span.start(), span.end()),
        Attribution::Disjoint(set) => {
            for (i, span) in set.spans().iter().enumerate() {
                if i > 0 {
                    out.write_all(b", ")?;
                }
                write!(out, "[{}..{})", span.start(), span.end())?;
            }
            Ok(())
        }
        Attribution::Inserted(anchor) => write!(out, "inserted@{}", anchor.offset()),
        Attribution::Unavailable | _ => out.write_all(b"unavailable"),
    }
}

fn write_policy_identity_human(
    out: &mut impl Write,
    policy: &PolicyIdentity,
    resolved: &ResolvedPolicy,
) -> io::Result<()> {
    let field = policy.field().map_or("custom", |f| f.as_str());
    write!(out, " | {field} (")?;
    if let Some(packs) = resolved.repertoire().pack_set() {
        for (i, pack) in packs.iter().enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            out.write_all(pack.as_str().as_bytes())?;
        }
    } else {
        out.write_all(b"unrestricted")?;
    }
    let ed = policy.edition();
    write!(out, ") | {} | policy ", ed.id())?;
    if let Some(hex) = policy.policy_digest_hex() {
        out.write_all(hex.as_bytes())?;
    } else {
        out.write_all(b"custom")?;
    }
    writeln!(out)
}

fn write_repair_human(
    out: &mut impl Write,
    rec: &RepairRecord,
    input: &[u8],
    accepted_bytes: Option<&[u8]>,
    range: Option<&ByteSpan>,
) -> io::Result<()> {
    let pass_range = rec.pass_input_range();
    write!(
        out,
        "  repair   {} ({}) | orig ",
        rec.rule().as_str(),
        impact_id(rec.impact())
    )?;
    write_original_span_summary(out, rec.attribution())?;
    write!(out, " -> pass [{}..{})", pass_range.start, pass_range.end)?;
    if let Some(final_span) = rec.final_span() {
        write!(
            out,
            " -> output [{}..{})",
            final_span.start(),
            final_span.end()
        )?;
    } else {
        out.write_all(b" -> output no-single-interval")?;
    }
    if let Some(r) = range {
        match attribution_in_range(rec.attribution(), r) {
            Some(true) => out.write_all(b" [in range]")?,
            Some(false) => out.write_all(b" [outside range]")?,
            None => {}
        }
    }
    writeln!(out)?;

    out.write_all(b"           original hex: ")?;
    if let Some(hex) = original_hex_for_attribution(rec.attribution(), input) {
        if hex.is_empty() {
            out.write_all(b"(empty)")?;
        } else {
            out.write_all(hex.as_bytes())?;
        }
    } else {
        out.write_all(b"unavailable")?;
    }
    out.write_all(b" -> ")?;
    if let Some(final_span) = rec.final_span()
        && let Some(acc) = accepted_bytes
        && let Some(r) = final_span.as_usize_range()
        && let Some(slice) = acc.get(r)
    {
        out.write_all(b"accepted hex: ")?;
        if slice.is_empty() {
            out.write_all(b"(empty)")?;
        } else {
            write_hex(out, slice)?;
        }
    } else {
        let repl = rec.replacement().as_bytes();
        out.write_all(b"replacement hex: ")?;
        if repl.is_empty() {
            out.write_all(b"(empty)")?;
        } else {
            write_hex(out, repl)?;
        }
        if rec.final_span().is_none() {
            out.write_all(b" (final_span: no-single-interval)")?;
        }
    }
    writeln!(
        out,
        " | replacement: \"{}\"",
        escape(rec.replacement().as_bytes())
    )
}

fn write_repair_json(
    out: &mut impl Write,
    rec: &RepairRecord,
    input: &[u8],
    accepted_bytes: Option<&[u8]>,
    range: Option<&ByteSpan>,
) -> io::Result<()> {
    let pass_range = rec.pass_input_range();
    write!(
        out,
        "{{\"rule\":\"{}\",\"impact\":\"{}\",\"pass_input_range\":[{},{}],\"replacement\":",
        rec.rule().as_str(),
        impact_id(rec.impact()),
        pass_range.start,
        pass_range.end
    )?;
    json_escaped(out, rec.replacement().as_bytes())?;
    write!(out, ",\"replacement_hex\":")?;
    json_string(out, &format_hex(rec.replacement().as_bytes()))?;
    write!(out, ",\"attribution\":")?;
    json_attribution(out, rec.attribution())?;
    write!(out, ",\"original_hex\":")?;
    match original_hex_for_attribution(rec.attribution(), input) {
        Some(hex) => json_string(out, &hex)?,
        None => out.write_all(b"null")?,
    }
    write!(out, ",\"final_span\":")?;
    if let Some(final_span) = rec.final_span() {
        write!(
            out,
            "{{\"source\":{},\"span\":[{},{}]}}",
            final_span.source().raw(),
            final_span.start(),
            final_span.end()
        )?;
        write!(out, ",\"final_span_status\":\"exact\",\"accepted_hex\":")?;
        if let Some(acc) = accepted_bytes
            && let Some(r) = final_span.as_usize_range()
            && let Some(slice) = acc.get(r)
        {
            json_string(out, &format_hex(slice))?;
        } else {
            out.write_all(b"null")?;
        }
    } else {
        out.write_all(b"null")?;
        write!(
            out,
            ",\"final_span_status\":\"no-single-interval\",\"accepted_hex\":null"
        )?;
    }
    if let Some(r) = range {
        write!(out, ",\"in_range\":")?;
        match attribution_in_range(rec.attribution(), r) {
            Some(v) => write!(out, "{v}")?,
            None => out.write_all(b"null")?,
        }
    }
    out.write_all(b"}")
}

pub(super) fn run_explain(
    out: &mut Output,
    args: &Args,
    profile: &Profile,
    resolved: &ResolvedPolicy,
    file: &OsStr,
    range: Option<ByteSpan>,
    encoding: InputEncoding,
) -> Result<u8, (u8, String)> {
    let budget = args.budget;
    let input_cap = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    let input = super::read(file, input_cap)?;

    if input.len() <= input_cap
        && let Some(ref span) = range
        && span.end > input.len()
    {
        return Err((
            2,
            format!(
                "range {}..{} exceeds input length {}",
                span.start,
                span.end,
                input.len()
            ),
        ));
    }

    let report_options = ReportOptions::new()
        .counts(true)
        .findings(args.findings_cap)
        .observations(args.findings_cap)
        .refused_candidate(true)
        .edit_map(false);
    let eval = profile.evaluate_with_options(encoding.to_input(&input), budget, &report_options);

    let status = match eval.outcome() {
        Outcome::Pass(_) => Status::Clear,
        Outcome::Refuse(refused) => match refused.reason() {
            text_policy::RefusalReason::InvalidEncoding(_) => Status::Invalid,
            _ => Status::Refused,
        },
        Outcome::Incomplete(ex) => Status::Incomplete(*ex),
    };

    render_explain(
        out,
        args,
        file,
        &input,
        resolved,
        &eval,
        status,
        range.as_ref(),
        encoding,
        remaining_detail_budget(budget, eval.report().usage()),
    )?;
    Ok(status.exit())
}

#[allow(clippy::too_many_arguments)]
fn render_explain(
    out: &mut Output,
    args: &Args,
    file: &OsStr,
    input: &[u8],
    resolved: &ResolvedPolicy,
    eval: &Evaluation<'_>,
    status: Status,
    range: Option<&ByteSpan>,
    encoding: InputEncoding,
    detail_allowance: usize,
) -> Result<(), (u8, String)> {
    let report = eval.report();
    let policy = eval.policy();
    let usage = report.usage();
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
    let complete_detail = !matches!(status, Status::Incomplete(_));
    let source_detail = if args.detail && complete_detail {
        detail.source(Some(input))
    } else {
        if args.detail && !complete_detail {
            detail.unavailable = true;
        }
        None
    };
    let accepted_slice = if complete_detail {
        eval.accepted().and_then(|acc| {
            let bytes = acc.as_str().as_bytes();
            detail.source(Some(bytes))
        })
    } else {
        None
    };
    let range_slice = if complete_detail
        && let Some(r) = range
        && let Some(slice) = input.get(r.clone())
    {
        detail.source(Some(slice))
    } else {
        None
    };

    let refused_candidate_detail = if args.detail && complete_detail {
        match eval.outcome() {
            Outcome::Refuse(refused) => refused
                .diagnostic_candidate()
                .and_then(|cand| detail.source(Some(cand.as_bytes()))),
            _ => None,
        }
    } else {
        None
    };

    let candidate_excerpt: Option<(Range<usize>, &[u8])> = match eval.outcome() {
        Outcome::Refuse(refused) if complete_detail => {
            if let Some(full) = refused_candidate_detail {
                Some((0..full.len(), full))
            } else {
                refused.diagnostic_candidate().and_then(|cand| {
                    let end = floor_char_boundary(cand, 128);
                    cand.as_bytes().get(..end).map(|slice| (0..end, slice))
                })
            }
        }
        _ => None,
    };

    out.render_doc(
        args,
        "explain",
        status,
        decision,
        findings_incomplete,
        |fields| {
            fields.full(|out| {
                if args.json {
                    write!(out, ",\"encoding\":\"{}\",\"path\":", encoding.id())?;
                    json_escaped(out, file.as_encoded_bytes())?;
                    write!(out, ",\"range\":")?;
                    if let Some(r) = range {
                        write!(out, "[{},{}]", r.start, r.end)?;
                    } else {
                        out.write_all(b"null")?;
                    }
                    if let Status::Incomplete(ex) = status {
                        write!(
                            out,
                            ",\"exhaustion_detail\":\"{}\"",
                            exhaustion_hyphen_id(ex)
                        )?;
                    }
                    write!(out, ",\"policy\":")?;
                    json_policy(out, policy, resolved)?;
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
                        out.write_all(b"null")?;
                    }

                    write!(out, ",\"deciding_evidence\":")?;
                    if let Outcome::Refuse(refused) = eval.outcome() {
                        write!(out, "{{\"reason\":")?;
                        json_string(out, &ReasonFmt(refused.reason(), policy.edition()).to_string())?;
                        write!(out, ",\"target\":")?;
                        json_string(out, &deciding_target_label(refused.deciding_refusal()))?;
                        write!(out, ",\"deciding_refusal\":")?;
                        json_deciding_refusal(out, refused.deciding_refusal())?;
                        write!(out, ",\"attribution\":")?;
                        json_attribution(out, refused.attribution())?;
                        write!(out, ",\"original_hex\":")?;
                        match original_hex_for_attribution(refused.attribution(), input) {
                            Some(hex) => json_string(out, &hex)?,
                            None => out.write_all(b"null")?,
                        }
                        if let Some(r) = range {
                            write!(out, ",\"in_range\":")?;
                            match attribution_in_range(refused.attribution(), r) {
                                Some(v) => write!(out, "{v}")?,
                                None => out.write_all(b"null")?,
                            }
                        }
                        write!(out, ",\"candidate_excerpt\":")?;
                        if let Some((ref span, slice)) = candidate_excerpt {
                            write!(out, "{{\"span\":[{},{}],\"text\":", span.start, span.end)?;
                            json_escaped(out, slice)?;
                            out.write_all(b"}")?;
                        } else {
                            out.write_all(b"null")?;
                        }
                        out.write_all(b"}")?;
                    } else {
                        out.write_all(b"null")?;
                    }

                    let accepted_bytes = eval.accepted().map(|a| a.as_str().as_bytes());
                    write!(out, ",\"repairs\":[")?;
                    for (i, rec) in eval.ledger().records().iter().enumerate() {
                        comma(out, i)?;
                        write_repair_json(out, rec, input, accepted_bytes, range)?;
                    }
                    write!(
                        out,
                        "],\"omitted_findings\":{},\"findings\":[",
                        report.omitted_findings()
                    )?;
                    for (i, finding) in report.findings().iter().enumerate() {
                        comma(out, i)?;
                        json_finding(out, policy.edition(), finding)?;
                    }
                    write!(out, "],\"accepted\":")?;
                    if let Some(acc) = accepted_slice {
                        write!(out, "{{\"span\":[0,{}],\"text\":", acc.len())?;
                        json_escaped(out, acc)?;
                        write!(out, ",\"hex\":")?;
                        json_string(out, &format_hex(acc))?;
                        out.write_all(b"}")?;
                    } else {
                        out.write_all(b"null")?;
                    }
                    write!(out, ",\"range_excerpt\":")?;
                    if let (Some(r), Some(slice)) = (range, range_slice) {
                        write!(out, "{{\"span\":[{},{}],\"raw_hex\":", r.start, r.end)?;
                        json_string(out, &format_hex(slice))?;
                        write!(out, ",\"escaped\":")?;
                        json_escaped(out, slice)?;
                        out.write_all(b"}")?;
                    } else {
                        out.write_all(b"null")?;
                    }
                    if let Some(src) = source_detail {
                        json_source(out, "source", src)?;
                    }
                    if let Some(cand) = refused_candidate_detail {
                        write!(
                            out,
                            ",\"refused_candidate_span\":[0,{}],\"refused_candidate\":",
                            cand.len()
                        )?;
                        json_escaped(out, cand)?;
                    }
                    write!(
                        out,
                        ",\"usage\":{{\"accounting\":\"{}\",\"input_bytes\":{},\"output_bytes\":{},\"mandatory_work\":{},\"optional_work\":{},\"live_working_storage_bytes\":{},\"peak_working_storage_bytes\":{},\"live_optional_storage_bytes\":{},\"peak_optional_storage_bytes\":{}}}",
                        text_policy::ACCOUNTING_EDITION,
                        usage.input_bytes(),
                        usage.output_bytes(),
                        usage.work(),
                        usage.optional_work(),
                        usage.live_working_storage_bytes(),
                        usage.peak_working_storage_bytes(),
                        usage.live_optional_storage_bytes(),
                        usage.peak_optional_storage_bytes()
                    )?;
                    return Ok(());
                }

                // Human output
                write_policy_identity_human(out, policy, resolved)?;

                if let Some(counts) = report.output_counts().or_else(|| report.input_counts()) {
                    out.write_all(b"  counts   ")?;
                    human_counts_body(out, *counts)?;
                    writeln!(out)?;
                }
                    if let Some(r) = range {
                        write!(out, "  range    [{}..{})", r.start, r.end)?;
                        if let Some(slice) = range_slice {
                            out.write_all(b"  hex: ")?;
                            if slice.is_empty() {
                                out.write_all(b"(empty)")?;
                            } else {
                                write_hex(out, slice)?;
                            }
                            write!(out, "  \"{}\"", escape(slice))?;
                        }
                        writeln!(out)?;
                    }

                match eval.outcome() {
                    Outcome::Pass(acc) => {
                        let accepted_bytes = acc.as_str().as_bytes();
                        if let Some(slice) = accepted_slice {
                            writeln!(
                                out,
                                "  accepted [0..{})  \"{}\"",
                                slice.len(),
                                escape(slice)
                            )?;
                        }
                        if eval.ledger().records().is_empty() {
                            writeln!(out, "  repairs  none")?;
                        } else {
                            let mut out_of_range = 0usize;
                            for rec in eval.ledger().records() {
                                if let Some(r) = range
                                    && attribution_in_range(rec.attribution(), r) == Some(false)
                                {
                                    out_of_range += 1;
                                    continue;
                                }
                                write_repair_human(out, rec, input, Some(accepted_bytes), range)?;
                            }
                            if out_of_range > 0 {
                                writeln!(
                                    out,
                                    "  {} repair{} outside --range",
                                    out_of_range,
                                    plural(out_of_range)
                                )?;
                            }
                        }
                    }
                    Outcome::Refuse(refused) => {
                        let target = deciding_target_label(refused.deciding_refusal());
                        write!(out, "  deciding {target} | span ")?;
                        write_original_span_summary(out, refused.attribution())?;
                        if let Some(r) = range {
                            match attribution_in_range(refused.attribution(), r) {
                                Some(true) => out.write_all(b" [in range]")?,
                                Some(false) => out.write_all(b" [outside range]")?,
                                None => {}
                            }
                        }
                        writeln!(out)?;
                        out.write_all(b"           original hex: ")?;
                        if let Some(hex) =
                            original_hex_for_attribution(refused.attribution(), input)
                        {
                            if hex.is_empty() {
                                out.write_all(b"(empty)")?;
                            } else {
                                out.write_all(hex.as_bytes())?;
                            }
                        } else {
                            out.write_all(b"unavailable")?;
                        }
                        writeln!(out)?;
                        if let Some((ref span, slice)) = candidate_excerpt {
                            writeln!(
                                out,
                                "  candidate [{}..{})  \"{}\"",
                                span.start,
                                span.end,
                                escape(slice)
                            )?;
                        } else if matches!(
                            refused.reason(),
                            text_policy::RefusalReason::InvalidEncoding(_)
                        ) {
                            writeln!(out, "  candidate none (encoding failed before decoding)")?;
                        } else {
                            writeln!(out, "  candidate unavailable")?;
                        }
                    }
                    Outcome::Incomplete(ex) => {
                        writeln!(out, "  exhaustion {}", exhaustion_hyphen_id(*ex))?;
                    }
                }

                if !matches!(status, Status::Incomplete(_)) {
                    let mut out_of_range_findings = 0usize;
                    for finding in report.findings() {
                        if let Some(r) = range
                            && attribution_in_range(finding.attribution(), r) == Some(false)
                        {
                            out_of_range_findings += 1;
                            continue;
                        }
                        write!(out, "  finding ")?;
                        human_attribution(out, finding.attribution())?;
                        write!(out, "  ")?;
                        human_kind_detail(out, policy.edition(), finding.kind())?;
                        match finding.matcher() {
                            PolicyMatcher::Rule(id) => write!(out, " ({})", id.as_str())?,
                            PolicyMatcher::Repertoire => write!(out, " (repertoire@1)")?,
                            _ => {}
                        }
                        if range.is_some() {
                            write!(out, " [in range]")?;
                        }
                        writeln!(out)?;
                    }
                    if out_of_range_findings > 0 {
                        writeln!(
                            out,
                            "  {} finding{} outside --range",
                            out_of_range_findings,
                            plural(out_of_range_findings)
                        )?;
                    }
                    if report.omitted_findings() > 0 {
                        writeln!(
                            out,
                            "  {} finding{} omitted by the findings budget",
                            report.omitted_findings(),
                            plural(report.omitted_findings())
                        )?;
                    }
                }

                if let Some(src) = source_detail {
                    writeln!(out, "  Source {}  {}", super::quote(file), escape(src))?;
                }

                writeln!(
                    out,
                    "  accounting  mandatory: {} work, peak {} B storage | optional: {} work, peak {} B storage ({})",
                    usage.work(),
                    usage.peak_working_storage_bytes(),
                    usage.optional_work(),
                    usage.peak_optional_storage_bytes(),
                    text_policy::ACCOUNTING_EDITION
                )?;
                Ok(())
            })?;

            if args.json {
                fields.retain(|out, compact| {
                    let start = out.bytes().len();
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
                        out.truncate(start);
                        Ok(())
                    } else {
                        out.write_all(b"]")
                    }
                })?;
            } else {
                for limit in report.limits() {
                    fields.full(|out| human_limit(out, limit))?;
                }
            }

            detail.finish(fields, args.json)
        },
    )
}
