use std::ops::Range;

use crate::Edition;

use crate::accounting::{MatchBreak, MatchControl};
use crate::{Exhaustion, FindingKind, RuleId, checks, emoji};

pub(super) fn run_rule(
    edition: Edition,
    text: &str,
    rule: RuleId,
    mut emit: impl FnMut(Option<Range<usize>>, FindingKind) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    match rule {
        RuleId::TAG_PAYLOADS_V1 => tags(edition, text, |span, kind| emit(Some(span), kind)),
        RuleId::EMOJI_V1 => {
            if !edition.has_emoji_data() {
                return Err(Exhaustion::Internal);
            }
            let res = emoji::matches(edition, text, |_, matched| -> Result<(), MatchBreak> {
                match emit(Some(matched), FindingKind::Emoji)? {
                    MatchControl::Continue => Ok(()),
                    MatchControl::Decided(()) => Err(MatchBreak::Decided),
                }
            });
            match res {
                Ok(()) => Ok(MatchControl::Continue),
                Err(MatchBreak::Decided) => Ok(MatchControl::Decided(())),
                Err(MatchBreak::Exhausted(ex)) => Err(ex),
            }
        }
        RuleId::INVISIBLES_V1 => {
            if !edition.has_emoji_data() {
                return Err(Exhaustion::Internal);
            }
            checks::invisible(
                edition,
                text,
                |span, kind| emit(Some(span), kind),
                |_, _| Ok(()),
            )
        }
        RuleId::PASTE_DEBRIS_V1 => paste_scalars(edition, rule, text, |span, scalar, _| {
            let kind = FindingKind::Scalar {
                scalar,
                classes: edition.classes(scalar),
            };
            emit(Some(span), kind)
        }),
        RuleId::NONSTANDARD_SEPARATORS_V1 => {
            checks::nonstandard_separators(edition, text, |span, kind| emit(Some(span), kind))
        }
        RuleId::DETACHED_MARKS_V1 => checks::detached_marks(edition, text, |span| {
            emit(span, FindingKind::InvalidMarkSequence)
        }),
        RuleId::EXCESSIVE_MARKS_V1 => checks::excessive_marks(edition, text, |span| {
            emit(span, FindingKind::ExcessiveMarks)
        }),
        RuleId::MIXED_SCRIPT_WORDS_V1 => checks::mixed_script_words(edition, text, |span| {
            emit(span, FindingKind::MixedScriptWord)
        }),
        _ => Err(Exhaustion::Internal),
    }
}

pub(super) fn paste_scalars(
    edition: Edition,
    rule: RuleId,
    text: &str,
    mut emit: impl FnMut(Range<usize>, char, &'static str) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut prev = None;
    let mut non_joiners = checks::NonJoinerScan::new();
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = chars.next() {
        let previous = prev;
        if !checks::is_unconditional_paste_debris(scalar) {
            prev = Some(scalar);
        }
        let non_joiner = if rule == RuleId::PASTE_DEBRIS_V1 && scalar == '\u{200C}' {
            Some(non_joiners.classify(edition, text, at + scalar.len_utf8())?)
        } else {
            None
        };
        if rule == RuleId::PASTE_DEBRIS_V1 {
            non_joiners.advance(edition, scalar);
        }
        let replacement = match (rule, scalar) {
            (RuleId::PASTE_DEBRIS_V1, '\u{00AD}' | '\u{2060}' | '\u{FEFF}') => "",
            (RuleId::PASTE_DEBRIS_V1, '\u{200B}') => {
                if checks::se_asian_zwsp_context(edition, previous, chars.as_str()) {
                    continue;
                }
                ""
            }
            (RuleId::PASTE_DEBRIS_V1, '\u{200C}') => {
                if non_joiner != Some(checks::NonJoinerContext::Debris) {
                    continue;
                }
                ""
            }
            (
                RuleId::SPACE_VARIANTS_V1,
                '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}',
            ) => " ",
            (RuleId::HYPHEN_VARIANTS_V1, '\u{2010}' | '\u{2011}') => "-",
            _ => continue,
        };
        if matches!(
            emit(at..at + scalar.len_utf8(), scalar, replacement)?,
            MatchControl::Decided(())
        ) {
            return Ok(MatchControl::Decided(()));
        }
    }
    Ok(MatchControl::Continue)
}

fn payload(c: char) -> Option<u8> {
    u32::from(c)
        .checked_sub(0xE0000)
        .and_then(|cp| u8::try_from(cp).ok())
        .filter(|b| (0x20..=0x7E).contains(b))
}

fn tags(
    edition: Edition,
    text: &str,
    mut emit: impl FnMut(Range<usize>, FindingKind) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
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
        if !flag
            && !legacy
            && matches!(
                emit(at..end, FindingKind::TagPayload)?,
                MatchControl::Decided(())
            )
        {
            return Ok(MatchControl::Decided(()));
        }
        previous = Some((at, c));
    }
    Ok(MatchControl::Continue)
}
