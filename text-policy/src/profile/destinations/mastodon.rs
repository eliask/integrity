use crate::{Error, Work, grapheme, push};

use super::{ruby_blank, ruby_edge};

pub(super) const MAX: usize = 500;
const URL_WEIGHT: usize = 23;

#[derive(Default)]
struct Count {
    graphemes: grapheme::Boundaries,
    total: usize,
    trimmed_total: usize,
    fitting: Option<usize>,
}

impl Count {
    fn scalar(&mut self, c: char, start: Option<usize>) {
        if self.graphemes.starts_cluster(c) {
            if self.trimmed_total <= MAX {
                self.fitting = start;
            }
            self.total += 1;
        }
        // Whitespace at a cut becomes trailing whitespace and is stripped.
        if !ruby_edge(c) {
            self.trimmed_total = self.total;
        }
    }
}

pub(super) fn warning(text: &str) -> (usize, Option<usize>) {
    let leading = text.trim_start_matches(ruby_edge);
    let offset = text.len() - leading.len();
    let trimmed = leading.trim_end_matches(ruby_edge);
    let mut count = Count::default();
    for (pos, c) in trimmed.char_indices() {
        count.scalar(c, Some(offset + pos));
    }
    (count.total, count.fitting)
}

pub(super) fn measure(
    body: &str,
    warning: &str,
    quote: bool,
    work: &mut Work,
) -> Result<(usize, Option<usize>), Error> {
    let full = count(body, warning, quote, work)?;
    if full.total <= MAX || ruby_blank(body) {
        return Ok((full.total, None));
    }

    // A cut can expose a shorter valid URL or change which field is counted as the body.
    // Start at the counted boundary, then recheck cuts against the same rule.
    let leading_blank = body.len() - body.trim_start_matches(char::is_whitespace).len();
    let mut end = full.fitting.unwrap_or(leading_blank).max(leading_blank);
    loop {
        let prefix = body.get(..end).ok_or(Error::Internal)?;
        work.charge(prefix.len())?;
        if count(prefix, warning, quote, work)?.total <= MAX {
            return Ok((full.total, Some(end)));
        }
        if end <= leading_blank {
            return Ok((full.total, None));
        }
        let (previous, _) = prefix.char_indices().next_back().ok_or(Error::Internal)?;
        end = previous;
    }
}

fn count(body: &str, warning: &str, quote: bool, work: &mut Work) -> Result<Count, Error> {
    work.charge(warning.len())?;
    let (body, warning) = if !quote && ruby_blank(body) && !ruby_blank(warning) {
        (warning, "")
    } else {
        (body, warning)
    };
    let mut count = Count::default();
    for c in warning.trim_matches(ruby_edge).chars() {
        count.scalar(c, None);
    }
    let leading = body.trim_start_matches(ruby_edge);
    let offset = body.len() - leading.len();
    let text = leading.trim_end_matches(ruby_edge);
    if ruby_blank(text) {
        return Ok(count);
    }

    let mut chars = text.char_indices().peekable();
    let mut previous = None;
    let mut unspaced_prefix = false;
    while let Some((pos, c)) = chars.next() {
        let tail = text.get(pos..).ok_or(Error::Internal)?;
        let at = offset + pos;
        if matches!(c, 'h' | 'H')
            && (previous.is_none_or(url_boundary) || unspaced_prefix)
            && let Some(size) = url(tail, work)?
        {
            for _ in 0..URL_WEIGHT {
                count.scalar('x', Some(at));
            }
            while let Some((_, c)) = chars.next_if(|&(next, _)| next < pos + size) {
                previous = Some(c);
            }
            unspaced_prefix = false;
        } else if c == '@'
            && previous.is_none_or(mention_boundary)
            && let Some((local_end, end)) = mention(tail, work)?
        {
            count.scalar('@', Some(at));
            while let Some((next, c)) = chars.next_if(|&(next, _)| next < pos + end) {
                if next < pos + local_end {
                    count.scalar(c, Some(offset + next));
                }
                previous = Some(c);
            }
            unspaced_prefix = false;
        } else {
            count.scalar(c, Some(at));
            unspaced_prefix =
                unspaced_script(c) && (unspaced_prefix || previous.is_none_or(url_boundary));
            previous = Some(c);
        }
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
) -> Result<usize, Error> {
    let mut endpoint = 0;
    let mut chars = text.char_indices();
    while let Some((pos, c)) = work.next_char_index(&mut chars)? {
        if char_in_label(c) {
            endpoint = pos + c.len_utf8();
        } else if !matches!(c, '.' | '-') {
            break;
        }
    }
    Ok(endpoint)
}

fn mention(text: &str, work: &mut Work) -> Result<Option<(usize, usize)>, Error> {
    let local = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let host = |c: char| word(c) || matches!(c, '۽' | '۾' | '་');
    let after_at = text.strip_prefix('@').ok_or(Error::Internal)?;
    if !after_at.starts_with(local) {
        return Ok(None);
    }
    let end = 1 + labels(after_at, local, work)?;
    let Some(domain) = text.get(end..).and_then(|tail| tail.strip_prefix('@')) else {
        return Ok(None);
    };
    if !domain.starts_with(host) {
        return Ok(None);
    }
    let span = labels(domain, host, work)?;
    let tail = domain.get(span..).ok_or(Error::Internal)?;
    if domain.get(..span).ok_or(Error::Internal)?.chars().count() > 253
        || tail.starts_with(['@', '＠'])
        || tail.starts_with("://")
    {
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
    }
    let raw = after.get(..host_end).ok_or(Error::Internal)?;
    let host = raw.strip_suffix(['.', '。']).unwrap_or(raw);
    let Some((_, suffix)) = host.rsplit_once(['.', '。']) else {
        return Ok(None);
    };
    if host.split(['.', '。']).count() > 5
        || host
            .split(['.', '。'])
            .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
        || !super::super::x::known_suffix(suffix, work)?
    {
        return Ok(None);
    }
    let after_host = after.get(host.len()..).ok_or(Error::Internal)?;
    let mut rest = after_host
        .strip_prefix(['.', '。'])
        .filter(|text| text.starts_with(['/', '?', '#']))
        .unwrap_or(after_host);
    if let Some(port) = rest.strip_prefix(':') {
        let mut size = 0;
        while size < port.len() {
            work.charge(1)?;
            let &c = port.as_bytes().get(size).ok_or(Error::Internal)?;
            if !c.is_ascii_digit() {
                break;
            }
            size += 1;
        }
        if size != 0 {
            if port
                .get(..size)
                .and_then(|s| s.parse::<u16>().ok())
                .is_none_or(|n| n == 0)
            {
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
    work.charge(selected.len())?;
    Ok((selected.chars().count() <= 4_096).then_some(end))
}
