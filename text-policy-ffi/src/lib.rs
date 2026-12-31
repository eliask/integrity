//! C ABI and WebAssembly exports for `text-policy`. Admission is the stable ABI, whose major and
//! minor versions [`TP_ABI_VERSION`] packs: a minor release only adds. Findings, inspection,
//! review, cleaning, the one-call check, scalar names and batch admission are experimental: a
//! native library exports none of them, and a caller reaches them through the exact-version
//! function table that the stable [`tp_experimental_api`] returns, or `NULL` when the library has
//! no such tier.
//! A WebAssembly module also exports them by name, since JavaScript calls exports, not C
//! function pointers. Inspection results also carry the inspection format tag. Every JSON document
//! is record JSON, as the header defines it: RFC 8785's form, except that each character of the
//! output-safety set that comes from the input is a lowercase `\uXXXX` escape.
#![allow(unsafe_code)]
#![deny(
    unsafe_op_in_unsafe_fn,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod json;
// The JSON form of the admission and inspection records, shared with the inspector and the
// debugger.
#[allow(dead_code)]
#[path = "../../text-policy/src/records.rs"]
mod records;

use std::alloc::{Layout, alloc, dealloc};
use std::ffi::{CStr, c_char, c_void};
use std::fmt::{self, Write as _};
use std::mem::{align_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::slice;

#[cfg(feature = "experimental")]
use text_policy::EncodingFailure;
#[cfg(feature = "experimental")]
use text_policy::IngressInfo;
use text_policy::catalogue;
#[cfg(feature = "experimental")]
use text_policy::changes::{self as change_view, Changes, ChangesError};
#[cfg(feature = "experimental")]
use text_policy::describe::DescribeError;
#[cfg(feature = "experimental")]
use text_policy::inspection::review::{self as review_tier, Medium, ReviewOutcome, ReviewRequest};
#[cfg(feature = "experimental")]
use text_policy::inspection::{
    self, DetailRequest, FeatureSelection, INSPECTION_FORMAT, InspectionOutcome, InspectionRequest,
};
#[cfg(feature = "experimental")]
use text_policy::transform::{
    self as cleaning, RECIPE_PREFIX, Recipe, RecipeError, TransformError,
};
use text_policy::{
    Action, Admission, BomMode, BuildError, CheckPoint, Edition, Input, LimitBounds, Location,
    OffsetUnit, OperationError, Options, PackId, PackSet, Policy, PolicyBuilder,
    PolicyStringErrorKind, PresetId, Reason, Repertoire, Resource, RuleId, ScalarSet,
    SourceEncoding, Unit, Violation,
};

use json::Sink;
#[cfg(feature = "experimental")]
use json::{InputOffsets, InputUnit};
use records::Style;

/// The stable admission ABI's major version: a library of another major version is not this ABI.
pub const TP_ABI_VERSION_MAJOR: u32 = 1;
/// The stable admission ABI's minor version: a later minor only adds symbols, constants, struct
/// members at the end and record members.
pub const TP_ABI_VERSION_MINOR: u32 = 0;
/// Both, as `tp_abi_version()` returns them: the major in the high 16 bits, the minor in the low.
pub const TP_ABI_VERSION: u32 = (TP_ABI_VERSION_MAJOR << 16) | TP_ABI_VERSION_MINOR;

/// The experimental tier this library implements: [`tp_experimental_v7_t`], with the exact
/// layouts of [`tp_inspection_request_t`] and [`tp_finding_t`]. Inspection results' meaning is
/// the inspection format tag's.
#[cfg(feature = "experimental")]
const EXPERIMENTAL_TIER: u32 = 7;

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

pub type TpInspectionOutcome = u32;
pub const TP_INSPECTION_INVALID: TpInspectionOutcome = 0;
pub const TP_INSPECTION_COMPLETE: TpInspectionOutcome = 1;
pub const TP_INSPECTION_INVALID_ENCODING: TpInspectionOutcome = 2;

/// Where a reviewed text came from, which decides what a leading U+FEFF is.
pub type TpMedium = u32;
/// A file: a leading U+FEFF is its encoding signature, described as layout.
pub const TP_MEDIUM_FILE: TpMedium = 1;
/// A copied or typed string: a leading U+FEFF is hidden spacing, a warning.
pub const TP_MEDIUM_STRING: TpMedium = 2;

pub type TpReviewOutcome = u32;
/// No review: the handle is `NULL`.
pub const TP_REVIEW_INVALID: TpReviewOutcome = 0;
/// A completed review with no warning.
pub const TP_REVIEW_CLEAR: TpReviewOutcome = 1;
/// A completed review with at least one warning.
pub const TP_REVIEW_ATTENTION: TpReviewOutcome = 2;
/// The input is malformed in its encoding; nothing was classified.
pub const TP_REVIEW_INVALID_ENCODING: TpReviewOutcome = 3;

/// The outcome of a transform or a cleaning: the recipe ran, or nothing ran because the input is
/// malformed.
pub type TpCleaningOutcome = u32;
/// No result: a `NULL` handle.
pub const TP_CLEANING_INVALID: TpCleaningOutcome = 0;
/// The recipe ran: a proposed text, its changes and history, and for a cleaning its admission.
pub const TP_CLEANING_COMPLETE: TpCleaningOutcome = 1;
/// The input is malformed in its encoding, so nothing ran and nothing was replaced.
pub const TP_CLEANING_INVALID_ENCODING: TpCleaningOutcome = 2;

pub type TpEncoding = u32;
pub const TP_ENCODING_UTF8: TpEncoding = 1;
pub const TP_ENCODING_UTF16_NATIVE: TpEncoding = 2;
pub const TP_ENCODING_UTF16_LE: TpEncoding = 3;
pub const TP_ENCODING_UTF16_BE: TpEncoding = 4;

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

pub type TpPolicyErrorKind = u32;
pub const TP_POLICY_ERROR_INVALID_SYNTAX: TpPolicyErrorKind = 1;
pub const TP_POLICY_ERROR_UNSUPPORTED_VERSION: TpPolicyErrorKind = 2;
pub const TP_POLICY_ERROR_UNSUPPORTED_EDITION: TpPolicyErrorKind = 3;
pub const TP_POLICY_ERROR_UNKNOWN_ID: TpPolicyErrorKind = 4;
pub const TP_POLICY_ERROR_DUPLICATE: TpPolicyErrorKind = 5;
pub const TP_POLICY_ERROR_REDUNDANT_SETTING: TpPolicyErrorKind = 6;
pub const TP_POLICY_ERROR_NONCANONICAL: TpPolicyErrorKind = 7;
pub const TP_POLICY_ERROR_CHECKSUM_MISMATCH: TpPolicyErrorKind = 8;
pub const TP_POLICY_ERROR_UNEXPECTED_CHECKSUM: TpPolicyErrorKind = 9;
pub const TP_POLICY_ERROR_NO_REPAIR: TpPolicyErrorKind = 10;
pub const TP_POLICY_ERROR_CONFLICTING_LIMITS: TpPolicyErrorKind = 11;
pub const TP_POLICY_ERROR_INTEGER_OUT_OF_RANGE: TpPolicyErrorKind = 12;
pub const TP_POLICY_ERROR_FEATURE_DISABLED: TpPolicyErrorKind = 13;
pub const TP_POLICY_ERROR_INVALID_REPERTOIRE_SCALAR: TpPolicyErrorKind = 14;

pub type TpLocationKind = u32;
pub const TP_LOCATION_EXACT: TpLocationKind = 1;
pub const TP_LOCATION_DISJOINT: TpLocationKind = 2;
pub const TP_LOCATION_COVERING: TpLocationKind = 3;
pub const TP_LOCATION_WHOLE_FIELD: TpLocationKind = 4;

pub type TpReasonKind = u32;
pub const TP_REASON_RULE: TpReasonKind = 1;
pub const TP_REASON_REPERTOIRE: TpReasonKind = 2;
pub const TP_REASON_REPAIR_CONFLICT: TpReasonKind = 3;
pub const TP_REASON_LIMIT: TpReasonKind = 4;
pub const TP_REASON_INVALID_ENCODING: TpReasonKind = 5;

/// `tp_violation_t.scalar` and `tp_finding_t.scalar` when no single character is involved.
pub const TP_SCALAR_NONE: u32 = 4294967295;

/// The checks `tp_admission_checks_not_run()` reports, one bit each.
pub type TpChecks = u32;
pub const TP_CHECK_REPAIRS: TpChecks = 1;
pub const TP_CHECK_RULES: TpChecks = 2;
pub const TP_CHECK_NORMALIZATION: TpChecks = 4;
pub const TP_CHECK_LIMITS: TpChecks = 8;

/// The stage a refusal failed at, as `tp_admission_refusal_info()` gives it, in the order
/// admission runs them.
pub type TpStage = u32;
pub const TP_STAGE_INGRESS: TpStage = 1;
pub const TP_STAGE_REPAIR: TpStage = 2;
pub const TP_STAGE_CANDIDATE: TpStage = 3;
pub const TP_STAGE_OUTPUT: TpStage = 4;

/// The unit a refusal's input locations count: bytes of a byte input, or code units of a native
/// UTF-16 one.
pub type TpOffsetUnit = u32;
pub const TP_OFFSET_UNIT_BYTES: TpOffsetUnit = 1;
pub const TP_OFFSET_UNIT_UTF16: TpOffsetUnit = 2;

/// The caps of one call. Every caller-visible struct starts with its `size`, which the caller sets
/// to `sizeof` the struct it was compiled with (`TP_OPTIONS_INIT` and the other init macros do),
/// so a later minor version can add members at the end.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_options_t {
    pub size: u32,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub storage_bytes: u64,
}

impl Default for tp_options_t {
    fn default() -> Self {
        Self {
            size: size_u32::<Self>(),
            input_bytes: 0,
            output_bytes: 0,
            storage_bytes: 0,
        }
    }
}

/// A refused policy string: the kind of defect and its byte range, and the byte range of the
/// edition the string names when the reader got that far (`edition_start == edition_end`
/// otherwise).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_policy_error_t {
    pub size: u32,
    pub kind: TpPolicyErrorKind,
    pub start: u64,
    pub end: u64,
    pub edition_start: u64,
    pub edition_end: u64,
}

impl Default for tp_policy_error_t {
    fn default() -> Self {
        Self {
            size: size_u32::<Self>(),
            kind: 0,
            start: 0,
            end: 0,
            edition_start: 0,
            edition_end: 0,
        }
    }
}

/// One violation of a refusal: where it is, why, the rule it names, the catalogue ID of its
/// reason and the character it matched, and a limit's `TP_UNIT_` constant, its bound and the
/// repaired text's length in that unit, 0 for every other reason.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_violation_t {
    pub size: u32,
    pub location: TpLocationKind,
    pub reason: TpReasonKind,
    pub scalar: u32,
    pub start: u64,
    pub end: u64,
    pub rule: *const u8,
    pub rule_len: usize,
    pub reason_id: *const u8,
    pub reason_id_len: usize,
    pub unit: TpUnit,
    pub bound: u64,
    pub actual: u64,
}

impl Default for tp_violation_t {
    fn default() -> Self {
        Self {
            size: size_u32::<Self>(),
            location: 0,
            reason: 0,
            scalar: TP_SCALAR_NONE,
            start: 0,
            end: 0,
            rule: ptr::null(),
            rule_len: 0,
            reason_id: ptr::null(),
            reason_id_len: 0,
            unit: 0,
            bound: 0,
            actual: 0,
        }
    }
}

/// Experimental: everything a refusal found at one location. Its layout is exact for the tier,
/// with no `size`: a tier that changes it is a new tier.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_finding_t {
    pub location: TpLocationKind,
    pub start: u64,
    pub end: u64,
    pub scalar: u32,
    pub reasons: u32,
    pub edited_location: TpLocationKind,
    pub edited_scalar: u32,
    pub edited_start: u64,
    pub edited_end: u64,
}

impl Default for tp_finding_t {
    fn default() -> Self {
        Self {
            location: 0,
            start: 0,
            end: 0,
            scalar: TP_SCALAR_NONE,
            reasons: 0,
            edited_location: 0,
            edited_scalar: TP_SCALAR_NONE,
            edited_start: 0,
            edited_end: 0,
        }
    }
}

/// An optional secondary diagnostic: English words about why a call failed, which the caller
/// may show. The caller sets `size`, `buf` and `cap`; the library sets `status` and `len` as
/// every text writer does, without changing the call's own status.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_diagnostic_t {
    pub size: u32,
    pub status: TpStatus,
    pub buf: *mut u8,
    pub cap: usize,
    pub len: usize,
}

impl Default for tp_diagnostic_t {
    fn default() -> Self {
        Self {
            size: size_u32::<Self>(),
            status: TP_STATUS_OK,
            buf: ptr::null_mut(),
            cap: 0,
            len: 0,
        }
    }
}

/// What a refusal is, without JSON: how many violations `tp_admission_violation()` reads and
/// how many there are in all, the stage that failed, the repair pass's rule for a repair stage,
/// the input's encoding and offset unit, in which every location counts, and the length in that
/// unit of the byte-order mark ingress consumed, which every location counts too.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_refusal_info_t {
    pub size: u32,
    pub stage: TpStage,
    pub kept: usize,
    pub total: u64,
    pub repair_rule: *const u8,
    pub repair_rule_len: usize,
    pub encoding: TpEncoding,
    pub offset_unit: TpOffsetUnit,
    pub signature_len: u64,
}

impl Default for tp_refusal_info_t {
    fn default() -> Self {
        Self {
            size: size_u32::<Self>(),
            stage: 0,
            kept: 0,
            total: 0,
            repair_rule: ptr::null(),
            repair_rule_len: 0,
            encoding: 0,
            offset_unit: 0,
            signature_len: 0,
        }
    }
}

/// `size_of::<T>()` for a caller-visible struct, which is far below `u32::MAX`.
#[allow(clippy::cast_possible_truncation)]
const fn size_u32<T>() -> u32 {
    size_of::<T>() as u32
}

/// The size of each growable struct in ABI 1.0, the first publication: the smallest `size` a
/// caller can give. A member a later minor version adds leaves these as they are.
const OPTIONS_SIZE_1_0: usize = 32;
const POLICY_ERROR_SIZE_1_0: usize = 40;
/// Its members to `reason_id_len`, then a limit's unit, padded to 8 bytes, its bound and actual
/// length: 88 bytes on LP64, 72 on WebAssembly.
const VIOLATION_SIZE_1_0: usize = 32 + 4 * size_of::<usize>() + 24;
const DIAGNOSTIC_SIZE_1_0: usize = 8 + 3 * size_of::<usize>();
/// 56 bytes on LP64, 48 on WebAssembly, where `total` after the 4-byte `kept` is padded to 8.
const REFUSAL_INFO_SIZE_1_0: usize =
    32 + 3 * size_of::<usize>() + if size_of::<usize>() == 4 { 4 } else { 0 };

/// An inspection request, exact for the tier whose table takes it: a tier that changes it is a
/// new tier, so it carries no version or size of its own.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_inspection_request_t {
    pub occurrences: u32,
    pub occurrences_per_feature: u32,
    pub characters: u32,
    pub scalars: u32,
    pub every_rule: u8,
    pub packs: u8,
    pub skip_plain_whitespace: u8,
    pub rules: *const u8,
    pub rules_len: usize,
}

impl Default for tp_inspection_request_t {
    fn default() -> Self {
        Self {
            occurrences: 0,
            occurrences_per_feature: 0,
            characters: 0,
            scalars: 0,
            every_rule: 0,
            packs: 0,
            skip_plain_whitespace: 0,
            rules: ptr::null(),
            rules_len: 0,
        }
    }
}

/// Experimental: one input of a batch admission, exact for the tier: `len` units at `ptr` in
/// `encoding`, bytes for a byte encoding and native-endian code units, at a 2-byte aligned
/// `ptr`, for `TP_ENCODING_UTF16_NATIVE`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct tp_input_t {
    pub encoding: TpEncoding,
    pub ptr: *const c_void,
    pub len: usize,
}

/// Opaque immutable policy handle (`Send + Sync`).
pub struct TpPolicy {
    policy: Policy,
}

/// Opaque single-owner policy builder handle.
pub struct TpPolicyBuilder {
    edition: Edition,
    builder: PolicyBuilder,
    /// The packs added so far while the repertoire is restricted.
    packs: Option<PackSet>,
    /// The explicit scalar additions added so far while the repertoire is restricted.
    scalars: ScalarSet,
    /// Why the most recent setter call was refused, if it was.
    refused: Option<Refusal>,
}

/// Why a builder setter refused its argument, as `tp_policy_builder_message()` writes it.
#[derive(Clone, Copy, Debug)]
enum Refusal {
    /// A null pointer with a nonzero length.
    NullPointer,
    /// An ID this build does not know, or one that is not UTF-8.
    UnknownId(&'static str),
    /// A constant the ABI does not define.
    UnknownConstant(&'static str, u32),
    /// A setting that makes no policy on its own.
    Build(BuildError),
}

impl Refusal {
    const fn status(self) -> TpStatus {
        match self {
            Self::NullPointer | Self::UnknownConstant(..) => TP_STATUS_INVALID_ARGUMENT,
            Self::UnknownId(_) => TP_STATUS_UNSUPPORTED,
            Self::Build(BuildError::AllocationFailed) => TP_STATUS_ALLOCATION_FAILED,
            Self::Build(_) => TP_STATUS_POLICY_ERROR,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NullPointer => out.write_str("a null pointer with a nonzero length"),
            Self::UnknownId(what) => write!(out, "this build does not know that {what} ID"),
            Self::UnknownConstant(what, value) => write!(out, "{value} is not a {what} constant"),
            Self::Build(error) => write!(out, "{error}"),
        }
    }
}

impl TpPolicyBuilder {
    /// Apply `setting` once it is known to make a policy on its own, on a builder under the same
    /// edition that allows every character unless the setting chooses packs. A setting that does
    /// not leaves the builder unchanged, so only combinations are left for `build`.
    fn set(&mut self, setting: impl Fn(PolicyBuilder) -> PolicyBuilder) -> Result<(), Refusal> {
        let alone = setting(PolicyBuilder::new(self.edition));
        match alone.build() {
            Ok(_) => {
                self.builder = setting(self.builder.clone());
                Ok(())
            }
            Err(error) => Err(Refusal::Build(error)),
        }
    }
}

/// Opaque single-owner admission result, with the edition that names its characters and, for a
/// refusal, the checks of its policy the refusal left unrun.
pub struct TpAdmission {
    admission: Admission<'static>,
    edition: Edition,
    #[cfg(feature = "experimental")]
    checks_not_run: TpChecks,
}

/// Opaque single-owner inspection result, with the edition it was counted under.
#[cfg(feature = "experimental")]
pub struct TpInspection {
    outcome: InspectionOutcome,
    edition: Edition,
}

/// Opaque single-owner `review` result, with the request that made it. The result is always
/// `Ok`: an unfinished review gives no handle.
#[cfg(feature = "experimental")]
pub struct TpReview {
    result: Result<ReviewOutcome, OperationError>,
    request: ReviewRequest,
}

/// Opaque single-owner result of a transform or a cleaning: the proposed text, none for a
/// malformed input; for a cleaning, the admission of the proposed text; and the record
/// `tp_cleaning_json` writes, made with the result, since the changes and history it holds
/// borrow texts the handle does not keep.
#[cfg(feature = "experimental")]
pub struct TpCleaning {
    proposed: Option<String>,
    admission: Option<TpAdmission>,
    record: String,
}

// What the header promises about threads: a policy is shared, every other handle may move to
// another thread between calls, and the table is shared.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    const fn assert_send<T: Send>() {}
    assert_send_sync::<TpPolicy>();
    assert_send::<TpPolicyBuilder>();
    assert_send::<TpAdmission>();
    #[cfg(feature = "experimental")]
    {
        assert_send::<TpInspection>();
        assert_send::<TpReview>();
        assert_send::<TpCleaning>();
        assert_send_sync::<tp_experimental_v7_t>();
    }
    assert!(size_of::<tp_options_t>() == OPTIONS_SIZE_1_0);
    assert!(size_of::<tp_policy_error_t>() == POLICY_ERROR_SIZE_1_0);
    assert!(size_of::<tp_violation_t>() == VIOLATION_SIZE_1_0);
    assert!(size_of::<tp_diagnostic_t>() == DIAGNOSTIC_SIZE_1_0);
    assert!(size_of::<tp_refusal_info_t>() == REFUSAL_INFO_SIZE_1_0);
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

/// Whether `len` elements at `ptr` can be a slice: a non-null pointer aligned for `T`, spanning
/// at most `isize::MAX` bytes.
fn is_slice<T>(ptr: *const T, len: usize) -> bool {
    !ptr.is_null()
        && ptr.is_aligned()
        && len
            .checked_mul(size_of::<T>())
            .is_some_and(|bytes| bytes <= isize::MAX as usize)
}

/// The caller's `len` elements at `ptr`, or `None` for a `NULL` or misaligned pointer with a
/// nonzero length. An empty slice never reads `ptr`.
///
/// # Safety
/// When `len > 0` and `ptr` is non-null and aligned, it must be valid for reads of `len`
/// elements for `'a`.
unsafe fn slice_from_raw<'a, T>(ptr: *const T, len: usize) -> Option<&'a [T]> {
    if len == 0 {
        return Some(&[]);
    }
    // SAFETY: `ptr` is non-null and aligned, the slice spans at most `isize::MAX` bytes, and the
    // caller guarantees `len` valid elements.
    is_slice(ptr, len).then(|| unsafe { slice::from_raw_parts(ptr, len) })
}

#[cfg(feature = "experimental")]
/// [`slice_from_raw`] for the caller's writable elements.
///
/// # Safety
/// When `len > 0` and `ptr` is non-null and aligned, it must be valid for reads and writes of
/// `len` elements for `'a`, which nothing else references.
unsafe fn slice_from_raw_mut<'a, T>(ptr: *mut T, len: usize) -> Option<&'a mut [T]> {
    if len == 0 {
        return Some(&mut []);
    }
    // SAFETY: As in `slice_from_raw`, and the caller guarantees nothing else references them.
    is_slice(ptr, len).then(|| unsafe { slice::from_raw_parts_mut(ptr, len) })
}

/// `bytes` in the declared byte `encoding`; native UTF-16 has its own entry points.
fn byte_input(encoding: TpEncoding, bytes: &[u8]) -> Result<Input<'_>, TpStatus> {
    match encoding {
        TP_ENCODING_UTF8 => Ok(Input::Utf8Bytes(bytes)),
        TP_ENCODING_UTF16_LE => Ok(Input::Utf16LeBytes(bytes)),
        TP_ENCODING_UTF16_BE => Ok(Input::Utf16BeBytes(bytes)),
        TP_ENCODING_UTF16_NATIVE => Err(TP_STATUS_UNSUPPORTED),
        _ => Err(TP_STATUS_INVALID_ARGUMENT),
    }
}

/// Measure what `write` produces, then write all of it into `buf` if it fits in `cap` bytes:
/// `(TP_STATUS_OK, length)` with the bytes written, `(TP_STATUS_BUFFER_TOO_SMALL, length)` with
/// nothing written, or `(TP_STATUS_INTERNAL_ERROR, 0)`. The first pass only counts bytes, so no
/// allocation the size of the text is made. Every call that writes text into a caller's buffer
/// does it this way: the JSON writers, the names, the descriptions, the builder's message and the
/// diagnostics.
///
/// # Safety
/// `buf` must be writable for `cap` bytes when `cap > 0`, and nothing else may reference them
/// during the call.
unsafe fn write_measured(
    buf: *mut u8,
    cap: usize,
    write: impl Fn(&mut Sink<'_>) -> fmt::Result,
) -> (TpStatus, usize) {
    let mut counter = Sink::counter();
    if write(&mut counter).is_err() {
        return (TP_STATUS_INTERNAL_ERROR, 0);
    }
    let needed = counter.len();
    if cap < needed {
        return (TP_STATUS_BUFFER_TOO_SMALL, needed);
    }
    if needed == 0 {
        return (TP_STATUS_OK, 0);
    }
    // SAFETY: `buf` is writable for `cap >= needed > 0` bytes, which the caller guarantees, and so
    // non-null.
    let out = unsafe { slice::from_raw_parts_mut(buf, needed) };
    let mut sink = Sink::buffer(out);
    match write(&mut sink) {
        Ok(()) if sink.len() == needed => (TP_STATUS_OK, needed),
        _ => (TP_STATUS_INTERNAL_ERROR, 0),
    }
}

/// Write the text that `write` produces into the caller's buffer, all of it or nothing, and its
/// length into `*out_len`: the bytes written for `TP_STATUS_OK`, the bytes needed for
/// `TP_STATUS_BUFFER_TOO_SMALL`, and 0 for any other status. A `NULL` buffer with a capacity of
/// 0 measures.
///
/// # Safety
/// `out_len` must be `NULL` or writable, and `out_buf` writable for `out_cap` bytes when
/// `out_cap > 0`.
unsafe fn write_text(
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
    write: impl Fn(&mut Sink<'_>) -> fmt::Result,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
        return status;
    }
    // SAFETY: Checked above and upheld by the caller.
    let (status, len) = unsafe { write_measured(out_buf, out_cap, write) };
    // SAFETY: `out_len` was checked non-null above and the caller guarantees it is writable.
    unsafe {
        *out_len = len;
    }
    status
}

/// Check a text writer's buffer arguments and set `*out_len` to 0, as every text writer does
/// before anything else, so a failure leaves 0 there.
///
/// # Safety
/// `out_len` must be `NULL` or writable.
unsafe fn begin_text(
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> Result<(), TpStatus> {
    if out_len.is_null() {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    // SAFETY: `out_len` is non-null and the caller guarantees it is writable.
    unsafe {
        *out_len = 0;
    }
    if out_buf.is_null() && out_cap > 0 {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    Ok(())
}

/// A caller's diagnostic descriptor, checked by [`begin_diagnostic`]: where the words go.
struct Diagnostic {
    raw: *mut tp_diagnostic_t,
    buf: *mut u8,
    cap: usize,
}

/// Check the caller's optional diagnostic descriptor before the call does anything, and set it
/// to no diagnostic: `status` `TP_STATUS_OK` and `len` 0. `NULL` asks for none. A descriptor
/// below its 1.0 size, misaligned, or with a `NULL` buffer and a nonzero capacity is
/// `TP_STATUS_INVALID_ARGUMENT`.
///
/// # Safety
/// `raw` must be `NULL` or writable for the `size` it starts with, and its `buf` writable for
/// `cap` bytes.
unsafe fn begin_diagnostic(raw: *mut tp_diagnostic_t) -> Result<Option<Diagnostic>, TpStatus> {
    if raw.is_null() {
        return Ok(None);
    }
    sized_capacity(raw, DIAGNOSTIC_SIZE_1_0)?;
    // SAFETY: `raw` is non-null, aligned and at least the 1.0 size, which holds every member.
    let (buf, cap) = unsafe { ((*raw).buf, (*raw).cap) };
    if buf.is_null() && cap > 0 {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    // SAFETY: As above.
    unsafe {
        (*raw).status = TP_STATUS_OK;
        (*raw).len = 0;
    }
    Ok(Some(Diagnostic { raw, buf, cap }))
}

impl Diagnostic {
    /// Write `message` as every text writer does: all of it with `TP_STATUS_OK`, or nothing with
    /// `TP_STATUS_BUFFER_TOO_SMALL` and the length needed. The call's own status is unchanged.
    ///
    /// # Safety
    /// The descriptor [`begin_diagnostic`] checked must still be valid.
    unsafe fn write(&self, message: &impl fmt::Display) {
        // SAFETY: Upheld by the caller of `begin_diagnostic`.
        let (status, len) =
            unsafe { write_measured(self.buf, self.cap, |sink| write!(sink, "{message}")) };
        // SAFETY: As above.
        unsafe {
            (*self.raw).status = status;
            (*self.raw).len = len;
        }
    }
}

/// Write `message` to the diagnostic, when the caller asked for one.
///
/// # Safety
/// As [`Diagnostic::write`].
unsafe fn diagnose(diagnostic: Option<&Diagnostic>, message: &impl fmt::Display) {
    if let Some(diagnostic) = diagnostic {
        // SAFETY: Upheld by the caller.
        unsafe { diagnostic.write(message) };
    }
}

/// Read a caller's growable struct: its leading `size`, then the members both sides know. A member
/// the caller's older layout lacks keeps its default; a newer layout's members past what this
/// library knows must be zero, since the library cannot honor them.
///
/// # Safety
/// `ptr` must be `NULL` or readable for the `size` it starts with.
unsafe fn read_sized<T: Copy + Default>(ptr: *const T, first_size: usize) -> Result<T, TpStatus> {
    if ptr.is_null() || !ptr.is_aligned() {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    // SAFETY: `ptr` is non-null and aligned, and every layout starts with a `uint32_t size`.
    let size = usize::try_from(unsafe { ptr.cast::<u32>().read() })
        .map_err(|_| TP_STATUS_INVALID_ARGUMENT)?;
    if size < first_size {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    let known = size_of::<T>();
    if size > known {
        // SAFETY: The caller guarantees `size` readable bytes.
        let tail = unsafe { slice::from_raw_parts(ptr.cast::<u8>().add(known), size - known) };
        if tail.iter().any(|&byte| byte != 0) {
            return Err(TP_STATUS_UNSUPPORTED);
        }
    }
    let mut value = T::default();
    // SAFETY: Both are valid for `min(size, known)` bytes, and `T` is a `repr(C)` struct of
    // integers and pointers, for which every byte pattern the caller wrote is a value.
    unsafe {
        ptr::copy_nonoverlapping(
            ptr.cast::<u8>(),
            ptr::from_mut(&mut value).cast::<u8>(),
            size.min(known),
        );
    }
    Ok(value)
}

/// Write `value` to a caller's growable struct: only the members within the `size` the caller
/// set, keeping that `size`. A member past what this library knows keeps the caller's value.
///
/// # Safety
/// `ptr` must be `NULL` or writable for the `size` it starts with.
unsafe fn write_sized<T: Copy>(ptr: *mut T, first_size: usize, value: &T) -> Result<(), TpStatus> {
    let size = sized_capacity(ptr, first_size)?;
    let skip = size_of::<u32>();
    // SAFETY: `ptr` is valid for `size >= first_size > skip` bytes, `value` for `size_of::<T>()`.
    unsafe {
        ptr::copy_nonoverlapping(
            ptr::from_ref(value).cast::<u8>().add(skip),
            ptr.cast::<u8>().add(skip),
            size.min(size_of::<T>()) - skip,
        );
    }
    Ok(())
}

/// The `size` a caller's growable output struct starts with, checked.
fn sized_capacity<T>(ptr: *mut T, first_size: usize) -> Result<usize, TpStatus> {
    if ptr.is_null() || !ptr.is_aligned() {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    // SAFETY: `ptr` is non-null and aligned, and every layout starts with a `uint32_t size`, which
    // the caller guarantees is readable.
    let size = usize::try_from(unsafe { ptr.cast::<u32>().read() })
        .map_err(|_| TP_STATUS_INVALID_ARGUMENT)?;
    if size < first_size {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    Ok(size)
}

/// The caps in a caller's `tp_options_t`.
///
/// # Safety
/// `raw` must be `NULL` or readable for the `size` it starts with.
unsafe fn options_from_ffi(raw: *const tp_options_t) -> Result<Options, TpStatus> {
    // SAFETY: Upheld by the caller.
    let raw = unsafe { read_sized(raw, OPTIONS_SIZE_1_0) }?;
    Ok(Options::for_max_input(raw.input_bytes)
        .with_output_bytes(raw.output_bytes)
        .with_storage_bytes(raw.storage_bytes))
}

/// Write `options` to a caller's `tp_options_t`.
///
/// # Safety
/// `out` must be `NULL` or writable for the `size` it starts with.
unsafe fn write_options(out: *mut tp_options_t, options: &Options) -> TpStatus {
    let raw = tp_options_t {
        input_bytes: options.input_bytes(),
        output_bytes: options.output_bytes(),
        storage_bytes: options.storage_bytes(),
        ..tp_options_t::default()
    };
    // SAFETY: Upheld by the caller.
    match unsafe { write_sized(out, OPTIONS_SIZE_1_0, &raw) } {
        Ok(()) => TP_STATUS_OK,
        Err(status) => status,
    }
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

fn run_status_ffi(f: impl FnOnce() -> TpStatus) -> TpStatus {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(TP_STATUS_INTERNAL_ERROR)
}

/// Clear `*out`, then store in it the handle `make` gives, or return the status it fails with.
///
/// # Safety
/// `out` must be `NULL` or writable.
unsafe fn store_handle<T>(
    out: *mut *mut T,
    make: impl FnOnce() -> Result<*mut T, TpStatus>,
) -> TpStatus {
    run_status_ffi(|| {
        if out.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out` is non-null and the caller guarantees it is writable.
        unsafe {
            *out = ptr::null_mut();
        }
        match make() {
            Ok(handle) => {
                // SAFETY: As above.
                unsafe {
                    *out = handle;
                }
                TP_STATUS_OK
            }
            Err(status) => status,
        }
    })
}

/// Free a handle `try_box` made, catching any panic in its destructor.
///
/// # Safety
/// `handle` must be `NULL` or a live handle of type `T` that nothing else uses.
unsafe fn free_handle<T>(handle: *mut T) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Upheld by the caller.
        unsafe {
            free_boxed(handle);
        }
    }));
}

/// Borrow the inspection format tag of this library's inspection results, which every result
/// also carries. Valid for the life of the library.
///
/// # Safety
/// `out_ptr` and `out_len` must be non-null and writable.
#[cfg(feature = "experimental")]
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn tp_inspection_format(
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Caller guarantees the out pointers are `NULL` or writable.
        unsafe { borrow_bytes(Ok(INSPECTION_FORMAT.as_bytes()), out_ptr, out_len) }
    })
}

/// Return the ABI version implemented by this library: the major version in the high 16 bits and
/// the minor version in the low 16.
#[unsafe(no_mangle)]
pub extern "C" fn tp_abi_version() -> u32 {
    TP_ABI_VERSION
}

/// Write the editions this build installs as a record JSON array, oldest first, into `out_buf`.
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
        unsafe { write_text(out_buf, out_cap, out_len, json::editions) }
    })
}

/// Populate `out_options` with the default caps for inputs up to `max_input_bytes`.
///
/// # Safety
/// `out_options` must be `NULL` or writable for the `size` it starts with.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_options_for_max_input(
    max_input_bytes: u64,
    out_options: *mut tp_options_t,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        unsafe { write_options(out_options, &Options::for_max_input(max_input_bytes)) }
    })
}

/// Populate `out_options` with the caps `policy` gives inputs up to `max_input_bytes`.
///
/// # Safety
/// `policy` must be `NULL` or live, and `out_options` `NULL` or writable for the `size` it starts
/// with.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_options_for_input(
    policy: *const TpPolicy,
    max_input_bytes: u64,
    out_options: *mut tp_options_t,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        let Some(policy) = (unsafe { policy.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let options = policy.policy.options_for_input(max_input_bytes);
        // SAFETY: Upheld by the caller.
        unsafe { write_options(out_options, &options) }
    })
}

/// Write the shared catalogue, with the editions this build installs, as record JSON.
///
/// # Safety
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_catalogue_json(
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    #[cfg(feature = "describe")]
    {
        run_status_ffi(|| {
            // SAFETY: Pointer validity upheld by the caller.
            unsafe {
                write_text(out_buf, out_cap, out_len, |sink| {
                    catalogue::write_json(sink)
                })
            }
        })
    }
    #[cfg(not(feature = "describe"))]
    {
        run_status_ffi(|| {
            // SAFETY: Upheld by the caller.
            if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
                return status;
            }
            TP_STATUS_UNSUPPORTED
        })
    }
}

/// Borrow the catalogue's explanation and next step for a rule ID, a `kind:member` reason ID or
/// a `review` reason, as NUL-free UTF-8 the library owns.
///
/// # Safety
/// - If `id_len > 0`, `id_ptr` must be non-null and valid for `id_len` bytes.
/// - The four out pointers must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_explain(
    id_ptr: *const u8,
    id_len: usize,
    out_explanation: *mut *const u8,
    out_explanation_len: *mut usize,
    out_next_step: *mut *const u8,
    out_next_step_len: *mut usize,
) -> TpStatus {
    #[cfg(feature = "describe")]
    {
        run_status_ffi(|| {
            // SAFETY: Upheld by the caller.
            let id = unsafe { slice_from_raw(id_ptr, id_len) };
            let entry = match id {
                None => Err(TP_STATUS_INVALID_ARGUMENT),
                Some(id) => std::str::from_utf8(id)
                    .ok()
                    .and_then(catalogue::explain)
                    .ok_or(TP_STATUS_UNSUPPORTED),
            };
            // SAFETY: Upheld by the caller.
            let first = unsafe {
                borrow_bytes(
                    entry.map(|entry| entry.explanation.as_bytes()),
                    out_explanation,
                    out_explanation_len,
                )
            };
            // SAFETY: Upheld by the caller.
            let second = unsafe {
                borrow_bytes(
                    entry.map(|entry| entry.next_step.as_bytes()),
                    out_next_step,
                    out_next_step_len,
                )
            };
            if first == TP_STATUS_OK { second } else { first }
        })
    }
    #[cfg(not(feature = "describe"))]
    {
        let _ = (id_ptr, id_len);
        run_status_ffi(|| {
            // SAFETY: Upheld by the caller.
            let first = unsafe {
                borrow_bytes(
                    Err(TP_STATUS_UNSUPPORTED),
                    out_explanation,
                    out_explanation_len,
                )
            };
            // SAFETY: Upheld by the caller.
            let second = unsafe {
                borrow_bytes(Err(TP_STATUS_UNSUPPORTED), out_next_step, out_next_step_len)
            };
            if first == TP_STATUS_OK { second } else { first }
        })
    }
}

/// Experimental: write the name of `scalar` under the installed edition the `edition_len` bytes
/// at `edition_ptr` name: its Unicode name, a label such as `PRIVATE USE` for a scalar without
/// one, or `U+XXXX` in a build without names, all of it or nothing, as every text writer does.
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `out_len` must be non-null and writable, and `out_buf` writable for `out_cap` bytes when
///   `out_cap > 0`.
#[cfg(feature = "experimental")]
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn tp_scalar_name(
    edition_ptr: *const u8,
    edition_len: usize,
    scalar: u32,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Upheld by the caller.
        let edition = match unsafe { id_from_raw(edition_ptr, edition_len, Edition::resolve) } {
            Ok(edition) => edition,
            Err(status) => return status,
        };
        let Some(scalar) = char::from_u32(scalar) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let name = FindingName {
            scalar: Some(scalar),
            label: None,
            edition,
        };
        // SAFETY: Upheld by the caller.
        unsafe { write_text(out_buf, out_cap, out_len, |sink| write!(sink, "{name}")) }
    })
}

/// Clear `*out_policy` and check the diagnostic descriptor, as every call that makes a policy
/// does first, so a failure leaves no policy.
///
/// # Safety
/// `out_policy` must be `NULL` or writable, and `diagnostic` as for [`begin_diagnostic`].
unsafe fn begin_policy_output(
    out_policy: *mut *mut TpPolicy,
    diagnostic: *mut tp_diagnostic_t,
) -> Result<Option<Diagnostic>, TpStatus> {
    if out_policy.is_null() {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    // SAFETY: `out_policy` is non-null and caller guarantees a valid writable pointer slot.
    unsafe {
        *out_policy = ptr::null_mut();
    }
    // SAFETY: Upheld by the caller.
    unsafe { begin_diagnostic(diagnostic) }
}

/// The ABI constant for `kind`, or `None` for a kind this ABI version does not name.
const fn policy_error_kind(kind: PolicyStringErrorKind) -> Option<TpPolicyErrorKind> {
    Some(match kind {
        PolicyStringErrorKind::InvalidSyntax { .. } => TP_POLICY_ERROR_INVALID_SYNTAX,
        PolicyStringErrorKind::UnsupportedVersion => TP_POLICY_ERROR_UNSUPPORTED_VERSION,
        PolicyStringErrorKind::UnsupportedEdition => TP_POLICY_ERROR_UNSUPPORTED_EDITION,
        PolicyStringErrorKind::UnknownId => TP_POLICY_ERROR_UNKNOWN_ID,
        PolicyStringErrorKind::Duplicate => TP_POLICY_ERROR_DUPLICATE,
        PolicyStringErrorKind::RedundantSetting => TP_POLICY_ERROR_REDUNDANT_SETTING,
        PolicyStringErrorKind::Noncanonical => TP_POLICY_ERROR_NONCANONICAL,
        PolicyStringErrorKind::ChecksumMismatch => TP_POLICY_ERROR_CHECKSUM_MISMATCH,
        PolicyStringErrorKind::UnexpectedChecksum => TP_POLICY_ERROR_UNEXPECTED_CHECKSUM,
        PolicyStringErrorKind::NoRepair => TP_POLICY_ERROR_NO_REPAIR,
        PolicyStringErrorKind::ConflictingLimits => TP_POLICY_ERROR_CONFLICTING_LIMITS,
        PolicyStringErrorKind::IntegerOutOfRange => TP_POLICY_ERROR_INTEGER_OUT_OF_RANGE,
        PolicyStringErrorKind::FeatureDisabled { .. } => TP_POLICY_ERROR_FEATURE_DISABLED,
        PolicyStringErrorKind::InvalidRepertoireScalar => TP_POLICY_ERROR_INVALID_REPERTOIRE_SCALAR,
        _ => return None,
    })
}

/// Parse a pinned `tp1:` policy string. A short form is refused.
///
/// # Safety
/// - `out_policy` must be non-null and writable.
/// - If `str_len > 0`, `str_ptr` must be non-null and valid for `str_len` bytes.
/// - If `out_error` is non-null, it must be writable for the `size` it starts with.
/// - If `diagnostic` is non-null, it must be writable for the `size` it starts with, and its
///   `buf` writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_parse(
    str_ptr: *const u8,
    str_len: usize,
    out_policy: *mut *mut TpPolicy,
    out_error: *mut tp_policy_error_t,
    diagnostic: *mut tp_diagnostic_t,
) -> TpStatus {
    run_status_ffi(|| {
        if !out_error.is_null() {
            // SAFETY: `out_error` is non-null and the caller guarantees it is writable.
            if let Err(status) = unsafe {
                write_sized(
                    out_error,
                    POLICY_ERROR_SIZE_1_0,
                    &tp_policy_error_t::default(),
                )
            } {
                return status;
            }
        }
        // SAFETY: Upheld by the caller.
        let diagnostic = match unsafe { begin_policy_output(out_policy, diagnostic) } {
            Ok(diagnostic) => diagnostic,
            Err(status) => return status,
        };
        // SAFETY: Caller guarantees `str_ptr` is valid for `str_len` bytes when `str_len > 0`.
        let Some(bytes) = (unsafe { slice_from_raw(str_ptr, str_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let err = match Policy::parse(bytes) {
            // SAFETY: `out_policy` is non-null and writable.
            Ok(policy) => return unsafe { store_policy(policy, out_policy) },
            Err(err) => err,
        };
        if err.kind() == PolicyStringErrorKind::AllocationFailed {
            return TP_STATUS_ALLOCATION_FAILED;
        }
        let Some(kind) = policy_error_kind(err.kind()) else {
            return TP_STATUS_INTERNAL_ERROR;
        };
        let edition = named_edition(bytes, err.kind()).unwrap_or(0..0);
        if !out_error.is_null() {
            let span = err.span();
            let error = tp_policy_error_t {
                kind,
                start: span.start as u64,
                end: span.end as u64,
                edition_start: edition.start as u64,
                edition_end: edition.end as u64,
                ..tp_policy_error_t::default()
            };
            // SAFETY: `out_error` is non-null and writable, and its size was checked above.
            if let Err(status) = unsafe { write_sized(out_error, POLICY_ERROR_SIZE_1_0, &error) } {
                return status;
            }
        }
        let shown = ParseDiagnostic {
            error: err,
            id: bytes
                .get(err.span())
                .and_then(|id| std::str::from_utf8(id).ok()),
        };
        // SAFETY: Checked above and upheld by the caller.
        unsafe { diagnose(diagnostic.as_ref(), &shown) };
        TP_STATUS_POLICY_ERROR
    })
}

/// The byte range of the edition a refused pinned string names, when the reader got far enough
/// to know it. Every kind but these three comes from step 6 of the reader or later, so the second
/// `:`-separated section is a well-formed edition ID: the one refused for
/// `UnsupportedEdition` and `FeatureDisabled` there, or an installed one. An `InvalidSyntax` can
/// come from before step 6, an `UnsupportedVersion` comes from step 1 and a `ChecksumMismatch`
/// from step 5, before the edition is read.
/// [Read a pinned string](../../text-policy/spec/policy-string-1.md#read-a-pinned-string)
fn named_edition(pinned: &[u8], kind: PolicyStringErrorKind) -> Option<std::ops::Range<usize>> {
    if matches!(
        kind,
        PolicyStringErrorKind::InvalidSyntax { .. }
            | PolicyStringErrorKind::UnsupportedVersion
            | PolicyStringErrorKind::ChecksumMismatch
            | PolicyStringErrorKind::AllocationFailed
    ) {
        return None;
    }
    let start = pinned.iter().position(|&b| b == b':')?.checked_add(1)?;
    let rest = pinned.get(start..)?;
    let end = start.checked_add(rest.iter().position(|&b| b == b':').unwrap_or(rest.len()))?;
    Some(start..end)
}

/// A refused policy string's diagnostic: the error, with the refused ID named when the error is
/// an unknown ID or edition, and the installed editions for an edition.
struct ParseDiagnostic<'a> {
    error: text_policy::PolicyStringError,
    id: Option<&'a str>,
}

impl fmt::Display for ParseDiagnostic<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let span = self.error.span();
        match (self.error.kind(), self.id) {
            (PolicyStringErrorKind::UnsupportedEdition, Some(id)) => write!(
                out,
                "{}: {id}; it installs {} (bytes {}..{})",
                self.error.kind(),
                InstalledEditions,
                span.start,
                span.end
            ),
            (PolicyStringErrorKind::UnknownId, Some(id)) => write!(
                out,
                "{}: {id} (bytes {}..{})",
                self.error.kind(),
                span.start,
                span.end
            ),
            // The library's message names the Rust route, which a binding lacks.
            (PolicyStringErrorKind::InvalidSyntax { expected }, _)
                if expected.contains("this is a short form") =>
            {
                write!(
                    out,
                    "expected a pinned tp1: string; this is a short form, which names no \
                     edition: build the policy with Policy.build (tp_policy_builder_new in C) and \
                     store its pinned string, or write the one text-inspect \
                     --print-policy-string prints (bytes {}..{})",
                    span.start, span.end
                )
            }
            _ => write!(out, "{}", self.error),
        }
    }
}

/// The installed editions' IDs, comma-separated, or "no edition" in a build without one.
struct InstalledEditions;

impl fmt::Display for InstalledEditions {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let installed = Edition::installed();
        if installed.is_empty() {
            return out.write_str("no edition");
        }
        for (idx, edition) in installed.iter().enumerate() {
            if idx > 0 {
                out.write_str(", ")?;
            }
            out.write_str(edition.id())?;
        }
        Ok(())
    }
}

/// Return the name of the status constant `status`, such as `TP_STATUS_INPUT_TOO_LARGE`, as a
/// NUL-terminated string the library owns, or `unknown status` for a value no constant has.
#[unsafe(no_mangle)]
pub extern "C" fn tp_status_name(status: TpStatus) -> *const c_char {
    let name: &'static CStr = match status {
        TP_STATUS_OK => c"TP_STATUS_OK",
        TP_STATUS_INVALID_ARGUMENT => c"TP_STATUS_INVALID_ARGUMENT",
        TP_STATUS_POLICY_ERROR => c"TP_STATUS_POLICY_ERROR",
        TP_STATUS_ALLOCATION_FAILED => c"TP_STATUS_ALLOCATION_FAILED",
        TP_STATUS_BUFFER_TOO_SMALL => c"TP_STATUS_BUFFER_TOO_SMALL",
        TP_STATUS_UNSUPPORTED => c"TP_STATUS_UNSUPPORTED",
        TP_STATUS_INTERNAL_ERROR => c"TP_STATUS_INTERNAL_ERROR",
        TP_STATUS_INPUT_TOO_LARGE => c"TP_STATUS_INPUT_TOO_LARGE",
        TP_STATUS_OUTPUT_CAPACITY => c"TP_STATUS_OUTPUT_CAPACITY",
        TP_STATUS_STORAGE_CAPACITY => c"TP_STATUS_STORAGE_CAPACITY",
        _ => c"unknown status",
    };
    name.as_ptr()
}

/// Return 1 when a refused policy string of `kind` is unavailable in this build rather than
/// invalid, and 0 otherwise: [`PolicyStringErrorKind::is_unavailable`] for the ABI's kinds.
#[unsafe(no_mangle)]
pub extern "C" fn tp_policy_error_is_unavailable(kind: TpPolicyErrorKind) -> u8 {
    u8::from(matches!(
        kind,
        TP_POLICY_ERROR_UNSUPPORTED_VERSION
            | TP_POLICY_ERROR_UNSUPPORTED_EDITION
            | TP_POLICY_ERROR_UNKNOWN_ID
            | TP_POLICY_ERROR_FEATURE_DISABLED
    ))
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
    // SAFETY: Upheld by the caller.
    unsafe { free_handle(policy) }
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
        // SAFETY: Caller guarantees `policy` is `NULL` or live.
        let bytes = unsafe { policy.as_ref() }
            .map(|p| p.policy.as_str().as_bytes())
            .ok_or(TP_STATUS_INVALID_ARGUMENT);
        // SAFETY: Caller guarantees the out pointers are `NULL` or writable.
        unsafe { borrow_bytes(bytes, out_ptr, out_len) }
    })
}

/// Write what `policy` is made of as record JSON, in the form the bindings' builders take:
/// `{"actions":{"id":"reject"|"repair",...},"bom":"text"|"strip","edition":"id",
/// "limits":{"unit":{"max":N,"min":N},...},"repertoire":"any"|["pack",...]}`.
///
/// # Safety
/// - `policy` must be `NULL` or point to a live `TpPolicy`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_settings_json(
    policy: *const TpPolicy,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `policy` is `NULL` or live.
        let Some(policy) = (unsafe { policy.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: `out_buf`/`out_len` validity upheld by caller.
        unsafe {
            write_text(out_buf, out_cap, out_len, |sink| {
                json::settings(sink, &policy.policy)
            })
        }
    })
}

/// Build the policy that `policy`'s definitions make under the installed edition named by
/// `edition_ptr`/`edition_len`: the same repertoire, actions, limits and BOM handling.
///
/// # Safety
/// - `policy` must be `NULL` or point to a live `TpPolicy`.
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `out_policy` must be non-null and writable.
/// - If `diagnostic` is non-null, it must be writable for the `size` it starts with, and its
///   `buf` writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_with_edition(
    policy: *const TpPolicy,
    edition_ptr: *const u8,
    edition_len: usize,
    out_policy: *mut *mut TpPolicy,
    diagnostic: *mut tp_diagnostic_t,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        let diagnostic = match unsafe { begin_policy_output(out_policy, diagnostic) } {
            Ok(diagnostic) => diagnostic,
            Err(status) => return status,
        };
        // SAFETY: Caller guarantees `policy` is `NULL` or live.
        let Some(policy) = (unsafe { policy.as_ref() }).map(|p| &p.policy) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: Caller guarantees `edition_ptr` is valid for `edition_len` bytes when nonzero.
        let Some(requested) = (unsafe { slice_from_raw(edition_ptr, edition_len) }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let requested = String::from_utf8_lossy(requested);
        let Some(edition) = Edition::resolve(&requested) else {
            let shown = EditionNotInstalled(&requested);
            // SAFETY: Checked above and upheld by the caller.
            unsafe { diagnose(diagnostic.as_ref(), &shown) };
            return TP_STATUS_UNSUPPORTED;
        };
        match policy.with_edition(edition) {
            // SAFETY: `out_policy` is non-null and writable.
            Ok(policy) => unsafe { store_policy(policy, out_policy) },
            Err(BuildError::AllocationFailed) => TP_STATUS_ALLOCATION_FAILED,
            Err(err) => {
                // SAFETY: Checked above and upheld by the caller.
                unsafe { diagnose(diagnostic.as_ref(), &err) };
                TP_STATUS_POLICY_ERROR
            }
        }
    })
}

/// The diagnostic for an edition this build does not install.
struct EditionNotInstalled<'a>(&'a str);

impl fmt::Display for EditionNotInstalled<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "this build does not install edition {}; it installs {InstalledEditions}",
            self.0
        )
    }
}

/// Store `bytes` in `*out_ptr` and `*out_len`, or clear them and return why there are none:
/// `TP_STATUS_INVALID_ARGUMENT` for a null out pointer, or the status `bytes` fails with.
///
/// # Safety
/// `out_ptr` and `out_len` must each be `NULL` or writable.
unsafe fn borrow_bytes(
    bytes: Result<&[u8], TpStatus>,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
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
    if out_ptr.is_null() || out_len.is_null() {
        return TP_STATUS_INVALID_ARGUMENT;
    }
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: `out_ptr` and `out_len` are non-null and writable.
    unsafe {
        *out_ptr = bytes.as_ptr();
        *out_len = bytes.len();
    }
    TP_STATUS_OK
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
    let bytes = unsafe { slice_from_raw(id_ptr, id_len) }.ok_or(TP_STATUS_INVALID_ARGUMENT)?;
    std::str::from_utf8(bytes)
        .ok()
        .and_then(from_id)
        .ok_or(TP_STATUS_UNSUPPORTED)
}

/// The ID at `id_ptr`/`id_len` as `from_id` reads it, or why a setter refuses it.
///
/// # Safety
/// If `id_len > 0`, `id_ptr` must be non-null and valid for `id_len` bytes.
unsafe fn setter_id<T>(
    id_ptr: *const u8,
    id_len: usize,
    what: &'static str,
    from_id: impl FnOnce(&str) -> Option<T>,
) -> Result<T, Refusal> {
    // SAFETY: Upheld by the caller.
    unsafe { id_from_raw(id_ptr, id_len, from_id) }.map_err(|status| {
        if status == TP_STATUS_UNSUPPORTED {
            Refusal::UnknownId(what)
        } else {
            Refusal::NullPointer
        }
    })
}

/// Run setter `f` on the live builder behind `builder` and keep why it refused, if it did, for
/// `tp_policy_builder_message()`; `NULL` gives `TP_STATUS_INVALID_ARGUMENT`.
///
/// # Safety
/// `builder` must be `NULL` or a live builder handle that no other call uses concurrently.
unsafe fn with_builder(
    builder: *mut TpPolicyBuilder,
    f: impl FnOnce(&mut TpPolicyBuilder) -> Result<(), Refusal>,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        let Some(builder) = (unsafe { builder.as_mut() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let result = f(builder);
        builder.refused = result.err();
        result.map_or_else(Refusal::status, |()| TP_STATUS_OK)
    })
}

/// Start a policy builder under the installed edition named by `edition_ptr`/`edition_len`, with
/// no rules, every character allowed, no limits and the BOM treated as text.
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
    // SAFETY: Upheld by the caller.
    unsafe {
        store_handle(out_builder, || {
            let edition = id_from_raw(edition_ptr, edition_len, Edition::resolve)?;
            try_box(TpPolicyBuilder {
                edition,
                builder: PolicyBuilder::new(edition),
                packs: None,
                scalars: ScalarSet::empty(),
                refused: None,
            })
            .ok_or(TP_STATUS_ALLOCATION_FAILED)
        })
    }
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
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let preset = setter_id(preset_ptr, preset_len, "preset", PresetId::resolve)?;
            builder.set(|b| b.preset(preset))
        })
    }
}

/// Turn every repairing rule that deletes default-ignorable or format (`Cf`) characters
/// (`direction-marks`, `paste-debris`, `soft-hyphens`, `word-joiners`) currently set to
/// `TP_ACTION_REPAIR` into `TP_ACTION_REJECT`, leaving substituting repairs,
/// `White_Space`-trimming repairs, permitted and rejected rules, and BOM handling unchanged.
///
/// # Safety
/// - `builder` must be a live builder handle that no other call uses concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_refuse_hidden_deletions(
    builder: *mut TpPolicyBuilder,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            builder.set(PolicyBuilder::refuse_hidden_deletions)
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
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let action = match action {
                TP_ACTION_PERMIT => Action::Permit,
                TP_ACTION_REJECT => Action::Reject,
                TP_ACTION_REPAIR => Action::Repair,
                _ => return Err(Refusal::UnknownConstant("tp_action_t", action)),
            };
            let rule = setter_id(rule_ptr, rule_len, "rule", RuleId::resolve)?;
            builder.set(|b| b.action(rule, action))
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
            builder.set(|b| b.repertoire(Repertoire::unrestricted()))?;
            builder.packs = None;
            builder.scalars = ScalarSet::empty();
            Ok(())
        })
    }
}

/// Add the pack named by `pack_ptr`/`pack_len` to the repertoire. The first pack replaces an
/// unrestricted repertoire while preserving any explicit scalar additions.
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
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let pack = setter_id(pack_ptr, pack_len, "pack", PackId::resolve)?;
            let packs = match builder.packs {
                Some(mut packs) => {
                    packs.insert(pack);
                    packs
                }
                None => PackSet::single(pack),
            };
            let scalars = builder.scalars.clone();
            let repertoire = Repertoire::packs_and_scalars(packs, scalars);
            builder.set(|b| b.repertoire(repertoire.clone()))?;
            builder.packs = Some(packs);
            Ok(())
        })
    }
}

/// Add the inclusive scalar range `[start, end]` to the repertoire (`start == end` for a single
/// scalar). The first call replaces an unrestricted repertoire while preserving any packs.
///
/// # Safety
/// `builder` must be a live builder handle that no other call uses concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_repertoire_scalar_range(
    builder: *mut TpPolicyBuilder,
    start: u32,
    end: u32,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        with_builder(builder, |builder| {
            let (Some(start_ch), Some(end_ch)) = (char::from_u32(start), char::from_u32(end))
            else {
                return Err(Refusal::Build(BuildError::InvalidScalarRange));
            };
            let next_repertoire = match builder.packs {
                Some(packs) => Repertoire::packs_and_scalars(packs, builder.scalars.clone()),
                None if !builder.scalars.is_empty() => {
                    match Repertoire::scalars(builder.scalars.clone()) {
                        Ok(rep) => rep,
                        Err(err) => return Err(Refusal::Build(err)),
                    }
                }
                None => Repertoire::unrestricted(),
            }
            .with_scalar_range(start_ch, end_ch)
            .map_err(Refusal::Build)?;
            let next_scalars = next_repertoire.scalar_set().clone();
            builder.set(|b| b.repertoire(next_repertoire.clone()))?;
            builder.scalars = next_scalars;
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
                _ => return Err(Refusal::UnknownConstant("tp_unit_t", unit)),
            };
            let bounds = LimitBounds {
                min: (has_min != 0).then_some(min),
                max: (has_max != 0).then_some(max),
            };
            builder.set(|b| b.limit(unit, bounds))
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
                _ => return Err(Refusal::UnknownConstant("tp_bom_t", bom)),
            };
            builder.set(|b| b.bom(bom))
        })
    }
}

/// Write why the builder's most recent setter call was refused, or nothing if it succeeded, all
/// of it or nothing, as every text writer does.
///
/// # Safety
/// - `builder` must be `NULL` or a live builder handle that no other call uses concurrently.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_message(
    builder: *const TpPolicyBuilder,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `builder` is `NULL` or a live builder handle.
        let Some(builder) = (unsafe { builder.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: Checked above and upheld by the caller.
        unsafe {
            write_text(out_buf, out_cap, out_len, |sink| match builder.refused {
                Some(refusal) => write!(sink, "{refusal}"),
                None => Ok(()),
            })
        }
    })
}

/// Build a policy from the builder's settings. The builder stays usable and owned by the caller.
/// The setters refuse every setting that makes no policy, so building fails only for an
/// allocation.
///
/// # Safety
/// - `builder` must be a live builder handle that no other call uses concurrently.
/// - `out_policy` must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_policy_builder_build(
    builder: *const TpPolicyBuilder,
    out_policy: *mut *mut TpPolicy,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_policy_output(out_policy, ptr::null_mut()) } {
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
            // Each setter checked its setting builds alone, and no combination of such settings
            // fails, so another error is an inconsistency.
            Err(_) => TP_STATUS_INTERNAL_ERROR,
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
    // SAFETY: Upheld by the caller.
    unsafe { free_handle(builder) }
}

/// The policy and the caps of an admission, checked in the order every admission checks them:
/// a `NULL` policy, then the caps, with the refused text kept when `keep_refused_text` asks.
///
/// # Safety
/// `policy` and `options` must be `NULL` or valid for reads for the call.
unsafe fn admission_arguments<'p>(
    policy: *const TpPolicy,
    options: *const tp_options_t,
    keep_refused_text: u8,
) -> Result<(&'p TpPolicy, Options), TpStatus> {
    // SAFETY: Upheld by the caller.
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    };
    // SAFETY: Upheld by the caller.
    let options = unsafe { options_from_ffi(options) }?.with_diagnostic(keep_refused_text != 0);
    Ok((policy, options))
}

/// Admit `input` under `policy`, keeping the refused text when `keep_refused_text` asks for it.
///
/// # Safety
/// `policy` and `options` must be `NULL` or valid for reads for the call.
unsafe fn admit(
    policy: *const TpPolicy,
    input: Result<Input<'_>, TpStatus>,
    options: *const tp_options_t,
    keep_refused_text: u8,
) -> Result<*mut TpAdmission, TpStatus> {
    // SAFETY: Upheld by the caller.
    let (policy, options) = unsafe { admission_arguments(policy, options, keep_refused_text) }?;
    admit_checked(policy, input?, &options)
}

/// Admit `input` under `policy` within `options`, as an owned handle.
fn admit_checked(
    policy: &TpPolicy,
    input: Input<'_>,
    options: &Options,
) -> Result<*mut TpAdmission, TpStatus> {
    let admission = policy
        .policy
        .admit(input, options)
        .and_then(Admission::try_into_owned)
        .map_err(operation_status)?;
    #[cfg(feature = "experimental")]
    let checks_not_run = match &admission {
        Admission::Refuse(refused) => refused.checks_not_run(&policy.policy).bits(),
        Admission::Pass(_) => 0,
    };
    try_box(TpAdmission {
        admission,
        edition: policy.policy.edition(),
        #[cfg(feature = "experimental")]
        checks_not_run,
    })
    .ok_or(TP_STATUS_ALLOCATION_FAILED)
}

/// Admit raw encoded bytes under `policy` within the caps in `options`.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - `out_admission` must be non-null and writable.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admit_bytes(
    policy: *const TpPolicy,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    options: *const tp_options_t,
    keep_refused_text: u8,
    out_admission: *mut *mut TpAdmission,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_handle(out_admission, || {
            let input = slice_from_raw(input_ptr, input_len)
                .ok_or(TP_STATUS_INVALID_ARGUMENT)
                .and_then(|bytes| byte_input(encoding, bytes));
            admit(policy, input, options, keep_refused_text)
        })
    }
}

/// Admit native-endian UTF-16 code units under `policy` within the caps in `options`.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - `out_admission` must be non-null and writable.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admit_utf16(
    policy: *const TpPolicy,
    units_ptr: *const u16,
    units_len: usize,
    options: *const tp_options_t,
    keep_refused_text: u8,
    out_admission: *mut *mut TpAdmission,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_handle(out_admission, || {
            let input = slice_from_raw(units_ptr, units_len)
                .map(Input::Utf16Units)
                .ok_or(TP_STATUS_INVALID_ARGUMENT);
            admit(policy, input, options, keep_refused_text)
        })
    }
}

/// Free an admission handle (`NULL` is a safe no-op).
///
/// # Safety
/// `admission` must either be `NULL` or a handle returned by `tp_admit_*` that has not already
/// been freed and has no active concurrent readers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admission_free(admission: *mut TpAdmission) {
    // SAFETY: Upheld by the caller.
    unsafe { free_handle(admission) }
}

/// Return the admission outcome, or `TP_OUTCOME_INVALID` if `admission == NULL`.
///
/// # Safety
/// If `admission` is non-null, it must point to a live `TpAdmission`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admission_outcome(admission: *const TpAdmission) -> TpOutcome {
    // SAFETY: Upheld by the caller.
    match unsafe { admission.as_ref() }.map(|a| &a.admission) {
        Some(Admission::Pass(_)) => TP_OUTCOME_PASS,
        Some(Admission::Refuse(_)) => TP_OUTCOME_REFUSE,
        None => TP_OUTCOME_INVALID,
    }
}

/// Borrow the accepted UTF-8 text (`TP_OUTCOME_PASS` only).
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_ptr` and `out_len` must be non-null and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admission_accepted_utf8(
    admission: *const TpAdmission,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Caller guarantees `admission` is `NULL` or live.
        let bytes = match unsafe { admission.as_ref() }.map(|a| &a.admission) {
            Some(Admission::Pass(accepted)) => Ok(accepted.as_str().as_bytes()),
            Some(Admission::Refuse(_)) => Err(TP_STATUS_UNSUPPORTED),
            None => Err(TP_STATUS_INVALID_ARGUMENT),
        };
        // SAFETY: Caller guarantees the out pointers are `NULL` or writable.
        unsafe { borrow_bytes(bytes, out_ptr, out_len) }
    })
}

/// Write the admission as record JSON: the accepted record of a pass, without its text, or
/// the refusal record.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admission_json(
    admission: *const TpAdmission,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `admission` is `NULL` or live.
        let Some(admission) = (unsafe { admission.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let style = Style {
            edition: admission.edition,
            ascii: false,
        };
        // SAFETY: `out_buf`/`out_len` validity upheld by caller.
        unsafe {
            write_text(out_buf, out_cap, out_len, |sink| {
                match &admission.admission {
                    Admission::Pass(accepted) => records::accepted(sink, style, accepted),
                    Admission::Refuse(refused) => records::refusal(sink, style, refused),
                }
            })
        }
    })
}

/// The C form of a location: its kind and the range covering it, `0..0` for the whole field.
fn location_record(location: &Location<'_>) -> (TpLocationKind, u64, u64) {
    let (kind, span) = match location {
        Location::Exact(span) => (TP_LOCATION_EXACT, span.clone()),
        Location::Disjoint(spans) => (TP_LOCATION_DISJOINT, spans.covering()),
        Location::Covering(span) => (TP_LOCATION_COVERING, span.clone()),
        Location::WholeField => (TP_LOCATION_WHOLE_FIELD, 0..0),
    };
    (kind, span.start as u64, span.end as u64)
}

/// A borrowed pointer and length for a static string, `NULL` and 0 for none.
fn static_bytes(text: Option<&'static str>) -> (*const u8, usize) {
    text.filter(|text| !text.is_empty())
        .map_or((ptr::null(), 0), |text| (text.as_ptr(), text.len()))
}

/// The C form of a violation, or `None` for a reason this ABI does not name.
fn violation_record(violation: &Violation) -> Option<tp_violation_t> {
    let (location, start, end) = location_record(&violation.location());
    let reason = violation.reason();
    let (kind, rule) = match *reason {
        Reason::Rule { id, .. } => (TP_REASON_RULE, Some(id)),
        Reason::OutsideRepertoire { .. } => (TP_REASON_REPERTOIRE, None),
        Reason::RepairConflict { id, .. } => (TP_REASON_REPAIR_CONFLICT, Some(id)),
        Reason::Limit { .. } => (TP_REASON_LIMIT, None),
        Reason::InvalidEncoding(_) => (TP_REASON_INVALID_ENCODING, None),
        _ => return None,
    };
    let (rule, rule_len) = static_bytes(rule.map(|id| id.as_str()));
    let (reason_id, reason_id_len) = static_bytes(Some(catalogue::reason_id(reason)));
    let (unit, bound, actual) = match *reason {
        Reason::Limit {
            unit,
            bound,
            actual,
            ..
        } => (unit_constant(unit), bound, actual),
        _ => (0, 0, 0),
    };
    Some(tp_violation_t {
        location,
        reason: kind,
        scalar: reason
            .kind()
            .and_then(text_policy::MatchKind::scalar)
            .map_or(TP_SCALAR_NONE, u32::from),
        start,
        end,
        rule,
        rule_len,
        reason_id,
        reason_id_len,
        unit,
        bound,
        actual,
        ..tp_violation_t::default()
    })
}

/// The `TP_UNIT_` constant of a limit's unit, or 0 for a unit this ABI does not name.
const fn unit_constant(unit: Unit) -> TpUnit {
    match unit {
        Unit::Bytes => TP_UNIT_BYTES,
        Unit::Scalars => TP_UNIT_SCALARS,
        Unit::Utf16Units => TP_UNIT_UTF16,
        Unit::Graphemes => TP_UNIT_GRAPHEMES,
        _ => 0,
    }
}

/// Write `violation` to a caller's `tp_violation_t`, or the status that stops it.
///
/// # Safety
/// `out` must be writable for the `size` it starts with, which was checked.
unsafe fn write_violation(out: *mut tp_violation_t, violation: Option<&Violation>) -> TpStatus {
    let Some(violation) = violation else {
        return TP_STATUS_INVALID_ARGUMENT;
    };
    let Some(record) = violation_record(violation) else {
        return TP_STATUS_INTERNAL_ERROR;
    };
    // SAFETY: Upheld by the caller.
    match unsafe { write_sized(out, VIOLATION_SIZE_1_0, &record) } {
        Ok(()) => TP_STATUS_OK,
        Err(status) => status,
    }
}

/// The refusal of a live admission: `INVALID_ARGUMENT` for `NULL` and `UNSUPPORTED` for a pass.
///
/// # Safety
/// `admission` must be `NULL` or live.
unsafe fn refusal<'a>(
    admission: *const TpAdmission,
) -> Result<(&'a TpAdmission, &'a text_policy::Refused), TpStatus> {
    // SAFETY: Upheld by the caller.
    match unsafe { admission.as_ref() } {
        Some(
            handle @ TpAdmission {
                admission: Admission::Refuse(refused),
                ..
            },
        ) => Ok((handle, refused)),
        Some(_) => Err(TP_STATUS_UNSUPPORTED),
        None => Err(TP_STATUS_INVALID_ARGUMENT),
    }
}

/// Write the refusal's violation at `index`, in the record's order, to `*out_violation`.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_violation` must be `NULL` or writable for the `size` it starts with.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admission_violation(
    admission: *const TpAdmission,
    index: usize,
    out_violation: *mut tp_violation_t,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe {
            write_sized(
                out_violation,
                VIOLATION_SIZE_1_0,
                &tp_violation_t::default(),
            )
        } {
            return status;
        }
        // SAFETY: Upheld by the caller.
        let refused = match unsafe { refusal(admission) } {
            Ok((_, refused)) => refused,
            Err(status) => return status,
        };
        // SAFETY: `out_violation` is writable, and its size was checked above.
        unsafe { write_violation(out_violation, refused.violations().get(index)) }
    })
}

/// Write what the refusal is to `*out_info`: how many violations `tp_admission_violation()`
/// reads (`kept`) and how many there are in all (`total`), the stage that failed with the repair
/// pass's rule for a repair stage, the input's encoding and offset unit, in which every location
/// counts, and the consumed byte-order mark's length in that unit.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_info` must be `NULL` or writable for the `size` it starts with.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tp_admission_refusal_info(
    admission: *const TpAdmission,
    out_info: *mut tp_refusal_info_t,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe {
            write_sized(
                out_info,
                REFUSAL_INFO_SIZE_1_0,
                &tp_refusal_info_t::default(),
            )
        } {
            return status;
        }
        // SAFETY: Upheld by the caller.
        let refused = match unsafe { refusal(admission) } {
            Ok((_, refused)) => refused,
            Err(status) => return status,
        };
        let (stage, rule) = match refused.at() {
            CheckPoint::Ingress => (TP_STAGE_INGRESS, None),
            CheckPoint::Repair(rule) => (TP_STAGE_REPAIR, Some(rule.as_str())),
            CheckPoint::Candidate => (TP_STAGE_CANDIDATE, None),
            CheckPoint::Output => (TP_STAGE_OUTPUT, None),
            _ => return TP_STATUS_INTERNAL_ERROR,
        };
        let ingress = refused.ingress();
        let encoding = match ingress.encoding() {
            SourceEncoding::Utf8 => TP_ENCODING_UTF8,
            SourceEncoding::Utf16Native => TP_ENCODING_UTF16_NATIVE,
            SourceEncoding::Utf16Le => TP_ENCODING_UTF16_LE,
            SourceEncoding::Utf16Be => TP_ENCODING_UTF16_BE,
            _ => return TP_STATUS_INTERNAL_ERROR,
        };
        let offset_unit = match ingress.offset_unit() {
            OffsetUnit::Bytes => TP_OFFSET_UNIT_BYTES,
            OffsetUnit::Utf16Units => TP_OFFSET_UNIT_UTF16,
            _ => return TP_STATUS_INTERNAL_ERROR,
        };
        let (repair_rule, repair_rule_len) = static_bytes(rule);
        let info = tp_refusal_info_t {
            stage,
            kept: refused.violations().len(),
            total: refused.total(),
            repair_rule,
            repair_rule_len,
            encoding,
            offset_unit,
            signature_len: ingress
                .consumed_signature()
                .map_or(0, |signature| signature.len() as u64),
            ..tp_refusal_info_t::default()
        };
        // SAFETY: `out_info` is writable, and its size was checked above.
        match unsafe { write_sized(out_info, REFUSAL_INFO_SIZE_1_0, &info) } {
            Ok(()) => TP_STATUS_OK,
            Err(status) => status,
        }
    })
}

#[cfg(feature = "experimental")]
/// Experimental: the checks of the refusing policy that a refusal left unrun, one `TP_CHECK_` bit
/// each, or 0 for a pass, a refusal at the output stage or `NULL`.
///
/// # Safety
/// `admission` must be `NULL` or point to a live `TpAdmission`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admission_checks_not_run(admission: *const TpAdmission) -> TpChecks {
    // SAFETY: Upheld by the caller.
    unsafe { admission.as_ref() }.map_or(0, |handle| handle.checks_not_run)
}

#[cfg(feature = "experimental")]
/// Experimental: write the refusal's finding at `index`, one per location, to `*out_finding`,
/// whose layout is exact for the tier.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_finding` must be `NULL` or writable.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admission_finding(
    admission: *const TpAdmission,
    index: usize,
    out_finding: *mut tp_finding_t,
) -> TpStatus {
    run_status_ffi(|| {
        if out_finding.is_null() || !out_finding.is_aligned() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out_finding` is non-null and aligned, and the caller guarantees it is writable.
        unsafe { out_finding.write(tp_finding_t::default()) };
        // SAFETY: Upheld by the caller.
        let (handle, refused) = match unsafe { refusal(admission) } {
            Ok(found) => found,
            Err(status) => return status,
        };
        let findings = refused.findings(handle.edition);
        let Some(finding) = findings.get(index) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let (location, start, end) = location_record(&finding.location());
        let (edited_location, edited_scalar, edited_start, edited_end) =
            finding
                .edited()
                .map_or((0, TP_SCALAR_NONE, 0, 0), |(scalar, at)| {
                    let (kind, start, end) = location_record(&at);
                    (kind, u32::from(scalar), start, end)
                });
        let record = tp_finding_t {
            location,
            start,
            end,
            scalar: finding.scalar().map_or(TP_SCALAR_NONE, u32::from),
            reasons: u32::try_from(finding.reasons().count()).unwrap_or(u32::MAX),
            edited_location,
            edited_scalar,
            edited_start,
            edited_end,
        };
        // SAFETY: As above.
        unsafe { out_finding.write(record) };
        TP_STATUS_OK
    })
}

#[cfg(feature = "experimental")]
/// Experimental: write reason `reason` of finding `index`, the primary first, as a violation.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_violation` must be `NULL` or writable for the `size` it starts with.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admission_finding_reason(
    admission: *const TpAdmission,
    index: usize,
    reason: usize,
    out_violation: *mut tp_violation_t,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe {
            write_sized(
                out_violation,
                VIOLATION_SIZE_1_0,
                &tp_violation_t::default(),
            )
        } {
            return status;
        }
        // SAFETY: Upheld by the caller.
        let (handle, refused) = match unsafe { refusal(admission) } {
            Ok(found) => found,
            Err(status) => return status,
        };
        let findings = refused.findings(handle.edition);
        let violation = findings
            .get(index)
            .and_then(|finding| finding.violations().nth(reason));
        // SAFETY: `out_violation` is writable, and its size was checked above.
        unsafe { write_violation(out_violation, violation) }
    })
}

#[cfg(feature = "experimental")]
/// Experimental: write the name of finding `index`'s character, or what its primary reason
/// matched, all of it or nothing, as every text writer does; `TP_STATUS_UNSUPPORTED` for a
/// finding with neither, whose findings record says `"name":null`.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_len` must be non-null and writable, and `out_buf` writable for `out_cap` bytes when
///   `out_cap > 0`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admission_finding_name(
    admission: *const TpAdmission,
    index: usize,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Upheld by the caller.
        let (handle, refused) = match unsafe { refusal(admission) } {
            Ok(found) => found,
            Err(status) => return status,
        };
        let findings = refused.findings(handle.edition);
        let Some(finding) = findings.get(index) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let name = FindingName {
            scalar: finding.scalar(),
            label: finding.primary().and_then(Reason::kind),
            edition: handle.edition,
        };
        // No name, as the findings record's null: a malformed input or a length limit.
        if name.scalar.is_none() && name.label.is_none() {
            return TP_STATUS_UNSUPPORTED;
        }
        // SAFETY: Upheld by the caller.
        unsafe { write_text(out_buf, out_cap, out_len, |sink| write!(sink, "{name}")) }
    })
}

#[cfg(feature = "experimental")]
/// A finding's name, written from the tables without allocating: its character's Unicode name or
/// `U+XXXX`, or the label of what its primary reason matched.
#[cfg(feature = "experimental")]
struct FindingName {
    scalar: Option<char>,
    label: Option<text_policy::MatchKind>,
    edition: Edition,
}

#[cfg(feature = "experimental")]
impl fmt::Display for FindingName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(scalar) = self.scalar {
            if !self
                .edition
                .unicode()
                .write_scalar_display_name(scalar, out)?
            {
                write!(out, "U+{:04X}", u32::from(scalar))?;
            }
            return Ok(());
        }
        match self.label {
            Some(kind) => out.write_str(&kind.label(self.edition)),
            None => Ok(()),
        }
    }
}

#[cfg(feature = "experimental")]
/// Experimental: write finding `index` of a refusal in words for the person who typed the text,
/// from what the refusal kept alone ([`text_policy::Finding::describe_retained`]): the
/// catalogue's phrase, the character and a limit's numbers, all of it or nothing, as every text
/// writer does. It reads no input, so a saved admission describes itself correctly however long
/// ago it was made; the one-call check adds the text before the finding, from the input it has
/// in the same call.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_len` must be non-null and writable, and `out_buf` writable for `out_cap` bytes when
///   `out_cap > 0`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admission_finding_describe(
    admission: *const TpAdmission,
    index: usize,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Upheld by the caller.
        let (handle, refused) = match unsafe { refusal(admission) } {
            Ok(found) => found,
            Err(status) => return status,
        };
        let findings = refused.findings(handle.edition);
        let Some(finding) = findings.get(index) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let words = match finding.describe_retained(handle.edition) {
            Ok(words) => words,
            Err(DescribeError::AllocationFailed) => return TP_STATUS_ALLOCATION_FAILED,
            Err(_) => return TP_STATUS_INTERNAL_ERROR,
        };
        // SAFETY: Upheld by the caller.
        unsafe { write_text(out_buf, out_cap, out_len, |sink| sink.write_str(&words)) }
    })
}

#[cfg(feature = "experimental")]
/// Experimental: store in `*out_count` how many findings the refusal kept, one per location among
/// its kept violations, which `tp_admission_finding()` reads from 0.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_count` must be `NULL` or writable.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admission_finding_count(
    admission: *const TpAdmission,
    out_count: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        if out_count.is_null() {
            return TP_STATUS_INVALID_ARGUMENT;
        }
        // SAFETY: `out_count` is non-null and the caller guarantees it is writable.
        unsafe { *out_count = 0 };
        // SAFETY: Upheld by the caller.
        let (handle, refused) = match unsafe { refusal(admission) } {
            Ok(found) => found,
            Err(status) => return status,
        };
        // SAFETY: As above.
        unsafe { *out_count = refused.findings(handle.edition).iter().count() };
        TP_STATUS_OK
    })
}

#[cfg(feature = "experimental")]
/// Experimental: write the refusal's findings as record JSON.
///
/// # Safety
/// - `admission` must be `NULL` or point to a live `TpAdmission`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admission_findings_json(
    admission: *const TpAdmission,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Upheld by the caller.
        let (handle, refused) = match unsafe { refusal(admission) } {
            Ok(found) => found,
            Err(status) => return status,
        };
        let style = Style {
            edition: handle.edition,
            ascii: false,
        };
        // SAFETY: Upheld by the caller.
        unsafe {
            write_text(out_buf, out_cap, out_len, |sink| {
                records::findings(sink, style, refused, handle.checks_not_run)
            })
        }
    })
}

#[cfg(feature = "experimental")]
/// Inspect `input` under the installed edition named by `edition_ptr`/`edition_len`.
///
/// # Safety
/// `request` and `options` must be `NULL` or valid for reads for the call, `request.rules` valid
/// for `request.rules_len` bytes when that is nonzero, and if `edition_len > 0`, `edition_ptr`
/// must be non-null and valid for `edition_len` bytes.
#[cfg(feature = "experimental")]
unsafe fn inspect(
    edition_ptr: *const u8,
    edition_len: usize,
    input: Result<Input<'_>, TpStatus>,
    request: *const tp_inspection_request_t,
    options: *const tp_options_t,
) -> Result<*mut TpInspection, TpStatus> {
    if !request.is_aligned() {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    }
    // SAFETY: Upheld by the caller: the request has this tier's layout, the only one it takes.
    let Some(request) = (unsafe { request.as_ref() }) else {
        return Err(TP_STATUS_INVALID_ARGUMENT);
    };
    // SAFETY: Upheld by the caller.
    let options = unsafe { options_from_ffi(options) }?;
    let input = input?;
    // SAFETY: Upheld by the caller.
    let edition = unsafe { id_from_raw(edition_ptr, edition_len, Edition::resolve) }?;
    // SAFETY: Upheld by the caller.
    let features = unsafe { feature_selection(request) }?;
    let kept = |count: u32| usize::try_from(count).unwrap_or(usize::MAX);
    // A build without the anatomy tables inspects nothing, as for an edition it lacks.
    let request = InspectionRequest::new(edition)
        .map_err(|_| TP_STATUS_UNSUPPORTED)?
        .features(features)
        .detail(
            DetailRequest::NONE
                .occurrences(
                    kept(request.occurrences),
                    kept(request.occurrences_per_feature),
                )
                .characters(kept(request.characters))
                .skip_plain_whitespace(request.skip_plain_whitespace != 0)
                .scalars(kept(request.scalars)),
        );
    let outcome = inspection::inspect(input, &request, &options).map_err(operation_status)?;
    try_box(TpInspection { outcome, edition }).ok_or(TP_STATUS_ALLOCATION_FAILED)
}

#[cfg(feature = "experimental")]
/// The rules and packs `request` asks an inspection to count: every rule, or the comma-separated
/// rule IDs in `request.rules`, and every pack or none. A rule ID this build does not know gives
/// `TP_STATUS_UNSUPPORTED`, and `every_rule` with a list `TP_STATUS_INVALID_ARGUMENT`.
///
/// # Safety
/// If `request.rules_len > 0`, `request.rules` must be non-null and valid for that many bytes.
#[cfg(feature = "experimental")]
unsafe fn feature_selection(
    request: &tp_inspection_request_t,
) -> Result<FeatureSelection, TpStatus> {
    // SAFETY: Upheld by the caller.
    let ids = unsafe { slice_from_raw(request.rules, request.rules_len) }
        .ok_or(TP_STATUS_INVALID_ARGUMENT)?;
    let packs = request.packs != 0;
    if request.every_rule != 0 {
        return if ids.is_empty() {
            Ok(FeatureSelection::ALL.with_packs(packs))
        } else {
            Err(TP_STATUS_INVALID_ARGUMENT)
        };
    }
    let mut selection = FeatureSelection::PROPERTIES.with_packs(packs);
    if ids.is_empty() {
        return Ok(selection);
    }
    let ids = std::str::from_utf8(ids).map_err(|_| TP_STATUS_UNSUPPORTED)?;
    for id in ids.split(',') {
        selection = selection.with_rule(RuleId::resolve(id).ok_or(TP_STATUS_UNSUPPORTED)?);
    }
    Ok(selection)
}

#[cfg(feature = "experimental")]
/// Inspect raw encoded bytes under an installed edition, within the caps in `options`.
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `request` and `options` must be non-null and valid for reads, and `request.rules` valid for
///   `request.rules_len` bytes when that is nonzero.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - `out_inspection` must be non-null and writable.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_inspect_bytes(
    edition_ptr: *const u8,
    edition_len: usize,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    request: *const tp_inspection_request_t,
    options: *const tp_options_t,
    out_inspection: *mut *mut TpInspection,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_handle(out_inspection, || {
            let input = slice_from_raw(input_ptr, input_len)
                .ok_or(TP_STATUS_INVALID_ARGUMENT)
                .and_then(|bytes| byte_input(encoding, bytes));
            inspect(edition_ptr, edition_len, input, request, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Inspect native-endian UTF-16 code units under an installed edition, as [`tp_inspect_bytes`].
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `request` and `options` must be non-null and valid for reads, and `request.rules` valid for
///   `request.rules_len` bytes when that is nonzero.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - `out_inspection` must be non-null and writable.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_inspect_utf16(
    edition_ptr: *const u8,
    edition_len: usize,
    units_ptr: *const u16,
    units_len: usize,
    request: *const tp_inspection_request_t,
    options: *const tp_options_t,
    out_inspection: *mut *mut TpInspection,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_handle(out_inspection, || {
            let input = slice_from_raw(units_ptr, units_len)
                .map(Input::Utf16Units)
                .ok_or(TP_STATUS_INVALID_ARGUMENT);
            inspect(edition_ptr, edition_len, input, request, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Free an inspection handle (`NULL` is a safe no-op).
///
/// # Safety
/// `inspection` must either be `NULL` or a handle returned by `tp_inspect_*` that has not
/// already been freed and has no active concurrent readers.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_inspection_free(inspection: *mut TpInspection) {
    // SAFETY: Upheld by the caller.
    unsafe { free_handle(inspection) }
}

#[cfg(feature = "experimental")]
/// Return the inspection outcome, or `TP_INSPECTION_INVALID` if `inspection == NULL`.
///
/// # Safety
/// If `inspection` is non-null, it must point to a live `TpInspection`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_inspection_outcome(
    inspection: *const TpInspection,
) -> TpInspectionOutcome {
    // SAFETY: Upheld by the caller.
    match unsafe { inspection.as_ref() }.map(|i| &i.outcome) {
        Some(InspectionOutcome::Complete(_)) => TP_INSPECTION_COMPLETE,
        Some(InspectionOutcome::InvalidEncoding(..)) => TP_INSPECTION_INVALID_ENCODING,
        None => TP_INSPECTION_INVALID,
    }
}

#[cfg(feature = "experimental")]
/// Write the inspection as record JSON: the inspection record, or where the input stops being
/// well formed.
///
/// # Safety
/// - `inspection` must be `NULL` or point to a live `TpInspection`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_inspection_json(
    inspection: *const TpInspection,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `inspection` is `NULL` or live.
        let Some(inspection) = (unsafe { inspection.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        let style = Style {
            edition: inspection.edition,
            ascii: false,
        };
        // SAFETY: `out_buf`/`out_len` validity upheld by caller.
        unsafe {
            write_text(out_buf, out_cap, out_len, |sink| {
                match &inspection.outcome {
                    InspectionOutcome::Complete(counted) => {
                        records::inspection(sink, style, counted)
                    }
                    InspectionOutcome::InvalidEncoding(failure, ingress) => {
                        json::encoding_failure(sink, failure, ingress)
                    }
                }
            })
        }
    })
}

#[cfg(feature = "experimental")]
/// Review `input` with `review` under the installed edition named by `edition_ptr`/`edition_len`.
///
/// # Safety
/// `options` must be `NULL` or valid for reads for the call, and if `edition_len > 0`,
/// `edition_ptr` must be non-null and valid for `edition_len` bytes.
#[cfg(feature = "experimental")]
unsafe fn review(
    edition_ptr: *const u8,
    edition_len: usize,
    input: Result<Input<'_>, TpStatus>,
    medium: TpMedium,
    shown: u32,
    options: *const tp_options_t,
) -> Result<*mut TpReview, TpStatus> {
    // SAFETY: Upheld by the caller.
    let options = unsafe { options_from_ffi(options) }?;
    let medium = match medium {
        TP_MEDIUM_FILE => Medium::File,
        TP_MEDIUM_STRING => Medium::String,
        _ => return Err(TP_STATUS_INVALID_ARGUMENT),
    };
    let input = input?;
    // SAFETY: Upheld by the caller.
    let edition = unsafe { id_from_raw(edition_ptr, edition_len, Edition::resolve) }?;
    // A build without the anatomy tables or a matcher's data reviews nothing, as for an edition
    // it lacks.
    let request = ReviewRequest::new(edition, medium)
        .map_err(|_| TP_STATUS_UNSUPPORTED)?
        .shown(usize::try_from(shown).unwrap_or(usize::MAX));
    let outcome = review_tier::review(input, &request, &options).map_err(operation_status)?;
    try_box(TpReview {
        result: Ok(outcome),
        request,
    })
    .ok_or(TP_STATUS_ALLOCATION_FAILED)
}

#[cfg(feature = "experimental")]
/// Review raw encoded bytes with `review` under an installed edition, within the caps in
/// `options`, keeping at most `shown` locations. An input over the input cap gives
/// `TP_STATUS_INPUT_TOO_LARGE` and a review that needs more output or storage than its caps
/// `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY`, with no handle: an unfinished
/// review is never a result.
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `options` must be non-null and valid for reads.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - `out_review` must be non-null and writable.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_review_bytes(
    edition_ptr: *const u8,
    edition_len: usize,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    medium: TpMedium,
    shown: u32,
    options: *const tp_options_t,
    out_review: *mut *mut TpReview,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_handle(out_review, || {
            let input = slice_from_raw(input_ptr, input_len)
                .ok_or(TP_STATUS_INVALID_ARGUMENT)
                .and_then(|bytes| byte_input(encoding, bytes));
            review(edition_ptr, edition_len, input, medium, shown, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Review native-endian UTF-16 code units, as [`tp_review_bytes`]; locations count code units.
///
/// # Safety
/// - If `edition_len > 0`, `edition_ptr` must be non-null and valid for `edition_len` bytes.
/// - `options` must be non-null and valid for reads.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - `out_review` must be non-null and writable.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_review_utf16(
    edition_ptr: *const u8,
    edition_len: usize,
    units_ptr: *const u16,
    units_len: usize,
    medium: TpMedium,
    shown: u32,
    options: *const tp_options_t,
    out_review: *mut *mut TpReview,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_handle(out_review, || {
            let input = slice_from_raw(units_ptr, units_len)
                .map(Input::Utf16Units)
                .ok_or(TP_STATUS_INVALID_ARGUMENT);
            review(edition_ptr, edition_len, input, medium, shown, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Free a review handle (`NULL` is a safe no-op).
///
/// # Safety
/// `review` must either be `NULL` or a handle returned by `tp_review_*` that has not already been
/// freed and has no active concurrent readers.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_review_free(review: *mut TpReview) {
    // SAFETY: Upheld by the caller.
    unsafe { free_handle(review) }
}

#[cfg(feature = "experimental")]
/// Return the review outcome, or `TP_REVIEW_INVALID` if `review == NULL`.
///
/// # Safety
/// If `review` is non-null, it must point to a live `TpReview`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_review_outcome(review: *const TpReview) -> TpReviewOutcome {
    // SAFETY: Upheld by the caller.
    match unsafe { review.as_ref() }.map(|r| &r.result) {
        Some(Ok(ReviewOutcome::Complete(done))) => match done.outcome() {
            review_tier::Outcome::Attention => TP_REVIEW_ATTENTION,
            _ => TP_REVIEW_CLEAR,
        },
        Some(Ok(ReviewOutcome::InvalidEncoding(..))) => TP_REVIEW_INVALID_ENCODING,
        Some(Err(_)) | None => TP_REVIEW_INVALID,
    }
}

#[cfg(feature = "experimental")]
/// Write the review as JSON, the document `text-inspect` and the debugger read: `classification`,
/// `edition`, `format`, `medium` and `outcome` always, then the classes, counts, locations,
/// reasons, rules and warnings of a completed review, or the place an invalid input stops being
/// well formed.
///
/// # Safety
/// - `review` must be `NULL` or point to a live `TpReview`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_review_json(
    review: *const TpReview,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `review` is `NULL` or live.
        let Some(review) = (unsafe { review.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: `out_buf`/`out_len` validity upheld by caller.
        unsafe {
            write_text(out_buf, out_cap, out_len, |sink| {
                review_tier::write_json(sink, &review.request, &review.result, false)
            })
        }
    })
}

#[cfg(feature = "experimental")]
/// Why a transform or cleaning gave no result: a status, with a diagnostic when it has one.
#[cfg(feature = "experimental")]
enum Stop {
    Status(TpStatus),
    /// The recipe is not one: `TP_STATUS_POLICY_ERROR`.
    Recipe(RecipeError),
    /// The recipe names an edition this build does not install: `TP_STATUS_UNSUPPORTED`.
    RecipeEdition(String),
    /// The operation at this index needs data this build lacks: `TP_STATUS_UNSUPPORTED`.
    Unavailable {
        index: usize,
        operation: &'static str,
        edition: Edition,
    },
    /// The policy and the recipe name other editions: `TP_STATUS_INVALID_ARGUMENT`.
    EditionMismatch {
        policy: Edition,
        recipe: Edition,
    },
}

#[cfg(feature = "experimental")]
impl Stop {
    const fn status(&self) -> TpStatus {
        match self {
            Self::Status(status) => *status,
            Self::Recipe(_) => TP_STATUS_POLICY_ERROR,
            Self::RecipeEdition(_) | Self::Unavailable { .. } => TP_STATUS_UNSUPPORTED,
            Self::EditionMismatch { .. } => TP_STATUS_INVALID_ARGUMENT,
        }
    }
}

#[cfg(feature = "experimental")]
impl From<TpStatus> for Stop {
    fn from(status: TpStatus) -> Self {
        Self::Status(status)
    }
}

#[cfg(feature = "experimental")]
impl fmt::Display for Stop {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(_) => Ok(()),
            Self::Recipe(error) => write!(out, "not a recipe: {error}"),
            Self::RecipeEdition(id) => write!(out, "{}", EditionNotInstalled(id)),
            Self::Unavailable {
                index,
                operation,
                edition,
            } => write!(
                out,
                "recipe operation {index} ({operation}) needs Unicode data this build lacks for edition {}",
                edition.id()
            ),
            Self::EditionMismatch { policy, recipe } => write!(
                out,
                "the policy is under edition {} and the recipe under {}; both must name one",
                policy.id(),
                recipe.id()
            ),
        }
    }
}

#[cfg(feature = "experimental")]
/// The recipe in the `recipe_len` bytes at `recipe_ptr`, read from its text form.
///
/// # Safety
/// If `recipe_len > 0`, `recipe_ptr` must be non-null and valid for `recipe_len` bytes.
#[cfg(feature = "experimental")]
unsafe fn recipe_from_raw(recipe_ptr: *const u8, recipe_len: usize) -> Result<Recipe, Stop> {
    // SAFETY: Upheld by the caller.
    let bytes = unsafe { slice_from_raw(recipe_ptr, recipe_len) }
        .ok_or(Stop::Status(TP_STATUS_INVALID_ARGUMENT))?;
    let text = std::str::from_utf8(bytes).map_err(|error| {
        Stop::Recipe(RecipeError::Syntax {
            at: error.valid_up_to(),
        })
    })?;
    text.parse::<Recipe>().map_err(|error| match error {
        RecipeError::UnknownEdition => Stop::RecipeEdition(
            text.strip_prefix(RECIPE_PREFIX)
                .and_then(|rest| rest.strip_prefix(':'))
                .and_then(|rest| rest.split_once(':'))
                .map_or("", |(edition, _)| edition)
                .to_owned(),
        ),
        error => Stop::Recipe(error),
    })
}

#[cfg(feature = "experimental")]
/// A copy of `text` whose allocation can fail.
#[cfg(feature = "experimental")]
fn copy_text(text: &str) -> Result<String, TpStatus> {
    let mut copy = String::new();
    copy.try_reserve_exact(text.len())
        .map_err(|_| TP_STATUS_ALLOCATION_FAILED)?;
    copy.push_str(text);
    Ok(copy)
}

#[cfg(feature = "experimental")]
/// The JSON `write` produces, in a string allocated to its measured length.
#[cfg(feature = "experimental")]
fn render(write: impl Fn(&mut Sink<'_>) -> fmt::Result) -> Result<String, TpStatus> {
    let mut counter = Sink::counter();
    write(&mut counter).map_err(|_| TP_STATUS_INTERNAL_ERROR)?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(counter.len())
        .map_err(|_| TP_STATUS_ALLOCATION_FAILED)?;
    buf.resize(counter.len(), 0);
    let mut sink = Sink::buffer(&mut buf);
    let written = write(&mut sink).map(|()| sink.len());
    if written != Ok(buf.len()) {
        return Err(TP_STATUS_INTERNAL_ERROR);
    }
    String::from_utf8(buf).map_err(|_| TP_STATUS_INTERNAL_ERROR)
}

#[cfg(feature = "experimental")]
fn changes_status(error: ChangesError) -> TpStatus {
    match error {
        ChangesError::Operation(error) => operation_status(error),
        _ => TP_STATUS_INTERNAL_ERROR,
    }
}

#[cfg(feature = "experimental")]
/// The handle for a transform's result: the proposed text, the record of `changes` and the
/// history, and the admission of a cleaning.
#[cfg(feature = "experimental")]
fn cleaning_handle(
    transformed: &cleaning::Transformed<'_>,
    changes: Option<&Changes<'_>>,
    unit: InputUnit,
    ingress: &json::Ingress,
    admission: Option<TpAdmission>,
) -> Result<*mut TpCleaning, Stop> {
    let style = Style {
        edition: transformed.history().recipe().edition(),
        ascii: false,
    };
    let base = transformed
        .consumed_signature()
        .map_or(0, |signature| signature.end);
    let ingress = json::Ingress {
        signature: transformed.consumed_signature(),
        ..ingress.clone()
    };
    let record = render(|sink| {
        let offsets = InputOffsets::new(transformed.original(), unit, base);
        json::cleaning(
            sink,
            style,
            changes,
            offsets,
            transformed.history(),
            &ingress,
        )
    })?;
    let handle = TpCleaning {
        proposed: Some(copy_text(transformed.as_str())?),
        admission,
        record,
    };
    Ok(try_box(handle).ok_or(TP_STATUS_ALLOCATION_FAILED)?)
}

#[cfg(feature = "experimental")]
/// The result of a transform that stopped: a handle for a malformed input, else why it stopped.
fn transform_stop(error: TransformError, recipe: &Recipe) -> Result<*mut TpCleaning, Stop> {
    match error {
        TransformError::InvalidEncoding(failure, ingress) => malformed_handle(&failure, &ingress),
        TransformError::Unavailable { operation } => Err(Stop::Unavailable {
            index: operation,
            operation: recipe
                .operations()
                .get(operation)
                .map_or("", cleaning::Operation::name),
            edition: recipe.edition(),
        }),
        TransformError::Operation(error) => Err(operation_status(error).into()),
        _ => Err(TP_STATUS_INTERNAL_ERROR.into()),
    }
}

#[cfg(feature = "experimental")]
fn malformed_handle(
    failure: &EncodingFailure,
    ingress: &IngressInfo,
) -> Result<*mut TpCleaning, Stop> {
    let handle = TpCleaning {
        proposed: None,
        admission: None,
        record: render(|sink| json::malformed_input(sink, failure, ingress))?,
    };
    Ok(try_box(handle).ok_or(TP_STATUS_ALLOCATION_FAILED)?)
}

#[cfg(feature = "experimental")]
/// Run the recipe in the `recipe_len` bytes at `recipe_ptr` over `input` and, with a policy,
/// admit the proposed text under it.
///
/// # Safety
/// `policy` and `options` must be `NULL` or valid for reads for the call, and if
/// `recipe_len > 0`, `recipe_ptr` must be non-null and valid for `recipe_len` bytes.
#[cfg(feature = "experimental")]
unsafe fn run_recipe(
    policy: Option<*const TpPolicy>,
    recipe_ptr: *const u8,
    recipe_len: usize,
    input: Result<Input<'_>, TpStatus>,
    options: *const tp_options_t,
) -> Result<*mut TpCleaning, Stop> {
    // SAFETY: Upheld by the caller.
    let policy = match policy.map(|policy| unsafe { policy.as_ref() }) {
        Some(None) => return Err(TP_STATUS_INVALID_ARGUMENT.into()),
        Some(Some(policy)) => Some(&policy.policy),
        None => None,
    };
    // SAFETY: Upheld by the caller.
    let options = unsafe { options_from_ffi(options) }?;
    let input = input?;
    // SAFETY: Upheld by the caller.
    let recipe = unsafe { recipe_from_raw(recipe_ptr, recipe_len) }?;
    let unit = InputUnit::of(&input);
    let ingress = json::Ingress::of(&input);
    let Some(policy) = policy else {
        return match cleaning::transform(&recipe, input, &options) {
            Ok(transformed) => {
                let changes = change_view::proposed_changes(&transformed, &options)
                    .map_err(changes_status)?;
                cleaning_handle(&transformed, Some(&changes), unit, &ingress, None)
            }
            Err(error) => transform_stop(error, &recipe),
        };
    };
    if policy.edition() != recipe.edition() {
        return Err(Stop::EditionMismatch {
            policy: policy.edition(),
            recipe: recipe.edition(),
        });
    }
    match cleaning::clean(&recipe, policy, input, &options) {
        Ok(cleaned) => {
            let changes = change_view::cleaned_changes(&cleaned, &options)
                .transpose()
                .map_err(changes_status)?;
            let admission = TpAdmission {
                admission: cleaned.admission().clone(),
                edition: policy.edition(),
                checks_not_run: cleaned
                    .refused()
                    .map_or(0, |refused| refused.checks_not_run(policy).bits()),
            };
            cleaning_handle(
                cleaned.transformed(),
                changes.as_ref(),
                unit,
                &ingress,
                Some(admission),
            )
        }
        Err(error) => transform_stop(error, &recipe),
    }
}

#[cfg(feature = "experimental")]
/// Check the diagnostic descriptor, clear `*out`, then store the handle `make` gives, or write
/// why it stopped to the diagnostic.
///
/// # Safety
/// `out` must be `NULL` or writable, and `diagnostic` as for [`begin_diagnostic`].
#[cfg(feature = "experimental")]
unsafe fn store_cleaning(
    out: *mut *mut TpCleaning,
    diagnostic: *mut tp_diagnostic_t,
    make: impl FnOnce() -> Result<*mut TpCleaning, Stop>,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    let diagnostic = match unsafe { begin_diagnostic(diagnostic) } {
        Ok(diagnostic) => diagnostic,
        Err(status) => {
            if !out.is_null() {
                // SAFETY: `out` is non-null and the caller guarantees it is writable.
                unsafe { *out = ptr::null_mut() };
            }
            return status;
        }
    };
    let mut stopped = None;
    // SAFETY: Upheld by the caller.
    let status = unsafe {
        store_handle(out, || {
            make().map_err(|stop| {
                let status = stop.status();
                stopped = Some(stop);
                status
            })
        })
    };
    if let Some(stop) = stopped {
        // SAFETY: Checked above and upheld by the caller.
        unsafe { diagnose(diagnostic.as_ref(), &stop) };
    }
    status
}

#[cfg(feature = "experimental")]
/// Experimental: run the recipe whose text form is the `recipe_len` bytes at `recipe_ptr` over
/// raw encoded bytes, within the caps in `options`.
///
/// # Safety
/// - If `recipe_len > 0`, `recipe_ptr` must be non-null and valid for `recipe_len` bytes.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - `options` must be non-null and valid for reads.
/// - `out_cleaning` must be non-null and writable.
/// - If non-null, `diagnostic` must be writable for the `size` it starts with, and its `buf`
///   writable for `cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_transform_bytes(
    recipe_ptr: *const u8,
    recipe_len: usize,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    options: *const tp_options_t,
    out_cleaning: *mut *mut TpCleaning,
    diagnostic: *mut tp_diagnostic_t,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_cleaning(out_cleaning, diagnostic, || {
            let input = slice_from_raw(input_ptr, input_len)
                .ok_or(TP_STATUS_INVALID_ARGUMENT)
                .and_then(|bytes| byte_input(encoding, bytes));
            run_recipe(None, recipe_ptr, recipe_len, input, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Experimental: [`tp_transform_bytes`] for native-endian UTF-16 code units.
///
/// # Safety
/// - If `recipe_len > 0`, `recipe_ptr` must be non-null and valid for `recipe_len` bytes.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - `options` must be non-null and valid for reads.
/// - `out_cleaning` must be non-null and writable.
/// - If non-null, `diagnostic` must be writable for the `size` it starts with, and its `buf`
///   writable for `cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_transform_utf16(
    recipe_ptr: *const u8,
    recipe_len: usize,
    units_ptr: *const u16,
    units_len: usize,
    options: *const tp_options_t,
    out_cleaning: *mut *mut TpCleaning,
    diagnostic: *mut tp_diagnostic_t,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_cleaning(out_cleaning, diagnostic, || {
            let input = slice_from_raw(units_ptr, units_len)
                .map(Input::Utf16Units)
                .ok_or(TP_STATUS_INVALID_ARGUMENT);
            run_recipe(None, recipe_ptr, recipe_len, input, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Experimental: run the recipe over raw encoded bytes, then admit the whole proposed text under
/// `policy`, within the caps in `options`.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - If `recipe_len > 0`, `recipe_ptr` must be non-null and valid for `recipe_len` bytes.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - `out_cleaning` must be non-null and writable.
/// - If non-null, `diagnostic` must be writable for the `size` it starts with, and its `buf`
///   writable for `cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_clean_bytes(
    policy: *const TpPolicy,
    recipe_ptr: *const u8,
    recipe_len: usize,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    options: *const tp_options_t,
    out_cleaning: *mut *mut TpCleaning,
    diagnostic: *mut tp_diagnostic_t,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_cleaning(out_cleaning, diagnostic, || {
            let input = slice_from_raw(input_ptr, input_len)
                .ok_or(TP_STATUS_INVALID_ARGUMENT)
                .and_then(|bytes| byte_input(encoding, bytes));
            run_recipe(Some(policy), recipe_ptr, recipe_len, input, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Experimental: [`tp_clean_bytes`] for native-endian UTF-16 code units.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - If `recipe_len > 0`, `recipe_ptr` must be non-null and valid for `recipe_len` bytes.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - `out_cleaning` must be non-null and writable.
/// - If non-null, `diagnostic` must be writable for the `size` it starts with, and its `buf`
///   writable for `cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_clean_utf16(
    policy: *const TpPolicy,
    recipe_ptr: *const u8,
    recipe_len: usize,
    units_ptr: *const u16,
    units_len: usize,
    options: *const tp_options_t,
    out_cleaning: *mut *mut TpCleaning,
    diagnostic: *mut tp_diagnostic_t,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    unsafe {
        store_cleaning(out_cleaning, diagnostic, || {
            let input = slice_from_raw(units_ptr, units_len)
                .map(Input::Utf16Units)
                .ok_or(TP_STATUS_INVALID_ARGUMENT);
            run_recipe(Some(policy), recipe_ptr, recipe_len, input, options)
        })
    }
}

#[cfg(feature = "experimental")]
/// Free a cleaning handle (`NULL` is a safe no-op), with the admission it lends.
///
/// # Safety
/// `cleaning` must either be `NULL` or a handle returned by `tp_transform_*` or `tp_clean_*`
/// that has not already been freed and has no active concurrent readers.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_cleaning_free(cleaning: *mut TpCleaning) {
    // SAFETY: Upheld by the caller.
    unsafe { free_handle(cleaning) }
}

#[cfg(feature = "experimental")]
/// Return the cleaning outcome, or `TP_CLEANING_INVALID` if `cleaning == NULL`.
///
/// # Safety
/// If `cleaning` is non-null, it must point to a live `TpCleaning`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_cleaning_outcome(cleaning: *const TpCleaning) -> TpCleaningOutcome {
    // SAFETY: Upheld by the caller.
    match unsafe { cleaning.as_ref() }.map(|c| c.proposed.is_some()) {
        Some(true) => TP_CLEANING_COMPLETE,
        Some(false) => TP_CLEANING_INVALID_ENCODING,
        None => TP_CLEANING_INVALID,
    }
}

#[cfg(feature = "experimental")]
/// Borrow the proposed UTF-8 text: what the recipe made of the input, never accepted text.
///
/// # Safety
/// - `cleaning` must be `NULL` or point to a live `TpCleaning`.
/// - `out_ptr` and `out_len` must be non-null and writable.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_cleaning_proposed_utf8(
    cleaning: *const TpCleaning,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Caller guarantees `cleaning` is `NULL` or live.
        let bytes = match unsafe { cleaning.as_ref() }.map(|c| c.proposed.as_deref()) {
            Some(Some(proposed)) => Ok(proposed.as_bytes()),
            Some(None) => Err(TP_STATUS_UNSUPPORTED),
            None => Err(TP_STATUS_INVALID_ARGUMENT),
        };
        // SAFETY: Caller guarantees the out pointers are `NULL` or writable.
        unsafe { borrow_bytes(bytes, out_ptr, out_len) }
    })
}

#[cfg(feature = "experimental")]
/// Borrow the admission of a cleaning's proposed text, valid until `tp_cleaning_free(cleaning)`;
/// `NULL` for a transform, a malformed input or `NULL`.
///
/// # Safety
/// `cleaning` must be `NULL` or point to a live `TpCleaning`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_cleaning_admission(cleaning: *const TpCleaning) -> *const TpAdmission {
    // SAFETY: Upheld by the caller.
    unsafe { cleaning.as_ref() }
        .and_then(|c| c.admission.as_ref())
        .map_or(ptr::null(), ptr::from_ref)
}

#[cfg(feature = "experimental")]
/// Write the cleaning record as record JSON: the net changes and the history, or where a
/// malformed input stops being well formed.
///
/// # Safety
/// - `cleaning` must be `NULL` or point to a live `TpCleaning`.
/// - `out_len` must be non-null and writable.
/// - If `out_cap > 0`, `out_buf` must be non-null and writable for `out_cap` bytes.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_cleaning_json(
    cleaning: *const TpCleaning,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
            return status;
        }
        // SAFETY: Caller guarantees `cleaning` is `NULL` or live.
        let Some(cleaning) = (unsafe { cleaning.as_ref() }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        // SAFETY: `out_buf`/`out_len` validity upheld by caller.
        unsafe {
            write_text(out_buf, out_cap, out_len, |sink| {
                sink.write_str(&cleaning.record)
            })
        }
    })
}

#[cfg(feature = "experimental")]
/// Admit `input` under `policy` and write the check as JSON ([`text_policy::check`]).
///
/// # Safety
/// `policy` and `options` must be `NULL` or valid for reads for the call, `out_len` `NULL` or
/// writable, and `out_buf` writable for `out_cap` bytes when `out_cap > 0`.
#[cfg(feature = "experimental")]
unsafe fn check_json(
    policy: *const TpPolicy,
    input: Result<Input<'_>, TpStatus>,
    options: *const tp_options_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    // SAFETY: Upheld by the caller.
    if let Err(status) = unsafe { begin_text(out_buf, out_cap, out_len) } {
        return status;
    }
    // SAFETY: Upheld by the caller.
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        return TP_STATUS_INVALID_ARGUMENT;
    };
    // SAFETY: Upheld by the caller.
    let options = match unsafe { options_from_ffi(options) } {
        Ok(options) => options,
        Err(status) => return status,
    };
    let input = match input {
        Ok(input) => input,
        Err(status) => return status,
    };
    let unit = InputUnit::of(&input);
    let checked = match text_policy::check::check(&policy.policy, input, &options) {
        Ok(checked) => checked,
        Err(text_policy::check::CheckError::Operation(error)) => return operation_status(error),
        Err(_) => return TP_STATUS_INTERNAL_ERROR,
    };
    let changes = match checked
        .cleaned()
        .map(|cleaned| change_view::cleaned_changes(cleaned, &options))
    {
        Some(Some(Ok(changes))) => Some(changes),
        Some(Some(Err(error))) => return changes_status(error),
        Some(None) => return TP_STATUS_INTERNAL_ERROR,
        None => None,
    };
    let (original, base) = checked.cleaned().map_or(("", 0), |cleaned| {
        let transformed = cleaned.transformed();
        (
            transformed.original(),
            transformed
                .consumed_signature()
                .map_or(0, |signature| signature.end),
        )
    });
    let style = Style {
        edition: policy.policy.edition(),
        ascii: false,
    };
    // SAFETY: Upheld by the caller.
    unsafe {
        write_text(out_buf, out_cap, out_len, |sink| {
            json::check(
                sink,
                style,
                &checked,
                changes.as_ref(),
                InputOffsets::new(original, unit, base),
            )
        })
    }
}

#[cfg(feature = "experimental")]
/// Experimental: admit raw encoded bytes under `policy` and write what a form shows as JSON: whether
/// the policy accepted the value, the accepted text, each finding of a refusal in words and the
/// changes of a pass. A buffer too small gets `TP_STATUS_BUFFER_TOO_SMALL` and the size needed;
/// the call is repeated in full on a retry.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - If `input_len > 0`, `input_ptr` must be non-null and valid for `input_len` bytes.
/// - `out_len` must be non-null and writable, and `out_buf` writable for `out_cap` bytes when
///   `out_cap > 0`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_check_bytes(
    policy: *const TpPolicy,
    encoding: TpEncoding,
    input_ptr: *const u8,
    input_len: usize,
    options: *const tp_options_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        unsafe {
            let input = slice_from_raw(input_ptr, input_len)
                .ok_or(TP_STATUS_INVALID_ARGUMENT)
                .and_then(|bytes| byte_input(encoding, bytes));
            check_json(policy, input, options, out_buf, out_cap, out_len)
        }
    })
}

#[cfg(feature = "experimental")]
/// Experimental: [`tp_check_bytes`] for native-endian UTF-16 code units.
///
/// # Safety
/// - `policy` and `options` must be non-null and valid for reads.
/// - If `units_len > 0`, `units_ptr` must be non-null, 2-byte aligned, and valid for `units_len` `u16`s.
/// - `out_len` must be non-null and writable, and `out_buf` writable for `out_cap` bytes when
///   `out_cap > 0`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_check_utf16(
    policy: *const TpPolicy,
    units_ptr: *const u16,
    units_len: usize,
    options: *const tp_options_t,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        unsafe {
            let input = slice_from_raw(units_ptr, units_len)
                .map(Input::Utf16Units)
                .ok_or(TP_STATUS_INVALID_ARGUMENT);
            check_json(policy, input, options, out_buf, out_cap, out_len)
        }
    })
}

/// The input a batch entry names: native code units as [`tp_admit_utf16`] takes them, or bytes
/// in a byte encoding as [`tp_admit_bytes`] takes them.
///
/// # Safety
/// `entry.ptr` must be valid for `entry.len` units of its encoding when it is non-null and
/// aligned.
#[cfg(feature = "experimental")]
unsafe fn batch_input<'a>(entry: &tp_input_t) -> Result<Input<'a>, TpStatus> {
    if entry.encoding == TP_ENCODING_UTF16_NATIVE {
        // SAFETY: Upheld by the caller.
        unsafe { slice_from_raw(entry.ptr.cast::<u16>(), entry.len) }
            .map(Input::Utf16Units)
            .ok_or(TP_STATUS_INVALID_ARGUMENT)
    } else {
        // SAFETY: Upheld by the caller.
        unsafe { slice_from_raw(entry.ptr.cast::<u8>(), entry.len) }
            .ok_or(TP_STATUS_INVALID_ARGUMENT)
            .and_then(|bytes| byte_input(entry.encoding, bytes))
    }
}

#[cfg(feature = "experimental")]
/// Experimental: admit each of `count` inputs under `policy` within one `options`, as
/// [`tp_admit_bytes`] or [`tp_admit_utf16`] admits it alone: input `i`'s status goes to
/// `out_statuses[i]` and its handle, null unless the status is OK, to `out_admissions[i]`. A
/// failure of what the inputs share (the policy, the caps or the input array) is every input's
/// status and the call's.
///
/// # Safety
/// - `policy` and `options` must be `NULL` or valid for reads.
/// - When `count > 0`, `inputs` must be `NULL` or valid for `count` entries, each valid for its
///   `len` units, and `out_admissions` and `out_statuses` `NULL` or writable for `count` entries;
///   the three arrays must not overlap.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
#[cfg(feature = "experimental")]
pub unsafe extern "C" fn tp_admit_many(
    policy: *const TpPolicy,
    inputs: *const tp_input_t,
    count: usize,
    options: *const tp_options_t,
    keep_refused_text: u8,
    out_admissions: *mut *mut TpAdmission,
    out_statuses: *mut TpStatus,
) -> TpStatus {
    run_status_ffi(|| {
        // SAFETY: Upheld by the caller.
        let (Some(admissions), Some(statuses)) = (unsafe {
            (
                slice_from_raw_mut(out_admissions, count),
                slice_from_raw_mut(out_statuses, count),
            )
        }) else {
            return TP_STATUS_INVALID_ARGUMENT;
        };
        admissions.fill(ptr::null_mut());
        // SAFETY: Upheld by the caller.
        let shared = unsafe {
            admission_arguments(policy, options, keep_refused_text).and_then(|arguments| {
                slice_from_raw(inputs, count)
                    .map(|inputs| (arguments, inputs))
                    .ok_or(TP_STATUS_INVALID_ARGUMENT)
            })
        };
        let ((policy, options), inputs) = match shared {
            Ok(shared) => shared,
            Err(status) => {
                statuses.fill(status);
                return status;
            }
        };
        for ((entry, admission), status) in inputs.iter().zip(admissions).zip(statuses) {
            // Each input on its own, as one call admits it: a panic fails that input alone.
            let made = catch_unwind(AssertUnwindSafe(|| {
                // SAFETY: Upheld by the caller.
                admit_checked(policy, unsafe { batch_input(entry) }?, &options)
            }))
            .unwrap_or(Err(TP_STATUS_INTERNAL_ERROR));
            (*admission, *status) = match made {
                Ok(handle) => (handle, TP_STATUS_OK),
                Err(failed) => (ptr::null_mut(), failed),
            };
        }
        TP_STATUS_OK
    })
}

#[cfg(feature = "experimental")]
/// Experimental tier 7: every experimental call, as typed function pointers in an exact layout.
/// [`tp_experimental_api`] returns the one table, which is immutable and lives as long as the
/// library. A later tier is a new table type, never this one grown, and a library that drops
/// tier 7 returns `NULL` for it, so a program built for it starts and keeps stable admission.
#[repr(C)]
#[derive(Clone, Copy)]
#[cfg(feature = "experimental")]
pub struct tp_experimental_v7_t {
    pub admission_checks_not_run: unsafe extern "C" fn(*const TpAdmission) -> TpChecks,
    pub admission_finding_count: unsafe extern "C" fn(*const TpAdmission, *mut usize) -> TpStatus,
    pub admission_finding:
        unsafe extern "C" fn(*const TpAdmission, usize, *mut tp_finding_t) -> TpStatus,
    pub admission_finding_reason:
        unsafe extern "C" fn(*const TpAdmission, usize, usize, *mut tp_violation_t) -> TpStatus,
    pub admission_finding_name:
        unsafe extern "C" fn(*const TpAdmission, usize, *mut u8, usize, *mut usize) -> TpStatus,
    pub admission_finding_describe:
        unsafe extern "C" fn(*const TpAdmission, usize, *mut u8, usize, *mut usize) -> TpStatus,
    pub admission_findings_json:
        unsafe extern "C" fn(*const TpAdmission, *mut u8, usize, *mut usize) -> TpStatus,
    pub inspection_format: unsafe extern "C" fn(*mut *const u8, *mut usize) -> TpStatus,
    pub inspect_bytes: unsafe extern "C" fn(
        *const u8,
        usize,
        TpEncoding,
        *const u8,
        usize,
        *const tp_inspection_request_t,
        *const tp_options_t,
        *mut *mut TpInspection,
    ) -> TpStatus,
    pub inspect_utf16: unsafe extern "C" fn(
        *const u8,
        usize,
        *const u16,
        usize,
        *const tp_inspection_request_t,
        *const tp_options_t,
        *mut *mut TpInspection,
    ) -> TpStatus,
    pub inspection_outcome: unsafe extern "C" fn(*const TpInspection) -> TpInspectionOutcome,
    pub inspection_json:
        unsafe extern "C" fn(*const TpInspection, *mut u8, usize, *mut usize) -> TpStatus,
    pub inspection_free: unsafe extern "C" fn(*mut TpInspection),
    pub review_bytes: unsafe extern "C" fn(
        *const u8,
        usize,
        TpEncoding,
        *const u8,
        usize,
        TpMedium,
        u32,
        *const tp_options_t,
        *mut *mut TpReview,
    ) -> TpStatus,
    pub review_utf16: unsafe extern "C" fn(
        *const u8,
        usize,
        *const u16,
        usize,
        TpMedium,
        u32,
        *const tp_options_t,
        *mut *mut TpReview,
    ) -> TpStatus,
    pub review_outcome: unsafe extern "C" fn(*const TpReview) -> TpReviewOutcome,
    pub review_json: unsafe extern "C" fn(*const TpReview, *mut u8, usize, *mut usize) -> TpStatus,
    pub review_free: unsafe extern "C" fn(*mut TpReview),
    pub transform_bytes: unsafe extern "C" fn(
        *const u8,
        usize,
        TpEncoding,
        *const u8,
        usize,
        *const tp_options_t,
        *mut *mut TpCleaning,
        *mut tp_diagnostic_t,
    ) -> TpStatus,
    pub transform_utf16: unsafe extern "C" fn(
        *const u8,
        usize,
        *const u16,
        usize,
        *const tp_options_t,
        *mut *mut TpCleaning,
        *mut tp_diagnostic_t,
    ) -> TpStatus,
    pub clean_bytes: unsafe extern "C" fn(
        *const TpPolicy,
        *const u8,
        usize,
        TpEncoding,
        *const u8,
        usize,
        *const tp_options_t,
        *mut *mut TpCleaning,
        *mut tp_diagnostic_t,
    ) -> TpStatus,
    pub clean_utf16: unsafe extern "C" fn(
        *const TpPolicy,
        *const u8,
        usize,
        *const u16,
        usize,
        *const tp_options_t,
        *mut *mut TpCleaning,
        *mut tp_diagnostic_t,
    ) -> TpStatus,
    pub cleaning_outcome: unsafe extern "C" fn(*const TpCleaning) -> TpCleaningOutcome,
    pub cleaning_proposed_utf8:
        unsafe extern "C" fn(*const TpCleaning, *mut *const u8, *mut usize) -> TpStatus,
    pub cleaning_admission: unsafe extern "C" fn(*const TpCleaning) -> *const TpAdmission,
    pub cleaning_json:
        unsafe extern "C" fn(*const TpCleaning, *mut u8, usize, *mut usize) -> TpStatus,
    pub cleaning_free: unsafe extern "C" fn(*mut TpCleaning),
    pub check_bytes: unsafe extern "C" fn(
        *const TpPolicy,
        TpEncoding,
        *const u8,
        usize,
        *const tp_options_t,
        *mut u8,
        usize,
        *mut usize,
    ) -> TpStatus,
    pub check_utf16: unsafe extern "C" fn(
        *const TpPolicy,
        *const u16,
        usize,
        *const tp_options_t,
        *mut u8,
        usize,
        *mut usize,
    ) -> TpStatus,
    pub scalar_name:
        unsafe extern "C" fn(*const u8, usize, u32, *mut u8, usize, *mut usize) -> TpStatus,
    pub admit_many: unsafe extern "C" fn(
        *const TpPolicy,
        *const tp_input_t,
        usize,
        *const tp_options_t,
        u8,
        *mut *mut TpAdmission,
        *mut TpStatus,
    ) -> TpStatus,
}

#[cfg(feature = "experimental")]
/// The tier-7 table [`tp_experimental_api`] lends.
#[cfg(feature = "experimental")]
static EXPERIMENTAL_V7: tp_experimental_v7_t = tp_experimental_v7_t {
    admission_checks_not_run: tp_admission_checks_not_run,
    admission_finding_count: tp_admission_finding_count,
    admission_finding: tp_admission_finding,
    admission_finding_reason: tp_admission_finding_reason,
    admission_finding_name: tp_admission_finding_name,
    admission_finding_describe: tp_admission_finding_describe,
    admission_findings_json: tp_admission_findings_json,
    inspection_format: tp_inspection_format,
    inspect_bytes: tp_inspect_bytes,
    inspect_utf16: tp_inspect_utf16,
    inspection_outcome: tp_inspection_outcome,
    inspection_json: tp_inspection_json,
    inspection_free: tp_inspection_free,
    review_bytes: tp_review_bytes,
    review_utf16: tp_review_utf16,
    review_outcome: tp_review_outcome,
    review_json: tp_review_json,
    review_free: tp_review_free,
    transform_bytes: tp_transform_bytes,
    transform_utf16: tp_transform_utf16,
    clean_bytes: tp_clean_bytes,
    clean_utf16: tp_clean_utf16,
    cleaning_outcome: tp_cleaning_outcome,
    cleaning_proposed_utf8: tp_cleaning_proposed_utf8,
    cleaning_admission: tp_cleaning_admission,
    cleaning_json: tp_cleaning_json,
    cleaning_free: tp_cleaning_free,
    check_bytes: tp_check_bytes,
    check_utf16: tp_check_utf16,
    scalar_name: tp_scalar_name,
    admit_many: tp_admit_many,
};

/// Return the experimental function table of `requested_version` when this library implements
/// exactly that tier, or `NULL`: 7 gives a [`tp_experimental_v7_t`]. The table is immutable,
/// needs no release and is valid until the library is unloaded. This function is stable: every
/// library of this major version exports it, even one with no experimental tier at all.
#[unsafe(no_mangle)]
pub extern "C" fn tp_experimental_api(requested_version: u32) -> *const c_void {
    #[cfg(feature = "experimental")]
    if requested_version == EXPERIMENTAL_TIER {
        return ptr::from_ref(&EXPERIMENTAL_V7).cast();
    }
    #[cfg(not(feature = "experimental"))]
    let _ = requested_version;
    ptr::null()
}

/// WebAssembly linear-memory allocator keeping 8-byte alignment, exported by a WebAssembly
/// module alone: the header declares it only when compiling for WebAssembly.
///
/// Returns a valid non-null 8-byte aligned pointer for `size == 0`, and returns `NULL`
/// on overflow or allocation failure without aborting.
#[cfg_attr(target_arch = "wasm32", unsafe(export_name = "tp_wasm_alloc"))]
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
#[cfg_attr(target_arch = "wasm32", unsafe(export_name = "tp_wasm_dealloc"))]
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
