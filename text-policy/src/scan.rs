use std::ops::Range;

use crate::Edition;

use crate::accounting::{Accounting, AccountingMatchMeter, MatchBreak, MatchControl};
use crate::{Class, Exhaustion, FindingKind, RuleId, checks, emoji};

pub(crate) fn run_non_nfc(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
    mut emit: impl FnMut(Range<usize>, &mut Accounting<'_>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut match_acct = AccountingMatchMeter(acct);
    let res = edition.normalization_changes(text, true, &mut match_acct, |change, match_acct| {
        let span = change.start()..change.start() + change.source().len();
        match emit(span, match_acct.0)? {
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
        RuleId::BIDI_CONTROLS_V1
        | RuleId::CONTROLS_V1
        | RuleId::CONTROLS_EXCEPT_TAB_LF_V1
        | RuleId::CONTROLS_EXCEPT_LF_V1
        | RuleId::STYLED_ALPHANUMERICS_V1
        | RuleId::PRIVATE_USE_V1
        | RuleId::UNASSIGNED_V1 => {
            checks::scalar_rule(edition, text, rule, |span, kind| emit(Some(span), kind))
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
        // NFC normalization allocates scratch and must run through `run_non_nfc` with `Accounting`.
        RuleId::NON_NFC_V1 => Err(Exhaustion::Internal),
        RuleId::CR_V1 => line_breaks(text, |span, kind| {
            if matches!(kind, FindingKind::HardBreak { .. }) {
                Ok(MatchControl::Continue)
            } else {
                emit(Some(span), kind)
            }
        }),
        RuleId::LINE_BREAKS_V1 => line_breaks(text, |span, kind| emit(Some(span), kind)),
        RuleId::PASTE_DEBRIS_V1 | RuleId::SPACE_VARIANTS_V1 | RuleId::HYPHEN_VARIANTS_V1 => {
            paste_scalars(edition, rule, text, |span, scalar, _| {
                let kind = FindingKind::Scalar {
                    scalar,
                    classes: edition.classes(scalar),
                };
                emit(Some(span), kind)
            })
        }
        RuleId::NONSTANDARD_SEPARATORS_V1 => {
            checks::nonstandard_separators(edition, text, |span, kind| emit(Some(span), kind))
        }
        RuleId::LINE_END_WHITESPACE_V1 => line_end_whitespace(edition, text, |span| {
            emit(Some(span), FindingKind::LineEndWhitespace)
        }),
        RuleId::OUTER_WHITESPACE_V1 => outer_whitespace(edition, text, |span| {
            emit(span, FindingKind::OuterWhitespace)
        }),
        RuleId::REPEATED_SPACES_V1 => repeated_spaces(edition, text, |span| {
            emit(span, FindingKind::RepeatedSpaces)
        }),
        RuleId::DETACHED_MARKS_V1 => checks::detached_marks(edition, text, |span| {
            emit(span, FindingKind::InvalidMarkSequence)
        }),
        RuleId::EXCESSIVE_MARKS_V1 => checks::excessive_marks(edition, text, |span| {
            emit(span, FindingKind::ExcessiveMarks)
        }),
        RuleId::BLANK_V1 => checks::blank(edition, text, |span| {
            emit(Some(span), FindingKind::BlankField)
        }),
        RuleId::MIXED_SCRIPT_WORDS_V1 => checks::mixed_script_words(edition, text, |span| {
            emit(span, FindingKind::MixedScriptWord)
        }),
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

pub(super) const fn is_line_break(scalar: char) -> bool {
    matches!(scalar, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

pub(super) fn is_horizontal_whitespace(edition: Edition, scalar: char) -> bool {
    edition.classes(scalar).contains(Class::WhiteSpace) && !is_line_break(scalar)
}

pub(super) fn line_end_whitespace(
    edition: Edition,
    text: &str,
    mut emit: impl FnMut(Range<usize>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut run = None;
    for (at, scalar) in text.char_indices() {
        if is_horizontal_whitespace(edition, scalar) {
            run.get_or_insert(at);
        } else if let Some(start) = run.take()
            && is_line_break(scalar)
            && matches!(emit(start..at)?, MatchControl::Decided(()))
        {
            return Ok(MatchControl::Decided(()));
        }
    }
    if let Some(start) = run
        && matches!(emit(start..text.len())?, MatchControl::Decided(()))
    {
        return Ok(MatchControl::Decided(()));
    }
    Ok(MatchControl::Continue)
}

pub(super) fn outer_whitespace(
    edition: Edition,
    text: &str,
    mut emit: impl FnMut(Option<Range<usize>>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut run = None;
    for (at, scalar) in text.char_indices() {
        if edition.classes(scalar).contains(Class::WhiteSpace) {
            if at == 0 && matches!(emit(None)?, MatchControl::Decided(())) {
                return Ok(MatchControl::Decided(()));
            }
            run.get_or_insert(at);
        } else if run.take() == Some(0) && matches!(emit(Some(0..at))?, MatchControl::Decided(())) {
            return Ok(MatchControl::Decided(()));
        }
    }
    if let Some(start) = run
        && matches!(emit(Some(start..text.len()))?, MatchControl::Decided(()))
    {
        return Ok(MatchControl::Decided(()));
    }
    Ok(MatchControl::Continue)
}

fn repeated_spaces(
    edition: Edition,
    text: &str,
    mut emit: impl FnMut(Option<Range<usize>>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut run: Option<(usize, bool)> = None;
    for (at, scalar) in text.char_indices() {
        if is_horizontal_whitespace(edition, scalar) {
            if let Some((_, multiple)) = &mut run {
                if !*multiple {
                    if matches!(emit(None)?, MatchControl::Decided(())) {
                        return Ok(MatchControl::Decided(()));
                    }
                    *multiple = true;
                }
            } else {
                run = Some((at, false));
            }
        } else if let Some((start, true)) = run.take()
            && matches!(emit(Some(start..at))?, MatchControl::Decided(()))
        {
            return Ok(MatchControl::Decided(()));
        }
    }
    if let Some((start, true)) = run
        && matches!(emit(Some(start..text.len()))?, MatchControl::Decided(()))
    {
        return Ok(MatchControl::Decided(()));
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

pub(super) fn line_breaks(
    text: &str,
    mut visit: impl FnMut(Range<usize>, FindingKind) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        let (end, kind) = match c {
            '\r' => {
                if chars.as_str().starts_with('\n') {
                    chars.next();
                    (at + 2, FindingKind::CrLf)
                } else {
                    (at + 1, FindingKind::Cr)
                }
            }
            _ if is_line_break(c) => (at + c.len_utf8(), FindingKind::HardBreak { scalar: c }),
            _ => continue,
        };
        if matches!(visit(at..end, kind)?, MatchControl::Decided(())) {
            return Ok(MatchControl::Decided(()));
        }
    }
    Ok(MatchControl::Continue)
}
