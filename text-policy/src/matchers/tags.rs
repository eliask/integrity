//! `tag-payloads@1`: runs of tag letters outside a valid flag tag sequence or a language tag.

use super::{Emit, Event};
use crate::accounting::MatchBreak;
use crate::{Edition, Exhaustion, FindingKind};

fn payload(c: char) -> Option<u8> {
    u32::from(c)
        .checked_sub(0xE0000)
        .and_then(|cp| u8::try_from(cp).ok())
        .filter(|b| (0x20..=0x7E).contains(b))
}

/// Each run of tag payload scalars, unless a black flag starts it as a valid flag ID ended by
/// U+E007F CANCEL TAG, or U+E0001 LANGUAGE TAG starts it as a valid language tag.
pub(super) fn tags(edition: Edition, text: &str, emit: &mut Emit<'_>) -> Result<(), MatchBreak> {
    let mut previous = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        let Some(mut byte) = payload(c) else {
            previous = Some((at, c));
            continue;
        };
        let mut ascii = [0; 30];
        let mut len = 0;
        let mut language_valid = true;
        let mut primary = true;
        let mut part_len = 0;
        loop {
            if let Some(slot) = ascii.get_mut(len) {
                *slot = byte;
            }
            len += 1;
            if byte == b'-' {
                language_valid &= (1..=8).contains(&part_len);
                part_len = 0;
                primary = false;
            } else {
                language_valid &= if primary {
                    byte.is_ascii_alphabetic()
                } else {
                    byte.is_ascii_alphanumeric()
                };
                part_len += 1;
            }
            // UTF-8 byte order lets us recognize another payload scalar
            // without advancing past the run's boundary.
            let lookahead = chars.as_str().as_bytes().get(..4);
            if !lookahead.is_some_and(|bytes| {
                ("\u{E0020}".as_bytes()..="\u{E007E}".as_bytes()).contains(&bytes)
            }) {
                break;
            }
            byte = chars
                .next()
                .and_then(|(_, c)| payload(c))
                .ok_or(Exhaustion::Internal)?;
        }
        let rest = chars.as_str();
        let end = text.len() - rest.len();
        let legacy = matches!(previous, Some((_, '\u{E0001}')))
            && language_valid
            && (1..=8).contains(&part_len);
        let flag = matches!(previous, Some((_, '🏴')))
            && rest.starts_with("\u{E007F}")
            && ascii
                .get(..len)
                .and_then(|id| std::str::from_utf8(id).ok())
                .is_some_and(|id| edition.is_flag_id(id));
        if !flag && !legacy {
            emit(Event::complete(at..end, FindingKind::TagPayload))?;
        }
        previous = Some((at, c));
    }
    Ok(())
}
