//! `paste-debris@1`: characters that copying leaves in text, which the repair deletes; and
//! `word-joiners@1`: a U+2060 WORD JOINER between two visible characters, an author's request
//! that no line break falls there.

use super::context::{
    NonJoinerContext, NonJoinerScan, ZeroWidthSpaceContext, ZeroWidthSpaceScan,
    is_jamo_separation, is_word_joining,
};
use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

/// Every U+FEFF; every U+2060 outside word-joining context that does not separate two Hangul
/// compatibility jamo; every U+200B outside a word break or a jamo separation, and each U+200B
/// after the first of a run there, so the run keeps one; and U+200C beside a space, punctuation
/// or an end of the text, unless a combining mark directly follows it.
pub(super) fn paste_debris(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut prev = None;
    let mut non_joiners = NonJoinerScan::new();
    let mut spaces = ZeroWidthSpaceScan::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, scalar)) = chars.next() {
        let end = at + scalar.len_utf8();
        let next = chars.peek().map(|&(_, next)| next);
        let debris = match scalar {
            '\u{200B}' => !matches!(
                spaces.classify(edition, text, end)?,
                ZeroWidthSpaceContext::WordBreak | ZeroWidthSpaceContext::JamoSeparation
            ),
            '\u{200C}' => {
                non_joiners.classify(edition, text, end)? == NonJoinerContext::Debris
            }
            '\u{2060}' => {
                !is_word_joining(edition, prev, next) && !is_jamo_separation(prev, next)
            }
            '\u{FEFF}' => true,
            _ => false,
        };
        non_joiners.advance(edition, scalar);
        spaces.advance(scalar);
        prev = Some(scalar);
        if debris {
            let classes = edition.classes(scalar);
            emit(Event::repair(
                at..end,
                MatchKind::Scalar { scalar, classes },
                "",
            ))?;
        }
    }
    Ok(())
}

/// Every U+2060 whose neighbours are both visible, as `is_word_joining` defines; the repair
/// deletes it.
pub(super) fn word_joiners(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut prev = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, scalar)) = chars.next() {
        let next = chars.peek().map(|&(_, next)| next);
        if scalar == '\u{2060}' && is_word_joining(edition, prev, next) {
            let classes = edition.classes(scalar);
            emit(Event::repair(
                at..at + scalar.len_utf8(),
                MatchKind::Scalar { scalar, classes },
                "",
            ))?;
        }
        prev = Some(scalar);
    }
    Ok(())
}
