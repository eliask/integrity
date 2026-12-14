//! Execution allowances, cancellation, workspace reuse, and engine-requested storage accounting.

use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;
use std::mem::size_of;
#[cfg(target_has_atomic = "8")]
use std::sync::atomic::{AtomicBool, Ordering};

use bounded_unicode::{Edition, Meter};

use crate::accounting::{Accounting, WorkMeter};
use crate::evaluation::{Evaluation, MeasureOutcome, PolicyIdentity, inspect_in_execution};
use crate::ingress::Input;
use crate::location::{Attribution, EditMap, Offset, SourceId, SourceInfo, Span, SpanSet};
use crate::{Exhaustion, Profile, RepairLedger, ReportOptions};

/// Identifier for the resource-accounting rules used by [`Execution`] and [`Budget`].
pub const ACCOUNTING_EDITION: &str = "text-policy-accounting-v1";

/// Bounds chosen by the caller for one operation or shared [`Execution`].
///
/// Storage bounds follow the **engine-requested live allocation layouts** model:
/// the engine computes each buffer's deterministic target capacity, charges
/// `(target_cap - old_requested_cap) * size_of::<T>()` via checked arithmetic
/// before calling `try_reserve_exact`, and never uses uncharged allocator slack
/// past `requested_cap`. Allocator rounding, heap metadata headers, and transient
/// relocation old+new block overlap during `realloc` are outside the tracked bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    input_bytes: u64,
    output_bytes: u64,
    working_storage_bytes: u64,
    work: u64,
    optional_work: Option<u64>,
    optional_storage_bytes: Option<u64>,
}

impl Budget {
    /// Construct a zeroed baseline budget with unconstrained working storage and unset optional pools.
    ///
    /// `input_bytes`, `output_bytes`, and `work` start at `0`,
    /// `working_storage_bytes` defaults to `u64::MAX` unless narrowed with
    /// [`Budget::with_working_storage_bytes`], and `optional_work` / `optional_storage_bytes`
    /// start as `None`:
    /// - On one-shot [`crate::Profile::evaluate`], [`crate::Profile::evaluate_with_options`],
    ///   and [`crate::inspect_input`], `None` draws optional reporting from remaining caller-authorized
    ///   `work` / `working_storage_bytes` left after mandatory admission completes.
    /// - On shared [`Execution`], `None` gives `0` optional work / storage so optional reporting
    ///   never steals mandatory resources reserved for other calls.
    ///
    /// For production entry points, prefer [`Budget::for_max_input`]; for a truly zero-initialized,
    /// fail-closed budget, use [`Budget::zero`].
    pub const fn new() -> Self {
        Self {
            input_bytes: 0,
            output_bytes: 0,
            working_storage_bytes: u64::MAX,
            work: 0,
            optional_work: None,
            optional_storage_bytes: None,
        }
    }

    /// Construct a truly zero-initialized, fail-closed budget.
    ///
    /// All mandatory bounds (`input_bytes`, `output_bytes`, `working_storage_bytes`, `work`)
    /// are `0`, and optional reporting pools (`optional_work`, `optional_storage_bytes`) are `Some(0)`.
    pub const fn zero() -> Self {
        Self {
            input_bytes: 0,
            output_bytes: 0,
            working_storage_bytes: 0,
            work: 0,
            optional_work: Some(0),
            optional_storage_bytes: Some(0),
        }
    }

    /// Documented default budget sized from the largest input byte length the caller accepts.
    ///
    /// Never pass an untrusted input's own length to this constructor; pass the caller's
    /// configured maximum accepted input size so the bound cannot be defeated by oversized inputs.
    ///
    /// Derived defaults (all using saturating arithmetic):
    /// - `input_bytes`: `max_input_bytes`
    /// - `output_bytes`: `4 * max_input_bytes`
    /// - `working_storage_bytes`: `64 * max_input_bytes + 65_536`
    /// - `work`: `256 * max_input_bytes + 65_536`
    /// - `optional_work`: `Some(128 * max_input_bytes + 65_536)`
    /// - `optional_storage_bytes`: `Some(64 * max_input_bytes + 65_536)`
    pub const fn for_max_input(max_input_bytes: u64) -> Self {
        Self {
            input_bytes: max_input_bytes,
            output_bytes: max_input_bytes.saturating_mul(4),
            working_storage_bytes: max_input_bytes.saturating_mul(64).saturating_add(65_536),
            work: max_input_bytes.saturating_mul(256).saturating_add(65_536),
            optional_work: Some(max_input_bytes.saturating_mul(128).saturating_add(65_536)),
            optional_storage_bytes: Some(max_input_bytes.saturating_mul(64).saturating_add(65_536)),
        }
    }

    /// Set the aggregate input byte allowance.
    pub const fn with_input_bytes(mut self, bytes: u64) -> Self {
        self.input_bytes = bytes;
        self
    }

    /// Set the aggregate materialized output byte allowance.
    pub const fn with_output_bytes(mut self, bytes: u64) -> Self {
        self.output_bytes = bytes;
        self
    }

    /// Set the peak simultaneous mandatory working-storage allowance in bytes.
    pub const fn with_working_storage_bytes(mut self, bytes: u64) -> Self {
        self.working_storage_bytes = bytes;
        self
    }

    /// Set the mandatory work unit allowance.
    pub const fn with_work(mut self, work: u64) -> Self {
        self.work = work;
        self
    }

    /// Set the separate optional reporting work unit allowance.
    pub const fn with_optional_work(mut self, work: u64) -> Self {
        self.optional_work = Some(work);
        self
    }

    /// Set the separate optional reporting storage allowance in bytes.
    pub const fn with_optional_storage_bytes(mut self, bytes: u64) -> Self {
        self.optional_storage_bytes = Some(bytes);
        self
    }

    /// Configured aggregate input byte allowance.
    pub const fn input_bytes(&self) -> u64 {
        self.input_bytes
    }

    /// Configured aggregate materialized output byte allowance.
    pub const fn output_bytes(&self) -> u64 {
        self.output_bytes
    }

    /// Configured mandatory working-storage allowance in bytes.
    pub const fn working_storage_bytes(&self) -> u64 {
        self.working_storage_bytes
    }

    /// Configured mandatory work unit allowance.
    pub const fn work(&self) -> u64 {
        self.work
    }

    /// Configured separate optional reporting work unit allowance, if explicitly set.
    pub const fn optional_work(&self) -> Option<u64> {
        self.optional_work
    }

    /// Configured separate optional reporting storage allowance in bytes, if explicitly set.
    pub const fn optional_storage_bytes(&self) -> Option<u64> {
        self.optional_storage_bytes
    }
}

impl Default for Budget {
    fn default() -> Self {
        Self::new()
    }
}

/// Resource usage observed across an [`Execution`].
///
/// Storage metrics follow the **engine-requested live allocation layouts** model:
/// only `requested_cap * size_of::<T>()` bytes are counted (allocator rounding,
/// metadata headers, and transient realloc old+new overlap are outside this bound).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExecutionUsage {
    pub(crate) input_bytes: u64,
    pub(crate) output_bytes: u64,
    pub(crate) work: u64,
    pub(crate) optional_work: u64,
    pub(crate) live_working_storage_bytes: u64,
    pub(crate) peak_working_storage_bytes: u64,
    pub(crate) live_optional_storage_bytes: u64,
    pub(crate) peak_optional_storage_bytes: u64,
}

impl ExecutionUsage {
    /// Total input bytes charged against this execution.
    pub const fn input_bytes(&self) -> u64 {
        self.input_bytes
    }

    /// Total materialized output bytes charged against this execution.
    pub const fn output_bytes(&self) -> u64 {
        self.output_bytes
    }

    /// Cumulative mandatory work units charged against this execution.
    pub const fn work(&self) -> u64 {
        self.work
    }

    /// Cumulative optional reporting work units charged against this execution.
    pub const fn optional_work(&self) -> u64 {
        self.optional_work
    }

    /// Currently retained mandatory working-storage bytes on this execution.
    pub const fn live_working_storage_bytes(&self) -> u64 {
        self.live_working_storage_bytes
    }

    /// Peak simultaneous mandatory working-storage bytes observed on this execution.
    pub const fn peak_working_storage_bytes(&self) -> u64 {
        self.peak_working_storage_bytes
    }

    /// Currently retained optional reporting storage bytes on this execution.
    pub const fn live_optional_storage_bytes(&self) -> u64 {
        self.live_optional_storage_bytes
    }

    /// Peak simultaneous optional reporting storage bytes observed on this execution.
    pub const fn peak_optional_storage_bytes(&self) -> u64 {
        self.peak_optional_storage_bytes
    }
}

/// Cooperative cancellation signal polled before work charges and registration.
///
/// Implementations must be fast and side-effect free; this trait works across
/// standard targets, single-threaded WASM hosts, and targets without atomics.
pub trait CancelSignal {
    /// Return `true` once cancellation has been requested.
    fn is_cancelled(&self) -> bool;
}

impl<T: CancelSignal + ?Sized> CancelSignal for &T {
    fn is_cancelled(&self) -> bool {
        (**self).is_cancelled()
    }
}

/// Zero-allocation, single-threaded cancellation flag portable to targets without atomics.
#[derive(Debug, Default)]
pub struct LocalCancelFlag {
    cancelled: Cell<bool>,
}

impl LocalCancelFlag {
    /// Construct an uncancelled local flag with zero allocation.
    pub const fn new() -> Self {
        Self {
            cancelled: Cell::new(false),
        }
    }

    /// Signal cancellation.
    pub fn cancel(&self) {
        self.cancelled.set(true);
    }

    /// Whether cancellation has been signalled.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.get()
    }
}

impl CancelSignal for LocalCancelFlag {
    fn is_cancelled(&self) -> bool {
        Self::is_cancelled(self)
    }
}

/// Zero-allocation, thread-safe cancellation flag backed by an atomic byte.
#[cfg(target_has_atomic = "8")]
#[derive(Debug, Default)]
pub struct CancelFlag {
    cancelled: AtomicBool,
}

#[cfg(target_has_atomic = "8")]
impl CancelFlag {
    /// Construct an uncancelled atomic flag with zero allocation.
    pub const fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
        }
    }

    /// Signal cancellation across threads.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Whether cancellation has been signalled.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

#[cfg(target_has_atomic = "8")]
impl CancelSignal for CancelFlag {
    fn is_cancelled(&self) -> bool {
        Self::is_cancelled(self)
    }
}

/// Cloneable, thread-safe owned cancellation handle.
///
/// Note: `CancelToken::new()` uses `Arc::new` on stable Rust 1.95 because `Arc::try_new`
/// is unstable (`E0658`). Callers requiring strictly fallible or zero-allocation cancellation,
/// or targeting platforms without pointer-width atomics (such as `thumbv6m-none-eabi`),
/// should use [`CancelFlag`], [`LocalCancelFlag`], or a custom [`CancelSignal`].
#[cfg(target_has_atomic = "ptr")]
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    inner: std::sync::Arc<CancelFlag>,
}

#[cfg(target_has_atomic = "ptr")]
impl CancelToken {
    /// Create a new uncancelled token.
    pub fn new() -> Self {
        Self {
            inner: std::sync::Arc::new(CancelFlag::new()),
        }
    }

    /// Signal cancellation to all executions attached to this token.
    pub fn cancel(&self) {
        self.inner.cancel();
    }

    /// Whether cancellation has been signalled.
    pub fn is_cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }
}

#[cfg(target_has_atomic = "ptr")]
impl CancelSignal for CancelToken {
    fn is_cancelled(&self) -> bool {
        Self::is_cancelled(self)
    }
}

enum CancelSource<'c> {
    None,
    Borrowed(&'c dyn CancelSignal),
    #[cfg(target_has_atomic = "ptr")]
    Token(CancelToken),
}

impl CancelSource<'_> {
    fn is_cancelled(&self) -> bool {
        match self {
            Self::None => false,
            Self::Borrowed(signal) => signal.is_cancelled(),
            #[cfg(target_has_atomic = "ptr")]
            Self::Token(token) => token.is_cancelled(),
        }
    }

    fn as_dyn(&self) -> Option<&dyn CancelSignal> {
        match self {
            Self::None => None,
            Self::Borrowed(signal) => Some(*signal),
            #[cfg(target_has_atomic = "ptr")]
            Self::Token(token) => Some(token),
        }
    }
}

/// Error returned when [`Execution::register_source`] cannot register an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RegisterError {
    WorkingStorageExhausted,
    WorkExhausted,
    InputBytesExhausted,
    Cancelled,
    AllocationFailed,
}

impl fmt::Display for RegisterError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::WorkingStorageExhausted => "working storage budget exhausted during registration",
            Self::WorkExhausted => "work budget exhausted during registration",
            Self::InputBytesExhausted => "input byte budget exhausted during registration",
            Self::Cancelled => "execution cancelled during registration",
            Self::AllocationFailed => "memory allocation failed during registration",
        })
    }
}

impl std::error::Error for RegisterError {}

/// Caller error returned when a shared-execution operation receives an invalid or foreign handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExecutionError {
    ForeignSource,
    InvalidSource,
    WorkingStorageExhausted,
    AllocationFailed,
}

impl fmt::Display for ExecutionError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::ForeignSource => "source handle belongs to another or dropped execution",
            Self::InvalidSource => "source handle does not match a valid registered source",
            Self::WorkingStorageExhausted => "working storage budget exhausted",
            Self::AllocationFailed => "memory allocation failed",
        })
    }
}

impl std::error::Error for ExecutionError {}

/// Mandatory admission requirements charged against primary execution allowances.
///
/// Unlike [`ReportOptions`], requirements declared here draw from mandatory `work`
/// and `working_storage_bytes` and fail closed to [`crate::Outcome::Incomplete`] if
/// resources are exhausted rather than omitting the required data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdmissionRequirements {
    require_edit_map: bool,
}

impl AdmissionRequirements {
    /// Construct default admission requirements (`require_edit_map: false`).
    pub const fn new() -> Self {
        Self {
            require_edit_map: false,
        }
    }

    /// Require [`EditMap`] construction and delivery on `Pass` as mandatory resources.
    pub const fn with_require_edit_map(mut self, required: bool) -> Self {
        self.require_edit_map = required;
        self
    }

    /// Whether [`EditMap`] delivery on `Pass` is required as a mandatory admission artifact.
    pub const fn require_edit_map(&self) -> bool {
        self.require_edit_map
    }
}

/// Internal storage-cap account tracking engine-requested live capacity and peak bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StorageAccount {
    limit: u64,
    live_bytes: u64,
    peak_bytes: u64,
}

impl StorageAccount {
    pub(crate) const fn new(limit: u64) -> Self {
        Self {
            limit,
            live_bytes: 0,
            peak_bytes: 0,
        }
    }

    pub(crate) const fn remaining(&self) -> u64 {
        self.limit.saturating_sub(self.live_bytes)
    }

    pub(crate) const fn live_bytes(&self) -> u64 {
        self.live_bytes
    }

    pub(crate) const fn peak_bytes(&self) -> u64 {
        self.peak_bytes
    }

    pub(crate) fn reserve(&mut self, bytes: u64) -> Result<(), ()> {
        let next_live = self.live_bytes.checked_add(bytes).ok_or(())?;
        if next_live > self.limit {
            return Err(());
        }
        self.live_bytes = next_live;
        if next_live > self.peak_bytes {
            self.peak_bytes = next_live;
        }
        Ok(())
    }

    pub(crate) fn release(&mut self, bytes: u64) {
        self.live_bytes = self.live_bytes.saturating_sub(bytes);
    }

    pub(crate) fn restore_live(&mut self, live_bytes: u64) {
        self.live_bytes = live_bytes.min(self.limit);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StorageFail {
    WorkingStorage,
    AllocationFailed,
}

pub(crate) fn grow_tracked_vec<T>(
    vec: &mut Vec<T>,
    requested_cap: &mut usize,
    needed_cap: usize,
    doubling: bool,
    storage: Option<&mut StorageAccount>,
) -> Result<(), StorageFail> {
    if needed_cap <= *requested_cap {
        return Ok(());
    }
    let elem_size = u64::try_from(size_of::<T>()).map_err(|_| StorageFail::WorkingStorage)?;
    let target_cap = if doubling {
        if needed_cap <= 4 {
            4
        } else {
            requested_cap.saturating_mul(2).max(needed_cap)
        }
    } else {
        needed_cap
    };

    let delta_bytes = u64::try_from(target_cap - *requested_cap)
        .ok()
        .and_then(|d| d.checked_mul(elem_size))
        .ok_or(StorageFail::WorkingStorage)?;

    if let Some(acc) = storage {
        acc.reserve(delta_bytes)
            .map_err(|()| StorageFail::WorkingStorage)?;
        let additional = target_cap.saturating_sub(vec.len());
        if vec.try_reserve_exact(additional).is_err() {
            acc.release(delta_bytes);
            return Err(StorageFail::AllocationFailed);
        }
    } else {
        let additional = target_cap.saturating_sub(vec.len());
        if vec.try_reserve_exact(additional).is_err() {
            return Err(StorageFail::AllocationFailed);
        }
    }

    *requested_cap = target_cap;
    Ok(())
}

pub(crate) fn shrink_tracked_vec_exact<T>(
    vec: &mut Vec<T>,
    requested_cap: &mut usize,
    storage: Option<&mut StorageAccount>,
) {
    let len = vec.len();
    if len >= *requested_cap {
        return;
    }
    let Ok(elem_size) = u64::try_from(size_of::<T>()) else {
        return;
    };
    let Some(new_bytes) = u64::try_from(len)
        .ok()
        .and_then(|n| n.checked_mul(elem_size))
    else {
        return;
    };
    let old_cap = *requested_cap;
    let Some(old_bytes) = u64::try_from(old_cap)
        .ok()
        .and_then(|n| n.checked_mul(elem_size))
    else {
        return;
    };
    if let Some(acc) = storage {
        if acc.reserve(new_bytes).is_err() {
            return;
        }
        let mut exact = Vec::new();
        if exact.try_reserve_exact(len).is_err() {
            acc.release(new_bytes);
            return;
        }
        exact.append(vec);
        *vec = exact;
        *requested_cap = len;
        acc.release(old_bytes);
    } else {
        let mut exact = Vec::new();
        if exact.try_reserve_exact(len).is_ok() {
            exact.append(vec);
            *vec = exact;
            *requested_cap = len;
        }
    }
}

pub(crate) fn grow_tracked_string(
    buf: &mut String,
    requested_cap: &mut usize,
    needed_cap: usize,
    doubling: bool,
    storage: Option<&mut StorageAccount>,
) -> Result<(), StorageFail> {
    if needed_cap <= *requested_cap {
        return Ok(());
    }
    let target_cap = if doubling {
        if needed_cap <= 64 {
            64
        } else {
            requested_cap.saturating_mul(2).max(needed_cap)
        }
    } else {
        needed_cap
    };

    let delta_bytes =
        u64::try_from(target_cap - *requested_cap).map_err(|_| StorageFail::WorkingStorage)?;

    if let Some(acc) = storage {
        acc.reserve(delta_bytes)
            .map_err(|()| StorageFail::WorkingStorage)?;
        let additional = target_cap.saturating_sub(buf.len());
        if buf.try_reserve_exact(additional).is_err() {
            acc.release(delta_bytes);
            return Err(StorageFail::AllocationFailed);
        }
    } else {
        let additional = target_cap.saturating_sub(buf.len());
        if buf.try_reserve_exact(additional).is_err() {
            return Err(StorageFail::AllocationFailed);
        }
    }

    *requested_cap = target_cap;
    Ok(())
}

#[derive(Debug)]
pub(crate) struct TrackedVec<T> {
    pub(crate) inner: Vec<T>,
    pub(crate) requested_cap: usize,
}

impl<T> Default for TrackedVec<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> TrackedVec<T> {
    pub(crate) const fn new() -> Self {
        Self {
            inner: Vec::new(),
            requested_cap: 0,
        }
    }

    pub(crate) fn requested_bytes(&self) -> u64 {
        u64::try_from(self.requested_cap)
            .unwrap_or(u64::MAX)
            .saturating_mul(u64::try_from(size_of::<T>()).unwrap_or(u64::MAX))
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        &self.inner
    }

    pub(crate) fn try_push(
        &mut self,
        value: T,
        storage: Option<&mut StorageAccount>,
    ) -> Result<(), StorageFail> {
        let needed = self
            .inner
            .len()
            .checked_add(1)
            .ok_or(StorageFail::WorkingStorage)?;
        if needed > self.requested_cap {
            grow_tracked_vec(
                &mut self.inner,
                &mut self.requested_cap,
                needed,
                true,
                storage,
            )?;
        }
        self.inner.push(value);
        Ok(())
    }

    pub(crate) fn try_reserve_exact(
        &mut self,
        additional: usize,
        storage: Option<&mut StorageAccount>,
    ) -> Result<(), StorageFail> {
        let needed = self
            .inner
            .len()
            .checked_add(additional)
            .ok_or(StorageFail::WorkingStorage)?;
        if needed > self.requested_cap {
            grow_tracked_vec(
                &mut self.inner,
                &mut self.requested_cap,
                needed,
                false,
                storage,
            )?;
        }
        Ok(())
    }

    pub(crate) fn reservation_delta_bytes(&self, additional: usize) -> Result<u64, StorageFail> {
        let needed = self
            .inner
            .len()
            .checked_add(additional)
            .ok_or(StorageFail::WorkingStorage)?;
        if needed <= self.requested_cap {
            return Ok(0);
        }
        let delta_elems = needed - self.requested_cap;
        let elem_bytes = u64::try_from(size_of::<T>()).map_err(|_| StorageFail::WorkingStorage)?;
        u64::try_from(delta_elems)
            .ok()
            .and_then(|n| n.checked_mul(elem_bytes))
            .ok_or(StorageFail::WorkingStorage)
    }

    pub(crate) fn replace_from(&mut self, mut next: Self, storage: Option<&mut StorageAccount>) {
        let old_bytes = self.requested_bytes();
        self.inner = std::mem::take(&mut next.inner);
        self.requested_cap = std::mem::take(&mut next.requested_cap);
        if let Some(acc) = storage {
            acc.release(old_bytes);
        }
    }

    pub(crate) fn into_vec(self) -> Vec<T> {
        self.inner
    }

    pub(crate) fn release(&mut self, storage: Option<&mut StorageAccount>) {
        let bytes = self.requested_bytes();
        self.inner = Vec::new();
        self.requested_cap = 0;
        if let Some(acc) = storage {
            acc.release(bytes);
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct TrackedString {
    pub(crate) inner: String,
    pub(crate) requested_cap: usize,
}

impl TrackedString {
    pub(crate) const fn new() -> Self {
        Self {
            inner: String::new(),
            requested_cap: 0,
        }
    }

    pub(crate) fn clear_retaining_capacity(&mut self) {
        self.inner.clear();
    }

    pub(crate) fn release_storage(&mut self) {
        self.inner = String::new();
        self.requested_cap = 0;
    }

    pub(crate) fn retained_bytes(&self) -> u64 {
        u64::try_from(self.requested_cap).unwrap_or(u64::MAX)
    }

    pub(crate) fn release(&mut self, storage: Option<&mut StorageAccount>) {
        let bytes = self.retained_bytes();
        self.inner = String::new();
        self.requested_cap = 0;
        if let Some(acc) = storage {
            acc.release(bytes);
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.inner
    }
}

/// Caller-owned reusable text workspace backing one live [`Evaluation`] at a time.
///
/// Passing a `Workspace` to [`Profile::evaluate_into`] binds the returned [`Evaluation`] to
/// the workspace's mutable borrow, preventing [`Workspace::reset`] or [`Workspace::release_storage`]
/// while the evaluation is alive:
///
/// ```compile_fail
/// use text_policy::{Budget, Execution, Input, PolicyBuilder, Repertoire, ReportOptions, Workspace};
///
/// let profile = PolicyBuilder::new()
///     .repertoire(Repertoire::unrestricted())
///     .compile()
///     .unwrap();
/// let mut exec = Execution::new(Budget::for_max_input(64));
/// let src = exec.register_source(Input::str("hello")).unwrap();
/// let mut ws = Workspace::new();
/// let eval = profile.evaluate_into(src, &mut exec, &mut ws, &ReportOptions::new()).unwrap();
/// ws.reset(); // Cannot reset while `eval` borrows `ws`.
/// let _ = eval.accepted();
/// ```
///
/// Dropping `eval` releases the borrow so [`Workspace::reset`] can reuse the retained
/// allocations without new heap growth:
///
/// ```
/// use text_policy::{Budget, Execution, Input, PolicyBuilder, Repertoire, ReportOptions, Workspace};
///
/// let profile = PolicyBuilder::new()
///     .repertoire(Repertoire::unrestricted())
///     .compile()
///     .unwrap();
/// let mut exec = Execution::new(Budget::for_max_input(64));
/// let src = exec.register_source(Input::str("hello")).unwrap();
/// let mut ws = Workspace::new();
/// let eval = profile.evaluate_into(src, &mut exec, &mut ws, &ReportOptions::new()).unwrap();
/// assert_eq!(eval.accepted().unwrap().as_str(), "hello");
/// drop(eval);
/// ws.reset();
/// ```
#[derive(Debug, Default)]
pub struct Workspace {
    pub(crate) output: TrackedString,
    pub(crate) temporary: TrackedString,
}

impl Workspace {
    /// Create an empty reusable workspace with `0` retained bytes.
    pub const fn new() -> Self {
        Self {
            output: TrackedString::new(),
            temporary: TrackedString::new(),
        }
    }

    /// Clear logical buffer contents while retaining allocated capacities (`retained_bytes` unchanged).
    pub fn reset(&mut self) {
        self.output.clear_retaining_capacity();
        self.temporary.clear_retaining_capacity();
    }

    /// Drop internal allocations and reset [`Workspace::retained_bytes`] to `0`.
    pub fn release_storage(&mut self) {
        self.output.release_storage();
        self.temporary.release_storage();
    }

    /// Engine-requested buffer capacity in bytes currently retained by this workspace.
    pub fn retained_bytes(&self) -> u64 {
        self.output
            .retained_bytes()
            .saturating_add(self.temporary.retained_bytes())
    }
}

#[derive(Clone, Debug)]
enum ExecutionIdentity {
    #[cfg(target_has_atomic = "ptr")]
    Shared(std::sync::Arc<()>),
    #[cfg(not(target_has_atomic = "ptr"))]
    Shared(std::rc::Rc<()>),
    Scoped,
}

#[derive(Clone, Debug)]
pub(crate) struct WeakIdentity {
    #[cfg(target_has_atomic = "ptr")]
    weak: std::sync::Weak<()>,
    #[cfg(not(target_has_atomic = "ptr"))]
    weak: std::rc::Weak<()>,
}

impl PartialEq for WeakIdentity {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(target_has_atomic = "ptr")]
        {
            std::sync::Weak::ptr_eq(&self.weak, &other.weak)
        }
        #[cfg(not(target_has_atomic = "ptr"))]
        {
            std::rc::Weak::ptr_eq(&self.weak, &other.weak)
        }
    }
}

impl Eq for WeakIdentity {}

impl WeakIdentity {
    pub(crate) fn to_handle_identity(&self) -> SourceIdentity {
        SourceIdentity::Shared(self.clone())
    }
}

#[derive(Clone, Debug)]
pub(crate) enum SourceIdentity {
    Shared(WeakIdentity),
    Scoped,
}

impl ExecutionIdentity {
    fn new_shared() -> Self {
        #[cfg(target_has_atomic = "ptr")]
        {
            Self::Shared(std::sync::Arc::new(()))
        }
        #[cfg(not(target_has_atomic = "ptr"))]
        {
            Self::Shared(std::rc::Rc::new(()))
        }
    }

    fn weak(&self) -> Option<WeakIdentity> {
        match self {
            #[cfg(target_has_atomic = "ptr")]
            Self::Shared(arc) => Some(WeakIdentity {
                weak: std::sync::Arc::downgrade(arc),
            }),
            #[cfg(not(target_has_atomic = "ptr"))]
            Self::Shared(rc) => Some(WeakIdentity {
                weak: std::rc::Rc::downgrade(rc),
            }),
            Self::Scoped => None,
        }
    }

    fn to_source_identity(&self) -> SourceIdentity {
        match self.weak() {
            Some(weak) => SourceIdentity::Shared(weak),
            None => SourceIdentity::Scoped,
        }
    }

    fn matches(&self, other: &SourceIdentity) -> bool {
        match (self, other) {
            (Self::Shared(strong), SourceIdentity::Shared(weak)) => {
                #[cfg(target_has_atomic = "ptr")]
                {
                    weak.weak
                        .upgrade()
                        .is_some_and(|up| std::sync::Arc::ptr_eq(strong, &up))
                }
                #[cfg(not(target_has_atomic = "ptr"))]
                {
                    weak.weak
                        .upgrade()
                        .is_some_and(|up| std::rc::Rc::ptr_eq(strong, &up))
                }
            }
            (Self::Scoped, SourceIdentity::Scoped) => true,
            _ => false,
        }
    }
}

/// Registered input handle bound to a specific [`Execution`].
#[derive(Clone, Debug)]
pub struct SourceHandle<'a> {
    id: SourceId,
    input: Input<'a>,
    identity: SourceIdentity,
}

impl<'a> SourceHandle<'a> {
    pub(crate) fn new(id: SourceId, input: Input<'a>, identity: SourceIdentity) -> Self {
        Self {
            id,
            input,
            identity,
        }
    }

    /// The opaque [`SourceId`] assigned to this source within its [`Execution`].
    pub const fn id(&self) -> SourceId {
        self.id
    }

    /// Borrowed input payload for this handle.
    pub const fn input(&self) -> Input<'a> {
        self.input
    }
}

/// Token representing a live working-storage reservation acquired via
/// [`Execution::reserve_working_storage`].
#[derive(Debug, PartialEq, Eq)]
#[must_use = "release reservations via Execution::release_working_storage"]
pub struct StorageReservation {
    bytes: u64,
    identity: WeakIdentity,
}

impl StorageReservation {
    /// Reserved byte count represented by this token.
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// Lifetime-branded working-storage reservation acquired inside [`Execution::with_scope`].
///
/// The invariant `'id` brand prevents releasing a reservation on a different scope:
///
/// ```compile_fail
/// use text_policy::{Budget, Execution};
///
/// Execution::with_scope(Budget::for_max_input(64), |scope_a| {
///     let res = scope_a.reserve_working_storage(16).unwrap();
///     Execution::with_scope(Budget::for_max_input(64), |scope_b| {
///         scope_b.release_working_storage(res);
///     });
/// });
/// ```
#[derive(Debug, PartialEq, Eq)]
#[must_use = "release reservations via ExecutionScope::release_working_storage"]
pub struct BrandedStorageReservation<'id> {
    bytes: u64,
    _brand: PhantomData<fn(&'id ()) -> &'id ()>,
}

impl<'id> BrandedStorageReservation<'id> {
    /// Reserved byte count represented by this token.
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SourceEntry {
    pub(crate) info: SourceInfo,
    pub(crate) len: Offset,
    pub(crate) link_index: Option<usize>,
}

pub(crate) struct ProvenanceLink {
    pub(crate) edit_map: EditMap,
}

/// Adapter work meter bound to an [`Execution`]'s mandatory work and cancellation signal.
pub struct ExecutionMeter<'e, 'c> {
    execution: &'e mut Execution<'c>,
}

impl Meter for ExecutionMeter<'_, '_> {
    type Error = Exhaustion;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        self.execution.charge_work(units)
    }
}

/// Shared execution state holding remaining allowances, cancellation, registered sources,
/// and multi-step provenance across chained operations.
pub struct Execution<'c> {
    identity: ExecutionIdentity,
    remaining_input_bytes: u64,
    used_input_bytes: u64,
    remaining_output_bytes: u64,
    used_output_bytes: u64,
    remaining_work: u64,
    used_work: u64,
    remaining_optional_work: u64,
    used_optional_work: u64,
    mandatory_storage: StorageAccount,
    optional_storage: StorageAccount,
    reserved_adapter_bytes: u64,
    provenance_payload_bytes: u64,
    cancel: CancelSource<'c>,
    next_source_id: u64,
    sources: TrackedVec<SourceEntry>,
    provenance_links: TrackedVec<ProvenanceLink>,
}

impl Execution<'static> {
    /// Create a new shared execution with the given [`Budget`] and no cancellation signal.
    pub fn new(budget: Budget) -> Self {
        Self::with_identity_and_cancel(budget, ExecutionIdentity::new_shared(), CancelSource::None)
    }

    /// Create a new shared execution attached to an owned [`CancelToken`].
    #[cfg(target_has_atomic = "ptr")]
    pub fn with_cancel_token(budget: Budget, token: CancelToken) -> Self {
        Self::with_identity_and_cancel(
            budget,
            ExecutionIdentity::new_shared(),
            CancelSource::Token(token),
        )
    }

    /// Run a zero-allocation lifetime-branded execution scope where source-handle ownership
    /// is enforced statically by the compiler via the invariant `'id` brand.
    pub fn with_scope<R>(
        budget: Budget,
        f: impl for<'id> FnOnce(&mut ExecutionScope<'static, 'id>) -> R,
    ) -> R {
        let execution =
            Self::with_identity_and_cancel(budget, ExecutionIdentity::Scoped, CancelSource::None);
        let mut scope = ExecutionScope {
            execution,
            _brand: PhantomData,
        };
        f(&mut scope)
    }
}

impl<'c> Execution<'c> {
    /// Create a new shared execution polling a borrowed [`CancelSignal`].
    pub fn with_cancel_signal(budget: Budget, signal: &'c dyn CancelSignal) -> Self {
        Self::with_identity_and_cancel(
            budget,
            ExecutionIdentity::new_shared(),
            CancelSource::Borrowed(signal),
        )
    }

    /// Run a zero-allocation lifetime-branded execution scope attached to a borrowed [`CancelSignal`].
    pub fn with_cancel_scope<R>(
        budget: Budget,
        signal: &'c dyn CancelSignal,
        f: impl for<'id> FnOnce(&mut ExecutionScope<'c, 'id>) -> R,
    ) -> R {
        let execution = Self::with_identity_and_cancel(
            budget,
            ExecutionIdentity::Scoped,
            CancelSource::Borrowed(signal),
        );
        let mut scope = ExecutionScope {
            execution,
            _brand: PhantomData,
        };
        f(&mut scope)
    }

    fn with_identity_and_cancel(
        budget: Budget,
        identity: ExecutionIdentity,
        cancel: CancelSource<'c>,
    ) -> Self {
        Self {
            identity,
            remaining_input_bytes: budget.input_bytes(),
            used_input_bytes: 0,
            remaining_output_bytes: budget.output_bytes(),
            used_output_bytes: 0,
            remaining_work: budget.work(),
            used_work: 0,
            remaining_optional_work: budget.optional_work().unwrap_or(0),
            used_optional_work: 0,
            mandatory_storage: StorageAccount::new(budget.working_storage_bytes()),
            optional_storage: StorageAccount::new(budget.optional_storage_bytes().unwrap_or(0)),
            reserved_adapter_bytes: 0,
            provenance_payload_bytes: 0,
            cancel,
            next_source_id: 1,
            sources: TrackedVec::new(),
            provenance_links: TrackedVec::new(),
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Resource accounting edition identifier for this execution.
    pub const fn accounting_edition(&self) -> &'static str {
        ACCOUNTING_EDITION
    }

    /// Current cumulative and live/peak resource usage across this execution.
    pub const fn usage(&self) -> ExecutionUsage {
        ExecutionUsage {
            input_bytes: self.used_input_bytes,
            output_bytes: self.used_output_bytes,
            work: self.used_work,
            optional_work: self.used_optional_work,
            live_working_storage_bytes: self.mandatory_storage.live_bytes(),
            peak_working_storage_bytes: self.mandatory_storage.peak_bytes(),
            live_optional_storage_bytes: self.optional_storage.live_bytes(),
            peak_optional_storage_bytes: self.optional_storage.peak_bytes(),
        }
    }

    /// Look up source metadata for any [`SourceId`] registered or produced in this execution.
    pub fn source_info(&self, id: SourceId) -> Option<&SourceInfo> {
        self.find_source_entry(id).map(|entry| &entry.info)
    }

    fn find_source_entry(&self, id: SourceId) -> Option<&SourceEntry> {
        let slice = self.sources.as_slice();
        let idx = slice
            .binary_search_by_key(&id, |entry| entry.info.id())
            .ok()?;
        slice.get(idx)
    }

    /// Register an external input with this execution, charging `input_bytes`, work, and
    /// metadata working storage.
    pub fn register_source<'a>(
        &mut self,
        input: Input<'a>,
    ) -> Result<SourceHandle<'a>, RegisterError> {
        if self.is_cancelled() {
            return Err(RegisterError::Cancelled);
        }
        let byte_len = input_byte_len(input).ok_or(RegisterError::InputBytesExhausted)?;
        let unit_len = input_unit_len(input).ok_or(RegisterError::InputBytesExhausted)?;
        self.charge_input_bytes(byte_len).map_err(|ex| match ex {
            Exhaustion::Cancelled => RegisterError::Cancelled,
            _ => RegisterError::InputBytesExhausted,
        })?;
        self.charge_work(1).map_err(|ex| match ex {
            Exhaustion::Cancelled => RegisterError::Cancelled,
            _ => RegisterError::WorkExhausted,
        })?;

        let id = SourceId::new(self.next_source_id);
        let entry = SourceEntry {
            info: input.source_info(id, crate::SourceStage::Original),
            len: unit_len,
            link_index: None,
        };
        if let Err(err) = self
            .sources
            .try_push(entry, Some(&mut self.mandatory_storage))
        {
            return Err(match err {
                StorageFail::WorkingStorage => RegisterError::WorkingStorageExhausted,
                StorageFail::AllocationFailed => RegisterError::AllocationFailed,
            });
        }
        self.next_source_id = self
            .next_source_id
            .checked_add(1)
            .ok_or(RegisterError::WorkingStorageExhausted)?;

        Ok(SourceHandle::new(
            id,
            input,
            self.identity.to_source_identity(),
        ))
    }

    /// Charge `bytes` against this execution's aggregate input-byte allowance.
    pub fn charge_input_bytes(&mut self, bytes: u64) -> Result<(), Exhaustion> {
        if self.is_cancelled() {
            return Err(Exhaustion::Cancelled);
        }
        let next = self
            .remaining_input_bytes
            .checked_sub(bytes)
            .ok_or(Exhaustion::InputBytes)?;
        self.remaining_input_bytes = next;
        self.used_input_bytes = self.used_input_bytes.saturating_add(bytes);
        Ok(())
    }

    /// Charge `bytes` against this execution's aggregate output-byte allowance.
    pub fn charge_output_bytes(&mut self, bytes: u64) -> Result<(), Exhaustion> {
        if self.is_cancelled() {
            return Err(Exhaustion::Cancelled);
        }
        let next = self
            .remaining_output_bytes
            .checked_sub(bytes)
            .ok_or(Exhaustion::OutputBytes)?;
        self.remaining_output_bytes = next;
        self.used_output_bytes = self.used_output_bytes.saturating_add(bytes);
        Ok(())
    }

    /// Reserve `bytes` of mandatory working storage on behalf of an adapter.
    pub fn reserve_working_storage(
        &mut self,
        bytes: u64,
    ) -> Result<StorageReservation, Exhaustion> {
        if self.is_cancelled() {
            return Err(Exhaustion::Cancelled);
        }
        let Some(identity) = self.identity.weak() else {
            return Err(Exhaustion::Internal);
        };
        let next_reserved = self
            .reserved_adapter_bytes
            .checked_add(bytes)
            .ok_or(Exhaustion::WorkingStorage)?;
        self.mandatory_storage
            .reserve(bytes)
            .map_err(|()| Exhaustion::WorkingStorage)?;
        self.reserved_adapter_bytes = next_reserved;
        Ok(StorageReservation { bytes, identity })
    }

    /// Release a [`StorageReservation`] acquired from [`Execution::reserve_working_storage`].
    pub fn release_working_storage(&mut self, reservation: StorageReservation) {
        let matches = match &self.identity {
            ExecutionIdentity::Shared(strong) => {
                #[cfg(target_has_atomic = "ptr")]
                {
                    reservation
                        .identity
                        .weak
                        .upgrade()
                        .is_some_and(|up| std::sync::Arc::ptr_eq(strong, &up))
                }
                #[cfg(not(target_has_atomic = "ptr"))]
                {
                    reservation
                        .identity
                        .weak
                        .upgrade()
                        .is_some_and(|up| std::rc::Rc::ptr_eq(strong, &up))
                }
            }
            ExecutionIdentity::Scoped => false,
        };
        if matches {
            self.reserved_adapter_bytes = self
                .reserved_adapter_bytes
                .saturating_sub(reservation.bytes);
            self.mandatory_storage.release(reservation.bytes);
        }
    }

    fn reserve_scoped_working_storage(&mut self, bytes: u64) -> Result<u64, Exhaustion> {
        if self.is_cancelled() {
            return Err(Exhaustion::Cancelled);
        }
        let next_reserved = self
            .reserved_adapter_bytes
            .checked_add(bytes)
            .ok_or(Exhaustion::WorkingStorage)?;
        self.mandatory_storage
            .reserve(bytes)
            .map_err(|()| Exhaustion::WorkingStorage)?;
        self.reserved_adapter_bytes = next_reserved;
        Ok(bytes)
    }

    fn release_scoped_working_storage(&mut self, bytes: u64) {
        self.reserved_adapter_bytes = self.reserved_adapter_bytes.saturating_sub(bytes);
        self.mandatory_storage.release(bytes);
    }

    /// Acquire a [`bounded_unicode::Meter`] backed by this execution's mandatory work and cancellation.
    pub fn meter(&mut self) -> ExecutionMeter<'_, 'c> {
        ExecutionMeter { execution: self }
    }

    pub(crate) fn charge_work(&mut self, units: u64) -> Result<(), Exhaustion> {
        if self.is_cancelled() {
            return Err(Exhaustion::Cancelled);
        }
        let next = self
            .remaining_work
            .checked_sub(units)
            .ok_or(Exhaustion::Work)?;
        self.remaining_work = next;
        self.used_work = self.used_work.saturating_add(units);
        Ok(())
    }

    /// Walk the multi-step provenance chain retained in this execution from `source` (`span`)
    /// back to the root registered [`SourceId`].
    pub fn attribute_to_original(
        &mut self,
        source: SourceId,
        span: Span,
    ) -> Result<Attribution, Exhaustion> {
        if self.is_cancelled() {
            return Err(Exhaustion::Cancelled);
        }
        if span.source() != source {
            return Ok(Attribution::Unavailable);
        }
        let Some(entry) = self.find_source_entry(source).cloned() else {
            return Ok(Attribution::Unavailable);
        };
        if span.end() > entry.len {
            return Ok(Attribution::Unavailable);
        }
        if entry.link_index.is_none() {
            self.charge_work(1)?;
            return Ok(Attribution::Exact(span));
        }

        let res = self.attribute_chain(source, ChainState::Exact(span));
        let final_live = self.persistent_live_bytes();
        self.mandatory_storage.restore_live(final_live);
        res
    }

    fn attribute_chain(
        &mut self,
        mut cur_source: SourceId,
        mut cur_state: ChainState,
    ) -> Result<Attribution, Exhaustion> {
        loop {
            let Some(entry) = self.find_source_entry(cur_source) else {
                cur_state.release(Some(&mut self.mandatory_storage));
                return Ok(Attribution::Unavailable);
            };
            let Some(link_idx) = entry.link_index else {
                return Ok(cur_state.into_attribution(Some(&mut self.mandatory_storage)));
            };
            if self.is_cancelled() {
                cur_state.release(Some(&mut self.mandatory_storage));
                return Err(Exhaustion::Cancelled);
            }
            if let Err(ex) = self.charge_work(1) {
                cur_state.release(Some(&mut self.mandatory_storage));
                return Err(ex);
            }

            let Some(link) = self.provenance_links.as_slice().get(link_idx) else {
                cur_state.release(Some(&mut self.mandatory_storage));
                return Ok(Attribution::Unavailable);
            };
            let edit_map = &link.edit_map;
            let pass_idx = if cur_source == edit_map.output_source().id() {
                edit_map.passes().len()
            } else if cur_source == edit_map.decoded_source().id() {
                0
            } else {
                cur_state.release(Some(&mut self.mandatory_storage));
                return Ok(Attribution::Unavailable);
            };

            let mut step_meter = WorkMeter::with_cancel(self.remaining_work, self.cancel.as_dyn());

            let next_state_res = match cur_state {
                ChainState::Exact(s) => match edit_map.try_attribute_pass_range_raw_tracked(
                    pass_idx,
                    s.start(),
                    s.end(),
                    &mut step_meter,
                    Some(&mut self.mandatory_storage),
                ) {
                    Ok(out) => Ok(ChainState::from_outcome(out)),
                    Err(err) => Err(map_span_compute_err(err)),
                },
                ChainState::Covering(s) => match edit_map.try_attribute_pass_range_raw_tracked(
                    pass_idx,
                    s.start(),
                    s.end(),
                    &mut step_meter,
                    Some(&mut self.mandatory_storage),
                ) {
                    Ok(crate::location::AttributedOutcome::Exact(r)) => Ok(ChainState::Covering(r)),
                    Ok(crate::location::AttributedOutcome::Covering(r)) => {
                        Ok(ChainState::Covering(r))
                    }
                    Ok(crate::location::AttributedOutcome::Disjoint(mut inner)) => {
                        let cov = match (inner.as_slice().first(), inner.as_slice().last()) {
                            (Some(first), Some(last)) => {
                                Span::new(first.source(), first.start(), last.end())
                            }
                            _ => None,
                        };
                        inner.release(Some(&mut self.mandatory_storage));
                        Ok(cov.map_or(ChainState::Unavailable, ChainState::Covering))
                    }
                    Ok(crate::location::AttributedOutcome::Inserted(a)) => {
                        Ok(ChainState::Inserted(a))
                    }
                    Ok(crate::location::AttributedOutcome::Unavailable) => {
                        Ok(ChainState::Unavailable)
                    }
                    Err(err) => Err(map_span_compute_err(err)),
                },
                ChainState::Disjoint(mut old_spans) => {
                    let mut spans = TrackedVec::<Span>::new();
                    let mut approx = false;
                    let mut inserted_fallback = None;
                    let mut unavailable = false;
                    let mut loop_err = None;
                    for s in old_spans.as_slice() {
                        let mapped = match edit_map.try_attribute_pass_range_raw_tracked(
                            pass_idx,
                            s.start(),
                            s.end(),
                            &mut step_meter,
                            Some(&mut self.mandatory_storage),
                        ) {
                            Ok(m) => m,
                            Err(err) => {
                                loop_err = Some(map_span_compute_err(err));
                                break;
                            }
                        };
                        match mapped {
                            crate::location::AttributedOutcome::Exact(r) => {
                                if let Err(sf) =
                                    spans.try_push(r, Some(&mut self.mandatory_storage))
                                {
                                    loop_err = Some(map_storage_fail(sf));
                                    break;
                                }
                            }
                            crate::location::AttributedOutcome::Covering(r) => {
                                approx = true;
                                if let Err(sf) =
                                    spans.try_push(r, Some(&mut self.mandatory_storage))
                                {
                                    loop_err = Some(map_storage_fail(sf));
                                    break;
                                }
                            }
                            crate::location::AttributedOutcome::Disjoint(mut inner) => {
                                for r in inner.as_slice().iter().copied() {
                                    if let Err(sf) =
                                        spans.try_push(r, Some(&mut self.mandatory_storage))
                                    {
                                        loop_err = Some(map_storage_fail(sf));
                                        break;
                                    }
                                }
                                inner.release(Some(&mut self.mandatory_storage));
                                if loop_err.is_some() {
                                    break;
                                }
                            }
                            crate::location::AttributedOutcome::Inserted(anchor) => {
                                if inserted_fallback.is_none() {
                                    inserted_fallback = Some(anchor);
                                }
                            }
                            crate::location::AttributedOutcome::Unavailable => {
                                unavailable = true;
                                break;
                            }
                        }
                    }
                    old_spans.release(Some(&mut self.mandatory_storage));
                    if let Some(err) = loop_err {
                        spans.release(Some(&mut self.mandatory_storage));
                        Err(err)
                    } else if unavailable {
                        spans.release(Some(&mut self.mandatory_storage));
                        Ok(ChainState::Unavailable)
                    } else if spans.as_slice().is_empty() {
                        spans.release(Some(&mut self.mandatory_storage));
                        Ok(inserted_fallback.map_or(ChainState::Unavailable, ChainState::Inserted))
                    } else {
                        merge_attributed_spans(
                            &mut spans,
                            approx,
                            Some(&mut self.mandatory_storage),
                        )
                    }
                }
                ChainState::Inserted(anchor) => {
                    if let Some(parent_anchor) =
                        edit_map.attribute_pass_anchor(pass_idx, anchor.offset(), anchor.affinity())
                    {
                        Ok(ChainState::Inserted(parent_anchor))
                    } else {
                        match edit_map.try_attribute_pass_range_raw_tracked(
                            pass_idx,
                            anchor.offset(),
                            anchor.offset(),
                            &mut step_meter,
                            Some(&mut self.mandatory_storage),
                        ) {
                            Ok(out) => Ok(ChainState::from_outcome(out)),
                            Err(err) => Err(map_span_compute_err(err)),
                        }
                    }
                }
                ChainState::Unavailable => {
                    self.set_remaining_work(step_meter.remaining());
                    return Ok(Attribution::Unavailable);
                }
            };
            let next_source = edit_map.original_source().id();
            self.set_remaining_work(step_meter.remaining());
            let next_state = next_state_res?;

            cur_source = next_source;
            cur_state = next_state;
        }
    }

    pub(crate) fn validate_handle(&self, handle: &SourceHandle<'_>) -> Result<(), ExecutionError> {
        if !self.identity.matches(&handle.identity) {
            return Err(ExecutionError::ForeignSource);
        }
        let Some(entry) = self.find_source_entry(handle.id) else {
            return Err(ExecutionError::InvalidSource);
        };
        if entry.info.encoding() != handle.input.encoding()
            || entry.info.offset_unit() != handle.input.offset_unit()
        {
            return Err(ExecutionError::InvalidSource);
        }
        Ok(())
    }

    pub(crate) fn persistent_live_bytes(&self) -> u64 {
        self.sources
            .requested_bytes()
            .saturating_add(self.provenance_links.requested_bytes())
            .saturating_add(self.provenance_payload_bytes)
            .saturating_add(self.reserved_adapter_bytes)
    }

    pub(crate) fn weak_identity(&self) -> Option<WeakIdentity> {
        self.identity.weak()
    }

    pub(crate) fn alloc_source_id(&mut self) -> Option<SourceId> {
        let id = SourceId::new(self.next_source_id);
        self.next_source_id = self.next_source_id.checked_add(1)?;
        Some(id)
    }

    pub(crate) fn commit_pass_provenance(
        &mut self,
        decoded_info: SourceInfo,
        decoded_len: Offset,
        output_info: SourceInfo,
        output_len: Offset,
        edit_map: EditMap,
    ) -> Result<(), StorageFail> {
        let links_delta = self.provenance_links.reservation_delta_bytes(1)?;
        let sources_delta = self.sources.reservation_delta_bytes(2)?;
        let combined = links_delta
            .checked_add(sources_delta)
            .ok_or(StorageFail::WorkingStorage)?;
        if combined > self.mandatory_storage.remaining() {
            return Err(StorageFail::WorkingStorage);
        }

        self.provenance_links
            .try_reserve_exact(1, Some(&mut self.mandatory_storage))?;
        self.sources
            .try_reserve_exact(2, Some(&mut self.mandatory_storage))?;
        let link_idx = self.provenance_links.as_slice().len();
        let payload = edit_map.retained_storage_bytes();
        self.provenance_links.try_push(
            ProvenanceLink { edit_map },
            Some(&mut self.mandatory_storage),
        )?;
        self.provenance_payload_bytes = self.provenance_payload_bytes.saturating_add(payload);

        self.sources.try_push(
            SourceEntry {
                info: decoded_info,
                len: decoded_len,
                link_index: Some(link_idx),
            },
            Some(&mut self.mandatory_storage),
        )?;
        self.sources.try_push(
            SourceEntry {
                info: output_info,
                len: output_len,
                link_index: Some(link_idx),
            },
            Some(&mut self.mandatory_storage),
        )?;
        Ok(())
    }

    pub(crate) fn optional_accounting_and_last_edit_map(
        &mut self,
    ) -> (Accounting<'_>, Option<&EditMap>) {
        let acct = Accounting::new(
            WorkMeter::with_cancel(self.remaining_optional_work, self.cancel.as_dyn()),
            Some(&mut self.optional_storage),
        );
        let edit_map = self
            .provenance_links
            .as_slice()
            .last()
            .map(|link| &link.edit_map);
        (acct, edit_map)
    }

    pub(crate) fn mandatory_accounting(&mut self) -> Accounting<'_> {
        Accounting::new(
            WorkMeter::with_cancel(self.remaining_work, self.cancel.as_dyn()),
            Some(&mut self.mandatory_storage),
        )
    }

    pub(crate) fn optional_accounting(&mut self) -> Accounting<'_> {
        Accounting::new(
            WorkMeter::with_cancel(self.remaining_optional_work, self.cancel.as_dyn()),
            Some(&mut self.optional_storage),
        )
    }

    pub(crate) fn set_remaining_work(&mut self, remaining: u64) {
        let spent = self.remaining_work.saturating_sub(remaining);
        self.remaining_work = remaining;
        self.used_work = self.used_work.saturating_add(spent);
    }

    pub(crate) fn remaining_output_bytes(&self) -> u64 {
        self.remaining_output_bytes
    }

    pub(crate) fn set_remaining_optional_work(&mut self, remaining: u64) {
        let spent = self.remaining_optional_work.saturating_sub(remaining);
        self.remaining_optional_work = remaining;
        self.used_optional_work = self.used_optional_work.saturating_add(spent);
    }

    pub(crate) fn mandatory_storage_mut(&mut self) -> &mut StorageAccount {
        &mut self.mandatory_storage
    }

    pub(crate) fn optional_storage_mut(&mut self) -> &mut StorageAccount {
        &mut self.optional_storage
    }
}

fn map_storage_fail(sf: StorageFail) -> Exhaustion {
    match sf {
        StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
        StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
    }
}

fn map_span_compute_err(err: crate::location::SpanComputeError<Exhaustion>) -> Exhaustion {
    match err {
        crate::location::SpanComputeError::Meter(ex) => ex,
        crate::location::SpanComputeError::AllocationFailed => Exhaustion::AllocationFailed,
        crate::location::SpanComputeError::WorkingStorage => Exhaustion::WorkingStorage,
    }
}

enum ChainState {
    Exact(Span),
    Covering(Span),
    Disjoint(TrackedVec<Span>),
    Inserted(crate::location::Anchor),
    Unavailable,
}

impl ChainState {
    fn from_outcome(out: crate::location::AttributedOutcome) -> Self {
        match out {
            crate::location::AttributedOutcome::Exact(s) => Self::Exact(s),
            crate::location::AttributedOutcome::Covering(s) => Self::Covering(s),
            crate::location::AttributedOutcome::Disjoint(v) => Self::Disjoint(v),
            crate::location::AttributedOutcome::Inserted(a) => Self::Inserted(a),
            crate::location::AttributedOutcome::Unavailable => Self::Unavailable,
        }
    }

    fn release(self, storage: Option<&mut StorageAccount>) {
        if let Self::Disjoint(mut v) = self {
            v.release(storage);
        }
    }

    fn into_attribution(self, storage: Option<&mut StorageAccount>) -> Attribution {
        match self {
            Self::Exact(s) => Attribution::Exact(s),
            Self::Covering(s) => Attribution::Covering(s),
            Self::Disjoint(mut v) => {
                if let Some(set) = SpanSet::new(std::mem::take(&mut v.inner)) {
                    Attribution::Disjoint(set)
                } else {
                    v.release(storage);
                    Attribution::Unavailable
                }
            }
            Self::Inserted(a) => Attribution::Inserted(a),
            Self::Unavailable => Attribution::Unavailable,
        }
    }
}

pub(crate) fn merge_spans_to_attribution(
    spans: &mut TrackedVec<Span>,
    approximate: bool,
    mut storage: Option<&mut StorageAccount>,
) -> Result<Attribution, Exhaustion> {
    Ok(
        merge_attributed_spans(spans, approximate, storage.as_deref_mut())?
            .into_attribution(storage),
    )
}

fn merge_attributed_spans(
    spans: &mut TrackedVec<Span>,
    approximate: bool,
    mut storage: Option<&mut StorageAccount>,
) -> Result<ChainState, Exhaustion> {
    spans.inner.sort_by_key(|s| (s.start(), s.end()));
    let mut merged = TrackedVec::<Span>::new();
    for span in spans.as_slice().iter().copied() {
        if let Some(last) = merged.as_slice().last().copied()
            && span.source() == last.source()
            && span.start() <= last.end()
            && let Some(combined) =
                Span::new(last.source(), last.start(), last.end().max(span.end()))
            && let Some(slot) = merged.inner.last_mut()
        {
            *slot = combined;
            continue;
        }
        if let Err(sf) = merged.try_push(span, storage.as_deref_mut()) {
            merged.release(storage.as_deref_mut());
            spans.release(storage);
            return Err(map_storage_fail(sf));
        }
    }
    spans.release(storage.as_deref_mut());

    if approximate {
        let first = merged.as_slice().first().copied();
        let last = merged.as_slice().last().copied();
        merged.release(storage);
        let (Some(first), Some(last)) = (first, last) else {
            return Ok(ChainState::Unavailable);
        };
        return Ok(Span::new(first.source(), first.start(), last.end())
            .map_or(ChainState::Unavailable, ChainState::Covering));
    }
    if merged.as_slice().len() == 1 {
        let first = merged.as_slice().first().copied();
        merged.release(storage);
        return Ok(first.map_or(ChainState::Unavailable, ChainState::Exact));
    }
    Ok(ChainState::Disjoint(merged))
}

pub(crate) fn input_byte_len(input: Input<'_>) -> Option<u64> {
    match input {
        Input::Str(s) => u64::try_from(s.len()).ok(),
        Input::Utf8Bytes(b) | Input::Utf16LeBytes(b) | Input::Utf16BeBytes(b) => {
            u64::try_from(b.len()).ok()
        }
        Input::Utf16Units(u) => u64::try_from(u.len()).ok()?.checked_mul(2),
    }
}

fn input_unit_len(input: Input<'_>) -> Option<Offset> {
    match input {
        Input::Str(s) => Offset::try_from(s.len()).ok(),
        Input::Utf8Bytes(b) | Input::Utf16LeBytes(b) | Input::Utf16BeBytes(b) => {
            Offset::try_from(b.len()).ok()
        }
        Input::Utf16Units(u) => Offset::try_from(u.len()).ok(),
    }
}

/// Lifetime-branded handle created inside [`Execution::with_scope`].
#[derive(Clone, Debug)]
pub struct BrandedSourceHandle<'a, 'id> {
    handle: SourceHandle<'a>,
    _brand: PhantomData<fn(&'id ()) -> &'id ()>,
}

impl<'a, 'id> BrandedSourceHandle<'a, 'id> {
    /// Opaque [`SourceId`] assigned within the branded scope.
    pub const fn id(&self) -> SourceId {
        self.handle.id()
    }

    /// Borrowed input payload for this handle.
    pub const fn input(&self) -> Input<'a> {
        self.handle.input()
    }
}

/// Lifetime-branded evaluation wrapper returned inside [`Execution::with_scope`].
#[must_use]
#[derive(Debug)]
pub struct BrandedEvaluation<'a, 'id> {
    evaluation: Evaluation<'a>,
    _brand: PhantomData<fn(&'id ()) -> &'id ()>,
}

impl<'a, 'id> BrandedEvaluation<'a, 'id> {
    /// Borrow the underlying [`Evaluation`].
    pub const fn evaluation(&self) -> &Evaluation<'a> {
        &self.evaluation
    }

    /// Consume the wrapper and return the underlying [`Evaluation`].
    pub fn into_inner(self) -> Evaluation<'a> {
        self.evaluation
    }

    /// Borrow the three-way admission [`crate::Outcome`].
    pub const fn outcome(&self) -> &crate::Outcome<'a> {
        self.evaluation.outcome()
    }

    /// Borrow the accepted value wrapped with the scope brand, if admission succeeded.
    pub fn accepted(&self) -> Option<BrandedAccepted<'_, 'id>> {
        self.evaluation.accepted().map(|accepted| BrandedAccepted {
            accepted,
            _brand: PhantomData,
        })
    }

    /// Borrow the structured report.
    pub const fn report(&self) -> &crate::Report {
        self.evaluation.report()
    }

    /// Borrow the policy identity.
    pub const fn policy(&self) -> &PolicyIdentity {
        self.evaluation.policy()
    }

    /// Borrow the coalesced repair ledger (empty unless repairs occurred on a pass).
    pub fn ledger(&self) -> &RepairLedger {
        self.evaluation.ledger()
    }
}

/// Borrowed accepted value inside a branded [`Execution::with_scope`] block.
#[derive(Debug)]
pub struct BrandedAccepted<'a, 'id> {
    accepted: &'a crate::Accepted<'a>,
    _brand: PhantomData<fn(&'id ()) -> &'id ()>,
}

impl<'a, 'id> BrandedAccepted<'a, 'id> {
    /// Borrow the underlying [`crate::Accepted`].
    pub const fn inner(&self) -> &'a crate::Accepted<'a> {
        self.accepted
    }

    /// Borrow the accepted UTF-8 text.
    pub fn as_str(&self) -> &'a str {
        self.accepted.as_str()
    }

    /// Output [`SourceId`] assigned within this scope.
    pub const fn source_id(&self) -> Option<SourceId> {
        self.accepted.source_id()
    }

    /// Re-enter this accepted output as a [`BrandedSourceHandle`] in the same scope.
    pub fn as_source_handle(&self) -> Option<BrandedSourceHandle<'_, 'id>> {
        let id = self.accepted.source_id()?;
        Some(BrandedSourceHandle {
            handle: SourceHandle::new(
                id,
                Input::Str(self.accepted.as_str()),
                SourceIdentity::Scoped,
            ),
            _brand: PhantomData,
        })
    }
}

/// Zero-allocation lifetime-branded execution scope enforcing same-execution source handles
/// at compile time.
pub struct ExecutionScope<'c, 'id> {
    execution: Execution<'c>,
    _brand: PhantomData<fn(&'id ()) -> &'id ()>,
}

impl<'c, 'id> ExecutionScope<'c, 'id> {
    /// Register an external input in this scoped execution.
    pub fn register_source<'a>(
        &mut self,
        input: Input<'a>,
    ) -> Result<BrandedSourceHandle<'a, 'id>, RegisterError> {
        let handle = self.execution.register_source(input)?;
        Ok(BrandedSourceHandle {
            handle,
            _brand: PhantomData,
        })
    }

    /// Evaluate `profile` over `source` using default [`AdmissionRequirements`].
    pub fn evaluate_in<'a>(
        &mut self,
        profile: &Profile,
        source: BrandedSourceHandle<'a, 'id>,
        options: &ReportOptions,
    ) -> Result<BrandedEvaluation<'a, 'id>, ExecutionError> {
        self.evaluate_in_with_requirements(profile, source, &AdmissionRequirements::new(), options)
    }

    /// Evaluate `profile` over `source` with explicit [`AdmissionRequirements`].
    pub fn evaluate_in_with_requirements<'a>(
        &mut self,
        profile: &Profile,
        source: BrandedSourceHandle<'a, 'id>,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
    ) -> Result<BrandedEvaluation<'a, 'id>, ExecutionError> {
        let evaluation = profile.evaluate_in_with_requirements(
            source.handle,
            &mut self.execution,
            requirements,
            options,
        )?;
        Ok(BrandedEvaluation {
            evaluation,
            _brand: PhantomData,
        })
    }

    /// Evaluate `profile` over `source` into caller-owned `workspace`.
    pub fn evaluate_into<'ws>(
        &mut self,
        profile: &Profile,
        source: BrandedSourceHandle<'_, 'id>,
        workspace: &'ws mut Workspace,
        options: &ReportOptions,
    ) -> Result<BrandedEvaluation<'ws, 'id>, ExecutionError> {
        self.evaluate_into_with_requirements(
            profile,
            source,
            workspace,
            &AdmissionRequirements::new(),
            options,
        )
    }

    /// Evaluate `profile` over `source` into caller-owned `workspace` with explicit [`AdmissionRequirements`].
    pub fn evaluate_into_with_requirements<'ws>(
        &mut self,
        profile: &Profile,
        source: BrandedSourceHandle<'_, 'id>,
        workspace: &'ws mut Workspace,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
    ) -> Result<BrandedEvaluation<'ws, 'id>, ExecutionError> {
        let evaluation = profile.evaluate_into_with_requirements(
            source.handle,
            &mut self.execution,
            workspace,
            requirements,
            options,
        )?;
        Ok(BrandedEvaluation {
            evaluation,
            _brand: PhantomData,
        })
    }

    /// Measure `source` under `edition` using this scoped execution.
    pub fn measure_in(
        &mut self,
        source: BrandedSourceHandle<'_, 'id>,
        edition: Edition,
    ) -> Result<MeasureOutcome, ExecutionError> {
        measure_in(source.handle, edition, &mut self.execution)
    }

    /// Inspect and optionally observe `source` under `edition` using this scoped execution.
    pub fn inspect_in(
        &mut self,
        source: BrandedSourceHandle<'_, 'id>,
        edition: Edition,
        options: &ReportOptions,
    ) -> Result<MeasureOutcome, ExecutionError> {
        inspect_in(source.handle, edition, &mut self.execution, options)
    }

    /// Walk retained provenance from `source` (`span`) back to the root source in this scope.
    pub fn attribute_to_original(
        &mut self,
        source: SourceId,
        span: Span,
    ) -> Result<Attribution, Exhaustion> {
        self.execution.attribute_to_original(source, span)
    }

    /// Look up source metadata for `id`.
    pub fn source_info(&self, id: SourceId) -> Option<&SourceInfo> {
        self.execution.source_info(id)
    }

    /// Current resource usage across this scope.
    pub const fn usage(&self) -> ExecutionUsage {
        self.execution.usage()
    }

    /// Resource accounting edition identifier.
    pub const fn accounting_edition(&self) -> &'static str {
        self.execution.accounting_edition()
    }

    /// Acquire a [`bounded_unicode::Meter`] backed by this scoped execution.
    pub fn meter(&mut self) -> ExecutionMeter<'_, 'c> {
        self.execution.meter()
    }

    /// Charge `bytes` against this scope's input-byte allowance.
    pub fn charge_input_bytes(&mut self, bytes: u64) -> Result<(), Exhaustion> {
        self.execution.charge_input_bytes(bytes)
    }

    /// Charge `bytes` against this scope's output-byte allowance.
    pub fn charge_output_bytes(&mut self, bytes: u64) -> Result<(), Exhaustion> {
        self.execution.charge_output_bytes(bytes)
    }

    /// Reserve `bytes` of mandatory working storage within this scope.
    pub fn reserve_working_storage(
        &mut self,
        bytes: u64,
    ) -> Result<BrandedStorageReservation<'id>, Exhaustion> {
        let bytes = self.execution.reserve_scoped_working_storage(bytes)?;
        Ok(BrandedStorageReservation {
            bytes,
            _brand: PhantomData,
        })
    }

    /// Release a [`BrandedStorageReservation`] acquired from this scope.
    pub fn release_working_storage(&mut self, reservation: BrandedStorageReservation<'id>) {
        self.execution
            .release_scoped_working_storage(reservation.bytes)
    }
}

/// Measure all four length units of a registered `source` under `edition` within `execution`.
pub fn measure_in(
    source: SourceHandle<'_>,
    edition: Edition,
    execution: &mut Execution<'_>,
) -> Result<MeasureOutcome, ExecutionError> {
    let options = ReportOptions::new().counts(true).observations(0);
    inspect_in_execution(source, edition, execution, &options, true)
}

/// Decode, measure, and optionally observe neutral scalar classes of a registered `source`
/// under `edition` within `execution`.
pub fn inspect_in(
    source: SourceHandle<'_>,
    edition: Edition,
    execution: &mut Execution<'_>,
    options: &ReportOptions,
) -> Result<MeasureOutcome, ExecutionError> {
    inspect_in_execution(source, edition, execution, options, false)
}
