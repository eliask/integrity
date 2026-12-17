use std::ops::Range;

use crate::accounting::{MatchBreak, MatchControl};
use crate::matchers::context::resolve_script_set;
use crate::{Class, Edition, Exhaustion, FindingKind};
use bounded_unicode::{MajorCategory, Script, ScriptSet, VariationSequenceKind};

const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";

fn is_ogham_letter(edition: Edition, ogam: Option<Script>, scalar: char) -> bool {
    ogam.is_some_and(|ogam| {
        edition
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.contains(ogam))
    })
}

fn is_cjk_context_scalar(edition: Edition, cjk_scripts: ScriptSet, scalar: char) -> bool {
    scalar == '\u{3007}'
        || CJK_PUNCTUATION.contains(scalar)
        || edition
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.intersects(cjk_scripts))
}

pub(super) fn nonstandard_separators(
    edition: Edition,
    text: &str,
    mut emit: impl FnMut(Range<usize>, FindingKind) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let ogam = edition.script_from_name("Ogam");
    let cjk_scripts = resolve_script_set(edition, &["Hani", "Hira", "Kana", "Hang", "Bopo"]);
    let mut prev_ogam = false;
    let mut prev_cjk = false;
    let mut cjk_space_run: Option<bool> = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = chars.next() {
        let end = at + scalar.len_utf8();
        if scalar != '\u{3000}' {
            cjk_space_run = None;
        }
        match scalar {
            '\u{2028}' | '\u{2029}' => {
                prev_ogam = false;
                prev_cjk = false;
                let classes = edition.classes(scalar);
                if matches!(
                    emit(at..end, FindingKind::Scalar { scalar, classes })?,
                    MatchControl::Decided(())
                ) {
                    return Ok(MatchControl::Decided(()));
                }
            }
            '\u{1680}' => {
                let has_ogam = prev_ogam
                    || chars
                        .as_str()
                        .chars()
                        .next()
                        .is_some_and(|next| is_ogham_letter(edition, ogam, next));
                prev_ogam = false;
                prev_cjk = false;
                if !has_ogam {
                    let classes = edition.classes(scalar);
                    if matches!(
                        emit(at..end, FindingKind::Scalar { scalar, classes })?,
                        MatchControl::Decided(())
                    ) {
                        return Ok(MatchControl::Decided(()));
                    }
                }
            }
            '\u{3000}' => {
                let has_cjk = if let Some(valid) = cjk_space_run {
                    valid
                } else if prev_cjk {
                    true
                } else {
                    chars
                        .as_str()
                        .chars()
                        .find(|&next| next != '\u{3000}')
                        .is_some_and(|next| is_cjk_context_scalar(edition, cjk_scripts, next))
                };
                prev_ogam = false;
                prev_cjk = false;
                cjk_space_run = Some(has_cjk);
                if !has_cjk
                    && matches!(
                        emit(at..end, FindingKind::IdeographicSpaceContext)?,
                        MatchControl::Decided(())
                    )
                {
                    return Ok(MatchControl::Decided(()));
                }
            }
            _ if edition.is_mark(scalar) => {}
            _ => {
                prev_ogam = is_ogham_letter(edition, ogam, scalar);
                prev_cjk = is_cjk_context_scalar(edition, cjk_scripts, scalar);
            }
        }
    }
    Ok(MatchControl::Continue)
}

const MAX_CONSECUTIVE_NFD_MARKS: usize = 6;

fn visit_nfd_leaves(
    edition: Edition,
    scalar: char,
    depth: u8,
    visit: &mut impl FnMut(char) -> Result<(), MatchBreak>,
) -> Result<(), MatchBreak> {
    if depth > 32 {
        return Err(MatchBreak::Exhausted(Exhaustion::Internal));
    }
    let values = edition
        .decomposition_values(scalar)
        .map_err(|_| MatchBreak::Exhausted(Exhaustion::Internal))?;
    if let Some(values) = values {
        for &value in values {
            let sub = char::from_u32(value).ok_or(MatchBreak::Exhausted(Exhaustion::Internal))?;
            visit_nfd_leaves(edition, sub, depth + 1, visit)?;
        }
        Ok(())
    } else {
        visit(scalar)
    }
}

pub(super) fn excessive_marks(
    edition: Edition,
    text: &str,
    mut emit: impl FnMut(Option<Range<usize>>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut mark_count = 0usize;
    let mut run_start: Option<usize> = None;
    let mut failed = false;
    for (at, scalar) in text.char_indices() {
        let res = visit_nfd_leaves(edition, scalar, 0, &mut |leaf| {
            if edition.is_mark(leaf) {
                run_start.get_or_insert(at);
                mark_count += 1;
                if mark_count > MAX_CONSECUTIVE_NFD_MARKS && !failed {
                    failed = true;
                    if matches!(emit(None)?, MatchControl::Decided(())) {
                        return Err(MatchBreak::Decided);
                    }
                }
            } else {
                if failed {
                    let start = run_start
                        .take()
                        .ok_or(MatchBreak::Exhausted(Exhaustion::Internal))?;
                    if matches!(emit(Some(start..at))?, MatchControl::Decided(())) {
                        return Err(MatchBreak::Decided);
                    }
                }
                mark_count = 0;
                run_start = None;
                failed = false;
            }
            Ok(())
        });
        match res {
            Ok(()) => {}
            Err(MatchBreak::Decided) => return Ok(MatchControl::Decided(())),
            Err(MatchBreak::Exhausted(ex)) => return Err(ex),
        }
    }
    if failed
        && let Some(start) = run_start.take()
        && matches!(emit(Some(start..text.len()))?, MatchControl::Decided(()))
    {
        return Ok(MatchControl::Decided(()));
    }
    Ok(MatchControl::Continue)
}

#[derive(Clone, Copy)]
enum MarkAttachState {
    Detached,
    Attached,
    KeycapBase { is_digit: bool },
    KeycapAfterVs { allow_enclosing: bool },
    EmojiVariationBase,
}

fn is_non_mark_variation_pair(edition: Edition, prev_scalar: Option<char>, scalar: char) -> bool {
    let Some(base) = prev_scalar else {
        return false;
    };
    if edition.is_mark(base) || edition.is_grapheme_extender(base) {
        return false;
    }
    matches!(
        edition.registered_variation_sequence(base, scalar),
        Some(VariationSequenceKind::Standardized | VariationSequenceKind::Ideographic)
    )
}

pub(super) fn detached_marks(
    edition: Edition,
    text: &str,
    mut emit: impl FnMut(Option<Range<usize>>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut state = MarkAttachState::Detached;
    let mut prev_scalar: Option<char> = None;
    let mut bad_start: Option<usize> = None;
    let mut failed = false;
    for (at, scalar) in text.char_indices() {
        if edition.is_mark(scalar) || edition.is_grapheme_extender(scalar) {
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
                    _ if !failed && is_non_mark_variation_pair(edition, prev_scalar, scalar) => {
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
                        || (!failed && is_non_mark_variation_pair(edition, prev_scalar, scalar))
                    {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                        state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::Detached => {
                    if !failed && is_non_mark_variation_pair(edition, prev_scalar, scalar) {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                    }
                }
            }
            if is_detached {
                bad_start.get_or_insert(at);
                if !failed {
                    failed = true;
                    if matches!(emit(None)?, MatchControl::Decided(())) {
                        return Ok(MatchControl::Decided(()));
                    }
                }
            }
            prev_scalar = Some(scalar);
            continue;
        }

        if failed {
            let start = bad_start.take().ok_or(Exhaustion::Internal)?;
            if matches!(emit(Some(start..at))?, MatchControl::Decided(())) {
                return Ok(MatchControl::Decided(()));
            }
            failed = false;
        }

        state = match scalar {
            '0'..='9' => MarkAttachState::KeycapBase { is_digit: true },
            '#' | '*' => MarkAttachState::KeycapBase { is_digit: false },
            '\u{203C}' | '\u{2049}' | '\u{3030}' | '\u{303D}' => {
                MarkAttachState::EmojiVariationBase
            }
            _ => {
                let classes = edition.classes(scalar);
                let cat = edition.major_category(scalar);
                if cat == MajorCategory::Punctuation
                    && edition.has_emoji_data()
                    && edition.text_presentation_base(scalar)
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

    if failed
        && let Some(start) = bad_start.take()
        && matches!(emit(Some(start..text.len()))?, MatchControl::Decided(()))
    {
        return Ok(MatchControl::Decided(()));
    }
    Ok(MatchControl::Continue)
}
