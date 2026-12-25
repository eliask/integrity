//! `mixed-script-words@1`: words whose letters no single script, or allowed combination of
//! scripts, covers.

use bounded_unicode::{JoiningType, MajorCategory, ScriptSet};

use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

/// Greek letters that look like no Latin letter, which technical text writes inside Latin words,
/// as in `5μs`, `Δt` or `λmax`. Each one's Unicode Security Mechanisms (UTS #39, 18.0.0)
/// confusable skeleton equals the skeleton of no ASCII letter or digit and of no Latin letter
/// that UTS #39 identifier status allows. GREEK SMALL LETTER KAPPA, TAU, CHI, OMEGA and FINAL
/// SIGMA also meet that test, but resemble k, t, x, w and c in common fonts, so they stay out.
/// Each counts as Latin as well
/// as Greek, so a Latin word may hold one; a letter with a Latin lookalike, such as the omicron
/// of `gοogle`, still makes a mixed-script word.
pub(crate) const GREEK_WITHOUT_LATIN_LOOKALIKE: &[char] = &[
    '\u{0393}', // Γ GREEK CAPITAL LETTER GAMMA
    '\u{0394}', // Δ GREEK CAPITAL LETTER DELTA
    '\u{0398}', // Θ GREEK CAPITAL LETTER THETA
    '\u{039B}', // Λ GREEK CAPITAL LETTER LAMDA
    '\u{039E}', // Ξ GREEK CAPITAL LETTER XI
    '\u{03A0}', // Π GREEK CAPITAL LETTER PI
    '\u{03A3}', // Σ GREEK CAPITAL LETTER SIGMA
    '\u{03A6}', // Φ GREEK CAPITAL LETTER PHI
    '\u{03A8}', // Ψ GREEK CAPITAL LETTER PSI
    '\u{03A9}', // Ω GREEK CAPITAL LETTER OMEGA
    '\u{03B4}', // δ GREEK SMALL LETTER DELTA
    '\u{03B6}', // ζ GREEK SMALL LETTER ZETA
    '\u{03B8}', // θ GREEK SMALL LETTER THETA
    '\u{03BB}', // λ GREEK SMALL LETTER LAMDA
    '\u{03BC}', // μ GREEK SMALL LETTER MU
    '\u{03BE}', // ξ GREEK SMALL LETTER XI
    '\u{03C0}', // π GREEK SMALL LETTER PI
    '\u{03C6}', // φ GREEK SMALL LETTER PHI
    '\u{03C8}', // ψ GREEK SMALL LETTER PSI
];

/// The scripts a letter counts for in a word: its own, with Latin added for a Greek letter that
/// looks like no Latin letter.
fn word_scripts(edition: Edition, latin: ScriptSet, scalar: char) -> Option<ScriptSet> {
    let scripts = edition.unicode().letter_scripts(scalar)?;
    Some(if GREEK_WITHOUT_LATIN_LOOKALIKE.contains(&scalar) {
        scripts.union(latin)
    } else {
        scripts
    })
}

/// Transparent format characters that do not end a word for `mixed-script-words@1` or the
/// review's word scan: soft hyphen, word joiner and the three direction marks. These are the
/// non-mark format characters governed by `soft-hyphens@1`, `word-joiners@1` and
/// `direction-marks@1` (which `prose@1` permits); combining marks stay in words via `is_mark`,
/// U+200B ends words, and U+200C/U+200D are governed by `invisibles@1`.
pub(crate) const fn is_word_transparent(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{00AD}' | '\u{2060}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    )
}

/// Whether `scalar` stays inside a word that has begun: a number, an underscore, or a
/// transparent format character (soft hyphen, word joiner or direction mark), as in `a1`,
/// `v_x` or `p\u{00AD}\u{0430}\u{00AD}ypal`. A letter after it is judged with the letters before
/// it, so `a1` followed by a Cyrillic letter is one mixed-script word.
pub(crate) fn joins_word(edition: Edition, scalar: char) -> bool {
    matches!(scalar, '_' | '\u{FF3F}')
        || is_word_transparent(scalar)
        || edition.unicode().major_category(scalar) == MajorCategory::Number
}

/// Whether a word can end between two adjacent letters with these scripts: the scripts differ,
/// one is written without spaces between words, and the Highly Restrictive combinations do not
/// cover both. Those combinations judge mixes among their own scripts, such as Hangul and
/// Katakana, within one word as before.
fn script_change_ends_word(
    previous: ScriptSet,
    next: ScriptSet,
    unspaced: ScriptSet,
    restrictive: ScriptSet,
) -> bool {
    !previous.intersects(next)
        && (previous.intersects(unspaced) || next.intersects(unspaced))
        && !(previous.is_subset_of(restrictive) && next.is_subset_of(restrictive))
}

/// The first letter after the run of letters from scripts written without spaces that starts
/// `rest`, past marks, letters without a script of their own, and scalars `joins_word` keeps
/// inside a word (numbers, underscores and transparent format characters): its offset in `rest`
/// and its scripts. `None` if another non-letter or the end of the text comes first.
fn letter_after_unspaced_run(
    edition: Edition,
    rest: &str,
    unspaced: ScriptSet,
) -> Option<(usize, ScriptSet)> {
    for (offset, scalar) in rest.char_indices() {
        match edition.unicode().letter_scripts(scalar) {
            None if edition.unicode().is_mark(scalar) || joins_word(edition, scalar) => {}
            None => return None,
            Some(scripts) if scripts.is_empty() || scripts.intersects(unspaced) => {}
            Some(scripts) => return Some((offset, scripts)),
        }
    }
    None
}

pub(super) fn mixed_script_words(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let tables = edition.tables();
    let word_script_groups = tables.word_script_groups;
    let all_word_script_groups = (1u32 << word_script_groups.len()) - 1;
    let restrictive = word_script_groups
        .iter()
        .fold(ScriptSet::EMPTY, |all, &group| all.union(group));
    // Scripts written without spaces between words: most of their letters have `Line_Break` SA,
    // ID or CJ.
    let unspaced = tables.unspaced_scripts;
    // Cursive scripts, in which U+200C ZERO WIDTH NON-JOINER keeps letters apart in ordinary
    // spelling: at least one of their letters has `Joining_Type` Dual, Left or Right.
    let cursive = tables.joining_scripts;
    let latin = super::context::resolve_script_set(edition, &["Latn"]);
    let mut possible_scripts: Option<ScriptSet> = None;
    let mut possible_groups = all_word_script_groups;
    let mut failed = false;
    let mut start = None;
    // Where the latest letter or mark of the word ends: a word ends there, not after numbers or
    // underscores that follow it.
    let mut last_end = 0;
    // Scripts of the latest letter in this run of letters that has a script of its own and does
    // not cause joining.
    let mut latest: Option<ScriptSet> = None;
    // The letter that ends a run of letters from scripts written without spaces inserted into
    // a word of another script.
    let mut insertion_end: Option<usize> = None;
    macro_rules! end_word {
        () => {
            if let Some(start) = start.take()
                && failed
            {
                emit(Event::complete(start..last_end, MatchKind::MixedScriptWord))?;
            }
            possible_scripts = None;
            possible_groups = all_word_script_groups;
            failed = false;
        };
    }
    for (at, scalar) in text.char_indices() {
        let scripts = word_scripts(edition, latin, scalar);
        if scripts.is_none() && !edition.unicode().is_mark(scalar) {
            if start.is_some() && joins_word(edition, scalar) {
                continue;
            }
            end_word!();
            latest = None;
            insertion_end = None;
            continue;
        }
        let concrete = scripts.filter(|scripts| !scripts.is_empty());
        let joins =
            scripts.is_some() && edition.unicode().joining_type(scalar) == JoiningType::JoinCausing;
        if joins {
            // Tatweel after a cursive letter ends a prefix such as Arabic LAM, which can come
            // before a word in any script. Elsewhere it stays inside the word.
            if latest.is_some_and(|previous| previous.intersects(cursive)) {
                end_word!();
                continue;
            }
        } else if let (Some(next), Some(previous)) = (concrete, latest) {
            let inserted = insertion_end.is_some_and(|end| at <= end);
            if !inserted && script_change_ends_word(previous, next, unspaced, restrictive) {
                // Letters from scripts written without spaces between letters of one other
                // script are inserted into its word, such as a Myanmar letter in a Latin word.
                let enclosed = if !previous.intersects(unspaced) && next.intersects(unspaced) {
                    let rest = text.get(at..).ok_or(Exhaustion::Internal)?;
                    match letter_after_unspaced_run(edition, rest, unspaced) {
                        Some((offset, after)) if after.intersects(previous) => {
                            insertion_end = Some(at + offset);
                            true
                        }
                        _ => false,
                    }
                } else {
                    false
                };
                if !enclosed {
                    end_word!();
                }
            }
            if insertion_end.is_some_and(|end| at >= end) {
                insertion_end = None;
            }
        }
        start.get_or_insert(at);
        last_end = at + scalar.len_utf8();
        if let Some(next) = concrete
            && !joins
        {
            latest = Some(next);
        }
        if let Some(scripts) = scripts
            && !scripts.is_empty()
            && !failed
        {
            // Marks and letters with only Common or Inherited leave the set untouched.
            let next_scripts = match possible_scripts {
                Some(remaining) => remaining.intersection(scripts),
                None => scripts,
            };
            possible_scripts = Some(next_scripts);
            let mut matching_groups = 0u32;
            for (i, &group) in word_script_groups.iter().enumerate() {
                if scripts.intersects(group) {
                    matching_groups |= 1 << i;
                }
            }
            possible_groups &= matching_groups;
            if next_scripts.is_empty() && possible_groups == 0 {
                failed = true;
            }
        }
    }
    if let Some(start) = start
        && failed
    {
        emit(Event::complete(start..last_end, MatchKind::MixedScriptWord))?;
    }
    Ok(())
}
