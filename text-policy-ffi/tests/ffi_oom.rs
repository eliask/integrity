#![allow(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;
use std::sync::Mutex;

use text_policy_ffi::{
    TP_ACTION_REJECT, TP_ACTION_REPAIR, TP_ENCODING_UTF8, TP_OUTCOME_PASS, TP_OUTCOME_REFUSE,
    TP_STATUS_ALLOCATION_FAILED, TP_STATUS_BUFFER_TOO_SMALL, TP_STATUS_OK, TP_UNIT_BYTES,
    TP_UNIT_GRAPHEMES, TpEvaluation, TpPolicy, TpPolicyBuilder, TpStatus, tp_editions_json,
    tp_evaluate_bytes, tp_evaluation_free, tp_evaluation_ledger_json, tp_evaluation_outcome,
    tp_evaluation_refusal_json, tp_evaluation_report_json, tp_options_for_max_input, tp_options_t,
    tp_policy_builder_action, tp_policy_builder_build, tp_policy_builder_free,
    tp_policy_builder_limit, tp_policy_builder_new, tp_policy_builder_preset,
    tp_policy_builder_repertoire_any, tp_policy_builder_repertoire_pack, tp_policy_free,
    tp_policy_parse, tp_policy_string, tp_report_options_t, tp_scripts_bytes,
};

#[derive(Clone, Copy, Default)]
struct ProbeState {
    active: bool,
    alloc_calls: usize,
    fail_on_call: Option<usize>,
    /// The largest allocation or reallocation asked for, in bytes.
    largest: usize,
}

impl ProbeState {
    const fn new() -> Self {
        Self {
            active: false,
            alloc_calls: 0,
            fail_on_call: None,
            largest: 0,
        }
    }
}

thread_local! {
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
    static PROBE: Cell<ProbeState> = const { Cell::new(ProbeState::new()) };
}

struct FailingAllocator;

#[global_allocator]
static ALLOCATOR: FailingAllocator = FailingAllocator;

fn should_fail_alloc(size: usize) -> bool {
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
        return false;
    }
    let fail = PROBE
        .try_with(|cell| {
            let mut state = cell.get();
            if !state.active {
                return false;
            }
            let idx = state.alloc_calls;
            state.alloc_calls += 1;
            state.largest = state.largest.max(size);
            let hit = state.fail_on_call == Some(idx);
            cell.set(state);
            hit
        })
        .unwrap_or(false);
    let _ = IN_HOOK.try_with(|in_hook| in_hook.set(false));
    fail
}

unsafe impl GlobalAlloc for FailingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if should_fail_alloc(layout.size()) {
            ptr::null_mut()
        } else {
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if should_fail_alloc(layout.size()) {
            ptr::null_mut()
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn realloc(&self, ptr_in: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if should_fail_alloc(new_size) {
            ptr::null_mut()
        } else {
            unsafe { System.realloc(ptr_in, layout, new_size) }
        }
    }

    unsafe fn dealloc(&self, ptr_in: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr_in, layout) }
    }
}

static PROBE_LOCK: Mutex<()> = Mutex::new(());

fn with_oom_probe<T>(fail_on_call: Option<usize>, f: impl FnOnce() -> T) -> (T, usize) {
    let (value, state) = probe(fail_on_call, f);
    (value, state.alloc_calls)
}

fn probe<T>(fail_on_call: Option<usize>, f: impl FnOnce() -> T) -> (T, ProbeState) {
    let _guard = PROBE_LOCK.lock().unwrap();
    PROBE.with(|cell| {
        cell.set(ProbeState {
            active: true,
            fail_on_call,
            ..ProbeState::new()
        })
    });
    let value = f();
    let state = PROBE.with(|cell| cell.replace(ProbeState::default()));
    (value, state)
}

/// Build `prose@1` over Greek and Latin with emoji rejected and at most 80 graphemes.
fn build_policy() -> (TpStatus, *mut TpPolicy) {
    let edition = "u18.0.0-e18.0-cldr49-r1";
    let mut builder: *mut TpPolicyBuilder = ptr::null_mut();
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: Every ID outlives its call; the builder is live from `new` until it is freed.
    unsafe {
        let status = tp_policy_builder_new(edition.as_ptr(), edition.len(), &raw mut builder);
        if status != TP_STATUS_OK {
            assert!(builder.is_null());
            return (status, policy);
        }
        assert_eq!(
            tp_policy_builder_preset(builder, b"prose@1".as_ptr(), 7),
            TP_STATUS_OK
        );
        for pack in ["latin@1", "greek-limited@1"] {
            assert_eq!(
                tp_policy_builder_repertoire_pack(builder, pack.as_ptr(), pack.len()),
                TP_STATUS_OK
            );
        }
        assert_eq!(
            tp_policy_builder_action(builder, b"emoji@1".as_ptr(), 7, TP_ACTION_REJECT),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_limit(builder, TP_UNIT_GRAPHEMES, 0, 0, 1, 80),
            TP_STATUS_OK
        );
        let status = tp_policy_builder_build(
            builder,
            &raw mut policy,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
        );
        tp_policy_builder_free(builder);
        (status, policy)
    }
}

fn parse_policy(text: &[u8]) -> (TpStatus, *mut TpPolicy) {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: Valid input bytes and stack output slot.
    let status = unsafe {
        tp_policy_parse(
            text.as_ptr(),
            text.len(),
            &raw mut policy,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
        )
    };
    (status, policy)
}

fn assert_oom_fails_cleanly(run: impl Fn() -> (TpStatus, *mut TpPolicy)) {
    let ((status, policy_ptr), total_allocs) = with_oom_probe(None, &run);
    assert_eq!(status, TP_STATUS_OK);
    assert!(!policy_ptr.is_null());
    // SAFETY: Valid handle allocated above.
    unsafe { tp_policy_free(policy_ptr) };

    assert!(total_allocs > 0);
    let mut oom_count = 0usize;
    for nth in 0..total_allocs {
        let ((oom_status, oom_ptr), _) = with_oom_probe(Some(nth), &run);
        match oom_status {
            TP_STATUS_OK => {
                assert!(!oom_ptr.is_null());
                // SAFETY: Valid handle allocated above.
                unsafe { tp_policy_free(oom_ptr) };
            }
            TP_STATUS_ALLOCATION_FAILED => {
                assert!(oom_ptr.is_null());
                oom_count += 1;
            }
            other => panic!("allocation #{nth} failing returned unexpected status {other}"),
        }
    }
    assert!(oom_count > 0);
}

#[test]
fn ffi_policy_builder_oom_returns_allocation_failed_without_aborting() {
    assert_oom_fails_cleanly(build_policy);
}

#[test]
fn ffi_policy_parse_oom_returns_allocation_failed_without_aborting() {
    let (status, policy) = build_policy();
    assert_eq!(status, TP_STATUS_OK);
    let mut text_ptr: *const u8 = ptr::null();
    let mut text_len = 0usize;
    // SAFETY: `policy` is live until freed below; the borrowed bytes are copied first.
    let text = unsafe {
        assert_eq!(
            tp_policy_string(policy, &raw mut text_ptr, &raw mut text_len),
            TP_STATUS_OK
        );
        let text = std::slice::from_raw_parts(text_ptr, text_len).to_vec();
        tp_policy_free(policy);
        text
    };
    assert_oom_fails_cleanly(|| parse_policy(&text));
}

const EDITION: &str = "u18.0.0-e18.0-cldr49-r1";

/// A policy over any character from `preset` with `rule` set to `action` and at most
/// `max_bytes` bytes.
fn policy_with(preset: &str, rule: &str, action: u32, max_bytes: u64) -> *mut TpPolicy {
    let mut builder: *mut TpPolicyBuilder = ptr::null_mut();
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: Every ID outlives its call; the builder is live from `new` until it is freed.
    unsafe {
        assert_eq!(
            tp_policy_builder_new(EDITION.as_ptr(), EDITION.len(), &raw mut builder),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_preset(builder, preset.as_ptr(), preset.len()),
            TP_STATUS_OK
        );
        assert_eq!(tp_policy_builder_repertoire_any(builder), TP_STATUS_OK);
        assert_eq!(
            tp_policy_builder_action(builder, rule.as_ptr(), rule.len(), action),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_limit(builder, TP_UNIT_BYTES, 0, 0, 1, max_bytes),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_build(
                builder,
                &raw mut policy,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            TP_STATUS_OK
        );
        tp_policy_builder_free(builder);
    }
    policy
}

/// Every report section on, with room for every finding and observation.
static FULL_REPORT: tp_report_options_t = tp_report_options_t {
    counts: 1,
    refused_candidate: 1,
    edit_map: 1,
    _reserved: 0,
    findings: u32::MAX,
    observations: u32::MAX,
};

fn evaluate(policy: *const TpPolicy, input: &[u8]) -> (TpStatus, *mut TpEvaluation) {
    let mut options = tp_options_t::default();
    let mut eval: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: `input` outlives the call and every out slot is a valid stack location.
    let status = unsafe {
        assert_eq!(
            tp_options_for_max_input(input.len() as u64, &raw mut options),
            TP_STATUS_OK
        );
        tp_evaluate_bytes(
            policy,
            TP_ENCODING_UTF8,
            input.as_ptr(),
            input.len(),
            &raw const options,
            &raw const FULL_REPORT,
            &raw mut eval,
        )
    };
    (status, eval)
}

type Writer<'a> = Box<dyn Fn(*mut u8, usize, *mut usize) -> TpStatus + 'a>;

/// Each JSON writer of `eval` and of the whole library, by name.
fn writers<'a>(
    eval: *const TpEvaluation,
    scripts_input: &'a [u8],
) -> Vec<(&'static str, Writer<'a>)> {
    let options = tp_options_t {
        input_bytes: u64::MAX,
        output_bytes: u64::MAX,
        storage_bytes: u64::MAX,
    };
    // SAFETY (each closure): `eval` is live while the writers are, and the caller passes a
    // buffer valid for `cap` bytes and a writable length slot.
    vec![
        (
            "editions",
            Box::new(|b, c, l| unsafe { tp_editions_json(b, c, l) }),
        ),
        (
            "report",
            Box::new(move |b, c, l| unsafe { tp_evaluation_report_json(eval, b, c, l) }),
        ),
        (
            "ledger",
            Box::new(move |b, c, l| unsafe { tp_evaluation_ledger_json(eval, b, c, l) }),
        ),
        (
            "refusal",
            Box::new(move |b, c, l| unsafe { tp_evaluation_refusal_json(eval, b, c, l) }),
        ),
        (
            "scripts",
            Box::new(move |b, c, l| unsafe {
                tp_scripts_bytes(
                    EDITION.as_ptr(),
                    EDITION.len(),
                    TP_ENCODING_UTF8,
                    scripts_input.as_ptr(),
                    scripts_input.len(),
                    &raw const options,
                    b,
                    c,
                    l,
                )
            }),
        ),
    ]
}

/// Every JSON writer measures before it writes: a buffer one byte short, or any shorter, gets
/// `TP_STATUS_BUFFER_TOO_SMALL`, the length it needs and not one byte, and no writer allocates
/// as much as the JSON it writes.
#[test]
fn json_writers_write_nothing_into_a_short_buffer_and_never_hold_their_json() {
    // NBSP repairs and a ZWSP each, over the byte limit: a refusal with a long diagnostic
    // candidate, a long ledger and a long report.
    let input = "a\u{A0}\u{200B}".repeat(4096);
    let policy = policy_with("prose@1", "space-variants@1", TP_ACTION_REPAIR, 16);
    let (status, eval) = evaluate(policy, input.as_bytes());
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: `eval` is live.
    assert_eq!(unsafe { tp_evaluation_outcome(eval) }, TP_OUTCOME_REFUSE);
    for (name, write) in writers(eval, input.as_bytes()) {
        let mut needed = 0usize;
        assert_eq!(
            write(ptr::null_mut(), 0, &raw mut needed),
            TP_STATUS_BUFFER_TOO_SMALL,
            "{name}"
        );
        let mut buf = vec![0xA5u8; needed + 1];
        // Every short capacity for short JSON; a spread of them for long JSON.
        let short: Vec<usize> = if needed <= 4096 {
            (0..needed).collect()
        } else {
            (0..needed)
                .step_by(needed / 512)
                .chain([needed - 1])
                .collect()
        };
        for cap in short {
            let mut len = 0usize;
            assert_eq!(
                write(buf.as_mut_ptr(), cap, &raw mut len),
                TP_STATUS_BUFFER_TOO_SMALL,
                "{name} {cap}"
            );
            assert_eq!(len, needed, "{name} {cap}");
            assert!(
                buf.iter().all(|&b| b == 0xA5),
                "{name} wrote into {cap} bytes"
            );
        }
        let mut len = 0usize;
        let (status, state) = probe(None, || write(buf.as_mut_ptr(), needed, &raw mut len));
        assert_eq!((status, len), (TP_STATUS_OK, needed), "{name}");
        assert_eq!(buf.get(needed), Some(&0xA5), "{name} wrote past its length");
        assert!(
            std::str::from_utf8(buf.get(..needed).unwrap()).is_ok(),
            "{name}"
        );
        if needed > 4096 {
            assert!(
                state.largest < needed / 4,
                "{name} allocated {} bytes for {needed} bytes of JSON",
                state.largest
            );
        }
        eprintln!(
            "{name}: {needed} bytes, largest allocation {}",
            state.largest
        );
    }
    // SAFETY: Each handle is freed once.
    unsafe {
        tp_evaluation_free(eval);
        tp_policy_free(policy);
    }
}

/// Evaluating and writing JSON survive every allocation failing in turn: each call returns
/// `TP_STATUS_ALLOCATION_FAILED` and nothing, or its whole result. The report and refusal
/// writers name scalars through bounded-unicode, whose name lookup allocates infallibly, so
/// they are left out.
#[test]
fn evaluation_and_json_writers_survive_each_allocation_failing() {
    let input = "Cafe\u{301} a\u{A0}b \u{200B}x\r\n".repeat(4);
    for (action, outcome) in [
        (TP_ACTION_REPAIR, TP_OUTCOME_PASS),
        (TP_ACTION_REJECT, TP_OUTCOME_REFUSE),
    ] {
        let policy = policy_with("prose@1", "space-variants@1", action, 4096);
        let ((status, eval), calls) = with_oom_probe(None, || evaluate(policy, input.as_bytes()));
        assert_eq!(status, TP_STATUS_OK);
        // SAFETY: `eval` is live.
        assert_eq!(unsafe { tp_evaluation_outcome(eval) }, outcome);
        let mut failed = 0usize;
        for nth in 0..calls {
            let ((status, failing), _) =
                with_oom_probe(Some(nth), || evaluate(policy, input.as_bytes()));
            match status {
                TP_STATUS_OK => {
                    // SAFETY: Both handles are live.
                    assert_eq!(unsafe { tp_evaluation_outcome(failing) }, outcome);
                }
                TP_STATUS_ALLOCATION_FAILED => {
                    assert!(failing.is_null());
                    failed += 1;
                }
                other => panic!("allocation #{nth} failing returned status {other}"),
            }
            // SAFETY: Null or a handle made above, freed once.
            unsafe { tp_evaluation_free(failing) };
        }
        assert!(failed > 0);

        for (name, write) in writers(eval, input.as_bytes()) {
            if matches!(name, "report" | "refusal") {
                continue;
            }
            let mut needed = 0usize;
            let _ = write(ptr::null_mut(), 0, &raw mut needed);
            let mut whole = vec![0u8; needed];
            let mut len = 0usize;
            let (status, calls) =
                with_oom_probe(None, || write(whole.as_mut_ptr(), needed, &raw mut len));
            if status != TP_STATUS_OK {
                continue;
            }
            for nth in 0..calls {
                let mut buf = vec![0u8; needed];
                let (status, _) =
                    with_oom_probe(Some(nth), || write(buf.as_mut_ptr(), needed, &raw mut len));
                match status {
                    TP_STATUS_OK => assert_eq!(buf, whole, "{name}"),
                    TP_STATUS_ALLOCATION_FAILED => {}
                    other => panic!("{name}: allocation #{nth} failing returned status {other}"),
                }
            }
        }
        // SAFETY: Each handle is freed once.
        unsafe {
            tp_evaluation_free(eval);
            tp_policy_free(policy);
        }
    }
}
