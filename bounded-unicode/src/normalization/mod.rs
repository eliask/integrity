// Copyright 2012-2015 The Rust Project Developers.
// Modified for text-policy under the MIT license. See LICENSES.md.

//! Dependency-free canonical normalization using the pinned UCD.

use crate::{Accounting, generated_properties::NFC_NOT_YES, range_value};

mod tables;
pub use tables::{
    canonical_combining_class as combining_class, compose_hangul, decomposition_values,
    modern_hangul_lead,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NormalizationError {
    Invariant,
    Allocation,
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

type VisitChange<'a, A> =
    dyn FnMut(usize, &str, &[char], usize, &mut A) -> Result<(), <A as Accounting>::Error> + 'a;

pub fn changes<A: Accounting>(
    text: &str,
    closed: bool,
    work: &mut A,
    mut visit: impl FnMut(usize, &str, &[char], usize, &mut A) -> Result<(), A::Error>,
) -> Result<(), A::Error>
where
    A::Error: From<NormalizationError>,
{
    let mut chars = text.char_indices();
    let Some((mut start, mut first)) = work.next_char_index(&mut chars)? else {
        return Ok(());
    };
    while let Some((offset, c)) = work.next_char_index(&mut chars)? {
        if combining_class(c) == 0 && range_value(NFC_NOT_YES, c) == 0 {
            visit_segment(
                text.get(start..offset)
                    .ok_or(NormalizationError::Invariant)?,
                start,
                first,
                work,
                &mut visit,
            )?;
            start = offset;
            first = c;
        }
    }
    if closed {
        visit_segment(
            text.get(start..).ok_or(NormalizationError::Invariant)?,
            start,
            first,
            work,
            &mut visit,
        )?;
    }
    Ok(())
}

fn visit_segment<A: Accounting>(
    segment: &str,
    start: usize,
    first: char,
    work: &mut A,
    visit: &mut VisitChange<'_, A>,
) -> Result<(), A::Error>
where
    A::Error: From<NormalizationError>,
{
    if first.len_utf8() == segment.len() && range_value(NFC_NOT_YES, first) == 0 {
        return Ok(());
    }
    // Keep normalization state as scalars until the caller can check the UTF-8 cap.
    let nfc = nfc_scalars(segment, work)?;
    let mut bytes = 0;
    let mut scalars = nfc.iter();
    while let Some(c) = work.next_entry(&mut scalars)? {
        work.charge(c.len_utf8() - 1)?;
        bytes += c.len_utf8();
    }
    if bytes == segment.len() {
        work.charge(bytes)?;
        work.record_reads(bytes.saturating_mul(2));
        if segment.chars().eq(nfc.iter().copied()) {
            return Ok(());
        }
    }
    visit(start, segment, &nfc, bytes, work)
}

fn ordered_decomposition<A: Accounting>(
    input: &str,
    work: &mut A,
) -> Result<Vec<(u8, usize, char)>, A::Error>
where
    A::Error: From<NormalizationError>,
{
    let mut decomposed = Vec::new();
    let mut chars = input.char_indices();
    while let Some((_, c)) = work.next_char_index(&mut chars)? {
        decompose(c, work, &mut decomposed, 0)?;
    }

    // Sort only combining-mark runs. The source index keeps equal classes
    // stable and permits an in-place sort without temporary allocations.
    let mut start = 0;
    for end in 0..=decomposed.len() {
        work.charge(1)?;
        if decomposed.get(end).is_none_or(|&(class, _, _)| class == 0) {
            let count = end - start;
            if count > 1 {
                let steps = 1 + usize::try_from(count.ilog2())
                    .map_err(|_| NormalizationError::Invariant)?;
                work.charge(count.saturating_mul(steps))?;
                decomposed
                    .get_mut(start..end)
                    .ok_or(NormalizationError::Invariant)?
                    .sort_unstable();
            }
            start = end + 1;
        }
    }

    Ok(decomposed)
}

pub fn nfc_scalars<A: Accounting>(input: &str, work: &mut A) -> Result<Vec<char>, A::Error>
where
    A::Error: From<NormalizationError>,
{
    let mut composed = Vec::new();
    let mut starter = None;
    let mut last_class = 0;
    let mut decomposed = ordered_decomposition(input, work)?.into_iter();
    while !decomposed.as_slice().is_empty() {
        work.charge(1)?;
        let (class, _, ch) = decomposed.next().ok_or(NormalizationError::Invariant)?;
        if let Some(index) = starter
            && (last_class == 0 || last_class < class)
        {
            let previous = composed
                .get_mut(index)
                .ok_or(NormalizationError::Invariant)?;
            if let Some(value) = tables::compose(*previous, ch)? {
                *previous = value;
                continue;
            }
        }
        if class == 0 {
            starter = Some(composed.len());
        }
        push(&mut composed, ch)?;
        last_class = class;
    }

    Ok(composed)
}

fn decompose<A: Accounting>(
    ch: char,
    work: &mut A,
    output: &mut Vec<(u8, usize, char)>,
    depth: u8,
) -> Result<(), A::Error>
where
    A::Error: From<NormalizationError>,
{
    if depth > 32 {
        return Err(NormalizationError::Invariant.into());
    }
    let cp = u32::from(ch);
    const S_BASE: u32 = 0xAC00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    const T_COUNT: u32 = 28;
    const N_COUNT: u32 = 21 * T_COUNT;

    if (S_BASE..S_BASE + 19 * N_COUNT).contains(&cp) {
        let index = cp - S_BASE;
        let l = L_BASE + index / N_COUNT;
        let v = V_BASE + (index % N_COUNT) / T_COUNT;
        let t = T_BASE + index % T_COUNT;
        let values = [l, v, t];
        let len = if t == T_BASE { 2 } else { 3 };
        work.charge(len)?;
        for &value in values.get(..len).ok_or(NormalizationError::Invariant)? {
            let scalar = char::from_u32(value).ok_or(NormalizationError::Invariant)?;
            let order = output.len();
            push(output, (0, order, scalar))?;
        }
    } else if let Some((start, len)) = tables::decomposition(ch)? {
        let mut values = tables::decomposition_values(start, len)?.iter();
        while !values.as_slice().is_empty() {
            work.charge(1)?;
            let &value = values.next().ok_or(NormalizationError::Invariant)?;
            decompose(
                char::from_u32(value).ok_or(NormalizationError::Invariant)?,
                work,
                output,
                depth + 1,
            )?;
        }
    } else {
        let order = output.len();
        push(output, (combining_class(ch), order, ch))?;
    }
    Ok(())
}

fn push<T>(values: &mut Vec<T>, value: T) -> Result<(), NormalizationError> {
    values
        .try_reserve(1)
        .map_err(|_| NormalizationError::Allocation)?;
    values.push(value);
    Ok(())
}
