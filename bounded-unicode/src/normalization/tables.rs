//! Generated-table lookup helpers for canonical Unicode normalization.
//!
//! The data comes from the Unicode 18.0.0 UCD (Unicode-3.0). The code is
//! adapted and modified from `unicode-normalization` 0.1.26 (MIT OR Apache-2.0).
//! See `text-policy/tools/README.md` for regeneration and `LICENSES.md` for notices.

use super::NormalizationError;
use crate::EditionBackend;

#[cfg(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only))]
#[path = "combining_class.rs"]
mod combining_class;
#[cfg(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only))]
#[path = "composition.rs"]
mod composition;
#[cfg(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only))]
#[path = "decomposition.rs"]
mod decomposition;

#[cfg(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only))]
pub(crate) use combining_class::CANONICAL_COMBINING_CLASS;
#[cfg(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only))]
pub(crate) use composition::COMPOSITION;
#[cfg(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only))]
pub(crate) use decomposition::{
    CANONICAL_DECOMPOSITION_CHARS, CANONICAL_DECOMPOSITION_KEYS, CANONICAL_DECOMPOSITION_OFFSETS,
};

fn checked_scalar(table: &'static str, index: usize, value: u32) -> Result<(), NormalizationError> {
    if char::from_u32(value).is_none() {
        return Err(NormalizationError::InvalidTableScalar {
            table,
            index,
            value,
        });
    }
    Ok(())
}

#[inline]
pub(crate) fn combining_class_in(backend: &EditionBackend, ch: char) -> u8 {
    let codepoint = ch as u32;
    backend
        .canonical_combining_class
        .binary_search_by_key(&codepoint, |&entry| entry >> 8)
        .ok()
        .and_then(|index| backend.canonical_combining_class.get(index))
        .and_then(|&entry| u8::try_from(entry & 0xFF).ok())
        .unwrap_or(0)
}

#[inline]
pub(super) fn decomposition_in(
    backend: &EditionBackend,
    ch: char,
) -> Result<Option<(u32, u8)>, NormalizationError> {
    let codepoint = ch as u32;
    match backend
        .canonical_decomposition_keys
        .binary_search(&codepoint)
    {
        Ok(index) => {
            let start = backend
                .canonical_decomposition_offsets
                .get(index)
                .copied()
                .ok_or(NormalizationError::TableInvariant {
                    table: "canonical decomposition",
                    index,
                })?;
            let end = backend
                .canonical_decomposition_offsets
                .get(
                    index
                        .checked_add(1)
                        .ok_or(NormalizationError::TableInvariant {
                            table: "canonical decomposition",
                            index,
                        })?,
                )
                .copied()
                .ok_or(NormalizationError::TableInvariant {
                    table: "canonical decomposition",
                    index,
                })?;
            let len = end
                .checked_sub(start)
                .and_then(|n| u8::try_from(n).ok())
                .ok_or(NormalizationError::TableInvariant {
                    table: "canonical decomposition",
                    index,
                })?;
            Ok(Some((u32::from(start), len)))
        }
        Err(_) => Ok(None),
    }
}

pub(super) fn decomposition_values_in(
    backend: &EditionBackend,
    start: u32,
    len: u8,
) -> Result<&'static [u32], NormalizationError> {
    let end = start
        .checked_add(u32::from(len))
        .ok_or(NormalizationError::InvalidTableRange {
            table: "canonical decomposition",
            start,
            len: u32::from(len),
        })?;
    let start_index =
        usize::try_from(start).map_err(|_| NormalizationError::InvalidTableRange {
            table: "canonical decomposition",
            start,
            len: u32::from(len),
        })?;
    let end_index = usize::try_from(end).map_err(|_| NormalizationError::InvalidTableRange {
        table: "canonical decomposition",
        start,
        len: u32::from(len),
    })?;
    let values = backend
        .canonical_decomposition_chars
        .get(start_index..end_index)
        .ok_or(NormalizationError::InvalidTableRange {
            table: "canonical decomposition",
            start,
            len: u32::from(len),
        })?;
    for (offset, &value) in values.iter().enumerate() {
        checked_scalar(
            "canonical decomposition values",
            start_index + offset,
            value,
        )?;
    }
    Ok(values)
}

pub(crate) fn decomposition_values_for_scalar_in(
    backend: &EditionBackend,
    ch: char,
) -> Result<Option<&'static [u32]>, NormalizationError> {
    match decomposition_in(backend, ch)? {
        Some((start, len)) => decomposition_values_in(backend, start, len).map(Some),
        None => Ok(None),
    }
}

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const L_COUNT: u32 = 19;
const V_BASE: u32 = 0x1161;
const V_COUNT: u32 = 21;
const T_BASE: u32 = 0x11A7;
const T_COUNT: u32 = 28;
const T_FIRST: u32 = T_BASE + 1;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;
const S_LAST: u32 = S_BASE + S_COUNT - 1;
const V_LAST: u32 = V_BASE + V_COUNT - 1;
const T_LAST: u32 = T_BASE + T_COUNT - 1;

pub(crate) fn unicode_modern_hangul_lead(ch: char) -> bool {
    (L_BASE..L_BASE + L_COUNT).contains(&(ch as u32))
}

#[inline]
pub(crate) fn unicode_compose_hangul(
    first: char,
    second: char,
) -> Result<Option<char>, NormalizationError> {
    // Hangul syllable composition is algorithmic and therefore does not
    // appear in the generated pair table.
    let leading = unicode_modern_hangul_lead(first);
    let first = first as u32;
    let second = second as u32;
    if leading && (V_BASE..=V_LAST).contains(&second) {
        let value = (first - L_BASE)
            .checked_mul(N_COUNT)
            .and_then(|value| value.checked_add((second - V_BASE) * T_COUNT))
            .and_then(|value| S_BASE.checked_add(value))
            .ok_or(NormalizationError::ArithmeticOverflow {
                operation: "Hangul L+V composition",
            })?;
        return Ok(Some(scalar(value, "Hangul composition", 0)?));
    }
    if (S_BASE..=S_LAST).contains(&first)
        && (T_FIRST..=T_LAST).contains(&second)
        && (first - S_BASE).is_multiple_of(T_COUNT)
    {
        let value = first
            .checked_add(second)
            .and_then(|value| value.checked_sub(T_BASE))
            .ok_or(NormalizationError::ArithmeticOverflow {
                operation: "Hangul LV+T composition",
            })?;
        return Ok(Some(scalar(value, "Hangul composition", 0)?));
    }
    Ok(None)
}

#[inline]
pub(crate) fn unicode_decompose_hangul(ch: char) -> Option<([u32; 3], usize)> {
    let cp = u32::from(ch);
    if (S_BASE..S_BASE + S_COUNT).contains(&cp) {
        let index = cp - S_BASE;
        let l = L_BASE + index / N_COUNT;
        let v = V_BASE + (index % N_COUNT) / T_COUNT;
        let t = T_BASE + index % T_COUNT;
        let len = if t == T_BASE { 2 } else { 3 };
        Some(([l, v, t], len))
    } else {
        None
    }
}

#[inline]
pub(super) fn compose_in(
    backend: &EditionBackend,
    first: char,
    second: char,
) -> Result<Option<char>, NormalizationError> {
    if let Some(syllable) = (backend.compose_hangul)(first, second)? {
        return Ok(Some(syllable));
    }
    let pair_key = (u64::from(first as u32) << 21) | u64::from(second as u32);
    match backend
        .composition
        .binary_search_by_key(&pair_key, |&entry| entry >> 21)
    {
        Ok(index) => {
            let entry = backend.composition.get(index).copied().ok_or(
                NormalizationError::TableInvariant {
                    table: "canonical composition",
                    index,
                },
            )?;
            let value = u32::try_from(entry & 0x1F_FFFF).map_err(|_| {
                NormalizationError::TableInvariant {
                    table: "canonical composition",
                    index,
                }
            })?;
            Ok(Some(scalar(value, "canonical composition", index)?))
        }
        Err(_) => Ok(None),
    }
}

fn scalar(value: u32, table: &'static str, index: usize) -> Result<char, NormalizationError> {
    char::from_u32(value).ok_or(NormalizationError::InvalidTableScalar {
        table,
        index,
        value,
    })
}
