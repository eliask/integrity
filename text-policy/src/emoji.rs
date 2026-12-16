use std::ops::Range;

use crate::Edition;
use bounded_unicode::emoji::{EmojiCursor, SequenceFacts};

use crate::Exhaustion;
use crate::accounting::Unmetered;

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

fn element(edition: Edition, text: &str) -> bool {
    let mut cursor = edition.emoji_cursor();
    let mut is_root = true;
    let mut accepted = false;
    for c in text.chars() {
        let Some(next) = advance(cursor, is_root, c) else {
            return false;
        };
        (cursor, accepted) = next;
        is_root = false;
    }
    accepted
}

fn joined(edition: Edition, cluster: &str) -> Result<bool, Exhaustion> {
    let mut rest = cluster;
    let mut linked = false;
    loop {
        // Find the next separator without ever rescanning a processed element.
        let end = rest.find('\u{200D}').unwrap_or(rest.len());
        if !linked && end == rest.len() {
            return Ok(false);
        }
        if !element(edition, rest.get(..end).ok_or(Exhaustion::Internal)?) {
            return Ok(false);
        }
        if end == rest.len() {
            return Ok(true);
        }
        linked = true;
        rest = rest.get(end + 3..).ok_or(Exhaustion::Internal)?;
    }
}

pub(super) fn listed_cluster(edition: Edition, cluster: &str) -> bool {
    let mut chars = cluster.chars();
    if let Some(scalar) = chars.next()
        && chars.as_str() == "\u{FE0E}"
        && edition.text_presentation_base(scalar)
    {
        return true;
    }
    element(edition, cluster)
}

fn longest(edition: Edition, text: &str) -> usize {
    let mut chars = text.char_indices();
    let mut cursor = edition.emoji_cursor();
    let mut is_root = true;
    let mut end = 0;
    while let Some((i, c)) = chars.next() {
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
    end
}

pub(super) fn matches<E: From<Exhaustion>>(
    edition: Edition,
    text: &str,
    mut visit: impl FnMut(Range<usize>, Range<usize>) -> Result<(), E>,
) -> Result<(), E> {
    edition.grapheme_clusters(text, true, &mut Unmetered, |base, cluster, _| {
        cluster_matches(edition, base, cluster, &mut visit)
    })
}

pub(super) fn cluster_matches<E: From<Exhaustion>>(
    edition: Edition,
    base: usize,
    cluster: &str,
    mut visit: impl FnMut(Range<usize>, Range<usize>) -> Result<(), E>,
) -> Result<(), E> {
    let span = base..base + cluster.len();
    if joined(edition, cluster)? {
        return visit(span.clone(), span);
    }
    let mut i = 0;
    while i < cluster.len() {
        let tail = cluster.get(i..).ok_or(Exhaustion::Internal)?;
        let mut chars = tail.chars();
        let first = chars.next().ok_or(Exhaustion::Internal)?;
        if chars.as_str().starts_with("\u{FE0E}") && edition.text_presentation_base(first) {
            i += first.len_utf8() + '\u{FE0E}'.len_utf8();
            continue;
        }
        let len = longest(edition, tail);
        if len > 0 {
            visit(span.clone(), base + i..base + i + len)?;
            i += len;
        } else {
            i += first.len_utf8();
        }
    }
    Ok(())
}
