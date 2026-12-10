//! Standard post length, using twitter-text 3.1.0 v3 and twemoji-parser 11.0.2.
use std::ops::Range;

use crate::{Error, Work, push};

mod data;
mod url;

pub(super) const MAX: usize = 280;

pub(super) struct Weighted {
    pub(super) total: usize,
    pub(super) boundary: usize,
    pub(super) invalid: Option<(Range<usize>, char)>,
}

pub(super) fn measure(text: &str, work: &mut Work) -> Result<Weighted, Error> {
    let mut boundaries = Vec::new();
    let mut through_space = 0;
    let mut ascii = 0;
    let mut dot = false;
    let mut count = weigh(text, work, |weight, part, end, work| {
        // A space fixes all preceding matches. Before the first dot in the
        // next word, each ASCII character costs at least one.
        if through_space <= MAX {
            if part == " " {
                through_space = weight;
                ascii = 0;
                dot = false;
            } else if !dot {
                work.charge(part.len())?;
                dot = part.contains('.');
                ascii += part.bytes().filter(u8::is_ascii).count();
            }
            if through_space <= MAX && (dot || through_space + ascii <= MAX) {
                work.charge(1)?;
                push(&mut boundaries, end)?;
            }
        }
        Ok(())
    })?;
    if count.total > MAX {
        // Cutting can expose a URL or change an emoji match, so the full
        // draft's running weight cannot rule out these prefixes.
        for end in boundaries.into_iter().rev().filter(|&end| end < text.len()) {
            work.charge(1)?;
            let prefix = text.get(..end).ok_or(Error::Internal)?;
            let prefix_count = weigh(prefix, work, |_, _, _, _| Ok(()))?;
            if prefix_count.total <= MAX && prefix_count.invalid.is_none() {
                count.boundary = end;
                break;
            }
        }
    }
    Ok(count)
}

fn weigh(
    text: &str,
    work: &mut Work,
    mut boundary: impl FnMut(usize, &str, usize, &mut Work) -> Result<(), Error>,
) -> Result<Weighted, Error> {
    let mut count = Weighted {
        total: 0,
        boundary: 0,
        invalid: None,
    };
    let urls = url::extract(text, work)?;
    let mut urls = urls.into_iter().peekable();
    let mut emoji = Vec::new();
    let mut offset = 0;
    while let Some((tail, scalar)) = text
        .get(offset..)
        .and_then(|s| Some((s, s.chars().next()?)))
    {
        work.charge(1)?;
        let size = emoji_len(tail, scalar, work)?;
        if size == 0 {
            offset += scalar.len_utf8();
        } else {
            push(&mut emoji, offset..offset + size)?;
            offset += size;
        }
    }

    let mut emoji = emoji.into_iter().peekable();
    let mut offset = 0;
    while let Some(scalar) = text.get(offset..).and_then(|s| s.chars().next()) {
        work.charge(1)?;
        while urls.next_if(|url| url.source.start < offset).is_some() {
            work.charge(1)?;
        }
        while emoji.next_if(|span| span.start < offset).is_some() {
            work.charge(1)?;
        }
        let (end, weight) = if let Some(url) = urls.next_if(|url| url.source.start == offset) {
            // A shortened bare URL can end between the UTF-16 halves of a
            // scalar. The remaining low surrogate has the default weight.
            (
                url.counted_end,
                23 + 2 * usize::from(url.leaves_low_surrogate),
            )
        } else if let Some(span) = emoji.next_if(|span| span.start == offset) {
            (span.end, 2)
        } else {
            let weight = match u32::from(scalar) {
                0..=0x10FF | 0x2000..=0x200D | 0x2010..=0x201F | 0x2032..=0x2037 => 1,
                _ => 2,
            };
            (offset + scalar.len_utf8(), weight)
        };
        let part = text.get(offset..end).ok_or(Error::Internal)?;
        let last = part.chars().next_back().ok_or(Error::Internal)?;
        if invalid(last) && count.invalid.is_none() {
            count.invalid = Some((end - last.len_utf8()..end, last));
        }
        count.total += weight;
        if count.invalid.is_none() {
            boundary(count.total, part, end, work)?;
        }
        offset = end;
    }
    Ok(count)
}

fn invalid(c: char) -> bool {
    matches!(c, '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}')
}

#[derive(Clone, Copy)]
enum Instruction {
    Accept,
    Scalar(u16, usize),
    Class(usize, usize, usize),
    Choice(usize, usize),
    Unless(u16, usize),
}

#[derive(Clone, Copy)]
struct Cursor<'a> {
    rest: &'a str,
    low: Option<u16>,
}

impl Cursor<'_> {
    fn next(&mut self) -> Option<u16> {
        if let Some(low) = self.low.take() {
            return Some(low);
        }
        let c = self.rest.chars().next()?;
        self.rest = self.rest.get(c.len_utf8()..)?;
        let mut encoded = [0; 2];
        let mut units = c.encode_utf16(&mut encoded).iter().copied();
        let high = units.next()?;
        self.low = units.next();
        Some(high)
    }
}

fn emoji_len(text: &str, first: char, work: &mut Work) -> Result<usize, Error> {
    if first < '©' && !matches!(first, '#' | '*' | '0'..='9') {
        return Ok(0);
    }
    let cursor = Cursor {
        rest: text,
        low: None,
    };
    Ok(emoji_match(cursor, data::START, work)?.map_or(0, |end| text.len() - end.rest.len()))
}

fn emoji_match<'a>(
    mut cursor: Cursor<'a>,
    mut pc: usize,
    work: &mut Work,
) -> Result<Option<Cursor<'a>>, Error> {
    loop {
        work.charge(1)?;
        pc = match *data::EMOJI.get(pc).ok_or(Error::Internal)? {
            Instruction::Accept => return Ok(cursor.low.is_none().then_some(cursor)),
            Instruction::Scalar(value, next) => {
                if cursor.next() != Some(value) {
                    return Ok(None);
                }
                next
            }
            Instruction::Class(start, end, next) => {
                let Some(unit) = cursor.next() else {
                    return Ok(None);
                };
                if !data::RANGES
                    .get(start..end)
                    .ok_or(Error::Internal)?
                    .iter()
                    .any(|&(first, last)| (first..=last).contains(&unit))
                {
                    return Ok(None);
                }
                next
            }
            Instruction::Unless(value, next) => {
                let mut look = cursor;
                if look.next() == Some(value) {
                    return Ok(None);
                }
                next
            }
            Instruction::Choice(preferred, fallback) => {
                if let Some(end) = emoji_match(cursor, preferred, work)? {
                    return Ok(Some(end));
                }
                fallback
            }
        };
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;
    use crate::{Budget, Profile, Verdict};

    fn text(hex: &str) -> String {
        let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
        assert!(rest.is_empty());
        String::from_utf8(
            pairs
                .iter()
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn weighted_length_and_validity_match_twitter_text_v3_vectors() {
        let profile = Profile::preset("x-post@2026-12").unwrap();
        let budget = Budget {
            input_bytes: 131_072,
            work: 8_388_608,
            findings: 100,
            output_bytes: 131_072,
        };
        let mut errors = Vec::new();
        for row in include_str!("../../tests/fixtures/presets/x-weighted.tsv").lines() {
            let [name, weight, valid, hex] =
                row.split('\t').collect::<Vec<_>>().try_into().unwrap();
            let input = text(hex);
            let result = profile.apply(input.as_str(), budget).unwrap();
            let expected = (Some(weight.parse().unwrap()), valid == "true");
            let actual = (result.x_weighted_length, result.verdict == Verdict::Pass);
            if actual != expected {
                errors.push(format!(
                    "{name}: {actual:?} expected {expected:?}; {:?}",
                    result.verdict
                ));
            }
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }

    #[test]
    fn url_spans_match_twitter_text_extraction_vectors() {
        let mut errors = Vec::new();
        for row in include_str!("../../tests/fixtures/presets/x-url.tsv").lines() {
            let [name, hex, expected] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
            let input = text(hex);
            let urls = url::extract(&input, &mut Work(8_388_608)).unwrap();
            let ranges: Vec<_> = urls.into_iter().map(|url| url.source).collect();
            let actual: Vec<_> = ranges.iter().map(|range| &input[range.clone()]).collect();
            let expected: Vec<_> = expected
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|value| {
                    if let Some((from, rest)) = value.split_once(':') {
                        let (to, hex) = rest.split_once(':').unwrap();
                        (
                            Some((from.parse::<usize>().unwrap(), to.parse::<usize>().unwrap())),
                            text(hex),
                        )
                    } else {
                        (None, text(value))
                    }
                })
                .collect();
            let urls: Vec<_> = expected.iter().map(|(_, url)| url.as_str()).collect();
            if actual != urls {
                errors.push(format!("{name}: {actual:?} expected {urls:?}"));
                continue;
            }
            for (range, (indices, _)) in ranges.iter().zip(&expected) {
                if let Some((start, end)) = indices {
                    let from = input[..range.start].chars().count();
                    let to = input[..range.end].chars().count();
                    if (from, to) != (*start, *end) {
                        errors.push(format!(
                            "{name}: indices {from}..{to} expected {start}..{end}"
                        ));
                    }
                }
            }
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }
}
