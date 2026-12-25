//! `blank-substitutes@1`: characters that display as blank but are neither whitespace nor
//! default ignorable, outside the writing that uses them; and the blank-rendering class that
//! `blank@1` reads.

use super::context::resolve_script_set;
use super::core::ScalarFacts;
use super::{Emit, Event};
use crate::{Class, Edition, Exhaustion, MatchKind};

/// The writing that uses a blank glyph.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writing {
    /// Braille text: beside a non-blank Braille pattern.
    Braille,
    /// Musical notation: the base of the combining mark after it.
    Music,
    /// Egyptian hieroglyphic text: beside an Egyptian hieroglyph.
    Egyptian,
}

/// The characters that the Unicode Standard says display blank but that are neither
/// `White_Space` nor `Default_Ignorable_Code_Point`, with the writing that uses each:
///
/// - U+2800 BRAILLE PATTERN BLANK, the Braille pattern with no dots (section 21.1, "Braille");
/// - U+1D159 MUSICAL SYMBOL NULL NOTEHEAD, which "has no distinct visual appearance of its own"
///   and carries stems and flags (section 21.2, "Western Musical Symbols");
/// - U+13441 EGYPTIAN HIEROGLYPH FULL BLANK and U+13442 HALF BLANK, which "are rendered as
///   whitespace" (section 11.4.3, "Editorial Marks").
///
/// <https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-21/> ·
/// <https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-11/>
const fn blank_glyph(scalar: char) -> Option<Writing> {
    match scalar {
        '\u{2800}' => Some(Writing::Braille),
        '\u{1D159}' => Some(Writing::Music),
        '\u{13441}' | '\u{13442}' => Some(Writing::Egyptian),
        _ => None,
    }
}

/// Whether `scalar` displays blank: whitespace, a default ignorable code point, which displays
/// as nothing (the Hangul fillers among them), or one of the blank glyphs above.
#[inline]
pub(super) const fn is_blank_rendering(scalar: char, facts: ScalarFacts) -> bool {
    facts.classes.contains(Class::WhiteSpace)
        || facts.classes.contains(Class::DefaultIgnorable)
        || blank_glyph(scalar).is_some()
}

/// Each blank glyph outside the writing that uses it. A run of U+2800 that a non-blank Braille
/// pattern (U+2801..=U+28FF) touches on either side is the space of Braille text; a run of
/// Egyptian blanks that an Egyptian hieroglyph touches on either side is an empty surface in that
/// text; a null notehead with a combining mark after it is the base the mark draws on.
/// Elsewhere each is a blank that is not whitespace, used to fake an empty or spaced value.
pub(super) fn blank_substitutes(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let egyptian = resolve_script_set(edition, &["Egyp"]);
    let unicode = edition.unicode();
    let beside = |writing: Writing, scalar: char| match writing {
        Writing::Braille => matches!(scalar, '\u{2801}'..='\u{28FF}'),
        Writing::Egyptian => {
            blank_glyph(scalar).is_none()
                && unicode
                    .letter_scripts(scalar)
                    .is_some_and(|scripts| scripts.intersects(egyptian))
        }
        Writing::Music => false,
    };
    let mut previous = None;
    let mut chars = text.char_indices().peekable();
    while let Some((start, scalar)) = chars.next() {
        let Some(writing) = blank_glyph(scalar) else {
            previous = Some(scalar);
            continue;
        };
        let mut end = start + scalar.len_utf8();
        let mut last = scalar;
        if writing != Writing::Music {
            while let Some(&(at, next)) = chars.peek() {
                if blank_glyph(next) != Some(writing) {
                    break;
                }
                end = at + next.len_utf8();
                last = next;
                chars.next();
            }
        }
        let after = chars.peek().map(|&(_, next)| next);
        let used = match writing {
            Writing::Music => after.is_some_and(|next| unicode.is_mark(next)),
            _ => {
                previous.is_some_and(|c| beside(writing, c))
                    || after.is_some_and(|c| beside(writing, c))
            }
        };
        if !used {
            let run = text.get(start..end).ok_or(Exhaustion::Internal)?;
            for (offset, blank) in run.char_indices() {
                let kind = MatchKind::Scalar {
                    scalar: blank,
                    classes: edition.classes(blank),
                };
                let at = start + offset;
                emit(Event::complete(at..at + blank.len_utf8(), kind))?;
            }
        }
        previous = Some(last);
    }
    Ok(())
}
