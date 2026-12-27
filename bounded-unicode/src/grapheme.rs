//! Default extended grapheme boundaries (UAX #29), from each edition's tables.
#[cfg(test)]
use crate::generated_properties;
use crate::{Edition, EditionBackend};

pub(crate) fn is_extender_in(backend: &EditionBackend, c: char) -> bool {
    let class = (backend.common_props.lookup(c) >> 20) & 0x1F;
    ((backend.grapheme_extender_mask >> class) & 1) != 0
}

#[cfg(test)]
pub(crate) fn class_from_triple(gcb: u8, ep: u8, incb: u8) -> u8 {
    let key = (gcb, ep, incb);
    if let Some(pos) = generated_properties::GRAPHEME_INPUT_TRIPLES
        .iter()
        .position(|&triple| triple == key)
    {
        return u8::try_from(pos).unwrap_or(0);
    }
    // Synthetic test backends may use ZWJ (10) without InCB=Extend (2).
    if gcb == 10
        && ep == 0
        && incb == 0
        && let Some(pos) = generated_properties::GRAPHEME_INPUT_TRIPLES
            .iter()
            .position(|&triple| triple == (10, 0, 2))
    {
        return u8::try_from(pos).unwrap_or(0);
    }
    0
}

#[derive(Clone, Copy)]
pub struct Boundaries {
    backend: &'static EditionBackend,
    state: u8,
}

impl Boundaries {
    /// Create a grapheme-boundary scanner for the specified `Edition`.
    pub const fn for_edition(edition: Edition) -> Self {
        Self {
            backend: edition.backend,
            state: 0,
        }
    }

    /// Whether a cluster starts immediately before this scalar, using already-fetched
    /// [`crate::ScalarProps`].
    #[inline]
    pub fn starts_cluster_props(&mut self, props: crate::ScalarProps) -> bool {
        let class = props.grapheme_class();
        let idx = usize::from(self.state) * self.backend.grapheme_classes + class;
        let packed = self.backend.grapheme_dfa.get(idx).copied().unwrap_or(0x80);
        self.state = packed & 0x7F;
        (packed & 0x80) != 0
    }

    /// Whether a cluster starts immediately before this scalar.
    pub fn starts_cluster(&mut self, c: char) -> bool {
        let class =
            usize::try_from((self.backend.common_props.lookup(c) >> 20) & 0x1F).unwrap_or(0);
        let idx = usize::from(self.state) * self.backend.grapheme_classes + class;
        let packed = self.backend.grapheme_dfa.get(idx).copied().unwrap_or(0x80);
        self.state = packed & 0x7F;
        (packed & 0x80) != 0
    }
}

/// Two scanners are equal when they belong to the same edition and are in the same state, so
/// they answer every later scalar alike.
impl PartialEq for Boundaries {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.backend, other.backend) && self.state == other.state
    }
}

impl Eq for Boundaries {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct InvalidCluster;

impl std::fmt::Display for InvalidCluster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid UTF-8 grapheme cluster boundary")
    }
}

impl std::error::Error for InvalidCluster {}

pub(crate) fn clusters_for_edition<E: From<InvalidCluster>>(
    edition: Edition,
    text: &str,
    closed: bool,
    mut visit: impl FnMut(usize, &str) -> Result<(), E>,
) -> Result<(), E> {
    let mut boundaries = Boundaries::for_edition(edition);
    let mut start = 0;
    for (offset, c) in text.char_indices() {
        if boundaries.starts_cluster(c) && offset > start {
            visit(start, text.get(start..offset).ok_or(InvalidCluster)?)?;
            start = offset;
        }
    }
    if closed && start < text.len() {
        visit(start, text.get(start..).ok_or(InvalidCluster)?)?;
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

    #[test]
    fn boundaries_equality_checks_backend_and_state() {
        let mut a = Edition::U18_0_2026.grapheme_boundaries();
        let b = Edition::U18_0_2026.grapheme_boundaries();
        assert!(a == b);

        // Advance `a` into a different state (CR).
        let _ = a.starts_cluster('\r');
        assert!(a != b);

        // Compare against a distinct static edition backend to verify pointer identity.
        let diff_backend = Boundaries {
            backend: &crate::tests::TEST_EDITION_BACKEND,
            state: b.state,
        };
        assert!(b != diff_backend);
    }

    #[test]
    fn invalid_cluster_display_and_clusters_for_edition_tail() {
        assert_eq!(
            InvalidCluster.to_string(),
            "invalid UTF-8 grapheme cluster boundary"
        );

        let mut seen = Vec::new();
        clusters_for_edition::<InvalidCluster>(Edition::U18_0_2026, "", true, |off, s| {
            seen.push((off, s.to_owned()));
            Ok(())
        })
        .unwrap();
        assert!(seen.is_empty());

        clusters_for_edition::<InvalidCluster>(Edition::U18_0_2026, "ab", false, |off, s| {
            seen.push((off, s.to_owned()));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, vec![(0, "a".to_owned())]);

        seen.clear();
        clusters_for_edition::<InvalidCluster>(Edition::U18_0_2026, "ab", true, |off, s| {
            seen.push((off, s.to_owned()));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, vec![(0, "a".to_owned()), (1, "b".to_owned())]);
    }
}
