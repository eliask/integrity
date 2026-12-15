//! Unified work metering, cancellation, and engine-requested storage accounting.

use std::mem::size_of;
use std::slice;
use std::str::CharIndices;

use bounded_unicode::{Meter, grapheme, normalization};

use crate::execution::{
    StorageAccount, StorageFail, grow_tracked_string, grow_tracked_vec, grow_tracked_vec_sublinear,
    shrink_tracked_vec_exact,
};
use crate::{CancelSignal, Exhaustion};

/// Control flow returned by matcher probes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MatchControl<T = ()> {
    Continue,
    Decided(T),
}

/// Internal loop-break adapter for `bounded_unicode` visitors.
pub(crate) enum MatchBreak {
    Decided,
    Exhausted(Exhaustion),
}

impl From<Exhaustion> for MatchBreak {
    fn from(ex: Exhaustion) -> Self {
        Self::Exhausted(ex)
    }
}

impl From<grapheme::InvalidCluster> for MatchBreak {
    fn from(_: grapheme::InvalidCluster) -> Self {
        Self::Exhausted(Exhaustion::Internal)
    }
}

impl From<normalization::NormalizationError> for MatchBreak {
    fn from(err: normalization::NormalizationError) -> Self {
        Self::Exhausted(Exhaustion::from(err))
    }
}

/// Deterministic work counter + cooperative cancellation signal.
pub(crate) struct WorkMeter<'a> {
    remaining: u64,
    spent: u64,
    cancel: Option<&'a dyn CancelSignal>,
    #[cfg(debug_assertions)]
    initial: u64,
    #[cfg(debug_assertions)]
    reads: u64,
    #[cfg(debug_assertions)]
    peak_scratch_bytes: usize,
}

impl WorkMeter<'static> {
    #[cfg(test)]
    pub(crate) fn new(work: u64) -> Self {
        Self::with_cancel(work, None)
    }
}

impl<'a> WorkMeter<'a> {
    pub(crate) fn with_cancel(work: u64, cancel: Option<&'a dyn CancelSignal>) -> Self {
        Self {
            remaining: work,
            spent: 0,
            cancel,
            #[cfg(debug_assertions)]
            initial: work,
            #[cfg(debug_assertions)]
            reads: 0,
            #[cfg(debug_assertions)]
            peak_scratch_bytes: 0,
        }
    }

    pub(crate) const fn remaining(&self) -> u64 {
        self.remaining
    }

    pub(crate) const fn spent(&self) -> u64 {
        self.spent
    }

    pub(crate) fn check_cancelled(&self) -> Result<(), Exhaustion> {
        if let Some(cancel) = self.cancel
            && cancel.is_cancelled()
        {
            return Err(Exhaustion::Cancelled);
        }
        Ok(())
    }

    pub(crate) fn charge_u64(&mut self, units: u64) -> Result<(), Exhaustion> {
        self.check_cancelled()?;
        self.remaining = self.remaining.checked_sub(units).ok_or(Exhaustion::Work)?;
        self.spent = self.spent.saturating_add(units);
        Ok(())
    }

    pub(crate) fn charge_usize(&mut self, units: usize) -> Result<(), Exhaustion> {
        self.charge_u64(u64::try_from(units).unwrap_or(u64::MAX))
    }

    pub(crate) fn read(&mut self, units: usize) -> Result<(), Exhaustion> {
        self.charge_usize(units)?;
        self.record_reads(units);
        Ok(())
    }

    pub(crate) fn record_reads(&mut self, _units: usize) {
        #[cfg(debug_assertions)]
        {
            self.reads = self.reads.saturating_add(_units as u64);
            debug_assert!(self.reads <= Self::read_bound(self.initial - self.remaining));
        }
    }

    pub(crate) fn record_scratch_bytes(&mut self, _bytes: usize) {
        #[cfg(debug_assertions)]
        {
            self.peak_scratch_bytes = self.peak_scratch_bytes.max(_bytes);
        }
    }

    #[cfg(debug_assertions)]
    fn read_bound(charged: u64) -> u64 {
        // A step can inspect two UTF-8 scalars. Allow fixed-size probes at a cutoff.
        charged.saturating_mul(8).saturating_add(8)
    }

    pub(crate) fn next_char_index(
        &mut self,
        chars: &mut CharIndices<'_>,
    ) -> Result<Option<(usize, char)>, Exhaustion> {
        if chars.as_str().is_empty() {
            return Ok(None);
        }
        self.charge_u64(1)?;
        let next = chars.next();
        self.record_reads(next.map_or(0, |(_, scalar)| scalar.len_utf8()));
        Ok(next)
    }

    pub(crate) fn next_entry<'b, T>(
        &mut self,
        entries: &mut slice::Iter<'b, T>,
    ) -> Result<Option<&'b T>, Exhaustion> {
        if entries.as_slice().is_empty() {
            return Ok(None);
        }
        self.charge_u64(1)?;
        let next = entries.next();
        self.record_reads(usize::from(next.is_some()));
        Ok(next)
    }
}

impl Meter for WorkMeter<'_> {
    type Error = Exhaustion;

    fn charge(&mut self, units: u64) -> Result<(), Exhaustion> {
        self.charge_u64(units)
    }
}

/// `bounded_unicode::Meter` adapter that charges both work and storage via `Accounting`.
pub(crate) struct AccountingMatchMeter<'a, 'b>(pub(crate) &'a mut Accounting<'b>);

impl Meter for AccountingMatchMeter<'_, '_> {
    type Error = MatchBreak;

    fn charge(&mut self, units: u64) -> Result<(), MatchBreak> {
        self.0.work.charge_u64(units).map_err(MatchBreak::Exhausted)
    }

    fn reserve_scratch_bytes(&mut self, delta_bytes: usize) -> Result<(), MatchBreak> {
        self.0
            .reserve_scratch_bytes(delta_bytes)
            .map_err(MatchBreak::Exhausted)
    }

    fn release_scratch_bytes(&mut self, delta_bytes: usize) {
        self.0.release_scratch_bytes(delta_bytes);
    }
}

impl Meter for Accounting<'_> {
    type Error = Exhaustion;

    fn charge(&mut self, units: u64) -> Result<(), Exhaustion> {
        self.work.charge_u64(units)
    }

    fn reserve_scratch_bytes(&mut self, delta_bytes: usize) -> Result<(), Exhaustion> {
        self.reserve_scratch_bytes(delta_bytes)
    }

    fn release_scratch_bytes(&mut self, delta_bytes: usize) {
        self.release_scratch_bytes(delta_bytes);
    }
}

impl From<normalization::NormalizationError> for Exhaustion {
    fn from(err: normalization::NormalizationError) -> Self {
        match err {
            normalization::NormalizationError::Allocation => Self::AllocationFailed,
            normalization::NormalizationError::SegmentTooLarge { .. } => Self::WorkingStorage,
            _ => Self::Internal,
        }
    }
}

impl From<grapheme::InvalidCluster> for Exhaustion {
    fn from(_: grapheme::InvalidCluster) -> Self {
        Self::Internal
    }
}

/// Combined work meter and optional engine-requested storage account.
///
/// Keeping `work` and `storage` as disjoint fields allows `bounded_unicode` operations
/// and `EditMap` traversals to borrow `&mut acct.work` and `acct.storage.as_deref_mut()`
/// simultaneously without wrapper adapters.
pub(crate) struct Accounting<'a> {
    pub(crate) work: WorkMeter<'a>,
    pub(crate) storage: Option<&'a mut StorageAccount>,
}

impl<'a> Accounting<'a> {
    pub(crate) fn new(work: WorkMeter<'a>, storage: Option<&'a mut StorageAccount>) -> Self {
        Self { work, storage }
    }

    pub(crate) const fn map_storage_fail(fail: StorageFail) -> Exhaustion {
        match fail {
            StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
            StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
        }
    }

    pub(crate) fn reserve_scratch_bytes(&mut self, delta_bytes: usize) -> Result<(), Exhaustion> {
        if delta_bytes == 0 {
            return Ok(());
        }
        self.work.record_scratch_bytes(delta_bytes);
        let bytes = u64::try_from(delta_bytes).map_err(|_| Exhaustion::WorkingStorage)?;
        if let Some(acc) = self.storage.as_deref_mut() {
            acc.reserve(bytes)
                .map_err(|()| Exhaustion::WorkingStorage)?;
        }
        Ok(())
    }

    pub(crate) fn release_scratch_bytes(&mut self, delta_bytes: usize) {
        if delta_bytes == 0 {
            return;
        }
        let bytes = u64::try_from(delta_bytes).unwrap_or(u64::MAX);
        if let Some(acc) = self.storage.as_deref_mut() {
            acc.release(bytes);
        }
    }

    pub(crate) fn push_tracked<T>(
        &mut self,
        vec: &mut Vec<T>,
        requested_cap: &mut usize,
        value: T,
    ) -> Result<(), Exhaustion> {
        let needed = vec.len().checked_add(1).ok_or(Exhaustion::WorkingStorage)?;
        if needed > *requested_cap {
            grow_tracked_vec(
                vec,
                requested_cap,
                needed,
                true,
                self.storage.as_deref_mut(),
            )
            .map_err(Self::map_storage_fail)?;
        }
        vec.push(value);
        Ok(())
    }

    pub(crate) fn push_tracked_sublinear<T>(
        &mut self,
        vec: &mut Vec<T>,
        requested_cap: &mut usize,
        value: T,
    ) -> Result<(), Exhaustion> {
        let needed = vec.len().checked_add(1).ok_or(Exhaustion::WorkingStorage)?;
        if needed > *requested_cap {
            grow_tracked_vec_sublinear(vec, requested_cap, needed, self.storage.as_deref_mut())
                .map_err(Self::map_storage_fail)?;
        }
        vec.push(value);
        Ok(())
    }

    pub(crate) fn reserve_tracked_vec<T>(
        &mut self,
        vec: &mut Vec<T>,
        requested_cap: &mut usize,
        additional: usize,
        doubling: bool,
    ) -> Result<(), Exhaustion> {
        let needed = vec
            .len()
            .checked_add(additional)
            .ok_or(Exhaustion::WorkingStorage)?;
        if needed > *requested_cap {
            grow_tracked_vec(
                vec,
                requested_cap,
                needed,
                doubling,
                self.storage.as_deref_mut(),
            )
            .map_err(Self::map_storage_fail)?;
        }
        Ok(())
    }

    pub(crate) fn release_tracked_vec<T>(&mut self, vec: &mut Vec<T>, requested_cap: &mut usize) {
        let cap = std::mem::take(requested_cap);
        *vec = Vec::new();
        let bytes = u64::try_from(cap)
            .unwrap_or(u64::MAX)
            .saturating_mul(u64::try_from(size_of::<T>()).unwrap_or(u64::MAX));
        if let Some(acc) = self.storage.as_deref_mut() {
            acc.release(bytes);
        }
    }

    pub(crate) fn shrink_vec_exact<T>(&mut self, vec: &mut Vec<T>, requested_cap: &mut usize) {
        shrink_tracked_vec_exact(vec, requested_cap, self.storage.as_deref_mut());
    }

    pub(crate) fn push_str_tracked(
        &mut self,
        buf: &mut String,
        requested_cap: &mut usize,
        text: &str,
    ) -> Result<(), Exhaustion> {
        if text.is_empty() {
            return Ok(());
        }
        let needed = buf
            .len()
            .checked_add(text.len())
            .ok_or(Exhaustion::WorkingStorage)?;
        if needed > *requested_cap {
            grow_tracked_string(
                buf,
                requested_cap,
                needed,
                true,
                self.storage.as_deref_mut(),
            )
            .map_err(Self::map_storage_fail)?;
        }
        buf.push_str(text);
        Ok(())
    }

    pub(crate) fn reserve_str_tracked(
        &mut self,
        buf: &mut String,
        requested_cap: &mut usize,
        additional: usize,
    ) -> Result<(), Exhaustion> {
        if additional == 0 {
            return Ok(());
        }
        let needed = buf
            .len()
            .checked_add(additional)
            .ok_or(Exhaustion::WorkingStorage)?;
        if needed > *requested_cap {
            grow_tracked_string(
                buf,
                requested_cap,
                needed,
                true,
                self.storage.as_deref_mut(),
            )
            .map_err(Self::map_storage_fail)?;
        }
        Ok(())
    }

    pub(crate) fn append_str_tracked(
        &mut self,
        output: &mut String,
        requested_cap: &mut usize,
        text: &str,
        output_limit: u64,
    ) -> Result<(), Exhaustion> {
        let next_len = u64::try_from(output.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
        if next_len > output_limit {
            return Err(Exhaustion::OutputBytes);
        }
        self.work.read(text.len())?;
        self.push_str_tracked(output, requested_cap, text)?;
        self.work.record_scratch_bytes(output.len());
        Ok(())
    }
}

pub(crate) const fn require_output_bytes(actual: u64, limit: u64) -> Result<(), Exhaustion> {
    if actual > limit {
        Err(Exhaustion::OutputBytes)
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn exhausted_work_leaves_the_next_scalar_unread() {
    let mut chars = "\ré".char_indices();
    let mut work = WorkMeter::new(1);
    assert!(matches!(
        work.next_char_index(&mut chars),
        Ok(Some((0, '\r')))
    ));
    assert!(matches!(
        work.next_char_index(&mut chars),
        Err(Exhaustion::Work)
    ));
    assert_eq!(chars.as_str(), "é");
}
