use std::ops::Range;

use crate::{Error, Work, generated_properties::*, grapheme};

fn edge(node: usize, scalar: char) -> Option<usize> {
    let &(start, end, _) = EMOJI_NODES.get(node)?;
    let edges = EMOJI_EDGES.get(start..end)?;
    let i = edges
        .binary_search_by_key(&u32::from(scalar), |&(cp, _)| cp)
        .ok()?;
    edges.get(i).map(|&(_, child)| child)
}

fn terminal(node: usize) -> bool {
    EMOJI_NODES
        .get(node)
        .is_some_and(|&(_, _, terminal)| terminal)
}

fn element(text: &str, work: &mut Work) -> Result<bool, Error> {
    let mut node = 0;
    for c in text.chars() {
        work.charge(1)?;
        let Some(next) = edge(node, c) else {
            return Ok(false);
        };
        node = next;
    }
    Ok(terminal(node))
}

fn joined(cluster: &str, work: &mut Work) -> Result<bool, Error> {
    let mut rest = cluster;
    let mut linked = false;
    loop {
        // Find the next separator without ever rescanning a processed element.
        let mut end = rest.len();
        for (at, c) in rest.char_indices() {
            work.charge(1)?;
            if c == '\u{200D}' {
                end = at;
                break;
            }
        }
        if !linked && end == rest.len() {
            return Ok(false);
        }
        if !element(rest.get(..end).ok_or(Error::Internal)?, work)? {
            return Ok(false);
        }
        if end == rest.len() {
            return Ok(true);
        }
        linked = true;
        rest = rest.get(end + 3..).ok_or(Error::Internal)?;
    }
}

fn protected(c: char, next: Option<char>) -> bool {
    next == Some('\u{FE0E}') && TEXT_PRESENTATION.binary_search(&u32::from(c)).is_ok()
}

fn longest(text: &str, work: &mut Work) -> Result<usize, Error> {
    let mut chars = text.char_indices().peekable();
    let mut node = 0;
    let mut end = 0;
    while let Some((i, c)) = chars.next() {
        work.charge(1)?;
        if protected(c, chars.peek().map(|&(_, next)| next)) {
            break;
        }
        let Some(next) = edge(node, c) else {
            break;
        };
        node = next;
        if terminal(node) {
            end = i + c.len_utf8();
        }
    }
    Ok(end)
}

pub(super) fn matches<E: From<Error>>(
    text: &str,
    closed: bool,
    work: &mut Work,
    mut visit: impl FnMut(Range<usize>, Range<usize>, &mut Work) -> Result<(), E>,
) -> Result<(), E> {
    grapheme::clusters(text, closed, work, |base, cluster, work| {
        let span = base..base + cluster.len();
        if joined(cluster, work)? {
            return visit(span.clone(), span, work);
        }
        let mut i = 0;
        while let Some((tail, first)) = cluster
            .get(i..)
            .and_then(|tail| tail.chars().next().map(|c| (tail, c)))
        {
            work.charge(1)?;
            if protected(first, tail.chars().nth(1)) {
                i += first.len_utf8() + '\u{FE0E}'.len_utf8();
                continue;
            }
            let len = longest(tail, work)?;
            if len > 0 {
                visit(span.clone(), base + i..base + i + len, work)?;
                i += len;
            } else {
                i += first.len_utf8();
            }
        }
        Ok(())
    })
}
