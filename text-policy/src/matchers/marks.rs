//! `detached-marks@1` and `excessive-marks@1`: combining marks without a base, and long runs of
//! them.

use bounded_unicode::MajorCategory;

use super::context::is_registered_variation;
use super::{Emit, Event};
use crate::{Class, Edition, Exhaustion, MatchKind, range_value};

const MAX_CONSECUTIVE_NFD_MARKS: usize = 6;

fn visit_nfd_leaves(
    edition: Edition,
    scalar: char,
    depth: u8,
    visit: &mut impl FnMut(char) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    if depth > 32 {
        return Err(Exhaustion::Internal);
    }
    let values = edition
        .unicode()
        .decomposition_values(scalar)
        .map_err(|_| Exhaustion::Internal)?;
    if let Some(values) = values {
        for &value in values {
            let sub = char::from_u32(value).ok_or(Exhaustion::Internal)?;
            visit_nfd_leaves(edition, sub, depth + 1, visit)?;
        }
        Ok(())
    } else {
        visit(scalar)
    }
}

/// Seven or more consecutive combining marks after canonical decomposition, spanning the scalars
/// that hold them.
pub(super) fn excessive_marks(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut mark_count = 0usize;
    let mut run_start: Option<usize> = None;
    for (at, scalar) in text.char_indices() {
        visit_nfd_leaves(edition, scalar, 0, &mut |leaf| {
            if edition.unicode().is_mark(leaf) {
                run_start.get_or_insert(at);
                mark_count += 1;
            } else {
                if mark_count > MAX_CONSECUTIVE_NFD_MARKS {
                    let start = run_start.ok_or(Exhaustion::Internal)?;
                    emit(Event::complete(start..at, MatchKind::ExcessiveMarks))?;
                }
                mark_count = 0;
                run_start = None;
            }
            Ok(())
        })?;
    }
    if mark_count > MAX_CONSECUTIVE_NFD_MARKS
        && let Some(start) = run_start
    {
        emit(Event::complete(
            start..text.len(),
            MatchKind::ExcessiveMarks,
        ))?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum MarkAttachState {
    Detached,
    Attached,
    KeycapBase { is_digit: bool },
    KeycapAfterVs { allow_enclosing: bool },
    EmojiVariationBase,
}

/// Whether `scalar` is a variation selector registered for `prev_scalar` as a base that is not
/// itself a mark or a grapheme extender.
fn is_non_mark_variation_pair(edition: Edition, prev_scalar: Option<char>, scalar: char) -> bool {
    prev_scalar.is_some_and(|base| {
        !edition.unicode().is_mark(base)
            && !edition.unicode().is_grapheme_extender(base)
            && is_registered_variation(edition, base, scalar)
    })
}

/// Each run of combining marks and grapheme extenders from the first one with no base to attach
/// to, up to the next scalar that is neither. Format characters that extend a grapheme cluster,
/// U+200C ZERO WIDTH NON-JOINER, U+200D ZERO WIDTH JOINER and the tag characters, are not
/// marks: `invisibles@1`, `paste-debris@1` and `tag-payloads@1` judge them, so this rule passes
/// over them as if they were absent. An emoji modifier (`Emoji_Modifier`, the skin-tone swatches
/// U+1F3FB to U+1F3FF) with no base is no detached mark either: it shows as a swatch of its own
/// (UTS #51, section 2.4), so it stands as a base, as an emoji does. Directly after white space
/// it stays detached: there it extends the space's grapheme cluster, which the line-end and
/// outer whitespace repairs would trim from under it.
pub(super) fn detached_marks(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut state = MarkAttachState::Detached;
    let mut prev_scalar: Option<char> = None;
    let mut bad_start: Option<usize> = None;
    for (at, scalar) in text.char_indices() {
        let extender = edition.unicode().is_grapheme_extender(scalar);
        // U+200D extends a cluster too, and `invisibles@1` judges it, as in Bengali RA, ZWJ,
        // VIRAMA, where the virama belongs to the letter before the joiner.
        if scalar == '\u{200D}' || (extender && edition.classes(scalar).contains(Class::Format)) {
            continue;
        }
        // A modifier after a base it can attach to is part of that base's cluster; alone it is
        // a symbol, which marks can follow as they follow an emoji.
        let swatch = range_value(edition.tables().emoji_modifiers, scalar)
            && matches!(state, MarkAttachState::Detached)
            && !prev_scalar.is_some_and(|c| edition.classes(c).contains(Class::WhiteSpace));
        if (extender || edition.unicode().is_mark(scalar)) && !swatch {
            let mut is_detached = false;
            match state {
                MarkAttachState::Attached => {}
                MarkAttachState::KeycapBase { is_digit } => match scalar {
                    '\u{20E3}' => {
                        state = MarkAttachState::Detached;
                    }
                    '\u{FE0F}' => {
                        state = MarkAttachState::KeycapAfterVs {
                            allow_enclosing: true,
                        };
                    }
                    '\u{FE0E}' => {
                        state = MarkAttachState::KeycapAfterVs {
                            allow_enclosing: false,
                        };
                    }
                    _ if is_digit => {
                        state = MarkAttachState::Attached;
                    }
                    _ if bad_start.is_none()
                        && is_non_mark_variation_pair(edition, prev_scalar, scalar) =>
                    {
                        state = MarkAttachState::Detached;
                    }
                    _ => {
                        is_detached = true;
                        state = MarkAttachState::Detached;
                    }
                },
                MarkAttachState::KeycapAfterVs { allow_enclosing } => {
                    if allow_enclosing && scalar == '\u{20E3}' {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                        state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::EmojiVariationBase => {
                    if matches!(scalar, '\u{FE0E}' | '\u{FE0F}')
                        || (bad_start.is_none()
                            && is_non_mark_variation_pair(edition, prev_scalar, scalar))
                    {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                        state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::Detached => {
                    if bad_start.is_none()
                        && is_non_mark_variation_pair(edition, prev_scalar, scalar)
                    {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                    }
                }
            }
            if is_detached {
                bad_start.get_or_insert(at);
            }
            prev_scalar = Some(scalar);
            continue;
        }

        if let Some(start) = bad_start.take() {
            emit(Event::complete(start..at, MatchKind::InvalidMarkSequence))?;
        }

        state = match scalar {
            '0'..='9' => MarkAttachState::KeycapBase { is_digit: true },
            '#' | '*' => MarkAttachState::KeycapBase { is_digit: false },
            '\u{203C}' | '\u{2049}' | '\u{3030}' | '\u{303D}' => {
                MarkAttachState::EmojiVariationBase
            }
            _ => {
                let classes = edition.classes(scalar);
                let cat = edition.unicode().major_category(scalar);
                if cat == MajorCategory::Punctuation
                    && edition.unicode().has_emoji_data()
                    && edition.unicode().text_presentation_base(scalar)
                {
                    MarkAttachState::EmojiVariationBase
                } else if !classes.contains(Class::WhiteSpace)
                    && !classes.contains(Class::DefaultIgnorable)
                    && matches!(
                        cat,
                        MajorCategory::Letter | MajorCategory::Number | MajorCategory::Symbol
                    )
                {
                    MarkAttachState::Attached
                } else {
                    MarkAttachState::Detached
                }
            }
        };
        prev_scalar = Some(scalar);
    }

    if let Some(start) = bad_start {
        emit(Event::complete(
            start..text.len(),
            MatchKind::InvalidMarkSequence,
        ))?;
    }
    Ok(())
}
