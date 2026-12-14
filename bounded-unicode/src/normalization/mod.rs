// Copyright 2012-2015 The Rust Project Developers.
// Modified for text-policy under the MIT license. See LICENSES.md.

//! Dependency-free canonical normalization using the pinned UCD.

use crate::{Accounting, Edition, EditionBackend, range_value};

pub(crate) mod tables;
pub use tables::{
    canonical_combining_class as combining_class, compose_hangul, decomposition_values,
    modern_hangul_lead,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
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
    visit: impl FnMut(usize, &str, &[char], usize, &mut A) -> Result<(), A::Error>,
) -> Result<(), A::Error>
where
    A::Error: From<NormalizationError>,
{
    changes_for_edition(Edition::U18_0_2026, text, closed, work, visit)
}

pub fn changes_for_edition<A: Accounting>(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut A,
    mut visit: impl FnMut(usize, &str, &[char], usize, &mut A) -> Result<(), A::Error>,
) -> Result<(), A::Error>
where
    A::Error: From<NormalizationError>,
{
    let backend = edition.backend;
    let mut chars = text.char_indices();
    let Some((mut start, mut first)) = work.next_char_index(&mut chars)? else {
        return Ok(());
    };
    while let Some((offset, c)) = work.next_char_index(&mut chars)? {
        if tables::combining_class_in(backend, c) == 0 && range_value(backend.nfc_not_yes, c) == 0 {
            visit_segment(
                backend,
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
            backend,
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
    backend: &EditionBackend,
    segment: &str,
    start: usize,
    first: char,
    work: &mut A,
    visit: &mut VisitChange<'_, A>,
) -> Result<(), A::Error>
where
    A::Error: From<NormalizationError>,
{
    if first.len_utf8() == segment.len() && range_value(backend.nfc_not_yes, first) == 0 {
        return Ok(());
    }
    // Keep normalization state as scalars until the caller can check the UTF-8 cap.
    let nfc = nfc_scalars_in(backend, segment, work)?;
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
    backend: &EditionBackend,
    input: &str,
    work: &mut A,
) -> Result<Vec<(u8, usize, char)>, A::Error>
where
    A::Error: From<NormalizationError>,
{
    let mut decomposed = Vec::new();
    let mut chars = input.char_indices();
    while let Some((_, c)) = work.next_char_index(&mut chars)? {
        decompose(backend, c, work, &mut decomposed, 0)?;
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
    nfc_scalars_for_edition(Edition::U18_0_2026, input, work)
}

pub fn nfc_scalars_for_edition<A: Accounting>(
    edition: Edition,
    input: &str,
    work: &mut A,
) -> Result<Vec<char>, A::Error>
where
    A::Error: From<NormalizationError>,
{
    nfc_scalars_in(edition.backend, input, work)
}

fn nfc_scalars_in<A: Accounting>(
    backend: &EditionBackend,
    input: &str,
    work: &mut A,
) -> Result<Vec<char>, A::Error>
where
    A::Error: From<NormalizationError>,
{
    let mut composed = Vec::new();
    let mut starter = None;
    let mut last_class = 0;
    let mut decomposed = ordered_decomposition(backend, input, work)?.into_iter();
    while !decomposed.as_slice().is_empty() {
        work.charge(1)?;
        let (class, _, ch) = decomposed.next().ok_or(NormalizationError::Invariant)?;
        if let Some(index) = starter
            && (last_class == 0 || last_class < class)
        {
            let previous = composed
                .get_mut(index)
                .ok_or(NormalizationError::Invariant)?;
            if let Some(value) = tables::compose_in(backend, *previous, ch)? {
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
    backend: &EditionBackend,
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

    if let Some((values, len)) = (backend.decompose_hangul)(ch) {
        work.charge(len)?;
        for &value in values.get(..len).ok_or(NormalizationError::Invariant)? {
            let scalar = char::from_u32(value).ok_or(NormalizationError::Invariant)?;
            let order = output.len();
            push(output, (0, order, scalar))?;
        }
    } else if let Some((start, len)) = tables::decomposition_in(backend, ch)? {
        let mut values = tables::decomposition_values_in(backend, start, len)?.iter();
        while !values.as_slice().is_empty() {
            work.charge(1)?;
            let &value = values.next().ok_or(NormalizationError::Invariant)?;
            decompose(
                backend,
                char::from_u32(value).ok_or(NormalizationError::Invariant)?,
                work,
                output,
                depth + 1,
            )?;
        }
    } else {
        let order = output.len();
        push(output, (tables::combining_class_in(backend, ch), order, ch))?;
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
