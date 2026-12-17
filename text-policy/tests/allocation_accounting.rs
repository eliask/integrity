#![allow(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Mutex;

use text_policy::inspection::{DetailRequest, InspectionOutcome, InspectionRequest, inspect};
use text_policy::{
    Action, Attribution, BuildError, DecidingTarget, Edition, Evaluation, IngressConfig, Input,
    LimitBounds, MeasureOutcome, OperationError, Options, Outcome, PackId, PackSet, Policy,
    PolicyBuilder, PolicyStringError, PolicyStringErrorKind, PresetId, RepairRecord, Repertoire,
    ReportOptions, Resource, RuleId, ScriptsOutcome, SectionState, SourceId, Span, Unit,
    decode_ingress, inspect_input, scripts_present,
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

/// The smallest storage cap under which `complete` holds for a run within `caps` with that
/// cap: the peak storage the run tracks.
fn needed_storage(caps: Options, complete: impl Fn(Options) -> bool) -> u64 {
    let mut hi = 1u64 << 32;
    assert!(complete(caps.with_storage_bytes(hi)));
    if complete(caps.with_storage_bytes(0)) {
        return 0;
    }
    let mut lo = 0u64;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if complete(caps.with_storage_bytes(mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

const STORAGE_CAPACITY: fn(u64) -> OperationError = |limit| OperationError::Capacity {
    resource: Resource::Storage,
    limit,
};

/// Fail each allocation of `run` in turn: each run gives the allocation error or the same
/// result as a run with no failure, which `whole` accepts.
fn sweep<T: PartialEq + std::fmt::Debug>(
    label: &str,
    run: impl Fn() -> Result<T, OperationError>,
    whole: impl Fn(&T) -> bool,
) {
    let (first, stats) = run_with_probe(None, &run);
    let first = first.unwrap();
    assert!(whole(&first), "{label}: {first:?}");
    assert!(stats.alloc_calls > 0, "{label}");
    let mut failed = 0usize;
    for nth in 0..=stats.alloc_calls {
        match run_with_probe(Some(nth), &run).0 {
            Ok(result) => assert_eq!(result, first, "{label}: fail#{nth}"),
            Err(OperationError::AllocationFailed) => failed += 1,
            Err(other) => panic!("{label}: fail#{nth} gave {other:?}"),
        }
    }
    assert!(failed > 0, "{label}");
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
    let prose = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();

    let caps = Options::for_max_input(256);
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

    // 1a. Passes with repairs, every allocation of evaluation failing in turn.
    for opts in [&min_opts, &full_opts] {
        sweep(
            "cr",
            || {
                cr_profile
                    .evaluate_with_options(Input::str("a\rb"), caps, opts)
                    .map(Evaluation::into_outcome)
            },
            |outcome| matches!(outcome, Outcome::Pass(acc) if acc.as_str() == "a\nb"),
        );
        let varied = "Cafe\u{301} a\u{A0}b  \u{200B}x \r\n\u{FEFF}y\u{2011}z";
        sweep(
            "prose",
            || {
                prose
                    .evaluate_with_options(Input::str(varied), caps, opts)
                    .map(Evaluation::into_outcome)
            },
            |outcome| matches!(outcome, Outcome::Pass(_)),
        );
    }

    // 1b. Refusals: a rule refusal with repairs and a limit refusal with disjoint attribution.
    for (profile, input) in [
        (&refuse_profile, "a\u{200B}b\x01"),
        (&limit_refuse_profile, "a\u{200B}b\u{200B}c"),
        (&prose, "a\u{A0}b\u{202E}c\r\n"),
    ] {
        for opts in [&min_opts, &full_opts] {
            sweep(
                input,
                || {
                    profile
                        .evaluate_with_options(Input::str(input), caps, opts)
                        .map(Evaluation::into_outcome)
                },
                |outcome| matches!(outcome, Outcome::Refuse(_)),
            );
        }
    }

    // 1c. An input over its cap is not evaluated, with no heap allocation at all.
    for opts in [&min_opts, &full_opts] {
        let (result, stats) = run_with_probe(Some(0), || {
            cr_profile
                .evaluate_with_options(Input::str("a\rb"), Options::for_max_input(0), opts)
                .map(Evaluation::into_outcome)
        });
        assert_eq!(stats.alloc_calls, 0);
        assert_eq!(stats.total_requested, 0);
        assert_eq!(result, Err(OperationError::InputTooLarge { limit: 0 }));
    }
}

/// Script counting, inspection and measurement give the allocation error, never a panic or a
/// partial result, whichever allocation fails.
#[test]
fn probe_1d_scripts_inspection_and_measurement_survive_each_allocation_failing() {
    let caps = Options::for_max_input(256);
    let text = "\u{0E20}\u{0E32}\u{0E29}\u{0E32} \u{0645}\u{0631}\u{060C} e\u{301}\u{200B}\r\n";
    let units: Vec<u16> = text.encode_utf16().collect();
    for input in [Input::str(text), Input::utf16_units(&units)] {
        sweep(
            "scripts",
            || scripts_present(Edition::U18_0_2026, input, caps),
            |outcome| matches!(outcome, ScriptsOutcome::Complete(r) if r.counts().len() == 5),
        );
        let request = InspectionRequest {
            detail: DetailRequest {
                occurrences: usize::MAX,
                occurrences_per_feature: 16,
                characters: 64,
                skip_plain_whitespace: false,
            },
            ..InspectionRequest::new(Edition::U18_0_2026)
        };
        sweep(
            "inspect",
            || inspect(input, &request, &caps),
            |outcome| {
                matches!(outcome, InspectionOutcome::Complete(i)
                    if !i.occurrences().is_truncated() && !i.characters().items().is_empty())
            },
        );
        let observe = ReportOptions::new().counts(true).observations(64);
        sweep(
            "measure",
            || inspect_input(Edition::U18_0_2026, input, caps, &observe),
            |outcome| matches!(outcome, MeasureOutcome::Complete(m) if !m.observations().is_empty()),
        );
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

    // Unchanged UTF-16 decoded into owned UTF-8 is charged output bytes once: three output
    // bytes hold "abc", two do not.
    let caps = Options::for_max_input(64).with_storage_bytes(4096);
    let utf16 = [0x0061u16, 0x0062, 0x0063];
    let ev_u16 = profile
        .evaluate_with_options(Input::utf16_units(&utf16), caps.with_output_bytes(3), &opts)
        .unwrap();
    assert_eq!(ev_u16.accepted().unwrap().as_str(), "abc");
    assert_eq!(
        profile
            .evaluate_with_options(Input::utf16_units(&utf16), caps.with_output_bytes(2), &opts)
            .err(),
        Some(OperationError::Capacity {
            resource: Resource::Output,
            limit: 2
        })
    );
}

#[test]
fn probe_4_decode_ingress_enforces_working_storage_without_allocating() {
    let orig = SourceId::new(1);
    let dec = SourceId::new(2);
    let cfg = IngressConfig::default();

    let utf16le: Vec<u8> = "a€😀".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16native: Vec<u16> = "a€😀".encode_utf16().collect();

    let zero_storage = Options::for_max_input(64).with_storage_bytes(0);

    for input in [
        Input::utf16_le_bytes(&utf16le),
        Input::utf16_units(&utf16native),
    ] {
        let (res, stats) =
            run_with_probe(None, || decode_ingress(input, cfg, orig, dec, zero_storage));
        assert_eq!(res, Err(STORAGE_CAPACITY(0)));
        assert_eq!(stats.alloc_calls, 0);
        assert_eq!(stats.total_requested, 0);
    }

    // Storage large enough for the 64-byte string buffer but too small for the 160-byte
    // The IngressMap run buffer fails closed before allocating runs.
    let partial_storage = zero_storage.with_storage_bytes(64);
    for input in [
        Input::utf16_le_bytes(&utf16le),
        Input::utf16_units(&utf16native),
    ] {
        let (res, stats) = run_with_probe(None, || {
            decode_ingress(input, cfg, orig, dec, partial_storage)
        });
        assert_eq!(res, Err(STORAGE_CAPACITY(64)));
        assert!(stats.peak_requested <= 64);
    }
}

/// Counts are optional detail: asking for them never needs more storage, so it never turns a
/// result into a capacity error.
#[test]
fn probe_5_counts_need_no_storage_beyond_the_evaluation() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();

    let mut payload = "\r".repeat(10_000);
    payload.push_str("e\u{0301}");

    let caps = Options::for_max_input(20_000);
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

    let needed = needed_storage(caps, |caps| {
        profile
            .evaluate_with_options(Input::str(&payload), caps, &no_counts)
            .is_ok()
    });
    let ev = profile
        .evaluate_with_options(
            Input::str(&payload),
            caps.with_storage_bytes(needed),
            &with_counts,
        )
        .unwrap();
    assert!(matches!(ev.outcome(), Outcome::Pass(_)));
    assert_eq!(ev.report().counts_state(), SectionState::Complete);
    assert_eq!(ev.report().output_counts().unwrap().bytes, 10_002);
}

/// Every byte an evaluation allocates is within its storage cap: at the smallest cap it
/// completes under, and one byte below, where it stops with the capacity error.
fn assert_tracked_within_cap(
    label: &str,
    caps: Options,
    run: impl Fn(Options) -> Result<Outcome<'static>, OperationError>,
) {
    let needed = needed_storage(caps, |caps| run(caps).is_ok());
    let at_cap = caps.with_storage_bytes(needed);
    let (result, stats) = run_with_probe(None, || run(at_cap));
    assert!(result.is_ok(), "{label}");
    assert!(
        u64::try_from(stats.peak_requested).unwrap() <= needed,
        "{label}: observed peak requested {} exceeded the {needed}-byte cap it completes under",
        stats.peak_requested
    );
    let tight = caps.with_storage_bytes(needed - 1);
    let (result, stats) = run_with_probe(None, || run(tight));
    assert_eq!(result.err(), Some(STORAGE_CAPACITY(needed - 1)), "{label}");
    assert!(
        u64::try_from(stats.peak_requested).unwrap() < needed,
        "{label}: tight peak requested {} exceeded {}",
        stats.peak_requested,
        needed - 1
    );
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
    let caps = Options::for_max_input(128);

    let ev = profile
        .evaluate_with_options(Input::str(&payload), caps, &opts)
        .unwrap();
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

    assert_tracked_within_cap("limit refusal", caps, |caps| {
        profile
            .evaluate_with_options(Input::str(&payload), caps, &opts)
            .and_then(|ev| ev.try_into_owned())
            .map(Evaluation::into_outcome)
    });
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
    let caps = Options::for_max_input(4096);

    assert_tracked_within_cap("CR refusal", caps, |caps| {
        profile
            .evaluate_with_options(Input::str(&payload_cr), caps, &opts)
            .and_then(|ev| ev.try_into_owned())
            .map(Evaluation::into_outcome)
    });

    let payload_zwsp = "a\u{200B}".repeat(300);
    sweep(
        "zwsp refusal",
        || {
            profile
                .evaluate_with_options(payload_zwsp.as_str(), caps, &opts)
                .map(Evaluation::into_outcome)
        },
        |outcome| matches!(outcome, Outcome::Refuse(_)),
    );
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
    let zero_storage = Options::for_max_input(64_000).with_storage_bytes(0);

    let (ev_zero, stats_zero) = run_with_probe(None, || {
        reject_nfc
            .evaluate_with_options(marks.as_str(), zero_storage, &opts)
            .map(Evaluation::into_outcome)
    });
    assert_eq!(ev_zero, Err(STORAGE_CAPACITY(0)));
    assert_eq!(stats_zero.peak_requested, 0);

    let repair_nfc = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let repair_marks = format!("a{}", "\u{0301}".repeat(4_000));
    let capped = zero_storage.with_storage_bytes(16_384);
    let (ev_cap, stats_cap) = run_with_probe(None, || {
        repair_nfc
            .evaluate_with_options(repair_marks.as_str(), capped, &opts)
            .map(Evaluation::into_outcome)
    });
    assert_eq!(ev_cap, Err(STORAGE_CAPACITY(16_384)));
    assert!(
        u64::try_from(stats_cap.peak_requested).unwrap() <= capped.storage_bytes(),
        "NFC repair spilled past storage cap: {} > {}",
        stats_cap.peak_requested,
        capped.storage_bytes()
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
        let caps = Options::for_max_input(1024);
        let ev = profile
            .evaluate_with_options(Input::str(input_str), caps, &opts)
            .unwrap();
        let acc = ev.accepted().unwrap();
        assert_eq!(acc.as_str(), expected_out, "{label}");
        assert_eq!(acc.ledger().len(), 1, "{label}");
        assert_eq!(
            acc.ledger().records().first().unwrap().replacement(),
            expected_out,
            "{label}"
        );

        assert_tracked_within_cap(label, caps, |caps| {
            profile
                .evaluate_with_options(Input::str(input_str), caps, &opts)
                .and_then(|ev| ev.try_into_owned())
                .map(Evaluation::into_outcome)
        });

        sweep(
            label,
            || {
                profile
                    .evaluate_with_options(Input::str(input_str), caps, &opts)
                    .map(Evaluation::into_outcome)
            },
            |outcome| matches!(outcome, Outcome::Pass(acc) if acc.as_str() == expected_out),
        );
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
