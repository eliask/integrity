#![allow(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;
use std::sync::Mutex;

use text_policy_ffi::{
    TP_ACTION_REJECT, TP_ACTION_REPAIR, TP_ENCODING_UTF8, TP_INSPECTION_COMPLETE,
    TP_INSPECTION_INVALID_ENCODING, TP_OUTCOME_PASS, TP_OUTCOME_REFUSE,
    TP_STATUS_ALLOCATION_FAILED, TP_STATUS_BUFFER_TOO_SMALL, TP_STATUS_OK, TP_UNIT_BYTES,
    TP_UNIT_GRAPHEMES, TpAdmission, TpInspection, TpPolicy, TpPolicyBuilder, TpStatus,
    tp_admission_free, tp_admission_json, tp_admission_outcome, tp_admit_bytes, tp_diagnostic_t,
    tp_editions_json, tp_inspect_bytes, tp_inspection_free, tp_inspection_json,
    tp_inspection_outcome, tp_inspection_request_t, tp_options_for_max_input, tp_options_t,
    tp_policy_builder_action, tp_policy_builder_build, tp_policy_builder_free,
    tp_policy_builder_limit, tp_policy_builder_new, tp_policy_builder_preset,
    tp_policy_builder_repertoire_any, tp_policy_builder_repertoire_pack, tp_policy_error_t,
    tp_policy_free, tp_policy_parse, tp_policy_settings_json, tp_policy_string,
};

#[derive(Clone, Copy, Default)]
struct ProbeState {
    active: bool,
    alloc_calls: usize,
    fail_on_call: Option<usize>,
}

impl ProbeState {
    const fn new() -> Self {
        Self {
            active: false,
            alloc_calls: 0,
            fail_on_call: None,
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

fn should_fail_alloc() -> bool {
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
        if should_fail_alloc() {
            ptr::null_mut()
        } else {
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if should_fail_alloc() {
            ptr::null_mut()
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn realloc(&self, ptr_in: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if should_fail_alloc() {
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

/// Run `f` with the `fail_on_call`th allocation failing, if any: its value and how many
/// allocations it asked for.
fn with_oom_probe<T>(fail_on_call: Option<usize>, f: impl FnOnce() -> T) -> (T, usize) {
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
    (value, state.alloc_calls)
}

/// Build `prose` over Greek and Latin with emoji rejected and at most 80 graphemes.
fn build_policy() -> (TpStatus, *mut TpPolicy) {
    let edition = "u18.0r1";
    let mut builder: *mut TpPolicyBuilder = ptr::null_mut();
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: Every ID outlives its call; the builder is live from `new` until it is freed.
    unsafe {
        let status = tp_policy_builder_new(edition.as_ptr(), edition.len(), &raw mut builder);
        if status != TP_STATUS_OK {
            assert!(builder.is_null());
            return (status, policy);
        }
        // A setter checks its setting by building a policy of it alone, so it can run out of
        // memory too, and then reports it and changes nothing.
        let statuses = [
            tp_policy_builder_preset(builder, b"prose@1".as_ptr(), b"prose@1".len()),
            tp_policy_builder_repertoire_pack(
                builder,
                b"latin-text@1".as_ptr(),
                b"latin-text@1".len(),
            ),
            tp_policy_builder_repertoire_pack(
                builder,
                b"greek-text@1".as_ptr(),
                b"greek-text@1".len(),
            ),
            tp_policy_builder_action(
                builder,
                b"emoji@1".as_ptr(),
                b"emoji@1".len(),
                TP_ACTION_REJECT,
            ),
            tp_policy_builder_limit(builder, TP_UNIT_GRAPHEMES, 0, 0, 1, 80),
        ];
        if let Some(&status) = statuses.iter().find(|&&status| status != TP_STATUS_OK) {
            assert_eq!(status, TP_STATUS_ALLOCATION_FAILED);
            tp_policy_builder_free(builder);
            return (status, policy);
        }
        let status = tp_policy_builder_build(builder, &raw mut policy);
        tp_policy_builder_free(builder);
        (status, policy)
    }
}

fn parse_policy(text: &[u8]) -> (TpStatus, *mut TpPolicy) {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut error = tp_policy_error_t::default();
    let mut words = [0u8; 64];
    let mut diagnostic = tp_diagnostic_t {
        buf: words.as_mut_ptr(),
        cap: words.len(),
        ..tp_diagnostic_t::default()
    };
    // SAFETY: Valid input bytes and stack output slots.
    let status = unsafe {
        tp_policy_parse(
            text.as_ptr(),
            text.len(),
            &raw mut policy,
            &raw mut error,
            &raw mut diagnostic,
        )
    };
    (status, policy)
}

/// Each allocation `make` asks for, failing in turn, gives `TP_STATUS_ALLOCATION_FAILED` and no
/// handle, or the handle `make` gives with no failure; some failure is reported.
fn assert_oom_fails_cleanly<T>(
    make: impl Fn() -> (TpStatus, *mut T),
    check: impl Fn(*mut T),
    free: unsafe extern "C" fn(*mut T),
) {
    let ((status, handle), total_allocs) = with_oom_probe(None, &make);
    assert_eq!(status, TP_STATUS_OK);
    check(handle);
    // SAFETY: A handle `make` gave, freed once.
    unsafe { free(handle) };
    assert!(total_allocs > 0);
    let mut failed = 0usize;
    for nth in 0..total_allocs {
        let ((status, handle), _) = with_oom_probe(Some(nth), &make);
        match status {
            TP_STATUS_OK => check(handle),
            TP_STATUS_ALLOCATION_FAILED => {
                assert!(handle.is_null());
                failed += 1;
            }
            other => panic!("allocation #{nth} failing returned status {other}"),
        }
        // SAFETY: Null or a handle `make` gave, freed once.
        unsafe { free(handle) };
    }
    assert!(failed > 0);
}

#[test]
fn ffi_policy_builder_oom_returns_allocation_failed_without_aborting() {
    assert_oom_fails_cleanly(
        build_policy,
        |policy| assert!(!policy.is_null()),
        tp_policy_free,
    );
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
    assert_oom_fails_cleanly(
        || parse_policy(&text),
        |policy| assert!(!policy.is_null()),
        tp_policy_free,
    );
}

const EDITION: &str = "u18.0r1";

/// A policy over any character from `preset` with `rule` set to `action` and, if given, at most
/// `max_bytes` bytes.
fn policy_with(preset: &str, rule: &str, action: u32, max_bytes: Option<u64>) -> *mut TpPolicy {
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
        if let Some(max) = max_bytes {
            assert_eq!(
                tp_policy_builder_limit(builder, TP_UNIT_BYTES, 0, 0, 1, max),
                TP_STATUS_OK
            );
        }
        assert_eq!(
            tp_policy_builder_build(builder, &raw mut policy),
            TP_STATUS_OK
        );
        tp_policy_builder_free(builder);
    }
    policy
}

fn options(input: &[u8]) -> tp_options_t {
    let mut options = tp_options_t::default();
    // SAFETY: `options` is a valid stack slot.
    let status = unsafe { tp_options_for_max_input(input.len() as u64, &raw mut options) };
    assert_eq!(status, TP_STATUS_OK);
    options
}

/// Admit `input` under `policy`, keeping the refused text of a refusal.
fn admit(policy: *const TpPolicy, input: &[u8]) -> (TpStatus, *mut TpAdmission) {
    let options = options(input);
    let mut admission: *mut TpAdmission = ptr::null_mut();
    // SAFETY: `input` and `options` outlive the call and `admission` is a valid stack slot.
    let status = unsafe {
        tp_admit_bytes(
            policy,
            TP_ENCODING_UTF8,
            input.as_ptr(),
            input.len(),
            &raw const options,
            1,
            &raw mut admission,
        )
    };
    (status, admission)
}

/// Every feature, keeping every occurrence and character.
const EVERYTHING: tp_inspection_request_t = tp_inspection_request_t {
    occurrences: u32::MAX,
    occurrences_per_feature: u32::MAX,
    characters: u32::MAX,
    scalars: u32::MAX,
    every_rule: 1,
    packs: 1,
    skip_plain_whitespace: 0,
    rules: ptr::null(),
    rules_len: 0,
};

fn inspect(input: &[u8]) -> (TpStatus, *mut TpInspection) {
    let options = options(input);
    let mut inspection: *mut TpInspection = ptr::null_mut();
    // SAFETY: `input`, the request and `options` outlive the call.
    let status = unsafe {
        tp_inspect_bytes(
            EDITION.as_ptr(),
            EDITION.len(),
            TP_ENCODING_UTF8,
            input.as_ptr(),
            input.len(),
            &EVERYTHING,
            &raw const options,
            &raw mut inspection,
        )
    };
    (status, inspection)
}

type Writer<'a> = Box<dyn Fn(*mut u8, usize, *mut usize) -> TpStatus + 'a>;

/// Each JSON writer of the library, by name: the editions, a refusal with its diagnostic, a pass
/// with its repairs, an inspection with its detail, and a malformed inspected input.
fn writers(
    policy: *const TpPolicy,
    refused: *const TpAdmission,
    passed: *const TpAdmission,
    inspected: *const TpInspection,
    malformed: *const TpInspection,
) -> Vec<(&'static str, Writer<'static>)> {
    // SAFETY (each closure): the handles are live while the writers are, and the caller passes
    // a buffer valid for `cap` bytes and a writable length slot.
    vec![
        (
            "editions",
            Box::new(|b, c, l| unsafe { tp_editions_json(b, c, l) }),
        ),
        (
            "settings",
            Box::new(move |b, c, l| unsafe { tp_policy_settings_json(policy, b, c, l) }),
        ),
        (
            "refusal",
            Box::new(move |b, c, l| unsafe { tp_admission_json(refused, b, c, l) }),
        ),
        (
            "pass",
            Box::new(move |b, c, l| unsafe { tp_admission_json(passed, b, c, l) }),
        ),
        (
            "inspection",
            Box::new(move |b, c, l| unsafe { tp_inspection_json(inspected, b, c, l) }),
        ),
        (
            "invalid encoding",
            Box::new(move |b, c, l| unsafe { tp_inspection_json(malformed, b, c, l) }),
        ),
    ]
}

/// Every JSON writer measures before it writes: a buffer one byte short, or any shorter, gets
/// `TP_STATUS_BUFFER_TOO_SMALL`, the length it needs and not one byte. No writer allocates, so
/// none can fail for want of memory, and none holds the JSON it writes.
#[test]
fn json_writers_write_nothing_into_a_short_buffer_and_never_allocate() {
    // NBSPs and ZWSPs, repaired: over the byte limit a refusal with a long diagnostic, and without
    // it a pass with 8192 repairs. An eighth of it, inspected, keeps every occurrence and character.
    let input = "a\u{A0}\u{200B}".repeat(4096);
    let limited = policy_with("prose@1", "space-variants@1", TP_ACTION_REPAIR, Some(16));
    let unlimited = policy_with("prose@1", "space-variants@1", TP_ACTION_REPAIR, None);
    let (status, refused) = admit(limited, input.as_bytes());
    assert_eq!(status, TP_STATUS_OK);
    let (status, passed) = admit(unlimited, input.as_bytes());
    assert_eq!(status, TP_STATUS_OK);
    let (status, inspected) = inspect("a\u{A0}\u{200B}".repeat(512).as_bytes());
    assert_eq!(status, TP_STATUS_OK);
    let (status, malformed) = inspect(b"a\xFF");
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: Each handle is live.
    unsafe {
        assert_eq!(tp_admission_outcome(refused), TP_OUTCOME_REFUSE);
        assert_eq!(tp_admission_outcome(passed), TP_OUTCOME_PASS);
        assert_eq!(tp_inspection_outcome(inspected), TP_INSPECTION_COMPLETE);
        assert_eq!(
            tp_inspection_outcome(malformed),
            TP_INSPECTION_INVALID_ENCODING
        );
    }
    for (name, write) in writers(limited, refused, passed, inspected, malformed) {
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
                .step_by(needed / 128)
                .chain([needed - 1])
                .collect()
        };
        for cap in short {
            let mut len = 0usize;
            let (status, calls) =
                with_oom_probe(None, || write(buf.as_mut_ptr(), cap, &raw mut len));
            assert_eq!(status, TP_STATUS_BUFFER_TOO_SMALL, "{name} {cap}");
            assert_eq!((len, calls), (needed, 0), "{name} {cap}");
            assert!(
                buf.iter().all(|&b| b == 0xA5),
                "{name} wrote into {cap} bytes"
            );
        }
        let mut len = 0usize;
        let (status, calls) =
            with_oom_probe(None, || write(buf.as_mut_ptr(), needed, &raw mut len));
        assert_eq!((status, len), (TP_STATUS_OK, needed), "{name}");
        assert_eq!(calls, 0, "{name} allocated");
        assert_eq!(buf.get(needed), Some(&0xA5), "{name} wrote past its length");
        assert!(
            std::str::from_utf8(buf.get(..needed).unwrap()).is_ok(),
            "{name}"
        );
        eprintln!("{name}: {needed} bytes");
    }
    // SAFETY: Each handle is freed once.
    unsafe {
        tp_admission_free(refused);
        tp_admission_free(passed);
        tp_inspection_free(inspected);
        tp_inspection_free(malformed);
        tp_policy_free(limited);
        tp_policy_free(unlimited);
    }
}

/// Admission and inspection survive every allocation failing in turn: each call returns
/// `TP_STATUS_ALLOCATION_FAILED` and no handle, or its whole result.
#[test]
fn admission_and_inspection_survive_each_allocation_failing() {
    let input = "Cafe\u{301} a\u{A0}b \u{200B}x\r\n".repeat(4);
    for (action, outcome) in [
        (TP_ACTION_REPAIR, TP_OUTCOME_PASS),
        (TP_ACTION_REJECT, TP_OUTCOME_REFUSE),
    ] {
        let policy = policy_with("prose@1", "space-variants@1", action, Some(4096));
        assert_oom_fails_cleanly(
            || admit(policy, input.as_bytes()),
            // SAFETY: A live handle the call made.
            |admission| assert_eq!(unsafe { tp_admission_outcome(admission) }, outcome),
            tp_admission_free,
        );
        // SAFETY: Freed once.
        unsafe { tp_policy_free(policy) };
    }
    assert_oom_fails_cleanly(
        || inspect(input.as_bytes()),
        // SAFETY: A live handle the call made.
        |inspection| {
            assert_eq!(
                unsafe { tp_inspection_outcome(inspection) },
                TP_INSPECTION_COMPLETE
            );
        },
        tp_inspection_free,
    );
}
