//! URL spans used by twitter-text's standard post counter.
//! The URL syntax and suffix data come from twitter-text 3.1.0 (Apache-2.0).
use std::ops::Range;

use crate::{Error, Work, push};

use super::{data::SUFFIXES, invalid};

pub(super) struct Url {
    pub(super) source: Range<usize>,
    pub(super) counted_end: usize,
    pub(super) leaves_low_surrogate: bool,
}

impl Url {
    fn new(source: Range<usize>) -> Self {
        Self {
            counted_end: source.end,
            source,
            leaves_low_surrogate: false,
        }
    }

    fn extend_bare(
        &mut self,
        matched: &str,
        base: usize,
        domain_end: usize,
        work: &mut Work<'_>,
    ) -> Result<(), Error> {
        let suffix = matched.get(domain_end..).ok_or(Error::Internal)?;
        work.read(suffix.len())?;
        let mut units = suffix.encode_utf16().count();
        let rest = matched
            .get(self.counted_end - base..)
            .ok_or(Error::Internal)?;
        // The extracted text replaces the full host with this ASCII-domain
        // match. parseTweet advances by that text's length in UTF-16.
        let mut chars = rest.char_indices();
        while units != 0 {
            let Some((_, c)) = work.next_char_index(&mut chars)? else {
                break;
            };
            self.counted_end += c.len_utf8();
            if units < c.len_utf16() {
                self.leaves_low_surrogate = true;
                break;
            }
            units -= c.len_utf16();
        }
        self.source.end = base + matched.len();
        Ok(())
    }
}

pub(super) fn extract(text: &str, work: &mut Work<'_>) -> Result<Vec<Url>, Error> {
    work.read(text.len())?;
    let mut spans = Vec::new();
    if !text.contains('.') {
        return Ok(spans);
    }
    let mut offset = 0;
    while offset < text.len() {
        work.read(1)?;
        let tail = text.get(offset..).ok_or(Error::Internal)?;
        let c = tail.chars().next().ok_or(Error::Internal)?;
        let next = offset + c.len_utf8();
        // The global regex consumes the preceding character as part of the
        // match. At the start of the string it can also match without one.
        let matched = if !c.is_ascii_alphanumeric()
            && !matches!(c, '@' | '＠' | '$' | '#' | '＃')
            && !invalid(c)
        {
            let rest = tail.get(c.len_utf8()..).ok_or(Error::Internal)?;
            candidate(rest, next, Some(c), work, &mut spans)?.map(|end| next + end)
        } else {
            None
        };
        offset = match matched {
            Some(end) => end,
            None if offset == 0 => candidate(tail, 0, None, work, &mut spans)?.unwrap_or(next),
            None => next,
        };
    }
    Ok(spans)
}

fn candidate(
    text: &str,
    base: usize,
    previous: Option<char>,
    work: &mut Work<'_>,
    spans: &mut Vec<Url>,
) -> Result<Option<usize>, Error> {
    let protocol = if starts_ascii(text, "https://") {
        8
    } else if starts_ascii(text, "http://") {
        7
    } else {
        0
    };
    let host = text.get(protocol..).ok_or(Error::Internal)?;
    let mut dots = Vec::new();
    let Some(domain_end) = domain(host, false, work, |dot| push(&mut dots, dot))? else {
        return Ok(None);
    };
    let host = host.get(..domain_end).ok_or(Error::Internal)?;
    let after_host = text.get(protocol + domain_end..).ok_or(Error::Internal)?;
    let port = if let Some(tail) = after_host.strip_prefix(':') {
        let digits = scan_chars(tail, |c| c.is_ascii_digit(), work)?;
        if digits == 0 { 0 } else { digits + 1 }
    } else {
        0
    };
    let tail = after_host.get(port..).ok_or(Error::Internal)?;
    let path_len = path(tail, work)?;
    let query_len = query(tail.get(path_len..).ok_or(Error::Internal)?, work)?;
    let end = protocol + domain_end + port + path_len + query_len;
    let url = text.get(..end).ok_or(Error::Internal)?;
    work.read(url.len())?;
    let extra_scheme = if protocol == 0 { 8 } else { protocol };
    if url.encode_utf16().count() + extra_scheme > 4096 || !valid_host(host, &dots, work)? {
        return Ok(Some(end));
    }
    if protocol != 0 {
        let mut span_end = end;
        if starts_ascii(host, "t.co")
            && host.len() == 4
            && let Some(slug) = url
                .get(protocol + domain_end..)
                .and_then(|tail| tail.strip_prefix('/'))
        {
            let len = scan_chars(slug, |c| c.is_ascii_alphanumeric(), work)?;
            if len > 40 {
                return Ok(Some(end));
            }
            if len > 0 {
                let params = query(slug.get(len..).ok_or(Error::Internal)?, work)?;
                span_end = protocol + domain_end + 1 + len + params;
            }
        }
        push(spans, Url::new(base..base + span_end))?;
    } else if previous.is_none_or(|c| !matches!(c, '-' | '_' | '.' | '/')) {
        let start = spans.len();
        let mut offset = 0;
        while let Some(span) = ascii_domain(host.get(offset..).ok_or(Error::Internal)?, work)? {
            push(
                spans,
                Url::new(base + offset + span.start..base + offset + span.end),
            )?;
            offset += span.end;
        }
        if path_len > 0
            && spans.len() > start
            && let Some(span) = spans.last_mut()
        {
            span.extend_bare(url, base, domain_end, work)?;
        }
    }
    Ok(Some(end))
}

fn ascii_domain(text: &str, work: &mut Work<'_>) -> Result<Option<Range<usize>>, Error> {
    let mut offset = 0;
    while offset < text.len() {
        work.read(1)?;
        let tail = text.get(offset..).ok_or(Error::Internal)?;
        let c = tail.chars().next().ok_or(Error::Internal)?;
        if ascii_label_char(c) {
            if let Some(size) = domain(tail, true, work, |_| Ok(()))? {
                return Ok(Some(offset..offset + size));
            }
            // Starting later in the same allowed run reaches the same dot.
            offset += scan_chars(tail, ascii_label_char, work)?;
        } else {
            offset += c.len_utf8();
        }
    }
    Ok(None)
}

fn ascii_label_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || latin(c)
}

fn starts_ascii(text: &str, prefix: &str) -> bool {
    text.as_bytes()
        .get(..prefix.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(prefix.as_bytes()))
}

// Prefer the most labels, then the first suffix in the reference alternation.
fn domain(
    text: &str,
    bare: bool,
    work: &mut Work<'_>,
    mut record_dot: impl FnMut(usize) -> Result<(), Error>,
) -> Result<Option<usize>, Error> {
    let mut start = 0;
    let mut found = None;
    loop {
        let label = text.get(start..).ok_or(Error::Internal)?;
        let mut last = None;
        let mut subdomain = true;
        let mut domain_name = true;
        let mut dot = None;
        let mut chars = label.char_indices();
        while let Some((offset, c)) = work.next_char_index(&mut chars)? {
            if c == '.' {
                dot = Some(offset);
                break;
            }
            if bare {
                if !ascii_label_char(c) {
                    break;
                }
            } else if domain_char(c) {
                // Both label types allow ordinary domain characters.
            } else if last.is_none() || !matches!(c, '-' | '_') {
                break;
            } else if c == '_' {
                domain_name = false;
            }
            last = Some(c);
        }

        let Some(dot) = dot.filter(|&dot| dot != 0) else {
            break;
        };
        if !bare && last.is_none_or(|c| !domain_char(c)) {
            subdomain = false;
            domain_name = false;
        }
        record_dot(start + dot)?;
        start += dot + 1;
        if domain_name && let Some(size) = suffix(text.get(start..).ok_or(Error::Internal)?, work)?
        {
            found = Some(start + size);
        }
        if !subdomain {
            break;
        }
    }
    Ok(found)
}

fn domain_char(c: char) -> bool {
    !invalid(c)
        && !"!'#%&()*+,\\-./:;<=>?@[]^_{|}~$".contains(c)
        && !matches!(c, '\t'..='\r' | ' ' | '\u{85}' | '\u{A0}' | '\u{1680}' | '\u{180E}'
            | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
            | '\u{202A}'..='\u{202E}' | '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2066}'..='\u{2069}')
}

fn latin(c: char) -> bool {
    // Include the case equivalents of latinAccentChars under JavaScript's /i.
    matches!(c, '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{24F}'
        | '\u{253}' | '\u{254}' | '\u{256}' | '\u{257}' | '\u{259}' | '\u{25B}' | '\u{263}' | '\u{268}'
        | '\u{26F}' | '\u{272}' | '\u{289}' | '\u{28B}' | '\u{2BB}' | '\u{300}'..='\u{36F}'
        | '\u{1E00}'..='\u{1EFF}'
        | '\u{260}' | '\u{269}' | '\u{275}' | '\u{280}' | '\u{283}' | '\u{288}' | '\u{28A}'
        | '\u{28C}' | '\u{292}' | '\u{399}' | '\u{3B9}' | '\u{1FBE}'
        | '\u{2C65}' | '\u{2C66}' | '\u{2C7E}' | '\u{2C7F}' | '\u{A7DC}')
}

fn fold(c: char) -> char {
    // These share an uppercase with letters in the suffix list.
    let c = match c {
        '\u{03F5}' => 'ε',
        '\u{1C80}' => 'в',
        '\u{1C81}' => 'д',
        '\u{1C82}' => 'о',
        '\u{1C83}' => 'с',
        '\u{1C84}' | '\u{1C85}' => 'т',
        _ => c,
    };
    let mut lower = c.to_lowercase();
    let first = lower.next().unwrap_or(c);
    if lower.next().is_none() && (c.is_ascii() || !first.is_ascii()) {
        first
    } else {
        c
    }
}

fn suffix(text: &str, work: &mut Work<'_>) -> Result<Option<usize>, Error> {
    let Some(first) = text.chars().next().map(fold) else {
        return Ok(None);
    };
    let from = SUFFIXES.partition_point(|s| s.chars().next().is_some_and(|c| c < first));
    let mut group = SUFFIXES.get(from..).ok_or(Error::Internal)?;
    while let Some((ending, rest)) = group
        .split_first()
        .filter(|(ending, _)| ending.starts_with(first))
    {
        work.read(1)?;
        group = rest;
        let mut rest = text;
        let mut matched = true;
        for expected in ending.chars() {
            let Some(actual) = rest.chars().next().filter(|&c| fold(c) == expected) else {
                matched = false;
                break;
            };
            rest = rest.get(actual.len_utf8()..).ok_or(Error::Internal)?;
        }
        if matched
            && rest
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && !matches!(c, '@' | '+' | '-'))
        {
            return Ok(Some(text.len() - rest.len()));
        }
    }
    if starts_ascii(text, "xn--") {
        let n = scan_chars(
            text.get(4..).ok_or(Error::Internal)?,
            |c| c.is_ascii_alphanumeric() || c == '-',
            work,
        )?;
        if n > 0 {
            return Ok(Some(n + 4));
        }
    }
    Ok(None)
}

fn valid_host(host: &str, dots: &[usize], work: &mut Work<'_>) -> Result<bool, Error> {
    if host.starts_with("xn--") && ascii_domain(host, work)?.is_none() {
        return Ok(false);
    }
    let mut start = 0;
    // The parser may have looked past the last matched suffix.
    let ends = dots
        .iter()
        .copied()
        .take_while(|&dot| dot < host.len())
        .chain(std::iter::once(host.len()));
    for end in ends {
        work.read(end - start)?;
        let label = host.get(start..end).ok_or(Error::Internal)?;
        if label.is_ascii() {
            if label.is_empty() || label.len() > 63 {
                return Ok(false);
            }
        } else if !punycode_fits(label, work)? {
            return Ok(false);
        }
        start = end + 1;
    }
    Ok(true)
}

// RFC 3492 bootstring encoding, keeping only the number of encoded bytes.
// A label over 63 scalars already cannot fit within 63 encoded bytes.
fn punycode_fits(label: &str, work: &mut Work<'_>) -> Result<bool, Error> {
    work.read(label.len())?;
    let mut count = 0;
    let mut handled = 0;
    for c in label.chars() {
        count += 1;
        handled += usize::from(c.is_ascii());
    }
    if count > 63 {
        return Ok(false);
    }
    let mut length = 4 + handled + usize::from(handled > 0);
    let mut n = 0x80;
    let mut delta = 0;
    let mut bias = 72;
    let mut first = true;
    while handled < count {
        work.read(2 * label.len())?;
        let Some(next) = label.chars().map(u32::from).filter(|&c| c >= n).min() else {
            return Ok(false);
        };
        delta += (next - n) * (u32::try_from(handled).unwrap_or(63) + 1);
        n = next;
        for c in label.chars().map(u32::from) {
            if c < n {
                delta += 1;
            } else if c == n {
                let mut q = delta;
                let mut k = 36_u32;
                loop {
                    work.charge(1)?;
                    let threshold = k.saturating_sub(bias).clamp(1, 26);
                    length += 1;
                    if length > 63 {
                        return Ok(false);
                    }
                    if q < threshold {
                        break;
                    }
                    q = (q - threshold) / (36 - threshold);
                    k += 36;
                }
                handled += 1;
                bias = adapt(delta, u32::try_from(handled).unwrap_or(63), first);
                first = false;
                delta = 0;
            }
        }
        delta += 1;
        n += 1;
    }
    Ok(true)
}

fn adapt(mut delta: u32, points: u32, first: bool) -> u32 {
    delta /= if first { 700 } else { 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > 455 {
        delta /= 35;
        k += 36;
    }
    k + 36 * delta / (delta + 38)
}

fn scan_chars(
    text: &str,
    allowed: impl Fn(char) -> bool,
    work: &mut Work<'_>,
) -> Result<usize, Error> {
    let mut chars = text.char_indices();
    while let Some((offset, c)) = work.next_char_index(&mut chars)? {
        if !allowed(c) {
            return Ok(offset);
        }
    }
    Ok(text.len())
}

fn path_alphabet(c: char) -> bool {
    path_alphanumeric(c) || "!*';:=+,.$/%#[]-–_~@|&".contains(c)
}

fn path_alphanumeric(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || latin(c)
        || matches!(c, '\u{400}'..='\u{4FF}' | '\u{1C80}'..='\u{1C87}')
}

fn path(text: &str, work: &mut Work<'_>) -> Result<usize, Error> {
    if !text.starts_with('/') {
        return Ok(0);
    }
    let mut offset = 1;
    let mut end = 1;
    while offset < text.len() {
        work.read(1)?;
        let c = text
            .get(offset..)
            .and_then(|s| s.chars().next())
            .ok_or(Error::Internal)?;
        if c == '(' {
            let tail = text.get(offset + 1..).ok_or(Error::Internal)?;
            let Some(len) = balanced(tail, true, work)? else {
                break;
            };
            offset += len + 1;
            end = offset;
        } else if path_alphabet(c) {
            offset += c.len_utf8();
            if path_alphanumeric(c) || "+-=_#/".contains(c) {
                end = offset;
            }
        } else {
            break;
        }
    }
    Ok(end)
}

fn balanced(text: &str, nested: bool, work: &mut Work<'_>) -> Result<Option<usize>, Error> {
    let before = scan_chars(text, path_alphabet, work)?;
    match text.as_bytes().get(before) {
        Some(b')') if before > 0 => Ok(Some(before + 1)),
        Some(b'(') if nested => {
            let tail = text.get(before + 1..).ok_or(Error::Internal)?;
            let Some(inside) = balanced(tail, false, work)? else {
                return Ok(None);
            };
            let tail = tail.get(inside..).ok_or(Error::Internal)?;
            let after = scan_chars(tail, path_alphabet, work)?;
            Ok((tail.as_bytes().get(after) == Some(&b')'))
                .then_some(before + 1 + inside + after + 1))
        }
        _ => Ok(None),
    }
}

fn query(text: &str, work: &mut Work<'_>) -> Result<usize, Error> {
    let Some(tail) = text.strip_prefix('?') else {
        return Ok(0);
    };
    let mut end = 0;
    let mut chars = tail.char_indices();
    while let Some((offset, c)) = work.next_char_index(&mut chars)? {
        if c.is_ascii_alphanumeric() || "-_&=#/".contains(c) {
            end = offset + 2;
        } else if !"!?*'@();:+$%[].,~|".contains(c) {
            break;
        }
    }
    Ok(end)
}
