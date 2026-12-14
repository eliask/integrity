use std::fmt;

use crate::{Edition, EditionBackend, generated_properties as data};

/// Membership and qualification facts from the pinned Emoji and CLDR data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequenceFacts(u8);

impl SequenceFacts {
    pub const EMPTY: Self = Self(0);
    pub const RGI: Self = Self(data::EMOJI_RGI);
    pub const VALID_FLAG_TAG: Self = Self(data::EMOJI_VALID_FLAG_TAG);
    pub const EMOJI_VARIATION: Self = Self(data::EMOJI_VARIATION);
    pub const FULLY_QUALIFIED: Self = Self(data::EMOJI_FULLY_QUALIFIED);
    pub const MINIMALLY_QUALIFIED: Self = Self(data::EMOJI_MINIMALLY_QUALIFIED);
    pub const UNQUALIFIED: Self = Self(data::EMOJI_UNQUALIFIED);
    pub const COMPONENT: Self = Self(data::EMOJI_COMPONENT);

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

/// Opaque cursor traversing the emoji sequence trie of an [`Edition`].
#[derive(Clone, Copy)]
pub struct EmojiCursor {
    backend: &'static EditionBackend,
    node: usize,
}

impl fmt::Debug for EmojiCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmojiCursor")
            .field("edition", &self.backend.id)
            .finish_non_exhaustive()
    }
}

impl PartialEq for EmojiCursor {
    fn eq(&self, other: &Self) -> bool {
        self.backend.id == other.backend.id && self.node == other.node
    }
}

impl Eq for EmojiCursor {}

impl EmojiCursor {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            backend: edition.backend,
            node: 0,
        }
    }

    /// Advance the trie on `scalar`, returning the next cursor state if an edge exists.
    pub fn step(&self, scalar: char) -> Option<Self> {
        edge_in(self.backend, self.node, scalar).map(|node| Self {
            backend: self.backend,
            node,
        })
    }

    /// Facts about the emoji sequence ending at this cursor position.
    pub fn facts(&self) -> SequenceFacts {
        facts_in(self.backend, self.node)
    }

    /// Union of facts for all sequences that extend this cursor position by at least one scalar.
    pub fn continuation_facts(&self) -> SequenceFacts {
        continuation_facts_in(self.backend, self.node)
    }
}

pub(crate) fn edge_in(backend: &EditionBackend, node: usize, scalar: char) -> Option<usize> {
    #[cfg(feature = "emoji")]
    {
        let &(start, end, _, _) = backend.emoji_nodes.get(node)?;
        let edges = backend.emoji_edges.get(start..end)?;
        let i = edges
            .binary_search_by_key(&u32::from(scalar), |&(cp, _)| cp)
            .ok()?;
        edges.get(i).map(|&(_, child)| child)
    }
    #[cfg(not(feature = "emoji"))]
    {
        let _ = (backend, node, scalar);
        None
    }
}

pub(crate) fn facts_in(backend: &EditionBackend, node: usize) -> SequenceFacts {
    #[cfg(feature = "emoji")]
    {
        SequenceFacts(
            backend
                .emoji_nodes
                .get(node)
                .map_or(0, |&(_, _, facts, _)| facts),
        )
    }
    #[cfg(not(feature = "emoji"))]
    {
        let _ = (backend, node);
        SequenceFacts::EMPTY
    }
}

pub(crate) fn continuation_facts_in(backend: &EditionBackend, node: usize) -> SequenceFacts {
    #[cfg(feature = "emoji")]
    {
        SequenceFacts(
            backend
                .emoji_nodes
                .get(node)
                .map_or(0, |&(_, _, _, facts)| facts),
        )
    }
    #[cfg(not(feature = "emoji"))]
    {
        let _ = (backend, node);
        SequenceFacts::EMPTY
    }
}

pub(crate) fn text_presentation_base_in(backend: &EditionBackend, c: char) -> bool {
    #[cfg(feature = "emoji")]
    {
        backend
            .text_presentation
            .binary_search(&u32::from(c))
            .is_ok()
    }
    #[cfg(not(feature = "emoji"))]
    {
        let _ = (backend, c);
        false
    }
}
