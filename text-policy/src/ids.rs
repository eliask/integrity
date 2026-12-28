use std::cmp::Ordering;
use std::fmt;

use crate::UnknownId;

/// Words an [`IndexSet`] needs to hold every entry of a catalogue with `len` entries.
pub(crate) const fn index_set_words(len: usize) -> usize {
    len.div_ceil(64)
}

/// A set of catalogue entries by index, in as many 64-bit words as the catalogue needs
/// ([`index_set_words`]), so a catalogue can grow without changing the set's type.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct IndexSet<const WORDS: usize>([u64; WORDS]);

impl<const WORDS: usize> Default for IndexSet<WORDS> {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<const WORDS: usize> IndexSet<WORDS> {
    pub(crate) const EMPTY: Self = Self([0; WORDS]);

    pub(crate) const fn with(mut self, index: usize) -> Self {
        self.insert(index);
        self
    }

    pub(crate) const fn insert(&mut self, index: usize) {
        assert!(index < WORDS * 64, "catalogue index outside its set");
        let mut words: &mut [u64] = &mut self.0;
        let mut skip = index / 64;
        while let [word, rest @ ..] = words {
            if skip == 0 {
                *word |= 1 << (index % 64);
                return;
            }
            skip -= 1;
            words = rest;
        }
    }

    pub(crate) const fn contains(&self, index: usize) -> bool {
        let mut words: &[u64] = &self.0;
        let mut skip = index / 64;
        while let [word, rest @ ..] = words {
            if skip == 0 {
                return *word & (1 << (index % 64)) != 0;
            }
            skip -= 1;
            words = rest;
        }
        false
    }

    pub(crate) const fn len(&self) -> usize {
        let mut count = 0;
        let mut words: &[u64] = &self.0;
        while let [word, rest @ ..] = words {
            count += word.count_ones() as usize;
            words = rest;
        }
        count
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// For priorities that number `N` matchers 1 to `N` in some order, the index in `priorities` of
/// the matcher at each priority. Fails to compile unless the priorities are exactly 1 to `N`.
pub(crate) const fn priority_order<const N: usize>(priorities: [u16; N]) -> [usize; N] {
    let mut order = [N; N];
    let mut i = 0;
    while i < N {
        #[allow(clippy::indexing_slicing)] // Asserted in range before use.
        {
            let priority = priorities[i] as usize;
            assert!(
                priority >= 1 && priority <= N,
                "matcher priority outside 1..=N"
            );
            assert!(order[priority - 1] == N, "two matchers share a priority");
            order[priority - 1] = i;
        }
        i += 1;
    }
    order
}

/// Classification of what a repair changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum RepairImpact {
    Spelling,
    Layout,
    DiscardedWhitespace,
}

/// Fixed catalogue metadata for a versioned rule under `core@1`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RuleDescriptor {
    id: &'static str,
    matcher_priority: u16,
    repair_priority: Option<u16>,
    impact: Option<RepairImpact>,
    deletes_hidden: bool,
}

impl RuleDescriptor {
    pub(crate) const fn is_repairable(&self) -> bool {
        self.repair_priority.is_some()
    }

    /// Whether the rule's repair deletes default-ignorable or format (`Cf`) characters.
    pub(crate) const fn deletes_hidden(&self) -> bool {
        self.deletes_hidden
    }

    /// Where the rule's repair pass runs, counting from 1; `None` when it has no repair.
    pub(crate) const fn repair_priority(&self) -> Option<u16> {
        self.repair_priority
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum RuleIdInner {
    TagPayloadsV1,
    EmojiV1,
    BidiControlsV1,
    DirectionMarksV1,
    InvisiblesV1,
    ControlsV1,
    ControlsExceptTabLfV1,
    ControlsExceptLfV1,
    StyledAlphanumericsV1,
    WidthFormsV1,
    PrivateUseV1,
    UnassignedV1,
    ObjectReplacementsV1,
    NonNfcV1,
    CrV1,
    LineBreaksV1,
    SoftHyphensV1,
    PasteDebrisV1,
    SpaceVariantsV1,
    HyphenVariantsV1,
    NonstandardSeparatorsV1,
    LineEndWhitespaceV1,
    OuterWhitespaceV1,
    RepeatedSpacesV1,
    DetachedMarksV1,
    ExcessiveMarksV1,
    BlankV1,
    BlankSubstitutesV1,
    MixedScriptWordsV1,
    LatinLigaturesV1,
    WordJoinersV1,
    SourceControlsV1,
    ReplacementCharactersV1,
}

/// Opaque versioned handle identifying a catalogue rule.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct RuleId(RuleIdInner);

impl RuleId {
    pub const TAG_PAYLOADS_V1: Self = Self(RuleIdInner::TagPayloadsV1);
    pub const EMOJI_V1: Self = Self(RuleIdInner::EmojiV1);
    pub const BIDI_CONTROLS_V1: Self = Self(RuleIdInner::BidiControlsV1);
    pub const DIRECTION_MARKS_V1: Self = Self(RuleIdInner::DirectionMarksV1);
    pub const INVISIBLES_V1: Self = Self(RuleIdInner::InvisiblesV1);
    pub const CONTROLS_V1: Self = Self(RuleIdInner::ControlsV1);
    pub const CONTROLS_EXCEPT_TAB_LF_V1: Self = Self(RuleIdInner::ControlsExceptTabLfV1);
    pub const CONTROLS_EXCEPT_LF_V1: Self = Self(RuleIdInner::ControlsExceptLfV1);
    pub const STYLED_ALPHANUMERICS_V1: Self = Self(RuleIdInner::StyledAlphanumericsV1);
    pub const WIDTH_FORMS_V1: Self = Self(RuleIdInner::WidthFormsV1);
    pub const PRIVATE_USE_V1: Self = Self(RuleIdInner::PrivateUseV1);
    pub const UNASSIGNED_V1: Self = Self(RuleIdInner::UnassignedV1);
    pub const OBJECT_REPLACEMENTS_V1: Self = Self(RuleIdInner::ObjectReplacementsV1);
    pub const NON_NFC_V1: Self = Self(RuleIdInner::NonNfcV1);
    pub const CR_V1: Self = Self(RuleIdInner::CrV1);
    pub const LINE_BREAKS_V1: Self = Self(RuleIdInner::LineBreaksV1);
    pub const SOFT_HYPHENS_V1: Self = Self(RuleIdInner::SoftHyphensV1);
    pub const PASTE_DEBRIS_V1: Self = Self(RuleIdInner::PasteDebrisV1);
    pub const SPACE_VARIANTS_V1: Self = Self(RuleIdInner::SpaceVariantsV1);
    pub const HYPHEN_VARIANTS_V1: Self = Self(RuleIdInner::HyphenVariantsV1);
    pub const NONSTANDARD_SEPARATORS_V1: Self = Self(RuleIdInner::NonstandardSeparatorsV1);
    pub const LINE_END_WHITESPACE_V1: Self = Self(RuleIdInner::LineEndWhitespaceV1);
    pub const OUTER_WHITESPACE_V1: Self = Self(RuleIdInner::OuterWhitespaceV1);
    pub const REPEATED_SPACES_V1: Self = Self(RuleIdInner::RepeatedSpacesV1);
    pub const DETACHED_MARKS_V1: Self = Self(RuleIdInner::DetachedMarksV1);
    pub const EXCESSIVE_MARKS_V1: Self = Self(RuleIdInner::ExcessiveMarksV1);
    pub const BLANK_V1: Self = Self(RuleIdInner::BlankV1);
    pub const BLANK_SUBSTITUTES_V1: Self = Self(RuleIdInner::BlankSubstitutesV1);
    pub const MIXED_SCRIPT_WORDS_V1: Self = Self(RuleIdInner::MixedScriptWordsV1);
    pub const LATIN_LIGATURES_V1: Self = Self(RuleIdInner::LatinLigaturesV1);
    pub const WORD_JOINERS_V1: Self = Self(RuleIdInner::WordJoinersV1);
    pub const SOURCE_CONTROLS_V1: Self = Self(RuleIdInner::SourceControlsV1);
    pub const REPLACEMENT_CHARACTERS_V1: Self = Self(RuleIdInner::ReplacementCharactersV1);

    /// Every catalogue rule.
    pub const ALL: &'static [Self] = &[
        Self::TAG_PAYLOADS_V1,
        Self::EMOJI_V1,
        Self::BIDI_CONTROLS_V1,
        Self::DIRECTION_MARKS_V1,
        Self::INVISIBLES_V1,
        Self::CONTROLS_V1,
        Self::CONTROLS_EXCEPT_TAB_LF_V1,
        Self::CONTROLS_EXCEPT_LF_V1,
        Self::STYLED_ALPHANUMERICS_V1,
        Self::WIDTH_FORMS_V1,
        Self::PRIVATE_USE_V1,
        Self::UNASSIGNED_V1,
        Self::OBJECT_REPLACEMENTS_V1,
        Self::NON_NFC_V1,
        Self::CR_V1,
        Self::LINE_BREAKS_V1,
        Self::SOFT_HYPHENS_V1,
        Self::PASTE_DEBRIS_V1,
        Self::SPACE_VARIANTS_V1,
        Self::HYPHEN_VARIANTS_V1,
        Self::NONSTANDARD_SEPARATORS_V1,
        Self::LINE_END_WHITESPACE_V1,
        Self::OUTER_WHITESPACE_V1,
        Self::REPEATED_SPACES_V1,
        Self::DETACHED_MARKS_V1,
        Self::EXCESSIVE_MARKS_V1,
        Self::BLANK_V1,
        Self::BLANK_SUBSTITUTES_V1,
        Self::MIXED_SCRIPT_WORDS_V1,
        Self::LATIN_LIGATURES_V1,
        Self::WORD_JOINERS_V1,
        Self::SOURCE_CONTROLS_V1,
        Self::REPLACEMENT_CHARACTERS_V1,
    ];

    pub const fn as_str(&self) -> &'static str {
        self.descriptor().id
    }

    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn from_id(id: &str) -> Option<Self> {
        const RULES_BY_ID: [(&str, RuleId); 33] = [
            ("bidi-controls@1", RuleId::BIDI_CONTROLS_V1),
            ("blank-substitutes@1", RuleId::BLANK_SUBSTITUTES_V1),
            ("blank@1", RuleId::BLANK_V1),
            ("controls-except-lf@1", RuleId::CONTROLS_EXCEPT_LF_V1),
            (
                "controls-except-tab-lf@1",
                RuleId::CONTROLS_EXCEPT_TAB_LF_V1,
            ),
            ("controls@1", RuleId::CONTROLS_V1),
            ("cr@1", RuleId::CR_V1),
            ("detached-marks@1", RuleId::DETACHED_MARKS_V1),
            ("direction-marks@1", RuleId::DIRECTION_MARKS_V1),
            ("emoji@1", RuleId::EMOJI_V1),
            ("excessive-marks@1", RuleId::EXCESSIVE_MARKS_V1),
            ("hyphen-variants@1", RuleId::HYPHEN_VARIANTS_V1),
            ("invisibles@1", RuleId::INVISIBLES_V1),
            ("latin-ligatures@1", RuleId::LATIN_LIGATURES_V1),
            ("line-breaks@1", RuleId::LINE_BREAKS_V1),
            ("line-end-whitespace@1", RuleId::LINE_END_WHITESPACE_V1),
            ("mixed-script-words@1", RuleId::MIXED_SCRIPT_WORDS_V1),
            ("non-nfc@1", RuleId::NON_NFC_V1),
            (
                "nonstandard-separators@1",
                RuleId::NONSTANDARD_SEPARATORS_V1,
            ),
            ("object-replacements@1", RuleId::OBJECT_REPLACEMENTS_V1),
            ("outer-whitespace@1", RuleId::OUTER_WHITESPACE_V1),
            ("paste-debris@1", RuleId::PASTE_DEBRIS_V1),
            ("private-use@1", RuleId::PRIVATE_USE_V1),
            ("repeated-spaces@1", RuleId::REPEATED_SPACES_V1),
            (
                "replacement-characters@1",
                RuleId::REPLACEMENT_CHARACTERS_V1,
            ),
            ("soft-hyphens@1", RuleId::SOFT_HYPHENS_V1),
            ("source-controls@1", RuleId::SOURCE_CONTROLS_V1),
            ("space-variants@1", RuleId::SPACE_VARIANTS_V1),
            ("styled-alphanumerics@1", RuleId::STYLED_ALPHANUMERICS_V1),
            ("tag-payloads@1", RuleId::TAG_PAYLOADS_V1),
            ("unassigned@1", RuleId::UNASSIGNED_V1),
            ("width-forms@1", RuleId::WIDTH_FORMS_V1),
            ("word-joiners@1", RuleId::WORD_JOINERS_V1),
        ];

        const fn cmp_bytes(mut a: &[u8], mut b: &[u8]) -> Ordering {
            while let ([ah, at @ ..], [bh, bt @ ..]) = (a, b) {
                if *ah < *bh {
                    return Ordering::Less;
                }
                if *ah > *bh {
                    return Ordering::Greater;
                }
                a = at;
                b = bt;
            }
            if a.len() < b.len() {
                Ordering::Less
            } else if a.len() > b.len() {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        }

        let needle = id.as_bytes();
        let mut lo = 0usize;
        let mut hi = RULES_BY_ID.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            #[allow(clippy::indexing_slicing)] // lo <= mid < hi <= RULES_BY_ID.len().
            let (name, rule) = RULES_BY_ID[mid];
            match cmp_bytes(needle, name.as_bytes()) {
                Ordering::Less => hi = mid,
                Ordering::Greater => lo = mid + 1,
                Ordering::Equal => return Some(rule),
            }
        }
        None
    }

    pub(crate) const fn descriptor(&self) -> &'static RuleDescriptor {
        match self.0 {
            RuleIdInner::TagPayloadsV1 => &RuleDescriptor {
                id: "tag-payloads@1",
                matcher_priority: 1,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::EmojiV1 => &RuleDescriptor {
                id: "emoji@1",
                matcher_priority: 2,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::BidiControlsV1 => &RuleDescriptor {
                id: "bidi-controls@1",
                matcher_priority: 3,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::DirectionMarksV1 => &RuleDescriptor {
                id: "direction-marks@1",
                matcher_priority: 4,
                repair_priority: Some(3),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::InvisiblesV1 => &RuleDescriptor {
                id: "invisibles@1",
                matcher_priority: 5,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ControlsV1 => &RuleDescriptor {
                id: "controls@1",
                matcher_priority: 6,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ControlsExceptTabLfV1 => &RuleDescriptor {
                id: "controls-except-tab-lf@1",
                matcher_priority: 7,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ControlsExceptLfV1 => &RuleDescriptor {
                id: "controls-except-lf@1",
                matcher_priority: 8,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::StyledAlphanumericsV1 => &RuleDescriptor {
                id: "styled-alphanumerics@1",
                matcher_priority: 9,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::WidthFormsV1 => &RuleDescriptor {
                id: "width-forms@1",
                matcher_priority: 10,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::PrivateUseV1 => &RuleDescriptor {
                id: "private-use@1",
                matcher_priority: 11,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::UnassignedV1 => &RuleDescriptor {
                id: "unassigned@1",
                matcher_priority: 12,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ObjectReplacementsV1 => &RuleDescriptor {
                id: "object-replacements@1",
                matcher_priority: 13,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::NonNfcV1 => &RuleDescriptor {
                id: "non-nfc@1",
                matcher_priority: 14,
                repair_priority: Some(11),
                impact: Some(RepairImpact::Spelling),
                deletes_hidden: false,
            },
            RuleIdInner::CrV1 => &RuleDescriptor {
                id: "cr@1",
                matcher_priority: 15,
                repair_priority: Some(1),
                impact: Some(RepairImpact::Spelling),
                deletes_hidden: false,
            },
            RuleIdInner::LineBreaksV1 => &RuleDescriptor {
                id: "line-breaks@1",
                matcher_priority: 16,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::SoftHyphensV1 => &RuleDescriptor {
                id: "soft-hyphens@1",
                matcher_priority: 17,
                repair_priority: Some(2),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::PasteDebrisV1 => &RuleDescriptor {
                id: "paste-debris@1",
                matcher_priority: 18,
                repair_priority: Some(4),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::SpaceVariantsV1 => &RuleDescriptor {
                id: "space-variants@1",
                matcher_priority: 19,
                repair_priority: Some(6),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: false,
            },
            RuleIdInner::HyphenVariantsV1 => &RuleDescriptor {
                id: "hyphen-variants@1",
                matcher_priority: 20,
                repair_priority: Some(7),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: false,
            },
            RuleIdInner::NonstandardSeparatorsV1 => &RuleDescriptor {
                id: "nonstandard-separators@1",
                matcher_priority: 21,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::LineEndWhitespaceV1 => &RuleDescriptor {
                id: "line-end-whitespace@1",
                matcher_priority: 22,
                repair_priority: Some(8),
                impact: Some(RepairImpact::DiscardedWhitespace),
                deletes_hidden: false,
            },
            RuleIdInner::OuterWhitespaceV1 => &RuleDescriptor {
                id: "outer-whitespace@1",
                matcher_priority: 23,
                repair_priority: Some(9),
                impact: Some(RepairImpact::DiscardedWhitespace),
                deletes_hidden: false,
            },
            RuleIdInner::RepeatedSpacesV1 => &RuleDescriptor {
                id: "repeated-spaces@1",
                matcher_priority: 24,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::DetachedMarksV1 => &RuleDescriptor {
                id: "detached-marks@1",
                matcher_priority: 25,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ExcessiveMarksV1 => &RuleDescriptor {
                id: "excessive-marks@1",
                matcher_priority: 26,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::BlankV1 => &RuleDescriptor {
                id: "blank@1",
                matcher_priority: 27,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::BlankSubstitutesV1 => &RuleDescriptor {
                id: "blank-substitutes@1",
                matcher_priority: 28,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::MixedScriptWordsV1 => &RuleDescriptor {
                id: "mixed-script-words@1",
                matcher_priority: 30,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::LatinLigaturesV1 => &RuleDescriptor {
                id: "latin-ligatures@1",
                matcher_priority: 31,
                repair_priority: Some(10),
                impact: Some(RepairImpact::Spelling),
                deletes_hidden: false,
            },
            RuleIdInner::WordJoinersV1 => &RuleDescriptor {
                id: "word-joiners@1",
                matcher_priority: 32,
                repair_priority: Some(5),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::SourceControlsV1 => &RuleDescriptor {
                id: "source-controls@1",
                matcher_priority: 33,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ReplacementCharactersV1 => &RuleDescriptor {
                id: "replacement-characters@1",
                matcher_priority: 34,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
        }
    }

    pub(crate) const fn matcher_priority(&self) -> u16 {
        self.descriptor().matcher_priority
    }

    pub const fn repair_impact(&self) -> Option<RepairImpact> {
        self.descriptor().impact
    }
}

impl Ord for RuleId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for RuleId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for RuleId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_tuple("RuleId").field(&self.as_str()).finish()
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for RuleId {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::from_id(id).ok_or(UnknownId)
    }
}

/// Identifies which policy matcher produced a finding or refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum PolicyMatcher {
    Rule(RuleId),
    Repertoire,
}

impl PolicyMatcher {
    /// `core@1` matcher priority of the repertoire guard: immediately before
    /// `mixed-script-words@1`.
    pub(crate) const REPERTOIRE_MATCHER_PRIORITY: u16 =
        RuleId::MIXED_SCRIPT_WORDS_V1.matcher_priority() - 1;
}

impl From<RuleId> for PolicyMatcher {
    fn from(rule: RuleId) -> Self {
        Self::Rule(rule)
    }
}

#[cfg(test)]
mod catalogue_growth {
    #![allow(clippy::indexing_slicing)]

    use super::{IndexSet, RuleId, index_set_words, priority_order};

    // Catalogues far wider than today's 33 rules and 4 packs, and than the 32 rules and 8 packs
    // the sets once held.
    const ENTRIES: usize = 150;

    #[test]
    fn index_sets_hold_every_entry_of_a_grown_catalogue() {
        assert_eq!(index_set_words(0), 0);
        assert_eq!(index_set_words(24), 1);
        assert_eq!(index_set_words(64), 1);
        assert_eq!(index_set_words(65), 2);
        let mut evens = IndexSet::<{ index_set_words(ENTRIES) }>::EMPTY;
        let mut odds = IndexSet::<{ index_set_words(ENTRIES) }>::default();
        for index in 0..ENTRIES {
            if index % 2 == 0 {
                evens.insert(index);
            } else {
                odds = odds.with(index);
            }
        }
        assert_eq!((evens.len(), odds.len()), (ENTRIES / 2, ENTRIES / 2));
        for index in 0..ENTRIES {
            assert_eq!(evens.contains(index), index % 2 == 0, "{index}");
            assert_eq!(odds.contains(index), index % 2 == 1, "{index}");
        }
        let mut all = evens;
        for index in (0..ENTRIES).filter(|&index| odds.contains(index)) {
            all.insert(index);
        }
        assert_eq!(all.len(), ENTRIES);
        assert!((0..ENTRIES).all(|index| all.contains(index)));
        assert!(!all.contains(ENTRIES) && !all.contains(usize::MAX));
        assert!(IndexSet::<{ index_set_words(ENTRIES) }>::EMPTY.is_empty());
    }

    #[test]
    fn descriptors_name_their_rule_and_give_every_repair_an_impact() {
        for &id in RuleId::ALL {
            let descriptor = id.descriptor();
            assert_eq!(RuleId::from_id(descriptor.id), Some(id));
            assert_eq!(
                descriptor.is_repairable(),
                descriptor.impact.is_some(),
                "{id}"
            );
            assert_eq!(id.repair_impact(), descriptor.impact, "{id}");
            assert!(
                !descriptor.deletes_hidden() || descriptor.is_repairable(),
                "{id}"
            );
        }
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn deletes_hidden_matches_the_exact_set_of_hidden_deleting_repairs() {
        let mut hidden: Vec<RuleId> = RuleId::ALL
            .iter()
            .copied()
            .filter(|id| id.descriptor().deletes_hidden())
            .collect();
        hidden.sort();
        assert_eq!(
            hidden,
            [
                RuleId::DIRECTION_MARKS_V1,
                RuleId::PASTE_DEBRIS_V1,
                RuleId::SOFT_HYPHENS_V1,
                RuleId::WORD_JOINERS_V1,
            ]
        );
        let edition = crate::Edition::U18_0_2026;
        for scalar in (0..=0x10_FFFFu32).filter_map(char::from_u32) {
            let classes = edition.classes(scalar);
            if classes.contains(crate::Class::WhiteSpace) {
                assert!(
                    !classes.contains(crate::Class::Format)
                        && !classes.contains(crate::Class::DefaultIgnorable),
                    "White_Space scalar U+{:04X} is Cf or Default_Ignorable_Code_Point",
                    u32::from(scalar)
                );
            }
        }
    }

    #[test]
    fn priority_order_ranks_a_grown_catalogue() {
        // Priorities 1..=ENTRIES in a scrambled order: entry i has priority (i * 7) % ENTRIES + 1.
        let mut priorities = [0u16; ENTRIES];
        for (i, priority) in priorities.iter_mut().enumerate() {
            *priority = u16::try_from((i * 7) % ENTRIES + 1).unwrap_or(u16::MAX);
        }
        let order = priority_order(priorities);
        for (slot, &index) in order.iter().enumerate() {
            assert_eq!(usize::from(priorities[index]), slot + 1);
        }
    }
}
