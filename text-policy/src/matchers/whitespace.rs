//! Rules about line breaks, whitespace runs and blank fields.

use super::context::{is_horizontal_whitespace, is_line_break};
use super::{Emit, Event};
use crate::accounting::MatchBreak;
use crate::{Class, Edition, FindingKind, RuleId};

/// `cr@1`, which replaces a CR or CRLF with LF, or `line-breaks@1`, which also matches every
/// other hard line break.
pub(super) fn line_breaks(text: &str, rule: RuleId, emit: &mut Emit<'_>) -> Result<(), MatchBreak> {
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
                repair(at..at + 2, FindingKind::CrLf)
            }
            '\r' => repair(at..at + 1, FindingKind::Cr),
            _ if rule == RuleId::LINE_BREAKS_V1 && is_line_break(scalar) => Event::complete(
                at..at + scalar.len_utf8(),
                FindingKind::HardBreak { scalar },
            ),
            _ => continue,
        };
        emit(event)?;
    }
    Ok(())
}

/// Horizontal whitespace before a line break or the end of the text, deleted by the repair.
pub(super) fn line_end_whitespace(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), MatchBreak> {
    let mut run = None;
    for (at, scalar) in text.char_indices() {
        if is_horizontal_whitespace(edition, scalar) {
            run.get_or_insert(at);
        } else if let Some(start) = run.take()
            && is_line_break(scalar)
        {
            emit(Event::repair(start..at, FindingKind::LineEndWhitespace, ""))?;
        }
    }
    if let Some(start) = run {
        emit(Event::repair(
            start..text.len(),
            FindingKind::LineEndWhitespace,
            "",
        ))?;
    }
    Ok(())
}

/// Whitespace at the start or the end of the text, deleted by the repair.
pub(super) fn outer_whitespace(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), MatchBreak> {
    let mut run = None;
    for (at, scalar) in text.char_indices() {
        if edition.classes(scalar).contains(Class::WhiteSpace) {
            run.get_or_insert(at);
        } else if run.take() == Some(0) {
            emit(Event::repair(0..at, FindingKind::OuterWhitespace, ""))?;
        }
    }
    if let Some(start) = run {
        emit(Event::repair(
            start..text.len(),
            FindingKind::OuterWhitespace,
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
) -> Result<(), MatchBreak> {
    let mut run: Option<(usize, bool)> = None;
    for (at, scalar) in text.char_indices() {
        if is_horizontal_whitespace(edition, scalar) {
            if let Some((_, multiple)) = &mut run {
                *multiple = true;
            } else {
                run = Some((at, false));
            }
        } else if let Some((start, true)) = run.take() {
            emit(Event::complete(start..at, FindingKind::RepeatedSpaces))?;
        }
    }
    if let Some((start, true)) = run {
        emit(Event::complete(
            start..text.len(),
            FindingKind::RepeatedSpaces,
        ))?;
    }
    Ok(())
}

fn is_blank_scalar(edition: Edition, scalar: char) -> bool {
    edition.classes(scalar).contains(Class::WhiteSpace)
        || matches!(
            scalar,
            '\u{2800}'
                | '\u{3164}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{FFA0}'
                | '\u{180E}'
                | '\u{034F}'
                | '\u{200B}'
                | '\u{200C}'
                | '\u{200D}'
                | '\u{2060}'
                | '\u{FEFF}'
        )
}

/// A nonempty text of whitespace and blank-looking scalars only.
pub(super) fn blank(edition: Edition, text: &str, emit: &mut Emit<'_>) -> Result<(), MatchBreak> {
    if !text.is_empty() && text.chars().all(|scalar| is_blank_scalar(edition, scalar)) {
        emit(Event::complete(0..text.len(), FindingKind::BlankField))?;
    }
    Ok(())
}
