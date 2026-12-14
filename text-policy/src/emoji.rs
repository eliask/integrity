use std::ops::Range;

use bounded_unicode::Edition;
use bounded_unicode::emoji::{EmojiCursor, SequenceFacts};

use crate::Exhaustion;
use crate::accounting::WorkMeter;

const SINGLE: SequenceFacts = SequenceFacts::RGI
    .union(SequenceFacts::VALID_FLAG_TAG)
    .union(SequenceFacts::EMOJI_VARIATION);
const MULTI: SequenceFacts = SINGLE
    .union(SequenceFacts::MINIMALLY_QUALIFIED)
    .union(SequenceFacts::UNQUALIFIED);

fn advance(cursor: EmojiCursor, is_root: bool, scalar: char) -> Option<(EmojiCursor, bool)> {
    let next = cursor.step(scalar)?;
    let accepted = next
        .facts()
        .intersects(if is_root { SINGLE } else { MULTI });
    // Stop reading at prefixes that cannot reach a spelling accepted by emoji@1.
    (accepted || next.continuation_facts().intersects(MULTI)).then_some((next, accepted))
}

fn element(edition: Edition, text: &str, work: &mut WorkMeter<'_>) -> Result<bool, Exhaustion> {
    let mut cursor = edition.emoji_cursor();
    let mut is_root = true;
    let mut accepted = false;
    let mut chars = text.char_indices();
    while let Some((_, c)) = work.next_char_index(&mut chars)? {
        let Some(next) = advance(cursor, is_root, c) else {
            return Ok(false);
        };
        (cursor, accepted) = next;
        is_root = false;
    }
    Ok(accepted)
}

fn joined(edition: Edition, cluster: &str, work: &mut WorkMeter<'_>) -> Result<bool, Exhaustion> {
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
        if !element(edition, rest.get(..end).ok_or(Exhaustion::Internal)?, work)? {
            return Ok(false);
        }
        if end == rest.len() {
            return Ok(true);
        }
        linked = true;
        rest = rest.get(end + 3..).ok_or(Exhaustion::Internal)?;
    }
}

pub(super) fn listed_cluster(
    edition: Edition,
    cluster: &str,
    work: &mut WorkMeter<'_>,
) -> Result<bool, Exhaustion> {
    work.charge_u64(1)?;
    let mut chars = cluster.chars();
    if let Some(scalar) = chars.next()
        && chars.as_str() == "\u{FE0E}"
        && edition.text_presentation_base(scalar)
    {
        return Ok(true);
    }
    element(edition, cluster, work)
}

fn longest(edition: Edition, text: &str, work: &mut WorkMeter<'_>) -> Result<usize, Exhaustion> {
    let mut chars = text.char_indices();
    let mut cursor = edition.emoji_cursor();
    let mut is_root = true;
    let mut end = 0;
    while let Some((i, c)) = work.next_char_index(&mut chars)? {
        if chars.as_str().starts_with("\u{FE0E}") && edition.text_presentation_base(c) {
            break;
        }
        let Some((next, accepted)) = advance(cursor, is_root, c) else {
            break;
        };
        cursor = next;
        is_root = false;
        if accepted {
            end = i + c.len_utf8();
        }
    }
    Ok(end)
}

pub(super) fn matches<E: From<Exhaustion>>(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
    mut visit: impl FnMut(Range<usize>, Range<usize>, &mut WorkMeter<'_>) -> Result<(), E>,
) -> Result<(), E> {
    edition.grapheme_clusters(text, closed, work, |base, cluster, work| {
        cluster_matches(edition, base, cluster, work, &mut visit)
    })
}

pub(super) fn cluster_matches<E: From<Exhaustion>>(
    edition: Edition,
    base: usize,
    cluster: &str,
    work: &mut WorkMeter<'_>,
    mut visit: impl FnMut(Range<usize>, Range<usize>, &mut WorkMeter<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let span = base..base + cluster.len();
    if joined(edition, cluster, work)? {
        return visit(span.clone(), span, work);
    }
    let mut i = 0;
    while i < cluster.len() {
        work.charge_u64(1)?;
        let tail = cluster.get(i..).ok_or(Exhaustion::Internal)?;
        let mut chars = tail.chars();
        let first = chars.next().ok_or(Exhaustion::Internal)?;
        if chars.as_str().starts_with("\u{FE0E}") && edition.text_presentation_base(first) {
            i += first.len_utf8() + '\u{FE0E}'.len_utf8();
            continue;
        }
        let len = longest(edition, tail, work)?;
        if len > 0 {
            visit(span.clone(), base + i..base + i + len, work)?;
            i += len;
        } else {
            i += first.len_utf8();
        }
    }
    Ok(())
}
