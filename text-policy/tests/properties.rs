#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use bounded_unicode::{Edition, ScalarClasses};
use text_policy::{
    Attribution, BomMode, Budget, DecidingRefusal, DecidingTarget, EncodingErrorKind, Evaluation,
    Execution, Exhaustion, FieldId, IngressConfig, IngressMode, Input, JcsValue, Limits,
    MeasureOutcome, Offset, Outcome, PackId, PackSet, ParseLimits, PolicyBuilder,
    PolicyDocumentError, PolicySpec, Profile, RawReplayRecord, RefusalClass, RefusalReason,
    RepairConflictCause, RepairImpact, RepairLedger, Repertoire, ReportOptions, ResolvedPolicy,
    RuleId, SourceEncoding, SourceId, Span, Unit, Workspace, canonical_policy_digest_hex,
    edition_manifest_digest_hex, measure_input,
};
use unicode_normalization::UnicodeNormalization;

type TestResult = Result<(), String>;

const PACKS: [PackId; 4] = [
    PackId::LATIN_V1,
    PackId::GREEK_LIMITED_V1,
    PackId::CYRILLIC_LIMITED_V1,
    PackId::CJK_LIMITED_V1,
];

const PACK_COMBINATIONS: usize = 1 << PACKS.len();

fn generous_budget() -> Budget {
    Budget::for_max_input(16_384)
}

fn default_report_options() -> ReportOptions {
    ReportOptions::new()
}

fn pack_set_for_mask(mask: usize) -> Result<PackSet, String> {
    let packs = PACKS
        .iter()
        .enumerate()
        .filter(|(idx, _)| (mask & (1usize << *idx)) != 0)
        .map(|(_, &pack)| pack);
    PackSet::new(packs).map_err(|err| format!("PackSet::new({mask}) failed: {err:?}"))
}

fn field_profile_for_mask(field: FieldId, mask: usize) -> Result<Profile, String> {
    let packs = pack_set_for_mask(mask)?;
    Profile::from_field(
        field,
        Repertoire::packs(packs),
        Limits::empty(),
        IngressConfig::strict_text(),
    )
    .map_err(|err| format!("Profile::from_field({field}, {mask}) failed: {err:?}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LedgerEntrySnapshot {
    rule: RuleId,
    impact: RepairImpact,
    start: usize,
    end: usize,
    replacement: String,
    final_span: Option<(Offset, Offset)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DecidingSnapshot {
    Pass {
        output: Vec<u8>,
        ledger: Vec<LedgerEntrySnapshot>,
    },
    Refuse {
        class: RefusalClass,
        target: DecidingTarget,
        attribution_non_unavailable: bool,
    },
    Incomplete(Exhaustion),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MonotonicDecision {
    Pass(Vec<u8>),
    Refuse(RefusalClass, DecidingTarget),
}

type IngressForm<'a> = (
    &'static str,
    Input<'a>,
    SourceEncoding,
    Option<(Offset, Offset)>,
);
type MalformedIngressCase<'a> = (
    &'static str,
    Input<'a>,
    EncodingErrorKind,
    (Offset, Offset),
    Option<(Offset, Offset)>,
);

fn snapshot_evaluation(eval: &Evaluation<'_>) -> DecidingSnapshot {
    match eval.outcome() {
        Outcome::Pass(acc) => {
            let ledger = acc
                .ledger()
                .records()
                .iter()
                .map(|rec| {
                    let range = rec.pass_input_range();
                    LedgerEntrySnapshot {
                        rule: rec.rule(),
                        impact: rec.impact(),
                        start: range.start,
                        end: range.end,
                        replacement: rec.replacement().to_owned(),
                        final_span: rec.final_span().map(|s| (s.start(), s.end())),
                    }
                })
                .collect();
            DecidingSnapshot::Pass {
                output: acc.as_str().as_bytes().to_vec(),
                ledger,
            }
        }
        Outcome::Refuse(refused) => DecidingSnapshot::Refuse {
            class: refused.deciding_refusal().class(),
            target: *refused.deciding_refusal().target(),
            attribution_non_unavailable: !matches!(refused.attribution(), Attribution::Unavailable),
        },
        Outcome::Incomplete(ex) => DecidingSnapshot::Incomplete(*ex),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RefusalSignature {
    class: RefusalClass,
    target: DecidingTarget,
    source: SourceId,
}

fn refusal_signature(deciding: &DecidingRefusal) -> RefusalSignature {
    RefusalSignature {
        class: deciding.class(),
        target: *deciding.target(),
        source: deciding.source(),
    }
}

fn eval_via_evaluate_in<'a>(
    profile: &Profile,
    input: Input<'a>,
    budget: Budget,
    options: &ReportOptions,
) -> Result<(SourceId, DecidingSnapshot), String> {
    let mut exec = Execution::new(budget);
    let handle = exec
        .register_source(input)
        .map_err(|err| format!("register_source failed: {err:?}"))?;
    let source_id = handle.id();
    let eval = profile
        .evaluate_in(handle, &mut exec, options)
        .map_err(|err| format!("evaluate_in failed: {err:?}"))?;
    Ok((source_id, snapshot_evaluation(&eval)))
}

fn eval_via_evaluate_into<'a>(
    profile: &Profile,
    input: Input<'a>,
    budget: Budget,
    options: &ReportOptions,
) -> Result<(SourceId, DecidingSnapshot), String> {
    let mut exec = Execution::new(budget);
    let mut ws = Workspace::new();
    let handle = exec
        .register_source(input)
        .map_err(|err| format!("register_source failed: {err:?}"))?;
    let source_id = handle.id();
    let eval = profile
        .evaluate_into(handle, &mut exec, &mut ws, options)
        .map_err(|err| format!("evaluate_into failed: {err:?}"))?;
    Ok((source_id, snapshot_evaluation(&eval)))
}

fn encode_utf16_le(text: &str, with_bom: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if with_bom {
        out.extend_from_slice(&[0xFF, 0xFE]);
    }
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn encode_utf16_be(text: &str, with_bom: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if with_bom {
        out.extend_from_slice(&[0xFE, 0xFF]);
    }
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out
}

fn encode_utf8_bom(text: &str) -> Vec<u8> {
    let mut out = vec![0xEF, 0xBB, 0xBF];
    out.extend_from_slice(text.as_bytes());
    out
}

fn pack_union_corpus() -> Vec<&'static str> {
    vec![
        "",
        "hello world",
        "Hyvää päivää, ystävä!",
        "e\u{0301}",
        "hy\u{00AD}phen\u{00A0}e\u{0301}",
        "a\u{200B}\r \n",
        "\t\u{00A0}a\u{2010}e\u{0301} \r\n",
        "Καλημέρα σας, πώς είστε;",
        "α\u{0301}β",
        "Всё хорошо, ещё увидимся.",
        "Українська мова єднає, ґанок біля хати.",
        "今天我们一起学习中文。",
        "二〇二六年に会いましょう。",
        "안녕하세요! 같이 한글을 읽어요.",
        "ㄱ자 모양",
        "「おはよう」\u{3000}みんな",
        "Tシャツ iPhone用 K팝",
        "p\u{0430}ypal",
        "A漢한",
        "a  b",
        "a\nb",
        " \t ",
        "a \u{0301}",
        "a\u{202E}b",
        "\x00abc",
        "\u{212A}",
        "\u{E000}",
        "\u{0378}",
        "😀",
        "a \u{0301} \n",
        "Kalāʻau",
        "𠮷田",
        "𠮷\u{3000}田",
        "สวัสดี\u{200B}ครับ",
        "#\u{FE0F}\u{20E3}",
        "\u{2800}",
        "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
        " \u{0E33}\u{3000}",
        "a \u{0EB3} \nb",
        "a \u{FF9E} \n",
        "\u{00A0}\u{1F3FB}\u{2009}",
        "กำ",
        "ກຳ",
        "ｶﾞ",
        "👍🏻",
    ]
}

// 1. Pack union never turns Pass into Refuse.
#[test]
fn pack_union_never_turns_pass_into_refuse() -> TestResult {
    let budget = generous_budget();
    let opts = default_report_options();
    let corpus = pack_union_corpus();

    for &field in FieldId::ALL {
        let profiles: Vec<Profile> = (1..PACK_COMBINATIONS)
            .map(|mask| field_profile_for_mask(field, mask))
            .collect::<Result<_, _>>()?;

        for &input in &corpus {
            let mut snapshots = Vec::with_capacity(profiles.len());
            for (idx, profile) in profiles.iter().enumerate() {
                let eval_snap = snapshot_evaluation(&profile.evaluate(input, budget));
                let (_, in_snap) = eval_via_evaluate_in(profile, Input::str(input), budget, &opts)?;
                let (_, into_snap) =
                    eval_via_evaluate_into(profile, Input::str(input), budget, &opts)?;
                assert_eq!(
                    eval_snap,
                    in_snap,
                    "field={field} mask={} input={input:?}",
                    idx + 1
                );
                assert_eq!(
                    eval_snap,
                    into_snap,
                    "field={field} mask={} input={input:?}",
                    idx + 1
                );
                snapshots.push(eval_snap);
            }

            for (idx, snap) in snapshots.iter().enumerate() {
                let DecidingSnapshot::Pass { output, .. } = snap else {
                    continue;
                };
                let mask = idx + 1;
                for bit in 0..PACKS.len() {
                    if (mask & (1usize << bit)) != 0 {
                        continue;
                    }
                    let expanded_mask = mask | (1usize << bit);
                    let Some(expanded_snap) = snapshots.get(expanded_mask - 1) else {
                        return Err(format!("missing snapshot for mask {expanded_mask}"));
                    };
                    match expanded_snap {
                        DecidingSnapshot::Pass {
                            output: expanded_out,
                            ..
                        } => {
                            assert_eq!(
                                expanded_out,
                                output,
                                "{field}: adding pack {} changed output for {input:?} (mask {mask} -> {expanded_mask})",
                                PACKS.get(bit).map_or("?", |p| p.as_str())
                            );
                        }
                        other => {
                            return Err(format!(
                                "{field}: adding pack {} turned Pass into {other:?} for {input:?} (mask {mask} -> {expanded_mask})",
                                PACKS.get(bit).map_or("?", |p| p.as_str())
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

// 2. Idempotence for named fields and documented custom counterexample.
#[test]
fn idempotence_for_named_fields_and_custom_counterexample() -> TestResult {
    let budget = generous_budget();
    let opts = default_report_options();
    let corpus = pack_union_corpus();

    for &field in FieldId::ALL {
        for mask in 1..PACK_COMBINATIONS {
            let profile = field_profile_for_mask(field, mask)?;
            for &input in &corpus {
                let eval = profile.evaluate(input, budget);
                let Some(acc) = eval.accepted() else {
                    continue;
                };
                let accepted_str = acc.as_str();

                // Re-enter via evaluate, evaluate_in, and evaluate_into under a fresh budget.
                let re_eval = profile.evaluate(accepted_str, budget);
                let Some(re_acc) = re_eval.accepted() else {
                    return Err(format!(
                        "{field} mask={mask} re-entry via evaluate failed: {:?}",
                        re_eval.outcome()
                    ));
                };
                assert_eq!(re_acc.as_str().as_bytes(), accepted_str.as_bytes());
                assert!(re_acc.ledger().is_empty());

                let (_, re_in) =
                    eval_via_evaluate_in(&profile, Input::str(accepted_str), budget, &opts)?;
                assert_eq!(
                    re_in,
                    DecidingSnapshot::Pass {
                        output: accepted_str.as_bytes().to_vec(),
                        ledger: Vec::new(),
                    },
                    "{field} mask={mask} evaluate_in re-entry for {input:?}"
                );

                let (_, re_into) =
                    eval_via_evaluate_into(&profile, Input::str(accepted_str), budget, &opts)?;
                assert_eq!(
                    re_into,
                    DecidingSnapshot::Pass {
                        output: accepted_str.as_bytes().to_vec(),
                        ledger: Vec::new(),
                    },
                    "{field} mask={mask} evaluate_into re-entry for {input:?}"
                );
            }
        }
    }

    // Unrestricted field profiles (prose@1, label@1): idempotent on all accepted outputs,
    // and "a \u{0301} \n" is refused on the first pass of unrestricted prose@1 by detached-marks@1.
    for &field in FieldId::ALL {
        let profile = Profile::from_field(
            field,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|err| format!("Profile::from_field({field}, unrestricted) failed: {err:?}"))?;

        for &input in &corpus {
            let eval = profile.evaluate(input, budget);
            if field == FieldId::PROSE_V1 && input == "a \u{0301} \n" {
                match eval.outcome() {
                    Outcome::Refuse(refused) => {
                        assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
                        assert_eq!(
                            refused.deciding_refusal().target(),
                            &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1)
                        );
                    }
                    other => {
                        return Err(format!(
                            "prose@1 unrestricted on \"a \\u{{0301}} \\n\": expected detached-marks@1 refusal, got {other:?}"
                        ));
                    }
                }
            }

            let Some(acc) = eval.accepted() else {
                continue;
            };
            let accepted_str = acc.as_str();

            let re_eval = profile.evaluate(accepted_str, budget);
            let Some(re_acc) = re_eval.accepted() else {
                return Err(format!(
                    "{field} unrestricted re-entry via evaluate failed on {input:?}: {:?}",
                    re_eval.outcome()
                ));
            };
            assert_eq!(re_acc.as_str().as_bytes(), accepted_str.as_bytes());
            assert!(re_acc.ledger().is_empty());

            let (_, re_in) =
                eval_via_evaluate_in(&profile, Input::str(accepted_str), budget, &opts)?;
            assert_eq!(
                re_in,
                DecidingSnapshot::Pass {
                    output: accepted_str.as_bytes().to_vec(),
                    ledger: Vec::new(),
                },
                "{field} unrestricted evaluate_in re-entry for {input:?}"
            );

            let (_, re_into) =
                eval_via_evaluate_into(&profile, Input::str(accepted_str), budget, &opts)?;
            assert_eq!(
                re_into,
                DecidingSnapshot::Pass {
                    output: accepted_str.as_bytes().to_vec(),
                    ledger: Vec::new(),
                },
                "{field} unrestricted evaluate_into re-entry for {input:?}"
            );
        }
    }

    // Known documented exception: unrestricted custom repair(line-end-whitespace@1) on "a \u{0301} \n".
    let resolved = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .repair(RuleId::LINE_END_WHITESPACE_V1)
        .build()
        .map_err(|err| format!("build custom policy failed: {err:?}"))?;
    let custom = Profile::from_resolved_policy(resolved)
        .map_err(|err| format!("from_resolved_policy failed: {err:?}"))?;

    let sample = "a \u{0301} \n";
    let first = custom.evaluate(sample, budget);
    let Some(first_acc) = first.accepted() else {
        return Err(format!(
            "expected first custom pass, got {:?}",
            first.outcome()
        ));
    };
    assert_eq!(first_acc.as_str(), "a \u{0301}\n");
    assert_eq!(first_acc.ledger().len(), 1);

    let (_, first_in) = eval_via_evaluate_in(&custom, Input::str(sample), budget, &opts)?;
    let (_, first_into) = eval_via_evaluate_into(&custom, Input::str(sample), budget, &opts)?;
    assert_eq!(snapshot_evaluation(&first), first_in);
    assert_eq!(snapshot_evaluation(&first), first_into);

    let mut exec_in = Execution::new(budget);
    let mut exec_into = Execution::new(budget);
    let mut ws_into = Workspace::new();
    let h_in = exec_in
        .register_source(Input::str(first_acc.as_str()))
        .map_err(|e| format!("{e:?}"))?;
    let h_into = exec_into
        .register_source(Input::str(first_acc.as_str()))
        .map_err(|e| format!("{e:?}"))?;
    for (entry_name, re_eval) in [
        ("evaluate", custom.evaluate(first_acc.as_str(), budget)),
        (
            "evaluate_in",
            custom
                .evaluate_in(h_in, &mut exec_in, &opts)
                .map_err(|e| format!("{e:?}"))?,
        ),
        (
            "evaluate_into",
            custom
                .evaluate_into(h_into, &mut exec_into, &mut ws_into, &opts)
                .map_err(|e| format!("{e:?}"))?,
        ),
    ] {
        match re_eval.outcome() {
            Outcome::Refuse(refused) => {
                assert_eq!(
                    refused.deciding_refusal().class(),
                    RefusalClass::RepairConflict(RepairConflictCause::ChangesGraphemeSegmentation),
                    "{entry_name}"
                );
                assert_eq!(
                    refused.deciding_refusal().target(),
                    &DecidingTarget::Rule(RuleId::LINE_END_WHITESPACE_V1),
                    "{entry_name}"
                );
            }
            other => {
                return Err(format!(
                    "{entry_name}: expected RepairConflict on re-entry, got {other:?}"
                ));
            }
        }
    }

    Ok(())
}

// 3. ReportOptions never change verdict, deciding tuple, accepted output, or repair ledger.
#[test]
fn report_options_never_change_verdict_or_deciding_tuple() -> TestResult {
    let resolved_a = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .field(FieldId::PROSE_V1)
        .allow(PackId::LATIN_V1)
        .max_limit(Unit::Bytes, 16)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let profile_a = Profile::from_resolved_policy(resolved_a).map_err(|e| format!("{e:?}"))?;

    let resolved_b = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .field(FieldId::LABEL_V1)
        .allow(PackId::LATIN_V1)
        .max_limit(Unit::Graphemes, 8)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let profile_b = Profile::from_resolved_policy(resolved_b).map_err(|e| format!("{e:?}"))?;

    // Full 32-combination toggle matrix over ReportOptions.
    let mut all_options = Vec::with_capacity(32);
    for mask in 0u8..32 {
        let counts = (mask & 1) != 0;
        let findings = if (mask & 2) != 0 { 64 } else { 0 };
        let observations = if (mask & 4) != 0 { 64 } else { 0 };
        let refused_candidate = (mask & 8) != 0;
        let edit_map = (mask & 16) != 0;
        all_options.push(
            ReportOptions::new()
                .counts(counts)
                .findings(findings)
                .observations(observations)
                .refused_candidate(refused_candidate)
                .edit_map(edit_map),
        );
    }

    // Single-shot evaluate_with_options across representative work budgets.
    let inputs = [
        "e\u{0301} ok",
        "a\r\u{200B}b",
        "\x03\u{202E}x",
        "a \u{0301}",
        "12345678901234567",
        "p\u{0430}ypal",
    ];
    for &input in &inputs {
        for work in [0u64, 5, 15, 30, 60, 200, 10_000] {
            let budget = Budget::new()
                .with_input_bytes(256)
                .with_output_bytes(256)
                .with_working_storage_bytes(65_536)
                .with_work(work);
            let Some(first_opts) = all_options.first() else {
                return Err("empty options matrix".to_owned());
            };
            let base_eval = profile_a.evaluate_with_options(input, budget, first_opts);
            let base_snap = snapshot_evaluation(&base_eval);
            let base_attr = match base_eval.outcome() {
                Outcome::Refuse(r) => Some(r.attribution().clone()),
                _ => None,
            };

            for opts in &all_options {
                let varied = profile_a.evaluate_with_options(input, budget, opts);
                assert_eq!(
                    snapshot_evaluation(&varied),
                    base_snap,
                    "single-shot ReportOptions changed outcome at work={work} for {input:?}"
                );
                if let (Some(expected_attr), Outcome::Refuse(r)) = (&base_attr, varied.outcome()) {
                    assert_eq!(r.attribution(), expected_attr);
                    assert_eq!(
                        refusal_signature(r.deciding_refusal()),
                        match base_eval.outcome() {
                            Outcome::Refuse(br) => refusal_signature(br.deciding_refusal()),
                            _ => return Err("unreachable mismatch".to_owned()),
                        }
                    );
                }
            }
        }
    }

    // Two-field shared Execution (both evaluate_in and evaluate_into, with and without tight budget).
    for &(field_a_in, field_b_in) in &[
        ("e\u{0301}\u{200B}", "ok"),
        ("a\u{00A0}b", "\t\u{2010}e\u{0301} "),
        ("a \u{0301}", "ok"),
        ("a\u{00A0}b", "123456789"),
    ] {
        for budget in [
            Budget::new()
                .with_input_bytes(1024)
                .with_output_bytes(1024)
                .with_working_storage_bytes(65_536)
                .with_work(20_000),
            Budget::new()
                .with_input_bytes(1024)
                .with_output_bytes(1024)
                .with_working_storage_bytes(65_536)
                .with_work(20_000)
                .with_optional_work(128)
                .with_optional_storage_bytes(4096),
        ] {
            let mut baseline_in: Option<(DecidingSnapshot, DecidingSnapshot)> = None;
            let mut baseline_into: Option<(DecidingSnapshot, DecidingSnapshot)> = None;

            for opts in &all_options {
                // evaluate_in two-field shared Execution (including re-entry when A passes)
                let mut exec_in = Execution::new(budget);
                let ha = exec_in
                    .register_source(Input::str(field_a_in))
                    .map_err(|e| format!("{e:?}"))?;
                let hb = exec_in
                    .register_source(Input::str(field_b_in))
                    .map_err(|e| format!("{e:?}"))?;
                let eva_in = profile_a
                    .evaluate_in(ha, &mut exec_in, opts)
                    .map_err(|e| format!("{e:?}"))?;
                let snap_a_in = snapshot_evaluation(&eva_in);
                let evb_in = if let Some(acc_a) = eva_in.accepted() {
                    if let Some(reentry_handle) = acc_a.as_source_handle() {
                        let _re = profile_b
                            .evaluate_in(reentry_handle, &mut exec_in, opts)
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    profile_b
                        .evaluate_in(hb, &mut exec_in, opts)
                        .map_err(|e| format!("{e:?}"))?
                } else {
                    profile_b
                        .evaluate_in(hb, &mut exec_in, opts)
                        .map_err(|e| format!("{e:?}"))?
                };
                let snap_b_in = snapshot_evaluation(&evb_in);

                if let Some((exp_a, exp_b)) = &baseline_in {
                    assert_eq!(&snap_a_in, exp_a);
                    assert_eq!(&snap_b_in, exp_b);
                } else {
                    baseline_in = Some((snap_a_in, snap_b_in));
                }

                // evaluate_into two-field shared Execution
                let mut exec_into = Execution::new(budget);
                let mut ws_a = Workspace::new();
                let mut ws_b = Workspace::new();
                let ha2 = exec_into
                    .register_source(Input::str(field_a_in))
                    .map_err(|e| format!("{e:?}"))?;
                let hb2 = exec_into
                    .register_source(Input::str(field_b_in))
                    .map_err(|e| format!("{e:?}"))?;
                let eva_into = profile_a
                    .evaluate_into(ha2, &mut exec_into, &mut ws_a, opts)
                    .map_err(|e| format!("{e:?}"))?;
                let snap_a_into = snapshot_evaluation(&eva_into);
                let evb_into = profile_b
                    .evaluate_into(hb2, &mut exec_into, &mut ws_b, opts)
                    .map_err(|e| format!("{e:?}"))?;
                let snap_b_into = snapshot_evaluation(&evb_into);

                if let Some((exp_a, exp_b)) = &baseline_into {
                    assert_eq!(&snap_a_into, exp_a);
                    assert_eq!(&snap_b_into, exp_b);
                } else {
                    baseline_into = Some((snap_a_into, snap_b_into));
                }
            }
        }
    }

    Ok(())
}

// 4 & 5. Decision monotonicity and output stability across entrypoints, budgets, and ingress forms.
#[test]
fn decision_monotonicity_and_output_stability_across_entrypoints() -> TestResult {
    let valid_profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .repair(RuleId::PASTE_DEBRIS_V1)
            .repair(RuleId::NON_NFC_V1)
            .reject(RuleId::CONTROLS_V1)
            .max_limit(Unit::Scalars, 16)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    )
    .map_err(|e| format!("{e:?}"))?;

    let conflict_profile = field_profile_for_mask(FieldId::PROSE_V1, 1)?;
    let limit_max_profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .max_limit(Unit::Scalars, 2)
            .max_limit(Unit::Utf16Units, 1)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    )
    .map_err(|e| format!("{e:?}"))?;
    let limit_min_profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .allow(PackId::LATIN_V1)
            .min_limit(Unit::Scalars, 2)
            .min_limit(Unit::Graphemes, 2)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    )
    .map_err(|e| format!("{e:?}"))?;

    let cases: [(&str, &str, &Profile); 6] = [
        ("valid_unchanged", "hello", &valid_profile),
        ("repaired", "a\r\u{200B}e\u{0301}b", &valid_profile),
        ("rule_refused", "a\r\u{0344}", &valid_profile),
        ("conflict_refused", "a \u{0301}", &conflict_profile),
        ("max_limit_refused", "ab\rc", &limit_max_profile),
        ("min_limit_refused", "a", &limit_min_profile),
    ];

    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0);

    for (case_name, text, profile) in cases {
        let units: Vec<u16> = text.encode_utf16().collect();
        let le = encode_utf16_le(text, false);
        let be = encode_utf16_be(text, false);
        let forms = [
            ("str", Input::str(text)),
            ("utf8", Input::utf8_bytes(text.as_bytes())),
            ("utf16le", Input::utf16_le_bytes(&le)),
            ("utf16be", Input::utf16_be_bytes(&be)),
            ("utf16units", Input::utf16_units(&units)),
        ];

        // Expected canonical full-budget result from evaluate on Str.
        let full_eval = profile.evaluate_with_options(text, generous_budget(), &opts);
        let full_snap = snapshot_evaluation(&full_eval);
        assert!(
            !matches!(full_snap, DecidingSnapshot::Incomplete(_)),
            "{case_name} must decide under generous budget"
        );

        for (form_name, input) in forms {
            // Sweep Budget::work across evaluate, evaluate_in, and evaluate_into.
            let mut work_steps: Vec<u64> = (0..=40).collect();
            work_steps.extend([48, 64, 96, 128, 256, 1024, 16_384]);

            for entrypoint in ["evaluate", "evaluate_in", "evaluate_into"] {
                let mut decided: Option<MonotonicDecision> = None;

                for &work in &work_steps {
                    let budget = Budget::new()
                        .with_input_bytes(512)
                        .with_output_bytes(512)
                        .with_working_storage_bytes(65_536)
                        .with_work(work);

                    let mut ws = Workspace::new();
                    let eval_opt = match entrypoint {
                        "evaluate" => Some(profile.evaluate_with_options(input, budget, &opts)),
                        "evaluate_in" => {
                            let mut exec = Execution::new(budget);
                            match exec.register_source(input) {
                                Ok(h) => Some(
                                    profile
                                        .evaluate_in(h, &mut exec, &opts)
                                        .map_err(|e| format!("{e:?}"))?,
                                ),
                                Err(text_policy::RegisterError::WorkExhausted) => {
                                    assert!(
                                        decided.is_none(),
                                        "{case_name}/{form_name}/{entrypoint}: register_source exhausted after decision at work={work}"
                                    );
                                    None
                                }
                                Err(e) => {
                                    return Err(format!("unexpected register error: {e:?}"));
                                }
                            }
                        }
                        "evaluate_into" => {
                            let mut exec = Execution::new(budget);
                            match exec.register_source(input) {
                                Ok(h) => Some(
                                    profile
                                        .evaluate_into(h, &mut exec, &mut ws, &opts)
                                        .map_err(|e| format!("{e:?}"))?,
                                ),
                                Err(text_policy::RegisterError::WorkExhausted) => {
                                    assert!(
                                        decided.is_none(),
                                        "{case_name}/{form_name}/{entrypoint}: register_source exhausted after decision at work={work}"
                                    );
                                    None
                                }
                                Err(e) => {
                                    return Err(format!("unexpected register error: {e:?}"));
                                }
                            }
                        }
                        _ => return Err("unknown entrypoint".to_owned()),
                    };

                    let Some(ev) = eval_opt else {
                        continue;
                    };

                    match ev.outcome() {
                        Outcome::Incomplete(_) => {
                            assert!(
                                ev.accepted().is_none(),
                                "{case_name}/{form_name}/{entrypoint}: Incomplete must have accepted() == None"
                            );
                            assert!(
                                decided.is_none(),
                                "{case_name}/{form_name}/{entrypoint}: regressed to Incomplete at work={work}"
                            );
                        }
                        Outcome::Pass(acc) => {
                            let bytes = acc.as_str().as_bytes().to_vec();
                            let next = MonotonicDecision::Pass(bytes);
                            if let Some(prev) = &decided {
                                assert_eq!(
                                    prev, &next,
                                    "{case_name}/{form_name}/{entrypoint} at work={work}"
                                );
                            } else {
                                decided = Some(next);
                            }
                        }
                        Outcome::Refuse(refused) => {
                            let next = MonotonicDecision::Refuse(
                                refused.deciding_refusal().class(),
                                *refused.deciding_refusal().target(),
                            );
                            if let Some(prev) = &decided {
                                assert_eq!(
                                    prev, &next,
                                    "{case_name}/{form_name}/{entrypoint} at work={work}"
                                );
                            } else {
                                decided = Some(next);
                            }
                        }
                    }
                }
                assert!(
                    decided.is_some(),
                    "{case_name}/{form_name}/{entrypoint}: work sweep never reached a decision"
                );
            }

            // Sweep Budget::working_storage_bytes across evaluate, evaluate_in, and evaluate_into.
            let mut storage_steps: Vec<u64> = (0..=16).map(|i| i * 16).collect();
            storage_steps.extend([320, 512, 1024, 4096, 65_536]);

            for entrypoint in ["evaluate", "evaluate_in", "evaluate_into"] {
                let mut decided: Option<MonotonicDecision> = None;

                for &ws_bytes in &storage_steps {
                    let budget = Budget::new()
                        .with_input_bytes(512)
                        .with_output_bytes(512)
                        .with_working_storage_bytes(ws_bytes)
                        .with_work(10_000);

                    let mut ws = Workspace::new();
                    let eval_opt = match entrypoint {
                        "evaluate" => Some(profile.evaluate_with_options(input, budget, &opts)),
                        "evaluate_in" => {
                            let mut exec = Execution::new(budget);
                            match exec.register_source(input) {
                                Ok(h) => Some(
                                    profile
                                        .evaluate_in(h, &mut exec, &opts)
                                        .map_err(|e| format!("{e:?}"))?,
                                ),
                                Err(text_policy::RegisterError::WorkingStorageExhausted) => {
                                    assert!(
                                        decided.is_none(),
                                        "{case_name}/{form_name}/{entrypoint}: register_source storage exhausted after decision at ws={ws_bytes}"
                                    );
                                    None
                                }
                                Err(e) => {
                                    return Err(format!("unexpected register error: {e:?}"));
                                }
                            }
                        }
                        "evaluate_into" => {
                            let mut exec = Execution::new(budget);
                            match exec.register_source(input) {
                                Ok(h) => Some(
                                    profile
                                        .evaluate_into(h, &mut exec, &mut ws, &opts)
                                        .map_err(|e| format!("{e:?}"))?,
                                ),
                                Err(text_policy::RegisterError::WorkingStorageExhausted) => {
                                    assert!(
                                        decided.is_none(),
                                        "{case_name}/{form_name}/{entrypoint}: register_source storage exhausted after decision at ws={ws_bytes}"
                                    );
                                    None
                                }
                                Err(e) => {
                                    return Err(format!("unexpected register error: {e:?}"));
                                }
                            }
                        }
                        _ => return Err("unknown entrypoint".to_owned()),
                    };

                    let Some(ev) = eval_opt else {
                        continue;
                    };

                    match ev.outcome() {
                        Outcome::Incomplete(_) => {
                            assert!(ev.accepted().is_none());
                            assert!(
                                decided.is_none(),
                                "{case_name}/{form_name}/{entrypoint}: regressed to Incomplete at ws={ws_bytes}"
                            );
                        }
                        Outcome::Pass(acc) => {
                            let bytes = acc.as_str().as_bytes().to_vec();
                            let next = MonotonicDecision::Pass(bytes);
                            if let Some(prev) = &decided {
                                assert_eq!(
                                    prev, &next,
                                    "{case_name}/{form_name}/{entrypoint} at ws={ws_bytes}"
                                );
                            } else {
                                decided = Some(next);
                            }
                        }
                        Outcome::Refuse(refused) => {
                            let next = MonotonicDecision::Refuse(
                                refused.deciding_refusal().class(),
                                *refused.deciding_refusal().target(),
                            );
                            if let Some(prev) = &decided {
                                assert_eq!(
                                    prev, &next,
                                    "{case_name}/{form_name}/{entrypoint} at ws={ws_bytes}"
                                );
                            } else {
                                decided = Some(next);
                            }
                        }
                    }
                }
                assert!(
                    decided.is_some(),
                    "{case_name}/{form_name}/{entrypoint}: working_storage sweep never reached a decision"
                );
            }
        }
    }

    Ok(())
}

// Helper for verifying pass-by-pass splice reconstructability and edits-only-inside-repairs.
fn verify_ledger_splice_invariants(
    decoded_x: &str,
    accepted_y: &str,
    ledger: &RepairLedger,
    resolved: &ResolvedPolicy,
) -> TestResult {
    let replayed = ledger
        .replay(decoded_x, resolved)
        .map_err(|err| format!("ledger.replay failed on {decoded_x:?}: {err:?}"))?;
    assert_eq!(replayed, accepted_y);

    let raw_records: Vec<RawReplayRecord> = ledger.records().iter().map(Into::into).collect();
    let raw_replayed = RepairLedger::replay_raw(&raw_records, decoded_x, resolved)
        .map_err(|err| format!("RepairLedger::replay_raw failed on {decoded_x:?}: {err:?}"))?;
    assert_eq!(raw_replayed, accepted_y);

    // Track for every byte in `current` whether it originated untouched at `Some(orig_byte_idx)`
    // or was produced by a repair replacement (`None`).
    let mut current = decoded_x.to_owned();
    let mut origin_map: Vec<Option<usize>> = (0..decoded_x.len()).map(Some).collect();
    let mut consumed_orig_bytes = vec![false; decoded_x.len()];

    let mut idx = 0usize;
    let mut last_prio = 0u16;
    while let Some(first_rec) = ledger.records().get(idx) {
        let rule = first_rec.rule();
        let prio = rule
            .repair_priority()
            .ok_or_else(|| format!("non-repairable rule {rule} in ledger"))?;
        assert!(prio > last_prio, "repair groups out of priority order");
        last_prio = prio;

        let mut next_text = String::new();
        let mut next_origin: Vec<Option<usize>> = Vec::new();
        let mut cursor = 0usize;
        let mut first_in_group = true;

        while let Some(rec) = ledger.records().get(idx) {
            if rec.rule() != rule {
                break;
            }
            let range = rec.pass_input_range();
            assert!(!range.is_empty(), "empty pass_input_range for {rule}");
            assert!(
                range.end <= current.len(),
                "pass_input_range {range:?} out of bounds {}",
                current.len()
            );
            assert!(current.is_char_boundary(range.start));
            assert!(current.is_char_boundary(range.end));
            if first_in_group {
                assert!(range.start >= cursor);
                first_in_group = false;
            } else {
                assert!(
                    range.start > cursor,
                    "uncoalesced or overlapping records in {rule}: {cursor} vs {range:?}"
                );
            }

            let untouched_slice = current
                .get(cursor..range.start)
                .ok_or_else(|| "slice out of bounds".to_owned())?;
            next_text.push_str(untouched_slice);
            let untouched_origins = origin_map
                .get(cursor..range.start)
                .ok_or_else(|| "origin slice out of bounds".to_owned())?;
            next_origin.extend_from_slice(untouched_origins);

            let replaced_origins = origin_map
                .get(range.start..range.end)
                .ok_or_else(|| "replaced origin slice out of bounds".to_owned())?;
            for orig_opt in replaced_origins {
                if let Some(orig_pos) = *orig_opt
                    && let Some(slot) = consumed_orig_bytes.get_mut(orig_pos)
                {
                    *slot = true;
                }
            }

            next_text.push_str(rec.replacement());
            next_origin.resize(next_origin.len() + rec.replacement().len(), None);
            cursor = range.end;
            idx += 1;
        }

        let tail_slice = current
            .get(cursor..)
            .ok_or_else(|| "tail slice out of bounds".to_owned())?;
        next_text.push_str(tail_slice);
        let tail_origins = origin_map
            .get(cursor..)
            .ok_or_else(|| "tail origin slice out of bounds".to_owned())?;
        next_origin.extend_from_slice(tail_origins);

        current = next_text;
        origin_map = next_origin;
    }

    assert_eq!(current, accepted_y);
    assert_eq!(origin_map.len(), accepted_y.len());

    // Every surviving untouched byte matches decoded_x verbatim and stays strictly ascending.
    let mut prev_orig: Option<usize> = None;
    let mut survived_orig = vec![false; decoded_x.len()];
    for (out_pos, orig_opt) in origin_map.iter().enumerate() {
        if let Some(orig_pos) = *orig_opt {
            assert_eq!(
                accepted_y.as_bytes().get(out_pos),
                decoded_x.as_bytes().get(orig_pos),
                "untouched byte mismatch at out={out_pos}, orig={orig_pos}"
            );
            if let Some(prev) = prev_orig {
                assert!(orig_pos > prev, "surviving origin order reversed");
            }
            prev_orig = Some(orig_pos);
            if let Some(slot) = survived_orig.get_mut(orig_pos) {
                *slot = true;
            }
        }
    }

    // Every original byte either survived verbatim OR was inside a repaired span.
    for orig_pos in 0..decoded_x.len() {
        let survived = survived_orig.get(orig_pos).copied().unwrap_or(false);
        let consumed = consumed_orig_bytes.get(orig_pos).copied().unwrap_or(false);
        assert!(
            survived ^ consumed,
            "original byte {orig_pos} must be exclusively survived or repaired (survived={survived}, consumed={consumed})"
        );
    }

    // Every surviving final_span on a RepairRecord points to valid UTF-8 boundaries in accepted_y.
    for rec in ledger.records() {
        if let Some(span) = rec.final_span() {
            let range = span
                .as_usize_range()
                .ok_or_else(|| "span range out of usize bounds".to_owned())?;
            assert!(
                accepted_y.get(range).is_some(),
                "final_span {span:?} invalid on {accepted_y:?}"
            );
        }
    }

    Ok(())
}

// 6. Reconstructability and edits only inside repairs.
#[test]
fn reconstructability_and_edits_only_inside_repairs() -> TestResult {
    let budget = generous_budget();
    let opts = default_report_options();

    let prose = field_profile_for_mask(FieldId::PROSE_V1, 1)?;
    let label = field_profile_for_mask(FieldId::LABEL_V1, 1)?;
    let label_strip = Profile::from_field(
        FieldId::LABEL_V1,
        Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
        Limits::empty(),
        IngressConfig::strip_encoded_signature(),
    )
    .map_err(|e| format!("{e:?}"))?;
    let custom_nfc = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::SPACE_VARIANTS_V1)
            .repair(RuleId::NON_NFC_V1)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    )
    .map_err(|e| format!("{e:?}"))?;

    let inputs = [
        "plain ascii",
        "a\u{200B}\r \n",
        "\t\u{00A0}a\u{2010}e\u{0301} \r\n",
        "a\u{00A0}\u{200B}\u{2009}\r",
        "\r\u{200B} \ta\u{00A0}",
        "a\u{00A0}\r \u{202F}\r\n",
        "\u{00A0}\u{0315}\u{0300}",
        "q\u{0315}\u{0300}\u{0345}",
        "e\u{0301}e\u{0301}",
        "hy\u{00AD}phen\u{00A0}e\u{0301} \r\n\t ",
        "\r\r\r\r",
        "a\rb\rc\u{200B}d",
    ];

    for profile in [&prose, &label, &label_strip, &custom_nfc] {
        let resolved = profile.resolved_policy();

        for &decoded_x in &inputs {
            let units: Vec<u16> = decoded_x.encode_utf16().collect();
            let le = encode_utf16_le(decoded_x, false);
            let be = encode_utf16_be(decoded_x, false);

            let forms = [
                Input::str(decoded_x),
                Input::utf8_bytes(decoded_x.as_bytes()),
                Input::utf16_le_bytes(&le),
                Input::utf16_be_bytes(&be),
                Input::utf16_units(&units),
            ];

            for input in forms {
                let eval = profile.evaluate(input, budget);
                if let Some(acc) = eval.accepted() {
                    verify_ledger_splice_invariants(
                        decoded_x,
                        acc.as_str(),
                        acc.ledger(),
                        resolved,
                    )?;
                }

                // Also verify via evaluate_in and evaluate_into.
                let mut exec = Execution::new(budget);
                let h = exec.register_source(input).map_err(|e| format!("{e:?}"))?;
                let ev_in = profile
                    .evaluate_in(h, &mut exec, &opts)
                    .map_err(|e| format!("{e:?}"))?;
                if let Some(acc) = ev_in.accepted() {
                    verify_ledger_splice_invariants(
                        decoded_x,
                        acc.as_str(),
                        acc.ledger(),
                        resolved,
                    )?;
                }

                let mut exec2 = Execution::new(budget);
                let mut ws = Workspace::new();
                let h2 = exec2.register_source(input).map_err(|e| format!("{e:?}"))?;
                let ev_into = profile
                    .evaluate_into(h2, &mut exec2, &mut ws, &opts)
                    .map_err(|e| format!("{e:?}"))?;
                if let Some(acc) = ev_into.accepted() {
                    verify_ledger_splice_invariants(
                        decoded_x,
                        acc.as_str(),
                        acc.ledger(),
                        resolved,
                    )?;
                }
            }
        }
    }

    Ok(())
}

fn native_scalar_boundaries(
    decoded: &str,
    encoding: SourceEncoding,
    consumed_sig: Option<Span>,
) -> BTreeSet<Offset> {
    let base: Offset = consumed_sig.map_or(0, |s| s.end());
    let mut bounds = BTreeSet::new();
    let mut pos = base;
    bounds.insert(pos);
    for ch in decoded.chars() {
        let step = match encoding {
            SourceEncoding::Utf8 => u64::try_from(ch.len_utf8()).unwrap_or(0),
            SourceEncoding::Utf16Native => u64::try_from(ch.len_utf16()).unwrap_or(0),
            SourceEncoding::Utf16Le | SourceEncoding::Utf16Be => {
                u64::try_from(ch.len_utf16() * 2).unwrap_or(0)
            }
            _ => 0,
        };
        pos = pos.saturating_add(step);
        bounds.insert(pos);
    }
    bounds
}

fn assert_native_char_attribution(
    attr: &Attribution,
    expected_source: SourceId,
    bounds: &BTreeSet<Offset>,
    consumed_sig: Option<Span>,
    context: &str,
) -> TestResult {
    let min_start = consumed_sig.map_or(0, |s| s.end());
    let check_span = |span: Span| -> TestResult {
        assert_eq!(span.source(), expected_source, "{context}: wrong source");
        assert!(span.start() < span.end(), "{context}: empty span {span:?}");
        assert!(
            span.start() >= min_start,
            "{context}: span {span:?} overlaps consumed signature"
        );
        assert!(
            bounds.contains(&span.start()) && bounds.contains(&span.end()),
            "{context}: span {span:?} does not respect decoded scalar boundaries {bounds:?}"
        );
        Ok(())
    };
    match attr {
        Attribution::Exact(span) | Attribution::Covering(span) => check_span(*span)?,
        Attribution::Disjoint(set) => {
            for &span in set.spans() {
                check_span(span)?;
            }
        }
        Attribution::Inserted(_) | Attribution::Unavailable => {
            return Err(format!("{context}: unexpected attribution {attr:?}"));
        }
        _ => return Err(format!("{context}: unknown attribution variant")),
    }
    Ok(())
}

// 7. Mandatory attribution contracts.
#[test]
fn mandatory_attribution_contracts() -> TestResult {
    let budget = generous_budget();

    let prose = Profile::from_field(
        FieldId::PROSE_V1,
        Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
        Limits::empty(),
        IngressConfig::strip_encoded_signature(),
    )
    .map_err(|e| format!("{e:?}"))?;

    // Check repairs and Rule / Repertoire / RepairConflict refusals across all 5 ingress forms (+ BOM).
    let texts = [
        "a\u{200B}\r \n",
        "e\u{0301} 😀",
        "\x03a\u{202E}",
        "p\u{0430}ypal",
        "a \u{0301}",
        "\u{212A}",
    ];

    for &text in &texts {
        let u8_bom = encode_utf8_bom(text);
        let le_plain = encode_utf16_le(text, false);
        let le_bom = encode_utf16_le(text, true);
        let be_plain = encode_utf16_be(text, false);
        let be_bom = encode_utf16_be(text, true);
        let units: Vec<u16> = text.encode_utf16().collect();

        let cases: [IngressForm<'_>; 8] = [
            ("str", Input::str(text), SourceEncoding::Utf8, None),
            (
                "utf8",
                Input::utf8_bytes(text.as_bytes()),
                SourceEncoding::Utf8,
                None,
            ),
            (
                "utf8_bom",
                Input::utf8_bytes(&u8_bom),
                SourceEncoding::Utf8,
                Some((0, 3)),
            ),
            (
                "utf16le",
                Input::utf16_le_bytes(&le_plain),
                SourceEncoding::Utf16Le,
                None,
            ),
            (
                "utf16le_bom",
                Input::utf16_le_bytes(&le_bom),
                SourceEncoding::Utf16Le,
                Some((0, 2)),
            ),
            (
                "utf16be",
                Input::utf16_be_bytes(&be_plain),
                SourceEncoding::Utf16Be,
                None,
            ),
            (
                "utf16be_bom",
                Input::utf16_be_bytes(&be_bom),
                SourceEncoding::Utf16Be,
                Some((0, 2)),
            ),
            (
                "utf16units",
                Input::utf16_units(&units),
                SourceEncoding::Utf16Native,
                None,
            ),
        ];

        for (label, input, enc, expected_sig) in cases {
            let ev = prose.evaluate(input, budget);
            let orig = SourceId::new(1);
            let expected_sig_span = expected_sig
                .map(|(s, e)| Span::new(orig, s, e).ok_or_else(|| "bad sig span".to_owned()))
                .transpose()?;
            let bounds = native_scalar_boundaries(text, enc, expected_sig_span);

            match ev.outcome() {
                Outcome::Pass(acc) => {
                    assert_eq!(
                        acc.consumed_signature(),
                        expected_sig_span,
                        "{label}/{text:?}"
                    );
                    for rec in acc.ledger().records() {
                        assert_native_char_attribution(
                            rec.attribution(),
                            orig,
                            &bounds,
                            expected_sig_span,
                            &format!("{label}/{text:?}/{}", rec.rule()),
                        )?;
                    }
                }
                Outcome::Refuse(refused) => {
                    assert_eq!(
                        refused.consumed_signature(),
                        expected_sig_span,
                        "{label}/{text:?}"
                    );
                    assert!(matches!(
                        refused.deciding_refusal().class(),
                        RefusalClass::Rule | RefusalClass::RepairConflict(_)
                    ));
                    assert_native_char_attribution(
                        refused.attribution(),
                        orig,
                        &bounds,
                        expected_sig_span,
                        &format!("{label}/{text:?}/refusal"),
                    )?;
                }
                Outcome::Incomplete(ex) => {
                    return Err(format!(
                        "unexpected Incomplete({ex:?}) for {label}/{text:?}"
                    ));
                }
            }
        }
    }

    // InvalidEncoding: exact native malformed byte/unit spans (including odd trailing UTF-16 byte [n-1, n)).
    let orig = SourceId::new(1);
    let make_span = |s: Offset, e: Offset| -> Result<Span, String> {
        Span::new(orig, s, e).ok_or_else(|| format!("invalid span {s}..{e}"))
    };

    let odd_le_no_bom = [0x61u8, 0x00, 0x62]; // len=3 -> [2, 3)
    let odd_le_bom = [0xFFu8, 0xFE, 0x61, 0x00, 0x62]; // len=5 -> sig [0, 2), err [4, 5)
    let odd_be_bom = [0xFEu8, 0xFF, 0x00, 0x61, 0x62]; // len=5 -> sig [0, 2), err [4, 5)
    let high_surr_plus_one_be = [0xFEu8, 0xFF, 0xD8, 0x00, 0xDC]; // sig [0, 2), err [2, 4)
    let bad_units = [0x0061u16, 0xD800, 0x0062]; // err [1, 2)

    let malformed_cases: [MalformedIngressCase<'_>; 6] = [
        (
            "utf8_invalid",
            Input::utf8_bytes(b"\x03\xFF\xFE"),
            EncodingErrorKind::InvalidUtf8,
            (1, 2),
            None,
        ),
        (
            "utf16le_odd_no_bom",
            Input::utf16_le_bytes(&odd_le_no_bom),
            EncodingErrorKind::OddUtf16ByteLength,
            (2, 3),
            None,
        ),
        (
            "utf16le_odd_bom",
            Input::utf16_le_bytes(&odd_le_bom),
            EncodingErrorKind::OddUtf16ByteLength,
            (4, 5),
            Some((0, 2)),
        ),
        (
            "utf16be_odd_bom",
            Input::utf16_be_bytes(&odd_be_bom),
            EncodingErrorKind::OddUtf16ByteLength,
            (4, 5),
            Some((0, 2)),
        ),
        (
            "utf16be_high_surrogate_plus_one",
            Input::utf16_be_bytes(&high_surr_plus_one_be),
            EncodingErrorKind::UnpairedHighSurrogate,
            (2, 4),
            Some((0, 2)),
        ),
        (
            "utf16_native_unpaired_high",
            Input::utf16_units(&bad_units),
            EncodingErrorKind::UnpairedHighSurrogate,
            (1, 2),
            None,
        ),
    ];

    for (name, input, expected_kind, (es, ee), expected_sig) in malformed_cases {
        let ev = prose.evaluate(input, budget);
        let expected_span = make_span(es, ee)?;
        let expected_sig_span = expected_sig.map(|(s, e)| make_span(s, e)).transpose()?;

        match ev.outcome() {
            Outcome::Refuse(refused) => {
                assert_eq!(
                    refused.deciding_refusal().class(),
                    RefusalClass::InvalidEncoding,
                    "{name}"
                );
                assert_eq!(
                    refused.deciding_refusal().target(),
                    &DecidingTarget::Absent,
                    "{name}"
                );
                assert_eq!(refused.consumed_signature(), expected_sig_span, "{name}");
                assert_eq!(
                    refused.attribution(),
                    &Attribution::Exact(expected_span),
                    "{name}"
                );
                match refused.reason() {
                    RefusalReason::InvalidEncoding(failure) => {
                        assert_eq!(failure.kind(), expected_kind, "{name}");
                        assert_eq!(failure.span(), expected_span, "{name}");
                    }
                    other => return Err(format!("{name}: unexpected reason {other:?}")),
                }
            }
            other => return Err(format!("{name}: expected InvalidEncoding, got {other:?}")),
        }
    }

    // Limits / MinLimitNotMet: Evaluation report has zero match findings and whole-field attribution.
    let limit_profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .min_limit(Unit::Scalars, 2)
            .max_limit(Unit::Bytes, 3)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    )
    .map_err(|e| format!("{e:?}"))?;

    for (input, expected_class, expected_target) in [
        (
            "abcd",
            RefusalClass::MaxLimitExceeded,
            DecidingTarget::MaxLimit {
                unit: Unit::Bytes,
                bound: 3,
            },
        ),
        (
            "a",
            RefusalClass::MinLimitNotMet,
            DecidingTarget::MinLimit {
                unit: Unit::Scalars,
                bound: 2,
            },
        ),
    ] {
        let ev = limit_profile.evaluate(input, budget);
        let expected_whole = make_span(0, u64::try_from(input.len()).map_err(|e| format!("{e}"))?)?;
        match ev.outcome() {
            Outcome::Refuse(refused) => {
                assert_eq!(refused.deciding_refusal().class(), expected_class);
                assert_eq!(refused.deciding_refusal().target(), &expected_target);
                assert!(ev.report().findings().is_empty());
                assert_eq!(refused.attribution(), &Attribution::Exact(expected_whole));
            }
            other => {
                return Err(format!(
                    "expected limit refusal for {input:?}, got {other:?}"
                ));
            }
        }
    }

    Ok(())
}

// 8. No laundering through NFC alone.
#[test]
fn no_laundering_through_nfc_alone() -> TestResult {
    let budget = generous_budget();
    let opts = default_report_options();

    let rule_cases: [(RuleId, &[&str]); 9] = [
        (
            RuleId::CONTROLS_V1,
            &["\x00", "e\u{0301}\x07", "a\u{0301}\x1B"],
        ),
        (
            RuleId::CONTROLS_EXCEPT_TAB_LF_V1,
            &["\x0B", "e\u{0301}\x0C", "a\u{0301}\u{0085}"],
        ),
        (RuleId::BIDI_CONTROLS_V1, &["\u{202E}", "e\u{0301}\u{202E}"]),
        (
            RuleId::INVISIBLES_V1,
            &[
                "\u{200D}",
                "\u{0915}\u{094D}\u{0334}\u{200D}",
                "\u{0915}\u{0301}\u{094D}\u{200D}",
            ],
        ),
        (RuleId::UNASSIGNED_V1, &["\u{0378}", "e\u{0301}\u{0378}"]),
        (RuleId::PRIVATE_USE_V1, &["\u{E000}", "e\u{0301}\u{E000}"]),
        (
            RuleId::STYLED_ALPHANUMERICS_V1,
            &["\u{1D400}", "e\u{0301}\u{1D400}"],
        ),
        (
            RuleId::TAG_PAYLOADS_V1,
            &["\u{E0061}", "e\u{0301}\u{E0061}"],
        ),
        (RuleId::EMOJI_V1, &["😀", "e\u{0301}😀"]),
    ];

    for (rule, inputs) in rule_cases {
        let resolved = PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::NON_NFC_V1)
            .reject(rule)
            .build()
            .map_err(|e| format!("build rule {rule}: {e:?}"))?;
        let profile = Profile::from_resolved_policy(resolved).map_err(|e| format!("{e:?}"))?;

        for &input in inputs {
            for snap in [
                snapshot_evaluation(&profile.evaluate(input, budget)),
                eval_via_evaluate_in(&profile, Input::str(input), budget, &opts)?.1,
                eval_via_evaluate_into(&profile, Input::str(input), budget, &opts)?.1,
            ] {
                match snap {
                    DecidingSnapshot::Refuse {
                        class: RefusalClass::Rule,
                        target: DecidingTarget::Rule(got),
                        ..
                    } => {
                        assert_eq!(got, rule, "input {input:?} under {rule}");
                    }
                    other => {
                        return Err(format!("rule {rule} laundered {input:?} into {other:?}"));
                    }
                }
            }
        }
    }

    // Repertoire non-laundering: spellings whose NFC form WOULD be allowed must still refuse
    // on the pre-NFC candidate check.
    let rep_cases: [(PackId, &[&str]); 3] = [
        (
            PackId::LATIN_V1,
            &[
                "\u{212A}",  // Kelvin sign -> NFC 'K'
                "\u{1FEF}",  // Greek varia -> NFC '`'
                "\u{037E}",  // Greek question mark -> NFC ';'
                "x\u{0301}", // Disallowed base+mark before NFC
                "\u{2126}",  // Ohm sign -> NFC Omega
            ],
        ),
        (
            PackId::GREEK_LIMITED_V1,
            &[
                "e\u{0301}", // Composed 'é' and 'e' are both outside Greek-only pack
                "\u{037E}",  // Greek question mark -> NFC ';'
                "\u{212A}",  // Kelvin sign -> NFC 'K'
            ],
        ),
        (
            PackId::CYRILLIC_LIMITED_V1,
            &[
                "e\u{0301}",
                "\u{212A}",
                "\u{0430}\u{0301}", // Cyrillic a + combining acute (not in Cyrillic pack)
            ],
        ),
    ];

    for (pack, inputs) in rep_cases {
        let resolved = PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .allow(pack)
            .repair(RuleId::NON_NFC_V1)
            .build()
            .map_err(|e| format!("{e:?}"))?;
        let profile = Profile::from_resolved_policy(resolved).map_err(|e| format!("{e:?}"))?;

        for &input in inputs {
            for snap in [
                snapshot_evaluation(&profile.evaluate(input, budget)),
                eval_via_evaluate_in(&profile, Input::str(input), budget, &opts)?.1,
                eval_via_evaluate_into(&profile, Input::str(input), budget, &opts)?.1,
            ] {
                match snap {
                    DecidingSnapshot::Refuse {
                        class: RefusalClass::Rule,
                        target: DecidingTarget::Repertoire,
                        ..
                    } => {}
                    other => {
                        return Err(format!(
                            "repertoire {pack} laundered {input:?} into {other:?}"
                        ));
                    }
                }
            }
        }
    }

    Ok(())
}

// 9. Builder and derived builder order independence.
#[test]
fn builder_and_derived_order_independence() -> TestResult {
    let packs_a = PackSet::new([
        PackId::LATIN_V1,
        PackId::CJK_LIMITED_V1,
        PackId::GREEK_LIMITED_V1,
    ])
    .map_err(|e| format!("{e:?}"))?;
    let packs_b = PackSet::new([
        PackId::GREEK_LIMITED_V1,
        PackId::LATIN_V1,
        PackId::CJK_LIMITED_V1,
    ])
    .map_err(|e| format!("{e:?}"))?;

    let c1 = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .allow(packs_a)
        .ingress(IngressConfig::strip_encoded_signature())
        .reject(RuleId::CONTROLS_V1)
        .reject(RuleId::BIDI_CONTROLS_V1)
        .reject(RuleId::UNASSIGNED_V1)
        .repair(RuleId::CR_V1)
        .repair(RuleId::NON_NFC_V1)
        .repair(RuleId::PASTE_DEBRIS_V1)
        .min_limit(Unit::Bytes, 1)
        .min_limit(Unit::Graphemes, 1)
        .max_limit(Unit::Bytes, 512)
        .max_limit(Unit::Scalars, 256)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    let c2 = PolicyBuilder::new()
        .max_limit(Unit::Scalars, 256)
        .repair(RuleId::PASTE_DEBRIS_V1)
        .min_limit(Unit::Graphemes, 1)
        .reject(&[RuleId::UNASSIGNED_V1, RuleId::CONTROLS_V1])
        .max_limit(Unit::Bytes, 512)
        .repair(RuleId::NON_NFC_V1)
        .ingress(IngressConfig::strip_encoded_signature())
        .min_limit(Unit::Bytes, 1)
        .reject(RuleId::BIDI_CONTROLS_V1)
        .repair(RuleId::CR_V1)
        .allow(packs_b)
        .edition(Edition::U18_0_2026)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(c1.to_canonical_json(), c2.to_canonical_json());
    assert_eq!(c1.policy_digest_hex(), c2.policy_digest_hex());
    assert_eq!(
        canonical_policy_digest_hex(c1.to_canonical_json().as_bytes()),
        c1.policy_digest_hex()
    );

    // Field builder permutations.
    let f1 = PolicyBuilder::new()
        .field(FieldId::PROSE_V1)
        .edition(Edition::U18_0_2026)
        .allow(packs_a)
        .max_limit(Unit::Graphemes, 100)
        .min_limit(Unit::Scalars, 1)
        .ingress(IngressConfig::strip_encoded_signature())
        .build()
        .map_err(|e| format!("{e:?}"))?;

    let f2 = PolicyBuilder::new()
        .ingress(IngressConfig::strip_encoded_signature())
        .min_limit(Unit::Scalars, 1)
        .max_limit(Unit::Graphemes, 100)
        .allow(
            PackSet::new([
                PackId::CJK_LIMITED_V1,
                PackId::GREEK_LIMITED_V1,
                PackId::LATIN_V1,
            ])
            .map_err(|e| format!("{e:?}"))?,
        )
        .edition(Edition::U18_0_2026)
        .field(FieldId::PROSE_V1)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(f1.to_canonical_json(), f2.to_canonical_json());
    assert_eq!(f1.policy_digest_hex(), f2.policy_digest_hex());
    assert_eq!(f1.field_id(), Some(FieldId::PROSE_V1));

    // Derived builder edits in different orders (net-zero preserving field ID, and modified custom).
    let d1 = f1
        .clone()
        .into_builder()
        .without(RuleId::CR_V1)
        .repair(RuleId::CR_V1)
        .repertoire(Repertoire::packs(PackSet::single(PackId::GREEK_LIMITED_V1)))
        .max_limit(Unit::Graphemes, 80)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let d2 = f1
        .clone()
        .into_builder()
        .max_limit(Unit::Graphemes, 80)
        .repertoire(Repertoire::packs(PackSet::single(PackId::GREEK_LIMITED_V1)))
        .repair(RuleId::CR_V1)
        .without(RuleId::CR_V1)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(d1.to_canonical_json(), d2.to_canonical_json());
    assert_eq!(d1.policy_digest_hex(), d2.policy_digest_hex());
    assert_eq!(d1.field_id(), Some(FieldId::PROSE_V1));

    let m1 = f1
        .clone()
        .into_builder()
        .without(RuleId::CR_V1)
        .reject(RuleId::CR_V1)
        .reject(RuleId::EMOJI_V1)
        .repertoire(Repertoire::unrestricted())
        .min_limit(Unit::Bytes, 2)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let m2 = f1
        .into_builder()
        .min_limit(Unit::Bytes, 2)
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::EMOJI_V1)
        .reject(RuleId::CR_V1)
        .without(RuleId::CR_V1)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(m1.to_canonical_json(), m2.to_canonical_json());
    assert_eq!(m1.policy_digest_hex(), m2.policy_digest_hex());
    assert_eq!(m1.field_id(), None);

    Ok(())
}

// Independent reference equivalence normalizer per text-policy/spec/core-1.md.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RefBreak {
    Line,
    Other(char),
}

enum RefSegment {
    Body(String),
    Break(RefBreak),
}

fn is_edition_ws(ch: char) -> bool {
    Edition::U18_0_2026
        .scalar_classes(ch)
        .contains(ScalarClasses::WHITE_SPACE)
}

fn is_hard_break_scalar(ch: char) -> bool {
    matches!(ch, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

fn is_horiz_ws(ch: char) -> bool {
    is_edition_ws(ch) && !is_hard_break_scalar(ch)
}

fn is_se_asian_zwsp(prev: Option<char>, rest: &str) -> Result<bool, String> {
    let se_asian = Edition::U18_0_2026
        .script_set_from_names(&["Thai", "Khmr", "Laoo", "Mymr"])
        .ok_or_else(|| "missing SE Asian scripts in Edition::U18_0_2026".to_owned())?;
    let prev_ok = prev.is_some_and(|ch| {
        Edition::U18_0_2026
            .letter_scripts(ch)
            .is_some_and(|s| s.intersects(se_asian))
            || Edition::U18_0_2026
                .mark_scripts(ch)
                .is_some_and(|s| s.intersects(se_asian))
    });
    if !prev_ok {
        return Ok(false);
    }
    Ok(rest
        .chars()
        .find(|&ch| !matches!(ch, '\u{00AD}' | '\u{2060}' | '\u{FEFF}'))
        .is_some_and(|next| {
            Edition::U18_0_2026
                .letter_scripts(next)
                .is_some_and(|s| s.intersects(se_asian))
        }))
}

fn substitute_declared_spellings(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut prev = None;
    let mut chars = raw.char_indices();
    while let Some((_, ch)) = chars.next() {
        match ch {
            '\u{00AD}' | '\u{2060}' | '\u{FEFF}' => continue,
            '\u{200B}' => {
                if is_se_asian_zwsp(prev, chars.as_str())? {
                    out.push(ch);
                }
            }
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' => out.push(' '),
            '\u{2010}' | '\u{2011}' => out.push('-'),
            other => out.push(other),
        }
        prev = Some(ch);
    }
    Ok(out)
}

fn reference_equivalence_normalize(field: FieldId, input: &str) -> Result<String, String> {
    // Step 1: Parse sequence of alternating bodies and break tokens, CRLF as one token.
    let mut segments: Vec<RefSegment> = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut body_start = 0usize;

    while i < input.len() {
        let Some(rest) = input.get(i..) else {
            return Err("invalid index in reference parser".to_owned());
        };
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch == '\r' && bytes.get(i + 1) == Some(&b'\n') {
            let body = input
                .get(body_start..i)
                .ok_or_else(|| "body slice failed".to_owned())?;
            segments.push(RefSegment::Body(substitute_declared_spellings(body)?));
            segments.push(RefSegment::Break(RefBreak::Line));
            i += 2;
            body_start = i;
        } else if is_hard_break_scalar(ch) {
            let body = input
                .get(body_start..i)
                .ok_or_else(|| "body slice failed".to_owned())?;
            segments.push(RefSegment::Body(substitute_declared_spellings(body)?));
            let brk = if ch == '\r' || ch == '\n' {
                RefBreak::Line
            } else {
                RefBreak::Other(ch)
            };
            segments.push(RefSegment::Break(brk));
            i += ch.len_utf8();
            body_start = i;
        } else {
            i += ch.len_utf8();
        }
    }
    let tail = input
        .get(body_start..)
        .ok_or_else(|| "tail slice failed".to_owned())?;
    segments.push(RefSegment::Body(substitute_declared_spellings(tail)?));

    // Step 2: Apply profile renderer equation.
    match field {
        FieldId::PROSE_V1 => {
            for seg in &mut segments {
                if let RefSegment::Body(body) = seg {
                    let trimmed_end = body.trim_end_matches(is_horiz_ws).len();
                    body.truncate(trimmed_end);
                }
            }
        }
        FieldId::LABEL_V1 => {
            // Strip maximal initial run of White_Space (where every break token is whitespace at edge).
            while let Some(first) = segments.first_mut() {
                match first {
                    RefSegment::Body(body) => {
                        let trimmed = body.trim_start_matches(is_horiz_ws);
                        let trimmed_len = trimmed.len();
                        if trimmed_len != body.len() {
                            let new_body = trimmed.to_owned();
                            *body = new_body;
                        }
                        if body.is_empty() && segments.len() > 1 {
                            segments.remove(0);
                        } else {
                            break;
                        }
                    }
                    RefSegment::Break(_) => {
                        segments.remove(0);
                    }
                }
            }
            // Strip maximal final run of White_Space.
            while let Some(last) = segments.last_mut() {
                match last {
                    RefSegment::Body(body) => {
                        let trimmed_end = body.trim_end_matches(is_horiz_ws).len();
                        body.truncate(trimmed_end);
                        if body.is_empty() && segments.len() > 1 {
                            segments.pop();
                        } else {
                            break;
                        }
                    }
                    RefSegment::Break(_) => {
                        segments.pop();
                    }
                }
            }
        }
    }

    // Step 3: NFC-normalize each body and join with canonical break representations.
    let mut out = String::new();
    for seg in segments {
        match seg {
            RefSegment::Body(body) => {
                for ch in body.nfc() {
                    out.push(ch);
                }
            }
            RefSegment::Break(RefBreak::Line) => out.push('\n'),
            RefSegment::Break(RefBreak::Other(ch)) => out.push(ch),
        }
    }
    Ok(out)
}

fn check_completeness_and_soundness<'a>(
    field: FieldId,
    profile: &Profile,
    inputs: impl IntoIterator<Item = &'a str>,
    label: &str,
) -> Result<(usize, usize), String> {
    let budget = generous_budget();
    let mut equiv_to_output: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut output_to_equiv: BTreeMap<Vec<u8>, String> = BTreeMap::new();
    let mut accepted_count = 0usize;
    let mut total_count = 0usize;

    for input in inputs {
        total_count += 1;
        let eval = profile.evaluate(input, budget);
        let Some(acc) = eval.accepted() else {
            continue;
        };
        accepted_count += 1;

        let actual_str = acc.as_str();
        let actual_bytes = actual_str.as_bytes().to_vec();
        let expected_equiv = reference_equivalence_normalize(field, input)?;

        assert_eq!(
            actual_str, expected_equiv,
            "{label}/{field}: engine output diverged from spec equivalence normalizer on {input:?}"
        );

        if let Some(prev_out) = equiv_to_output.get(&expected_equiv) {
            assert_eq!(
                prev_out, &actual_bytes,
                "{label}/{field}: completeness violation for equiv={expected_equiv:?} on {input:?}"
            );
        } else {
            equiv_to_output.insert(expected_equiv.clone(), actual_bytes.clone());
        }

        if let Some(prev_equiv) = output_to_equiv.get(&actual_bytes) {
            assert_eq!(
                prev_equiv, &expected_equiv,
                "{label}/{field}: soundness violation for output={actual_str:?} on {input:?}"
            );
        } else {
            output_to_equiv.insert(actual_bytes, expected_equiv);
        }
    }

    Ok((total_count, accepted_count))
}

// 10a. Canonical completeness & soundness over exhaustive length 0..=3 boundary alphabet.
#[test]
fn canonical_completeness_and_soundness_exhaustive_small_scope() -> TestResult {
    let alphabet: [char; 16] = [
        'a', '1', ' ', '\t', '\r', '\n', '\u{00A0}', '\u{200B}', '\u{2010}', 'e', '\u{0301}', 'é',
        '\u{0315}', '\u{0300}', '-', '\u{00AD}',
    ];

    let mut all_strings = Vec::with_capacity(1 + 16 + 256 + 4096);
    all_strings.push(String::new());
    for &c0 in &alphabet {
        let mut s1 = String::new();
        s1.push(c0);
        all_strings.push(s1.clone());
        for &c1 in &alphabet {
            let mut s2 = s1.clone();
            s2.push(c1);
            all_strings.push(s2.clone());
            for &c2 in &alphabet {
                let mut s3 = s2.clone();
                s3.push(c2);
                all_strings.push(s3);
            }
        }
    }

    for &field in FieldId::ALL {
        let profile = Profile::from_field(
            field,
            Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|e| format!("{e:?}"))?;
        let (total, accepted) = check_completeness_and_soundness(
            field,
            &profile,
            all_strings.iter().map(String::as_str),
            "exhaustive_0_to_3",
        )?;
        assert_eq!(total, 4369);
        assert!(
            accepted > 1000,
            "{field}: expected >1000 accepted, got {accepted}"
        );
    }

    for &field in FieldId::ALL {
        let profile = Profile::from_field(
            field,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|e| format!("{e:?}"))?;
        let (total, accepted) = check_completeness_and_soundness(
            field,
            &profile,
            all_strings.iter().map(String::as_str),
            "exhaustive_0_to_3_unrestricted",
        )?;
        assert_eq!(total, 4369);
        assert!(
            accepted > 1000,
            "{field} unrestricted: expected >1000 accepted, got {accepted}"
        );
    }

    // Exhaustive length 0..=3 idempotence check including non-mark GCB Extend/SpacingMark scalars.
    let ext_alphabet: [char; 10] = [
        'a',
        ' ',
        '\u{3000}',
        '\n',
        '\u{0E33}',
        '\u{0EB3}',
        '\u{FF9E}',
        '\u{1F3FB}',
        'ก',
        '👍',
    ];
    let mut ext_strings = Vec::with_capacity(1 + 10 + 100 + 1000);
    ext_strings.push(String::new());
    for &c0 in &ext_alphabet {
        let mut s1 = String::new();
        s1.push(c0);
        ext_strings.push(s1.clone());
        for &c1 in &ext_alphabet {
            let mut s2 = s1.clone();
            s2.push(c1);
            ext_strings.push(s2.clone());
            for &c2 in &ext_alphabet {
                let mut s3 = s2.clone();
                s3.push(c2);
                ext_strings.push(s3);
            }
        }
    }
    let ext_budget = generous_budget();
    for &field in FieldId::ALL {
        let profile = Profile::from_field(
            field,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|e| format!("{e:?}"))?;
        for input in &ext_strings {
            if let Some(acc) = profile.evaluate(input.as_str(), ext_budget).accepted() {
                let re_ev = profile.evaluate(acc.as_str(), ext_budget);
                let re_acc = re_ev
                    .accepted()
                    .ok_or_else(|| format!("{field} extender idempotence failed on {input:?}"))?;
                assert_eq!(re_acc.as_str(), acc.as_str());
                assert!(re_acc.ledger().is_empty());
            }
        }
    }

    Ok(())
}

// 10b. Canonical completeness & soundness over structure-aware fragments.
#[test]
fn canonical_completeness_and_soundness_structure_aware_fragments() -> TestResult {
    let base_fragments: [&str; 54] = [
        // Line break structures (CRLF vs CR+ZWSP+LF vs CR+space+LF)
        "a\r\nb",
        "a\r\u{200B}\nb",
        "a\r \nb",
        "a\n\nb",
        "a\r\u{200B}\r\nb",
        // Mark runs and NFC/NFD equivalents
        "caf\u{00E9}",
        "cafe\u{0301}",
        "e\u{0302}\u{0301}",
        "ê\u{0301}",
        "ế",
        "Å",
        "A\u{030A}",
        // Paste debris + space/hyphen variants
        "a\u{200B}b",
        "a\u{00AD}b",
        "a\u{2060}b",
        "a\u{FEFF}b",
        "ab",
        "a\u{2010}b",
        "a\u{2011}b",
        "a-b",
        "\t a\u{00A0}b\r\n",
        "\u{2009}a\u{202F}b ",
        "a b",
        "a  b",
        // Emoji / ZWJ / flags / keycaps / joiner contexts
        "😀",
        "👩\u{200D}🔬",
        "🏴\u{E0075}\u{E0073}\u{E007F}",
        "#\u{FE0F}\u{20E3}",
        "a\u{200C}b",
        "a\u{200D}b",
        // Orthographies across Latin, Greek, Cyrillic, CJK, Hangul
        "Hyvää päivää",
        "Hyva\u{0308}a\u{0308} pa\u{0308}iva\u{0308}a\u{0308}",
        "Καλημέρα\u{200B}σας",
        "Καλημε\u{0301}ρασας",
        "Всё\u{00A0}хорошо",
        "Все\u{0308} хорошо",
        "Українська\u{2010}мова",
        "Украі\u{0308}нська-мова",
        "今日は\u{2011}東京",
        "今日は-東京",
        "안녕하세요\u{200B}감사합니다",
        "안녕하세요감사합니다",
        // Southeast Asian ZWSP preservation vs non-SE-Asian neighbor deletion
        "สวัสดี\u{200B}ครับ",
        "สวัสดีครับ",
        "สวัสดี\u{200B}!",
        "สวัสดี!",
        "!\u{200B}ครับ",
        "!ครับ",
        "សួស្តី\u{200B}កម្ពុជា",
        "សួស្តីកម្ពុជា",
        "ສະບາຍ\u{200B}ດີ",
        "ສະບາຍດີ",
        "မင်္ဂလာ\u{200B}ပါ",
        "မင်္ဂလာပါ",
    ];

    let mut generated = Vec::new();
    for &frag in &base_fragments {
        generated.push(frag.to_owned());
        for prefix in ["", " ", "\t", "\u{00A0}", "\u{200B}", "\r\n"] {
            for suffix in ["", " ", "\t", "\u{00A0}", "\u{200B}", "\r\n", "\r \n"] {
                generated.push(format!("{prefix}{frag}{suffix}"));
            }
        }
    }

    for &field in FieldId::ALL {
        let latin_profile = field_profile_for_mask(field, 1)?;
        let multi_profile = Profile::from_field(
            field,
            Repertoire::packs(PackSet::MULTILINGUAL_LIMITED),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|e| format!("{e:?}"))?;

        let (_, acc_latin) = check_completeness_and_soundness(
            field,
            &latin_profile,
            generated.iter().map(String::as_str),
            "structure_latin",
        )?;
        let (_, acc_multi) = check_completeness_and_soundness(
            field,
            &multi_profile,
            generated.iter().map(String::as_str),
            "structure_multi",
        )?;
        assert!(acc_latin > 100);
        assert!(acc_multi > acc_latin);
    }

    let budget = generous_budget();
    for &field in FieldId::ALL {
        let unrestricted = Profile::from_field(
            field,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|e| format!("{e:?}"))?;
        let (_, acc_unrestricted) = check_completeness_and_soundness(
            field,
            &unrestricted,
            generated.iter().map(String::as_str),
            "structure_unrestricted",
        )?;
        assert!(acc_unrestricted > 100);

        // Soundness: SE-Asian letter/mark + U+200B + SE-Asian letter stays distinct from ZWSP-free text.
        for (with_zwsp, without_zwsp) in [
            ("สวัสดี\u{200B}ครับ", "สวัสดีครับ"),
            ("សួស្តី\u{200B}កម្ពុជា", "សួស្តីកម្ពុជា"),
            ("ສະບາຍ\u{200B}ດີ", "ສະບາຍດີ"),
            ("မင်္ဂလာ\u{200B}ပါ", "မင်္ဂလာပါ"),
        ] {
            let out_with = unrestricted
                .evaluate(with_zwsp, budget)
                .accepted()
                .ok_or_else(|| format!("{field} rejected {with_zwsp:?}"))?
                .as_str()
                .to_owned();
            let out_without = unrestricted
                .evaluate(without_zwsp, budget)
                .accepted()
                .ok_or_else(|| format!("{field} rejected {without_zwsp:?}"))?
                .as_str()
                .to_owned();
            assert_eq!(out_with, with_zwsp);
            assert_eq!(out_without, without_zwsp);
            assert_ne!(out_with, out_without);
        }

        // Completeness: U+200B with non-SE-Asian neighbor is deleted and matches the ZWSP-free form.
        for (with_zwsp, without_zwsp) in [("สวัสดี\u{200B}!", "สวัสดี!"), ("!\u{200B}ครับ", "!ครับ")]
        {
            let out_with = unrestricted
                .evaluate(with_zwsp, budget)
                .accepted()
                .ok_or_else(|| format!("{field} rejected {with_zwsp:?}"))?
                .as_str()
                .to_owned();
            let out_without = unrestricted
                .evaluate(without_zwsp, budget)
                .accepted()
                .ok_or_else(|| format!("{field} rejected {without_zwsp:?}"))?
                .as_str()
                .to_owned();
            assert_eq!(out_with, out_without);
        }
    }

    Ok(())
}

// 11. Policy spec round-trip and canonicalization.
#[test]
fn policy_spec_round_trip_and_canonicalization() -> TestResult {
    // 1. All named fields across all 15 pack combinations, limits, and ingress modes.
    let mut policies = Vec::new();
    for &field in FieldId::ALL {
        for mask in 1..PACK_COMBINATIONS {
            let packs = pack_set_for_mask(mask)?;
            for &ingress in &[
                IngressConfig::strict_text(),
                IngressConfig::strip_encoded_signature(),
            ] {
                let mut limits = Limits::empty();
                limits.bytes.min = Some(0);
                limits.bytes.max = Some(256);
                limits.graphemes.max = Some(80);
                let resolved = ResolvedPolicy::field(
                    Edition::U18_0_2026,
                    field,
                    Repertoire::packs(packs),
                    limits,
                    ingress,
                )
                .map_err(|e| format!("{e:?}"))?;
                policies.push(resolved);
            }
        }
    }
    for &field in FieldId::ALL {
        for &ingress in &[
            IngressConfig::strict_text(),
            IngressConfig::strip_encoded_signature(),
        ] {
            let mut limits = Limits::empty();
            limits.bytes.min = Some(0);
            limits.bytes.max = Some(256);
            limits.graphemes.min = Some(1);
            limits.graphemes.max = Some(80);
            let resolved = ResolvedPolicy::field(
                Edition::U18_0_2026,
                field,
                Repertoire::unrestricted(),
                limits,
                ingress,
            )
            .map_err(|e| format!("{e:?}"))?;
            policies.push(resolved);
        }
    }

    // 2. Derived policies (preserving field and dropping to unnamed) & custom policies.
    if let Some(base) = policies.first().cloned() {
        policies.push(
            base.clone()
                .into_builder()
                .without(RuleId::CR_V1)
                .build()
                .map_err(|e| format!("{e:?}"))?,
        );
        policies.push(
            base.into_builder()
                .repertoire(Repertoire::unrestricted())
                .build()
                .map_err(|e| format!("{e:?}"))?,
        );
    }
    policies.push(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .reject(RuleId::BIDI_CONTROLS_V1)
            .repair(RuleId::NON_NFC_V1)
            .min_limit(Unit::Scalars, 1)
            .max_limit(Unit::Utf16Units, 128)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    );

    for resolved in &policies {
        let canonical = resolved.to_canonical_json();
        let reparsed = ResolvedPolicy::from_json(canonical.as_bytes())
            .map_err(|e| format!("from_json round-trip failed: {e:?}"))?;
        assert_eq!(&reparsed, resolved);
        assert_eq!(reparsed.to_canonical_json(), canonical);
        assert_eq!(reparsed.policy_digest_hex(), resolved.policy_digest_hex());
        assert_eq!(
            canonical_policy_digest_hex(canonical.as_bytes()),
            resolved.policy_digest_hex()
        );
        let spec = PolicySpec::parse(canonical.as_bytes())
            .map_err(|e| format!("PolicySpec::parse failed: {e:?}"))?;
        assert!(!spec.is_compact());
        assert_eq!(spec.resolve().map_err(|e| format!("{e:?}"))?, *resolved);
    }

    // 3. Non-canonical compact & expanded documents normalize to the exact same canonical digest.
    let target_field = ResolvedPolicy::field(
        Edition::U18_0_2026,
        FieldId::LABEL_V1,
        Repertoire::packs(
            PackSet::new([PackId::GREEK_LIMITED_V1, PackId::LATIN_V1])
                .map_err(|e| format!("{e:?}"))?,
        ),
        Limits {
            graphemes: text_policy::LimitBounds {
                min: None,
                max: Some(80),
            },
            ..Limits::empty()
        },
        IngressConfig::strict_text(),
    )
    .map_err(|e| format!("{e:?}"))?;

    let compact_non_canonical = format!(
        "  {{ \n\
          \"patterns\" : [], \
          \"repertoire\" : {{ \"exclusions\" : [], \"packs\" : [ \"latin@1\", \"greek-limited@1\", \"latin@1\" ], \"mode\" : \"packs\", \"additions\" : [] }}, \
          \"limits\" : {{ \"bytes\" : {{}}, \"graphemes\" : {{ \"max\" : 80 }} }}, \
          \"fi\\u0065ld\" : \"label@1\", \
          \"ed\\u0069tion\" : \"{}\", \
          \"schema\" : 1 \
        }} \t ",
        Edition::U18_0_2026.id()
    );
    let from_compact = ResolvedPolicy::from_json(compact_non_canonical.as_bytes())
        .map_err(|e| format!("compact non-canonical parse failed: {e:?}"))?;
    assert_eq!(from_compact, target_field);
    assert_eq!(
        from_compact.to_canonical_json(),
        target_field.to_canonical_json()
    );
    assert_eq!(
        from_compact.policy_digest_hex(),
        target_field.policy_digest_hex()
    );

    // Unsorted custom expanded document with duplicate stages, redundant whitespace, empty extensions.
    let custom_target = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::CONTROLS_V1)
        .reject(RuleId::BIDI_CONTROLS_V1)
        .repair(RuleId::NON_NFC_V1)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let custom_non_canonical = format!(
        " {{ \
          \"semantics\" : \"core@1\", \
          \"schema\" : 1, \
          \"rules\" : [ \
            {{ \"exceptions\": [], \"stages\": [\"output-postcondition\", \"repair-input\", \"repair-input\"], \"id\": \"non-nfc@1\", \"action\": \"repair\" }}, \
            {{ \"stages\": [\"output-rejection\", \"candidate-rejection\"], \"action\": \"reject\", \"id\": \"controls@1\" }}, \
            {{ \"id\": \"bidi-controls@1\", \"action\": \"reject\", \"stages\": [\"candidate-rejection\", \"output-rejection\"] }} \
          ], \
          \"repertoire\": {{ \"mode\": \"unrestricted\", \"additions\": [], \"exclusions\": [] }}, \
          \"limits\": {{}}, \
          \"ingress\": {{ \"bom\": \"text\", \"mode\": \"strict\" }}, \
          \"field\": null, \
          \"edition_digest\": \"{}\", \
          \"edition\": \"{}\" \
        }} ",
        Edition::U18_0_2026.digest(),
        Edition::U18_0_2026.id()
    );
    let from_expanded = ResolvedPolicy::from_json(custom_non_canonical.as_bytes())
        .map_err(|e| format!("expanded non-canonical parse failed: {e:?}"))?;
    assert_eq!(from_expanded, custom_target);
    assert_eq!(
        from_expanded.to_canonical_json(),
        custom_target.to_canonical_json()
    );
    assert_eq!(
        from_expanded.policy_digest_hex(),
        custom_target.policy_digest_hex()
    );

    // Unknown or invalid JSON stays rejected.
    assert_eq!(
        ResolvedPolicy::from_json(b"\xEF\xBB\xBF{}"),
        Err(PolicyDocumentError::InvalidJson)
    );

    Ok(())
}

// 12. Ingress fidelity across encodings and BOM.
#[test]
fn ingress_fidelity_across_encodings_and_bom() -> TestResult {
    let budget = generous_budget();
    let opts = default_report_options();

    for bom_mode in [BomMode::Text, BomMode::StripEncodedSignature] {
        let ingress = IngressConfig::new(IngressMode::Strict, bom_mode);
        let label_profile = Profile::from_field(
            FieldId::LABEL_V1,
            Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
            Limits::empty(),
            ingress,
        )
        .map_err(|e| format!("{e:?}"))?;
        let custom_profile = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .edition(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .ingress(ingress)
                .repair(RuleId::CR_V1)
                .repair(RuleId::SPACE_VARIANTS_V1)
                .repair(RuleId::NON_NFC_V1)
                .reject(RuleId::BIDI_CONTROLS_V1)
                .max_limit(Unit::Graphemes, 12)
                .build()
                .map_err(|e| format!("{e:?}"))?,
        )
        .map_err(|e| format!("{e:?}"))?;

        let test_cases: [(&Profile, &str); 6] = [
            (&label_profile, "\t\u{00A0}a\u{2010}e\u{0301} \r\n"),
            (&label_profile, "p\u{0430}ypal"),
            (&label_profile, "a \u{0301}"),
            (&custom_profile, "e\u{0301}\u{00A0}😀\r"),
            (&custom_profile, "x\u{202E}y"),
            (&custom_profile, "0123456789abc"),
        ];

        for (profile, text) in test_cases {
            let units: Vec<u16> = text.encode_utf16().collect();
            let u8_bom = encode_utf8_bom(text);
            let le_plain = encode_utf16_le(text, false);
            let le_bom = encode_utf16_le(text, true);
            let be_plain = encode_utf16_be(text, false);
            let be_bom = encode_utf16_be(text, true);

            let mut inputs: Vec<IngressForm<'_>> = vec![
                ("str", Input::str(text), SourceEncoding::Utf8, None),
                (
                    "utf8",
                    Input::utf8_bytes(text.as_bytes()),
                    SourceEncoding::Utf8,
                    None,
                ),
                (
                    "utf16units",
                    Input::utf16_units(&units),
                    SourceEncoding::Utf16Native,
                    None,
                ),
                (
                    "utf16le",
                    Input::utf16_le_bytes(&le_plain),
                    SourceEncoding::Utf16Le,
                    None,
                ),
                (
                    "utf16be",
                    Input::utf16_be_bytes(&be_plain),
                    SourceEncoding::Utf16Be,
                    None,
                ),
            ];
            if bom_mode == BomMode::StripEncodedSignature {
                inputs.push((
                    "utf8_bom",
                    Input::utf8_bytes(&u8_bom),
                    SourceEncoding::Utf8,
                    Some((0, 3)),
                ));
                inputs.push((
                    "utf16le_bom",
                    Input::utf16_le_bytes(&le_bom),
                    SourceEncoding::Utf16Le,
                    Some((0, 2)),
                ));
                inputs.push((
                    "utf16be_bom",
                    Input::utf16_be_bytes(&be_bom),
                    SourceEncoding::Utf16Be,
                    Some((0, 2)),
                ));
            }

            let baseline = snapshot_evaluation(&profile.evaluate(Input::str(text), budget));

            for (name, input, enc, expected_sig) in inputs {
                let ev = profile.evaluate(input, budget);
                let (_, snap_in) = eval_via_evaluate_in(profile, input, budget, &opts)?;
                let (_, snap_into) = eval_via_evaluate_into(profile, input, budget, &opts)?;
                let snap = snapshot_evaluation(&ev);

                assert_eq!(snap, baseline, "{bom_mode}/{name}/{text:?}");
                assert_eq!(snap_in, baseline, "{bom_mode}/{name}/{text:?}");
                assert_eq!(snap_into, baseline, "{bom_mode}/{name}/{text:?}");

                let orig = SourceId::new(1);
                let expected_sig_span = expected_sig
                    .map(|(s, e)| Span::new(orig, s, e).ok_or_else(|| "bad sig".to_owned()))
                    .transpose()?;
                let bounds = native_scalar_boundaries(text, enc, expected_sig_span);

                match ev.outcome() {
                    Outcome::Pass(acc) => {
                        assert_eq!(acc.consumed_signature(), expected_sig_span);
                        for rec in acc.ledger().records() {
                            assert_native_char_attribution(
                                rec.attribution(),
                                orig,
                                &bounds,
                                expected_sig_span,
                                &format!("{bom_mode}/{name}/{text:?}"),
                            )?;
                        }
                    }
                    Outcome::Refuse(refused) => {
                        assert_eq!(refused.consumed_signature(), expected_sig_span);
                        assert_native_char_attribution(
                            refused.attribution(),
                            orig,
                            &bounds,
                            expected_sig_span,
                            &format!("{bom_mode}/{name}/{text:?}"),
                        )?;
                    }
                    Outcome::Incomplete(ex) => {
                        return Err(format!("unexpected Incomplete({ex:?})"));
                    }
                }
            }
        }
    }

    // Verify leading BOM bytes under BomMode::Text are NOT stripped (treated as U+FEFF text).
    let text_label = Profile::from_field(
        FieldId::LABEL_V1,
        Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
        Limits::empty(),
        IngressConfig::strict_text(),
    )
    .map_err(|e| format!("{e:?}"))?;
    let le_with_bom_bytes = encode_utf16_le("abc", true);
    let ev_text_bom = text_label.evaluate(Input::utf16_le_bytes(&le_with_bom_bytes), budget);
    let Some(acc) = ev_text_bom.accepted() else {
        return Err(format!(
            "expected Pass for Text mode U+FEFF + abc, got {:?}",
            ev_text_bom.outcome()
        ));
    };
    assert_eq!(acc.consumed_signature(), None);
    assert_eq!(acc.as_str(), "abc");
    assert_eq!(acc.ledger().len(), 1);
    assert_eq!(
        acc.ledger().records().first().map(|r| r.rule()),
        Some(RuleId::PASTE_DEBRIS_V1)
    );
    assert_eq!(
        acc.ledger().records().first().map(|r| r.attribution()),
        Some(&Attribution::Exact(
            Span::new(SourceId::new(1), 0, 2).ok_or_else(|| "bad span".to_owned())?
        ))
    );

    Ok(())
}

// 13. Edition stability and manifest identity across bounded-unicode and text-policy.
#[test]
fn edition_stability_and_manifest_identity() -> TestResult {
    // Edition constants and LATEST resolution agree across bounded-unicode and text-policy.
    assert_eq!(Edition::LATEST, Edition::U18_0_2026);
    assert_eq!(Edition::latest(), Some(Edition::U18_0_2026));
    assert_eq!(Edition::SUPPORTED, &[Edition::U18_0_2026]);
    assert_eq!(
        Edition::from_id(Edition::U18_0_2026.id()),
        Some(Edition::U18_0_2026)
    );
    assert_eq!(
        Edition::U18_0_2026.unicode_version(),
        text_policy::UNICODE_VERSION
    );
    assert_eq!(
        Edition::U18_0_2026.unicode_version(),
        bounded_unicode::UNICODE_VERSION
    );
    assert_eq!(
        Edition::U18_0_2026.emoji_version(),
        text_policy::EMOJI_VERSION
    );
    assert_eq!(
        Edition::U18_0_2026.emoji_version(),
        bounded_unicode::EMOJI_VERSION
    );
    assert_eq!(
        Edition::U18_0_2026.cldr_version(),
        text_policy::CLDR_VERSION
    );
    assert_eq!(
        Edition::U18_0_2026.cldr_version(),
        bounded_unicode::CLDR_VERSION
    );

    // Manifest JSON round-trip and domain-separated digest match spec vector.
    let manifest_json = Edition::U18_0_2026.manifest_json();
    let parsed_manifest = JcsValue::parse_with_limits(
        manifest_json.as_bytes(),
        ParseLimits::new(1024 * 1024, 32, 4096, 4096),
    )
    .map_err(|e| format!("manifest JCS parse failed: {e:?}"))?;
    assert_eq!(parsed_manifest.to_canonical_string(), manifest_json);
    assert_eq!(
        edition_manifest_digest_hex(manifest_json.as_bytes()),
        Edition::U18_0_2026.digest()
    );

    let vectors = JcsValue::parse_with_limits(
        include_bytes!("../spec/vectors/vectors.json"),
        ParseLimits::new(1024 * 1024, 32, 4096, 4096),
    )
    .map_err(|e| format!("vectors.json parse failed: {e:?}"))?;
    let edition_vec = vectors
        .as_object()
        .and_then(|o| o.get("edition"))
        .and_then(JcsValue::as_object)
        .ok_or_else(|| "missing edition vector".to_owned())?;
    let vec_canonical = edition_vec
        .get("canonical")
        .and_then(JcsValue::as_str)
        .ok_or_else(|| "missing edition canonical".to_owned())?;
    let vec_sha = edition_vec
        .get("sha256")
        .and_then(JcsValue::as_str)
        .ok_or_else(|| "missing edition sha256".to_owned())?;
    assert_eq!(manifest_json, vec_canonical);
    assert_eq!(Edition::U18_0_2026.digest(), vec_sha);

    // Profile resolution with Edition::LATEST and Edition::U18_0_2026 agree.
    let latest_policy = PolicyBuilder::new()
        .edition(Edition::LATEST)
        .field(FieldId::PROSE_V1)
        .allow(PackId::LATIN_V1)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let pinned_policy = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .field(FieldId::PROSE_V1)
        .allow(PackId::LATIN_V1)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(latest_policy, pinned_policy);
    assert_eq!(latest_policy.edition(), Edition::U18_0_2026);
    assert_eq!(latest_policy.edition_digest(), Edition::U18_0_2026.digest());

    let profile = Profile::from_resolved_policy(pinned_policy).map_err(|e| format!("{e:?}"))?;
    let ev = profile.evaluate("hello", generous_budget());
    assert_eq!(ev.policy().edition(), Edition::U18_0_2026);
    assert_eq!(ev.policy().edition_digest(), Edition::U18_0_2026.digest());
    if let MeasureOutcome::Complete(measured) = measure_input("hello", generous_budget()) {
        assert_eq!(measured.edition(), Edition::U18_0_2026);
    } else {
        return Err("measure_input did not complete".to_owned());
    }

    // Pack snapshots / memberships match pinned fixtures through public Repertoire evaluation.
    let pack_fixtures: [(PackId, &str); 4] = [
        (PackId::LATIN_V1, include_str!("fixtures/latin@1.txt")),
        (
            PackId::GREEK_LIMITED_V1,
            include_str!("fixtures/greek-limited@1.txt"),
        ),
        (
            PackId::CYRILLIC_LIMITED_V1,
            include_str!("fixtures/cyrillic-limited@1.txt"),
        ),
        (
            PackId::CJK_LIMITED_V1,
            include_str!("fixtures/cjk-limited@1.txt"),
        ),
    ];

    let budget = generous_budget();
    for (pack, fixture_text) in pack_fixtures {
        let pack_profile = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .edition(Edition::U18_0_2026)
                .allow(pack)
                .build()
                .map_err(|e| format!("{e:?}"))?,
        )
        .map_err(|e| format!("{e:?}"))?;

        let mut in_marked_section = false;
        let mut included_ranges = Vec::new();
        let mut buf = String::new();

        for line in fixture_text.lines() {
            if line == "# Marked spellings" {
                in_marked_section = true;
                continue;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if in_marked_section {
                buf.clear();
                for token in line.split_ascii_whitespace() {
                    let hex = token
                        .strip_prefix("U+")
                        .ok_or_else(|| format!("bad marked token {token}"))?;
                    let cp =
                        u32::from_str_radix(hex, 16).map_err(|e| format!("bad hex {hex}: {e}"))?;
                    let ch = char::from_u32(cp).ok_or_else(|| format!("bad scalar {cp:#x}"))?;
                    buf.push(ch);
                }
                let ev = pack_profile.evaluate(buf.as_str(), budget);
                assert!(
                    ev.accepted().is_some(),
                    "{pack}: marked spelling {line} rejected: {:?}",
                    ev.outcome()
                );
            } else {
                let (first_s, last_s) = line.split_once("..").unwrap_or((line, line));
                let parse_cp = |s: &str| -> Result<u32, String> {
                    let hex = s
                        .strip_prefix("U+")
                        .ok_or_else(|| format!("bad scalar token {s}"))?;
                    u32::from_str_radix(hex, 16).map_err(|e| format!("bad hex {hex}: {e}"))
                };
                let first = parse_cp(first_s)?;
                let last = parse_cp(last_s)?;
                included_ranges.push((first, last));

                // Check endpoints, midpoint, and small ranges completely.
                let mut sample_cps = Vec::new();
                if last - first <= 64 {
                    sample_cps.extend(first..=last);
                } else {
                    sample_cps.push(first);
                    sample_cps.push(first + 1);
                    sample_cps.push(first + (last - first) / 2);
                    sample_cps.push(last - 1);
                    sample_cps.push(last);
                }
                for cp in sample_cps {
                    let ch = char::from_u32(cp).ok_or_else(|| format!("bad scalar {cp:#x}"))?;
                    buf.clear();
                    buf.push(ch);
                    let ev = pack_profile.evaluate(buf.as_str(), budget);
                    assert!(
                        ev.accepted().is_some(),
                        "{pack}: snapshot scalar U+{cp:04X} rejected: {:?}",
                        ev.outcome()
                    );
                }
            }
        }

        // Verify boundary scalars immediately outside snapshot ranges are refused by Repertoire.
        let contains_cp = |cp: u32| -> bool {
            let idx = included_ranges.partition_point(|&(start, _)| start <= cp);
            idx.checked_sub(1)
                .and_then(|i| included_ranges.get(i))
                .is_some_and(|&(start, end)| cp >= start && cp <= end)
        };
        for &(first, last) in &included_ranges {
            for candidate in [first.saturating_sub(1), last.saturating_add(1)] {
                if !contains_cp(candidate)
                    && let Some(ch) = char::from_u32(candidate)
                {
                    buf.clear();
                    buf.push(ch);
                    let ev = pack_profile.evaluate(buf.as_str(), budget);
                    match ev.outcome() {
                        Outcome::Refuse(refused) => {
                            assert_eq!(
                                refused.deciding_refusal().target(),
                                &DecidingTarget::Repertoire,
                                "{pack}: neighbor U+{candidate:04X}"
                            );
                        }
                        other => {
                            return Err(format!(
                                "{pack}: neighbor U+{candidate:04X} outside snapshot was not refused: {other:?}"
                            ));
                        }
                    }
                }
            }
        }
    }

    // Contextual U+3000 and algorithmic Hangul composition in cjk-limited@1.
    let cjk_profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .allow(PackId::CJK_LIMITED_V1)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert!(
        cjk_profile
            .evaluate("漢\u{3000}!", budget)
            .accepted()
            .is_some()
    );
    assert!(matches!(
        cjk_profile.evaluate("!\u{3000}!", budget).outcome(),
        Outcome::Refuse(r) if r.deciding_refusal().target() == &DecidingTarget::Repertoire
    ));
    assert!(
        cjk_profile
            .evaluate("\u{1100}\u{1161}", budget)
            .accepted()
            .is_some()
    );

    Ok(())
}

// 14. Repertoire relaxation and mode consistency for field profiles (prose@1, label@1).
#[test]
fn repertoire_relaxation_and_mode_consistency_for_fields() -> TestResult {
    let budget = generous_budget();
    let opts = default_report_options();

    let mut inputs: Vec<&'static str> = pack_union_corpus();
    inputs.extend([
        "Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t",
        "שָׁלוֹם",
        "مُحَمَّدٌ",
        "བོད་སྐད།",
        "ཀ\u{0F71}\u{0F72}\u{0F7A}\u{0F7C}\u{0F80}\u{0F74}",
        "t\u{0361}ʃəˈnɪtɪk n\u{0329}",
        "ἀρχή",
        "محمد",
        "שלום",
        "ကာ",
        "a\u{200B}b",
        "a\u{2010}e\u{0301}",
        "   ",
        "a\tb",
        "a \t\n",
        "a\u{3000}b",
        "a\u{2028}b",
        "!\u{0301}",
        "#\u{FE0F}\u{20E3}\u{0301}",
        " \u{102C}",
        "\u{24B6}dmin",
    ]);

    let pack_sets: Vec<PackSet> = (1..PACK_COMBINATIONS)
        .map(pack_set_for_mask)
        .collect::<Result<_, _>>()?;

    for &field in FieldId::ALL {
        let unrestricted = Profile::from_field(
            field,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|e| format!("{e:?}"))?;

        let mut unrestricted_snaps = Vec::with_capacity(inputs.len());
        for &input in &inputs {
            let eval_snap = snapshot_evaluation(&unrestricted.evaluate(input, budget));
            let (_, in_snap) =
                eval_via_evaluate_in(&unrestricted, Input::str(input), budget, &opts)?;
            let (_, into_snap) =
                eval_via_evaluate_into(&unrestricted, Input::str(input), budget, &opts)?;
            assert_eq!(eval_snap, in_snap, "{field} unrestricted on {input:?}");
            assert_eq!(eval_snap, into_snap, "{field} unrestricted on {input:?}");
            unrestricted_snaps.push(eval_snap);
        }

        for packs in &pack_sets {
            let pack_profile = Profile::from_field(
                field,
                Repertoire::packs(*packs),
                Limits::empty(),
                IngressConfig::strict_text(),
            )
            .map_err(|e| format!("{e:?}"))?;

            for (idx, &input) in inputs.iter().enumerate() {
                let pack_snap = snapshot_evaluation(&pack_profile.evaluate(input, budget));
                let DecidingSnapshot::Pass {
                    output: pack_out, ..
                } = pack_snap
                else {
                    continue;
                };

                let Some(unr_snap) = unrestricted_snaps.get(idx) else {
                    return Err("missing unrestricted snapshot".to_owned());
                };
                match unr_snap {
                    DecidingSnapshot::Pass {
                        output: unr_out, ..
                    } => {
                        assert_eq!(
                            unr_out, &pack_out,
                            "{field} mode consistency mismatch for {input:?} with {packs:?}"
                        );
                    }
                    other => {
                        return Err(format!(
                            "{field} repertoire relaxation violated for {input:?} with {packs:?}: packs passed, unrestricted gave {other:?}"
                        ));
                    }
                }
            }
        }
    }

    Ok(())
}

// 15. Exhaustive length 0..=5 interaction test for paste-debris@1 × unconditionally-deleted debris.
#[test]
fn paste_debris_contextual_zwsp_exhaustive_debris_interaction() -> TestResult {
    let alphabet: [char; 7] = ['ก', 'ข', '\u{00AD}', '\u{200B}', '\u{FEFF}', 'a', ' '];
    let mut all_strings = Vec::with_capacity(19_608);
    all_strings.push(String::new());
    let mut frontier = vec![String::new()];
    for _len in 1..=5 {
        let mut next_frontier = Vec::with_capacity(frontier.len() * alphabet.len());
        for prefix in &frontier {
            for &ch in &alphabet {
                let mut s = String::with_capacity(prefix.len() + ch.len_utf8());
                s.push_str(prefix);
                s.push(ch);
                all_strings.push(s.clone());
                next_frontier.push(s);
            }
        }
        frontier = next_frontier;
    }
    assert_eq!(all_strings.len(), 19_608);

    let se_asian = Edition::U18_0_2026
        .script_set_from_names(&["Thai", "Khmr", "Laoo", "Mymr"])
        .ok_or_else(|| "missing SE Asian scripts".to_owned())?;
    let strip_other_debris_first = |input: &str| -> String {
        let stripped: String = input
            .chars()
            .filter(|&ch| !matches!(ch, '\u{00AD}' | '\u{2060}' | '\u{FEFF}'))
            .collect();
        let mut out = String::with_capacity(stripped.len());
        let mut prev: Option<char> = None;
        let mut chars = stripped.char_indices();
        while let Some((_, ch)) = chars.next() {
            if ch == '\u{200B}' {
                let prev_ok = prev.is_some_and(|p| {
                    Edition::U18_0_2026
                        .letter_scripts(p)
                        .is_some_and(|s| s.intersects(se_asian))
                        || Edition::U18_0_2026
                            .mark_scripts(p)
                            .is_some_and(|s| s.intersects(se_asian))
                });
                let next_ok = chars.as_str().chars().next().is_some_and(|n| {
                    Edition::U18_0_2026
                        .letter_scripts(n)
                        .is_some_and(|s| s.intersects(se_asian))
                });
                if prev_ok && next_ok {
                    out.push(ch);
                }
            } else {
                out.push(ch);
            }
            prev = Some(ch);
        }
        out
    };

    let budget = generous_budget();
    let paste_only = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::PASTE_DEBRIS_V1)
            .build()
            .map_err(|e| format!("{e:?}"))?,
    )
    .map_err(|e| format!("{e:?}"))?;

    for input in &all_strings {
        let ev = paste_only.evaluate(input.as_str(), budget);
        let acc = ev
            .accepted()
            .ok_or_else(|| format!("paste-debris@1 failed on {input:?}: {:?}", ev.outcome()))?;
        let actual = acc.as_str();
        let reference = strip_other_debris_first(input);
        let declared = substitute_declared_spellings(input)?;
        assert_eq!(
            actual, reference,
            "simultaneous vs strip-first disagreement on {input:?}"
        );
        assert_eq!(
            actual, declared,
            "simultaneous vs declared equivalence disagreement on {input:?}"
        );

        let re_ev = paste_only.evaluate(actual, budget);
        let re_acc = re_ev
            .accepted()
            .ok_or_else(|| format!("idempotence failed on {input:?} -> {actual:?}"))?;
        assert_eq!(re_acc.as_str(), actual);
        assert!(
            re_acc.ledger().is_empty(),
            "non-empty ledger on idempotence re-entry for {input:?} -> {actual:?}"
        );
    }

    // Explicit U+2060 interaction checks alongside U+00AD and U+FEFF.
    for (input, expected) in [
        ("ก\u{00AD}\u{200B}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{00AD}ข", "ก\u{200B}ข"),
        ("ก\u{2060}\u{200B}\u{FEFF}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{200B}ข", "กข"),
        ("ก\u{200B}\u{2060}\u{200B}ข", "กข"),
    ] {
        let out = paste_only
            .evaluate(input, budget)
            .accepted()
            .ok_or_else(|| format!("unexpected refusal on {input:?}"))?
            .as_str()
            .to_owned();
        assert_eq!(out, expected, "{input:?}");
        assert_eq!(strip_other_debris_first(input), expected, "{input:?}");
    }

    for &field in FieldId::ALL {
        let profile = Profile::from_field(
            field,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::strict_text(),
        )
        .map_err(|e| format!("{e:?}"))?;
        let (total, accepted) = check_completeness_and_soundness(
            field,
            &profile,
            all_strings.iter().map(String::as_str),
            "debris_interaction_7scalar",
        )?;
        assert_eq!(total, 19_608);
        assert!(accepted > 10_000);
        for input in &all_strings {
            if let Some(acc) = profile.evaluate(input.as_str(), budget).accepted() {
                let re_ev = profile.evaluate(acc.as_str(), budget);
                let re_acc = re_ev
                    .accepted()
                    .ok_or_else(|| format!("{field} idempotence failed on {input:?}"))?;
                assert_eq!(re_acc.as_str(), acc.as_str());
                assert!(re_acc.ledger().is_empty());
            }
        }
    }

    Ok(())
}
