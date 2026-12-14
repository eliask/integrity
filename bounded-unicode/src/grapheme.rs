//! Default extended grapheme boundaries (UAX #29, Unicode 18).
use crate::{Edition, EditionBackend, Meter, range_value};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Break {
    #[default]
    Other,
    Cr,
    Lf,
    Control,
    L,
    V,
    Lv,
    Lvt,
    T,
    Extend,
    Zwj,
    SpacingMark,
    Prepend,
    Ri,
}

impl Break {
    fn of(table: &[(u32, u32, u8)], c: char) -> Self {
        const VALUES: [Break; 14] = [
            Break::Other,
            Break::Cr,
            Break::Lf,
            Break::Control,
            Break::L,
            Break::V,
            Break::Lv,
            Break::Lvt,
            Break::T,
            Break::Extend,
            Break::Zwj,
            Break::SpacingMark,
            Break::Prepend,
            Break::Ri,
        ];
        VALUES
            .get(usize::from(range_value(table, c)))
            .copied()
            .unwrap_or_default()
    }

    fn control(self) -> bool {
        matches!(self, Self::Cr | Self::Lf | Self::Control)
    }
}

pub(crate) fn is_extender_in(backend: &EditionBackend, c: char) -> bool {
    matches!(
        Break::of(backend.grapheme_break, c),
        Break::Extend | Break::SpacingMark
    )
}

#[derive(Clone, Copy)]
pub struct Boundaries {
    backend: &'static EditionBackend,
    previous: Option<Break>,
    odd_ri: bool,
    pictographic_extend: bool,
    zwj_after_pictographic: bool,
    indic_linker: bool,
}

impl Boundaries {
    /// Create a grapheme-boundary scanner for the specified `Edition`.
    pub const fn for_edition(edition: Edition) -> Self {
        Self {
            backend: edition.backend,
            previous: None,
            odd_ri: false,
            pictographic_extend: false,
            zwj_after_pictographic: false,
            indic_linker: false,
        }
    }

    /// Whether a cluster starts immediately before this scalar.
    pub fn starts_cluster(&mut self, c: char) -> bool {
        use Break::*;
        let current = Break::of(self.backend.grapheme_break, c);
        let pictographic = range_value(self.backend.extended_pictographic, c) != 0;
        let indic = range_value(self.backend.indic_conjunct_break, c);
        let start = match (self.previous, current) {
            (None, _) => true,                                                      // GB1
            (Some(Cr), Lf) => false,                                                // GB3
            (Some(previous), _) if previous.control() || current.control() => true, // GB4–5
            (Some(L), L | V | Lv | Lvt)
            | (Some(Lv | V), V | T)
            | (Some(Lvt | T), T)
            | (_, Extend | Zwj | SpacingMark)
            | (Some(Prepend), _) => false, // GB6–9b
            _ if self.indic_linker && indic == 3 => false,                          // GB9c
            _ if self.zwj_after_pictographic && pictographic => false,              // GB11
            (Some(Ri), Ri) if self.odd_ri => false,                                 // GB12–13
            _ => true,
        };
        self.odd_ri = current == Ri && !self.odd_ri;
        self.zwj_after_pictographic = current == Zwj && self.pictographic_extend;
        self.pictographic_extend = pictographic || (current == Extend && self.pictographic_extend);
        self.indic_linker = indic == 1 || (indic == 2 && self.indic_linker);
        self.previous = Some(current);
        start
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct InvalidCluster;

impl std::fmt::Display for InvalidCluster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid UTF-8 grapheme cluster boundary")
    }
}

impl std::error::Error for InvalidCluster {}

pub(crate) fn clusters_for_edition<M: Meter + ?Sized, E: From<M::Error>>(
    edition: Edition,
    text: &str,
    closed: bool,
    meter: &mut M,
    mut visit: impl FnMut(usize, &str, &mut M) -> Result<(), E>,
) -> Result<(), E>
where
    M::Error: From<InvalidCluster>,
{
    let mut boundaries = Boundaries::for_edition(edition);
    let mut start = 0;
    let mut chars = text.char_indices();
    while !chars.as_str().is_empty() {
        meter.charge(1)?;
        let Some((offset, c)) = chars.next() else {
            break;
        };
        if boundaries.starts_cluster(c) && offset > start {
            visit(
                start,
                text.get(start..offset)
                    .ok_or_else(|| M::Error::from(InvalidCluster))?,
                meter,
            )?;
            start = offset;
        }
    }
    if closed && start < text.len() {
        visit(
            start,
            text.get(start..)
                .ok_or_else(|| M::Error::from(InvalidCluster))?,
            meter,
        )?;
    }
    Ok(())
}

#[cfg(all(test, feature = "edition-u18"))]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn checks_every_boundary_in_the_unicode_corpus() {
        let mut count = 0;
        for line in include_str!("../tools/ucd-18.0.0/GraphemeBreakTest.txt").lines() {
            let test = line.split('#').next().unwrap_or_default();
            if test.trim().is_empty() {
                continue;
            }
            let mut boundaries = Edition::U18_0_2026.grapheme_boundaries();
            let mut tokens = test.split_whitespace();
            loop {
                let mark = tokens.next().unwrap();
                let Some(hex) = tokens.next() else {
                    assert_eq!(mark, "÷");
                    break;
                };
                let cp = u32::from_str_radix(hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap();
                assert_eq!(boundaries.starts_cluster(cp), mark == "÷", "{line}");
            }
            count += 1;
        }
        assert_eq!(count, 853);
    }
}
