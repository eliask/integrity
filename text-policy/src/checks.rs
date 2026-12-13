use std::ops::Range;

use crate::{
    Class, Classes, Error, Kind, Rule, Work, emoji,
    generated_properties::{STYLED_COMPATIBILITY, WORD_SCRIPT_GROUPS},
    grapheme,
    normalization::combining_class,
    profile::Rules,
    range_value,
};
use bounded_unicode::{JoiningType, is_mark, joining_type, letter_scripts};

fn word_scripts(scalar: char) -> [u64; 3] {
    let Some(scripts) = letter_scripts(scalar) else {
        return [0; 3];
    };
    if scripts == [0; 3] {
        return [u64::MAX; 3];
    }
    // Preserve the mask layout used by mixed-script-words@1.
    let mut groups = 0;
    for (i, group) in WORD_SCRIPT_GROUPS.iter().enumerate() {
        if scripts
            .iter()
            .zip(group)
            .any(|(script, group)| script & group != 0)
        {
            groups |= 1 << i;
        }
    }
    let [low, middle, high] = scripts;
    [
        (low << 3) | groups,
        (middle << 3) | (low >> 61),
        (high << 3) | (middle >> 61),
    ]
}

pub(super) fn mixed_script_words(
    text: &str,
    closed: bool,
    work: &mut Work,
    mut emit: impl FnMut(Option<Range<usize>>, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    const ANY: [u64; 3] = [u64::MAX; 3];
    let mut possible = ANY;
    let mut start = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let scripts = word_scripts(scalar);
        if scripts == [0; 3] && !is_mark(scalar) {
            if let Some(start) = start.take()
                && possible == [0; 3]
            {
                emit(Some(start..at), work)?;
            }
            possible = ANY;
            continue;
        }
        start.get_or_insert(at);
        if scripts != [0; 3] && possible != [0; 3] {
            // Marks and letters with only Common or Inherited leave the set untouched.
            for (remaining, script) in possible.iter_mut().zip(scripts) {
                *remaining &= script;
            }
            if possible == [0; 3] {
                emit(None, work)?;
            }
        }
    }
    if let Some(start) = start
        && closed
        && possible == [0; 3]
    {
        emit(Some(start..text.len()), work)?;
    }
    Ok(())
}

pub(super) fn scalars(
    text: &str,
    closed: bool,
    rules: Rules,
    work: &mut Work,
    mut emit: impl FnMut(Range<usize>, Kind, Rule, &mut Work) -> Result<(), Error>,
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
        let classes = Classes::of(scalar);
        let kind = Kind::Scalar { scalar, classes };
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
                Kind::StyledCompatibility { scalar, tag },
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
fn joins_on_right(text: &str, closed: bool, work: &mut Work) -> Result<Option<bool>, Error> {
    let mut chars = text.char_indices();
    while let Some((_, scalar)) = work.next_char_index(&mut chars)? {
        let joining = joining_type(scalar);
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
    text: &str,
    closed: bool,
    work: &mut Work,
    mut emit: impl FnMut(Range<usize>, Kind, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut previous = None;
    let mut left = JoiningType::NonJoining;
    grapheme::clusters(text, closed, work, |base, cluster, work| {
        let mut listed = None;
        let mut payload_start = None;
        let mut chars = cluster.char_indices();
        while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
            let at = base + offset;
            let end = at + scalar.len_utf8();
            let classes = Classes::of(scalar);
            let tag_payload = classes.contains(Class::TagPayload);
            let joining = joining_type(scalar);
            let joins_left = matches!(left, JoiningType::Left | JoiningType::Dual);
            let after_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                && previous.is_some_and(|c| combining_class(c) == 9);
            previous = Some(scalar);
            if joining != JoiningType::Transparent {
                left = joining;
            }
            if !tag_payload && let Some(start) = payload_start.take() {
                emit(start..at, Kind::TagPayload, work)?;
            }
            if !(classes.contains(Class::Format) || classes.contains(Class::DefaultIgnorable))
                || after_virama
            {
                continue;
            }
            if scalar == '\u{200C}'
                && joins_left
                && joins_on_right(text.get(end..).ok_or(Error::Internal)?, closed, work)?
                    != Some(false)
            {
                continue;
            }
            let allowed = match listed {
                Some(allowed) => allowed,
                None => {
                    let allowed = emoji::listed_cluster(cluster, work)?;
                    listed = Some(allowed);
                    allowed
                }
            };
            if !allowed {
                if tag_payload {
                    payload_start.get_or_insert(at);
                } else {
                    emit(at..end, Kind::Scalar { scalar, classes }, work)?;
                }
            }
        }
        if let Some(start) = payload_start {
            emit(start..base + cluster.len(), Kind::TagPayload, work)?;
        }
        Ok(())
    })
}
