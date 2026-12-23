//! Compatibility mappings for `nfkc` and `fold-width`, from the generated tables of one edition.

#[rustfmt::skip]
mod tables;

use crate::Edition;

/// Whether the tables are those of `edition`.
pub(super) fn available(edition: Edition) -> bool {
    edition.id() == tables::EDITION_ID && edition.digest() == tables::EDITION_DIGEST
}

/// The full compatibility decomposition of `scalar`, when it differs from the full canonical
/// one.
pub(super) fn compatibility(scalar: char) -> Option<&'static str> {
    if scalar < '\u{00A0}' {
        return None;
    }
    let i = tables::COMPATIBILITY
        .binary_search_by_key(&scalar, |&(c, _)| c)
        .ok()?;
    tables::COMPATIBILITY.get(i).map(|&(_, mapped)| mapped)
}

/// The `<wide>` or `<narrow>` mapping of `scalar`; U+3000 IDEOGRAPHIC SPACE has none here.
pub(super) fn width(scalar: char) -> Option<char> {
    if scalar < '\u{2000}' {
        return None;
    }
    let i = tables::WIDTH
        .binary_search_by_key(&scalar, |&(c, _)| c)
        .ok()?;
    tables::WIDTH.get(i).map(|&(_, mapped)| mapped)
}
