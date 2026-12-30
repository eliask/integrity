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
    pub(crate) state: u16,
    /// A hash of the scalars stepped on, which the generator checks is distinct for every prefix
    /// of the edition's sequences.
    pub(crate) prefix: u32,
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
        self.backend.id == other.backend.id && self.prefix == other.prefix
    }
}

impl Eq for EmojiCursor {}

impl EmojiCursor {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            backend: edition.backend,
            state: 0,
            prefix: 0,
        }
    }

    /// Advance the trie on `scalar`, returning the next cursor state if an edge exists.
    pub fn step(&self, scalar: char) -> Option<Self> {
        step_in(self.backend, self.state, self.prefix, scalar).map(|(state, prefix)| Self {
            backend: self.backend,
            state,
            prefix,
        })
    }

    /// Facts about the emoji sequence ending at this cursor position.
    pub fn facts(&self) -> SequenceFacts {
        facts_in(self.backend, self.state)
    }

    /// Union of facts for all sequences that extend this cursor position by at least one scalar.
    pub fn continuation_facts(&self) -> SequenceFacts {
        continuation_facts_in(self.backend, self.state)
    }
}

pub(crate) fn step_in(
    backend: &EditionBackend,
    state: u16,
    prefix: u32,
    scalar: char,
) -> Option<(u16, u32)> {
    #[cfg(feature = "emoji")]
    {
        let idx = usize::from(state);
        let &(start, _, _) = backend.emoji_records.get(idx)?;
        let &(end, _, _) = backend.emoji_records.get(idx.checked_add(1)?)?;
        let arcs = backend
            .emoji_arcs
            .get(usize::from(start)..usize::from(end))?;
        let cp = u32::from(scalar);
        let i = arcs.binary_search_by_key(&cp, |&arc| arc >> 11).ok()?;
        let packed = *arcs.get(i)?;
        let next_state = u16::try_from(packed & 0x7FF).ok()?;
        let next_prefix = prefix
            .wrapping_mul(backend.emoji_prefix_multiplier)
            .wrapping_add(cp);
        Some((next_state, next_prefix))
    }
    #[cfg(not(feature = "emoji"))]
    {
        let _ = (backend, state, prefix, scalar);
        None
    }
}

pub(crate) fn facts_in(backend: &EditionBackend, state: u16) -> SequenceFacts {
    #[cfg(feature = "emoji")]
    {
        SequenceFacts(
            backend
                .emoji_records
                .get(usize::from(state))
                .map_or(0, |&(_, facts, _)| facts),
        )
    }
    #[cfg(not(feature = "emoji"))]
    {
        let _ = (backend, state);
        SequenceFacts::EMPTY
    }
}

pub(crate) fn continuation_facts_in(backend: &EditionBackend, state: u16) -> SequenceFacts {
    #[cfg(feature = "emoji")]
    {
        SequenceFacts(
            backend
                .emoji_records
                .get(usize::from(state))
                .map_or(0, |&(_, _, facts)| facts),
        )
    }
    #[cfg(not(feature = "emoji"))]
    {
        let _ = (backend, state);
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
