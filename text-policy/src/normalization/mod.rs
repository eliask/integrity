// Copyright 2012-2015 The Rust Project Developers.
// Modified for text-policy under the MIT license. See LICENSES.md.

//! Dependency-free canonical normalization using the pinned UCD.

use crate::{Error, Work, generated_properties::NFC_NOT_YES, push, range_value};

mod tables;
pub(super) use tables::{canonical_combining_class as combining_class, modern_hangul_lead};

pub(super) fn compose_hangul(first: char, second: char) -> Result<Option<char>, Error> {
    Ok(tables::compose_hangul(first, second)?)
}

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

type VisitChange<'a> = dyn FnMut(usize, &str, &[char], usize, &mut Work) -> Result<(), Error> + 'a;

pub(super) fn changes(
    text: &str,
    closed: bool,
    work: &mut Work,
    mut visit: impl FnMut(usize, &str, &[char], usize, &mut Work) -> Result<(), Error>,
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
    visit: &mut VisitChange<'_>,
) -> Result<(), Error> {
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

fn ordered_decomposition(input: &str, work: &mut Work) -> Result<Vec<(u8, usize, char)>, Error> {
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

    Ok(decomposed)
}

fn nfc_scalars(input: &str, work: &mut Work) -> Result<Vec<char>, Error> {
    let mut composed = Vec::new();
    let mut starter = None;
    let mut last_class = 0;
    let mut decomposed = ordered_decomposition(input, work)?.into_iter();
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

    Ok(composed)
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
    use crate::{Budget, Profile, Rule, profile::Rules, scan};

    fn nfc(input: &str, work: &mut Work) -> Result<String, Error> {
        Ok(nfc_scalars(input, work)?.into_iter().collect())
    }

    #[test]
    fn nfc_table_inputs_preserve_reject_only_matches_in_isolation() {
        let reject_only: Vec<_> = Rule::ALL
            .into_iter()
            // NFC maps U+037E to `;`, so it can change repertoire membership.
            .filter(|rule| !rule.repairable() && *rule != Rule::Repertoire)
            .collect();
        let selected = Rules::from(reject_only.as_slice());
        let matches = |text: &str| {
            let mut matched = Vec::new();
            scan::rules(
                text,
                true,
                Some(selected),
                &mut Work::new(usize::MAX),
                |_, _, rule, _| {
                    matched.extend(rule);
                    Ok(())
                },
            )
            .unwrap();
            matched.sort_unstable_by_key(|&rule| rule as u16);
            matched
        };
        let compare = |before: &str, after: &str| {
            if before != after {
                assert_eq!(matches(before), matches(after), "{before:?} -> {after:?}");
            }
        };

        let scalar = |cp| char::from_u32(cp).unwrap();
        let mut singletons = 0;
        for ch in char::MIN..=char::MAX {
            changes(
                ch.encode_utf8(&mut [0; 4]),
                true,
                &mut Work::new(usize::MAX),
                |_, before, after, _, _| {
                    compare(before, &after.iter().copied().collect::<String>());
                    Ok(())
                },
            )
            .unwrap();
            singletons += 1;
        }
        assert_eq!(singletons, 1_112_064);

        // Include raw decomposition spellings, including excluded pairs that
        // NFC never composes to the scalar listed in the decomposition table.
        for &(_, start, len) in tables::CANONICAL_DECOMPOSITION {
            let input: String = tables::decomposition_values(start, len)
                .unwrap()
                .iter()
                .map(|&cp| scalar(cp))
                .collect();
            compare(&input, &nfc(&input, &mut Work::new(usize::MAX)).unwrap());
        }

        let hangul = (0x1100..=0x1112)
            .flat_map(|l| (0x1161..=0x1175).map(move |v| (l, v)))
            .chain(
                (0xAC00..=0xD7A3)
                    .step_by(28)
                    .flat_map(|lv| (0x11A8..=0x11C2).map(move |t| (lv, t))),
            );
        let mut pairs = 0;
        for (a, b) in tables::COMPOSITION
            .iter()
            .map(|&(a, b, _)| (a, b))
            .chain(hangul)
        {
            let input: String = [scalar(a), scalar(b)].into_iter().collect();
            let normalized = nfc(&input, &mut Work::new(usize::MAX)).unwrap();
            compare(&input, &normalized);
            pairs += 1;
        }
        assert_eq!(pairs, 961 + 11_172);
    }

    #[test]
    fn whole_and_segmented_nfc_follow_all_five_corpus_columns() {
        let budget = Budget {
            input_bytes: usize::MAX,
            work: usize::MAX,
            findings: 0,
            output_bytes: usize::MAX,
        };
        let profile = Profile::builder().repair(Rule::NonNfc).build().unwrap();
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
                    &nfc(input, &mut Work::new(usize::MAX)).unwrap(),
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
