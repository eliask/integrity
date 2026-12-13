use std::cmp::Ordering;
use std::fmt;

use crate::{Rule, UnknownId};

/// Classification of what a schema-1 repair changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum RepairImpact {
    Spelling,
    Layout,
    DiscardedWhitespace,
}

/// Fixed catalogue metadata for a versioned rule under `core@1`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuleDescriptor {
    id: &'static str,
    matcher_priority: u16,
    repair_priority: Option<u16>,
    impact: Option<RepairImpact>,
}

impl RuleDescriptor {
    pub const fn id(&self) -> &'static str {
        self.id
    }

    pub const fn matcher_priority(&self) -> u16 {
        self.matcher_priority
    }

    pub const fn repair_priority(&self) -> Option<u16> {
        self.repair_priority
    }

    pub const fn impact(&self) -> Option<RepairImpact> {
        self.impact
    }

    pub const fn is_repairable(&self) -> bool {
        self.repair_priority.is_some()
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum RuleIdInner {
    TagPayloadsV1,
    EmojiV1,
    BidiControlsV1,
    InvisiblesV1,
    ControlsV1,
    ControlsExceptTabLfV1,
    StyledAlphanumericsV1,
    PrivateUseV1,
    UnassignedV1,
    NonNfcV1,
    CrV1,
    LineBreaksV1,
    PasteDebrisV1,
    SpaceVariantsV1,
    HyphenVariantsV1,
    LineEndWhitespaceV1,
    OuterWhitespaceV1,
    RepeatedSpacesV1,
    MixedScriptWordsV1,
}

/// Opaque versioned handle identifying a catalogue rule.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct RuleId(RuleIdInner);

impl RuleId {
    pub const TAG_PAYLOADS_V1: Self = Self(RuleIdInner::TagPayloadsV1);
    pub const EMOJI_V1: Self = Self(RuleIdInner::EmojiV1);
    pub const BIDI_CONTROLS_V1: Self = Self(RuleIdInner::BidiControlsV1);
    pub const INVISIBLES_V1: Self = Self(RuleIdInner::InvisiblesV1);
    pub const CONTROLS_V1: Self = Self(RuleIdInner::ControlsV1);
    pub const CONTROLS_EXCEPT_TAB_LF_V1: Self = Self(RuleIdInner::ControlsExceptTabLfV1);
    pub const STYLED_ALPHANUMERICS_V1: Self = Self(RuleIdInner::StyledAlphanumericsV1);
    pub const PRIVATE_USE_V1: Self = Self(RuleIdInner::PrivateUseV1);
    pub const UNASSIGNED_V1: Self = Self(RuleIdInner::UnassignedV1);
    pub const NON_NFC_V1: Self = Self(RuleIdInner::NonNfcV1);
    pub const CR_V1: Self = Self(RuleIdInner::CrV1);
    pub const LINE_BREAKS_V1: Self = Self(RuleIdInner::LineBreaksV1);
    pub const PASTE_DEBRIS_V1: Self = Self(RuleIdInner::PasteDebrisV1);
    pub const SPACE_VARIANTS_V1: Self = Self(RuleIdInner::SpaceVariantsV1);
    pub const HYPHEN_VARIANTS_V1: Self = Self(RuleIdInner::HyphenVariantsV1);
    pub const LINE_END_WHITESPACE_V1: Self = Self(RuleIdInner::LineEndWhitespaceV1);
    pub const OUTER_WHITESPACE_V1: Self = Self(RuleIdInner::OuterWhitespaceV1);
    pub const REPEATED_SPACES_V1: Self = Self(RuleIdInner::RepeatedSpacesV1);
    pub const MIXED_SCRIPT_WORDS_V1: Self = Self(RuleIdInner::MixedScriptWordsV1);

    /// All catalogue rules in `core@1` matcher priority order.
    pub const ALL: &'static [Self] = &[
        Self::TAG_PAYLOADS_V1,
        Self::EMOJI_V1,
        Self::BIDI_CONTROLS_V1,
        Self::INVISIBLES_V1,
        Self::CONTROLS_V1,
        Self::CONTROLS_EXCEPT_TAB_LF_V1,
        Self::STYLED_ALPHANUMERICS_V1,
        Self::PRIVATE_USE_V1,
        Self::UNASSIGNED_V1,
        Self::NON_NFC_V1,
        Self::CR_V1,
        Self::LINE_BREAKS_V1,
        Self::PASTE_DEBRIS_V1,
        Self::SPACE_VARIANTS_V1,
        Self::HYPHEN_VARIANTS_V1,
        Self::LINE_END_WHITESPACE_V1,
        Self::OUTER_WHITESPACE_V1,
        Self::REPEATED_SPACES_V1,
        Self::MIXED_SCRIPT_WORDS_V1,
    ];

    pub const fn as_str(&self) -> &'static str {
        self.descriptor().id
    }

    pub const fn from_id(id: &str) -> Option<Self> {
        let mut cursor = Self::ALL;
        while let [candidate, rest @ ..] = cursor {
            if crate::str_eq(candidate.as_str(), id) {
                return Some(*candidate);
            }
            cursor = rest;
        }
        None
    }

    pub const fn descriptor(&self) -> &'static RuleDescriptor {
        match self.0 {
            RuleIdInner::TagPayloadsV1 => &RuleDescriptor {
                id: "tag-payloads@1",
                matcher_priority: 1,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::EmojiV1 => &RuleDescriptor {
                id: "emoji@1",
                matcher_priority: 2,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::BidiControlsV1 => &RuleDescriptor {
                id: "bidi-controls@1",
                matcher_priority: 3,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::InvisiblesV1 => &RuleDescriptor {
                id: "invisibles@1",
                matcher_priority: 4,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::ControlsV1 => &RuleDescriptor {
                id: "controls@1",
                matcher_priority: 5,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::ControlsExceptTabLfV1 => &RuleDescriptor {
                id: "controls-except-tab-lf@1",
                matcher_priority: 6,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::StyledAlphanumericsV1 => &RuleDescriptor {
                id: "styled-alphanumerics@1",
                matcher_priority: 7,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::PrivateUseV1 => &RuleDescriptor {
                id: "private-use@1",
                matcher_priority: 8,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::UnassignedV1 => &RuleDescriptor {
                id: "unassigned@1",
                matcher_priority: 9,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::NonNfcV1 => &RuleDescriptor {
                id: "non-nfc@1",
                matcher_priority: 10,
                repair_priority: Some(7),
                impact: Some(RepairImpact::Spelling),
            },
            RuleIdInner::CrV1 => &RuleDescriptor {
                id: "cr@1",
                matcher_priority: 11,
                repair_priority: Some(1),
                impact: Some(RepairImpact::Spelling),
            },
            RuleIdInner::LineBreaksV1 => &RuleDescriptor {
                id: "line-breaks@1",
                matcher_priority: 12,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::PasteDebrisV1 => &RuleDescriptor {
                id: "paste-debris@1",
                matcher_priority: 13,
                repair_priority: Some(2),
                impact: Some(RepairImpact::Layout),
            },
            RuleIdInner::SpaceVariantsV1 => &RuleDescriptor {
                id: "space-variants@1",
                matcher_priority: 14,
                repair_priority: Some(3),
                impact: Some(RepairImpact::Layout),
            },
            RuleIdInner::HyphenVariantsV1 => &RuleDescriptor {
                id: "hyphen-variants@1",
                matcher_priority: 15,
                repair_priority: Some(4),
                impact: Some(RepairImpact::Layout),
            },
            RuleIdInner::LineEndWhitespaceV1 => &RuleDescriptor {
                id: "line-end-whitespace@1",
                matcher_priority: 16,
                repair_priority: Some(5),
                impact: Some(RepairImpact::DiscardedWhitespace),
            },
            RuleIdInner::OuterWhitespaceV1 => &RuleDescriptor {
                id: "outer-whitespace@1",
                matcher_priority: 17,
                repair_priority: Some(6),
                impact: Some(RepairImpact::DiscardedWhitespace),
            },
            RuleIdInner::RepeatedSpacesV1 => &RuleDescriptor {
                id: "repeated-spaces@1",
                matcher_priority: 18,
                repair_priority: None,
                impact: None,
            },
            RuleIdInner::MixedScriptWordsV1 => &RuleDescriptor {
                id: "mixed-script-words@1",
                matcher_priority: 20,
                repair_priority: None,
                impact: None,
            },
        }
    }

    pub const fn matcher_priority(&self) -> u16 {
        self.descriptor().matcher_priority
    }

    pub const fn repair_priority(&self) -> Option<u16> {
        self.descriptor().repair_priority
    }

    pub const fn repair_impact(&self) -> Option<RepairImpact> {
        self.descriptor().impact
    }

    pub const fn as_rule(&self) -> Rule {
        match self.0 {
            RuleIdInner::TagPayloadsV1 => Rule::TagPayloads,
            RuleIdInner::EmojiV1 => Rule::Emoji,
            RuleIdInner::BidiControlsV1 => Rule::BidiControls,
            RuleIdInner::InvisiblesV1 => Rule::Invisibles,
            RuleIdInner::ControlsV1 => Rule::Controls,
            RuleIdInner::ControlsExceptTabLfV1 => Rule::ControlsExceptTabLf,
            RuleIdInner::StyledAlphanumericsV1 => Rule::StyledAlphanumerics,
            RuleIdInner::PrivateUseV1 => Rule::PrivateUse,
            RuleIdInner::UnassignedV1 => Rule::Unassigned,
            RuleIdInner::NonNfcV1 => Rule::NonNfc,
            RuleIdInner::CrV1 => Rule::Cr,
            RuleIdInner::LineBreaksV1 => Rule::LineBreaks,
            RuleIdInner::PasteDebrisV1 => Rule::PasteDebris,
            RuleIdInner::SpaceVariantsV1 => Rule::SpaceVariants,
            RuleIdInner::HyphenVariantsV1 => Rule::HyphenVariants,
            RuleIdInner::LineEndWhitespaceV1 => Rule::LineEndWhitespace,
            RuleIdInner::OuterWhitespaceV1 => Rule::OuterWhitespace,
            RuleIdInner::RepeatedSpacesV1 => Rule::RepeatedSpaces,
            RuleIdInner::MixedScriptWordsV1 => Rule::MixedScriptWords,
        }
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

impl From<RuleId> for Rule {
    fn from(id: RuleId) -> Self {
        id.as_rule()
    }
}

impl TryFrom<Rule> for RuleId {
    type Error = UnknownId;

    fn try_from(rule: Rule) -> Result<Self, Self::Error> {
        rule.as_rule_id().ok_or(UnknownId)
    }
}

impl Rule {
    pub const fn as_rule_id(self) -> Option<RuleId> {
        match self {
            Self::TagPayloads => Some(RuleId::TAG_PAYLOADS_V1),
            Self::Emoji => Some(RuleId::EMOJI_V1),
            Self::BidiControls => Some(RuleId::BIDI_CONTROLS_V1),
            Self::Invisibles => Some(RuleId::INVISIBLES_V1),
            Self::Controls => Some(RuleId::CONTROLS_V1),
            Self::ControlsExceptTabLf => Some(RuleId::CONTROLS_EXCEPT_TAB_LF_V1),
            Self::StyledAlphanumerics => Some(RuleId::STYLED_ALPHANUMERICS_V1),
            Self::PrivateUse => Some(RuleId::PRIVATE_USE_V1),
            Self::Unassigned => Some(RuleId::UNASSIGNED_V1),
            Self::NonNfc => Some(RuleId::NON_NFC_V1),
            Self::Cr => Some(RuleId::CR_V1),
            Self::LineBreaks => Some(RuleId::LINE_BREAKS_V1),
            Self::PasteDebris => Some(RuleId::PASTE_DEBRIS_V1),
            Self::SpaceVariants => Some(RuleId::SPACE_VARIANTS_V1),
            Self::HyphenVariants => Some(RuleId::HYPHEN_VARIANTS_V1),
            Self::LineEndWhitespace => Some(RuleId::LINE_END_WHITESPACE_V1),
            Self::OuterWhitespace => Some(RuleId::OUTER_WHITESPACE_V1),
            Self::RepeatedSpaces => Some(RuleId::REPEATED_SPACES_V1),
            Self::Repertoire => None,
            Self::MixedScriptWords => Some(RuleId::MIXED_SCRIPT_WORDS_V1),
        }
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
    /// Fixed `core@1` matcher priority for the repertoire guard.
    pub const REPERTOIRE_MATCHER_PRIORITY: u16 = 19;

    pub const fn matcher_priority(&self) -> u16 {
        match self {
            Self::Rule(rule) => rule.matcher_priority(),
            Self::Repertoire => Self::REPERTOIRE_MATCHER_PRIORITY,
        }
    }
}

impl From<RuleId> for PolicyMatcher {
    fn from(rule: RuleId) -> Self {
        Self::Rule(rule)
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum FieldIdInner {
    LabelV1,
    ProseV1,
}

/// Opaque versioned handle identifying a catalogue field profile.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct FieldId(FieldIdInner);

impl FieldId {
    pub const LABEL_V1: Self = Self(FieldIdInner::LabelV1);
    pub const PROSE_V1: Self = Self(FieldIdInner::ProseV1);

    /// All catalogue field profiles in canonical ASCII ID order.
    pub const ALL: &'static [Self] = &[Self::LABEL_V1, Self::PROSE_V1];

    pub const fn as_str(&self) -> &'static str {
        match self.0 {
            FieldIdInner::LabelV1 => "label@1",
            FieldIdInner::ProseV1 => "prose@1",
        }
    }

    pub const fn from_id(id: &str) -> Option<Self> {
        let mut cursor = Self::ALL;
        while let [candidate, rest @ ..] = cursor {
            if crate::str_eq(candidate.as_str(), id) {
                return Some(*candidate);
            }
            cursor = rest;
        }
        None
    }
}

impl Ord for FieldId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for FieldId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for FieldId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_tuple("FieldId").field(&self.as_str()).finish()
    }
}

impl fmt::Display for FieldId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for FieldId {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::from_id(id).ok_or(UnknownId)
    }
}
