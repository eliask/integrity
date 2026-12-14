use bounded_unicode::Edition;

use crate::{Error, Work, grapheme, push};

use super::ruby_strip_edge;

pub(super) const MAX: usize = 500;
const URL_WEIGHT: usize = 23;

pub(super) struct Count {
    graphemes: grapheme::Boundaries,
    pub(super) total: usize,
    trimmed_total: usize,
    pub(super) cap: usize,
}

impl Count {
    pub(super) fn new(edition: Edition) -> Self {
        Self {
            graphemes: edition.grapheme_boundaries(),
            total: 0,
            trimmed_total: 0,
            cap: 0,
        }
    }

    fn scalar(&mut self, c: char, start: usize) {
        if self.graphemes.starts_cluster(c) {
            if self.trimmed_total <= MAX {
                self.cap = start;
            }
            self.total += 1;
        }
        // Whitespace at a cut becomes trailing whitespace and is stripped.
        if !ruby_strip_edge(c) {
            self.trimmed_total = self.total;
        }
    }
}

fn plain(edition: Edition, text: &str, offset: usize, mut measured: impl FnMut(usize)) -> Count {
    let mut count = Count::new(edition);
    for (pos, scalar) in text.char_indices() {
        count.scalar(scalar, offset + pos);
        measured(count.trimmed_total);
    }
    count
}

pub(super) fn warning(edition: Edition, text: &str, work: &mut Work) -> (usize, usize) {
    let (text, offset) = prepare_contents(text);
    let count = plain(edition, text, offset, |total| {
        if total > MAX {
            work.exceed(crate::Length::MastodonWeighted, MAX);
        }
    });
    (count.total, count.cap)
}

pub(super) fn count(
    edition: Edition,
    body: &str,
    warning: &str,
    quote: bool,
    work: &mut Work,
    mut measured: impl FnMut(usize, &mut Work),
) -> Result<Count, Error> {
    // Cover the bounded field passes before inspecting either field. Entity
    // extraction charges separately for its lookahead.
    work.read(body.len())?;
    work.read(warning.len())?;
    let (body, warning, promoted) = preprocess_attributes(body, warning, quote);
    if promoted {
        work.read(body.len())?;
    }
    let (body, offset) = prepare_contents(body);
    let (warning, _) = prepare_contents(warning);
    let mut count = countable_length(edition, body, offset, warning, work, &mut measured)?;
    if promoted {
        count.cap = 0;
    }
    Ok(count)
}

fn preprocess_attributes<'a>(
    body: &'a str,
    warning: &'a str,
    quote: bool,
) -> (&'a str, &'a str, bool) {
    if !quote
        && !warning.is_empty()
        && body.chars().all(char::is_whitespace)
        && warning.chars().any(|c| !c.is_whitespace())
    {
        (warning, "", true)
    } else {
        (body, warning, false)
    }
}

fn prepare_contents(text: &str) -> (&str, usize) {
    let leading = text.trim_start_matches(ruby_strip_edge);
    let offset = text.len() - leading.len();
    (leading.trim_end_matches(ruby_strip_edge), offset)
}

fn countable_length(
    edition: Edition,
    text: &str,
    offset: usize,
    warning: &str,
    work: &mut Work,
    measured: &mut impl FnMut(usize, &mut Work),
) -> Result<Count, Error> {
    // Promotion is settled, so the warning's ordinary count is a lower bound.
    let mut count = plain(edition, warning, 0, |total| measured(total, work));
    count.cap = 0;
    if text.chars().all(char::is_whitespace) {
        return Ok(count);
    }
    let mut chars = text.char_indices();
    let mut previous = None;
    let mut unspaced_prefix = false;
    while let Some((pos, c)) = chars.next() {
        let tail = text.get(pos..).ok_or(Error::Internal)?;
        if matches!(c, 'h' | 'H')
            && (previous.is_none_or(url_boundary) || unspaced_prefix)
            && let Some(size) = url(tail, work)?
        {
            for _ in 0..URL_WEIGHT {
                count.scalar('x', offset + pos);
            }
            while chars.offset() < pos + size {
                previous = chars.next().map(|(_, c)| c);
            }
            unspaced_prefix = false;
        } else if c == '@'
            && previous.is_none_or(mention_boundary)
            && let Some((local_end, end)) = mention(tail, work)?
        {
            count.scalar('@', offset + pos);
            while chars.offset() < pos + end {
                let (next, c) = chars.next().ok_or(Error::Internal)?;
                if next < pos + local_end {
                    count.scalar(c, offset + next);
                    measured(count.total, work);
                }
                previous = Some(c);
            }
            unspaced_prefix = false;
        } else {
            count.scalar(c, offset + pos);
            unspaced_prefix =
                unspaced_script(c) && (unspaced_prefix || previous.is_none_or(url_boundary));
            previous = Some(c);
        }
        measured(count.trimmed_total, work);
    }
    Ok(count)
}

fn unspaced_script(c: char) -> bool {
    matches!(c, '\u{0E00}'..='\u{0EFF}' | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}'
        | '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{323AF}')
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || matches!(c, '\u{0300}'..='\u{036F}')
}

fn mention_boundary(c: char) -> bool {
    // Ruby's word class includes Unicode marks and connector punctuation.
    // Discount after whitespace or known ASCII separators.
    c.is_whitespace() || c.is_ascii() && !c.is_ascii_alphanumeric() && !matches!(c, '_' | '=' | '/')
}

fn url_boundary(c: char) -> bool {
    !c.is_alphanumeric() && !matches!(c, '-' | '.' | '/' | '@' | '\u{0300}'..='\u{036F}')
}

fn labels(
    text: &str,
    char_in_label: impl Fn(char) -> bool,
    work: &mut Work,
) -> Result<(usize, usize), Error> {
    let mut endpoint = (0, 0);
    let mut chars = text.char_indices();
    let mut scalars = 0;
    while let Some((pos, c)) = work.next_char_index(&mut chars)? {
        scalars += 1;
        if char_in_label(c) {
            endpoint = (pos + c.len_utf8(), scalars);
        } else if pos == 0 || !matches!(c, '.' | '-') {
            break;
        }
    }
    Ok(endpoint)
}

fn mention(text: &str, work: &mut Work) -> Result<Option<(usize, usize)>, Error> {
    let local = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let host = |c: char| word(c) || matches!(c, '۽' | '۾' | '་');
    let after_at = text.strip_prefix('@').ok_or(Error::Internal)?;
    let (local_size, _) = labels(after_at, local, work)?;
    if local_size == 0 {
        return Ok(None);
    }
    let end = 1 + local_size;
    let Some(domain) = text.get(end..).and_then(|tail| tail.strip_prefix('@')) else {
        return Ok(None);
    };
    let (span, scalars) = labels(domain, host, work)?;
    if span == 0 {
        return Ok(None);
    }
    let tail = domain.get(span..).ok_or(Error::Internal)?;
    if scalars > 253 || tail.starts_with(['@', '＠']) || tail.starts_with("://") {
        return Ok(None);
    }
    Ok(Some((end, end + 1 + span)))
}

fn url(text: &str, work: &mut Work) -> Result<Option<usize>, Error> {
    let scheme = ["https://", "http://"].into_iter().find(|scheme| {
        text.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    let Some(scheme) = scheme else {
        return Ok(None);
    };
    let after = text.get(scheme.len()..).ok_or(Error::Internal)?;
    let mut host_end = 0;
    let mut host_scalars = 0;
    let mut label_start = 0;
    let mut labels = 1;
    let mut invalid = false;
    let mut starts_with_dash = false;
    let mut last = '-';
    let mut before_dot = None;
    let mut chars = after.char_indices();
    while let Some((pos, c)) = work.next_char_index(&mut chars)? {
        if !c.is_alphanumeric() && !matches!(c, '-' | '.' | '。' | '\u{0300}'..='\u{036F}') {
            break;
        }
        host_end = pos + c.len_utf8();
        host_scalars += 1;
        if host_scalars > 254 {
            return Ok(None);
        }
        if matches!(c, '.' | '。') {
            invalid |= pos == label_start || starts_with_dash || last == '-';
            before_dot = Some((pos, label_start, labels, invalid));
            label_start = host_end;
            labels += 1;
        } else if pos == label_start {
            starts_with_dash = c == '-';
        }
        last = c;
    }
    let (host_end, suffix_start, labels, invalid) = if label_start == host_end {
        let Some(host) = before_dot else {
            return Ok(None);
        };
        host
    } else {
        (
            host_end,
            label_start,
            labels,
            invalid || starts_with_dash || last == '-',
        )
    };
    if suffix_start == 0
        || labels > 5
        || invalid
        || !super::super::x::known_suffix(
            after.get(suffix_start..host_end).ok_or(Error::Internal)?,
            work,
        )?
    {
        return Ok(None);
    }
    let after_host = after.get(host_end..).ok_or(Error::Internal)?;
    let mut rest = after_host
        .strip_prefix(['.', '。'])
        .filter(|text| text.starts_with(['/', '?', '#']))
        .unwrap_or(after_host);
    if let Some(port) = rest.strip_prefix(':') {
        let mut size = 0;
        let mut value = Some(0_u16);
        while size < port.len() {
            work.read(1)?;
            let &c = port.as_bytes().get(size).ok_or(Error::Internal)?;
            if !c.is_ascii_digit() {
                break;
            }
            value =
                value.and_then(|number| number.checked_mul(10)?.checked_add(u16::from(c - b'0')));
            size += 1;
        }
        if size != 0 {
            if value.is_none_or(|number| number == 0) {
                return Ok(None);
            }
            rest = port.get(size..).ok_or(Error::Internal)?;
        }
    }
    let head = text.len() - rest.len();
    let mut end = head;
    if rest.starts_with(['/', '?', '#']) {
        let mut closes = Vec::new();
        let mut chars = rest.char_indices();
        while let Some((pos, c)) = work.next_char_index(&mut chars)? {
            match c {
                '(' => push(&mut closes, ')')?,
                '[' => push(&mut closes, ']')?,
                ')' | ']' if closes.pop() != Some(c) => break,
                '<' | '>' | '"' | '\'' | '`' | '\\' => break,
                c if c.is_whitespace() || c.is_control() => break,
                _ => {}
            }
            if !matches!(c, '.' | ',' | ':' | ';' | '!' | '?') {
                end = head + pos + c.len_utf8();
            }
        }
        if end == head && rest.starts_with('/') {
            end += 1;
        }
    }
    let selected = text.get(..end).ok_or(Error::Internal)?;
    work.read(selected.len())?;
    Ok((selected.chars().count() <= 4_096).then_some(end))
}
