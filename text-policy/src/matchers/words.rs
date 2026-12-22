//! `mixed-script-words@1`: words whose letters no single script, or allowed combination of
//! scripts, covers.

use bounded_unicode::{JoiningType, ScriptSet};

use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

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
/// `rest`, past marks and letters without a script of their own: its offset in `rest` and its
/// scripts. `None` if a non-letter or the end of the text comes first.
fn letter_after_unspaced_run(
    edition: Edition,
    rest: &str,
    unspaced: ScriptSet,
) -> Option<(usize, ScriptSet)> {
    for (offset, scalar) in rest.char_indices() {
        match edition.unicode().letter_scripts(scalar) {
            None if edition.unicode().is_mark(scalar) => {}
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
    let mut possible_scripts: Option<ScriptSet> = None;
    let mut possible_groups = all_word_script_groups;
    let mut failed = false;
    let mut start = None;
    // Scripts of the latest letter in this run of letters that has a script of its own and does
    // not cause joining.
    let mut latest: Option<ScriptSet> = None;
    // The letter that ends a run of letters from scripts written without spaces inserted into
    // a word of another script.
    let mut insertion_end: Option<usize> = None;
    macro_rules! end_word {
        ($at:expr) => {
            if let Some(start) = start.take()
                && failed
            {
                emit(Event::complete(start..$at, MatchKind::MixedScriptWord))?;
            }
            possible_scripts = None;
            possible_groups = all_word_script_groups;
            failed = false;
        };
    }
    for (at, scalar) in text.char_indices() {
        let scripts = edition.unicode().letter_scripts(scalar);
        if scripts.is_none() && !edition.unicode().is_mark(scalar) {
            end_word!(at);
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
                end_word!(at);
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
                    end_word!(at);
                }
            }
            if insertion_end.is_some_and(|end| at >= end) {
                insertion_end = None;
            }
        }
        start.get_or_insert(at);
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
        emit(Event::complete(
            start..text.len(),
            MatchKind::MixedScriptWord,
        ))?;
    }
    Ok(())
}
