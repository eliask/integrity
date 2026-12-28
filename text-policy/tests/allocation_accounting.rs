#![allow(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Mutex;

use text_policy::inspection::{DetailRequest, InspectionOutcome, InspectionRequest, inspect};
use text_policy::{
    Action, Admission, Attribution, BuildError, CheckPoint, Direction, Edition, Input, LimitBounds,
    Location, OperationError, Options, PackId, PackSet, Policy, PolicyBuilder, PolicyStringError,
    PolicyStringErrorKind, PresetId, Reason, Repertoire, Resource, RuleId, Unit, Violation,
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

    // Without and with the refused text kept as a diagnostic.
    let caps = Options::for_max_input(256);
    let both = [caps, caps.with_diagnostic(true)];

    // 1a. Passes with repairs, every allocation of admission failing in turn.
    for caps in both {
        sweep(
            "cr",
            || cr_profile.admit(Input::str("a\rb"), &caps),
            |admission| matches!(admission, Admission::Pass(acc) if acc.as_str() == "a\nb"),
        );
        let varied = "\u{FEFF}Cafe\u{301} a\u{A0}b  \u{200B}x \r\ny\u{2011}z";
        sweep(
            "prose",
            || prose.admit(Input::str(varied), &caps),
            |admission| matches!(admission, Admission::Pass(_)),
        );
    }

    // 1b. Refusals: a rule refusal after repairs, a limit refusal after repairs, and a field
    // refusal with several violations.
    for (profile, input) in [
        (&refuse_profile, "a\u{200B}b\x01"),
        (&limit_refuse_profile, "a\u{200B}b\u{200B}c"),
        (&prose, "a\u{A0}b\u{202E}c\r\n"),
    ] {
        for caps in both {
            sweep(
                input,
                || profile.admit(Input::str(input), &caps),
                |admission| match admission {
                    Admission::Refuse(refused) => {
                        refused.diagnostic().is_some() == caps.diagnostic()
                    }
                    Admission::Pass(_) => false,
                },
            );
        }
    }

    // 1c. An input over its cap is not admitted, with no heap allocation at all.
    for caps in both {
        let (result, stats) = run_with_probe(Some(0), || {
            cr_profile.admit(Input::str("a\rb"), &caps.with_input_bytes(0))
        });
        assert_eq!(stats.alloc_calls, 0);
        assert_eq!(stats.total_requested, 0);
        assert_eq!(
            result,
            Err(OperationError::InputTooLarge {
                limit: 0,
                size: Some(3)
            })
        );
    }
}

/// Inspection gives the allocation error, never a panic or a partial result, whichever
/// allocation fails: its counts, scripts, occurrences, characters and the characters listed
/// under each script value.
#[test]
fn probe_1d_inspection_survives_each_allocation_failing() {
    let caps = Options::for_max_input(256);
    let text = "\u{0E20}\u{0E32}\u{0E29}\u{0E32} \u{0645}\u{0631}\u{060C} e\u{301}\u{200B}\r\n";
    let units: Vec<u16> = text.encode_utf16().collect();
    for input in [Input::str(text), Input::utf16_units(&units)] {
        let request = InspectionRequest::new(Edition::U18_0_2026).unwrap().detail(
            DetailRequest::NONE
                .occurrences(usize::MAX, 16)
                .characters(64)
                .skip_plain_whitespace(false)
                .scalars(64),
        );
        sweep(
            "inspect",
            || inspect(input, &request, &caps),
            |outcome| {
                matches!(outcome, InspectionOutcome::Complete(i)
                    if i.scripts().len() == 5
                        && i.scalars().is_some_and(|table| !table.is_truncated())
                        && !i.occurrences().is_truncated()
                        && !i.characters().items().is_empty())
            },
        );
    }
}

#[test]
fn probe_2_unchanged_utf16_decode_charges_output_bytes_once() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();

    // Unchanged UTF-16 decoded into owned UTF-8 is charged output bytes once: three output
    // bytes hold "abc", two do not.
    let caps = Options::for_max_input(64).with_storage_bytes(4096);
    let utf16 = [0x0061u16, 0x0062, 0x0063];
    let Admission::Pass(accepted) = profile
        .admit(Input::utf16_units(&utf16), &caps.with_output_bytes(3))
        .unwrap()
    else {
        panic!("expected Pass");
    };
    assert_eq!(accepted.as_str(), "abc");
    assert_eq!(
        profile
            .admit(Input::utf16_units(&utf16), &caps.with_output_bytes(2))
            .err(),
        Some(OperationError::Capacity {
            resource: Resource::Output,
            limit: 2
        })
    );
}

/// Decoding UTF-16 charges its buffers against the storage cap before allocating them, in
/// admission and inspection alike.
#[test]
fn probe_4_utf16_decoding_enforces_working_storage_without_allocating() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let request = InspectionRequest::new(Edition::U18_0_2026).unwrap();
    let text = "a\u{20AC}\u{1F600}";
    let utf16le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16native: Vec<u16> = text.encode_utf16().collect();

    let zero_storage = Options::for_max_input(64).with_storage_bytes(0);
    // Room for the 64-byte string buffer but not the run buffer of the ingress map, which
    // fails closed before allocating.
    let partial_storage = zero_storage.with_storage_bytes(64);

    for input in [
        Input::utf16_le_bytes(&utf16le),
        Input::utf16_units(&utf16native),
    ] {
        let (admitted, stats) = run_with_probe(None, || profile.admit(input, &zero_storage));
        assert_eq!(admitted, Err(STORAGE_CAPACITY(0)));
        assert_eq!(stats.alloc_calls, 0);
        assert_eq!(stats.total_requested, 0);
        let (inspected, stats) = run_with_probe(None, || inspect(input, &request, &zero_storage));
        assert_eq!(inspected, Err(STORAGE_CAPACITY(0)));
        assert_eq!(stats.alloc_calls, 0);
        assert_eq!(stats.total_requested, 0);

        let (admitted, stats) = run_with_probe(None, || profile.admit(input, &partial_storage));
        assert_eq!(admitted, Err(STORAGE_CAPACITY(64)));
        assert!(stats.peak_requested <= 64);
        let (inspected, stats) =
            run_with_probe(None, || inspect(input, &request, &partial_storage));
        assert_eq!(inspected, Err(STORAGE_CAPACITY(64)));
        assert!(stats.peak_requested <= 64);
    }
}

/// A pass's counts and a refusal's diagnostic need no storage beyond admission itself, so asking
/// for the diagnostic never turns a result into a capacity error.
#[test]
fn probe_5_the_diagnostic_needs_no_storage_beyond_admission() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    // The same repairs, then a refusal of the line feeds they made.
    let refusing = profile
        .clone()
        .into_builder()
        .action(RuleId::LINE_BREAKS_V1, Action::Reject)
        .build()
        .unwrap();

    let mut payload = "\r".repeat(10_000);
    payload.push_str("e\u{0301}");
    let caps = Options::for_max_input(20_000);

    let needed = needed_storage(caps, |caps| profile.admit(payload.as_str(), &caps).is_ok());
    let Admission::Pass(accepted) = profile
        .admit(payload.as_str(), &caps.with_storage_bytes(needed))
        .unwrap()
    else {
        panic!("expected Pass");
    };
    assert_eq!(accepted.counts().bytes, 10_002);

    let needed = needed_storage(caps, |caps| refusing.admit(payload.as_str(), &caps).is_ok());
    let asked = caps.with_storage_bytes(needed).with_diagnostic(true);
    let Admission::Refuse(refused) = refusing.admit(payload.as_str(), &asked).unwrap() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.count(text_policy::Subject::Rule(RuleId::LINE_BREAKS_V1)),
        10_000
    );
    let diagnostic = refused.diagnostic().unwrap();
    assert_eq!(diagnostic.text().len(), 10_003);
    assert!(diagnostic.text().starts_with('\n'));
}

/// The bytes a refusal keeps for each span of a disjoint location: a source ID and two 64-bit
/// offsets.
const SPAN_BYTES: usize = 24;

/// The most a refusal's witnesses take outside the storage cap. They are detail, bounded by their
/// number instead: the kept violations grow a heap from four entries in doubling steps, each
/// with a sort key of at most 48 bytes, then move to a vector of their own, with the spans of
/// any disjoint location.
fn witness_detail(admission: &Admission<'_>) -> u64 {
    let Admission::Refuse(refused) = admission else {
        return 0;
    };
    let kept = refused.violations().len();
    let violation = size_of::<Violation>();
    let witnesses = size_of_val(refused.violations());
    let spans: usize = refused
        .violations()
        .iter()
        .map(|v| match v.location() {
            Location::Disjoint(spans) => spans.iter().len(),
            _ => 0,
        })
        .sum();
    let heap = kept.next_power_of_two().max(4) * (violation + 48);
    u64::try_from(heap + witnesses + spans * SPAN_BYTES).unwrap()
}

/// Every byte an admission allocates is within its storage cap, apart from a refusal's witnesses:
/// at the smallest cap it completes under, and one byte below, where it stops with the capacity
/// error.
fn assert_tracked_within_cap(
    label: &str,
    caps: Options,
    run: impl Fn(Options) -> Result<Admission<'static>, OperationError>,
) {
    let needed = needed_storage(caps, |caps| run(caps).is_ok());
    let at_cap = caps.with_storage_bytes(needed);
    let (result, stats) = run_with_probe(None, || run(at_cap));
    let detail = witness_detail(result.as_ref().unwrap());
    assert!(
        u64::try_from(stats.peak_requested).unwrap() <= needed + detail,
        "{label}: observed peak requested {} exceeded the {needed}-byte cap it completes under \
         and {detail} bytes of witnesses",
        stats.peak_requested
    );
    let tight = caps.with_storage_bytes(needed - 1);
    let (result, stats) = run_with_probe(None, || run(tight));
    assert_eq!(result.err(), Some(STORAGE_CAPACITY(needed - 1)), "{label}");
    assert!(
        u64::try_from(stats.peak_requested).unwrap() < needed + detail,
        "{label}: tight peak requested {} exceeded {} and {detail} bytes of witnesses",
        stats.peak_requested,
        needed - 1
    );
}

#[test]
fn probe_6_limit_refusal_after_repairs_stays_within_mandatory_storage() {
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

    let caps = Options::for_max_input(128);

    // Removing the ten ZWSPs leaves eleven bytes over a maximum of none.
    let Admission::Refuse(refused) = profile.admit(Input::str(&payload), &caps).unwrap() else {
        panic!("expected Refuse");
    };
    assert_eq!(refused.at(), CheckPoint::Output);
    let only: Vec<(&Reason, Location<'_>)> = refused
        .violations()
        .iter()
        .map(|v| (v.reason(), v.location()))
        .collect();
    assert_eq!(
        only,
        [(
            &Reason::Limit {
                unit: Unit::Bytes,
                direction: Direction::Max,
                bound: 0,
                actual: 11,
            },
            Location::WholeField
        )]
    );

    assert_tracked_within_cap("limit refusal", caps, |caps| {
        profile
            .admit(Input::str(&payload), &caps)
            .and_then(Admission::try_into_owned)
    });
}

#[test]
fn probe_7_policy_compilation_oom_sweep() {
    let build = || {
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)))
            .build()
    };
    let (built, build_stats) = run_with_probe(None, build);
    let pinned = built.unwrap().as_str().to_owned();
    assert!(build_stats.alloc_calls > 0);
    // Warmed cache-hit sweep: every allocation failure returns AllocationFailed.
    let (hit_ok, hit_stats) = run_with_probe(None, build);
    assert!(hit_ok.is_ok());
    assert!(hit_stats.alloc_calls > 0);
    for nth in 0..hit_stats.alloc_calls {
        let (res, _) = run_with_probe(Some(nth), build);
        assert!(
            matches!(res, Err(BuildError::AllocationFailed)),
            "warmed build fail#{nth} returned unexpected result: {res:?}"
        );
    }
    // Distinct cache-miss sweep: caching is optional on OOM, so each allocation failure returns
    // either Ok (when only the cache copy failed) or Err(BuildError::AllocationFailed), never aborting.
    let build_miss = || {
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::LABEL_V1)
            .repertoire(Repertoire::packs(PackSet::single(PackId::GREEK_TEXT_V1)))
            .action(RuleId::EMOJI_V1, Action::Reject)
            .build()
    };
    let (miss_ok, miss_stats) = run_with_probe(None, build_miss);
    assert!(miss_ok.is_ok());
    let mut miss_ooms = 0usize;
    for nth in 0..miss_stats.alloc_calls {
        let (res, _) = run_with_probe(Some(nth), build_miss);
        match res {
            Ok(_) => {}
            Err(BuildError::AllocationFailed) => miss_ooms += 1,
            Err(other) => panic!("miss build fail#{nth} returned unexpected result: {other:?}"),
        }
    }
    assert!(miss_ooms > 0);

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
        Policy::parse_or_expand("prose@1:latin-text@1:bytes=..128", Edition::U18_0_2026)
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
    let caps = Options::for_max_input(4096);

    assert_tracked_within_cap("CR refusal", caps, |caps| {
        profile
            .admit(Input::str(&payload_cr), &caps)
            .and_then(Admission::try_into_owned)
    });

    let payload_zwsp = "a\u{200B}".repeat(300);
    sweep(
        "zwsp refusal",
        || profile.admit(payload_zwsp.as_str(), &caps),
        |admission| matches!(admission, Admission::Refuse(_)),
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
    let zero_storage = Options::for_max_input(64_000).with_storage_bytes(0);

    let (ev_zero, stats_zero) =
        run_with_probe(None, || reject_nfc.admit(marks.as_str(), &zero_storage));
    assert_eq!(ev_zero, Err(STORAGE_CAPACITY(0)));
    assert_eq!(stats_zero.peak_requested, 0);

    let repair_nfc = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let repair_marks = format!("a{}", "\u{0301}".repeat(4_000));
    let capped = zero_storage.with_storage_bytes(16_384);
    let (ev_cap, stats_cap) =
        run_with_probe(None, || repair_nfc.admit(repair_marks.as_str(), &capped));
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

    // 1. Coalesced replacements of 22 NFC bytes and of 70 newlines, kept in their pass's text.
    let nfc_22_in = "e\u{0301}".repeat(11);
    let nfc_22_out = "\u{00E9}".repeat(11);
    assert_eq!(nfc_22_out.len(), 22);
    let cr_70_in = "\r".repeat(70);
    let cr_70_out = "\n".repeat(70);

    for (label, profile, input_str, expected_out) in [
        (
            "nfc_coalesced",
            &nfc_profile,
            nfc_22_in.as_str(),
            nfc_22_out.as_str(),
        ),
        (
            "cr_coalesced",
            &cr_profile,
            cr_70_in.as_str(),
            cr_70_out.as_str(),
        ),
    ] {
        let caps = Options::for_max_input(1024);
        let Admission::Pass(acc) = profile.admit(Input::str(input_str), &caps).unwrap() else {
            panic!("{label}: expected Pass");
        };
        assert_eq!(acc.as_str(), expected_out, "{label}");
        assert_eq!(acc.repairs().len(), 1, "{label}");
        assert_eq!(
            acc.repairs().get(0).unwrap().replacement(),
            expected_out,
            "{label}"
        );

        assert_tracked_within_cap(label, caps, |caps| {
            profile
                .admit(Input::str(input_str), &caps)
                .and_then(Admission::try_into_owned)
        });

        sweep(
            label,
            || profile.admit(Input::str(input_str), &caps),
            |admission| matches!(admission, Admission::Pass(acc) if acc.as_str() == expected_out),
        );
    }
}

/// What an admission result reports holding on the heap is exactly what stays allocated once
/// the call returns: the accepted text and ledger of a pass, the violations, disjoint spans
/// and diagnostic of a refusal.
#[cfg(feature = "unstable-retained-heap")]
#[test]
fn retained_heap_bytes_are_what_a_result_keeps_allocated() {
    let caps = Options::for_max_input(1 << 16).with_diagnostic(true);
    let label = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let crs = "a\r\nb\r".repeat(200);
    let refused = "x\u{202E}y\u{0007}\u{200B}".repeat(50);
    let (mut repaired, mut unchanged, mut refusals) = (false, false, false);
    for text in [
        "plain",
        "  padded\u{00A0}name\u{00AD}  ",
        crs.as_str(),
        refused.as_str(),
    ] {
        let (admission, stats) = run_with_probe(None, || label.admit(Input::str(text), &caps));
        let admission = admission.unwrap();
        match &admission {
            Admission::Pass(accepted) if accepted.repairs().is_empty() => unchanged = true,
            Admission::Pass(_) => repaired = true,
            Admission::Refuse(_) => refusals = true,
        }
        assert_eq!(
            admission.retained_heap_bytes(),
            stats.live_requested,
            "{text:?}"
        );
    }
    assert!(
        repaired && unchanged && refusals,
        "a repaired pass, an unchanged pass and a refusal"
    );
}

/// Reading a repair's source allocates nothing, a disjoint source included: its ranges are
/// borrowed from the ledger.
#[test]
fn reading_repair_sources_allocates_nothing() {
    let label = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap();
    // Outer whitespace deletes the leading LF, space and tab: the CR and the space and tab on
    // either side of the deleted ZWSP, two ranges of the original.
    let text = "\r\u{200B} \ta\u{00A0}";
    let Admission::Pass(accepted) = label.admit(text, &Options::for_max_input(64)).unwrap() else {
        panic!("{text:?} is accepted");
    };
    let ((disjoint, units), stats) = run_with_probe(None, || {
        let (mut disjoint, mut units) = (0usize, 0usize);
        let repairs = accepted.repairs();
        for index in 0..repairs.len() {
            let by_index = repairs.get(index).unwrap().source();
            for repair in repairs.iter().skip(index).take(1) {
                assert_eq!(repair.source(), by_index);
            }
            match by_index {
                Attribution::Exact(range) | Attribution::Covering(range) => units += range.len(),
                Attribution::Disjoint(spans) => {
                    disjoint += 1;
                    assert!(spans.iter().eq([0..1, 4..6]), "{spans:?}");
                    assert!(spans.iter().rev().eq([4..6, 0..1]), "{spans:?}");
                    assert_eq!(spans.covering(), 0..6);
                    assert_eq!(spans.iter().len(), 2);
                    units += spans.into_iter().map(|range| range.len()).sum::<usize>();
                }
            }
        }
        (disjoint, units)
    });
    assert_eq!(disjoint, 1, "{:?}", accepted.repairs());
    assert!(units > 0);
    assert_eq!(
        (stats.alloc_calls, stats.total_requested),
        (0, 0),
        "{:?}",
        accepted.repairs()
    );
}

/// `MeasureStream` performs zero heap allocations on valid UTF-8 across chunk splits.
#[test]
fn measure_stream_allocates_nothing_on_valid_utf8() {
    use text_policy::stream::{MeasureStream, StreamEncoding};

    let ascii = "Hello, world! This is clean ASCII text.\n".repeat(64);
    let c_tabs = "int main(void) {\n\treturn 0;\n}\n".repeat(64);
    let unicode = "caf\u{00E9} \u{0915}\u{094D}\u{0937} \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{0600}abc\n".repeat(32);

    for (label, text) in [("ascii", ascii), ("c_tabs", c_tabs), ("unicode", unicode)] {
        let bytes = text.as_bytes();
        for split in [0usize, 1, 7, 65_536] {
            let (measured, stats) = run_with_probe(None, || {
                let mut stream = MeasureStream::new(
                    Edition::U18_0_2026,
                    StreamEncoding::Utf8,
                    text_policy::BomMode::Text,
                );
                if split == 0 {
                    stream.feed(bytes).unwrap();
                } else {
                    for chunk in bytes.chunks(split) {
                        stream.feed(chunk).unwrap();
                    }
                }
                stream.finish().unwrap()
            });
            assert_eq!(measured.bytes, bytes.len() as u64, "{label} split={split}");
            assert_eq!(
                (stats.alloc_calls, stats.total_requested),
                (0, 0),
                "{label} split={split}: allocated on valid UTF-8"
            );
        }
    }
}
