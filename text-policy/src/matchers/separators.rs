//! `nonstandard-separators@1`: line and paragraph separators, and the Ogham and ideographic
//! spaces outside the script they belong to.

use bounded_unicode::{Script, ScriptSet};

use super::context::{CJK_PUNCTUATION, resolve_script_set};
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
        || edition
            .unicode()
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.intersects(cjk_scripts))
}

/// Every U+2028 and U+2029, U+1680 without an Ogham letter on either side, and each U+3000 of a
/// run with no CJK letter, listed CJK punctuation or U+3007 on either side.
pub(super) fn nonstandard_separators(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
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
                emit(Event::complete(span, kind()))?;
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
                if !has_cjk {
                    emit(Event::complete(span, MatchKind::IdeographicSpaceContext))?;
                }
            }
            _ if edition.unicode().is_mark(scalar) => {}
            _ => {
                prev_ogam = is_ogham_letter(edition, ogam, scalar);
                prev_cjk = is_cjk_context_scalar(edition, cjk_scripts, scalar);
            }
        }
    }
    Ok(())
}
