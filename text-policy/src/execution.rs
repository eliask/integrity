//! Evaluation allowances and engine-requested storage accounting.

use std::mem::size_of;

use crate::Exhaustion;
use crate::ingress::Input;
use crate::location::{Attribution, Span, SpanSet};

/// Identifier for the resource-accounting rules used by [`Budget`].
pub const ACCOUNTING_EDITION: &str = "text-policy-accounting-v1";

/// Bounds chosen by the caller for one operation.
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
    /// start as `None`. In [`crate::Profile::evaluate_with_options`] and [`crate::inspect_input`],
    /// `None` draws optional reporting from the caller-authorized `work` and
    /// `working_storage_bytes` left after mandatory admission completes.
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

/// Resource usage observed during one evaluation.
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
    /// Total input bytes charged against this evaluation.
    pub const fn input_bytes(&self) -> u64 {
        self.input_bytes
    }

    /// Total materialized output bytes charged against this evaluation.
    pub const fn output_bytes(&self) -> u64 {
        self.output_bytes
    }

    /// Cumulative mandatory work units charged against this evaluation.
    pub const fn work(&self) -> u64 {
        self.work
    }

    /// Cumulative optional reporting work units charged against this evaluation.
    pub const fn optional_work(&self) -> u64 {
        self.optional_work
    }

    /// Currently retained mandatory working-storage bytes during this evaluation.
    pub const fn live_working_storage_bytes(&self) -> u64 {
        self.live_working_storage_bytes
    }

    /// Peak simultaneous mandatory working-storage bytes observed during this evaluation.
    pub const fn peak_working_storage_bytes(&self) -> u64 {
        self.peak_working_storage_bytes
    }

    /// Currently retained optional reporting storage bytes during this evaluation.
    pub const fn live_optional_storage_bytes(&self) -> u64 {
        self.live_optional_storage_bytes
    }

    /// Peak simultaneous optional reporting storage bytes observed during this evaluation.
    pub const fn peak_optional_storage_bytes(&self) -> u64 {
        self.peak_optional_storage_bytes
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

    #[cfg(test)]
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
    grow_tracked_vec_inner(vec, requested_cap, needed_cap, doubling, false, storage)
}

pub(crate) fn grow_tracked_vec_sublinear<T>(
    vec: &mut Vec<T>,
    requested_cap: &mut usize,
    needed_cap: usize,
    storage: Option<&mut StorageAccount>,
) -> Result<(), StorageFail> {
    grow_tracked_vec_inner(vec, requested_cap, needed_cap, true, true, storage)
}

fn grow_tracked_vec_inner<T>(
    vec: &mut Vec<T>,
    requested_cap: &mut usize,
    needed_cap: usize,
    doubling: bool,
    sublinear_above_256: bool,
    storage: Option<&mut StorageAccount>,
) -> Result<(), StorageFail> {
    if needed_cap <= *requested_cap {
        return Ok(());
    }
    let elem_size = u64::try_from(size_of::<T>()).map_err(|_| StorageFail::WorkingStorage)?;
    let target_cap = if doubling {
        if needed_cap <= 4 {
            4
        } else if sublinear_above_256 && *requested_cap >= 256 {
            requested_cap
                .saturating_add(*requested_cap / 4)
                .max(needed_cap)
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

fn map_storage_fail(sf: StorageFail) -> Exhaustion {
    match sf {
        StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
        StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
    }
}

enum ChainState {
    Exact(Span),
    Covering(Span),
    Disjoint(TrackedVec<Span>),
    Unavailable,
}

impl ChainState {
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
    spans
        .inner
        .sort_unstable_by_key(|s| (s.source(), s.start(), s.end()));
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
