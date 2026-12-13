use crate::generated_properties as data;

/// Membership and qualification facts from the pinned Emoji and CLDR data.
#[derive(Clone, Copy)]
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

pub fn edge(node: usize, scalar: char) -> Option<usize> {
    let &(start, end, _, _) = data::EMOJI_NODES.get(node)?;
    let edges = data::EMOJI_EDGES.get(start..end)?;
    let i = edges
        .binary_search_by_key(&u32::from(scalar), |&(cp, _)| cp)
        .ok()?;
    edges.get(i).map(|&(_, child)| child)
}

/// Facts about the sequence ending at this node.
pub fn facts(node: usize) -> SequenceFacts {
    SequenceFacts(
        data::EMOJI_NODES
            .get(node)
            .map_or(0, |&(_, _, facts, _)| facts),
    )
}

/// Union of facts for all sequences that extend this node by at least one scalar.
pub fn continuation_facts(node: usize) -> SequenceFacts {
    SequenceFacts(
        data::EMOJI_NODES
            .get(node)
            .map_or(0, |&(_, _, _, facts)| facts),
    )
}

/// Whether this scalar followed by U+FE0E is a registered text-presentation pair.
pub fn text_presentation_base(c: char) -> bool {
    data::TEXT_PRESENTATION.binary_search(&u32::from(c)).is_ok()
}
