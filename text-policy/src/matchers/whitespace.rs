//! Rules about line breaks, whitespace runs and blank fields.

use super::blanks::is_blank_rendering;
use super::context::{
    is_horizontal_whitespace, is_line_break, is_line_end_space, is_outer_whitespace,
};
use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind, RuleId};

/// `cr@1`, which replaces a CR or CRLF with LF, or `line-breaks@1`, which also matches every
/// other hard line break.
pub(super) fn line_breaks(text: &str, rule: RuleId, emit: &mut Emit<'_>) -> Result<(), Exhaustion> {
    let repair = |span, kind| {
        if rule == RuleId::CR_V1 {
            Event::repair(span, kind, "\n")
        } else {
            Event::complete(span, kind)
        }
    };
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = chars.next() {
        let event = match scalar {
            '\r' if chars.as_str().starts_with('\n') => {
                chars.next();
                repair(at..at + 2, MatchKind::CrLf)
            }
            '\r' => repair(at..at + 1, MatchKind::Cr),
            _ if rule == RuleId::LINE_BREAKS_V1 && is_line_break(scalar) => {
                Event::complete(at..at + scalar.len_utf8(), MatchKind::HardBreak { scalar })
            }
            _ => continue,
        };
        emit(event)?;
    }
    Ok(())
}

/// Horizontal spaces (U+0009 CHARACTER TABULATION and `General_Category=Zs` except U+1680 OGHAM
/// SPACE MARK) before a line break or the end of the text, deleted by the repair.
pub(super) fn line_end_whitespace(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut run = None;
    for (at, scalar) in text.char_indices() {
        if is_line_end_space(edition, scalar) {
            run.get_or_insert(at);
        } else if let Some(start) = run.take()
            && is_line_break(scalar)
        {
            emit(Event::repair(start..at, MatchKind::LineEndWhitespace, ""))?;
        }
    }
    if let Some(start) = run {
        emit(Event::repair(
            start..text.len(),
            MatchKind::LineEndWhitespace,
            "",
        ))?;
    }
    Ok(())
}

/// Edge whitespace (U+0009 TAB, U+000A LF, U+000D CR and `General_Category=Zs` except U+1680 OGHAM
/// SPACE MARK) at the start or the end of the text, deleted by the repair.
pub(super) fn outer_whitespace(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut run = None;
    for (at, scalar) in text.char_indices() {
        if is_outer_whitespace(edition, scalar) {
            run.get_or_insert(at);
        } else if run.take() == Some(0) {
            emit(Event::repair(0..at, MatchKind::OuterWhitespace, ""))?;
        }
    }
    if let Some(start) = run {
        emit(Event::repair(
            start..text.len(),
            MatchKind::OuterWhitespace,
            "",
        ))?;
    }
    Ok(())
}

/// A run of two or more horizontal whitespace scalars.
pub(super) fn repeated_spaces(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut run: Option<(usize, bool)> = None;
    for (at, scalar) in text.char_indices() {
        if is_horizontal_whitespace(edition, scalar) {
            if let Some((_, multiple)) = &mut run {
                *multiple = true;
            } else {
                run = Some((at, false));
            }
        } else if let Some((start, true)) = run.take() {
            emit(Event::complete(start..at, MatchKind::RepeatedSpaces))?;
        }
    }
    if let Some((start, true)) = run {
        emit(Event::complete(
            start..text.len(),
            MatchKind::RepeatedSpaces,
        ))?;
    }
    Ok(())
}

/// A nonempty text of characters that display blank only: whitespace, default ignorable code
/// points and the blank glyphs of `blank-substitutes@1`.
pub(super) fn blank(edition: Edition, text: &str, emit: &mut Emit<'_>) -> Result<(), Exhaustion> {
    if !text.is_empty()
        && text
            .chars()
            .all(|scalar| is_blank_rendering(edition, scalar))
    {
        emit(Event::complete(0..text.len(), MatchKind::BlankField))?;
    }
    Ok(())
}
