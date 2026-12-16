#![allow(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;
use std::sync::Mutex;

use text_policy_ffi::{
    TP_ACTION_REJECT, TP_STATUS_ALLOCATION_FAILED, TP_STATUS_OK, TP_UNIT_GRAPHEMES, TpPolicy,
    TpPolicyBuilder, TpStatus, tp_policy_builder_action, tp_policy_builder_build,
    tp_policy_builder_free, tp_policy_builder_limit, tp_policy_builder_new,
    tp_policy_builder_preset, tp_policy_builder_repertoire_pack, tp_policy_free, tp_policy_parse,
    tp_policy_string,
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

fn with_oom_probe<T>(fail_on_call: Option<usize>, f: impl FnOnce() -> T) -> (T, usize) {
    let _guard = PROBE_LOCK.lock().unwrap();
    PROBE.with(|cell| {
        cell.set(ProbeState {
            active: true,
            alloc_calls: 0,
            fail_on_call,
        })
    });
    let value = f();
    let allocs = PROBE.with(|cell| {
        let end = cell.get();
        cell.set(ProbeState::default());
        end.alloc_calls
    });
    (value, allocs)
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
