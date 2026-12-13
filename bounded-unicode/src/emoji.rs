use crate::{Edition, EditionBackend, generated_properties as data};

/// Membership and qualification facts from the pinned Emoji and CLDR data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequenceFacts(u8);

impl SequenceFacts {
    pub const RGI: Self = Self(data::EMOJI_RGI);
    pub const VALID_FLAG_TAG: Self = Self(data::EMOJI_VALID_FLAG_TAG);
    pub const EMOJI_VARIATION: Self = Self(data::EMOJI_VARIATION);
    pub const FULLY_QUALIFIED: Self = Self(data::EMOJI_FULLY_QUALIFIED);
    pub const MINIMALLY_QUALIFIED: Self = Self(data::EMOJI_MINIMALLY_QUALIFIED);
    pub const UNQUALIFIED: Self = Self(data::EMOJI_UNQUALIFIED);
    pub const COMPONENT: Self = Self(data::EMOJI_COMPONENT);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

pub(crate) fn edge_in(backend: &EditionBackend, node: usize, scalar: char) -> Option<usize> {
    let &(start, end, _, _) = backend.emoji_nodes.get(node)?;
    let edges = backend.emoji_edges.get(start..end)?;
    let i = edges
        .binary_search_by_key(&u32::from(scalar), |&(cp, _)| cp)
        .ok()?;
    edges.get(i).map(|&(_, child)| child)
}

pub(crate) fn facts_in(backend: &EditionBackend, node: usize) -> SequenceFacts {
    SequenceFacts(
        backend
            .emoji_nodes
            .get(node)
            .map_or(0, |&(_, _, facts, _)| facts),
    )
}

pub(crate) fn continuation_facts_in(backend: &EditionBackend, node: usize) -> SequenceFacts {
    SequenceFacts(
        backend
            .emoji_nodes
            .get(node)
            .map_or(0, |&(_, _, _, facts)| facts),
    )
}

pub(crate) fn text_presentation_base_in(backend: &EditionBackend, c: char) -> bool {
    backend
        .text_presentation
        .binary_search(&u32::from(c))
        .is_ok()
}

pub fn edge(node: usize, scalar: char) -> Option<usize> {
    Edition::U18_0_2026.emoji_edge(node, scalar)
}

/// Facts about the sequence ending at this node.
pub fn facts(node: usize) -> SequenceFacts {
    Edition::U18_0_2026.emoji_facts(node)
}

/// Union of facts for all sequences that extend this node by at least one scalar.
pub fn continuation_facts(node: usize) -> SequenceFacts {
    Edition::U18_0_2026.emoji_continuation_facts(node)
}

/// Whether this scalar followed by U+FE0E is a registered text-presentation pair.
pub fn text_presentation_base(c: char) -> bool {
    Edition::U18_0_2026.text_presentation_base(c)
}
