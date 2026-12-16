//! Versioned C ABI and WebAssembly exports for `text-policy`.
#![allow(unsafe_code)]
#![deny(
    unsafe_op_in_unsafe_fn,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

// text-policy's JSON string writer, which it keeps out of its public API.
#[allow(dead_code)]
#[path = "../../text-policy/src/json.rs"]
mod jcs;
mod json;

use std::alloc::{Layout, alloc, dealloc};
use std::fmt::{self, Write as _};
use std::mem::{align_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::slice;

use text_policy::{
    Action, BomMode, BuildError, Edition, Evaluation, Input, LimitBounds, OperationError, Options,
    Outcome, PackId, PackSet, Policy, PolicyBuilder, PolicyStringErrorKind, PresetId, RefusalClass,
    RepairConflictCause, Repertoire, ReportOptions, Resource, RuleId, Unit,
};

use json::{
    FallibleString, Sink, serialize_editions_json, serialize_ledger_json, serialize_refusal_json,
    serialize_report_json, serialize_scripts_json,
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
pub const TP_STATUS_INPUT_TOO_LARGE: TpStatus = 7;
pub const TP_STATUS_OUTPUT_CAPACITY: TpStatus = 8;
pub const TP_STATUS_STORAGE_CAPACITY: TpStatus = 9;

pub type TpOutcome = u32;
pub const TP_OUTCOME_INVALID: TpOutcome = 0;
pub const TP_OUTCOME_PASS: TpOutcome = 1;
pub const TP_OUTCOME_REFUSE: TpOutcome = 2;

pub type TpEncoding = u32;
pub const TP_ENCODING_UTF8: TpEncoding = 1;
pub const TP_ENCODING_UTF16_NATIVE: TpEncoding = 2;
pub const TP_ENCODING_UTF16_LE: TpEncoding = 3;
pub const TP_ENCODING_UTF16_BE: TpEncoding = 4;

pub type TpRefusalClass = u32;
pub const TP_REFUSAL_NONE: TpRefusalClass = 0;
pub const TP_REFUSAL_INVALID_ENCODING: TpRefusalClass = 1;
pub const TP_REFUSAL_RULE: TpRefusalClass = 2;
pub const TP_REFUSAL_STILL_MATCHES: TpRefusalClass = 3;
pub const TP_REFUSAL_REPAIR_CONFLICT: TpRefusalClass = 4;
pub const TP_REFUSAL_MAX_LIMIT: TpRefusalClass = 5;
pub const TP_REFUSAL_MIN_LIMIT: TpRefusalClass = 6;

pub type TpAction = u32;
pub const TP_ACTION_PERMIT: TpAction = 1;
pub const TP_ACTION_REJECT: TpAction = 2;
pub const TP_ACTION_REPAIR: TpAction = 3;

pub type TpUnit = u32;
pub const TP_UNIT_BYTES: TpUnit = 1;
pub const TP_UNIT_SCALARS: TpUnit = 2;
pub const TP_UNIT_UTF16: TpUnit = 3;
pub const TP_UNIT_GRAPHEMES: TpUnit = 4;

pub type TpBom = u32;
pub const TP_BOM_TEXT: TpBom = 1;
pub const TP_BOM_STRIP: TpBom = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct tp_options_t {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub storage_bytes: u64,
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

/// Opaque immutable policy handle (`Send + Sync`).
pub struct TpPolicy {
    policy: Policy,
}

/// Opaque single-owner policy builder handle.
pub struct TpPolicyBuilder {
    builder: PolicyBuilder,
    /// The packs added so far while the repertoire is a set of packs.
    packs: Option<PackSet>,
}

impl TpPolicyBuilder {
    fn set(&mut self, f: impl FnOnce(PolicyBuilder) -> PolicyBuilder) {
        self.builder = f(self.builder.clone());
    }
}

/// Opaque single-owner evaluation result handle.
pub struct TpEvaluation {
    eval: Evaluation<'static>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TpPolicy>();
    assert!(size_of::<tp_options_t>() == 24);
    assert!(size_of::<tp_report_options_t>() == 12);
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

/// Write the JSON that `write` produces into the caller's buffer and its length into `*out_len`.
/// A first pass only counts bytes; the second writes them once the buffer is known to hold them
/// all. A too-small buffer gets `TP_STATUS_BUFFER_TOO_SMALL` and no bytes, and no allocation the
/// size of the JSON is made either way.
///
/// # Safety
/// `out_len` must be `NULL` or writable, and `out_buf` writable for `out_cap` bytes when
/// `out_cap > 0`.
unsafe fn write_json(
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
    write: impl Fn(&mut Sink<'_>) -> fmt::Result,
) -> TpStatus {
    if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
        return status;
    }
    // SAFETY: `out_len` was checked non-null above and caller guarantees valid writable `usize`.
    unsafe {
        *out_len = 0;
    }
    let mut counter = Sink::counter();
    if write(&mut counter).is_err() {
        return TP_STATUS_ALLOCATION_FAILED;
    }
    let needed = counter.len();
    // SAFETY: As above.
    unsafe {
        *out_len = needed;
    }
    if out_cap < needed {
        return TP_STATUS_BUFFER_TOO_SMALL;
    }
    if needed == 0 {
        return TP_STATUS_OK;
    }
    // SAFETY: `out_buf` is non-null (since `out_cap >= needed > 0`) and the caller guarantees it
    // is writable for `out_cap >= needed` bytes that nothing else references during the call.
    let buf = unsafe { slice::from_raw_parts_mut(out_buf, needed) };
    let mut sink = Sink::buffer(buf);
    match write(&mut sink) {
        Ok(()) if sink.len() == needed => TP_STATUS_OK,
        _ => TP_STATUS_INTERNAL_ERROR,
    }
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

fn options_from_ffi(raw: &tp_options_t) -> Options {
    Options::for_max_input(raw.input_bytes)
        .with_output_bytes(raw.output_bytes)
        .with_storage_bytes(raw.storage_bytes)
}

fn operation_status(err: OperationError) -> TpStatus {
    match err {
        OperationError::InputTooLarge { .. } => TP_STATUS_INPUT_TOO_LARGE,
        OperationError::Capacity {
            resource: Resource::Output,
            ..
        } => TP_STATUS_OUTPUT_CAPACITY,
        OperationError::Capacity {
            resource: Resource::Storage,
            ..
        } => TP_STATUS_STORAGE_CAPACITY,
        OperationError::AllocationFailed => TP_STATUS_ALLOCATION_FAILED,
        _ => TP_STATUS_INTERNAL_ERROR,
    }
}

fn report_from_ffi(raw: &tp_report_options_t) -> ReportOptions {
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

fn evaluate_input(
    policy: &TpPolicy,
    input: Input<'_>,
    options: &tp_options_t,
    report: Option<&tp_report_options_t>,
) -> Result<*mut TpEvaluation, TpStatus> {
    let report = report.map_or_else(ReportOptions::default, report_from_ffi);
    let eval = policy
        .policy
        .evaluate_with_options(input, options_from_ffi(options), &report)
        .map_err(operation_status)?;
    let owned = eval.try_into_owned().map_err(operation_status)?;
    try_box(TpEvaluation { eval: owned }).ok_or(TP_STATUS_ALLOCATION_FAILED)
}

/// Return the ABI version implemented by this library.
#[unsafe(no_mangle)]
pub extern "C" fn tp_abi_version() -> u32 {
    TP_ABI_VERSION
}

/// Write a canonical JSON array of the editions this build installs, oldest first, into `out_buf`.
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
        // SAFETY: Pointer validity upheld by the caller.
        unsafe { write_json(out_buf, out_cap, out_len, serialize_editions_json) }
    })
}

/// Populate `out_options` with the default caps for inputs up to `max_input_bytes`.
///
/// # Safety
/// `out_options` must be non-null and aligned/writable for `tp_options_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_options_for_max_input(
    max_input_bytes: u64,
    out_options: *mut tp_options_t,
) -> TpStatus {
    run_status_ffi(|| {
        if out_options.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        let options = Options::for_max_input(max_input_bytes);
        let raw = tp_options_t {
            input_bytes: options.input_bytes(),
            output_bytes: options.output_bytes(),
            storage_bytes: options.storage_bytes(),
        };
        // SAFETY: `out_options` is non-null and caller guarantees valid writable storage.
        unsafe {
            out_options.write(raw);
        }
        TP_STATUS_OK
    })
}

/// Populate `out_report` with default report options.
///
/// # Safety
/// `out_report` must be non-null and aligned/writable for `tp_report_options_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_report_options_default(
    out_report: *mut tp_report_options_t,
) -> TpStatus {
    run_status_ffi(|| {
        if out_report.is_null() {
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
        // SAFETY: `out_report` is non-null and caller guarantees valid writable storage.
        unsafe {
            out_report.write(defaults);
        }
        TP_STATUS_OK
    })
}

/// Clear `*err_len` and `*out_policy` and check the diagnostic buffer, as every call that makes a
/// policy does first.
///
/// # Safety
/// If non-null, `out_policy` and `err_len` must be writable.
unsafe fn begin_policy_output(
    out_policy: *mut *mut TpPolicy,
    err_buf: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> Result<(), TpStatus> {
    if !err_len.is_null() {
        // SAFETY: `err_len` is non-null and caller guarantees a valid writable `usize`.
        unsafe {
            *err_len = 0;
        }
    }
    if out_policy.is_null() {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    // SAFETY: `out_policy` is non-null and caller guarantees a valid writable pointer slot.
    unsafe {
        *out_policy = ptr::null_mut();
    }
    if err_buf.is_null() && err_cap > 0 {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    Ok(())
}

/// Parse a pinned `tp1:` policy string. A short form is refused.
///
/// # Safety
/// - `out_policy` must be non-null and writable.
/// - If `str_len > 0`, `str_ptr` must be non-null and valid for `str_len` bytes.
/// - If `err_len` is non-null, it must be writable.
/// - If `err_cap > 0`, `err_buf` must be non-null and writable for `err_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_parse(
    str_ptr: *const u8,
    str_len: usize,
    out_policy: *mut *mut TpPolicy,
    err_buf: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_policy_output(out_policy, err_buf, err_cap, err_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `str_ptr` is valid for `str_len` bytes when `str_len > 0`.
        let Some(bytes) = (unsafe { slice_from_raw_bytes(str_ptr, str_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        match Policy::parse(bytes) {
            // SAFETY: `out_policy` is non-null and writable.
            Ok(policy) => unsafe { store_policy(policy, out_policy) },
            Err(err) if err.kind() == PolicyStringErrorKind::AllocationFailed => {
                TP_STATUS_ALLOCATION_FAILED
            }
            // SAFETY: `err_buf`/`err_len` validity upheld by caller and checked above.
            Err(err) => unsafe { policy_error(&err, err_buf, err_cap, err_len) },
        }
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
    // SAFETY: Upheld by the caller.
    unsafe {
        write_diagnostic(msg.as_str(), err_buf, err_cap, err_len);
    }
    TP_STATUS_POLICY_ERROR
}

/// Box a policy into a handle.
///
/// # Safety
/// `out_policy` must be non-null and writable.
unsafe fn store_policy(policy: Policy, out_policy: *mut *mut TpPolicy) -> TpStatus {
    let Some(handle) = try_box(TpPolicy { policy }) else {
        return TP_STATUS_ALLOCATION_FAILED;
    };
    // SAFETY: Upheld by the caller.
    unsafe {
        *out_policy = handle;
    }
    TP_STATUS_OK
}

/// Free a policy handle (`NULL` is a safe no-op).
///
/// # Safety
/// `policy` must either be `NULL` or a handle returned by `tp_policy_parse` or
/// `tp_policy_builder_build` that has not already been freed and has no active concurrent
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

/// Borrow the pinned `tp1:` policy string of `policy`.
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
        let bytes = policy_ref.policy.as_str().as_bytes();
        // SAFETY: `out_ptr` and `out_len` are non-null and writable.
        unsafe {
            *out_ptr = bytes.as_ptr();
            *out_len = bytes.len();
        }
        TP_STATUS_OK
    })
}

/// The ID at `id_ptr`/`id_len` as `from_id` reads it, or `TP_STATUS_UNSUPPORTED` when it names
/// nothing this build knows.
///
/// # Safety
/// If `id_len > 0`, `id_ptr` must be non-null and valid for `id_len` bytes.
unsafe fn id_from_raw<T>(
    id_ptr: *const u8,
    id_len: usize,
    from_id: impl FnOnce(&str) -> Option<T>,
) -> Result<T, TpStatus> {
    // SAFETY: Caller guarantees `id_ptr` is valid for `id_len` bytes when nonzero.
    let bytes =
        unsafe { slice_from_raw_bytes(id_ptr, id_len) }.ok_or(TP_STATUS_INVALID_ARGUMENT)?;
    std::str::from_utf8(bytes)
        .ok()
        .and_then(from_id)
        .ok_or(TP_STATUS_UNSUPPORTED)
}

/// Run `f` on the live builder behind `builder`; `NULL` gives `TP_STATUS_INVALID_ARGUMENT`.
///
/// # Safety
/// `builder` must be `NULL` or a live builder handle that no other call uses concurrently.
unsafe fn with_builder(
    builder: *mut TpPolicyBuilder,
    f: impl FnOnce(&mut TpPolicyBuilder) -> Result<(), TpStatus>,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        let Some(builder) = (unsafe { builder.as_mut() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        match f(builder) {
            Ok(()) => TP_STATUS_OK,
            Err(status) => status,
        }
    })
}

/// Start a policy builder under the installed edition named by `edition_ptr`/`edition_len`, with
/// no rules, no repertoire, no limits and the BOM treated as text.
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `out_builder` must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_new(
    edition_ptr: *const u8,
    edition_len: usize,
    out_builder: *mut *mut TpPolicyBuilder,
) -> TpStatus {
    run_status_ffi(|| {
        if out_builder.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out_builder` is non-null and caller guarantees a valid writable pointer slot.
        unsafe {
            *out_builder = ptr::null_mut();
        }
        // SAFETY: Caller guarantees the edition ID bytes are valid.
        let edition = match unsafe { id_from_raw(edition_ptr, edition_len, Edition::from_id) } {
            Ok(edition) => edition,
            Err(status) => return status,
        };
        let Some(handle) = try_box(TpPolicyBuilder {
            builder: PolicyBuilder::new(edition),
            packs: None,
        }) else {
            return TP_STATUS_ALLOCATION_FAILED;
        };
        // SAFETY: `out_builder` is non-null and writable.
        unsafe {
            *out_builder = handle;
        }
        TP_STATUS_OK
    })
}

/// Replace the builder's rule map with the expansion of the preset named by
/// `preset_ptr`/`preset_len`.
///
/// # Safety
/// - `builder` must be a live builder handle that no other call uses concurrently.
/// - If `preset_len > 0`, `preset_ptr` must be non-null and valid for `preset_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_preset(
    builder: *mut TpPolicyBuilder,
    preset_ptr: *const u8,
    preset_len: usize,
) -> TpStatus {
    // SAFETY: Caller guarantees the preset ID bytes are valid.
    let preset = unsafe { id_from_raw(preset_ptr, preset_len, PresetId::from_id) };
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let preset = preset?;
            builder.set(|b| b.preset(preset));
            Ok(())
        })
    }
}

/// Set the action of the rule named by `rule_ptr`/`rule_len`. `TP_ACTION_PERMIT` removes the rule.
///
/// # Safety
/// - `builder` must be a live builder handle that no other call uses concurrently.
/// - If `rule_len > 0`, `rule_ptr` must be non-null and valid for `rule_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_action(
    builder: *mut TpPolicyBuilder,
    rule_ptr: *const u8,
    rule_len: usize,
    action: TpAction,
) -> TpStatus {
    // SAFETY: Caller guarantees the rule ID bytes are valid.
    let rule = unsafe { id_from_raw(rule_ptr, rule_len, RuleId::from_id) };
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let action = match action {
                TP_ACTION_PERMIT => Action::Permit,
                TP_ACTION_REJECT => Action::Reject,
                TP_ACTION_REPAIR => Action::Repair,
                _ => return Err(TP_STATUS_INVALID_ARGUMENT),
            };
            let rule = rule?;
            builder.set(|b| b.action(rule, action));
            Ok(())
        })
    }
}

/// Make the repertoire unrestricted.
///
/// # Safety
/// `builder` must be a live builder handle that no other call uses concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_repertoire_any(
    builder: *mut TpPolicyBuilder,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            builder.packs = None;
            builder.set(|b| b.repertoire(Repertoire::unrestricted()));
            Ok(())
        })
    }
}

/// Add the pack named by `pack_ptr`/`pack_len` to the repertoire. The first pack replaces an
/// unrestricted repertoire.
///
/// # Safety
/// - `builder` must be a live builder handle that no other call uses concurrently.
/// - If `pack_len > 0`, `pack_ptr` must be non-null and valid for `pack_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_repertoire_pack(
    builder: *mut TpPolicyBuilder,
    pack_ptr: *const u8,
    pack_len: usize,
) -> TpStatus {
    // SAFETY: Caller guarantees the pack ID bytes are valid.
    let pack = unsafe { id_from_raw(pack_ptr, pack_len, PackId::from_id) };
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let pack = pack?;
            let packs = match builder.packs {
                Some(mut packs) => {
                    packs.insert(pack);
                    packs
                }
                None => PackSet::single(pack),
            };
            builder.packs = Some(packs);
            builder.set(|b| b.repertoire(Repertoire::packs(packs)));
            Ok(())
        })
    }
}

/// Set the inclusive bounds for `unit`: `min` when `has_min != 0` and `max` when `has_max != 0`.
/// Neither removes the limit.
///
/// # Safety
/// `builder` must be a live builder handle that no other call uses concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_limit(
    builder: *mut TpPolicyBuilder,
    unit: TpUnit,
    has_min: u8,
    min: u64,
    has_max: u8,
    max: u64,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let unit = match unit {
                TP_UNIT_BYTES => Unit::Bytes,
                TP_UNIT_SCALARS => Unit::Scalars,
                TP_UNIT_UTF16 => Unit::Utf16Units,
                TP_UNIT_GRAPHEMES => Unit::Graphemes,
                _ => return Err(TP_STATUS_INVALID_ARGUMENT),
            };
            let bounds = LimitBounds {
                min: (has_min != 0).then_some(min),
                max: (has_max != 0).then_some(max),
            };
            builder.set(|b| b.limit(unit, bounds));
            Ok(())
        })
    }
}

/// Set byte-order-mark handling: `TP_BOM_TEXT` keeps a leading U+FEFF as text, `TP_BOM_STRIP`
/// removes an exact initial signature of the declared encoding.
///
/// # Safety
/// `builder` must be a live builder handle that no other call uses concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_bom(
    builder: *mut TpPolicyBuilder,
    bom: TpBom,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let bom = match bom {
                TP_BOM_TEXT => BomMode::Text,
                TP_BOM_STRIP => BomMode::StripEncodedSignature,
                _ => return Err(TP_STATUS_INVALID_ARGUMENT),
            };
            builder.set(|b| b.bom(bom));
            Ok(())
        })
    }
}

/// Build a policy from the builder's settings. The builder stays usable and owned by the caller.
///
/// # Safety
/// - `builder` must be a live builder handle that no other call uses concurrently.
/// - `out_policy` must be non-null and writable.
/// - If `err_len` is non-null, it must be writable.
/// - If `err_cap > 0`, `err_buf` must be non-null and writable for `err_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_build(
    builder: *const TpPolicyBuilder,
    out_policy: *mut *mut TpPolicy,
    err_buf: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_policy_output(out_policy, err_buf, err_cap, err_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `builder` is `NULL` or a live builder handle.
        let Some(builder) = (unsafe { builder.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        match builder.builder.clone().build() {
            // SAFETY: `out_policy` is non-null and writable.
            Ok(policy) => unsafe { store_policy(policy, out_policy) },
            Err(BuildError::AllocationFailed) => TP_STATUS_ALLOCATION_FAILED,
            // SAFETY: `err_buf`/`err_len` validity upheld by caller and checked above.
            Err(err) => unsafe { policy_error(&err, err_buf, err_cap, err_len) },
        }
    })
}

/// Free a policy builder handle (`NULL` is a safe no-op).
///
/// # Safety
/// `builder` must either be `NULL` or a handle returned by `tp_policy_builder_new` that has not
/// already been freed and that no other call uses concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_free(builder: *mut TpPolicyBuilder) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees unique ownership of `builder` or `NULL`.
        unsafe {
            free_boxed(builder);
        }
    }));
}

/// Evaluate raw encoded bytes under `policy` within the caps in `options`.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - `out_eval` must be non-null and writable.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - If `report` is non-null, it must be valid for reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluate_bytes(
    policy: *const TpPolicy,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    options: *const tp_options_t,
    report: *const tp_report_options_t,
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
        if policy.is_null() || options.is_null() {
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
        // SAFETY: `policy`, `options`, and non-null `report` are valid for reads for this call.
        let (policy_ref, options_ref, report_ref) =
            unsafe { (&*policy, &*options, report.as_ref()) };
        match evaluate_input(policy_ref, input, options_ref, report_ref) {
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

/// Evaluate native-endian UTF-16 code units under `policy` within the caps in `options`.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - `out_eval` must be non-null and writable.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - If `report` is non-null, it must be valid for reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_evaluate_utf16(
    policy: *const TpPolicy,
    units_ptr: *const u16,
    units_len: usize,
    options: *const tp_options_t,
    report: *const tp_report_options_t,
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
        if policy.is_null() || options.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: Caller guarantees `units_ptr` is aligned and valid for `units_len` units when `units_len > 0`.
        let Some(units) = (unsafe { slice_from_raw_u16(units_ptr, units_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: `policy`, `options`, and non-null `report` are valid for reads for this call.
        let (policy_ref, options_ref, report_ref) =
            unsafe { (&*policy, &*options, report.as_ref()) };
        match evaluate_input(
            policy_ref,
            Input::Utf16Units(units),
            options_ref,
            report_ref,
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

/// # Safety
/// `out_len` must be non-null and writable, and `out_buf` writable for `out_cap` bytes when
/// `out_cap > 0`.
unsafe fn write_scripts(
    edition: Edition,
    input: Input<'_>,
    options: &tp_options_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        *out_len = 0;
    }
    let outcome = match text_policy::scripts_present(edition, input, options_from_ffi(options)) {
        Ok(outcome) => outcome,
        Err(err) => return operation_status(err),
    };
    // SAFETY: Upheld by the caller.
    unsafe {
        write_json(out_buf, out_cap, out_len, |sink| {
            serialize_scripts_json(sink, edition, &outcome)
        })
    }
}

/// Write canonical JSON counting the scripts that encoded `input` uses under the installed
/// edition `edition`, within the caps in `options`. An edition this build does not install
/// returns `TP_STATUS_UNSUPPORTED`.
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `options` must be non-null and valid for reads.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_scripts_bytes(
    edition_ptr: *const u8,
    edition_len: usize,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    options: *const tp_options_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if options.is_null() {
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
        // SAFETY: Caller guarantees the edition ID bytes are valid.
        let edition = match unsafe { id_from_raw(edition_ptr, edition_len, Edition::from_id) } {
            Ok(edition) => edition,
            Err(status) => return status,
        };
        // SAFETY: `options` is non-null and valid for reads for this call; the output pointers
        // were validated above.
        unsafe { write_scripts(edition, input, &*options, out_buf, out_cap, out_len) }
    })
}

/// Write canonical JSON counting the scripts that native-endian UTF-16 `units` use under the
/// installed edition `edition`, within the caps in `options`, as in [`tp_scripts_bytes`].
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `options` must be non-null and valid for reads.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_scripts_utf16(
    edition_ptr: *const u8,
    edition_len: usize,
    units_ptr: *const u16,
    units_len: usize,
    options: *const tp_options_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if options.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        if let Err(status) = validate_out_buf(out_buf, out_cap, out_len) {
            return status;
        }
        // SAFETY: Caller guarantees `units_ptr` is aligned and valid for `units_len` units when `units_len > 0`.
        let Some(units) = (unsafe { slice_from_raw_u16(units_ptr, units_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: Caller guarantees the edition ID bytes are valid.
        let edition = match unsafe { id_from_raw(edition_ptr, edition_len, Edition::from_id) } {
            Ok(edition) => edition,
            Err(status) => return status,
        };
        // SAFETY: `options` is non-null and valid for reads for this call; the output pointers
        // were validated above.
        unsafe {
            write_scripts(
                edition,
                Input::Utf16Units(units),
                &*options,
                out_buf,
                out_cap,
                out_len,
            )
        }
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
        }
    }))
    .unwrap_or(TP_OUTCOME_INVALID)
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
            Outcome::Pass(_) => TP_REFUSAL_NONE,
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
        let Outcome::Refuse(refused) = eval_ref.eval.outcome() else {
            // SAFETY: `out_len` is non-null and writable.
            unsafe {
                *out_len = 0;
            }
            return TP_STATUS_UNSUPPORTED;
        };
        let mut message = FallibleString::new();
        if write!(
            message,
            "{}",
            refused.reason().describe(eval_ref.eval.edition())
        )
        .is_err()
        {
            return TP_STATUS_ALLOCATION_FAILED;
        }
        // SAFETY: `out_buf`/`out_len` validity checked above and upheld by caller.
        unsafe {
            write_json(out_buf, out_cap, out_len, |sink| {
                serialize_refusal_json(sink, &eval_ref.eval, refused, message.as_str())
            })
        }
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
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        // SAFETY: `out_buf`/`out_len` validity upheld by caller.
        unsafe {
            write_json(out_buf, out_cap, out_len, |sink| {
                serialize_ledger_json(sink, eval_ref.eval.ledger())
            })
        }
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
        // SAFETY: `eval` is non-null and caller guarantees it points to a live `TpEvaluation`.
        let eval_ref = unsafe { &*eval };
        // SAFETY: `out_buf`/`out_len` validity upheld by caller.
        unsafe {
            write_json(out_buf, out_cap, out_len, |sink| {
                serialize_report_json(sink, &eval_ref.eval)
            })
        }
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
