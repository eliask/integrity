//! Rules that judge each scalar by itself.

use super::context::{is_direction_mark, is_unit_exponent};
use super::{Emit, Event};
use crate::{Class, Edition, Exhaustion, MatchKind, RuleId, range_value};

/// Whether `source-controls@1` passes the control `scalar` between `before` and `after`: a tab,
/// a line feed, a CR that starts a CRLF, or a form feed that is the whole of its line.
fn source_control_passes(scalar: char, before: &str, after: &str) -> bool {
    match scalar {
        '\t' | '\n' => true,
        '\r' => after.starts_with('\n'),
        '\u{000C}' => page_break_line(before, after),
        _ => false,
    }
}

/// Whether a U+000C between `before` and `after` is the whole of its line: the start of the text
/// or a line feed (alone or ending a CRLF) before it, and a line feed, a CRLF or the end of the
/// text after it. Spaces, another form feed or a lone carriage return beside it do not qualify.
fn page_break_line(before: &str, after: &str) -> bool {
    (before.is_empty() || before.ends_with('\n'))
        && (after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n"))
}

pub(super) fn scalar_rule(
    edition: Edition,
    text: &str,
    rule: RuleId,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = chars.next() {
        let span = at..at + scalar.len_utf8();
        let classes = edition.classes(scalar);
        let kind = MatchKind::Scalar { scalar, classes };
        let event = match rule {
            // The direction marks have their own rule, `direction-marks@1`.
            RuleId::BIDI_CONTROLS_V1
                if classes.contains(Class::BidiControl) && !is_direction_mark(scalar) =>
            {
                Event::complete(span, kind)
            }
            RuleId::CONTROLS_V1 if classes.contains(Class::Control) => Event::complete(span, kind),
            // A CR that starts a CRLF is part of a line break.
            RuleId::CONTROLS_EXCEPT_TAB_LF_V1
                if classes.contains(Class::Control)
                    && !matches!(scalar, '\t' | '\n')
                    && !(scalar == '\r' && chars.as_str().starts_with('\n')) =>
            {
                Event::complete(span, kind)
            }
            RuleId::CONTROLS_EXCEPT_LF_V1 if classes.contains(Class::Control) && scalar != '\n' => {
                Event::complete(span, kind)
            }
            // As `controls-except-tab-lf@1`, and a U+000C FORM FEED alone on its line passes: the
            // page break GNU-style sources and licence texts put between sections.
            RuleId::SOURCE_CONTROLS_V1
                if classes.contains(Class::Control)
                    && !source_control_passes(
                        scalar,
                        text.get(..at).unwrap_or(""),
                        chars.as_str(),
                    ) =>
            {
                Event::complete(span, kind)
            }
            // A superscript two or three that ends a unit symbol is ordinary spelling.
            RuleId::STYLED_ALPHANUMERICS_V1
                if matches!(scalar, '\u{00B2}' | '\u{00B3}')
                    && is_unit_exponent(edition, text.get(..at).unwrap_or(""), chars.as_str()) =>
            {
                continue;
            }
            RuleId::STYLED_ALPHANUMERICS_V1 => {
                match range_value(edition.tables().styled_compatibility, scalar) {
                    Some(tag) => {
                        Event::complete(span, MatchKind::StyledCompatibility { scalar, tag })
                    }
                    None => continue,
                }
            }
            // U+3000 IDEOGRAPHIC SPACE is `<wide>`, but `nonstandard-separators@1` judges it in
            // context.
            RuleId::WIDTH_FORMS_V1
                if scalar != '\u{3000}' && range_value(edition.tables().width_forms, scalar) =>
            {
                Event::complete(span, kind)
            }
            RuleId::PRIVATE_USE_V1 if classes.contains(Class::PrivateUse) => {
                Event::complete(span, kind)
            }
            RuleId::UNASSIGNED_V1
                if classes.contains(Class::Unassigned) || classes.contains(Class::Noncharacter) =>
            {
                Event::complete(span, kind)
            }
            RuleId::OBJECT_REPLACEMENTS_V1 if scalar == '\u{FFFC}' => Event::complete(span, kind),
            RuleId::REPLACEMENT_CHARACTERS_V1 if scalar == '\u{FFFD}' => {
                Event::complete(span, kind)
            }
            RuleId::HYPHEN_VARIANTS_V1 if matches!(scalar, '\u{2010}' | '\u{2011}') => {
                Event::repair(span, kind, "-")
            }
            RuleId::SOFT_HYPHENS_V1 if scalar == '\u{00AD}' => Event::repair(span, kind, ""),
            // U+FB00..=U+FB06 become the letters of their compatibility decomposition.
            RuleId::LATIN_LIGATURES_V1 => match edition
                .tables()
                .latin_ligatures
                .iter()
                .find(|&&(ligature, _)| ligature == u32::from(scalar))
            {
                Some(&(_, letters)) => Event::repair(span, kind, letters),
                None => continue,
            },
            _ => continue,
        };
        emit(event)?;
    }
    Ok(())
}
