//! Rules that judge each scalar by itself.

use super::context::is_direction_mark;
use super::{Emit, Event};
use crate::{Class, Edition, Exhaustion, MatchKind, RuleId, range_value};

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
            RuleId::CONTROLS_EXCEPT_TAB_LF_CR_V1
                if classes.contains(Class::Control) && !matches!(scalar, '\t' | '\n' | '\r') =>
            {
                Event::complete(span, kind)
            }
            RuleId::CONTROLS_EXCEPT_LF_V1 if classes.contains(Class::Control) && scalar != '\n' => {
                Event::complete(span, kind)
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
            RuleId::SPACE_VARIANTS_V1
                if matches!(
                    scalar,
                    '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}'
                ) =>
            {
                Event::repair(span, kind, " ")
            }
            RuleId::HYPHEN_VARIANTS_V1 if matches!(scalar, '\u{2010}' | '\u{2011}') => {
                Event::repair(span, kind, "-")
            }
            RuleId::SOFT_HYPHENS_V1 if scalar == '\u{00AD}' => Event::repair(span, kind, ""),
            _ => continue,
        };
        emit(event)?;
    }
    Ok(())
}
