//! Operational caps and engine-requested storage accounting.

use std::collections::VecDeque;
use std::mem::size_of;

use crate::ingress::Input;
use crate::location::{Attr, Span, SpanSet};

/// Why an internal step stopped; [`Options::error`] turns it into the public
/// [`OperationError`](crate::OperationError).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Exhaustion {
    InputBytes,
    OutputBytes,
    WorkingStorage,
    AllocationFailed,
    Internal,
}

/// Mandatory storage bytes [`Options::for_max_input`] allows per input byte, on top of
/// [`BASE_STORAGE_BYTES`]: 1.5 times the 46.8 that the densest repairs measured need, a space
/// before every CR, mostly for one 36-byte ledger record per byte.
const STORAGE_PER_INPUT_BYTE: u64 = 72;
/// Mandatory storage bytes [`Options::for_max_input`] allows whatever the input size.
const BASE_STORAGE_BYTES: u64 = 65_536;
/// The largest input and output caps: the engine addresses text with 32-bit offsets.
const MAX_TEXT_BYTES: u64 = u32::MAX as u64;

const fn text_cap(bytes: u64) -> u64 {
    if bytes > MAX_TEXT_BYTES {
        MAX_TEXT_BYTES
    } else {
        bytes
    }
}

/// Operational caps for one call: the input it takes, the longest text it may produce and the
/// mandatory working storage it may hold at once.
///
/// A cap is not part of a policy. An input over the input cap is not decoded or evaluated, and a
/// call that needs more output or storage than its cap gives
/// [`OperationError::Capacity`](crate::OperationError::Capacity) instead of a result. Retained
/// detail, such as a refusal's kept violations or an inspection's kept occurrences, has fixed or
/// requested bounds and never counts against these caps; a diagnostic longer than the output cap
/// is left out of the refusal.
///
/// Storage is counted as the engine requests it, before each allocation: the capacity of every
/// buffer it grows, times the element size. Allocator rounding and metadata are not counted.
///
/// The input and output caps are at most 4 GiB less one byte, the most the engine's 32-bit
/// offsets address; a larger value stands for that.
///
/// `Options::default()` has every cap zero, as C's `TP_OPTIONS_INIT` and the bindings' `Options()`
/// do, and every non-empty input is too large for it. Size the caps from the longest input
/// the field takes with [`for_max_input`](Self::for_max_input) or
/// [`Policy::options_for_input`](crate::Policy::options_for_input).
///
/// ```
/// use text_policy::Options;
///
/// let none = Options::default();
/// assert_eq!((none.input_bytes(), none.output_bytes(), none.storage_bytes()), (0, 0, 0));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    input_bytes: u64,
    output_bytes: u64,
    storage_bytes: u64,
    diagnostic: bool,
}

impl Options {
    /// Caps for an entry point whose inputs are at most `max_input_bytes` long: that many input
    /// bytes, four times as many output bytes, and 72 bytes of storage per input byte plus
    /// 64 KiB, at least 1.5 times what any input class measured needs.
    ///
    /// Pass the largest input the entry point accepts, never the length of the input at hand.
    pub const fn for_max_input(max_input_bytes: u64) -> Self {
        let input_bytes = text_cap(max_input_bytes);
        Self {
            input_bytes,
            output_bytes: text_cap(input_bytes.saturating_mul(4)),
            storage_bytes: input_bytes
                .saturating_mul(STORAGE_PER_INPUT_BYTE)
                .saturating_add(BASE_STORAGE_BYTES),
            diagnostic: false,
        }
    }

    /// Set the input cap: supplied bytes, two per native UTF-16 code unit.
    pub const fn with_input_bytes(mut self, bytes: u64) -> Self {
        self.input_bytes = text_cap(bytes);
        self
    }

    /// Set the output cap: the UTF-8 length of each text the call produces, checked one text at
    /// a time. That is the accepted text, whether or not it is a copy of the input, the decoded
    /// text of a UTF-16 input, and each repaired text.
    pub const fn with_output_bytes(mut self, bytes: u64) -> Self {
        self.output_bytes = text_cap(bytes);
        self
    }

    /// Set the cap on mandatory working storage held at once, in bytes.
    pub const fn with_storage_bytes(mut self, bytes: u64) -> Self {
        self.storage_bytes = bytes;
        self
    }

    /// Keep the refused text at the stage that failed, the candidate or the output, as a
    /// refusal's [`Diagnostic`](crate::Diagnostic). One longer than the output cap is left out.
    pub const fn with_diagnostic(mut self, keep: bool) -> Self {
        self.diagnostic = keep;
        self
    }

    /// Whether a refusal keeps the refused text at the stage that failed.
    pub const fn diagnostic(&self) -> bool {
        self.diagnostic
    }

    /// The input cap in supplied bytes.
    pub const fn input_bytes(&self) -> u64 {
        self.input_bytes
    }

    /// The output cap in bytes.
    pub const fn output_bytes(&self) -> u64 {
        self.output_bytes
    }

    /// The storage cap in bytes.
    pub const fn storage_bytes(&self) -> u64 {
        self.storage_bytes
    }

    /// `Err` when `input` is longer than the input cap, before anything reads it.
    pub(crate) fn admit_input(&self, input: Input<'_>) -> Result<(), crate::OperationError> {
        match input_byte_len(input) {
            Some(len) if len <= self.input_bytes => Ok(()),
            size => Err(crate::OperationError::InputTooLarge {
                limit: self.input_bytes,
                size,
            }),
        }
    }

    /// The public error for an operation that stopped with `ex`.
    pub(crate) const fn error(&self, ex: Exhaustion) -> crate::OperationError {
        use crate::{OperationError, Resource};
        match ex {
            Exhaustion::InputBytes => OperationError::InputTooLarge {
                limit: self.input_bytes,
                size: None,
            },
            Exhaustion::OutputBytes => OperationError::Capacity {
                resource: Resource::Output,
                limit: self.output_bytes,
            },
            Exhaustion::WorkingStorage => OperationError::Capacity {
                resource: Resource::Storage,
                limit: self.storage_bytes,
            },
            Exhaustion::AllocationFailed => OperationError::AllocationFailed,
            Exhaustion::Internal => OperationError::Internal,
        }
    }
}

/// The mandatory storage an operation holds, against its storage cap.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StorageAccount {
    limit: u64,
    live_bytes: u64,
}

impl StorageAccount {
    pub(crate) const fn new(limit: u64) -> Self {
        Self {
            limit,
            live_bytes: 0,
        }
    }

    pub(crate) fn reserve(&mut self, bytes: u64) -> Result<(), ()> {
        let next_live = self.live_bytes.checked_add(bytes).ok_or(())?;
        if next_live > self.limit {
            return Err(());
        }
        self.live_bytes = next_live;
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

pub(crate) fn grow_tracked_deque<T>(
    deque: &mut VecDeque<T>,
    requested_cap: &mut usize,
    needed_cap: usize,
    storage: Option<&mut StorageAccount>,
) -> Result<(), StorageFail> {
    if needed_cap <= *requested_cap {
        return Ok(());
    }
    let elem_size = u64::try_from(size_of::<T>()).map_err(|_| StorageFail::WorkingStorage)?;
    let target_cap = if needed_cap <= 4 {
        4
    } else {
        requested_cap.saturating_mul(2).max(needed_cap)
    };
    let delta_bytes = u64::try_from(target_cap - *requested_cap)
        .ok()
        .and_then(|d| d.checked_mul(elem_size))
        .ok_or(StorageFail::WorkingStorage)?;
    if let Some(acc) = storage {
        acc.reserve(delta_bytes)
            .map_err(|()| StorageFail::WorkingStorage)?;
        let additional = target_cap.saturating_sub(deque.len());
        if deque.try_reserve_exact(additional).is_err() {
            acc.release(delta_bytes);
            return Err(StorageFail::AllocationFailed);
        }
    } else {
        let additional = target_cap.saturating_sub(deque.len());
        if deque.try_reserve_exact(additional).is_err() {
            return Err(StorageFail::AllocationFailed);
        }
    }
    *requested_cap = target_cap;
    Ok(())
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
    fn into_attribution(self, storage: Option<&mut StorageAccount>) -> Attr {
        match self {
            Self::Exact(s) => Attr::Exact(s),
            Self::Covering(s) => Attr::Covering(s),
            Self::Disjoint(mut v) => {
                if let Some(set) = SpanSet::new(std::mem::take(&mut v.inner)) {
                    Attr::Disjoint(set)
                } else {
                    v.release(storage);
                    Attr::Unavailable
                }
            }
            Self::Unavailable => Attr::Unavailable,
        }
    }
}

pub(crate) fn merge_spans_to_attribution(
    spans: &mut TrackedVec<Span>,
    approximate: bool,
    mut storage: Option<&mut StorageAccount>,
) -> Result<Attr, Exhaustion> {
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
    bounded_unicode::sort::sort_unstable_by_key(&mut spans.inner, |s| {
        (s.source(), s.start(), s.end())
    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OperationError;

    /// The input and output caps stop at the most a 32-bit offset addresses; anything larger
    /// stands for that, and the error for an input over the cap reports the clamped cap. An
    /// input longer than 4 GiB cannot be made here without its bytes, so the comparison is
    /// checked at small caps: it is the same `len <= cap` at any size.
    #[test]
    fn text_caps_clamp_to_the_32_bit_ceiling_and_bound_the_input_length() {
        let ceiling = u64::from(u32::MAX);
        assert_eq!(MAX_TEXT_BYTES, ceiling);
        for (bytes, capped) in [
            (0, 0),
            (ceiling - 1, ceiling - 1),
            (ceiling, ceiling),
            (ceiling + 1, ceiling),
            (u64::MAX, ceiling),
        ] {
            assert_eq!(text_cap(bytes), capped, "{bytes}");
        }

        let largest = Options::for_max_input(u64::MAX);
        assert_eq!(
            largest.error(Exhaustion::InputBytes),
            OperationError::InputTooLarge {
                limit: ceiling,
                size: None
            }
        );
        assert_eq!(
            largest.error(Exhaustion::OutputBytes),
            OperationError::Capacity {
                resource: crate::Resource::Output,
                limit: ceiling,
            }
        );

        let caps = Options::for_max_input(u64::MAX).with_input_bytes(4);
        for (input, admitted) in [
            (Input::Str("abcd"), true),
            (Input::Str("abcde"), false),
            (Input::Utf8Bytes(b"abcd"), true),
            (Input::Utf8Bytes(b"abcde"), false),
            (Input::Utf16LeBytes(b"a\0b\0"), true),
            (Input::Utf16BeBytes(b"\0a\0b\0"), false),
            (Input::Utf16Units(&[0x61, 0x62]), true),
            (Input::Utf16Units(&[0x61, 0x62, 0x63]), false),
        ] {
            let expected = if admitted {
                Ok(())
            } else {
                Err(OperationError::InputTooLarge {
                    limit: 4,
                    size: input_byte_len(input),
                })
            };
            assert_eq!(caps.admit_input(input), expected, "{input:?}");
        }
    }
}
