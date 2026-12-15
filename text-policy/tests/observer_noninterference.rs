#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]
#![cfg(all(
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic",
    feature = "pack-cjk"
))]

use text_policy::trace::{
    BoundedTraceRecorder, NoopObserver, SemanticStage, StageCompletion, StageDisposition,
    StageEstablishment, StageResult,
};
use text_policy::{
    Budget, Execution, FieldId, Input, Outcome, PackId, PackSet, PolicyBuilder, Profile,
    Repertoire, ReportOptions, RuleId, Unit, Workspace,
};

fn assert_eval_parity(a: &text_policy::Evaluation<'_>, b: &text_policy::Evaluation<'_>) {
    assert_eq!(a.policy(), b.policy());
    assert_eq!(a.report().usage(), b.report().usage());
    assert_eq!(a.ledger(), b.ledger());
    assert_eq!(a.report().limits(), b.report().limits());
    match (a.outcome(), b.outcome()) {
        (Outcome::Pass(pa), Outcome::Pass(pb)) => {
            assert_eq!(pa.as_str(), pb.as_str());
            assert_eq!(pa.ledger(), pb.ledger());
            assert_eq!(pa.consumed_signature(), pb.consumed_signature());
        }
        (Outcome::Refuse(ra), Outcome::Refuse(rb)) => {
            assert_eq!(ra.deciding_refusal(), rb.deciding_refusal());
            assert_eq!(ra.reason(), rb.reason());
            assert_eq!(ra.attribution(), rb.attribution());
            assert_eq!(ra.diagnostic_candidate(), rb.diagnostic_candidate());
            assert_eq!(ra.consumed_signature(), rb.consumed_signature());
        }
        (Outcome::Incomplete(ea), Outcome::Incomplete(eb)) => {
            assert_eq!(ea, eb);
        }
        (oa, ob) => panic!("outcome mismatch: {oa:?} vs {ob:?}"),
    }
}

fn assert_work_sum_identity(recorder: &BoundedTraceRecorder, mandatory_work: u64) {
    assert_eq!(recorder.mandatory_work_total(), mandatory_work);
    let sum = recorder.attributed_stage_work_sum();
    let unattr = recorder.unattributed_mandatory_work();
    assert_eq!(
        sum.saturating_add(unattr),
        mandatory_work,
        "sum(stage_work)={sum} + unattributed={unattr} != mandatory={mandatory_work}"
    );
}

#[test]
fn observer_zero_interference_across_tight_work_and_storage_budgets() {
    let packs = PackSet::new([
        PackId::LATIN_V1,
        PackId::GREEK_LIMITED_V1,
        PackId::CYRILLIC_LIMITED_V1,
        PackId::CJK_LIMITED_V1,
    ])
    .unwrap();
    let prose = Profile::field("prose@1", packs).unwrap();
    let max_bytes_profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .field(FieldId::PROSE_V1)
            .allow(packs)
            .max_limit(Unit::Bytes, 6)
            .build()
            .unwrap(),
    )
    .unwrap();
    let conflict_profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::OUTER_WHITESPACE_V1)
            .build()
            .unwrap(),
    )
    .unwrap();

    let raw_malformed: &[u8] = b"\x03\xff\xfe";
    let utf16_surrogate: &[u8] = b"\x00\xd8";
    let cases: Vec<(&Profile, Input<'_>)> = vec![
        (&prose, Input::Str("hello world")),
        (&prose, Input::Str("Café")),
        (&prose, Input::Str("  a\r\nb\u{00A0}e\u{0301}  ")),
        (&prose, Input::Str("Cafe\u{0301}")),
        (&prose, Input::Str("\u{202E}txt.exe")),
        (&prose, Input::Utf8Bytes(raw_malformed)),
        (&prose, Input::Utf16LeBytes(utf16_surrogate)),
        (&max_bytes_profile, Input::Str("hello world")),
        (&conflict_profile, Input::Str(" \u{0301}")),
    ];

    let opts = ReportOptions::new()
        .counts(true)
        .findings(16)
        .observations(16)
        .refused_candidate(true)
        .edit_map(true);

    for (profile, input) in cases {
        for work in (0..=80u64).step_by(5) {
            for storage in [0u64, 32, 64, 128, 256, 512, 4096] {
                let budget = Budget::new()
                    .with_input_bytes(4096)
                    .with_output_bytes(64)
                    .with_working_storage_bytes(storage)
                    .with_work(work);

                let baseline = profile.evaluate_with_options(input, budget, &opts);

                let mut noop = NoopObserver;
                let noop_eval =
                    profile.evaluate_with_options_and_observer(input, budget, &opts, &mut noop);
                assert_eval_parity(&baseline, &noop_eval);

                let mut rec0 = BoundedTraceRecorder::new(0, 0);
                let eval0 =
                    profile.evaluate_with_options_and_observer(input, budget, &opts, &mut rec0);
                assert_eval_parity(&baseline, &eval0);
                assert!(rec0.is_truncated());
                assert!(rec0.stages().is_empty());
                assert_work_sum_identity(&rec0, baseline.report().usage().work());

                let mut rec2 = BoundedTraceRecorder::new(2, 512);
                let eval2 =
                    profile.evaluate_with_options_and_observer(input, budget, &opts, &mut rec2);
                assert_eval_parity(&baseline, &eval2);
                assert!(rec2.is_truncated());
                assert!(rec2.stages().len() + rec2.rule_events().len() <= 2);
                assert_work_sum_identity(&rec2, baseline.report().usage().work());

                let mut rec_full = BoundedTraceRecorder::new(4096, 1_048_576);
                let eval_full =
                    profile.evaluate_with_options_and_observer(input, budget, &opts, &mut rec_full);
                assert_eval_parity(&baseline, &eval_full);
                assert!(!rec_full.is_truncated());
                assert_eq!(rec_full.stages().len(), SemanticStage::ALL.len());
                assert_eq!(rec_full.unattributed_mandatory_work(), 0);
                assert_work_sum_identity(&rec_full, baseline.report().usage().work());
            }
        }
    }
}

#[test]
fn fast_path_vs_closure_skip_vs_fallback_proof_methods_and_work_attribution() {
    let packs = PackSet::new([PackId::LATIN_V1]).unwrap();
    let prose = Profile::field("prose@1", packs).unwrap();
    let budget = Budget::for_max_input(4096);
    let opts = ReportOptions::new();

    // 1. Clean ASCII fast-path ("hello") -> ascii-blocked, remaining stages short-circuited
    let mut rec_ascii = BoundedTraceRecorder::new(4096, 1_048_576);
    let ev_ascii = prose.evaluate_with_options_and_observer("hello", budget, &opts, &mut rec_ascii);
    assert!(matches!(ev_ascii.outcome(), Outcome::Pass(_)));
    assert_eq!(rec_ascii.unattributed_mandatory_work(), 0);
    assert_work_sum_identity(&rec_ascii, ev_ascii.report().usage().work());
    let fp = rec_ascii
        .stages()
        .iter()
        .find(|s| s.stage == SemanticStage::CleanFastPath)
        .unwrap();
    assert_eq!(fp.disposition, StageDisposition::Executed);
    assert_eq!(fp.implementation_pass, Some("ascii-blocked"));
    assert_eq!(fp.result, StageResult::Satisfied);
    let post = rec_ascii
        .stages()
        .iter()
        .find(|s| s.stage == SemanticStage::Postconditions)
        .unwrap();
    assert_eq!(post.establishment, StageEstablishment::ByConstruction);
    assert_eq!(post.exclusive_mandatory_work, Some(0));

    // 2. Clean non-ASCII singleton fast-path ("Café") -> ascii-then-singleton
    let mut rec_singleton = BoundedTraceRecorder::new(4096, 1_048_576);
    let ev_singleton =
        prose.evaluate_with_options_and_observer("Café", budget, &opts, &mut rec_singleton);
    assert!(matches!(ev_singleton.outcome(), Outcome::Pass(_)));
    assert_eq!(rec_singleton.unattributed_mandatory_work(), 0);
    let fp_s = rec_singleton
        .stages()
        .iter()
        .find(|s| s.stage == SemanticStage::CleanFastPath)
        .unwrap();
    assert_eq!(fp_s.implementation_pass, Some("ascii-then-singleton"));

    // 3. Fallback + NFC closure skip ("Cafe\u{0301}") -> CleanFastPath short-circuited fallback,
    //    NfcRepair changed, Postconditions established ByConstruction via nfc-closure-skip-proof with 0 work
    let mut rec_nfc = BoundedTraceRecorder::new(4096, 1_048_576);
    let ev_nfc =
        prose.evaluate_with_options_and_observer("Cafe\u{0301}", budget, &opts, &mut rec_nfc);
    assert!(matches!(ev_nfc.outcome(), Outcome::Pass(_)));
    assert_eq!(rec_nfc.unattributed_mandatory_work(), 0);
    assert_work_sum_identity(&rec_nfc, ev_nfc.report().usage().work());
    let fp_n = rec_nfc
        .stages()
        .iter()
        .find(|s| s.stage == SemanticStage::CleanFastPath)
        .unwrap();
    assert_eq!(fp_n.completion, StageCompletion::ShortCircuited);
    assert_eq!(fp_n.stop_reason, Some("fell back to full pipeline"));
    let nfc_stage = rec_nfc
        .stages()
        .iter()
        .find(|s| s.stage == SemanticStage::NfcRepair)
        .unwrap();
    assert_eq!(nfc_stage.result, StageResult::Changed);
    assert!(nfc_stage.exclusive_mandatory_work.unwrap() > 0);
    let post_n = rec_nfc
        .stages()
        .iter()
        .find(|s| s.stage == SemanticStage::Postconditions)
        .unwrap();
    assert_eq!(post_n.implementation_pass, Some("nfc-closure-skip-proof"));
    assert_eq!(post_n.establishment, StageEstablishment::ByConstruction);
    assert_eq!(post_n.completion, StageCompletion::ShortCircuited);
    assert_eq!(post_n.exclusive_mandatory_work, Some(0));
}

#[test]
fn execution_and_workspace_observed_paths_match_unobserved() {
    let packs = PackSet::new([PackId::LATIN_V1]).unwrap();
    let prose = Profile::field("prose@1", packs).unwrap();
    let budget = Budget::for_max_input(1024);
    let opts = ReportOptions::new();

    let mut exec_a = Execution::new(budget);
    let src_a = exec_a.register_source(Input::Str("Cafe\u{0301}")).unwrap();
    let eval_a = prose.evaluate_in(src_a, &mut exec_a, &opts).unwrap();

    let mut exec_b = Execution::new(budget);
    let src_b = exec_b.register_source(Input::Str("Cafe\u{0301}")).unwrap();
    let mut rec_b = BoundedTraceRecorder::new(4096, 1_048_576);
    let eval_b = prose
        .evaluate_in_with_observer(
            src_b,
            &mut exec_b,
            &text_policy::AdmissionRequirements::new(),
            &opts,
            &mut rec_b,
        )
        .unwrap();

    assert_eval_parity(&eval_a, &eval_b);
    assert_work_sum_identity(&rec_b, eval_b.report().usage().work());

    let mut ws = Workspace::new();
    let mut exec_c = Execution::new(budget);
    let src_c = exec_c.register_source(Input::Str("hello")).unwrap();
    let mut rec_c = BoundedTraceRecorder::new(4096, 1_048_576);
    let eval_c = prose
        .evaluate_into_with_observer(
            src_c,
            &mut exec_c,
            &mut ws,
            &text_policy::AdmissionRequirements::new(),
            &opts,
            &mut rec_c,
        )
        .unwrap();
    assert_work_sum_identity(&rec_c, eval_c.report().usage().work());
}
