//! Default extended grapheme boundaries (UAX #29, Unicode 18).
use crate::{Accounting, Edition, EditionBackend, range_value};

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

#[derive(Clone, Copy)]
pub struct Boundaries {
    backend: &'static EditionBackend,
    previous: Option<Break>,
    odd_ri: bool,
    pictographic_extend: bool,
    zwj_after_pictographic: bool,
    indic_linker: bool,
}

impl Default for Boundaries {
    fn default() -> Self {
        Self::new()
    }
}

impl Boundaries {
    /// Create a grapheme-boundary scanner for the pinned default edition (`Edition::U18_0_2026`).
    pub const fn new() -> Self {
        Self::for_edition(Edition::U18_0_2026)
    }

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
pub struct InvalidCluster;

pub fn clusters<A: Accounting, E: From<A::Error>>(
    text: &str,
    closed: bool,
    work: &mut A,
    visit: impl FnMut(usize, &str, &mut A) -> Result<(), E>,
) -> Result<(), E>
where
    A::Error: From<InvalidCluster>,
{
    clusters_for_edition(Edition::U18_0_2026, text, closed, work, visit)
}

pub fn clusters_for_edition<A: Accounting, E: From<A::Error>>(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut A,
    mut visit: impl FnMut(usize, &str, &mut A) -> Result<(), E>,
) -> Result<(), E>
where
    A::Error: From<InvalidCluster>,
{
    let mut boundaries = Boundaries::for_edition(edition);
    let mut start = 0;
    let mut chars = text.char_indices();
    while let Some((offset, c)) = work.next_char_index(&mut chars)? {
        if boundaries.starts_cluster(c) && offset > start {
            visit(
                start,
                text.get(start..offset)
                    .ok_or_else(|| A::Error::from(InvalidCluster))?,
                work,
            )?;
            start = offset;
        }
    }
    if closed && start < text.len() {
        visit(
            start,
            text.get(start..)
                .ok_or_else(|| A::Error::from(InvalidCluster))?,
            work,
        )?;
    }
    Ok(())
}

#[cfg(test)]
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
            let mut boundaries = Boundaries::default();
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
