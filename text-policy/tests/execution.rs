//! Integration tests for shared `Execution`, storage accounting, `Workspace`, cancellation,
//! execution identity, and mandatory/optional resource isolation.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use bounded_unicode::{Edition, Meter};
use text_policy::{
    ACCOUNTING_EDITION, AdmissionRequirements, Attribution, Budget, CancelFlag, CancelSignal,
    CancelToken, DecidingTarget, Execution, ExecutionError, Exhaustion, Input, LocalCancelFlag,
    MeasureOutcome, Outcome, PolicyBuilder, Profile, RefusalClass, RegisterError, Repertoire,
    ReportOptions, RuleId, SectionState, SourceId, SourceStage, Span, Unit, Workspace, inspect_in,
    measure_in,
};

fn full_budget() -> Budget {
    Budget::for_max_input(4096)
}

#[test]
fn two_field_reentry_and_provenance_across_dropped_first_evaluation() {
    let policy_a = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .repair(RuleId::PASTE_DEBRIS_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let policy_b = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::NON_NFC_V1)
            .reject(RuleId::BIDI_CONTROLS_V1)
            .build()
            .unwrap(),
    )
    .unwrap();

    // UTF-16LE BOM + "e\u{0301}\r\u{200B}x\u{202E}"
    // BOM: [0..2), 'e': [2..4), '\u{0301}': [4..6), '\r': [6..8), '\u{200B}': [8..10),
    // 'x': [10..12), '\u{202E}': [12..14)
    let raw_units = [0xFEFFu16, 0x0065, 0x0301, 0x000D, 0x200B, 0x0078, 0x202E];
    let mut raw_le = Vec::new();
    for u in raw_units {
        raw_le.extend_from_slice(&u.to_le_bytes());
    }

    let mut exec = Execution::new(full_budget());
    assert_eq!(exec.accounting_edition(), ACCOUNTING_EDITION);

    let root = exec
        .register_source(Input::utf16_le_bytes(&raw_le))
        .unwrap();
    let root_id = root.id();

    let mut ws_a = Workspace::new();
    let mut ws_b = Workspace::new();

    let eval_a = policy_a
        .evaluate_into(root, &mut exec, &mut ws_a, &ReportOptions::new())
        .unwrap();
    let acc_a = eval_a.accepted().expect("policy_a should pass");
    assert_eq!(acc_a.as_str(), "e\u{0301}\nx\u{202E}");
    let out_a_id = acc_a.source_id().expect("shared execution sets source_id");
    let handle_a = acc_a
        .as_source_handle()
        .expect("accepted output can re-enter same execution");

    // Re-enter eval_a output into policy_b using ws_b.
    let eval_b = policy_b
        .evaluate_into(handle_a, &mut exec, &mut ws_b, &ReportOptions::new())
        .unwrap();

    // Drop eval_a and reset ws_a while keeping eval_b alive!
    drop(eval_a);
    ws_a.reset();

    match eval_b.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Rule(RuleId::BIDI_CONTROLS_V1)
            );
            // Refusal attribution on eval_b points to its registered input (eval_a's output: "é\nx\u{202E}"
            // -> "e\u{0301}\nx\u{202E}" at byte range [5..8)), and attribute_to_original maps that
            // span back to the root UTF-16LE BOM source [12..14) even after eval_a is dropped.
            assert_eq!(
                refused.attribution(),
                &Attribution::Exact(Span::new(out_a_id, 5, 8).unwrap())
            );
            let mapped_root = exec
                .attribute_to_original(out_a_id, Span::new(out_a_id, 5, 8).unwrap())
                .unwrap();
            assert_eq!(
                mapped_root,
                Attribution::Exact(Span::new(root_id, 12, 14).unwrap())
            );
        }
        other => panic!("expected Refuse, got {other:?}"),
    }

    // Explicit provenance query from policy_a's output span for 'e\u{0301}' + 'x' -> root bytes.
    let attr_first = exec
        .attribute_to_original(out_a_id, Span::new(out_a_id, 0, 3).unwrap())
        .unwrap();
    assert_eq!(
        attr_first,
        Attribution::Exact(Span::new(root_id, 2, 6).unwrap())
    );
    let attr_x = exec
        .attribute_to_original(out_a_id, Span::new(out_a_id, 4, 5).unwrap())
        .unwrap();
    assert_eq!(
        attr_x,
        Attribution::Exact(Span::new(root_id, 10, 12).unwrap())
    );

    // Check a chained pass case as well, where policy_b normalizes e+U+0301 -> U+00E9 and we trace
    // the output source back through both steps to root_id.
    let mut ws_a2 = Workspace::new();
    let mut ws_b2 = Workspace::new();
    let clean_units = [0xFEFFu16, 0x0065, 0x0301, 0x000D, 0x200B, 0x0078];
    let mut clean_le = Vec::new();
    for u in clean_units {
        clean_le.extend_from_slice(&u.to_le_bytes());
    }
    let root2 = exec
        .register_source(Input::utf16_le_bytes(&clean_le))
        .unwrap();
    let root2_id = root2.id();
    let ev1 = policy_a
        .evaluate_into(root2, &mut exec, &mut ws_a2, &ReportOptions::new())
        .unwrap();
    let h1 = ev1.accepted().unwrap().as_source_handle().unwrap();
    let ev2 = policy_b
        .evaluate_into(h1, &mut exec, &mut ws_b2, &ReportOptions::new())
        .unwrap();
    drop(ev1);
    ws_a2.reset();

    let acc2 = ev2.accepted().expect("clean text should pass policy_b");
    assert_eq!(acc2.as_str(), "\u{00E9}\nx");
    let out2_id = acc2.source_id().unwrap();
    let e_acute_len = "\u{00E9}".len() as u64;
    let traced = exec
        .attribute_to_original(out2_id, Span::new(out2_id, 0, e_acute_len).unwrap())
        .unwrap();
    assert_eq!(
        traced,
        Attribution::Exact(Span::new(root2_id, 2, 6).unwrap())
    );

    let info_root = exec.source_info(root2_id).unwrap();
    assert_eq!(info_root.stage(), SourceStage::Original);
    let info_out = exec.source_info(out2_id).unwrap();
    assert_eq!(info_out.stage(), SourceStage::Output);

    drop(ev2);
    ws_b2.reset();
    drop(eval_b);
    ws_b.reset();
}

#[test]
fn workspace_reuse_and_storage_accounting_trace() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .repair(RuleId::NON_NFC_V1)
            .build()
            .unwrap(),
    )
    .unwrap();

    let mut exec = Execution::new(
        Budget::new()
            .with_input_bytes(8192)
            .with_output_bytes(8192)
            .with_working_storage_bytes(65_536)
            .with_work(100_000),
    );
    let initial_usage = exec.usage();
    assert_eq!(initial_usage.live_working_storage_bytes(), 0);
    assert_eq!(initial_usage.peak_working_storage_bytes(), 0);

    let text = "a\re\u{0301}b\rc";
    let src = exec.register_source(Input::str(text)).unwrap();
    let after_reg = exec.usage();
    assert!(after_reg.live_working_storage_bytes() > 0);
    assert!(after_reg.peak_working_storage_bytes() >= after_reg.live_working_storage_bytes());
    assert_eq!(after_reg.input_bytes(), text.len() as u64);
    assert_eq!(after_reg.work(), 1);

    let mut ws = Workspace::new();
    assert_eq!(ws.retained_bytes(), 0);

    let eval = profile
        .evaluate_into(
            src,
            &mut exec,
            &mut ws,
            &ReportOptions::new()
                .counts(false)
                .findings(0)
                .observations(0),
        )
        .unwrap();
    assert_eq!(eval.accepted().unwrap().as_str(), "a\n\u{00E9}b\nc");
    drop(eval);

    let retained = ws.retained_bytes();
    assert!(retained > 0);
    let after_eval = exec.usage();
    assert!(after_eval.peak_working_storage_bytes() >= retained);
    // Transient evaluation buffers were released; execution still tracks persistent metadata/provenance.
    assert!(after_eval.live_working_storage_bytes() >= after_reg.live_working_storage_bytes());
    assert!(after_eval.output_bytes() > 0);

    // Workspace::reset clears logical text while keeping allocated capacity unchanged.
    ws.reset();
    assert_eq!(ws.retained_bytes(), retained);

    // Reusing the reset workspace across another evaluation works cleanly after dropping `eval`.
    let src2 = exec.register_source(Input::str("x\ry")).unwrap();
    let eval2 = profile
        .evaluate_into(src2, &mut exec, &mut ws, &ReportOptions::new())
        .unwrap();
    assert_eq!(eval2.accepted().unwrap().as_str(), "x\ny");
    drop(eval2);

    ws.release_storage();
    assert_eq!(ws.retained_bytes(), 0);

    // Adapter storage reservation & release tracks live and preserves peak.
    let before_res = exec.usage();
    let res = exec.reserve_working_storage(512).unwrap();
    assert_eq!(res.bytes(), 512);
    let during_res = exec.usage();
    assert_eq!(
        during_res.live_working_storage_bytes(),
        before_res.live_working_storage_bytes() + 512
    );
    assert!(
        during_res.peak_working_storage_bytes() >= before_res.live_working_storage_bytes() + 512
    );
    exec.release_working_storage(res);
    let after_res = exec.usage();
    assert_eq!(
        after_res.live_working_storage_bytes(),
        before_res.live_working_storage_bytes()
    );
    assert_eq!(
        after_res.peak_working_storage_bytes(),
        during_res.peak_working_storage_bytes()
    );

    // Adapter meter and byte charging seam.
    exec.charge_input_bytes(4).unwrap();
    exec.charge_output_bytes(3).unwrap();
    exec.meter().charge(5).unwrap();
    let final_usage = exec.usage();
    assert_eq!(final_usage.input_bytes(), after_res.input_bytes() + 4);
    assert_eq!(final_usage.output_bytes(), after_res.output_bytes() + 3);
    assert_eq!(final_usage.work(), after_res.work() + 5);
}

#[test]
fn optional_reporting_isolation_preserves_second_field_on_tight_mandatory_boundary() {
    let profile_a = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .repair(RuleId::NON_NFC_V1)
            .reject(RuleId::CONTROLS_EXCEPT_TAB_LF_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let profile_b = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .reject(RuleId::BIDI_CONTROLS_V1)
            .limit(Unit::Scalars, 128)
            .build()
            .unwrap(),
    )
    .unwrap();

    let field_a = "e\u{0301}\r😀\u{200C}\u{0301} ";
    let field_b_pass = "ok\rline";
    let field_b_refuse = "bad\u{202E}txt";

    // Measure minimum mandatory work and working storage needed for field_a + field_b without optional sections.
    let disabled = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false)
        .edit_map(false);

    for (b_text, expect_pass) in [(field_b_pass, true), (field_b_refuse, false)] {
        let probe_budget = Budget::new()
            .with_input_bytes(1024)
            .with_output_bytes(1024)
            .with_working_storage_bytes(65_536)
            .with_work(10_000);
        let mut probe_exec = Execution::new(probe_budget);
        let ha = probe_exec.register_source(Input::str(field_a)).unwrap();
        let hb = probe_exec.register_source(Input::str(b_text)).unwrap();
        let eva = profile_a
            .evaluate_in(ha, &mut probe_exec, &disabled)
            .unwrap();
        let evb = profile_b
            .evaluate_in(hb, &mut probe_exec, &disabled)
            .unwrap();
        assert!(
            matches!(eva.outcome(), Outcome::Pass(_)),
            "probe_exec field A failed: {:?}",
            eva.outcome()
        );
        assert_eq!(matches!(evb.outcome(), Outcome::Pass(_)), expect_pass);
        let usage = probe_exec.usage();
        let exact_work = usage.work();
        let exact_storage = usage.peak_working_storage_bytes();

        let option_variants = [
            disabled.clone(),
            ReportOptions::new(),
            ReportOptions::new()
                .counts(true)
                .findings(128)
                .observations(128)
                .refused_candidate(true)
                .edit_map(true),
            ReportOptions::new()
                .counts(true)
                .findings(1)
                .observations(2)
                .refused_candidate(false)
                .edit_map(true),
        ];

        let baseline_budget = Budget::new()
            .with_input_bytes(1024)
            .with_output_bytes(1024)
            .with_working_storage_bytes(exact_storage)
            .with_work(exact_work);

        // Baseline run without optional pools.
        let mut base_exec = Execution::new(baseline_budget);
        let ha0 = base_exec.register_source(Input::str(field_a)).unwrap();
        let hb0 = base_exec.register_source(Input::str(b_text)).unwrap();
        let _eva0 = profile_a
            .evaluate_in(ha0, &mut base_exec, &disabled)
            .unwrap();
        let evb0 = profile_b
            .evaluate_in(hb0, &mut base_exec, &disabled)
            .unwrap();

        for opts_a in &option_variants {
            for opt_pool in [None, Some((10, 64)), Some((10_000, 16_384))] {
                let mut tight_budget = baseline_budget;
                if let Some((ow, os)) = opt_pool {
                    tight_budget = tight_budget
                        .with_optional_work(ow)
                        .with_optional_storage_bytes(os);
                }
                let mut exec = Execution::new(tight_budget);
                let ha = exec.register_source(Input::str(field_a)).unwrap();
                let hb = exec.register_source(Input::str(b_text)).unwrap();
                let eva = profile_a.evaluate_in(ha, &mut exec, opts_a).unwrap();
                assert!(
                    matches!(eva.outcome(), Outcome::Pass(_)),
                    "field A mandatory admission must succeed even if optional sections cannot complete"
                );
                // When optional pools are omitted in shared Execution, requested sections mark Incomplete rather than stealing mandatory budget.
                if opt_pool.is_none() && opts_a.counts_enabled_probe() {
                    assert!(matches!(
                        eva.report().counts_state(),
                        SectionState::Incomplete(_)
                    ));
                }

                let evb = profile_b.evaluate_in(hb, &mut exec, &disabled).unwrap();
                match (evb0.outcome(), evb.outcome()) {
                    (Outcome::Pass(a), Outcome::Pass(b)) => {
                        assert_eq!(a.as_str(), b.as_str());
                        assert_eq!(a.ledger(), b.ledger());
                    }
                    (Outcome::Refuse(a), Outcome::Refuse(b)) => {
                        assert_eq!(a.deciding_refusal(), b.deciding_refusal());
                        assert_eq!(a.reason(), b.reason());
                        assert_eq!(a.attribution(), b.attribution());
                    }
                    (other_a, other_b) => panic!(
                        "optional reporting on field A altered field B outcome: {other_a:?} vs {other_b:?}"
                    ),
                }
            }
        }
    }
}

trait ReportOptionsProbe {
    fn counts_enabled_probe(&self) -> bool;
}

impl ReportOptionsProbe for ReportOptions {
    fn counts_enabled_probe(&self) -> bool {
        self == &ReportOptions::new()
            || self
                == &ReportOptions::new()
                    .counts(true)
                    .findings(128)
                    .observations(128)
                    .refused_candidate(true)
                    .edit_map(true)
            || self
                == &ReportOptions::new()
                    .counts(true)
                    .findings(1)
                    .observations(2)
                    .refused_candidate(false)
                    .edit_map(true)
    }
}

#[test]
fn foreign_and_stale_source_handles_are_rejected() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap(),
    )
    .unwrap();
    let opts = ReportOptions::new();

    // 1. Live foreign Execution rejection.
    let mut exec_a = Execution::new(full_budget());
    let mut exec_b = Execution::new(full_budget());
    let handle_a = exec_a.register_source(Input::str("alpha")).unwrap();

    assert_eq!(
        profile
            .evaluate_in(handle_a.clone(), &mut exec_b, &opts)
            .unwrap_err(),
        ExecutionError::ForeignSource
    );
    let mut ws = Workspace::new();
    assert_eq!(
        profile
            .evaluate_into(handle_a.clone(), &mut exec_b, &mut ws, &opts)
            .unwrap_err(),
        ExecutionError::ForeignSource
    );
    assert_eq!(
        measure_in(handle_a.clone(), Edition::LATEST, &mut exec_b).unwrap_err(),
        ExecutionError::ForeignSource
    );
    assert_eq!(
        inspect_in(handle_a.clone(), Edition::LATEST, &mut exec_b, &opts).unwrap_err(),
        ExecutionError::ForeignSource
    );

    // 2. Stale handle from a dropped Execution cannot match recycled heap allocations in new Executions.
    let stale_handle = {
        let mut temp_exec = Execution::new(full_budget());
        temp_exec.register_source(Input::str("stale")).unwrap()
    };
    for _ in 0..32 {
        let mut fresh_exec = Execution::new(full_budget());
        assert_eq!(
            profile
                .evaluate_in(stale_handle.clone(), &mut fresh_exec, &opts)
                .unwrap_err(),
            ExecutionError::ForeignSource
        );
    }
}

#[test]
fn empty_source_registration_is_bounded_by_working_storage_and_work() {
    let storage_bounded = Budget::new()
        .with_input_bytes(0)
        .with_output_bytes(0)
        .with_working_storage_bytes(256)
        .with_work(100_000);
    let mut exec = Execution::new(storage_bounded);
    let mut count = 0usize;
    let err = loop {
        match exec.register_source(Input::str("")) {
            Ok(_) => count += 1,
            Err(e) => break e,
        }
        assert!(count < 10_000, "empty source registration must be bounded");
    };
    assert_eq!(err, RegisterError::WorkingStorageExhausted);
    assert!(count > 0);

    let work_bounded = Budget::new()
        .with_input_bytes(0)
        .with_output_bytes(0)
        .with_working_storage_bytes(65_536)
        .with_work(3);
    let mut exec_work = Execution::new(work_bounded);
    for _ in 0..3 {
        exec_work.register_source(Input::str("")).unwrap();
    }
    assert_eq!(
        exec_work.register_source(Input::str("")).unwrap_err(),
        RegisterError::WorkExhausted
    );
}

struct CountingCancelSignal {
    trip_after: usize,
    polls: AtomicUsize,
}

impl CancelSignal for CountingCancelSignal {
    fn is_cancelled(&self) -> bool {
        let n = self.polls.fetch_add(1, Ordering::Relaxed);
        n >= self.trip_after
    }
}

#[test]
fn portable_cancellation_across_local_atomic_and_cross_thread_tokens() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .reject(RuleId::CONTROLS_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let opts = ReportOptions::new();

    // 1. LocalCancelFlag (Cell<bool>)
    let local_flag = LocalCancelFlag::new();
    let mut exec_local = Execution::with_cancel_signal(full_budget(), &local_flag);
    let h_ok = exec_local.register_source(Input::str("ok")).unwrap();
    local_flag.cancel();
    assert_eq!(
        exec_local.register_source(Input::str("late")).unwrap_err(),
        RegisterError::Cancelled
    );
    let ev = profile.evaluate_in(h_ok, &mut exec_local, &opts).unwrap();
    assert_eq!(ev.outcome(), &Outcome::Incomplete(Exhaustion::Cancelled));

    // 2. CancelFlag (AtomicBool) tripped mid-evaluation via custom cooperative CancelSignal & CancelFlag.
    let atomic_flag = CancelFlag::new();
    let mut exec_atomic = Execution::with_cancel_signal(full_budget(), &atomic_flag);
    let h_a = exec_atomic.register_source(Input::str("hello")).unwrap();
    atomic_flag.cancel();
    let m_res = measure_in(h_a, Edition::LATEST, &mut exec_atomic).unwrap();
    assert_eq!(m_res, MeasureOutcome::Incomplete(Exhaustion::Cancelled));

    // Custom cooperative CancelSignal tripping mid-execution.
    let signal = Arc::new(CountingCancelSignal {
        trip_after: 5,
        polls: AtomicUsize::new(0),
    });
    let mut exec_mid = Execution::with_cancel_signal(full_budget(), signal.as_ref());
    let long_input = "a".repeat(256);
    let h_long = exec_mid.register_source(Input::str(&long_input)).unwrap();
    let ev_mid = profile.evaluate_in(h_long, &mut exec_mid, &opts).unwrap();
    assert_eq!(
        ev_mid.outcome(),
        &Outcome::Incomplete(Exhaustion::Cancelled)
    );

    // 3. Cross-thread CancelToken (`Arc<CancelFlag>`).
    let token = CancelToken::new();
    let worker_token = token.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut exec = Execution::with_cancel_token(Budget::for_max_input(1024), worker_token);
        let src = exec.register_source(Input::str("abc")).unwrap();
        ready_tx.send(()).unwrap();
        loop {
            let ev = profile.evaluate_in(src.clone(), &mut exec, &opts).unwrap();
            if matches!(ev.outcome(), Outcome::Incomplete(Exhaustion::Cancelled)) {
                return true;
            }
            std::thread::yield_now();
        }
    });
    ready_rx.recv().unwrap();
    token.cancel();
    assert!(handle.join().unwrap());
}

#[test]
fn branded_execution_scope_chains_sources_without_identity_allocation() {
    let profile_a = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let profile_b = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::NON_NFC_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let opts = ReportOptions::new();

    Execution::with_scope(full_budget(), |scope| {
        let src = scope.register_source(Input::str("e\u{0301}\r")).unwrap();
        let root_id: SourceId = src.id();
        let mut ws_a = Workspace::new();
        let mut ws_b = Workspace::new();

        let ev_a = scope
            .evaluate_into(&profile_a, src, &mut ws_a, &opts)
            .unwrap();
        let acc_a = ev_a.accepted().unwrap();
        assert_eq!(acc_a.as_str(), "e\u{0301}\n");
        let h_a = acc_a.as_source_handle().unwrap();

        let ev_b = scope
            .evaluate_into(&profile_b, h_a, &mut ws_b, &opts)
            .unwrap();
        drop(ev_a);
        ws_a.reset();

        let acc_b = ev_b.accepted().unwrap();
        assert_eq!(acc_b.as_str(), "\u{00E9}\n");
        let out_b_id = acc_b.source_id().unwrap();

        let traced = scope
            .attribute_to_original(out_b_id, Span::new(out_b_id, 0, 2).unwrap())
            .unwrap();
        assert_eq!(
            traced,
            Attribution::Exact(Span::new(root_id, 0, 3).unwrap())
        );
        assert_eq!(scope.accounting_edition(), ACCOUNTING_EDITION);
    });
}

#[test]
fn mandatory_edit_map_requirement_fails_closed_when_budget_is_tight() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .repair(RuleId::NON_NFC_V1)
            .build()
            .unwrap(),
    )
    .unwrap();

    let input = "a\r\ne\u{0301}".repeat(8);
    let opts_no_edit = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let req_edit = AdmissionRequirements::new().with_require_edit_map(true);

    // Probe minimum working storage when EditMap is optional vs required.
    let mut probe_exec = Execution::new(full_budget());
    let h_probe = probe_exec.register_source(Input::str(&input)).unwrap();
    let ev_probe = profile
        .evaluate_in_with_requirements(h_probe, &mut probe_exec, &req_edit, &opts_no_edit)
        .unwrap();
    assert!(matches!(ev_probe.outcome(), Outcome::Pass(_)));
    assert!(ev_probe.report().edit_map().is_some());
    assert_eq!(ev_probe.report().edit_map_state(), SectionState::Complete);

    // Constrain working storage below what provenance requires: must fail closed to Incomplete(WorkingStorage)
    // when require_edit_map is true, rather than silently omitting EditMap.
    let tight_storage = probe_exec
        .usage()
        .live_working_storage_bytes()
        .saturating_sub(1);
    let mut tight_exec = Execution::new(
        Budget::new()
            .with_input_bytes(1024)
            .with_output_bytes(1024)
            .with_working_storage_bytes(tight_storage.max(64))
            .with_work(100_000),
    );
    let h_tight = tight_exec.register_source(Input::str(&input)).unwrap();
    let ev_tight = profile
        .evaluate_in_with_requirements(h_tight, &mut tight_exec, &req_edit, &opts_no_edit)
        .unwrap();
    assert!(
        matches!(
            ev_tight.outcome(),
            Outcome::Incomplete(Exhaustion::WorkingStorage | Exhaustion::Work)
        ),
        "expected fail-closed Incomplete outcome when mandatory EditMap exceeds storage, got {:?}",
        ev_tight.outcome()
    );
}

#[test]
fn multipass_attribution_tight_storage_zero_leak_and_no_mandatory_edit_map_clone() {
    let profile_1 = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .repair(RuleId::PASTE_DEBRIS_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let profile_2 = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::NON_NFC_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let profile_3 = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::OUTER_WHITESPACE_V1)
            .build()
            .unwrap(),
    )
    .unwrap();

    let raw = "  a\r\u{200B}e\u{0301}b\r\u{200B}e\u{0301}c  ";
    let opts_off = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let opts_edit_map = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(true);

    // 1. Measure exact mandatory working storage across 3 chained multi-pass evaluations.
    let mut probe_exec = Execution::new(full_budget());
    let s0 = probe_exec.register_source(Input::str(raw)).unwrap();
    let root_id = s0.id();
    let ev1 = profile_1
        .evaluate_in(s0, &mut probe_exec, &opts_off)
        .unwrap();
    let h1 = ev1.accepted().unwrap().as_source_handle().unwrap();
    let ev2 = profile_2
        .evaluate_in(h1, &mut probe_exec, &opts_off)
        .unwrap();
    let h2 = ev2.accepted().unwrap().as_source_handle().unwrap();
    let ev3 = profile_3
        .evaluate_in(h2, &mut probe_exec, &opts_off)
        .unwrap();
    let out3_id = ev3.accepted().unwrap().source_id().unwrap();
    let exact_chain_peak = probe_exec.usage().peak_working_storage_bytes();
    let pre_attr_live = probe_exec.usage().live_working_storage_bytes();
    let expected_attr = Attribution::Disjoint(
        text_policy::SpanSet::new(vec![
            Span::new(root_id, 2, 4).unwrap(),
            Span::new(root_id, 7, 11).unwrap(),
        ])
        .unwrap(),
    );
    let a1 = probe_exec
        .attribute_to_original(out3_id, Span::new(out3_id, 0, 5).unwrap())
        .unwrap();
    assert_eq!(a1, expected_attr);
    let attr_peak = probe_exec.usage().peak_working_storage_bytes();
    assert_eq!(
        probe_exec.usage().live_working_storage_bytes(),
        pre_attr_live
    );

    // 2. Repeating the 3-hop chain + multiple attribution walks at the exact peak budget
    //    MUST still pass even when optional `edit_map(true)` is requested with `optional_storage_bytes(0)`,
    //    proving zero mandatory EditMap clone and zero multi-hop attribution storage leaks.
    let tight_budget = Budget::new()
        .with_input_bytes(4096)
        .with_output_bytes(4096)
        .with_working_storage_bytes(exact_chain_peak.max(attr_peak))
        .with_work(100_000)
        .with_optional_work(10_000)
        .with_optional_storage_bytes(0);
    let mut tight_exec = Execution::new(tight_budget);
    let s0 = tight_exec.register_source(Input::str(raw)).unwrap();
    let root_id = s0.id();
    let ev1 = profile_1
        .evaluate_in(s0, &mut tight_exec, &opts_edit_map)
        .unwrap();
    assert!(matches!(ev1.outcome(), Outcome::Pass(_)));
    assert_eq!(
        ev1.report().edit_map_state(),
        SectionState::Incomplete(Exhaustion::WorkingStorage)
    );
    let h1 = ev1.accepted().unwrap().as_source_handle().unwrap();
    let ev2 = profile_2
        .evaluate_in(h1, &mut tight_exec, &opts_edit_map)
        .unwrap();
    assert!(matches!(ev2.outcome(), Outcome::Pass(_)));
    let h2 = ev2.accepted().unwrap().as_source_handle().unwrap();
    let ev3 = profile_3
        .evaluate_in(h2, &mut tight_exec, &opts_edit_map)
        .unwrap();
    let out3_id = ev3.accepted().unwrap().source_id().unwrap();
    let live_before_walks = tight_exec.usage().live_working_storage_bytes();

    let expected_tight_attr = Attribution::Disjoint(
        text_policy::SpanSet::new(vec![
            Span::new(root_id, 2, 4).unwrap(),
            Span::new(root_id, 7, 11).unwrap(),
        ])
        .unwrap(),
    );
    for _ in 0..8 {
        let attr = tight_exec
            .attribute_to_original(out3_id, Span::new(out3_id, 0, 5).unwrap())
            .unwrap();
        assert_eq!(attr, expected_tight_attr);
        assert_eq!(
            tight_exec.usage().live_working_storage_bytes(),
            live_before_walks
        );
    }
}

#[test]
fn commit_pass_provenance_failure_keeps_live_storage_exact_on_retry() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .repair(RuleId::PASTE_DEBRIS_V1)
            .repair(RuleId::NON_NFC_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let text = "a\r\u{200B}e\u{0301}b";

    // Probe peak working storage across 2 commits to ensure our sweep spans commit_pass_provenance boundary.
    let mut probe = Execution::new(full_budget());
    let s1 = probe.register_source(Input::str(text)).unwrap();
    let _ = profile.evaluate_in(s1.clone(), &mut probe, &opts).unwrap();
    let _ = profile.evaluate_in(s1, &mut probe, &opts).unwrap();
    let max_cap = probe.usage().peak_working_storage_bytes() + 128;

    let mut saw_incomplete = false;
    let mut saw_pass = false;
    for storage_cap in (64..=max_cap).step_by(8) {
        let mut exec = Execution::new(
            Budget::new()
                .with_input_bytes(4096)
                .with_output_bytes(4096)
                .with_working_storage_bytes(storage_cap)
                .with_work(100_000),
        );
        let Ok(h1) = exec.register_source(Input::str(text)) else {
            continue;
        };
        let baseline = exec.usage().live_working_storage_bytes();
        let ev1 = profile.evaluate_in(h1.clone(), &mut exec, &opts).unwrap();
        match ev1.outcome() {
            Outcome::Incomplete(Exhaustion::WorkingStorage) => {
                saw_incomplete = true;
                assert_eq!(
                    exec.usage().live_working_storage_bytes(),
                    baseline,
                    "failed call leaked live storage at cap={storage_cap}"
                );
                // Re-running a cheaper input or reserving the exact remaining bytes must still agree!
                let remaining = storage_cap.saturating_sub(baseline);
                if remaining > 0 {
                    let res = exec.reserve_working_storage(remaining).unwrap();
                    assert_eq!(exec.usage().live_working_storage_bytes(), storage_cap);
                    exec.release_working_storage(res);
                    assert_eq!(exec.usage().live_working_storage_bytes(), baseline);
                }
            }
            Outcome::Pass(_) => {
                saw_pass = true;
                let after_first = exec.usage().live_working_storage_bytes();
                let ev2 = profile.evaluate_in(h1, &mut exec, &opts).unwrap();
                if matches!(
                    ev2.outcome(),
                    Outcome::Incomplete(Exhaustion::WorkingStorage)
                ) {
                    assert_eq!(exec.usage().live_working_storage_bytes(), after_first);
                }
            }
            other => panic!("unexpected outcome at storage_cap={storage_cap}: {other:?}"),
        }
    }
    assert!(saw_incomplete && saw_pass);
}

#[test]
fn branded_scope_reserves_and_releases_within_single_scope() {
    Execution::with_scope(full_budget(), |scope| {
        let before = scope.usage();
        let res = scope.reserve_working_storage(128).unwrap();
        assert_eq!(res.bytes(), 128);
        let during = scope.usage();
        assert_eq!(
            during.live_working_storage_bytes(),
            before.live_working_storage_bytes() + 128
        );
        assert!(during.peak_working_storage_bytes() >= during.live_working_storage_bytes());
        scope.release_working_storage(res);
        let after = scope.usage();
        assert_eq!(
            after.live_working_storage_bytes(),
            before.live_working_storage_bytes()
        );
        assert_eq!(
            after.peak_working_storage_bytes(),
            during.peak_working_storage_bytes()
        );
    });
}

#[test]
fn budget_zero_fails_closed() {
    let zero = Budget::zero();
    assert_eq!(zero.input_bytes(), 0);
    assert_eq!(zero.output_bytes(), 0);
    assert_eq!(zero.working_storage_bytes(), 0);
    assert_eq!(zero.work(), 0);
    assert_eq!(zero.optional_work(), Some(0));
    assert_eq!(zero.optional_storage_bytes(), Some(0));

    let profile = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .compile()
        .unwrap();
    let non_empty = profile.evaluate(Input::str("a"), zero);
    assert!(matches!(
        non_empty.outcome(),
        Outcome::Incomplete(Exhaustion::InputBytes)
    ));

    let mut exec = Execution::new(zero);
    assert!(exec.register_source(Input::str("")).is_err());
    assert!(exec.charge_input_bytes(1).is_err());
    assert!(exec.charge_output_bytes(1).is_err());
    assert!(exec.reserve_working_storage(1).is_err());
}

#[test]
fn utf16_output_bytes_boundary_matches_across_one_shot_evaluate_in_and_evaluate_into() {
    let profile = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .repair(RuleId::CR_V1)
        .compile()
        .unwrap();
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false);

    // Unchanged UTF-16LE ("a\u{00E9}b" -> 4 decoded UTF-8 bytes, 6 UTF-16LE input bytes).
    let unchanged_le: Vec<u16> = "a\u{00E9}b".encode_utf16().collect();
    let unchanged_bytes: Vec<u8> = unchanged_le.iter().flat_map(|u| u.to_le_bytes()).collect();

    let exact_unchanged = Budget::for_max_input(64).with_output_bytes(4);
    let ev_one = profile.evaluate_with_options(
        Input::utf16_le_bytes(&unchanged_bytes),
        exact_unchanged,
        &opts,
    );
    assert_eq!(ev_one.accepted().unwrap().as_str(), "a\u{00E9}b");

    let mut exec_in = Execution::new(exact_unchanged);
    let src_in = exec_in
        .register_source(Input::utf16_le_bytes(&unchanged_bytes))
        .unwrap();
    let ev_in = profile.evaluate_in(src_in, &mut exec_in, &opts).unwrap();
    assert_eq!(ev_in.accepted().unwrap().as_str(), "a\u{00E9}b");
    assert_eq!(exec_in.usage().output_bytes(), 4);

    let mut exec_into = Execution::new(exact_unchanged);
    let src_into = exec_into
        .register_source(Input::utf16_le_bytes(&unchanged_bytes))
        .unwrap();
    let mut ws = Workspace::new();
    let ev_into = profile
        .evaluate_into(src_into, &mut exec_into, &mut ws, &opts)
        .unwrap();
    assert_eq!(ev_into.accepted().unwrap().as_str(), "a\u{00E9}b");
    assert_eq!(exec_into.usage().output_bytes(), 4);

    // One byte short of decoded UTF-8 length fails with OutputBytes everywhere.
    let short_unchanged = Budget::for_max_input(64).with_output_bytes(3);
    assert_eq!(
        profile
            .evaluate_with_options(
                Input::utf16_le_bytes(&unchanged_bytes),
                short_unchanged,
                &opts
            )
            .outcome(),
        &Outcome::Incomplete(Exhaustion::OutputBytes)
    );
    let mut exec_short_in = Execution::new(short_unchanged);
    let src_short_in = exec_short_in
        .register_source(Input::utf16_le_bytes(&unchanged_bytes))
        .unwrap();
    assert_eq!(
        profile
            .evaluate_in(src_short_in, &mut exec_short_in, &opts)
            .unwrap()
            .outcome(),
        &Outcome::Incomplete(Exhaustion::OutputBytes)
    );
    let mut exec_short_into = Execution::new(short_unchanged);
    let src_short_into = exec_short_into
        .register_source(Input::utf16_le_bytes(&unchanged_bytes))
        .unwrap();
    let mut ws_short = Workspace::new();
    assert_eq!(
        profile
            .evaluate_into(src_short_into, &mut exec_short_into, &mut ws_short, &opts)
            .unwrap()
            .outcome(),
        &Outcome::Incomplete(Exhaustion::OutputBytes)
    );

    // Repaired UTF-16LE ("a\rb" -> 3 decoded UTF-8 bytes + 3 repaired UTF-8 bytes in Execution).
    let repaired_le: Vec<u16> = "a\rb".encode_utf16().collect();
    let repaired_bytes: Vec<u8> = repaired_le.iter().flat_map(|u| u.to_le_bytes()).collect();

    let tight_repaired = Budget::for_max_input(64).with_output_bytes(5);
    let mut exec_rep_fail = Execution::new(tight_repaired);
    let src_rep_fail = exec_rep_fail
        .register_source(Input::utf16_le_bytes(&repaired_bytes))
        .unwrap();
    assert_eq!(
        profile
            .evaluate_in(src_rep_fail, &mut exec_rep_fail, &opts)
            .unwrap()
            .outcome(),
        &Outcome::Incomplete(Exhaustion::OutputBytes)
    );

    let pass_repaired = Budget::for_max_input(64).with_output_bytes(6);
    let mut exec_rep_in = Execution::new(pass_repaired);
    let src_rep_in = exec_rep_in
        .register_source(Input::utf16_le_bytes(&repaired_bytes))
        .unwrap();
    let ev_rep_in = profile
        .evaluate_in(src_rep_in, &mut exec_rep_in, &opts)
        .unwrap();
    assert_eq!(ev_rep_in.accepted().unwrap().as_str(), "a\nb");
    assert_eq!(exec_rep_in.usage().output_bytes(), 6);

    let mut exec_rep_into = Execution::new(pass_repaired);
    let src_rep_into = exec_rep_into
        .register_source(Input::utf16_le_bytes(&repaired_bytes))
        .unwrap();
    let mut ws_rep = Workspace::new();
    let ev_rep_into = profile
        .evaluate_into(src_rep_into, &mut exec_rep_into, &mut ws_rep, &opts)
        .unwrap();
    assert_eq!(ev_rep_into.accepted().unwrap().as_str(), "a\nb");
    assert_eq!(exec_rep_into.usage().output_bytes(), 6);
}

#[test]
fn refused_candidate_optional_storage_is_single_charged_across_adapters() {
    let profile = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::BIDI_CONTROLS_V1)
        .compile()
        .unwrap();
    let utf16_units: Vec<u16> = "ok\u{202E}".encode_utf16().collect();
    let utf16_bytes: Vec<u8> = utf16_units.iter().flat_map(|u| u.to_le_bytes()).collect();
    // 5 decoded UTF-8 bytes ("ok\u{202E}"), single 64-byte tracked String capacity in optional pool.
    let tight_budget = Budget::for_max_input(64)
        .with_output_bytes(5)
        .with_optional_storage_bytes(64);
    let opts_cand = ReportOptions::new()
        .counts(true)
        .findings(0)
        .observations(0)
        .refused_candidate(true);

    let ev_one = profile.evaluate_with_options(
        Input::utf16_le_bytes(&utf16_bytes),
        tight_budget,
        &opts_cand,
    );
    let Outcome::Refuse(ref_one) = ev_one.outcome() else {
        panic!("expected Refuse, got {:?}", ev_one.outcome());
    };
    assert_eq!(ref_one.diagnostic_candidate(), Some("ok\u{202E}"));
    assert_eq!(ev_one.report().counts_state(), SectionState::Complete);

    let mut exec_in = Execution::new(tight_budget);
    let src_in = exec_in
        .register_source(Input::utf16_le_bytes(&utf16_bytes))
        .unwrap();
    let ev_in = profile
        .evaluate_in(src_in, &mut exec_in, &opts_cand)
        .unwrap();
    let Outcome::Refuse(ref_in) = ev_in.outcome() else {
        panic!("expected Refuse, got {:?}", ev_in.outcome());
    };
    assert_eq!(ref_in.diagnostic_candidate(), Some("ok\u{202E}"));
    assert_eq!(exec_in.usage().peak_optional_storage_bytes(), 64);

    let mut exec_into = Execution::new(tight_budget);
    let src_into = exec_into
        .register_source(Input::utf16_le_bytes(&utf16_bytes))
        .unwrap();
    let mut ws = Workspace::new();
    let ev_into = profile
        .evaluate_into(src_into, &mut exec_into, &mut ws, &opts_cand)
        .unwrap();
    let Outcome::Refuse(ref_into) = ev_into.outcome() else {
        panic!("expected Refuse, got {:?}", ev_into.outcome());
    };
    assert_eq!(ref_into.diagnostic_candidate(), Some("ok\u{202E}"));
    assert_eq!(exec_into.usage().peak_optional_storage_bytes(), 64);

    let mut exec_str_into = Execution::new(tight_budget);
    let src_str_into = exec_str_into
        .register_source(Input::str("ok\u{202E}"))
        .unwrap();
    ws.reset();
    let ev_str_into = profile
        .evaluate_into(src_str_into, &mut exec_str_into, &mut ws, &opts_cand)
        .unwrap();
    let Outcome::Refuse(ref_str_into) = ev_str_into.outcome() else {
        panic!("expected Refuse, got {:?}", ev_str_into.outcome());
    };
    assert_eq!(ref_str_into.diagnostic_candidate(), Some("ok\u{202E}"));
    assert_eq!(exec_str_into.usage().peak_optional_storage_bytes(), 64);

    // When refused_candidate=false, counts do not allocate from optional_storage_bytes.
    let zero_opt_budget = Budget::for_max_input(64).with_optional_storage_bytes(0);
    let opts_no_cand = ReportOptions::new()
        .counts(true)
        .findings(0)
        .observations(0)
        .refused_candidate(false);
    let mut exec_zero = Execution::new(zero_opt_budget);
    let src_zero = exec_zero.register_source(Input::str("ok\u{202E}")).unwrap();
    ws.reset();
    let ev_zero = profile
        .evaluate_into(src_zero, &mut exec_zero, &mut ws, &opts_no_cand)
        .unwrap();
    let Outcome::Refuse(ref_zero) = ev_zero.outcome() else {
        panic!("expected Refuse, got {:?}", ev_zero.outcome());
    };
    assert_eq!(ref_zero.diagnostic_candidate(), None);
    assert_eq!(ev_zero.report().counts_state(), SectionState::Complete);
    assert_eq!(exec_zero.usage().peak_optional_storage_bytes(), 0);
}
