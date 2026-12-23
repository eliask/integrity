//! `blank-substitutes@1`: characters that display as blank but are not spaces, outside the
//! writing that uses them.

use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

const BRAILLE_BLANK: char = '\u{2800}';

const fn is_braille_letter(scalar: char) -> bool {
    matches!(scalar, '\u{2801}'..='\u{28FF}')
}

/// Each U+2800 BRAILLE PATTERN BLANK in a run of them that no non-blank Braille pattern
/// (U+2801..=U+28FF) touches on either side. Beside Braille it is the space of Braille text;
/// elsewhere it is a blank that is not whitespace, used to fake an empty or spaced value.
pub(super) fn blank_substitutes(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut previous = None;
    let mut chars = text.char_indices().peekable();
    while let Some((start, scalar)) = chars.next() {
        if scalar != BRAILLE_BLANK {
            previous = Some(scalar);
            continue;
        }
        let mut end = start + scalar.len_utf8();
        while let Some(&(at, BRAILLE_BLANK)) = chars.peek() {
            end = at + BRAILLE_BLANK.len_utf8();
            chars.next();
        }
        let after = chars.peek().map(|&(_, next)| next);
        if !previous.is_some_and(is_braille_letter) && !after.is_some_and(is_braille_letter) {
            let classes = edition.classes(BRAILLE_BLANK);
            let kind = MatchKind::Scalar {
                scalar: BRAILLE_BLANK,
                classes,
            };
            let width = BRAILLE_BLANK.len_utf8();
            for at in (start..end).step_by(width) {
                emit(Event::complete(at..at + width, kind))?;
            }
        }
        previous = Some(BRAILLE_BLANK);
    }
    Ok(())
}
