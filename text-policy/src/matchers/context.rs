//! Contextual predicates that several matchers, and the repairs' structural checks, share.

use crate::{Class, Edition};

pub(crate) const fn is_line_break(scalar: char) -> bool {
    matches!(scalar, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

pub(crate) fn is_horizontal_whitespace(edition: Edition, scalar: char) -> bool {
    edition.classes(scalar).contains(Class::WhiteSpace) && !is_line_break(scalar)
}
