// Copyright 2012-2015 The Rust Project Developers.
// Modified for text-policy under the MIT license. See LICENSES.md.

//! Dependency-free canonical normalization using the pinned UCD.

use std::fmt;
use std::mem::size_of;

use crate::{Edition, EditionBackend, Meter, range_value};

#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
pub(crate) mod tables;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum NormalizationError {
    Invariant,
    Allocation,
    SegmentTooLarge {
        required_bytes: usize,
    },
    TableInvariant {
        table: &'static str,
        index: usize,
    },
    InvalidTableRange {
        table: &'static str,
        start: u32,
        len: u32,
    },
    InvalidTableScalar {
        table: &'static str,
        index: usize,
        value: u32,
    },
    ArithmeticOverflow {
        operation: &'static str,
    },
}

impl fmt::Display for NormalizationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invariant => f.write_str("normalization invariant violation"),
            Self::Allocation => f.write_str("normalization allocation failed"),
            Self::SegmentTooLarge { required_bytes } => write!(
                f,
                "normalization segment requires {required_bytes} scratch bytes"
            ),
            Self::TableInvariant { table, index } => {
                write!(f, "normalization table invariant in {table} at {index}")
            }
            Self::InvalidTableRange { table, start, len } => {
                write!(
                    f,
                    "invalid normalization table range in {table}: {start}..+{len}"
                )
            }
            Self::InvalidTableScalar {
                table,
                index,
                value,
            } => write!(
                f,
                "invalid normalization table scalar in {table} at {index}: {value:#x}"
            ),
            Self::ArithmeticOverflow { operation } => {
                write!(f, "normalization arithmetic overflow during {operation}")
            }
        }
    }
}

impl std::error::Error for NormalizationError {}

/// A contiguous segment of input text that changes under NFC normalization.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NormalizationChange<'a> {
    start: usize,
    source: &'a str,
    normalized_scalars: &'a [char],
    normalized_utf8_len: usize,
}

impl<'a> NormalizationChange<'a> {
    /// Starting byte offset of this segment in the input text.
    pub const fn start(&self) -> usize {
        self.start
    }

    /// Original unnormalized slice of this segment.
    pub const fn source(&self) -> &'a str {
        self.source
    }

    /// NFC-normalized scalars for this segment.
    pub const fn normalized_scalars(&self) -> &'a [char] {
        self.normalized_scalars
    }

    /// UTF-8 byte length of [`Self::normalized_scalars`].
    pub const fn normalized_utf8_len(&self) -> usize {
        self.normalized_utf8_len
    }
}

/// Caller-owned reusable scratch storage for bounded NFC normalization.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NormalizationScratch {
    decomposed: Vec<(u8, usize, char)>,
    composed: Vec<char>,
    max_bytes: Option<usize>,
    decomposed_accounted_cap: usize,
    composed_accounted_cap: usize,
}

impl NormalizationScratch {
    /// Create unbounded reusable scratch storage.
    pub const fn new() -> Self {
        Self {
            decomposed: Vec::new(),
            composed: Vec::new(),
            max_bytes: None,
            decomposed_accounted_cap: 0,
            composed_accounted_cap: 0,
        }
    }

    /// Create reusable scratch storage bounded to at most `max_bytes`.
    pub const fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            decomposed: Vec::new(),
            composed: Vec::new(),
            max_bytes: Some(max_bytes),
            decomposed_accounted_cap: 0,
            composed_accounted_cap: 0,
        }
    }

    /// Configured maximum scratch capacity in bytes, if any.
    pub const fn max_bytes(&self) -> Option<usize> {
        self.max_bytes
    }

    /// Total heap bytes currently reserved by the internal scratch buffers.
    pub fn reserved_bytes(&self) -> usize {
        self.decomposed
            .capacity()
            .saturating_mul(size_of::<(u8, usize, char)>())
            .saturating_add(self.composed.capacity().saturating_mul(size_of::<char>()))
    }

    /// Clear buffered elements while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.decomposed.clear();
        self.composed.clear();
    }

    fn take_accounted_bytes(&mut self) -> usize {
        let total = self
            .decomposed_accounted_cap
            .saturating_mul(size_of::<(u8, usize, char)>())
            .saturating_add(
                self.composed_accounted_cap
                    .saturating_mul(size_of::<char>()),
            );
        self.decomposed_accounted_cap = 0;
        self.composed_accounted_cap = 0;
        total
    }

    fn required_bytes(
        decomposed_len: usize,
        composed_len: usize,
    ) -> Result<usize, NormalizationError> {
        let decomposed = decomposed_len
            .checked_mul(size_of::<(u8, usize, char)>())
            .ok_or(NormalizationError::ArithmeticOverflow {
                operation: "normalization scratch size",
            })?;
        let composed = composed_len.checked_mul(size_of::<char>()).ok_or(
            NormalizationError::ArithmeticOverflow {
                operation: "normalization scratch size",
            },
        )?;
        decomposed
            .checked_add(composed)
            .ok_or(NormalizationError::ArithmeticOverflow {
                operation: "normalization scratch size",
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn reserve_for_push<T, U, M: Meter + ?Sized>(
        target: &mut Vec<T>,
        target_accounted_cap: &mut usize,
        other: &mut Vec<U>,
        other_accounted_cap: &mut usize,
        max_bytes: Option<usize>,
        decomposed_len: usize,
        composed_len: usize,
        meter: &mut M,
    ) -> Result<(), M::Error>
    where
        M::Error: From<NormalizationError>,
    {
        if target.len() < target.capacity() {
            return Ok(());
        }
        let next_len =
            target
                .len()
                .checked_add(1)
                .ok_or(NormalizationError::ArithmeticOverflow {
                    operation: "normalization scratch length",
                })?;
        let desired_cap = if let Some(max) = max_bytes {
            let required_bytes = Self::required_bytes(decomposed_len, composed_len)?;
            if required_bytes > max {
                return Err(NormalizationError::SegmentTooLarge { required_bytes }.into());
            }
            let min_target_bytes = next_len.checked_mul(size_of::<T>()).ok_or(
                NormalizationError::ArithmeticOverflow {
                    operation: "normalization scratch size",
                },
            )?;
            let other_reserved = other.capacity().saturating_mul(size_of::<U>());
            if min_target_bytes.saturating_add(other_reserved) > max {
                other.shrink_to_fit();
                let shrunk_cap = other.capacity();
                if shrunk_cap < *other_accounted_cap {
                    let freed = (*other_accounted_cap - shrunk_cap).saturating_mul(size_of::<U>());
                    *other_accounted_cap = shrunk_cap;
                    meter.release_scratch_bytes(freed);
                }
            }
            let current_other_reserved = other.capacity().saturating_mul(size_of::<U>());
            let min_total_reserved = min_target_bytes.saturating_add(current_other_reserved);
            if min_total_reserved > max {
                return Err(NormalizationError::SegmentTooLarge {
                    required_bytes: min_total_reserved,
                }
                .into());
            }
            let headroom = max.saturating_sub(current_other_reserved);
            let max_elems = headroom / size_of::<T>();
            target
                .len()
                .saturating_mul(2)
                .max(4)
                .max(next_len)
                .min(max_elems)
        } else {
            target.len().saturating_mul(2).max(4).max(next_len)
        };

        let additional = desired_cap.saturating_sub(target.len());
        let old_accounted_bytes = (*target_accounted_cap).saturating_mul(size_of::<T>());
        let desired_bytes = desired_cap.checked_mul(size_of::<T>()).ok_or(
            NormalizationError::ArithmeticOverflow {
                operation: "normalization scratch size",
            },
        )?;
        let delta_bytes = desired_bytes.saturating_sub(old_accounted_bytes);
        if delta_bytes > 0 {
            meter.reserve_scratch_bytes(delta_bytes)?;
        }
        if target.try_reserve_exact(additional).is_err() {
            if delta_bytes > 0 {
                meter.release_scratch_bytes(delta_bytes);
            }
            if additional <= 1 {
                return Err(NormalizationError::Allocation.into());
            }
            let min_bytes = next_len.checked_mul(size_of::<T>()).ok_or(
                NormalizationError::ArithmeticOverflow {
                    operation: "normalization scratch size",
                },
            )?;
            let min_delta = min_bytes.saturating_sub(old_accounted_bytes);
            if min_delta > 0 {
                meter.reserve_scratch_bytes(min_delta)?;
            }
            if target.try_reserve_exact(1).is_err() {
                if min_delta > 0 {
                    meter.release_scratch_bytes(min_delta);
                }
                return Err(NormalizationError::Allocation.into());
            }
            *target_accounted_cap = (*target_accounted_cap).max(next_len);
        } else {
            *target_accounted_cap = (*target_accounted_cap).max(desired_cap);
        }
        Ok(())
    }

    fn push_decomposed<M: Meter + ?Sized>(
        &mut self,
        value: (u8, usize, char),
        meter: &mut M,
    ) -> Result<(), M::Error>
    where
        M::Error: From<NormalizationError>,
    {
        let next_len =
            self.decomposed
                .len()
                .checked_add(1)
                .ok_or(NormalizationError::ArithmeticOverflow {
                    operation: "normalization decomposed count",
                })?;
        let composed_len = self.composed.len();
        Self::reserve_for_push(
            &mut self.decomposed,
            &mut self.decomposed_accounted_cap,
            &mut self.composed,
            &mut self.composed_accounted_cap,
            self.max_bytes,
            next_len,
            composed_len,
            meter,
        )?;
        self.decomposed.push(value);
        Ok(())
    }

    fn push_composed<M: Meter + ?Sized>(
        &mut self,
        value: char,
        meter: &mut M,
    ) -> Result<(), M::Error>
    where
        M::Error: From<NormalizationError>,
    {
        let next_len =
            self.composed
                .len()
                .checked_add(1)
                .ok_or(NormalizationError::ArithmeticOverflow {
                    operation: "normalization composed count",
                })?;
        let decomposed_len = self.decomposed.len();
        Self::reserve_for_push(
            &mut self.composed,
            &mut self.composed_accounted_cap,
            &mut self.decomposed,
            &mut self.decomposed_accounted_cap,
            self.max_bytes,
            decomposed_len,
            next_len,
            meter,
        )?;
        self.composed.push(value);
        Ok(())
    }
}

type VisitChange<'a, M> =
    dyn FnMut(NormalizationChange<'_>, &mut M) -> Result<(), <M as Meter>::Error> + 'a;

fn next_char_index<M: Meter + ?Sized>(
    meter: &mut M,
    chars: &mut std::str::CharIndices<'_>,
) -> Result<Option<(usize, char)>, M::Error> {
    if chars.as_str().is_empty() {
        return Ok(None);
    }
    meter.charge(1)?;
    Ok(chars.next())
}

fn next_entry<'a, T, M: Meter + ?Sized>(
    meter: &mut M,
    entries: &mut std::slice::Iter<'a, T>,
) -> Result<Option<&'a T>, M::Error> {
    if entries.as_slice().is_empty() {
        return Ok(None);
    }
    meter.charge(1)?;
    Ok(entries.next())
}

pub(crate) fn changes_for_edition<M: Meter + ?Sized>(
    edition: Edition,
    text: &str,
    closed: bool,
    meter: &mut M,
    visit: impl FnMut(NormalizationChange<'_>, &mut M) -> Result<(), M::Error>,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    let mut scratch = NormalizationScratch::new();
    let res = changes_for_edition_with_scratch(edition, text, closed, meter, &mut scratch, visit);
    let accounted = scratch.take_accounted_bytes();
    drop(scratch);
    meter.release_scratch_bytes(accounted);
    res
}

pub(crate) fn changes_for_edition_with_scratch<M: Meter + ?Sized>(
    edition: Edition,
    text: &str,
    closed: bool,
    meter: &mut M,
    scratch: &mut NormalizationScratch,
    mut visit: impl FnMut(NormalizationChange<'_>, &mut M) -> Result<(), M::Error>,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    let backend = edition.backend;
    let mut chars = text.char_indices();
    let Some((mut start, mut first)) = next_char_index(meter, &mut chars)? else {
        return Ok(());
    };
    while let Some((offset, c)) = next_char_index(meter, &mut chars)? {
        if tables::combining_class_in(backend, c) == 0 && range_value(backend.nfc_not_yes, c) == 0 {
            visit_segment(
                backend,
                text.get(start..offset)
                    .ok_or(NormalizationError::Invariant)?,
                start,
                first,
                meter,
                scratch,
                &mut visit,
            )?;
            start = offset;
            first = c;
        }
    }
    if closed {
        visit_segment(
            backend,
            text.get(start..).ok_or(NormalizationError::Invariant)?,
            start,
            first,
            meter,
            scratch,
            &mut visit,
        )?;
    }
    Ok(())
}

fn visit_segment<M: Meter + ?Sized>(
    backend: &EditionBackend,
    segment: &str,
    start: usize,
    first: char,
    meter: &mut M,
    scratch: &mut NormalizationScratch,
    visit: &mut VisitChange<'_, M>,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    if first.len_utf8() == segment.len() && range_value(backend.nfc_not_yes, first) == 0 {
        return Ok(());
    }
    // Keep normalization state as scalars until the caller can check the UTF-8 cap.
    nfc_scalars_in_with_scratch(backend, segment, meter, scratch)?;
    let mut bytes = 0;
    let mut scalars = scratch.composed.iter();
    while let Some(c) = next_entry(meter, &mut scalars)? {
        let extra = u64::try_from(c.len_utf8() - 1).map_err(|_| {
            NormalizationError::ArithmeticOverflow {
                operation: "normalization utf8 length",
            }
        })?;
        meter.charge(extra)?;
        bytes += c.len_utf8();
    }
    if bytes == segment.len() {
        let bytes_u64 =
            u64::try_from(bytes).map_err(|_| NormalizationError::ArithmeticOverflow {
                operation: "normalization segment length",
            })?;
        meter.charge(bytes_u64)?;
        if segment.chars().eq(scratch.composed.iter().copied()) {
            return Ok(());
        }
    }
    visit(
        NormalizationChange {
            start,
            source: segment,
            normalized_scalars: &scratch.composed,
            normalized_utf8_len: bytes,
        },
        meter,
    )
}

fn ordered_decomposition_with_scratch<M: Meter + ?Sized>(
    backend: &EditionBackend,
    input: &str,
    meter: &mut M,
    scratch: &mut NormalizationScratch,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    let mut chars = input.char_indices();
    while let Some((_, c)) = next_char_index(meter, &mut chars)? {
        decompose(backend, c, meter, scratch, 0)?;
    }

    // Sort only combining-mark runs. The source index keeps equal classes
    // stable and permits an in-place sort without temporary allocations.
    let mut start = 0;
    for end in 0..=scratch.decomposed.len() {
        meter.charge(1)?;
        if scratch
            .decomposed
            .get(end)
            .is_none_or(|&(class, _, _)| class == 0)
        {
            let count = end - start;
            if count > 1 {
                let steps = 1 + u64::from(count.ilog2());
                let count_u64 =
                    u64::try_from(count).map_err(|_| NormalizationError::ArithmeticOverflow {
                        operation: "normalization sort count",
                    })?;
                meter.charge(count_u64.saturating_mul(steps))?;
                scratch
                    .decomposed
                    .get_mut(start..end)
                    .ok_or(NormalizationError::Invariant)?
                    .sort_unstable();
            }
            start = end + 1;
        }
    }

    Ok(())
}

pub(crate) fn nfc_scalars_for_edition<M: Meter + ?Sized>(
    edition: Edition,
    input: &str,
    meter: &mut M,
) -> Result<Vec<char>, M::Error>
where
    M::Error: From<NormalizationError>,
{
    let mut scratch = NormalizationScratch::new();
    let res = nfc_scalars_in_with_scratch(edition.backend, input, meter, &mut scratch);
    let accounted = scratch.take_accounted_bytes();
    let composed = if res.is_ok() {
        scratch.composed
    } else {
        Vec::new()
    };
    meter.release_scratch_bytes(accounted);
    res?;
    Ok(composed)
}

pub(crate) fn nfc_scalars_into_for_edition<M: Meter + ?Sized>(
    edition: Edition,
    input: &str,
    meter: &mut M,
    scratch: &mut NormalizationScratch,
    output: &mut Vec<char>,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    nfc_scalars_in_with_scratch(edition.backend, input, meter, scratch)?;
    output.clear();
    output
        .try_reserve_exact(scratch.composed.len())
        .map_err(|_| NormalizationError::Allocation)?;
    output.extend_from_slice(&scratch.composed);
    Ok(())
}

fn nfc_scalars_in_with_scratch<M: Meter + ?Sized>(
    backend: &EditionBackend,
    input: &str,
    meter: &mut M,
    scratch: &mut NormalizationScratch,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    scratch.clear();
    ordered_decomposition_with_scratch(backend, input, meter, scratch)?;
    let mut starter = None;
    let mut last_class = 0;
    let mut idx = 0;
    while let Some(&(class, _, ch)) = scratch.decomposed.get(idx) {
        meter.charge(1)?;
        idx += 1;
        if let Some(index) = starter
            && (last_class == 0 || last_class < class)
        {
            let previous = scratch
                .composed
                .get_mut(index)
                .ok_or(NormalizationError::Invariant)?;
            if let Some(value) = tables::compose_in(backend, *previous, ch)? {
                *previous = value;
                continue;
            }
        }
        if class == 0 {
            starter = Some(scratch.composed.len());
        }
        scratch.push_composed(ch, meter)?;
        last_class = class;
    }

    Ok(())
}

fn decompose<M: Meter + ?Sized>(
    backend: &EditionBackend,
    ch: char,
    meter: &mut M,
    scratch: &mut NormalizationScratch,
    depth: u8,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    if depth > 32 {
        return Err(NormalizationError::Invariant.into());
    }

    if let Some((values, len)) = (backend.decompose_hangul)(ch) {
        let len_u64 = u64::try_from(len).map_err(|_| NormalizationError::ArithmeticOverflow {
            operation: "hangul decomposition length",
        })?;
        meter.charge(len_u64)?;
        for &value in values.get(..len).ok_or(NormalizationError::Invariant)? {
            let scalar = char::from_u32(value).ok_or(NormalizationError::Invariant)?;
            let order = scratch.decomposed.len();
            scratch.push_decomposed((0, order, scalar), meter)?;
        }
    } else if let Some((start, len)) = tables::decomposition_in(backend, ch)? {
        let mut values = tables::decomposition_values_in(backend, start, len)?.iter();
        while let Some(&value) = next_entry(meter, &mut values)? {
            decompose(
                backend,
                char::from_u32(value).ok_or(NormalizationError::Invariant)?,
                meter,
                scratch,
                depth + 1,
            )?;
        }
    } else {
        let order = scratch.decomposed.len();
        scratch.push_decomposed((tables::combining_class_in(backend, ch), order, ch), meter)?;
    }
    Ok(())
}
