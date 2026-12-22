//! `emoji@1`, and the emoji sequences that `invisibles@1` passes.

use bounded_unicode::emoji::{EmojiCursor, SequenceFacts};

use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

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
    let mut cursor = edition.unicode().emoji_cursor();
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
        && edition.unicode().text_presentation_base(scalar)
    {
        return true;
    }
    element(edition, cluster)
}

fn longest(edition: Edition, text: &str) -> usize {
    let mut chars = text.char_indices();
    let mut cursor = edition.unicode().emoji_cursor();
    let mut is_root = true;
    let mut end = 0;
    while let Some((i, c)) = chars.next() {
        if chars.as_str().starts_with("\u{FE0E}") && edition.unicode().text_presentation_base(c) {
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

/// Each listed emoji spelling: a whole cluster when it joins listed elements, otherwise the
/// longest listed spelling at each position of the cluster, skipping a registered text
/// presentation pair.
pub(super) fn emoji(edition: Edition, text: &str, emit: &mut Emit<'_>) -> Result<(), Exhaustion> {
    if !edition.unicode().has_emoji_data() {
        return Err(Exhaustion::Internal);
    }
    edition
        .unicode()
        .grapheme_clusters(text, true, |base, cluster| {
            if joined(edition, cluster)? {
                return emit(Event::complete(
                    base..base + cluster.len(),
                    MatchKind::Emoji,
                ));
            }
            let mut i = 0;
            while i < cluster.len() {
                let tail = cluster.get(i..).ok_or(Exhaustion::Internal)?;
                let mut chars = tail.chars();
                let first = chars.next().ok_or(Exhaustion::Internal)?;
                if chars.as_str().starts_with("\u{FE0E}")
                    && edition.unicode().text_presentation_base(first)
                {
                    i += first.len_utf8() + '\u{FE0E}'.len_utf8();
                    continue;
                }
                let len = longest(edition, tail);
                if len > 0 {
                    emit(Event::complete(base + i..base + i + len, MatchKind::Emoji))?;
                    i += len;
                } else {
                    i += first.len_utf8();
                }
            }
            Ok(())
        })
}
