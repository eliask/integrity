#![allow(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Mutex;

use text_policy::{
    Action, Attribution, Budget, BuildError, DecidingTarget, Edition, Exhaustion, IngressConfig,
    IngressDecode, Input, LimitBounds, Outcome, PackId, PackSet, Policy, PolicyBuilder,
    PolicyStringError, PolicyStringErrorKind, PresetId, RepairRecord, Repertoire, ReportOptions,
    RuleId, SectionState, SourceId, Span, Unit, decode_ingress,
};

#[derive(Clone, Copy, Default)]
struct ProbeState {
    active: bool,
    alloc_calls: usize,
    fail_on_call: Option<usize>,
    live_requested: usize,
    peak_requested: usize,
    total_requested: usize,
    max_single_requested: usize,
}

impl ProbeState {
    const fn new() -> Self {
        Self {
            active: false,
            alloc_calls: 0,
            fail_on_call: None,
            live_requested: 0,
            peak_requested: 0,
            total_requested: 0,
            max_single_requested: 0,
        }
    }
}

thread_local! {
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
    static PROBE: Cell<ProbeState> = const { Cell::new(ProbeState::new()) };
}

struct TrackingAllocator;

#[global_allocator]
static ALLOCATOR: TrackingAllocator = TrackingAllocator;

unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let entered = IN_HOOK
            .try_with(|in_hook| {
                if in_hook.get() {
                    false
                } else {
                    in_hook.set(true);
                    true
                }
            })
            .unwrap_or(false);

        if !entered {
            return unsafe { System.alloc(layout) };
        }

        let should_fail = PROBE
            .try_with(|cell| {
                let mut state = cell.get();
                if !state.active {
                    return false;
                }
                let idx = state.alloc_calls;
                state.alloc_calls += 1;
                if state.fail_on_call == Some(idx) {
                    cell.set(state);
                    return true;
                }
                state.live_requested = state.live_requested.saturating_add(layout.size());
                state.peak_requested = state.peak_requested.max(state.live_requested);
                state.total_requested = state.total_requested.saturating_add(layout.size());
                state.max_single_requested = state.max_single_requested.max(layout.size());
                cell.set(state);
                false
            })
            .unwrap_or(false);

        let _ = IN_HOOK.try_with(|in_hook| in_hook.set(false));

        if should_fail {
            std::ptr::null_mut()
        } else {
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let entered = IN_HOOK
            .try_with(|in_hook| {
                if in_hook.get() {
                    false
                } else {
                    in_hook.set(true);
                    true
                }
            })
            .unwrap_or(false);

        if !entered {
            return unsafe { System.alloc_zeroed(layout) };
        }

        let should_fail = PROBE
            .try_with(|cell| {
                let mut state = cell.get();
                if !state.active {
                    return false;
                }
                let idx = state.alloc_calls;
                state.alloc_calls += 1;
                if state.fail_on_call == Some(idx) {
                    cell.set(state);
                    return true;
                }
                state.live_requested = state.live_requested.saturating_add(layout.size());
                state.peak_requested = state.peak_requested.max(state.live_requested);
                state.total_requested = state.total_requested.saturating_add(layout.size());
                state.max_single_requested = state.max_single_requested.max(layout.size());
                cell.set(state);
                false
            })
            .unwrap_or(false);

        let _ = IN_HOOK.try_with(|in_hook| in_hook.set(false));

        if should_fail {
            std::ptr::null_mut()
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let entered = IN_HOOK
            .try_with(|in_hook| {
                if in_hook.get() {
                    false
                } else {
                    in_hook.set(true);
                    true
                }
            })
            .unwrap_or(false);

        if entered {
            let _ = PROBE.try_with(|cell| {
                let mut state = cell.get();
                if state.active {
                    state.live_requested = state.live_requested.saturating_sub(layout.size());
                    cell.set(state);
                }
            });
            let _ = IN_HOOK.try_with(|in_hook| in_hook.set(false));
        }

        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let entered = IN_HOOK
            .try_with(|in_hook| {
                if in_hook.get() {
                    false
                } else {
                    in_hook.set(true);
                    true
                }
            })
            .unwrap_or(false);

        if !entered {
            return unsafe { System.realloc(ptr, layout, new_size) };
        }

        let should_fail = PROBE
            .try_with(|cell| {
                let mut state = cell.get();
                if !state.active {
                    return false;
                }
                let idx = state.alloc_calls;
                state.alloc_calls += 1;
                if state.fail_on_call == Some(idx) {
                    cell.set(state);
                    return true;
                }
                state.live_requested = state
                    .live_requested
                    .saturating_sub(layout.size())
                    .saturating_add(new_size);
                state.peak_requested = state.peak_requested.max(state.live_requested);
                if new_size > layout.size() {
                    state.total_requested = state
                        .total_requested
                        .saturating_add(new_size - layout.size());
                }
                state.max_single_requested = state.max_single_requested.max(new_size);
                cell.set(state);
                false
            })
            .unwrap_or(false);

        let _ = IN_HOOK.try_with(|in_hook| in_hook.set(false));

        if should_fail {
            std::ptr::null_mut()
        } else {
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }
}

static PROBE_SERIALIZE: Mutex<()> = Mutex::new(());

struct ProbeGuard;

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        let _ = PROBE.try_with(|cell| cell.set(ProbeState::new()));
    }
}

fn run_with_probe<R>(fail_on_call: Option<usize>, f: impl FnOnce() -> R) -> (R, ProbeState) {
    let _lock = PROBE_SERIALIZE.lock().unwrap();
    PROBE.with(|cell| {
        cell.set(ProbeState {
            active: true,
            fail_on_call,
            ..ProbeState::new()
        });
    });
    let _guard = ProbeGuard;
    let res = f();
    let stats = PROBE.with(|cell| {
        let s = cell.get();
        cell.set(ProbeState::new());
        s
    });
    (res, stats)
}

#[test]
fn probe_1_exhaustive_allocation_failure_sweep_never_aborts() {
    let cr_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .build()
        .unwrap();
    let refuse_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, Action::Reject)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(64),
            },
        )
        .build()
        .unwrap();
    let limit_refuse_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(0),
            },
        )
        .build()
        .unwrap();

    let generous = Budget::for_max_input(256);
    let min_opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let full_opts = ReportOptions::new()
        .counts(true)
        .findings(64)
        .observations(64)
        .refused_candidate(true)
        .edit_map(true);

    // 1a. CR-repair Pass one-shot (minimal & full options).
    for opts in [&min_opts, &full_opts] {
        let (baseline, stats) = run_with_probe(None, || {
            cr_profile.evaluate_with_options(Input::str("a\rb"), generous, opts)
        });
        assert!(matches!(baseline.outcome(), Outcome::Pass(_)));
        let total = stats.alloc_calls;
        assert!(total > 0);
        for nth in 0..=total {
            let (ev, _) = run_with_probe(Some(nth), || {
                cr_profile.evaluate_with_options(Input::str("a\rb"), generous, opts)
            });
            match ev.outcome() {
                Outcome::Pass(acc) => {
                    assert_eq!(acc.as_str(), "a\nb");
                }
                Outcome::Incomplete(ex) => {
                    assert_eq!(*ex, Exhaustion::AllocationFailed);
                }
                Outcome::Refuse(_) => panic!("unexpected refuse at nth={nth}"),
            }
        }
    }

    // 1b. Refuse sweep (rule refusal with repairs + limit refusal with Disjoint attribution).
    for (profile, input) in [
        (&refuse_profile, "a\u{200B}b\x01"),
        (&limit_refuse_profile, "a\u{200B}b\u{200B}c"),
    ] {
        for opts in [&min_opts, &full_opts] {
            let (baseline, stats) = run_with_probe(None, || {
                profile.evaluate_with_options(Input::str(input), generous, opts)
            });
            assert!(matches!(baseline.outcome(), Outcome::Refuse(_)));
            for nth in 0..=stats.alloc_calls {
                let (ev, _) = run_with_probe(Some(nth), || {
                    profile.evaluate_with_options(Input::str(input), generous, opts)
                });
                match ev.outcome() {
                    Outcome::Refuse(_) => {}
                    Outcome::Incomplete(ex) => assert_eq!(*ex, Exhaustion::AllocationFailed),
                    Outcome::Pass(_) => panic!("unexpected pass at nth={nth}"),
                }
            }
        }
    }

    // 1c. Budget::zero() Incomplete must perform ZERO heap allocations and never abort.
    for opts in [&min_opts, &full_opts] {
        let (ev, stats) = run_with_probe(Some(0), || {
            cr_profile.evaluate_with_options(Input::str("a\rb"), Budget::zero(), opts)
        });
        assert_eq!(stats.alloc_calls, 0);
        assert_eq!(stats.total_requested, 0);
        assert!(matches!(ev.outcome(), Outcome::Incomplete(_)));
    }
}

#[test]
fn probe_2_unchanged_utf16_decode_charges_output_bytes_once() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);

    // Unchanged UTF-16 decoded into owned UTF-8 is charged output_bytes ONCE (not twice).
    let budget = Budget::new()
        .with_input_bytes(64)
        .with_output_bytes(3)
        .with_working_storage_bytes(4096)
        .with_work(1024);
    let utf16 = [0x0061u16, 0x0062, 0x0063];
    let ev_u16 = profile.evaluate_with_options(Input::utf16_units(&utf16), budget, &opts);
    assert_eq!(ev_u16.accepted().unwrap().as_str(), "abc");
    assert_eq!(ev_u16.report().usage().output_bytes(), 3);
}

#[test]
fn probe_4_decode_ingress_enforces_working_storage_without_allocating() {
    let orig = SourceId::new(1);
    let dec = SourceId::new(2);
    let cfg = IngressConfig::default();

    let utf16le: Vec<u8> = "a€😀".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16native: Vec<u16> = "a€😀".encode_utf16().collect();

    let zero_storage = Budget::new()
        .with_input_bytes(64)
        .with_output_bytes(64)
        .with_work(64)
        .with_working_storage_bytes(0);

    for input in [
        Input::utf16_le_bytes(&utf16le),
        Input::utf16_units(&utf16native),
    ] {
        let (res, stats) =
            run_with_probe(None, || decode_ingress(input, cfg, orig, dec, zero_storage));
        assert_eq!(res, IngressDecode::Incomplete(Exhaustion::WorkingStorage));
        assert_eq!(stats.alloc_calls, 0);
        assert_eq!(stats.total_requested, 0);
    }

    // Storage large enough for the 64-byte string buffer but too small for the 160-byte
    // IngressMap run buffer still fails closed with WorkingStorage before allocating runs.
    let partial_storage = zero_storage.with_working_storage_bytes(64);
    for input in [
        Input::utf16_le_bytes(&utf16le),
        Input::utf16_units(&utf16native),
    ] {
        let (res, stats) = run_with_probe(None, || {
            decode_ingress(input, cfg, orig, dec, partial_storage)
        });
        assert_eq!(res, IngressDecode::Incomplete(Exhaustion::WorkingStorage));
        assert!(stats.peak_requested <= 64);
    }
}

#[test]
fn probe_5_optional_count_reconstruction_checks_storage_before_allocating() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();

    let mut payload = "\r".repeat(10_000);
    payload.push_str("e\u{0301}");

    let base_budget = Budget::new()
        .with_input_bytes(20_000)
        .with_output_bytes(20_000)
        .with_working_storage_bytes(4_000_000)
        .with_work(1_000_000)
        .with_optional_work(1_000_000);

    let no_counts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let with_counts = ReportOptions::new()
        .counts(true)
        .findings(0)
        .observations(0)
        .edit_map(false);

    let (ev_base, stats_base) = run_with_probe(None, || {
        profile.evaluate_with_options(
            Input::str(&payload),
            base_budget.with_optional_storage_bytes(0),
            &no_counts,
        )
    });
    assert!(matches!(ev_base.outcome(), Outcome::Pass(_)));

    for opt_cap in [0u64, 448u64] {
        let (ev, stats) = run_with_probe(None, || {
            profile.evaluate_with_options(
                Input::str(&payload),
                base_budget.with_optional_storage_bytes(opt_cap),
                &with_counts,
            )
        });
        assert!(matches!(ev.outcome(), Outcome::Pass(_)));
        assert_eq!(
            ev.report().counts_state(),
            SectionState::Incomplete(Exhaustion::WorkingStorage)
        );
        assert_eq!(ev.report().usage().peak_optional_storage_bytes(), 0);
        // Zero 10,000-byte clone and zero 20,000-byte replay allocation should occur.
        assert_eq!(
            stats.total_requested, stats_base.total_requested,
            "opt_cap={opt_cap} triggered untracked optional allocations"
        );
        assert_eq!(stats.peak_requested, stats_base.peak_requested);
    }
}

#[test]
fn probe_6_limit_refusal_attribution_stays_within_mandatory_storage() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(0),
            },
        )
        .build()
        .unwrap();

    let mut payload = "a\u{200B}".repeat(10);
    payload.push('b');

    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);

    let budget = Budget::new()
        .with_input_bytes(128)
        .with_output_bytes(128)
        .with_working_storage_bytes(65_536)
        .with_work(10_000)
        .with_optional_work(0)
        .with_optional_storage_bytes(0);

    let (peak_tracked, stats_peak) = run_with_probe(None, || {
        let ev = profile.evaluate_with_options(Input::str(&payload), budget, &opts);
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse, got {:?}", ev.outcome());
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::MaxLimit {
                unit: Unit::Bytes,
                bound: 0,
            }
        );
        assert!(matches!(refused.attribution(), Attribution::Disjoint(s) if s.spans().len() == 11));
        ev.report().usage().peak_working_storage_bytes()
    });

    assert!(
        u64::try_from(stats_peak.peak_requested).unwrap() <= peak_tracked,
        "observed peak requested {} exceeded tracked peak working storage {peak_tracked}",
        stats_peak.peak_requested
    );

    // Lowering working_storage_bytes below the tracked peak fails closed with WorkingStorage
    // rather than spilling outside the storage cap.
    let tight_budget = budget.with_working_storage_bytes(peak_tracked.saturating_sub(1));
    let (outcome_tight, stats_tight) = run_with_probe(None, || {
        profile
            .evaluate_with_options(Input::str(&payload), tight_budget, &opts)
            .into_outcome()
    });
    assert_eq!(
        outcome_tight,
        Outcome::Incomplete(Exhaustion::WorkingStorage)
    );
    assert!(
        u64::try_from(stats_tight.peak_requested).unwrap() <= tight_budget.working_storage_bytes(),
        "observed tight peak requested {} exceeded budget {}",
        stats_tight.peak_requested,
        tight_budget.working_storage_bytes()
    );
}

#[test]
fn probe_7_policy_compilation_oom_sweep() {
    let build = || {
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_V1)))
            .build()
    };
    let (built, build_stats) = run_with_probe(None, build);
    let pinned = built.unwrap().as_str().to_owned();
    assert!(build_stats.alloc_calls > 0);
    for nth in 0..build_stats.alloc_calls {
        let (res, _) = run_with_probe(Some(nth), build);
        assert!(
            matches!(res, Err(BuildError::AllocationFailed)),
            "build fail#{nth} returned unexpected result: {res:?}"
        );
    }

    // Reading a policy string under an allocation failure fails with `AllocationFailed`.
    fn sweep_reads(form: &str, read: impl Fn() -> Result<Policy, PolicyStringError>) {
        let (ok, stats) = run_with_probe(None, &read);
        assert!(ok.is_ok(), "{form}: {ok:?}");
        let mut ooms = 0usize;
        for nth in 0..stats.alloc_calls {
            let (res, _) = run_with_probe(Some(nth), &read);
            match res {
                Ok(_) => {}
                Err(error) if error.kind() == PolicyStringErrorKind::AllocationFailed => ooms += 1,
                Err(other) => {
                    panic!("{form} read fail#{nth} returned unexpected error: {other:?}")
                }
            }
        }
        assert!(ooms > 0, "{form}");
    }
    sweep_reads("pinned", || Policy::parse(&pinned));
    sweep_reads("short", || {
        Policy::parse_or_expand("prose@1:latin@1:bytes=..128", Edition::U18_0_2026)
    });
}

#[test]
fn probe_8_large_span_sort_oom_and_working_storage_bound() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(3),
            },
        )
        .build()
        .unwrap();
    let payload_cr = "a\r".repeat(200);
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let budget = Budget::new()
        .with_input_bytes(4096)
        .with_output_bytes(4096)
        .with_working_storage_bytes(1 << 20)
        .with_work(1 << 20)
        .with_optional_work(0)
        .with_optional_storage_bytes(0);

    let (peak_tracked, stats_peak) = run_with_probe(None, || {
        let ev = profile.evaluate_with_options(Input::str(&payload_cr), budget, &opts);
        assert!(matches!(ev.outcome(), Outcome::Refuse(_)));
        ev.report().usage().peak_working_storage_bytes()
    });
    assert!(
        u64::try_from(stats_peak.peak_requested).unwrap() <= peak_tracked,
        "observed peak requested {} exceeded tracked peak {peak_tracked}",
        stats_peak.peak_requested
    );

    let payload_zwsp = "a\u{200B}".repeat(300);
    let (_, zwsp_stats) = run_with_probe(None, || {
        profile.evaluate_with_options(payload_zwsp.as_str(), budget, &opts)
    });
    for nth in 0..zwsp_stats.alloc_calls {
        let (ev, _) = run_with_probe(Some(nth), || {
            profile.evaluate_with_options(payload_zwsp.as_str(), budget, &opts)
        });
        assert!(
            matches!(
                ev.outcome(),
                Outcome::Refuse(_) | Outcome::Incomplete(Exhaustion::AllocationFailed)
            ),
            "fail#{nth} produced unexpected outcome: {:?}",
            ev.outcome()
        );
    }
}

#[test]
fn probe_9_nfc_scratch_charges_and_bounds_working_storage() {
    let marks = "\u{0301}".repeat(4_000);
    let reject_nfc = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Reject)
        .build()
        .unwrap();
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let zero_storage = Budget::new()
        .with_input_bytes(64_000)
        .with_output_bytes(64_000)
        .with_working_storage_bytes(0)
        .with_work(1_000_000)
        .with_optional_work(0)
        .with_optional_storage_bytes(0);

    let (ev_zero, stats_zero) = run_with_probe(None, || {
        reject_nfc.evaluate_with_options(marks.as_str(), zero_storage, &opts)
    });
    assert_eq!(
        ev_zero.outcome(),
        &Outcome::Incomplete(Exhaustion::WorkingStorage)
    );
    assert_eq!(stats_zero.peak_requested, 0);

    let repair_nfc = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let repair_marks = format!("a{}", "\u{0301}".repeat(4_000));
    let cap_budget = Budget::new()
        .with_input_bytes(64_000)
        .with_output_bytes(64_000)
        .with_working_storage_bytes(16_384)
        .with_work(1_000_000)
        .with_optional_work(0)
        .with_optional_storage_bytes(0);
    let (ev_cap, stats_cap) = run_with_probe(None, || {
        repair_nfc.evaluate_with_options(repair_marks.as_str(), cap_budget, &opts)
    });
    assert_eq!(
        ev_cap.outcome(),
        &Outcome::Incomplete(Exhaustion::WorkingStorage)
    );
    assert!(
        u64::try_from(stats_cap.peak_requested).unwrap() <= cap_budget.working_storage_bytes(),
        "NFC repair spilled past storage cap: {} > {}",
        stats_cap.peak_requested,
        cap_budget.working_storage_bytes()
    );
}

#[test]
fn probe_10_slice_c_compact_repair_storage_oom_and_tracking() {
    let nfc_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let cr_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .build()
        .unwrap();
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);

    // 1. PassReplacements::Arena + CompactReplacement::Owned (>20 bytes coalesced NFC replacement)
    //    and PassReplacements::RepeatedByte { buf } (>64 bytes coalesced CR replacement).
    let nfc_22_in = "e\u{0301}".repeat(11);
    let nfc_22_out = "\u{00E9}".repeat(11);
    assert_eq!(nfc_22_out.len(), 22);
    let cr_70_in = "\r".repeat(70);
    let cr_70_out = "\n".repeat(70);

    for (label, profile, input_str, expected_out) in [
        (
            "nfc_arena_owned",
            &nfc_profile,
            nfc_22_in.as_str(),
            nfc_22_out.as_str(),
        ),
        (
            "cr_repeated_buf",
            &cr_profile,
            cr_70_in.as_str(),
            cr_70_out.as_str(),
        ),
    ] {
        let budget = Budget::for_max_input(1024);
        let (peak_tracked, stats) = run_with_probe(None, || {
            let ev = profile.evaluate_with_options(Input::str(input_str), budget, &opts);
            let acc = ev.accepted().unwrap();
            assert_eq!(acc.as_str(), expected_out, "{label}");
            assert_eq!(acc.ledger().len(), 1, "{label}");
            assert_eq!(
                acc.ledger().records().first().unwrap().replacement(),
                expected_out,
                "{label}"
            );
            ev.report().usage().peak_working_storage_bytes()
        });
        assert!(
            u64::try_from(stats.peak_requested).unwrap() <= peak_tracked,
            "{label}: observed peak requested {} exceeded tracked peak {peak_tracked}",
            stats.peak_requested
        );

        // Tight working_storage_bytes (peak - 1) must fail closed without spilling.
        let tight = budget.with_working_storage_bytes(peak_tracked.saturating_sub(1));
        let (tight_out, tight_stats) = run_with_probe(None, || {
            profile
                .evaluate_with_options(Input::str(input_str), tight, &opts)
                .into_outcome()
        });
        assert_eq!(
            tight_out,
            Outcome::Incomplete(Exhaustion::WorkingStorage),
            "{label}"
        );
        assert!(
            u64::try_from(tight_stats.peak_requested).unwrap() <= tight.working_storage_bytes(),
            "{label}: tight peak requested {} exceeded {}",
            tight_stats.peak_requested,
            tight.working_storage_bytes()
        );

        // Exhaustive OOM injection sweep.
        for nth in 0..=stats.alloc_calls {
            let (ev, _) = run_with_probe(Some(nth), || {
                profile.evaluate_with_options(Input::str(input_str), budget, &opts)
            });
            match ev.outcome() {
                Outcome::Pass(acc) => assert_eq!(acc.as_str(), expected_out),
                Outcome::Incomplete(ex) => {
                    assert_eq!(*ex, Exhaustion::AllocationFailed, "{label} fail#{nth}");
                }
                Outcome::Refuse(_) => panic!("{label} unexpected refuse at fail#{nth}"),
            }
        }
    }

    // 2. RepairRangeState::Overflow under TrackingAllocator OOM sweep (String::new() makes 0 prior allocs).
    let zero_span = Span::new(SourceId::new(0), 1, 2);
    let (rec_ok, ov_stats) = run_with_probe(None, || {
        RepairRecord::new(
            RuleId::PASTE_DEBRIS_V1,
            0..3,
            String::new(),
            Attribution::Unavailable,
            zero_span,
        )
    });
    assert!(rec_ok.is_some());
    assert_eq!(ov_stats.alloc_calls, 1);
    let (res_oom, _) = run_with_probe(Some(0), || {
        RepairRecord::new(
            RuleId::PASTE_DEBRIS_V1,
            0..3,
            String::new(),
            Attribution::Unavailable,
            zero_span,
        )
    });
    assert!(
        res_oom.is_none(),
        "RepairRecord::new Overflow should return None on OOM"
    );
}
