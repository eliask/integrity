// Copyright 2012-2015 The Rust Project Developers.
// Modified for text-policy under the MIT license. See LICENSES.md.

//! Dependency-free canonical normalization using the pinned UCD.

use crate::{Error, Work, generated_properties::NFC_NOT_YES, push, range_value};

mod tables;
pub(super) use tables::canonical_combining_class as combining_class;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NormalizationError {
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

impl From<NormalizationError> for Error {
    fn from(_: NormalizationError) -> Self {
        Self::Internal
    }
}

pub(super) fn segments(
    text: &str,
    closed: bool,
    work: &mut Work,
    mut visit: impl FnMut(usize, &str, &str, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut chars = text.char_indices();
    let Some((mut start, mut first)) = work.next_char_index(&mut chars)? else {
        return Ok(());
    };
    while let Some((offset, c)) = work.next_char_index(&mut chars)? {
        if combining_class(c) == 0 && range_value(NFC_NOT_YES, c) == 0 {
            visit_segment(
                text.get(start..offset).ok_or(Error::Internal)?,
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
            text.get(start..).ok_or(Error::Internal)?,
            start,
            first,
            work,
            &mut visit,
        )?;
    }
    Ok(())
}

fn visit_segment(
    segment: &str,
    start: usize,
    first: char,
    work: &mut Work,
    visit: &mut impl FnMut(usize, &str, &str, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    if first.len_utf8() == segment.len() && range_value(NFC_NOT_YES, first) == 0 {
        visit(start, segment, segment, work)
    } else {
        visit(start, segment, &nfc(segment, work)?, work)
    }
}

fn nfc(input: &str, work: &mut Work) -> Result<String, Error> {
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
                let steps = 1 + usize::try_from(count.ilog2()).map_err(|_| Error::Internal)?;
                work.charge(count.saturating_mul(steps))?;
                decomposed
                    .get_mut(start..end)
                    .ok_or(Error::Internal)?
                    .sort_unstable();
            }
            start = end + 1;
        }
    }

    let mut composed = Vec::new();
    let mut starter = None;
    let mut last_class = 0;
    let mut decomposed = decomposed.into_iter();
    while !decomposed.as_slice().is_empty() {
        work.charge(1)?;
        let (class, _, ch) = decomposed.next().ok_or(Error::Internal)?;
        if let Some(index) = starter
            && (last_class == 0 || last_class < class)
        {
            let previous = composed.get_mut(index).ok_or(Error::Internal)?;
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

    let mut output = String::new();
    let mut composed = composed.into_iter();
    while let Some(c) = composed.as_slice().first() {
        work.charge(c.len_utf8())?;
        output
            .try_reserve(c.len_utf8())
            .map_err(|_| Error::Internal)?;
        output.push(composed.next().ok_or(Error::Internal)?);
    }
    Ok(output)
}

fn decompose(
    ch: char,
    work: &mut Work,
    output: &mut Vec<(u8, usize, char)>,
    depth: u8,
) -> Result<(), Error> {
    if depth > 32 {
        return Err(Error::Internal);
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
        for &value in values.get(..len).ok_or(Error::Internal)? {
            let scalar = char::from_u32(value).ok_or(Error::Internal)?;
            let order = output.len();
            push(output, (0, order, scalar))?;
        }
    } else if let Some((start, len)) = tables::decomposition(ch)? {
        let mut values = tables::decomposition_values(start, len)?.iter();
        while !values.as_slice().is_empty() {
            work.charge(1)?;
            let &value = values.next().ok_or(Error::Internal)?;
            decompose(
                char::from_u32(value).ok_or(Error::Internal)?,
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{Budget, Edit, Profile};

    #[test]
    fn whole_and_segmented_nfc_follow_all_five_corpus_columns() {
        let budget = Budget {
            input_bytes: usize::MAX,
            work: usize::MAX,
            findings: 0,
            output_bytes: usize::MAX,
        };
        let profile = Profile::builder().edit(Edit::ToNfc).build().unwrap();
        let mut rows = 0;
        for line in include_str!("../../tools/ucd-18.0.0/NormalizationTest.txt").lines() {
            let row = line.split('#').next().unwrap_or_default().trim();
            if row.is_empty() || row.starts_with('@') {
                continue;
            }
            let mut columns = row.split(';').map(|col| {
                col.split_whitespace()
                    .map(|cp| {
                        u32::from_str_radix(cp, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .unwrap()
                    })
                    .collect::<String>()
            });
            let cols: [String; 5] = std::array::from_fn(|_| columns.next().unwrap());
            let [c1, c2, c3, c4, c5] = &cols;
            for (input, expected) in [(c1, c2), (c2, c2), (c3, c2), (c4, c4), (c5, c4)] {
                assert_eq!(
                    &nfc(input, &mut Work(usize::MAX)).unwrap(),
                    expected,
                    "{row}"
                );
                assert_eq!(
                    profile
                        .apply(input.as_str(), budget)
                        .unwrap()
                        .output
                        .as_deref()
                        .unwrap(),
                    expected,
                    "{row}"
                );
            }
            rows += 1;
        }
        assert_eq!(rows, 20_171);
    }
}
