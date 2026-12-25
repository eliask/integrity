//! `paste-debris@1`: characters that copying leaves in text, which the repair deletes; and
//! `word-joiners@1`: a U+2060 WORD JOINER between two visible characters, an author's request
//! that no line break falls there.

use super::context::{
    NonJoinerContext, NonJoinerScan, ZeroWidthSpaceContext, ZeroWidthSpaceScan, is_jamo_separation,
    is_word_joining,
};
use super::{Emit, Event, Start};
use crate::{Edition, Exhaustion, MatchKind};

/// The U+FEFF that starts the input, an encoding signature a paste brought along, but no other:
/// one inside the text can be an old no-break space or a signature left by joining files, which
/// only a person can tell apart, so `invisibles@1` refuses it; every U+2060 outside word-joining
/// context that does not separate two Hangul compatibility jamo; every U+200B outside a word break or a jamo separation, and each U+200B
/// after the first of a run there, so the run keeps one, but not one between a virama and a letter
/// of its script; and U+200C beside a space, punctuation or an end of the text, unless a combining
/// mark directly follows it or it is in an unresolved spelling, such as after a Malayalam chillu.
/// One after a virama at the end of a word is debris: keyboards for the Indic scripts delete it
/// before a space or punctuation, and the virama shows without it. And each direction mark or
/// U+00AD SOFT HYPHEN that repeats the one before it, looking past U+200B and U+2060, which this
/// repair deletes between them: the run keeps one, which marks the same direction or break.
pub(super) fn paste_debris(
    edition: Edition,
    text: &str,
    start: Start,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut prev = None;
    // The latest scalar other than U+200B and U+2060: what a repeated mark repeats.
    let mut repeated = None;
    let mut non_joiners = NonJoinerScan::new();
    let mut spaces = ZeroWidthSpaceScan::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, scalar)) = chars.next() {
        let end = at + scalar.len_utf8();
        let next = chars.peek().map(|&(_, next)| next);
        let signature = scalar == '\u{FEFF}' && at == 0 && start == Start::Input;
        let debris = match scalar {
            '\u{200B}' => !matches!(
                spaces.classify(edition, text, end)?,
                ZeroWidthSpaceContext::WordBreak
                    | ZeroWidthSpaceContext::JamoSeparation
                    | ZeroWidthSpaceContext::ViramaBoundary
            ),
            '\u{200C}' => non_joiners.classify(edition, text, end)? == NonJoinerContext::Debris,
            '\u{2060}' => !is_word_joining(edition, text, at) && !is_jamo_separation(prev, next),
            '\u{FEFF}' => signature,
            '\u{00AD}' | '\u{200E}' | '\u{200F}' | '\u{061C}' => repeated == Some(scalar),
            _ => false,
        };
        if !matches!(scalar, '\u{200B}' | '\u{2060}') {
            repeated = Some(scalar);
        }
        // The neighbourhood tests read the text as the repair leaves it, without the signature.
        if !signature {
            non_joiners.advance(edition, scalar);
            spaces.advance(scalar);
        }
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

/// Every U+2060 between two visible characters, or bracketing a thin space between them, as
/// `is_word_joining` defines; the repair deletes it.
pub(super) fn word_joiners(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    for (at, scalar) in text.char_indices() {
        if scalar == '\u{2060}' && is_word_joining(edition, text, at) {
            let classes = edition.classes(scalar);
            emit(Event::repair(
                at..at + scalar.len_utf8(),
                MatchKind::Scalar { scalar, classes },
                "",
            ))?;
        }
    }
    Ok(())
}
