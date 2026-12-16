#![allow(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;
use std::sync::Mutex;

use text_policy_ffi::{
    TP_STATUS_ALLOCATION_FAILED, TP_STATUS_OK, TpPolicy, TpStatus, tp_policy_compile,
    tp_policy_compile_string, tp_policy_free,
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

type Compile = unsafe extern "C" fn(
    *const u8,
    usize,
    *mut *mut TpPolicy,
    *mut u8,
    usize,
    *mut usize,
) -> TpStatus;

fn assert_oom_fails_cleanly(compile: Compile, input: &[u8]) {
    let run = || {
        let mut policy: *mut TpPolicy = ptr::null_mut();
        // SAFETY: Valid input bytes and stack output slot.
        let status = unsafe {
            compile(
                input.as_ptr(),
                input.len(),
                &raw mut policy,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        };
        (status, policy)
    };
    let ((status, policy_ptr), total_allocs) = with_oom_probe(None, run);
    assert_eq!(status, TP_STATUS_OK);
    assert!(!policy_ptr.is_null());
    // SAFETY: Valid handle allocated above.
    unsafe { tp_policy_free(policy_ptr) };

    assert!(total_allocs > 0);
    let mut oom_count = 0usize;
    for nth in 0..total_allocs {
        let ((oom_status, oom_ptr), _) = with_oom_probe(Some(nth), run);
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
            other => panic!("compile fail#{nth} returned unexpected status {other}"),
        }
    }
    assert!(oom_count > 0);
}

#[test]
fn ffi_policy_compile_oom_returns_allocation_failed_without_aborting() {
    assert_oom_fails_cleanly(
        tp_policy_compile,
        br#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
    );
}

#[test]
fn ffi_policy_compile_string_oom_returns_allocation_failed_without_aborting() {
    assert_oom_fails_cleanly(
        tp_policy_compile_string,
        b"custom+prose@1:greek-limited@1+latin@1:emoji@1=reject,graphemes=..80,paste-debris@1=off",
    );
}
