//! `nonstandard-separators@1`: line and paragraph separators, and the Ogham and ideographic
//! spaces outside the script they belong to; and `space-variants@1`, which replaces the spaces
//! that differ only in width, an ideographic space outside CJK text among them.

use bounded_unicode::{Script, ScriptSet};

use super::context::{CJK_PUNCTUATION, is_fullwidth_ascii, resolve_script_set};
use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

fn is_ogham_letter(edition: Edition, ogam: Option<Script>, scalar: char) -> bool {
    ogam.is_some_and(|ogam| {
        edition
            .unicode()
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.contains(ogam))
    })
}

fn is_cjk_context_scalar(edition: Edition, cjk_scripts: ScriptSet, scalar: char) -> bool {
    scalar == '\u{3007}'
        || CJK_PUNCTUATION.contains(scalar)
        || is_fullwidth_ascii(scalar)
        || edition
            .unicode()
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.intersects(cjk_scripts))
}

/// Each no-break or typographic width space (U+00A0, U+2000..=U+200A, U+202F, U+205F), and each
/// U+3000 that `nonstandard-separators@1` matches, such as one a Japanese input method typed
/// between Latin words, each replaced by U+0020.
pub(super) fn space_variants(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    scan(edition, text, Rule::SpaceVariants, emit)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    NonstandardSeparators,
    SpaceVariants,
}

/// Every U+2028 and U+2029, U+1680 without an Ogham letter on either side, and each U+3000 of a
/// run with no CJK letter, listed CJK punctuation, U+3007 or fullwidth ASCII form
/// (U+FF01..=U+FF5E) on either side.
pub(super) fn nonstandard_separators(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    scan(edition, text, Rule::NonstandardSeparators, emit)
}

/// The separators `rule` matches, in text order: the context of a U+3000 is the same for both.
fn scan(edition: Edition, text: &str, rule: Rule, emit: &mut Emit<'_>) -> Result<(), Exhaustion> {
    let separators = rule == Rule::NonstandardSeparators;
    let ogam = edition.unicode().script_from_name("Ogam");
    let cjk_scripts = resolve_script_set(edition, &["Hani", "Hira", "Kana", "Hang", "Bopo"]);
    let mut prev_ogam = false;
    let mut prev_cjk = false;
    let mut cjk_space_run: Option<bool> = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = chars.next() {
        let span = at..at + scalar.len_utf8();
        let kind = || MatchKind::Scalar {
            scalar,
            classes: edition.classes(scalar),
        };
        if scalar != '\u{3000}' {
            cjk_space_run = None;
        }
        match scalar {
            '\u{2028}' | '\u{2029}' => {
                prev_ogam = false;
                prev_cjk = false;
                if separators {
                    emit(Event::complete(span, kind()))?;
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
                if !has_ogam && separators {
                    emit(Event::complete(span, kind()))?;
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
                if !has_cjk && separators {
                    emit(Event::complete(span, MatchKind::IdeographicSpaceContext))?;
                } else if !has_cjk {
                    emit(Event::repair(span, kind(), " "))?;
                }
            }
            _ if edition.unicode().is_mark(scalar) => {}
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' if !separators => {
                prev_ogam = false;
                prev_cjk = false;
                emit(Event::repair(span, kind(), " "))?;
            }
            _ => {
                prev_ogam = is_ogham_letter(edition, ogam, scalar);
                prev_cjk = is_cjk_context_scalar(edition, cjk_scripts, scalar);
            }
        }
    }
    Ok(())
}
