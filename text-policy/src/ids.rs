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

/// Fixed catalogue metadata for a versioned rule under `core`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RuleDescriptor {
    id: &'static str,
    family: &'static str,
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
    TagPayloads,
    Emoji,
    DirectionOverrides,
    DirectionMarks,
    Invisibles,
    Controls,
    ControlsExceptTabLf,
    ControlsExceptLf,
    StyledAlphanumerics,
    WidthForms,
    PrivateUse,
    Unassigned,
    ObjectReplacements,
    NonNfc,
    Cr,
    LineBreaks,
    SoftHyphens,
    PasteDebris,
    SpaceVariants,
    HyphenVariants,
    NonstandardSeparators,
    LineEndWhitespace,
    OuterWhitespace,
    RepeatedSpaces,
    DetachedMarks,
    ExcessiveMarks,
    Blank,
    BlankSubstitutes,
    MixedScriptWords,
    LatinLigatures,
    WordJoiners,
    SourceControls,
    ReplacementCharacters,
    ApostropheVariants,
    IdeographicSpace,
    DirectionIsolates,
    DirectionEmbeddings,
}

/// Opaque versioned handle identifying a catalogue rule.
///
/// Constants such as [`RuleId::EMOJI`] name the family's latest version in this build. When a v2
/// ships, `RuleId::EMOJI` moves to it and `RuleId::EMOJI_V1` is added for the old version.
/// [`RuleId::from_id`] is exact (for example `"emoji@1"`), while [`RuleId::resolve`] accepts
/// either an exact versioned ID or a bare family name (resolving bare names to latest).
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct RuleId(RuleIdInner);

impl RuleId {
    pub const TAG_PAYLOADS: Self = Self(RuleIdInner::TagPayloads);
    pub const EMOJI: Self = Self(RuleIdInner::Emoji);
    pub const DIRECTION_OVERRIDES: Self = Self(RuleIdInner::DirectionOverrides);
    pub const DIRECTION_MARKS: Self = Self(RuleIdInner::DirectionMarks);
    pub const INVISIBLES: Self = Self(RuleIdInner::Invisibles);
    pub const CONTROLS: Self = Self(RuleIdInner::Controls);
    pub const CONTROLS_EXCEPT_TAB_LF: Self = Self(RuleIdInner::ControlsExceptTabLf);
    pub const CONTROLS_EXCEPT_LF: Self = Self(RuleIdInner::ControlsExceptLf);
    pub const STYLED_ALPHANUMERICS: Self = Self(RuleIdInner::StyledAlphanumerics);
    pub const WIDTH_FORMS: Self = Self(RuleIdInner::WidthForms);
    pub const PRIVATE_USE: Self = Self(RuleIdInner::PrivateUse);
    pub const UNASSIGNED: Self = Self(RuleIdInner::Unassigned);
    pub const OBJECT_REPLACEMENTS: Self = Self(RuleIdInner::ObjectReplacements);
    pub const NON_NFC: Self = Self(RuleIdInner::NonNfc);
    pub const CR: Self = Self(RuleIdInner::Cr);
    pub const LINE_BREAKS: Self = Self(RuleIdInner::LineBreaks);
    pub const SOFT_HYPHENS: Self = Self(RuleIdInner::SoftHyphens);
    pub const PASTE_DEBRIS: Self = Self(RuleIdInner::PasteDebris);
    pub const SPACE_VARIANTS: Self = Self(RuleIdInner::SpaceVariants);
    pub const HYPHEN_VARIANTS: Self = Self(RuleIdInner::HyphenVariants);
    pub const NONSTANDARD_SEPARATORS: Self = Self(RuleIdInner::NonstandardSeparators);
    pub const LINE_END_WHITESPACE: Self = Self(RuleIdInner::LineEndWhitespace);
    pub const OUTER_WHITESPACE: Self = Self(RuleIdInner::OuterWhitespace);
    pub const REPEATED_SPACES: Self = Self(RuleIdInner::RepeatedSpaces);
    pub const DETACHED_MARKS: Self = Self(RuleIdInner::DetachedMarks);
    pub const EXCESSIVE_MARKS: Self = Self(RuleIdInner::ExcessiveMarks);
    pub const BLANK: Self = Self(RuleIdInner::Blank);
    pub const BLANK_SUBSTITUTES: Self = Self(RuleIdInner::BlankSubstitutes);
    pub const MIXED_SCRIPT_WORDS: Self = Self(RuleIdInner::MixedScriptWords);
    pub const LATIN_LIGATURES: Self = Self(RuleIdInner::LatinLigatures);
    pub const WORD_JOINERS: Self = Self(RuleIdInner::WordJoiners);
    pub const SOURCE_CONTROLS: Self = Self(RuleIdInner::SourceControls);
    pub const REPLACEMENT_CHARACTERS: Self = Self(RuleIdInner::ReplacementCharacters);
    pub const APOSTROPHE_VARIANTS: Self = Self(RuleIdInner::ApostropheVariants);
    pub const IDEOGRAPHIC_SPACE: Self = Self(RuleIdInner::IdeographicSpace);
    pub const DIRECTION_ISOLATES: Self = Self(RuleIdInner::DirectionIsolates);
    pub const DIRECTION_EMBEDDINGS: Self = Self(RuleIdInner::DirectionEmbeddings);

    /// Every catalogue rule.
    pub const ALL: &'static [Self] = &[
        Self::TAG_PAYLOADS,
        Self::EMOJI,
        Self::DIRECTION_OVERRIDES,
        Self::DIRECTION_MARKS,
        Self::INVISIBLES,
        Self::CONTROLS,
        Self::CONTROLS_EXCEPT_TAB_LF,
        Self::CONTROLS_EXCEPT_LF,
        Self::STYLED_ALPHANUMERICS,
        Self::WIDTH_FORMS,
        Self::PRIVATE_USE,
        Self::UNASSIGNED,
        Self::OBJECT_REPLACEMENTS,
        Self::NON_NFC,
        Self::CR,
        Self::LINE_BREAKS,
        Self::SOFT_HYPHENS,
        Self::PASTE_DEBRIS,
        Self::SPACE_VARIANTS,
        Self::HYPHEN_VARIANTS,
        Self::NONSTANDARD_SEPARATORS,
        Self::LINE_END_WHITESPACE,
        Self::OUTER_WHITESPACE,
        Self::REPEATED_SPACES,
        Self::DETACHED_MARKS,
        Self::EXCESSIVE_MARKS,
        Self::BLANK,
        Self::BLANK_SUBSTITUTES,
        Self::MIXED_SCRIPT_WORDS,
        Self::LATIN_LIGATURES,
        Self::WORD_JOINERS,
        Self::SOURCE_CONTROLS,
        Self::REPLACEMENT_CHARACTERS,
        Self::APOSTROPHE_VARIANTS,
        Self::IDEOGRAPHIC_SPACE,
        Self::DIRECTION_ISOLATES,
        Self::DIRECTION_EMBEDDINGS,
    ];

    /// Exact versioned rule ID, such as `"emoji@1"`.
    pub const fn as_str(&self) -> &'static str {
        self.descriptor().id
    }

    /// Bare rule family name, such as `"emoji"`.
    pub const fn family(&self) -> &'static str {
        self.descriptor().family
    }

    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }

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

    const fn lookup_sorted(table: &[(&str, RuleId)], id: &str) -> Option<Self> {
        let needle = id.as_bytes();
        let mut lo = 0usize;
        let mut hi = table.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            #[allow(clippy::indexing_slicing)] // lo <= mid < hi <= table.len().
            let (name, rule) = table[mid];
            match Self::cmp_bytes(needle, name.as_bytes()) {
                Ordering::Less => hi = mid,
                Ordering::Greater => lo = mid + 1,
                Ordering::Equal => return Some(rule),
            }
        }
        None
    }

    const RULES_BY_ID: [(&'static str, RuleId); 37] = [
        ("apostrophe-variants@1", RuleId::APOSTROPHE_VARIANTS),
        ("blank-substitutes@1", RuleId::BLANK_SUBSTITUTES),
        ("blank@1", RuleId::BLANK),
        ("controls-except-lf@1", RuleId::CONTROLS_EXCEPT_LF),
        ("controls-except-tab-lf@1", RuleId::CONTROLS_EXCEPT_TAB_LF),
        ("controls@1", RuleId::CONTROLS),
        ("cr@1", RuleId::CR),
        ("detached-marks@1", RuleId::DETACHED_MARKS),
        ("direction-embeddings@1", RuleId::DIRECTION_EMBEDDINGS),
        ("direction-isolates@1", RuleId::DIRECTION_ISOLATES),
        ("direction-marks@1", RuleId::DIRECTION_MARKS),
        ("direction-overrides@1", RuleId::DIRECTION_OVERRIDES),
        ("emoji@1", RuleId::EMOJI),
        ("excessive-marks@1", RuleId::EXCESSIVE_MARKS),
        ("hyphen-variants@1", RuleId::HYPHEN_VARIANTS),
        ("ideographic-space@1", RuleId::IDEOGRAPHIC_SPACE),
        ("invisibles@1", RuleId::INVISIBLES),
        ("latin-ligatures@1", RuleId::LATIN_LIGATURES),
        ("line-breaks@1", RuleId::LINE_BREAKS),
        ("line-end-whitespace@1", RuleId::LINE_END_WHITESPACE),
        ("mixed-script-words@1", RuleId::MIXED_SCRIPT_WORDS),
        ("non-nfc@1", RuleId::NON_NFC),
        ("nonstandard-separators@1", RuleId::NONSTANDARD_SEPARATORS),
        ("object-replacements@1", RuleId::OBJECT_REPLACEMENTS),
        ("outer-whitespace@1", RuleId::OUTER_WHITESPACE),
        ("paste-debris@1", RuleId::PASTE_DEBRIS),
        ("private-use@1", RuleId::PRIVATE_USE),
        ("repeated-spaces@1", RuleId::REPEATED_SPACES),
        ("replacement-characters@1", RuleId::REPLACEMENT_CHARACTERS),
        ("soft-hyphens@1", RuleId::SOFT_HYPHENS),
        ("source-controls@1", RuleId::SOURCE_CONTROLS),
        ("space-variants@1", RuleId::SPACE_VARIANTS),
        ("styled-alphanumerics@1", RuleId::STYLED_ALPHANUMERICS),
        ("tag-payloads@1", RuleId::TAG_PAYLOADS),
        ("unassigned@1", RuleId::UNASSIGNED),
        ("width-forms@1", RuleId::WIDTH_FORMS),
        ("word-joiners@1", RuleId::WORD_JOINERS),
    ];

    /// Look up a rule by its exact versioned ID, such as `"emoji@1"`.
    /// Bare names return `None`; use [`RuleId::resolve`] for typed inputs.
    pub const fn from_id(id: &str) -> Option<Self> {
        const _: () = {
            assert!(RuleId::RULES_BY_ID.len() == RuleId::ALL.len());
            let mut i = 1;
            while i < RuleId::RULES_BY_ID.len() {
                #[allow(clippy::indexing_slicing)]
                let ord = RuleId::cmp_bytes(
                    RuleId::RULES_BY_ID[i - 1].0.as_bytes(),
                    RuleId::RULES_BY_ID[i].0.as_bytes(),
                );
                assert!(
                    matches!(ord, Ordering::Less),
                    "RuleId::RULES_BY_ID must be strictly sorted"
                );
                i += 1;
            }
        };

        Self::lookup_sorted(&Self::RULES_BY_ID, id)
    }

    /// [`RuleId::from_id`] for a pinned string's many settings: the same table, searched with
    /// the slice comparison, which compares whole words where the const search compares bytes.
    pub(crate) fn from_exact_id(id: &str) -> Option<Self> {
        Self::RULES_BY_ID
            .binary_search_by(|&(name, _)| name.cmp(id))
            .ok()
            .and_then(|at| Self::RULES_BY_ID.get(at))
            .map(|&(_, rule)| rule)
    }

    /// Resolve a typed rule selector: an exact versioned ID such as `"emoji@1"` selects that
    /// version, and a bare family name such as `"emoji"` selects the family's latest version in
    /// this build.
    pub const fn resolve(id: &str) -> Option<Self> {
        let bytes = id.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            #[allow(clippy::indexing_slicing)] // i < bytes.len().
            if bytes[i] == b'@' {
                return Self::from_id(id);
            }
            i += 1;
        }

        const RULES_BY_FAMILY: [(&str, RuleId); 37] = [
            ("apostrophe-variants", RuleId::APOSTROPHE_VARIANTS),
            ("blank", RuleId::BLANK),
            ("blank-substitutes", RuleId::BLANK_SUBSTITUTES),
            ("controls", RuleId::CONTROLS),
            ("controls-except-lf", RuleId::CONTROLS_EXCEPT_LF),
            ("controls-except-tab-lf", RuleId::CONTROLS_EXCEPT_TAB_LF),
            ("cr", RuleId::CR),
            ("detached-marks", RuleId::DETACHED_MARKS),
            ("direction-embeddings", RuleId::DIRECTION_EMBEDDINGS),
            ("direction-isolates", RuleId::DIRECTION_ISOLATES),
            ("direction-marks", RuleId::DIRECTION_MARKS),
            ("direction-overrides", RuleId::DIRECTION_OVERRIDES),
            ("emoji", RuleId::EMOJI),
            ("excessive-marks", RuleId::EXCESSIVE_MARKS),
            ("hyphen-variants", RuleId::HYPHEN_VARIANTS),
            ("ideographic-space", RuleId::IDEOGRAPHIC_SPACE),
            ("invisibles", RuleId::INVISIBLES),
            ("latin-ligatures", RuleId::LATIN_LIGATURES),
            ("line-breaks", RuleId::LINE_BREAKS),
            ("line-end-whitespace", RuleId::LINE_END_WHITESPACE),
            ("mixed-script-words", RuleId::MIXED_SCRIPT_WORDS),
            ("non-nfc", RuleId::NON_NFC),
            ("nonstandard-separators", RuleId::NONSTANDARD_SEPARATORS),
            ("object-replacements", RuleId::OBJECT_REPLACEMENTS),
            ("outer-whitespace", RuleId::OUTER_WHITESPACE),
            ("paste-debris", RuleId::PASTE_DEBRIS),
            ("private-use", RuleId::PRIVATE_USE),
            ("repeated-spaces", RuleId::REPEATED_SPACES),
            ("replacement-characters", RuleId::REPLACEMENT_CHARACTERS),
            ("soft-hyphens", RuleId::SOFT_HYPHENS),
            ("source-controls", RuleId::SOURCE_CONTROLS),
            ("space-variants", RuleId::SPACE_VARIANTS),
            ("styled-alphanumerics", RuleId::STYLED_ALPHANUMERICS),
            ("tag-payloads", RuleId::TAG_PAYLOADS),
            ("unassigned", RuleId::UNASSIGNED),
            ("width-forms", RuleId::WIDTH_FORMS),
            ("word-joiners", RuleId::WORD_JOINERS),
        ];

        const _: () = {
            assert!(RULES_BY_FAMILY.len() == RuleId::ALL.len());
            let mut i = 1;
            while i < RULES_BY_FAMILY.len() {
                #[allow(clippy::indexing_slicing)]
                let ord = RuleId::cmp_bytes(
                    RULES_BY_FAMILY[i - 1].0.as_bytes(),
                    RULES_BY_FAMILY[i].0.as_bytes(),
                );
                assert!(
                    matches!(ord, Ordering::Less),
                    "RULES_BY_FAMILY must be strictly sorted"
                );
                i += 1;
            }
        };

        Self::lookup_sorted(&RULES_BY_FAMILY, id)
    }

    pub(crate) const fn descriptor(&self) -> &'static RuleDescriptor {
        match self.0 {
            RuleIdInner::TagPayloads => &RuleDescriptor {
                id: "tag-payloads@1",
                family: "tag-payloads",
                matcher_priority: 1,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::Emoji => &RuleDescriptor {
                id: "emoji@1",
                family: "emoji",
                matcher_priority: 2,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::DirectionOverrides => &RuleDescriptor {
                id: "direction-overrides@1",
                family: "direction-overrides",
                matcher_priority: 3,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::DirectionMarks => &RuleDescriptor {
                id: "direction-marks@1",
                family: "direction-marks",
                matcher_priority: 4,
                repair_priority: Some(4),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::Invisibles => &RuleDescriptor {
                id: "invisibles@1",
                family: "invisibles",
                matcher_priority: 5,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::Controls => &RuleDescriptor {
                id: "controls@1",
                family: "controls",
                matcher_priority: 6,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ControlsExceptTabLf => &RuleDescriptor {
                id: "controls-except-tab-lf@1",
                family: "controls-except-tab-lf",
                matcher_priority: 7,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ControlsExceptLf => &RuleDescriptor {
                id: "controls-except-lf@1",
                family: "controls-except-lf",
                matcher_priority: 8,
                repair_priority: Some(2),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: false,
            },
            RuleIdInner::StyledAlphanumerics => &RuleDescriptor {
                id: "styled-alphanumerics@1",
                family: "styled-alphanumerics",
                matcher_priority: 9,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::WidthForms => &RuleDescriptor {
                id: "width-forms@1",
                family: "width-forms",
                matcher_priority: 10,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::PrivateUse => &RuleDescriptor {
                id: "private-use@1",
                family: "private-use",
                matcher_priority: 11,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::Unassigned => &RuleDescriptor {
                id: "unassigned@1",
                family: "unassigned",
                matcher_priority: 12,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ObjectReplacements => &RuleDescriptor {
                id: "object-replacements@1",
                family: "object-replacements",
                matcher_priority: 13,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::NonNfc => &RuleDescriptor {
                id: "non-nfc@1",
                family: "non-nfc",
                matcher_priority: 14,
                repair_priority: Some(15),
                impact: Some(RepairImpact::Spelling),
                deletes_hidden: false,
            },
            RuleIdInner::Cr => &RuleDescriptor {
                id: "cr@1",
                family: "cr",
                matcher_priority: 15,
                repair_priority: Some(1),
                impact: Some(RepairImpact::Spelling),
                deletes_hidden: false,
            },
            RuleIdInner::LineBreaks => &RuleDescriptor {
                id: "line-breaks@1",
                family: "line-breaks",
                matcher_priority: 16,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::SoftHyphens => &RuleDescriptor {
                id: "soft-hyphens@1",
                family: "soft-hyphens",
                matcher_priority: 17,
                repair_priority: Some(3),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::PasteDebris => &RuleDescriptor {
                id: "paste-debris@1",
                family: "paste-debris",
                matcher_priority: 18,
                repair_priority: Some(5),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::SpaceVariants => &RuleDescriptor {
                id: "space-variants@1",
                family: "space-variants",
                matcher_priority: 19,
                repair_priority: Some(7),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: false,
            },
            RuleIdInner::HyphenVariants => &RuleDescriptor {
                id: "hyphen-variants@1",
                family: "hyphen-variants",
                matcher_priority: 20,
                repair_priority: Some(9),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: false,
            },
            RuleIdInner::NonstandardSeparators => &RuleDescriptor {
                id: "nonstandard-separators@1",
                family: "nonstandard-separators",
                matcher_priority: 21,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::LineEndWhitespace => &RuleDescriptor {
                id: "line-end-whitespace@1",
                family: "line-end-whitespace",
                matcher_priority: 22,
                repair_priority: Some(10),
                impact: Some(RepairImpact::DiscardedWhitespace),
                deletes_hidden: false,
            },
            RuleIdInner::OuterWhitespace => &RuleDescriptor {
                id: "outer-whitespace@1",
                family: "outer-whitespace",
                matcher_priority: 23,
                repair_priority: Some(11),
                impact: Some(RepairImpact::DiscardedWhitespace),
                deletes_hidden: false,
            },
            RuleIdInner::RepeatedSpaces => &RuleDescriptor {
                id: "repeated-spaces@1",
                family: "repeated-spaces",
                matcher_priority: 24,
                repair_priority: Some(12),
                impact: Some(RepairImpact::DiscardedWhitespace),
                deletes_hidden: false,
            },
            RuleIdInner::DetachedMarks => &RuleDescriptor {
                id: "detached-marks@1",
                family: "detached-marks",
                matcher_priority: 25,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ExcessiveMarks => &RuleDescriptor {
                id: "excessive-marks@1",
                family: "excessive-marks",
                matcher_priority: 26,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::Blank => &RuleDescriptor {
                id: "blank@1",
                family: "blank",
                matcher_priority: 27,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::BlankSubstitutes => &RuleDescriptor {
                id: "blank-substitutes@1",
                family: "blank-substitutes",
                matcher_priority: 28,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::MixedScriptWords => &RuleDescriptor {
                id: "mixed-script-words@1",
                family: "mixed-script-words",
                matcher_priority: 30,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::LatinLigatures => &RuleDescriptor {
                id: "latin-ligatures@1",
                family: "latin-ligatures",
                matcher_priority: 31,
                repair_priority: Some(13),
                impact: Some(RepairImpact::Spelling),
                deletes_hidden: false,
            },
            RuleIdInner::WordJoiners => &RuleDescriptor {
                id: "word-joiners@1",
                family: "word-joiners",
                matcher_priority: 32,
                repair_priority: Some(6),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: true,
            },
            RuleIdInner::SourceControls => &RuleDescriptor {
                id: "source-controls@1",
                family: "source-controls",
                matcher_priority: 33,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ReplacementCharacters => &RuleDescriptor {
                id: "replacement-characters@1",
                family: "replacement-characters",
                matcher_priority: 34,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::ApostropheVariants => &RuleDescriptor {
                id: "apostrophe-variants@1",
                family: "apostrophe-variants",
                matcher_priority: 35,
                repair_priority: Some(14),
                impact: Some(RepairImpact::Spelling),
                deletes_hidden: false,
            },
            RuleIdInner::IdeographicSpace => &RuleDescriptor {
                id: "ideographic-space@1",
                family: "ideographic-space",
                matcher_priority: 36,
                repair_priority: Some(8),
                impact: Some(RepairImpact::Layout),
                deletes_hidden: false,
            },
            RuleIdInner::DirectionIsolates => &RuleDescriptor {
                id: "direction-isolates@1",
                family: "direction-isolates",
                matcher_priority: 37,
                repair_priority: None,
                impact: None,
                deletes_hidden: false,
            },
            RuleIdInner::DirectionEmbeddings => &RuleDescriptor {
                id: "direction-embeddings@1",
                family: "direction-embeddings",
                matcher_priority: 38,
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
    /// `core` matcher priority of the repertoire guard: immediately before
    /// `mixed-script-words`.
    pub(crate) const REPERTOIRE_MATCHER_PRIORITY: u16 =
        RuleId::MIXED_SCRIPT_WORDS.matcher_priority() - 1;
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

    // Catalogues far wider than today's 37 rules and 4 packs, and than the 32 rules and 8 packs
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

    /// The helper module compares ASCII byte slices lexicographically in `const fn`.
    #[test]
    fn descriptors_name_their_rule_and_give_every_repair_an_impact() {
        for &id in RuleId::ALL {
            let descriptor = id.descriptor();
            assert_eq!(RuleId::from_id(descriptor.id), Some(id));
            assert_eq!(RuleId::resolve(descriptor.id), Some(id));
            assert_eq!(RuleId::resolve(descriptor.family), Some(id));
            assert_eq!(RuleId::from_id(descriptor.family), None);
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
                RuleId::DIRECTION_MARKS,
                RuleId::PASTE_DEBRIS,
                RuleId::SOFT_HYPHENS,
                RuleId::WORD_JOINERS,
            ]
        );
        let edition = crate::Edition::U18;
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
