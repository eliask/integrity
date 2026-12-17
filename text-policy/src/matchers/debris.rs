//! `paste-debris@1`: characters that copying leaves in text, which the repair deletes.

use super::context::{
    NonJoinerContext, NonJoinerScan, is_unconditional_paste_debris, is_word_break,
};
use super::{Emit, Event};
use crate::accounting::MatchBreak;
use crate::{Edition, FindingKind};

/// Every U+00AD, U+2060 and U+FEFF, U+200B outside a word break and U+200C beside a space,
/// punctuation or an end of the text.
pub(super) fn paste_debris(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), MatchBreak> {
    let mut prev = None;
    let mut non_joiners = NonJoinerScan::new();
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = chars.next() {
        let previous = prev;
        if !is_unconditional_paste_debris(scalar) {
            prev = Some(scalar);
        }
        let end = at + scalar.len_utf8();
        let non_joiner = if scalar == '\u{200C}' {
            Some(non_joiners.classify(edition, text, end)?)
        } else {
            None
        };
        non_joiners.advance(edition, scalar);
        let debris = match scalar {
            '\u{200B}' => !is_word_break(edition, previous, chars.as_str()),
            '\u{200C}' => non_joiner == Some(NonJoinerContext::Debris),
            _ => is_unconditional_paste_debris(scalar),
        };
        if debris {
            let classes = edition.classes(scalar);
            emit(Event::repair(
                at..end,
                FindingKind::Scalar { scalar, classes },
                "",
            ))?;
        }
    }
    Ok(())
}
