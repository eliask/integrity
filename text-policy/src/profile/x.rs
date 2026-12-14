//! Standard post length, using twitter-text 3.1.0 v3 and twemoji-parser 11.0.2.
use std::ops::Range;

use crate::{Error, Work, push};

mod data;
mod url;

pub(super) const MAX: usize = 280;

pub(super) fn measure(
    text: &str,
    work: &mut Work<'_>,
    on_invalid: impl FnMut(Range<usize>, char, &mut Work<'_>) -> Result<(), Error>,
    ordinary_limits: bool,
    spans: &mut Vec<Range<usize>>,
) -> Result<(usize, usize), Error> {
    let mut cap = 0;
    let mut through_space = 0;
    let mut ascii = 0;
    let mut dot = false;
    let count = weigh(text, work, on_invalid, |weight, part, end, url, work| {
        if weight > MAX {
            work.exceed(crate::Length::XWeighted, MAX);
        }
        let start = end - part.len();
        // A space fixes all preceding matches. Before the first dot in the
        // next word, each ASCII character costs at least one.
        let mut recorded = false;
        if weight <= MAX {
            if part == " " {
                through_space = weight;
                ascii = 0;
                dot = false;
            } else if !dot {
                work.read(part.len())?;
                for byte in part.bytes() {
                    dot |= byte == b'.';
                    ascii += usize::from(byte.is_ascii());
                }
            }
            if dot || through_space + ascii <= MAX {
                work.charge(1)?;
                cap = end;
                recorded = true;
            }
        }
        if url && (ordinary_limits || weight <= MAX) {
            if !recorded {
                work.charge(1)?;
            }
            push(spans, start..end)?;
        }
        Ok(())
    })?;
    Ok((count, cap))
}

pub(super) fn weight(text: &str, work: &mut Work<'_>) -> Result<usize, Error> {
    weigh(text, work, |_, _, _| Ok(()), |_, _, _, _, _| Ok(()))
}

fn weigh(
    text: &str,
    work: &mut Work<'_>,
    mut on_invalid: impl FnMut(Range<usize>, char, &mut Work<'_>) -> Result<(), Error>,
    mut boundary: impl FnMut(usize, &str, usize, bool, &mut Work<'_>) -> Result<(), Error>,
) -> Result<usize, Error> {
    let mut count = 0;
    let mut invalid_found = false;
    let urls = url::extract(text, work)?;
    let mut urls = urls.as_slice();
    let mut emoji = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        work.read(1)?;
        let tail = text.get(offset..).ok_or(Error::Internal)?;
        let scalar = tail.chars().next().ok_or(Error::Internal)?;
        // Neither the URL grammar nor the emoji matcher can consume these scalars.
        if invalid(scalar) && !invalid_found {
            on_invalid(offset..offset + scalar.len_utf8(), scalar, work)?;
            invalid_found = true;
        }
        let size = emoji_len(tail, scalar, work)?;
        if size == 0 {
            offset += scalar.len_utf8();
        } else {
            push(&mut emoji, offset..offset + size)?;
            offset += size;
        }
    }

    let mut emoji = emoji.as_slice();
    let mut offset = 0;
    while offset < text.len() {
        work.read(1)?;
        while let Some((_, rest)) = urls
            .split_first()
            .filter(|(url, _)| url.source.start < offset)
        {
            work.read(1)?;
            urls = rest;
        }
        while let Some((_, rest)) = emoji.split_first().filter(|(span, _)| span.start < offset) {
            work.read(1)?;
            emoji = rest;
        }
        let (end, weight, url) = if let Some((url, rest)) = urls
            .split_first()
            .filter(|(url, _)| url.source.start == offset)
        {
            urls = rest;
            // A shortened bare URL can end between the UTF-16 halves of a
            // scalar. The remaining low surrogate has the default weight.
            (
                url.counted_end,
                23 + 2 * usize::from(url.leaves_low_surrogate),
                true,
            )
        } else if let Some((span, rest)) =
            emoji.split_first().filter(|(span, _)| span.start == offset)
        {
            emoji = rest;
            (span.end, 2, false)
        } else {
            let scalar = text
                .get(offset..)
                .and_then(|s| s.chars().next())
                .ok_or(Error::Internal)?;
            let weight = match u32::from(scalar) {
                0..=0x10FF | 0x2000..=0x200D | 0x2010..=0x201F | 0x2032..=0x2037 => 1,
                _ => 2,
            };
            (offset + scalar.len_utf8(), weight, false)
        };
        let part = text.get(offset..end).ok_or(Error::Internal)?;
        count += weight;
        boundary(count, part, end, url, work)?;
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

fn emoji_len(text: &str, first: char, work: &mut Work<'_>) -> Result<usize, Error> {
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
    work: &mut Work<'_>,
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

pub(super) fn known_suffix(suffix: &str, work: &mut Work<'_>) -> Result<bool, Error> {
    let Some(first) = suffix.chars().next().map(|c| c.to_ascii_lowercase()) else {
        return Ok(false);
    };
    let from = data::SUFFIXES.partition_point(|s| s.chars().next().is_some_and(|c| c < first));
    let mut labels = data::SUFFIXES.get(from..).ok_or(Error::Internal)?;
    while let Some((label, rest)) = labels
        .split_first()
        .filter(|(label, _)| label.starts_with(first))
    {
        work.read(label.len())?;
        labels = rest;
        if label.eq_ignore_ascii_case(suffix) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "../../tools/conformance/x-vectors.rs"]
mod conformance;
