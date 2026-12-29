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
    let i = tables::COMPATIBILITY_KEYS
        .binary_search(&u32::from(scalar))
        .ok()?;
    let start = usize::from(*tables::COMPATIBILITY_OFFSETS.get(i)?);
    let end = usize::from(*tables::COMPATIBILITY_OFFSETS.get(i.checked_add(1)?)?);
    tables::COMPATIBILITY_STR.get(start..end)
}

/// The `<wide>` or `<narrow>` mapping of `scalar`, or the `<vertical>` or `<small>` mapping of a
/// punctuation or symbol form; U+3000 IDEOGRAPHIC SPACE has none here.
pub(super) fn width(scalar: char) -> Option<char> {
    if scalar < '\u{2000}' {
        return None;
    }
    let key = u16::try_from(u32::from(scalar)).ok()?;
    let i = tables::WIDTH.binary_search_by_key(&key, |&(c, _)| c).ok()?;
    tables::WIDTH
        .get(i)
        .and_then(|&(_, mapped)| char::from_u32(u32::from(mapped)))
}
