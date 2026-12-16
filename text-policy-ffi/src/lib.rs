//! Versioned C ABI and WebAssembly exports for `text-policy`.
#![allow(unsafe_code)]
#![deny(
    unsafe_op_in_unsafe_fn,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod json;

use std::alloc::{Layout, alloc, dealloc};
use std::fmt::Write as _;
use std::mem::{align_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::slice;

use text_policy::{
    Affinity, Budget, BuildError, Evaluation, Exhaustion, Input, Outcome, PolicyDocumentError,
    PolicyStringErrorKind, Profile, ProjectedSpan, RefusalClass, RepairConflictCause,
    ReportOptions, ResolvedPolicy, Span, WorkBudget,
};

use json::{
    FallibleString, encode_hex_digest, serialize_editions_json, serialize_ledger_json,
    serialize_refusal_json, serialize_report_json, serialize_scripts_json,
};

pub const TP_ABI_VERSION: u32 = 1;

pub type TpStatus = u32;
pub const TP_STATUS_OK: TpStatus = 0;
pub const TP_STATUS_INVALID_ARGUMENT: TpStatus = 1;
pub const TP_STATUS_POLICY_ERROR: TpStatus = 2;
pub const TP_STATUS_ALLOCATION_FAILED: TpStatus = 3;
pub const TP_STATUS_BUFFER_TOO_SMALL: TpStatus = 4;
pub const TP_STATUS_UNSUPPORTED: TpStatus = 5;
pub const TP_STATUS_INTERNAL_ERROR: TpStatus = 6;

pub type TpOutcome = u32;
pub const TP_OUTCOME_INVALID: TpOutcome = 0;
pub const TP_OUTCOME_PASS: TpOutcome = 1;
pub const TP_OUTCOME_REFUSE: TpOutcome = 2;
pub const TP_OUTCOME_INCOMPLETE: TpOutcome = 3;

pub type TpEncoding = u32;
pub const TP_ENCODING_UTF8: TpEncoding = 1;
pub const TP_ENCODING_UTF16_NATIVE: TpEncoding = 2;
pub const TP_ENCODING_UTF16_LE: TpEncoding = 3;
pub const TP_ENCODING_UTF16_BE: TpEncoding = 4;

pub type TpExhaustion = u32;
pub const TP_EXHAUSTION_NONE: TpExhaustion = 0;
pub const TP_EXHAUSTION_INPUT_BYTES: TpExhaustion = 1;
pub const TP_EXHAUSTION_OUTPUT_BYTES: TpExhaustion = 2;
pub const TP_EXHAUSTION_WORK: TpExhaustion = 3;
pub const TP_EXHAUSTION_WORKING_STORAGE: TpExhaustion = 4;
pub const TP_EXHAUSTION_CANCELLED: TpExhaustion = 5;
pub const TP_EXHAUSTION_ALLOCATION_FAILED: TpExhaustion = 6;
pub const TP_EXHAUSTION_INTERNAL: TpExhaustion = 7;

pub type TpRefusalClass = u32;
pub const TP_REFUSAL_NONE: TpRefusalClass = 0;
pub const TP_REFUSAL_INVALID_ENCODING: TpRefusalClass = 1;
pub const TP_REFUSAL_RULE: TpRefusalClass = 2;
pub const TP_REFUSAL_STILL_MATCHES: TpRefusalClass = 3;
pub const TP_REFUSAL_REPAIR_CONFLICT: TpRefusalClass = 4;
pub const TP_REFUSAL_MAX_LIMIT: TpRefusalClass = 5;
pub const TP_REFUSAL_MIN_LIMIT: TpRefusalClass = 6;

pub type TpProjectionKind = u32;
pub const TP_PROJECTION_INVALID: TpProjectionKind = 0;
pub const TP_PROJECTION_EXACT: TpProjectionKind = 1;
pub const TP_PROJECTION_AMBIGUOUS: TpProjectionKind = 2;
pub const TP_PROJECTION_DELETED_LEFT: TpProjectionKind = 3;
pub const TP_PROJECTION_DELETED_RIGHT: TpProjectionKind = 4;
pub const TP_PROJECTION_UNAVAILABLE: TpProjectionKind = 5;

pub const TP_AFFINITY_NONE: u32 = 0;
pub const TP_AFFINITY_LEFT: u32 = 1;
pub const TP_AFFINITY_RIGHT: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct tp_budget_t {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub working_storage_bytes: u64,
    pub work: u64,
    pub has_optional_work: u8,
    pub has_optional_storage_bytes: u8,
    pub _reserved: [u8; 6],
    pub optional_work: u64,
    pub optional_storage_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct tp_report_options_t {
    pub counts: u8,
    pub refused_candidate: u8,
    pub edit_map: u8,
    pub _reserved: u8,
    pub findings: u32,
    pub observations: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct tp_projected_span_t {
    pub kind: TpProjectionKind,
    pub source_id: u32,
    pub start: u64,
    pub end: u64,
    pub offset: u64,
    pub affinity: u32,
    pub _reserved: u32,
}

/// Opaque immutable compiled policy handle (`Send + Sync`).
pub struct TpPolicy {
    profile: Profile,
    canonical_json: String,
    digest_hex: String,
    policy_string: String,
}

/// Opaque single-owner evaluation result handle.
pub struct TpEvaluation {
    eval: Evaluation<'static>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TpPolicy>();
    assert!(size_of::<tp_budget_t>() == 56);
    assert!(size_of::<tp_report_options_t>() == 12);
    assert!(size_of::<tp_projected_span_t>() == 40);
};

#[repr(align(8))]
struct Align8;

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
    // SAFETY: `ptr` was allocated by `try_box` with `Layout::new::<T>()` and is uniquely owned here.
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
    // SAFETY: `ptr` is non-null, `len <= isize::MAX`, and the caller guarantees `len` valid bytes.
    Some(unsafe { slice::from_raw_parts(ptr, len) })
}

unsafe fn slice_from_raw_u16<'a>(ptr: *const u16, len: usize) -> Option<&'a [u16]> {
    if len == 0 {
        return Some(&[]);
    }
    let byte_len = len.checked_mul(size_of::<u16>())?;
    if ptr.is_null() || !ptr.is_aligned() || byte_len > isize::MAX as usize {
        return None;
    }
    // SAFETY: `ptr` is non-null, aligned for `u16`, `byte_len <= isize::MAX`, and caller
    // guarantees `len` valid `u16` elements for the duration of the call.
    Some(unsafe { slice::from_raw_parts(ptr, len) })
}

fn validate_out_buf(out_buf: *mut u8, out_cap: usize, out_len: *mut usize) -> Result<(), TpStatus> {
    if out_len.is_null() {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    if out_buf.is_null() && out_cap > 0 {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    Ok(())
}

unsafe fn write_out_bytes(
    bytes: &[u8],
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
        return status;
    }
    // SAFETY: `out_len` was checked non-null above and caller guarantees valid writable `usize`.
    unsafe {
        *out_len = bytes.len();
    }
    if out_cap < bytes.len() {
        return TP_STATUS_BUFFER_TOO_SMALL;
    }
    if !bytes.is_empty() {
        // SAFETY: `out_buf` is non-null (since `out_cap >= bytes.len() > 0`) and valid for
        // `bytes.len()` non-overlapping bytes.
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, bytes.len());
        }
    }
    TP_STATUS_OK
}

unsafe fn write_diagnostic(msg: &str, err_buf: *mut u8, err_cap: usize, err_len: *mut usize) {
    let bytes = msg.as_bytes();
    if !err_len.is_null() {
        // SAFETY: `err_len` is non-null and caller guarantees a valid writable `usize`.
        unsafe {
            *err_len = bytes.len();
        }
    }
    if !err_buf.is_null() && err_cap > 0 {
        let to_copy = bytes.len().min(err_cap);
        if to_copy > 0 {
            // SAFETY: `err_buf` is non-null and valid for at least `err_cap >= to_copy` bytes.
            unsafe {
                ptr::copy_nonoverlapping(bytes.as_ptr(), err_buf, to_copy);
            }
        }
    }
}

fn budget_from_ffi(raw: &tp_budget_t) -> Budget {
    let mut b = Budget::new()
        .with_input_bytes(raw.input_bytes)
        .with_output_bytes(raw.output_bytes)
        .with_working_storage_bytes(raw.working_storage_bytes)
        .with_work(raw.work);
    if raw.has_optional_work != 0 {
        b = b.with_optional_work(raw.optional_work);
    }
    if raw.has_optional_storage_bytes != 0 {
        b = b.with_optional_storage_bytes(raw.optional_storage_bytes);
    }
    b
}

fn options_from_ffi(raw: &tp_report_options_t) -> ReportOptions {
    ReportOptions::new()
        .counts(raw.counts != 0)
        .refused_candidate(raw.refused_candidate != 0)
        .edit_map(raw.edit_map != 0)
        .findings(usize::try_from(raw.findings).unwrap_or(usize::MAX))
        .observations(usize::try_from(raw.observations).unwrap_or(usize::MAX))
}

fn run_status_ffi(f: impl FnOnce() -> TpStatus) -> TpStatus {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(TP_STATUS_INTERNAL_ERROR)
}

fn format_hex_digest(digest: &[u8; 32]) -> Result<String, ()> {
    let buf = encode_hex_digest(digest)?;
    let hex_str = std::str::from_utf8(&buf).map_err(|_| ())?;
    let mut out = FallibleString::new();
    out.try_push_str(hex_str)?;
    Ok(out.into_string())
}

fn evaluate_input(
    policy: &TpPolicy,
    input: Input<'_>,
    budget: &tp_budget_t,
    options: Option<&tp_report_options_t>,
) -> Result<*mut TpEvaluation, TpStatus> {
    let budget = budget_from_ffi(budget);
    let report_options = options.map_or_else(ReportOptions::default, options_from_ffi);
    let eval = policy
        .profile
        .evaluate_with_options(input, budget, &report_options);
    let owned = eval
        .try_into_owned()
        .map_err(|_| TP_STATUS_ALLOCATION_FAILED)?;
    try_box(TpEvaluation { eval: owned }).ok_or(TP_STATUS_ALLOCATION_FAILED)
}

/// Return the ABI version implemented by this library.
#[unsafe(no_mangle)]
pub extern "C" fn tp_abi_version() -> u32 {
    TP_ABI_VERSION
}

/// Write a canonical JSON array of compiled-in editions into `out_buf`.
///
/// # Safety
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_editions_json(
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
            return status;
        }
        let Ok(json) = serialize_editions_json() else {
            return TP_STATUS_ALLOCATION_FAILED;
        };
        // SAFETY: Pointer validity checked by `validate_out_buf` and upheld by caller.
        unsafe { write_out_bytes(json.as_bytes(), out_buf, out_cap, out_len) }
    })
}

/// Populate `out_budget` with the documented default budget for `max_input_bytes`.
///
/// # Safety
/// `out_budget` must be non-null and aligned/writable for `tp_budget_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_budget_for_max_input(
    max_input_bytes: u64,
    out_budget: *mut tp_budget_t,
) -> TpStatus {
    run_status_ffi(|| {
        if out_budget.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        let b = Budget::for_max_input(max_input_bytes);
        let ffi_budget = tp_budget_t {
            input_bytes: b.input_bytes(),
            output_bytes: b.output_bytes(),
            working_storage_bytes: b.working_storage_bytes(),
            work: b.work(),
            has_optional_work: u8::from(b.optional_work().is_some()),
            has_optional_storage_bytes: u8::from(b.optional_storage_bytes().is_some()),
            _reserved: [0; 6],
            optional_work: b.optional_work().unwrap_or(0),
            optional_storage_bytes: b.optional_storage_bytes().unwrap_or(0),
        };
        // SAFETY: `out_budget` is non-null and caller guarantees valid writable storage.
        unsafe {
            out_budget.write(ffi_budget);
        }
        TP_STATUS_OK
    })
}

/// Populate `out_options` with default report options.
///
/// # Safety
/// `out_options` must be non-null and aligned/writable for `tp_report_options_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_report_options_default(
    out_options: *mut tp_report_options_t,
) -> TpStatus {
    run_status_ffi(|| {
        if out_options.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        let defaults = tp_report_options_t {
            counts: 1,
            refused_candidate: 0,
            edit_map: 0,
            _reserved: 0,
            findings: 64,
            observations: 0,
        };
        // SAFETY: `out_options` is non-null and caller guarantees valid writable storage.
        unsafe {
            out_options.write(defaults);
        }
        TP_STATUS_OK
    })
}

/// Parse and compile a schema-1 compact or expanded JSON policy document.
///
/// # Safety
/// - `out_policy` must be non-null and writable.
/// - If `doc_len > 0`, `doc_ptr` must be non-null and valid for `doc_len` bytes.
/// - If `err_len` is non-null, it must be writable.
/// - If `err_cap > 0`, `err_buf` must be non-null and writable for `err_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_compile(
    doc_ptr: *const u8,
    doc_len: usize,
    out_policy: *mut *mut TpPolicy,
    err_buf: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if !err_len.is_null() {
            // SAFETY: `err_len` is non-null and caller guarantees a valid writable `usize`.
            unsafe {
                *err_len = 0;
            }
        }
        if out_policy.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out_policy` is non-null and caller guarantees a valid writable pointer slot.
        unsafe {
            *out_policy = ptr::null_mut();
        }
        if err_buf.is_null() && err_cap > 0 {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: Caller guarantees `doc_ptr` is valid for `doc_len` bytes when `doc_len > 0`.
        let Some(doc_bytes) = (unsafe { slice_from_raw_bytes(doc_ptr, doc_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };

        let profile = match Profile::from_policy_doc(doc_bytes) {
            Ok(profile) => profile,
            Err(PolicyDocumentError::AllocationFailed) => return TP_STATUS_ALLOCATION_FAILED,
            // SAFETY: `err_buf`/`err_len` validity upheld by caller and checked above.
            Err(err) => return unsafe { policy_error(&err, err_buf, err_cap, err_len) },
        };
        // SAFETY: `out_policy` is non-null and writable.
        unsafe { store_policy(profile, out_policy) }
    })
}

/// Resolve and compile a `tp1:` policy string or a short policy.
///
/// # Safety
/// - `out_policy` must be non-null and writable.
/// - If `str_len > 0`, `str_ptr` must be non-null and valid for `str_len` bytes.
/// - If `err_len` is non-null, it must be writable.
/// - If `err_cap > 0`, `err_buf` must be non-null and writable for `err_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_compile_string(
    str_ptr: *const u8,
    str_len: usize,
    out_policy: *mut *mut TpPolicy,
    err_buf: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if !err_len.is_null() {
            // SAFETY: `err_len` is non-null and caller guarantees a valid writable `usize`.
            unsafe {
                *err_len = 0;
            }
        }
        if out_policy.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out_policy` is non-null and caller guarantees a valid writable pointer slot.
        unsafe {
            *out_policy = ptr::null_mut();
        }
        if err_buf.is_null() && err_cap > 0 {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: Caller guarantees `str_ptr` is valid for `str_len` bytes when `str_len > 0`.
        let Some(bytes) = (unsafe { slice_from_raw_bytes(str_ptr, str_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let resolved = match ResolvedPolicy::from_policy_string(bytes) {
            Ok(resolved) => resolved,
            Err(err) if err.kind() == PolicyStringErrorKind::AllocationFailed => {
                return TP_STATUS_ALLOCATION_FAILED;
            }
            // SAFETY: `err_buf`/`err_len` validity upheld by caller and checked above.
            Err(err) => return unsafe { policy_error(&err, err_buf, err_cap, err_len) },
        };
        let profile = match Profile::from_resolved_policy(resolved) {
            Ok(profile) => profile,
            Err(BuildError::AllocationFailed) => return TP_STATUS_ALLOCATION_FAILED,
            // SAFETY: `err_buf`/`err_len` validity upheld by caller and checked above.
            Err(err) => return unsafe { policy_error(&err, err_buf, err_cap, err_len) },
        };
        // SAFETY: `out_policy` is non-null and writable.
        unsafe { store_policy(profile, out_policy) }
    })
}

/// Write a policy diagnostic and return `TP_STATUS_POLICY_ERROR`.
///
/// # Safety
/// If non-null, `err_len` must be writable and `err_buf` writable for `err_cap` bytes.
unsafe fn policy_error(
    err: &impl std::fmt::Display,
    err_buf: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> TpStatus {
    let mut msg = FallibleString::new();
    if write!(msg, "{err}").is_err() {
        return TP_STATUS_ALLOCATION_FAILED;
    }
    if let Ok(msg_str) = std::str::from_utf8(msg.as_bytes()) {
        // SAFETY: Upheld by the caller.
        unsafe {
            write_diagnostic(msg_str, err_buf, err_cap, err_len);
        }
    }
    TP_STATUS_POLICY_ERROR
}

/// Box a compiled policy with its canonical JSON, digest and policy string.
///
/// # Safety
/// `out_policy` must be non-null and writable.
unsafe fn store_policy(profile: Profile, out_policy: *mut *mut TpPolicy) -> TpStatus {
    let Ok(canonical_json) = profile.resolved_policy().try_to_canonical_json() else {
        return TP_STATUS_ALLOCATION_FAILED;
    };
    let Ok(digest_bytes) = profile.policy_digest() else {
        return TP_STATUS_INTERNAL_ERROR;
    };
    let Ok(digest_hex) = format_hex_digest(&digest_bytes) else {
        return TP_STATUS_ALLOCATION_FAILED;
    };
    let policy_string = match profile.resolved_policy().to_policy_string() {
        Ok(policy_string) => policy_string,
        Err(PolicyDocumentError::AllocationFailed) => return TP_STATUS_ALLOCATION_FAILED,
        Err(_) => return TP_STATUS_INTERNAL_ERROR,
    };
    let Some(handle) = try_box(TpPolicy {
        profile,
        canonical_json,
        digest_hex,
        policy_string,
    }) else {
        return TP_STATUS_ALLOCATION_FAILED;
    };
    // SAFETY: Upheld by the caller.
    unsafe {
        *out_policy = handle;
    }
    TP_STATUS_OK
}

/// Free a compiled policy handle (`NULL` is a safe no-op).
///
/// # Safety
/// `policy` must either be `NULL` or a handle returned by `tp_policy_compile` or
/// `tp_policy_compile_string` that has not already been freed and has no active concurrent
/// readers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_free(policy: *mut TpPolicy) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees unique ownership of `policy` or `NULL`.
        unsafe {
            free_boxed(policy);
        }
    }));
}

/// Borrow the expanded canonical JSON bytes of `policy`.
///
/// # Safety
/// - `policy` must be non-null and point to a live `TpPolicy`.
/// - `out_ptr` and `out_len` must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_canonical_json(
    policy: *const TpPolicy,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if !out_ptr.is_null() {
            // SAFETY: `out_ptr` is non-null and writable.
            unsafe {
                *out_ptr = ptr::null();
            }
        }
        if !out_len.is_null() {
            // SAFETY: `out_len` is non-null and writable.
            unsafe {
                *out_len = 0;
            }
        }
        if policy.is_null() || out_ptr.is_null() || out_len.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `policy` is non-null and caller guarantees it points to a live `TpPolicy`.
        let policy_ref = unsafe { &*policy };
        let bytes = policy_ref.canonical_json.as_bytes();
        // SAFETY: `out_ptr` and `out_len` are non-null and writable.
        unsafe {
            *out_ptr = bytes.as_ptr();
            *out_len = bytes.len();
        }
        TP_STATUS_OK
    })
}

/// Borrow the 64-byte lowercase hexadecimal digest of `policy`.
///
/// # Safety
/// - `policy` must be non-null and point to a live `TpPolicy`.
/// - `out_ptr` and `out_len` must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_digest_hex(
    policy: *const TpPolicy,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if !out_ptr.is_null() {
            // SAFETY: `out_ptr` is non-null and writable.
            unsafe {
                *out_ptr = ptr::null();
            }
        }
        if !out_len.is_null() {
            // SAFETY: `out_len` is non-null and writable.
            unsafe {
                *out_len = 0;
            }
        }
        if policy.is_null() || out_ptr.is_null() || out_len.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `policy` is non-null and caller guarantees it points to a live `TpPolicy`.
        let policy_ref = unsafe { &*policy };
        let bytes = policy_ref.digest_hex.as_bytes();
        // SAFETY: `out_ptr` and `out_len` are non-null and writable.
        unsafe {
            *out_ptr = bytes.as_ptr();
            *out_len = bytes.len();
        }
        TP_STATUS_OK
    })
}

/// Borrow the canonical pinned `tp1:` policy string of `policy`.
///
/// # Safety
/// - `policy` must be non-null and point to a live `TpPolicy`.
/// - `out_ptr` and `out_len` must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_string(
    policy: *const TpPolicy,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if !out_ptr.is_null() {
            // SAFETY: `out_ptr` is non-null and writable.
            unsafe {
                *out_ptr = ptr::null();
            }
        }
        if !out_len.is_null() {
            // SAFETY: `out_len` is non-null and writable.
            unsafe {
                *out_len = 0;
            }
        }
        if policy.is_null() || out_ptr.is_null() || out_len.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `policy` is non-null and caller guarantees it points to a live `TpPolicy`.
        let policy_ref = unsafe { &*policy };
        let bytes = policy_ref.policy_string.as_bytes();
        // SAFETY: `out_ptr` and `out_len` are non-null and writable.
        unsafe {
            *out_ptr = bytes.as_ptr();
            *out_len = bytes.len();
        }
        TP_STATUS_OK
    })
}

/// Evaluate raw encoded bytes under `policy`.
///
/// # Safety
/// - `policy` and `budget` must be non-null and valid for reads.
/// - `out_eval` must be non-null and writable.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - If `options` is non-null, it must be valid for reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluate_bytes(
    policy: *const TpPolicy,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    budget: *const tp_budget_t,
    options: *const tp_report_options_t,
    out_eval: *mut *mut TpEvaluation,
) -> TpStatus {
    run_status_ffi(|| {
        if out_eval.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out_eval` is non-null and writable.
        unsafe {
            *out_eval = ptr::null_mut();
        }
        if policy.is_null() || budget.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: Caller guarantees `input_ptr` is valid for `input_len` bytes when `input_len > 0`.
        let Some(bytes) = (unsafe { slice_from_raw_bytes(input_ptr, input_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let input = match encoding {
            TP_ENCODING_UTF8 => Input::Utf8Bytes(bytes),
            TP_ENCODING_UTF16_LE => Input::Utf16LeBytes(bytes),
            TP_ENCODING_UTF16_BE => Input::Utf16BeBytes(bytes),
            TP_ENCODING_UTF16_NATIVE => return TP_STATUS_UNSUPPORTED,
            _ => return TP_STATUS_INVALID_ARGUMENT,
        };
        // SAFETY: `policy`, `budget`, and non-null `options` are valid for reads for this call.
        let (policy_ref, budget_ref, options_ref) = unsafe {
            (
                &*policy,
                &*budget,
                if options.is_null() {
                    None
                } else {
                    Some(&*options)
                },
            )
        };
        match evaluate_input(policy_ref, input, budget_ref, options_ref) {
            Ok(handle) => {
                // SAFETY: `out_eval` is non-null and writable.
                unsafe {
                    *out_eval = handle;
                }
                TP_STATUS_OK
            }
            Err(status) => status,
        }
    })
}

/// Evaluate native-endian UTF-16 code units under `policy`.
///
/// # Safety
/// - `policy` and `budget` must be non-null and valid for reads.
/// - `out_eval` must be non-null and writable.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - If `options` is non-null, it must be valid for reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluate_utf16(
    policy: *const TpPolicy,
    units_ptr: *const u16,
    units_len: usize,
    budget: *const tp_budget_t,
    options: *const tp_report_options_t,
    out_eval: *mut *mut TpEvaluation,
) -> TpStatus {
    run_status_ffi(|| {
        if out_eval.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out_eval` is non-null and writable.
        unsafe {
            *out_eval = ptr::null_mut();
        }
        if policy.is_null() || budget.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: Caller guarantees `units_ptr` is aligned and valid for `units_len` units when `units_len > 0`.
        let Some(units) = (unsafe { slice_from_raw_u16(units_ptr, units_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: `policy`, `budget`, and non-null `options` are valid for reads for this call.
        let (policy_ref, budget_ref, options_ref) = unsafe {
            (
                &*policy,
                &*budget,
                if options.is_null() {
                    None
                } else {
                    Some(&*options)
                },
            )
        };
        match evaluate_input(
            policy_ref,
            Input::Utf16Units(units),
            budget_ref,
            options_ref,
        ) {
            Ok(handle) => {
                // SAFETY: `out_eval` is non-null and writable.
                unsafe {
                    *out_eval = handle;
                }
                TP_STATUS_OK
            }
            Err(status) => status,
        }
    })
}

fn write_scripts(
    input: Input<'_>,
    budget: &tp_budget_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    let outcome = text_policy::scripts_present(input, budget_from_ffi(budget));
    let Ok(json) = serialize_scripts_json(&outcome) else {
        return TP_STATUS_ALLOCATION_FAILED;
    };
    // SAFETY: The caller validated `out_buf`/`out_len` and guarantees their validity.
    unsafe { write_out_bytes(json.as_bytes(), out_buf, out_cap, out_len) }
}

/// Write canonical JSON counting the scripts that encoded `input` uses, within `budget`.
///
/// # Safety
/// - `budget` must be non-null and valid for reads.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_scripts_bytes(
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    budget: *const tp_budget_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if budget.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
            return status;
        }
        // SAFETY: Caller guarantees `input_ptr` is valid for `input_len` bytes when `input_len > 0`.
        let Some(bytes) = (unsafe { slice_from_raw_bytes(input_ptr, input_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let input = match encoding {
            TP_ENCODING_UTF8 => Input::Utf8Bytes(bytes),
            TP_ENCODING_UTF16_LE => Input::Utf16LeBytes(bytes),
            TP_ENCODING_UTF16_BE => Input::Utf16BeBytes(bytes),
            TP_ENCODING_UTF16_NATIVE => return TP_STATUS_UNSUPPORTED,
            _ => return TP_STATUS_INVALID_ARGUMENT,
        };
        // SAFETY: `budget` is non-null and valid for reads for this call.
        let budget_ref = unsafe { &*budget };
        write_scripts(input, budget_ref, out_buf, out_cap, out_len)
    })
}

/// Write canonical JSON counting the scripts that native-endian UTF-16 `units` use, within `budget`.
///
/// # Safety
/// - `budget` must be non-null and valid for reads.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_scripts_utf16(
    units_ptr: *const u16,
    units_len: usize,
    budget: *const tp_budget_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if budget.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
            return status;
        }
        // SAFETY: Caller guarantees `units_ptr` is aligned and valid for `units_len` units when `units_len > 0`.
        let Some(units) = (unsafe { slice_from_raw_u16(units_ptr, units_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: `budget` is non-null and valid for reads for this call.
        let budget_ref = unsafe { &*budget };
        write_scripts(
            Input::Utf16Units(units),
            budget_ref,
            out_buf,
            out_cap,
            out_len,
        )
    })
}

/// Free an evaluation handle (`NULL` is a safe no-op).
///
/// # Safety
/// `eval` must either be `NULL` or a handle returned by `tp_evaluate_*` that has not already
/// been freed and has no active concurrent readers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_free(eval: *mut TpEvaluation) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees unique ownership of `eval` or `NULL`.
        unsafe {
            free_boxed(eval);
        }
    }));
}

/// Return the evaluation outcome discriminant, or `TP_OUTCOME_INVALID` if `eval == NULL`.
///
/// # Safety
/// If `eval` is non-null, it must point to a live `TpEvaluation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_outcome(eval: *const TpEvaluation) -> TpOutcome {
    if eval.is_null() {
        return TP_OUTCOME_INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        match eval_ref.eval.outcome() {
            Outcome::Pass(_) => TP_OUTCOME_PASS,
            Outcome::Refuse(_) => TP_OUTCOME_REFUSE,
            Outcome::Incomplete(_) => TP_OUTCOME_INCOMPLETE,
        }
    }))
    .unwrap_or(TP_OUTCOME_INVALID)
}

/// Return the exhaustion reason for an incomplete evaluation, or `TP_EXHAUSTION_NONE`.
///
/// # Safety
/// If `eval` is non-null, it must point to a live `TpEvaluation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_exhaustion(eval: *const TpEvaluation) -> TpExhaustion {
    if eval.is_null() {
        return TP_EXHAUSTION_NONE;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        match eval_ref.eval.outcome() {
            Outcome::Incomplete(ex) => match ex {
                Exhaustion::InputBytes => TP_EXHAUSTION_INPUT_BYTES,
                Exhaustion::OutputBytes => TP_EXHAUSTION_OUTPUT_BYTES,
                Exhaustion::Work => TP_EXHAUSTION_WORK,
                Exhaustion::WorkingStorage => TP_EXHAUSTION_WORKING_STORAGE,
                Exhaustion::Cancelled => TP_EXHAUSTION_CANCELLED,
                Exhaustion::AllocationFailed => TP_EXHAUSTION_ALLOCATION_FAILED,
                Exhaustion::Internal => TP_EXHAUSTION_INTERNAL,
                _ => TP_EXHAUSTION_INTERNAL,
            },
            Outcome::Pass(_) | Outcome::Refuse(_) => TP_EXHAUSTION_NONE,
        }
    }))
    .unwrap_or(TP_EXHAUSTION_INTERNAL)
}

/// Borrow the accepted UTF-8 text (`TP_OUTCOME_PASS` only).
///
/// # Safety
/// - `eval` must be non-null and point to a live `TpEvaluation`.
/// - `out_ptr` and `out_len` must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_accepted_utf8(
    eval: *const TpEvaluation,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if !out_ptr.is_null() {
            // SAFETY: `out_ptr` is non-null and writable.
            unsafe {
                *out_ptr = ptr::null();
            }
        }
        if !out_len.is_null() {
            // SAFETY: `out_len` is non-null and writable.
            unsafe {
                *out_len = 0;
            }
        }
        if eval.is_null() || out_ptr.is_null() || out_len.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        let Some(accepted) = eval_ref.eval.accepted() else {
            return TP_STATUS_UNSUPPORTED;
        };
        let bytes = accepted.as_str().as_bytes();
        // SAFETY: `out_ptr` and `out_len` are non-null and writable.
        unsafe {
            *out_ptr = bytes.as_ptr();
            *out_len = bytes.len();
        }
        TP_STATUS_OK
    })
}

/// Return the refusal class for `TP_OUTCOME_REFUSE`, or `TP_REFUSAL_NONE`.
///
/// # Safety
/// If `eval` is non-null, it must point to a live `TpEvaluation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_refusal_class(eval: *const TpEvaluation) -> TpRefusalClass {
    if eval.is_null() {
        return TP_REFUSAL_NONE;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        match eval_ref.eval.outcome() {
            Outcome::Refuse(refused) => match refused.deciding_refusal().class() {
                RefusalClass::InvalidEncoding => TP_REFUSAL_INVALID_ENCODING,
                RefusalClass::Rule => TP_REFUSAL_RULE,
                RefusalClass::RepairConflict(RepairConflictCause::StillMatches) => {
                    TP_REFUSAL_STILL_MATCHES
                }
                RefusalClass::RepairConflict(_) => TP_REFUSAL_REPAIR_CONFLICT,
                RefusalClass::MaxLimitExceeded => TP_REFUSAL_MAX_LIMIT,
                RefusalClass::MinLimitNotMet => TP_REFUSAL_MIN_LIMIT,
                _ => TP_REFUSAL_NONE,
            },
            Outcome::Pass(_) | Outcome::Incomplete(_) => TP_REFUSAL_NONE,
        }
    }))
    .unwrap_or(TP_REFUSAL_NONE)
}

/// Write canonical JSON describing the deciding refusal (`TP_OUTCOME_REFUSE` only).
///
/// # Safety
/// - `eval` must be non-null and point to a live `TpEvaluation`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_refusal_json(
    eval: *const TpEvaluation,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if eval.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
            return status;
        }
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        if !matches!(eval_ref.eval.outcome(), Outcome::Refuse(_)) {
            // SAFETY: `out_len` is non-null and writable.
            unsafe {
                *out_len = 0;
            }
            return TP_STATUS_UNSUPPORTED;
        }
        let Ok(json) = serialize_refusal_json(&eval_ref.eval) else {
            return TP_STATUS_ALLOCATION_FAILED;
        };
        // SAFETY: `out_buf`/`out_len` validity checked above and upheld by caller.
        unsafe { write_out_bytes(json.as_bytes(), out_buf, out_cap, out_len) }
    })
}

/// Write canonical JSON array of coalesced repair ledger records into `out_buf`.
///
/// # Safety
/// - `eval` must be non-null and point to a live `TpEvaluation`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_ledger_json(
    eval: *const TpEvaluation,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if eval.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
            return status;
        }
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        let Ok(json) = serialize_ledger_json(eval_ref.eval.ledger()) else {
            return TP_STATUS_ALLOCATION_FAILED;
        };
        // SAFETY: `out_buf`/`out_len` validity checked by `validate_out_buf` and upheld by caller.
        unsafe { write_out_bytes(json.as_bytes(), out_buf, out_cap, out_len) }
    })
}

/// Write canonical JSON report into `out_buf`.
///
/// # Safety
/// - `eval` must be non-null and point to a live `TpEvaluation`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_report_json(
    eval: *const TpEvaluation,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if eval.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
            return status;
        }
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        let Ok(json) = serialize_report_json(&eval_ref.eval) else {
            return TP_STATUS_ALLOCATION_FAILED;
        };
        // SAFETY: `out_buf`/`out_len` validity checked by `validate_out_buf` and upheld by caller.
        unsafe { write_out_bytes(json.as_bytes(), out_buf, out_cap, out_len) }
    })
}

/// Project a half-open original-coordinate span `[start, end)` forward to the accepted output.
///
/// # Safety
/// - `eval` must be non-null and point to a live `TpEvaluation`.
/// - `out_projected` must be non-null and writable for `tp_projected_span_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluation_project_span(
    eval: *const TpEvaluation,
    start: u64,
    end: u64,
    work_budget: u64,
    out_projected: *mut tp_projected_span_t,
) -> TpStatus {
    run_status_ffi(|| {
        if !out_projected.is_null() {
            // SAFETY: `out_projected` is non-null and caller guarantees writable `tp_projected_span_t`.
            unsafe {
                out_projected.write(tp_projected_span_t::default());
            }
        }
        if eval.is_null() || out_projected.is_null() || start > end {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        let unavailable = tp_projected_span_t {
            kind: TP_PROJECTION_UNAVAILABLE,
            source_id: 0,
            start: 0,
            end: 0,
            offset: 0,
            affinity: TP_AFFINITY_NONE,
            _reserved: 0,
        };

        let projected = if let Some(accepted) = eval_ref.eval.accepted()
            && let Some(edit_map) = accepted.edit_map()
            && let Some(orig_span) = Span::new(edit_map.original_source().id(), start, end)
        {
            let mut meter = WorkBudget::new(work_budget);
            match edit_map.project_span(orig_span, &mut meter) {
                Ok(ProjectedSpan::Exact(span)) => {
                    u32::try_from(span.source().raw()).map_or(unavailable, |source_id| {
                        tp_projected_span_t {
                            kind: TP_PROJECTION_EXACT,
                            source_id,
                            start: span.start(),
                            end: span.end(),
                            offset: 0,
                            affinity: TP_AFFINITY_NONE,
                            _reserved: 0,
                        }
                    })
                }
                Ok(ProjectedSpan::Ambiguous { covering }) => u32::try_from(covering.source().raw())
                    .map_or(unavailable, |source_id| tp_projected_span_t {
                        kind: TP_PROJECTION_AMBIGUOUS,
                        source_id,
                        start: covering.start(),
                        end: covering.end(),
                        offset: 0,
                        affinity: TP_AFFINITY_NONE,
                        _reserved: 0,
                    }),
                Ok(ProjectedSpan::Deleted(anchor)) => {
                    u32::try_from(anchor.source().raw()).map_or(unavailable, |source_id| {
                        let (kind, affinity) = match anchor.affinity() {
                            Affinity::Left => (TP_PROJECTION_DELETED_LEFT, TP_AFFINITY_LEFT),
                            Affinity::Right => (TP_PROJECTION_DELETED_RIGHT, TP_AFFINITY_RIGHT),
                        };
                        tp_projected_span_t {
                            kind,
                            source_id,
                            start: 0,
                            end: 0,
                            offset: anchor.offset(),
                            affinity,
                            _reserved: 0,
                        }
                    })
                }
                Ok(ProjectedSpan::Unavailable) | Err(_) => unavailable,
                _ => unavailable,
            }
        } else {
            unavailable
        };

        // SAFETY: `out_projected` is non-null and writable.
        unsafe {
            out_projected.write(projected);
        }
        TP_STATUS_OK
    })
}

/// WebAssembly linear-memory allocator keeping 8-byte alignment.
///
/// Returns a valid non-null 8-byte aligned pointer for `size == 0`, and returns `NULL`
/// on overflow or allocation failure without aborting.
#[unsafe(no_mangle)]
pub extern "C" fn tp_wasm_alloc(size: usize) -> *mut u8 {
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

/// Free memory previously returned by `tp_wasm_alloc(size)`.
///
/// # Safety
/// `ptr` must be `NULL`, the zero-size sentinel returned for `size == 0`, or a live pointer
/// returned by `tp_wasm_alloc(size)` with the exact same `size`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_wasm_dealloc(ptr: *mut u8, size: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ptr.is_null() || size == 0 {
            return;
        }
        if let Ok(layout) = Layout::from_size_align(size, 8) {
            // SAFETY: Caller guarantees `ptr` was allocated via `tp_wasm_alloc(size)` with 8-byte alignment.
            unsafe {
                dealloc(ptr, layout);
            }
        }
    }));
}
