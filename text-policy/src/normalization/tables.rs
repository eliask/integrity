//! Generated-table lookup helpers for canonical Unicode normalization.
//!
//! The data comes from the Unicode 18.0.0 UCD (Unicode-3.0). The code is
//! adapted and modified from `unicode-normalization` 0.1.26 (MIT OR Apache-2.0).
//! See `text-policy/tools/README.md` for regeneration and `LICENSES.md` for notices.

use super::NormalizationError;

#[path = "combining_class.rs"]
mod combining_class;
#[path = "composition.rs"]
mod composition;
#[path = "decomposition.rs"]
mod decomposition;

pub(crate) use combining_class::CANONICAL_COMBINING_CLASS;
pub(super) use composition::COMPOSITION;
pub(crate) use decomposition::{CANONICAL_DECOMPOSITION, CANONICAL_DECOMPOSITION_CHARS};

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
pub(crate) fn canonical_combining_class(ch: char) -> u8 {
    let codepoint = ch as u32;
    CANONICAL_COMBINING_CLASS
        .binary_search_by_key(&codepoint, |(key, _)| *key)
        .ok()
        .and_then(|index| {
            CANONICAL_COMBINING_CLASS
                .get(index)
                .map(|(_, value)| *value)
        })
        .unwrap_or(0)
}

#[inline]
pub(crate) fn decomposition(ch: char) -> Result<Option<(u32, u8)>, NormalizationError> {
    let codepoint = ch as u32;
    match CANONICAL_DECOMPOSITION.binary_search_by_key(&codepoint, |(key, _, _)| *key) {
        Ok(index) => CANONICAL_DECOMPOSITION
            .get(index)
            .map(|(_, start, len)| Some((*start, *len)))
            .ok_or(NormalizationError::TableInvariant {
                table: "canonical decomposition",
                index,
            }),
        Err(_) => Ok(None),
    }
}

pub(crate) fn decomposition_values(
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
    let values = CANONICAL_DECOMPOSITION_CHARS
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

const L_BASE: u32 = 0x1100;
const L_COUNT: u32 = 19;

pub(crate) fn modern_hangul_lead(ch: char) -> bool {
    (L_BASE..L_BASE + L_COUNT).contains(&(ch as u32))
}

#[inline]
pub(super) fn compose_hangul(
    first: char,
    second: char,
) -> Result<Option<char>, NormalizationError> {
    // Hangul syllable composition is algorithmic and therefore does not
    // appear in the generated pair table.
    const S_BASE: u32 = 0xAC00;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    const V_COUNT: u32 = 21;
    const T_COUNT: u32 = 28;
    const T_FIRST: u32 = T_BASE + 1;
    const N_COUNT: u32 = V_COUNT * T_COUNT;
    const S_COUNT: u32 = L_COUNT * N_COUNT;
    const S_LAST: u32 = S_BASE + S_COUNT - 1;
    const V_LAST: u32 = V_BASE + V_COUNT - 1;
    const T_LAST: u32 = T_BASE + T_COUNT - 1;

    let leading = modern_hangul_lead(first);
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
pub(crate) fn compose(first: char, second: char) -> Result<Option<char>, NormalizationError> {
    if let Some(syllable) = compose_hangul(first, second)? {
        return Ok(Some(syllable));
    }
    match COMPOSITION.binary_search_by(|(a, b, _)| (*a, *b).cmp(&(first as u32, second as u32))) {
        Ok(index) => {
            let (_, _, value) =
                COMPOSITION
                    .get(index)
                    .ok_or(NormalizationError::TableInvariant {
                        table: "canonical composition",
                        index,
                    })?;
            Ok(Some(scalar(*value, "canonical composition", index)?))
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
