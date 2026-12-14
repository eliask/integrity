use std::ops::Range;

use crate::{
    Class, Classes, Error, FindingKind, Rule, Work, emoji,
    generated_properties::{STYLED_COMPATIBILITY, WORD_SCRIPT_GROUPS},
    profile::Rules,
    range_value,
};
use bounded_unicode::{Edition, JoiningType, ScriptSet};

const fn resolve_word_script_groups_for(edition: Edition) -> [ScriptSet; WORD_SCRIPT_GROUPS.len()] {
    let mut out = [ScriptSet::EMPTY; WORD_SCRIPT_GROUPS.len()];
    let mut dst: &mut [ScriptSet] = &mut out;
    let mut src = WORD_SCRIPT_GROUPS;
    while let ([names, src_tail @ ..], [slot, dst_tail @ ..]) = (src, dst) {
        if let Some(set) = edition.script_set_from_names(names) {
            *slot = set;
        }
        src = src_tail;
        dst = dst_tail;
    }
    out
}

#[cfg(feature = "edition-u18")]
const fn resolve_word_script_groups() -> [ScriptSet; WORD_SCRIPT_GROUPS.len()] {
    assert!(WORD_SCRIPT_GROUPS.len() < u32::BITS as usize);
    let mut out = [ScriptSet::EMPTY; WORD_SCRIPT_GROUPS.len()];
    let mut dst: &mut [ScriptSet] = &mut out;
    let mut src = WORD_SCRIPT_GROUPS;
    while let ([names, src_tail @ ..], [slot, dst_tail @ ..]) = (src, dst) {
        let resolved = Edition::U18_0_2026.script_set_from_names(names);
        assert!(resolved.is_some());
        if let Some(set) = resolved {
            *slot = set;
        }
        src = src_tail;
        dst = dst_tail;
    }
    out
}

#[cfg(feature = "edition-u18")]
const RESOLVED_WORD_SCRIPT_GROUPS: [ScriptSet; WORD_SCRIPT_GROUPS.len()] =
    resolve_word_script_groups();
const ALL_WORD_SCRIPT_GROUPS: u32 = (1u32 << WORD_SCRIPT_GROUPS.len()) - 1;

pub(super) fn mixed_script_words(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Option<Range<usize>>, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    #[cfg(feature = "edition-u18")]
    let custom_groups;
    #[cfg(feature = "edition-u18")]
    let word_script_groups = if edition == Edition::U18_0_2026 {
        &RESOLVED_WORD_SCRIPT_GROUPS
    } else {
        custom_groups = resolve_word_script_groups_for(edition);
        &custom_groups
    };
    #[cfg(not(feature = "edition-u18"))]
    let word_script_groups = &resolve_word_script_groups_for(edition);
    let mut possible_scripts: Option<ScriptSet> = None;
    let mut possible_groups = ALL_WORD_SCRIPT_GROUPS;
    let mut failed = false;
    let mut start = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let scripts = edition.letter_scripts(scalar);
        if scripts.is_none() && !edition.is_mark(scalar) {
            if let Some(start) = start.take()
                && failed
            {
                emit(Some(start..at), work)?;
            }
            possible_scripts = None;
            possible_groups = ALL_WORD_SCRIPT_GROUPS;
            failed = false;
            continue;
        }
        start.get_or_insert(at);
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
                emit(None, work)?;
            }
        }
    }
    if let Some(start) = start
        && closed
        && failed
    {
        emit(Some(start..text.len()), work)?;
    }
    Ok(())
}

pub(super) fn scalars(
    edition: Edition,
    text: &str,
    closed: bool,
    rules: Rules,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Range<usize>, FindingKind, Rule, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let bidi = rules.has(Rule::BidiControls);
    let strict_controls = rules.has(Rule::Controls);
    let text_controls = rules.has(Rule::ControlsExceptTabLf);
    let styled = rules.has(Rule::StyledAlphanumerics);
    let private = rules.has(Rule::PrivateUse);
    let unassigned = rules.has(Rule::Unassigned);
    if !(bidi || strict_controls || text_controls || styled || private || unassigned) {
        return Ok(());
    }

    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let end = at + scalar.len_utf8();
        let classes = Classes::for_edition(edition, scalar);
        let kind = FindingKind::Scalar { scalar, classes };
        if bidi && classes.contains(Class::BidiControl) {
            emit(at..end, kind, Rule::BidiControls, work)?;
        }
        if classes.contains(Class::Control) {
            if strict_controls {
                emit(at..end, kind, Rule::Controls, work)?;
            }
            if text_controls && !matches!(scalar, '\t' | '\n') {
                if scalar == '\r' {
                    let rest = chars.as_str();
                    let in_crlf = if rest.is_empty() {
                        !closed
                    } else {
                        work.read(1)?;
                        rest.as_bytes().first() == Some(&b'\n')
                    };
                    if in_crlf {
                        continue;
                    }
                }
                emit(at..end, kind, Rule::ControlsExceptTabLf, work)?;
            }
        }
        if styled && let Some(tag) = range_value(STYLED_COMPATIBILITY, scalar) {
            emit(
                at..end,
                FindingKind::StyledCompatibility { scalar, tag },
                Rule::StyledAlphanumerics,
                work,
            )?;
        }
        if private && classes.contains(Class::PrivateUse) {
            emit(at..end, kind, Rule::PrivateUse, work)?;
        }
        if unassigned
            && (classes.contains(Class::Unassigned) || classes.contains(Class::Noncharacter))
        {
            emit(at..end, kind, Rule::Unassigned, work)?;
        }
    }
    Ok(())
}

// The next ZWNJ ends the lookahead because its joining type is Non_Joining.
// An open prefix can end before the first non-transparent character.
fn joins_on_right(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
) -> Result<Option<bool>, Error> {
    let mut chars = text.char_indices();
    while let Some((_, scalar)) = work.next_char_index(&mut chars)? {
        let joining = edition.joining_type(scalar);
        if joining != JoiningType::Transparent {
            return Ok(Some(matches!(
                joining,
                JoiningType::Right | JoiningType::Dual
            )));
        }
    }
    Ok(closed.then_some(false))
}

pub(super) fn invisible(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Range<usize>, FindingKind, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut previous = None;
    let mut left = JoiningType::NonJoining;
    edition.grapheme_clusters(text, closed, work, |base, cluster, work| {
        let mut listed = None;
        let mut payload_start = None;
        let mut chars = cluster.char_indices();
        while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
            let at = base + offset;
            let end = at + scalar.len_utf8();
            let classes = Classes::for_edition(edition, scalar);
            let tag_payload = classes.contains(Class::TagPayload);
            let joining = edition.joining_type(scalar);
            let joins_left = matches!(left, JoiningType::Left | JoiningType::Dual);
            let after_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                && previous.is_some_and(|c| edition.combining_class(c) == 9);
            previous = Some(scalar);
            if joining != JoiningType::Transparent {
                left = joining;
            }
            if !tag_payload && let Some(start) = payload_start.take() {
                emit(start..at, FindingKind::TagPayload, work)?;
            }
            if !(classes.contains(Class::Format) || classes.contains(Class::DefaultIgnorable))
                || after_virama
            {
                continue;
            }
            if scalar == '\u{200C}'
                && joins_left
                && joins_on_right(
                    edition,
                    text.get(end..).ok_or(Error::Internal)?,
                    closed,
                    work,
                )? != Some(false)
            {
                continue;
            }
            let allowed = match listed {
                Some(allowed) => allowed,
                None => {
                    let allowed = emoji::listed_cluster(edition, cluster, work)?;
                    listed = Some(allowed);
                    allowed
                }
            };
            if !allowed {
                if tag_payload {
                    payload_start.get_or_insert(at);
                } else {
                    emit(at..end, FindingKind::Scalar { scalar, classes }, work)?;
                }
            }
        }
        if let Some(start) = payload_start {
            emit(start..base + cluster.len(), FindingKind::TagPayload, work)?;
        }
        Ok(())
    })
}
