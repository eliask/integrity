//! `tag-payloads@1`: runs of tag letters outside an RGI flag tag sequence.

use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

fn payload(c: char) -> Option<u8> {
    u32::from(c)
        .checked_sub(0xE0000)
        .and_then(|cp| u8::try_from(cp).ok())
        .filter(|b| (0x20..=0x7E).contains(b))
}

/// Each run of tag payload scalars, unless a black flag starts it as an RGI flag tag sequence
/// ended by U+E007F CANCEL TAG.
pub(super) fn tags(edition: Edition, text: &str, emit: &mut Emit<'_>) -> Result<(), Exhaustion> {
    let mut previous = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        let Some(mut byte) = payload(c) else {
            previous = Some(c);
            continue;
        };
        let mut ascii = [0; 30];
        let mut len = 0;
        loop {
            if let Some(slot) = ascii.get_mut(len) {
                *slot = byte;
            }
            len += 1;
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
        let flag = previous == Some('🏴')
            && rest.starts_with("\u{E007F}")
            && ascii
                .get(..len)
                .and_then(|id| std::str::from_utf8(id).ok())
                .is_some_and(|id| edition.unicode().is_rgi_flag_id(id));
        if !flag {
            emit(Event::complete(at..end, MatchKind::TagPayload))?;
        }
        previous = Some(c);
    }
    Ok(())
}
