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
    let mut chars = text.char_indices();
    while let Some((_, c)) = work.next_char_index(&mut chars)? {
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
        let mut chars = rest.char_indices();
        while let Some((at, c)) = work.next_char_index(&mut chars)? {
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

fn text_presentation_base(c: char) -> bool {
    TEXT_PRESENTATION.binary_search(&u32::from(c)).is_ok()
}

pub(super) fn listed_cluster(cluster: &str, work: &mut Work) -> Result<bool, Error> {
    work.charge(1)?;
    let mut chars = cluster.chars();
    if let Some(scalar) = chars.next()
        && chars.as_str() == "\u{FE0E}"
        && text_presentation_base(scalar)
    {
        return Ok(true);
    }
    element(cluster, work)
}

fn longest(text: &str, work: &mut Work) -> Result<usize, Error> {
    let mut chars = text.char_indices();
    let mut node = 0;
    let mut end = 0;
    while let Some((i, c)) = work.next_char_index(&mut chars)? {
        if chars.as_str().starts_with("\u{FE0E}") && text_presentation_base(c) {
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
        cluster_matches(base, cluster, work, &mut visit)
    })
}

pub(super) fn cluster_matches<E: From<Error>>(
    base: usize,
    cluster: &str,
    work: &mut Work,
    mut visit: impl FnMut(Range<usize>, Range<usize>, &mut Work) -> Result<(), E>,
) -> Result<(), E> {
    let span = base..base + cluster.len();
    if joined(cluster, work)? {
        return visit(span.clone(), span, work);
    }
    let mut i = 0;
    while i < cluster.len() {
        work.charge(1)?;
        let tail = cluster.get(i..).ok_or(Error::Internal)?;
        let mut chars = tail.chars();
        let first = chars.next().ok_or(Error::Internal)?;
        if chars.as_str().starts_with("\u{FE0E}") && text_presentation_base(first) {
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
}
