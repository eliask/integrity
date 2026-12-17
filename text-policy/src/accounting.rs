//! Mandatory storage accounting at allocation boundaries, and matcher control flow.

use std::mem::size_of;

use bounded_unicode::{Meter, grapheme, normalization};

use crate::Exhaustion;
use crate::execution::{
    StorageAccount, StorageFail, grow_tracked_string, grow_tracked_vec, grow_tracked_vec_sublinear,
    shrink_tracked_vec_exact,
};

/// What a matcher's sink returns: go on, or stop the matcher because the consumer has decided.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MatchControl<T = ()> {
    Continue,
    Decided(T),
}

/// Why a matcher stopped before the end of the text: its sink decided, or it failed.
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

/// A `bounded_unicode` meter for traversals that allocate nothing: it charges nothing.
pub(crate) struct Unmetered;

impl Meter for Unmetered {
    type Error = Exhaustion;

    fn charge(&mut self, _units: u64) -> Result<(), Exhaustion> {
        Ok(())
    }
}

/// `bounded_unicode::Meter` adapter that reserves scratch storage via `Accounting`.
pub(crate) struct AccountingMatchMeter<'a, 'b>(pub(crate) &'a mut Accounting<'b>);

impl Meter for AccountingMatchMeter<'_, '_> {
    type Error = MatchBreak;

    fn charge(&mut self, _units: u64) -> Result<(), MatchBreak> {
        Ok(())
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

    fn charge(&mut self, _units: u64) -> Result<(), Exhaustion> {
        Ok(())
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

/// The mandatory storage account that allocations of one operation draw on. Without one,
/// allocations are fallible but uncounted: retained detail, which counts bound instead.
pub(crate) struct Accounting<'a> {
    pub(crate) storage: Option<&'a mut StorageAccount>,
}

impl<'a> Accounting<'a> {
    pub(crate) const fn new(storage: Option<&'a mut StorageAccount>) -> Self {
        Self { storage }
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
        self.push_str_tracked(output, requested_cap, text)
    }
}

pub(crate) const fn require_output_bytes(actual: u64, limit: u64) -> Result<(), Exhaustion> {
    if actual > limit {
        Err(Exhaustion::OutputBytes)
    } else {
        Ok(())
    }
}
