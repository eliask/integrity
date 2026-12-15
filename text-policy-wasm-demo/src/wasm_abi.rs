#![deny(
    unsafe_op_in_unsafe_fn,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::alloc::{Layout, alloc, dealloc};
use std::mem::align_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::slice;

use crate::catalogue::demo_catalogue_json as build_catalogue_json;
use crate::ops::{DemoEngine, EngineReply};

pub const DEMO_ABI_VERSION: u32 = 1;

pub const DEMO_STATUS_OK: u32 = 0;
pub const DEMO_STATUS_INVALID_ARGUMENT: u32 = 1;
pub const DEMO_STATUS_ALLOCATION_FAILED: u32 = 2;
pub const DEMO_STATUS_BUFFER_TOO_SMALL: u32 = 3;
pub const DEMO_STATUS_INTERNAL_ERROR: u32 = 4;

#[repr(align(8))]
struct Align8;

/// Opaque single-owner Protocol 0.1 debugger engine handle.
pub struct DemoEngineHandle {
    engine: DemoEngine,
    last_reply: EngineReply,
    last_error: String,
}

fn try_box<T>(value: T) -> Option<*mut T> {
    let layout = Layout::new::<T>();
    if layout.size() == 0 {
        return Some(Box::into_raw(Box::new(value)));
    }
    // SAFETY: `layout.size() > 0` and returned pointer is checked for null before writing.
    let raw = unsafe { alloc(layout) }.cast::<T>();
    if raw.is_null() {
        drop(value);
        return None;
    }
    // SAFETY: `raw` is non-null, properly aligned for `T`, and valid for `size_of::<T>()` bytes.
    unsafe {
        raw.write(value);
    }
    Some(raw)
}

unsafe fn free_boxed<T>(ptr: *mut T) {
    if ptr.is_null() {
        return;
    }
    let layout = Layout::new::<T>();
    if layout.size() == 0 {
        // SAFETY: `ptr` was created with `Box::into_raw` for this ZST.
        unsafe {
            drop(Box::from_raw(ptr));
        }
        return;
    }
    // SAFETY: `ptr` was allocated by `try_box` with `Layout::new::<T>()` and is uniquely owned.
    unsafe {
        ptr::drop_in_place(ptr);
        dealloc(ptr.cast::<u8>(), layout);
    }
}

unsafe fn slice_from_raw_bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return None;
    }
    // SAFETY: `ptr` is non-null, `len <= isize::MAX`, and caller guarantees `len` valid bytes.
    Some(unsafe { slice::from_raw_parts(ptr, len) })
}

#[unsafe(no_mangle)]
pub extern "C" fn demo_abi_version() -> u32 {
    DEMO_ABI_VERSION
}

/// WebAssembly / FFI 8-byte aligned linear-memory allocator.
#[unsafe(no_mangle)]
pub extern "C" fn demo_alloc(size: usize) -> *mut u8 {
    catch_unwind(AssertUnwindSafe(|| {
        if size == 0 {
            const { assert!(align_of::<Align8>() == 8) };
            return NonNull::<Align8>::dangling().as_ptr().cast::<u8>();
        }
        let Ok(layout) = Layout::from_size_align(size, 8) else {
            return ptr::null_mut();
        };
        // SAFETY: `layout.size() > 0` and alignment is 8.
        unsafe { alloc(layout) }
    }))
    .unwrap_or(ptr::null_mut())
}

/// Free memory previously allocated by `demo_alloc(size)`.
///
/// # Safety
/// `ptr` must be `NULL`, the zero-size sentinel from `demo_alloc(0)`, or a live pointer
/// allocated by `demo_alloc(size)` with the exact same `size`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_dealloc(ptr: *mut u8, size: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ptr.is_null() || size == 0 {
            return;
        }
        if let Ok(layout) = Layout::from_size_align(size, 8) {
            // SAFETY: caller guarantees `ptr` came from `demo_alloc(size)` with 8-byte align.
            unsafe {
                dealloc(ptr, layout);
            }
        }
    }));
}

#[unsafe(no_mangle)]
pub extern "C" fn demo_engine_new() -> *mut DemoEngineHandle {
    catch_unwind(AssertUnwindSafe(|| {
        try_box(DemoEngineHandle {
            engine: DemoEngine::new(),
            last_reply: EngineReply {
                json: String::new(),
                buffers: Vec::new(),
            },
            last_error: String::new(),
        })
        .unwrap_or(ptr::null_mut())
    }))
    .unwrap_or(ptr::null_mut())
}

/// Free a `DemoEngineHandle` (`NULL` is a safe no-op).
///
/// # Safety
/// `engine` must be `NULL` or a live handle returned by `demo_engine_new()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_engine_free(engine: *mut DemoEngineHandle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: caller guarantees unique ownership of `engine` or `NULL`.
        unsafe {
            free_boxed(engine);
        }
    }));
}

/// Configure packaged adapter `build_id` and optional `artifact_sha256` on `engine`.
///
/// # Safety
/// - `engine` must be non-null and uniquely borrowed.
/// - `build_id_ptr` must be valid for `build_id_len` UTF-8 bytes.
/// - If `artifact_sha_len > 0`, `artifact_sha_ptr` must be valid for `artifact_sha_len` UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_set_adapter_identity(
    engine: *mut DemoEngineHandle,
    build_id_ptr: *const u8,
    build_id_len: usize,
    artifact_sha_ptr: *const u8,
    artifact_sha_len: usize,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if engine.is_null() {
            return DEMO_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `engine` is non-null and uniquely borrowed for this call.
        let handle = unsafe { &mut *engine };
        handle.last_error.clear();

        // SAFETY: caller guarantees `build_id_ptr` is valid for `build_id_len` bytes.
        let Some(build_bytes) = (unsafe { slice_from_raw_bytes(build_id_ptr, build_id_len) })
        else {
            handle.last_error = "invalid build_id pointer".to_owned();
            return DEMO_STATUS_INVALID_ARGUMENT;
        };
        let Ok(build_str) = std::str::from_utf8(build_bytes) else {
            handle.last_error = "build_id must be valid UTF-8".to_owned();
            return DEMO_STATUS_INVALID_ARGUMENT;
        };

        let artifact_opt = if artifact_sha_len == 0 {
            None
        } else {
            // SAFETY: caller guarantees `artifact_sha_ptr` is valid for `artifact_sha_len` bytes.
            let Some(art_bytes) =
                (unsafe { slice_from_raw_bytes(artifact_sha_ptr, artifact_sha_len) })
            else {
                handle.last_error = "invalid artifact_sha256 pointer".to_owned();
                return DEMO_STATUS_INVALID_ARGUMENT;
            };
            let Ok(art_str) = std::str::from_utf8(art_bytes) else {
                handle.last_error = "artifact_sha256 must be valid UTF-8".to_owned();
                return DEMO_STATUS_INVALID_ARGUMENT;
            };
            Some(art_str)
        };

        match handle.engine.set_adapter_identity(build_str, artifact_opt) {
            Ok(()) => DEMO_STATUS_OK,
            Err(msg) => {
                handle.last_error = msg.to_owned();
                DEMO_STATUS_INVALID_ARGUMENT
            }
        }
    }))
    .unwrap_or(DEMO_STATUS_INTERNAL_ERROR)
}

/// Dispatch one Protocol 0.1 JSON request (and optional binary payload) against `engine`.
///
/// # Safety
/// - `engine` must be non-null and uniquely borrowed.
/// - `req_ptr` must be valid for `req_len` bytes when `req_len > 0`.
/// - `bin_ptr` must be valid for `bin_len` bytes when `bin_len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_handle_request(
    engine: *mut DemoEngineHandle,
    req_ptr: *const u8,
    req_len: usize,
    bin_ptr: *const u8,
    bin_len: usize,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if engine.is_null() {
            return DEMO_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `engine` is non-null and uniquely borrowed for this call.
        let handle = unsafe { &mut *engine };
        handle.last_error.clear();

        // SAFETY: caller guarantees `req_ptr` is valid for `req_len` bytes.
        let Some(req_bytes) = (unsafe { slice_from_raw_bytes(req_ptr, req_len) }) else {
            handle.last_error = "invalid request pointer or length".to_owned();
            return DEMO_STATUS_INVALID_ARGUMENT;
        };
        let Ok(req_str) = std::str::from_utf8(req_bytes) else {
            handle.last_error = "request JSON must be valid UTF-8".to_owned();
            return DEMO_STATUS_INVALID_ARGUMENT;
        };

        let bin_opt = if bin_ptr.is_null() && bin_len == 0 {
            None
        } else {
            // SAFETY: caller guarantees `bin_ptr` is valid for `bin_len` bytes.
            let Some(bin_bytes) = (unsafe { slice_from_raw_bytes(bin_ptr, bin_len) }) else {
                handle.last_error = "invalid binary payload pointer or length".to_owned();
                return DEMO_STATUS_INVALID_ARGUMENT;
            };
            Some(bin_bytes)
        };

        handle.last_reply = handle.engine.handle_json(req_str, bin_opt);
        DEMO_STATUS_OK
    }))
    .unwrap_or(DEMO_STATUS_INTERNAL_ERROR)
}

/// Borrow pointer to last JSON response bytes stored in `engine`.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_response_ptr(engine: *const DemoEngineHandle) -> *const u8 {
    if engine.is_null() {
        return ptr::null();
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle.last_reply.json.as_ptr()
}

/// Return byte length of last JSON response stored in `engine`.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_response_len(engine: *const DemoEngineHandle) -> usize {
    if engine.is_null() {
        return 0;
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle.last_reply.json.len()
}

/// Return number of outbound binary buffers produced by the last request.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_out_buffer_count(engine: *const DemoEngineHandle) -> usize {
    if engine.is_null() {
        return 0;
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle.last_reply.buffers.len()
}

/// Borrow pointer to outbound buffer `idx`'s ID string.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_out_buffer_id_ptr(
    engine: *const DemoEngineHandle,
    idx: usize,
) -> *const u8 {
    if engine.is_null() {
        return ptr::null();
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle
        .last_reply
        .buffers
        .get(idx)
        .map_or(ptr::null(), |b| b.id.as_ptr())
}

/// Return byte length of outbound buffer `idx`'s ID string.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_out_buffer_id_len(
    engine: *const DemoEngineHandle,
    idx: usize,
) -> usize {
    if engine.is_null() {
        return 0;
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle.last_reply.buffers.get(idx).map_or(0, |b| b.id.len())
}

/// Borrow pointer to outbound buffer `idx`'s raw bytes.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_out_buffer_ptr(
    engine: *const DemoEngineHandle,
    idx: usize,
) -> *const u8 {
    if engine.is_null() {
        return ptr::null();
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle
        .last_reply
        .buffers
        .get(idx)
        .map_or(ptr::null(), |b| b.bytes.as_ptr())
}

/// Return byte length of outbound buffer `idx`.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_out_buffer_len(engine: *const DemoEngineHandle, idx: usize) -> usize {
    if engine.is_null() {
        return 0;
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle
        .last_reply
        .buffers
        .get(idx)
        .map_or(0, |b| b.bytes.len())
}

/// Borrow pointer to last ABI-level error string stored in `engine`.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_last_error_ptr(engine: *const DemoEngineHandle) -> *const u8 {
    if engine.is_null() {
        return ptr::null();
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle.last_error.as_ptr()
}

/// Return byte length of last ABI-level error string stored in `engine`.
///
/// # Safety
/// `engine` must be `NULL` or point to a live `DemoEngineHandle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_last_error_len(engine: *const DemoEngineHandle) -> usize {
    if engine.is_null() {
        return 0;
    }
    // SAFETY: `engine` is non-null and caller guarantees it points to a live handle.
    let handle = unsafe { &*engine };
    handle.last_error.len()
}

/// Write dynamically generated Protocol 0.1 `Catalogue` JSON into `out_buf`.
///
/// # Safety
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn demo_catalogue_json(
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if out_len.is_null() || (out_buf.is_null() && out_cap > 0) {
            return DEMO_STATUS_INVALID_ARGUMENT;
        }
        let Ok(json) = build_catalogue_json() else {
            return DEMO_STATUS_ALLOCATION_FAILED;
        };
        let bytes = json.as_bytes();
        // SAFETY: `out_len` was checked non-null and caller guarantees writable `usize`.
        unsafe {
            *out_len = bytes.len();
        }
        if out_cap < bytes.len() {
            return DEMO_STATUS_BUFFER_TOO_SMALL;
        }
        if !bytes.is_empty() {
            // SAFETY: `out_buf` is non-null and valid for `out_cap >= bytes.len()` bytes.
            unsafe {
                ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, bytes.len());
            }
        }
        DEMO_STATUS_OK
    }))
    .unwrap_or(DEMO_STATUS_INTERNAL_ERROR)
}
