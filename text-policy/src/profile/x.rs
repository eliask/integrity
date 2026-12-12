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
        let mut boundaries = boundaries.as_slice();
        if let Some((_, rest)) = boundaries
            .split_last()
            .filter(|(end, _)| **end == text.len())
        {
            boundaries = rest;
        }
        while let Some((&end, rest)) = boundaries.split_last() {
            work.charge(1)?;
            boundaries = rest;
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
    let mut urls = urls.as_slice();
    let mut emoji = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        work.charge(1)?;
        let tail = text.get(offset..).ok_or(Error::Internal)?;
        let scalar = tail.chars().next().ok_or(Error::Internal)?;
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
        work.charge(1)?;
        while let Some((_, rest)) = urls
            .split_first()
            .filter(|(url, _)| url.source.start < offset)
        {
            work.charge(1)?;
            urls = rest;
        }
        while let Some((_, rest)) = emoji.split_first().filter(|(span, _)| span.start < offset) {
            work.charge(1)?;
            emoji = rest;
        }
        let (end, weight) = if let Some((url, rest)) = urls
            .split_first()
            .filter(|(url, _)| url.source.start == offset)
        {
            urls = rest;
            // A shortened bare URL can end between the UTF-16 halves of a
            // scalar. The remaining low surrogate has the default weight.
            (
                url.counted_end,
                23 + 2 * usize::from(url.leaves_low_surrogate),
            )
        } else if let Some((span, rest)) =
            emoji.split_first().filter(|(span, _)| span.start == offset)
        {
            emoji = rest;
            (span.end, 2)
        } else {
            let scalar = text
                .get(offset..)
                .and_then(|s| s.chars().next())
                .ok_or(Error::Internal)?;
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

pub(super) fn known_suffix(suffix: &str, work: &mut Work) -> Result<bool, Error> {
    let Some(first) = suffix.chars().next().map(|c| c.to_ascii_lowercase()) else {
        return Ok(false);
    };
    let from = data::SUFFIXES.partition_point(|s| s.chars().next().is_some_and(|c| c < first));
    let mut labels = data::SUFFIXES.get(from..).ok_or(Error::Internal)?;
    while let Some((label, rest)) = labels
        .split_first()
        .filter(|(label, _)| label.starts_with(first))
    {
        work.charge(label.len())?;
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
