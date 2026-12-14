#![forbid(unsafe_code)]

//! Metered Unicode normalization, grapheme segmentation and property lookups.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

pub mod emoji;
mod generated_properties;
pub mod grapheme;
pub mod normalization;

pub use generated_properties::{
    CLASS_BIDI_CONTROL, CLASS_CANCEL_TAG, CLASS_CC, CLASS_CF, CLASS_CN, CLASS_CO,
    CLASS_DEFAULT_IGNORABLE_CODE_POINT, CLASS_JOIN_CONTROL, CLASS_LANGUAGE_TAG,
    CLASS_NONCHARACTER_CODE_POINT, CLASS_TAG_PAYLOAD, CLASS_VARIATION_SELECTOR, CLASS_WHITE_SPACE,
};

/// Unicode Character Database release used by the generated tables.
pub const UNICODE_VERSION: &str = Edition::U18_0_2026.unicode_version();
/// Unicode Emoji release used by the generated tables.
pub const EMOJI_VERSION: &str = Edition::U18_0_2026.emoji_version();
/// CLDR release used for flag tag identifiers.
pub const CLDR_VERSION: &str = Edition::U18_0_2026.cldr_version();

/// Opaque handle for a concrete Unicode script within an [`Edition`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Script(u16);

impl Script {
    pub(crate) const fn from_bit(bit: u16) -> Self {
        Self(bit)
    }
}

/// Opaque set of concrete Unicode scripts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptSet([u64; 3]);

impl ScriptSet {
    /// An empty script set.
    pub const EMPTY: Self = Self([0; 3]);

    pub(crate) const fn from_raw(words: [u64; 3]) -> Self {
        Self(words)
    }

    /// A set containing only `script`.
    pub const fn singleton(script: Script) -> Self {
        let bit = script.0;
        if bit < 64 {
            Self([1u64 << bit, 0, 0])
        } else if bit < 128 {
            Self([0, 1u64 << (bit - 64), 0])
        } else if bit < 192 {
            Self([0, 0, 1u64 << (bit - 128)])
        } else {
            Self([0; 3])
        }
    }

    /// Build a set from a slice of script handles.
    pub const fn from_scripts(scripts: &[Script]) -> Self {
        let mut set = Self::EMPTY;
        let mut rest = scripts;
        while let [script, tail @ ..] = rest {
            set = set.insert(*script);
            rest = tail;
        }
        set
    }

    /// Whether the set contains no concrete scripts.
    pub const fn is_empty(self) -> bool {
        let [a, b, c] = self.0;
        (a | b | c) == 0
    }

    /// Whether `script` is present in `self`.
    pub const fn contains(self, script: Script) -> bool {
        self.intersects(Self::singleton(script))
    }

    /// Whether `self` and `other` share at least one script.
    pub const fn intersects(self, other: Self) -> bool {
        !self.intersection(other).is_empty()
    }

    /// Whether every script in `self` is also in `other`.
    pub const fn is_subset_of(self, other: Self) -> bool {
        self.difference(other).is_empty()
    }

    /// Return the union of `self` and `other`.
    pub const fn union(self, other: Self) -> Self {
        let [a0, a1, a2] = self.0;
        let [b0, b1, b2] = other.0;
        Self([a0 | b0, a1 | b1, a2 | b2])
    }

    /// Return the intersection of `self` and `other`.
    pub const fn intersection(self, other: Self) -> Self {
        let [a0, a1, a2] = self.0;
        let [b0, b1, b2] = other.0;
        Self([a0 & b0, a1 & b1, a2 & b2])
    }

    /// Return the scripts in `self` that are not in `other`.
    pub const fn difference(self, other: Self) -> Self {
        let [a0, a1, a2] = self.0;
        let [b0, b1, b2] = other.0;
        Self([a0 & !b0, a1 & !b1, a2 & !b2])
    }

    /// Return a set containing all scripts in `self` plus `script`.
    pub const fn insert(self, script: Script) -> Self {
        self.union(Self::singleton(script))
    }
}

const fn cmp_bytes(mut a: &[u8], mut b: &[u8]) -> Ordering {
    while let ([fa, ra @ ..], [fb, rb @ ..]) = (a, b) {
        if *fa < *fb {
            return Ordering::Less;
        }
        if *fa > *fb {
            return Ordering::Greater;
        }
        a = ra;
        b = rb;
    }
    if a.len() < b.len() {
        Ordering::Less
    } else if a.len() > b.len() {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

pub(crate) struct EditionBackend {
    pub id: &'static str,
    pub digest: &'static str,
    pub manifest_json: &'static str,
    pub unicode_version: &'static str,
    pub emoji_version: &'static str,
    pub cldr_version: &'static str,
    pub scalar_classes: &'static [(u32, u32, u16)],
    pub marks: &'static [(u32, u32, bool)],
    pub script_names: &'static [(&'static str, Script)],
    pub letter_scripts: &'static [(u32, u32, Option<ScriptSet>)],
    pub joining_type: &'static [(u32, u32, JoiningType)],
    pub flag_ids: &'static [&'static str],
    pub grapheme_break: &'static [(u32, u32, u8)],
    pub indic_conjunct_break: &'static [(u32, u32, u8)],
    pub extended_pictographic: &'static [(u32, u32, u8)],
    pub nfc_not_yes: &'static [(u32, u32, u8)],
    pub canonical_combining_class: &'static [(u32, u8)],
    pub canonical_decomposition: &'static [(u32, u32, u8)],
    pub canonical_decomposition_chars: &'static [u32],
    pub composition: &'static [(u32, u32, u32)],
    pub modern_hangul_lead: fn(char) -> bool,
    pub compose_hangul: fn(char, char) -> Result<Option<char>, normalization::NormalizationError>,
    pub decompose_hangul: fn(char) -> Option<([u32; 3], usize)>,
    pub emoji_nodes: &'static [(usize, usize, u8, u8)],
    pub emoji_edges: &'static [(u32, usize)],
    pub text_presentation: &'static [u32],
}

static U18_0_2026_BACKEND: EditionBackend = EditionBackend {
    id: generated_properties::EDITION_ID,
    digest: generated_properties::EDITION_DIGEST,
    manifest_json: generated_properties::EDITION_MANIFEST_JSON,
    unicode_version: "18.0.0",
    emoji_version: "18.0",
    cldr_version: "49",
    scalar_classes: generated_properties::SCALAR_CLASSES,
    marks: generated_properties::MARKS,
    script_names: generated_properties::SCRIPT_NAMES,
    letter_scripts: generated_properties::LETTER_SCRIPTS,
    joining_type: generated_properties::JOINING_TYPE,
    flag_ids: generated_properties::FLAG_IDS,
    grapheme_break: generated_properties::GRAPHEME_BREAK,
    indic_conjunct_break: generated_properties::INDIC_CONJUNCT_BREAK,
    extended_pictographic: generated_properties::EXTENDED_PICTOGRAPHIC,
    nfc_not_yes: generated_properties::NFC_NOT_YES,
    canonical_combining_class: normalization::tables::CANONICAL_COMBINING_CLASS,
    canonical_decomposition: normalization::tables::CANONICAL_DECOMPOSITION,
    canonical_decomposition_chars: normalization::tables::CANONICAL_DECOMPOSITION_CHARS,
    composition: normalization::tables::COMPOSITION,
    modern_hangul_lead: normalization::tables::unicode_modern_hangul_lead,
    compose_hangul: normalization::tables::unicode_compose_hangul,
    decompose_hangul: normalization::tables::unicode_decompose_hangul,
    emoji_nodes: generated_properties::EMOJI_NODES,
    emoji_edges: generated_properties::EMOJI_EDGES,
    text_presentation: generated_properties::TEXT_PRESENTATION,
};

/// Handle selecting a pinned Unicode, Emoji and CLDR data and algorithm edition.
#[derive(Clone, Copy)]
pub struct Edition {
    pub(crate) backend: &'static EditionBackend,
}

impl fmt::Debug for Edition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Edition")
            .field("id", &self.id())
            .field("digest", &self.digest())
            .finish()
    }
}

impl PartialEq for Edition {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Edition {}

impl Hash for Edition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

impl Edition {
    /// Pinned Unicode 18.0.0 / Emoji 18.0 / CLDR 49 edition (`u18.0.0-e18.0-cldr49-r1`).
    pub const U18_0_2026: Self = Self {
        backend: &U18_0_2026_BACKEND,
    };

    /// Newest edition supported by this build of `bounded-unicode`.
    pub const LATEST: Self = Self::U18_0_2026;

    /// All compiled-in editions supported by this build.
    pub const SUPPORTED: &'static [Self] = &[Self::U18_0_2026];

    /// Look up a supported edition by its canonical edition ID.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::SUPPORTED
            .iter()
            .copied()
            .find(|edition| edition.id() == id)
    }

    /// Canonical edition identifier string.
    pub const fn id(&self) -> &'static str {
        self.backend.id
    }

    /// Domain-separated SHA-256 hex digest of the canonical edition manifest.
    pub const fn digest(&self) -> &'static str {
        self.backend.digest
    }

    /// Canonical JCS JSON manifest for this edition.
    pub const fn manifest_json(&self) -> &'static str {
        self.backend.manifest_json
    }

    /// Unicode Character Database release version for this edition.
    pub const fn unicode_version(&self) -> &'static str {
        self.backend.unicode_version
    }

    /// Unicode Emoji release version for this edition.
    pub const fn emoji_version(&self) -> &'static str {
        self.backend.emoji_version
    }

    /// CLDR release version for this edition.
    pub const fn cldr_version(&self) -> &'static str {
        self.backend.cldr_version
    }

    /// Return the available general category and binary property flags under this edition.
    pub fn scalar_classes(&self, scalar: char) -> u16 {
        range_value(self.backend.scalar_classes, scalar)
    }

    /// Whether `scalar` is a combining mark (`Mn`, `Mc` or `Me`) under this edition.
    pub fn is_mark(&self, scalar: char) -> bool {
        range_value(self.backend.marks, scalar)
    }

    /// Look up a concrete script handle by its UCD short script name (for example `"Latn"`).
    pub const fn script_from_name(&self, name: &str) -> Option<Script> {
        let mut entries = self.backend.script_names;
        while !entries.is_empty() {
            let mid = entries.len() / 2;
            let (left, right) = entries.split_at(mid);
            let Some((entry, rest)) = right.split_first() else {
                break;
            };
            match cmp_bytes(entry.0.as_bytes(), name.as_bytes()) {
                Ordering::Equal => return Some(entry.1),
                Ordering::Less => entries = rest,
                Ordering::Greater => entries = left,
            }
        }
        None
    }

    /// Build a [`ScriptSet`] from a slice of UCD short script names under this edition.
    /// Returns `None` if any name is not a concrete script in this edition.
    pub const fn script_set_from_names(&self, names: &[&str]) -> Option<ScriptSet> {
        let mut set = ScriptSet::EMPTY;
        let mut rest = names;
        while let [name, tail @ ..] = rest {
            match self.script_from_name(name) {
                Some(script) => set = set.insert(script),
                None => return None,
            }
            rest = tail;
        }
        Some(set)
    }

    /// Effective scripts for a letter, excluding Common and Inherited, under this edition.
    pub fn letter_scripts(&self, scalar: char) -> Option<ScriptSet> {
        range_value(self.backend.letter_scripts, scalar)
    }

    /// Joining type of `scalar` under this edition.
    pub fn joining_type(&self, scalar: char) -> JoiningType {
        range_value(self.backend.joining_type, scalar)
    }

    /// Whether `id` is a valid CLDR Annex C flag tag payload under this edition.
    pub fn is_flag_id(&self, id: &str) -> bool {
        self.backend.flag_ids.binary_search(&id).is_ok()
    }

    /// Create a grapheme-boundary scanner for this edition.
    pub const fn grapheme_boundaries(&self) -> grapheme::Boundaries {
        grapheme::Boundaries::for_edition(*self)
    }

    /// Visit extended grapheme clusters in `text` under this edition.
    pub fn grapheme_clusters<A: Accounting, E: From<A::Error>>(
        &self,
        text: &str,
        closed: bool,
        work: &mut A,
        visit: impl FnMut(usize, &str, &mut A) -> Result<(), E>,
    ) -> Result<(), E>
    where
        A::Error: From<grapheme::InvalidCluster>,
    {
        grapheme::clusters_for_edition(*self, text, closed, work, visit)
    }

    /// Visit segments of `text` that change under NFC normalization in this edition.
    pub fn normalization_changes<A: Accounting>(
        &self,
        text: &str,
        closed: bool,
        work: &mut A,
        visit: impl FnMut(usize, &str, &[char], usize, &mut A) -> Result<(), A::Error>,
    ) -> Result<(), A::Error>
    where
        A::Error: From<normalization::NormalizationError>,
    {
        normalization::changes_for_edition(*self, text, closed, work, visit)
    }

    /// Normalize `input` to NFC scalar values under this edition.
    pub fn nfc_scalars<A: Accounting>(
        &self,
        input: &str,
        work: &mut A,
    ) -> Result<Vec<char>, A::Error>
    where
        A::Error: From<normalization::NormalizationError>,
    {
        normalization::nfc_scalars_for_edition(*self, input, work)
    }

    /// Canonical combining class (`ccc`) of `scalar` under this edition.
    pub fn combining_class(&self, scalar: char) -> u8 {
        normalization::tables::combining_class_in(self.backend, scalar)
    }

    /// Canonical decomposition scalar values of `scalar` under this edition, if any.
    pub fn decomposition_values(
        &self,
        scalar: char,
    ) -> Result<Option<&'static [u32]>, normalization::NormalizationError> {
        normalization::tables::decomposition_values_for_scalar_in(self.backend, scalar)
    }

    /// Whether `scalar` is a modern Hangul leading jamo under this edition.
    pub fn modern_hangul_lead(&self, scalar: char) -> bool {
        (self.backend.modern_hangul_lead)(scalar)
    }

    /// Algorithmically compose a Hangul pair under this edition, if applicable.
    pub fn compose_hangul(
        &self,
        first: char,
        second: char,
    ) -> Result<Option<char>, normalization::NormalizationError> {
        (self.backend.compose_hangul)(first, second)
    }

    /// Advance the emoji trie from `node` on `scalar` under this edition.
    pub fn emoji_edge(&self, node: usize, scalar: char) -> Option<usize> {
        emoji::edge_in(self.backend, node, scalar)
    }

    /// Facts about the emoji sequence ending at `node` under this edition.
    pub fn emoji_facts(&self, node: usize) -> emoji::SequenceFacts {
        emoji::facts_in(self.backend, node)
    }

    /// Union of facts for sequences extending `node` under this edition.
    pub fn emoji_continuation_facts(&self, node: usize) -> emoji::SequenceFacts {
        emoji::continuation_facts_in(self.backend, node)
    }

    /// Whether `scalar` followed by U+FE0E is a registered text-presentation pair under this edition.
    pub fn text_presentation_base(&self, scalar: char) -> bool {
        emoji::text_presentation_base_in(self.backend, scalar)
    }
}

/// Caller-supplied accounting for Unicode processing.
pub trait Accounting {
    type Error;

    fn charge(&mut self, steps: usize) -> Result<(), Self::Error>;
    fn record_reads(&mut self, units: usize);
    fn next_char_index(
        &mut self,
        chars: &mut std::str::CharIndices<'_>,
    ) -> Result<Option<(usize, char)>, Self::Error>;
    fn next_entry<'a, T>(
        &mut self,
        entries: &mut std::slice::Iter<'a, T>,
    ) -> Result<Option<&'a T>, Self::Error>;
}

/// Return the available general category and binary property flags.
pub fn scalar_classes(scalar: char) -> u16 {
    Edition::U18_0_2026.scalar_classes(scalar)
}

pub fn is_mark(scalar: char) -> bool {
    Edition::U18_0_2026.is_mark(scalar)
}

/// Effective scripts for a letter, excluding Common and Inherited.
/// Nonletters return `None`. A Common or Inherited letter can have an empty set.
pub fn letter_scripts(scalar: char) -> Option<ScriptSet> {
    Edition::U18_0_2026.letter_scripts(scalar)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum JoiningType {
    #[default]
    NonJoining,
    JoinCausing,
    Dual,
    Left,
    Right,
    Transparent,
}

pub fn joining_type(scalar: char) -> JoiningType {
    Edition::U18_0_2026.joining_type(scalar)
}

pub fn is_flag_id(id: &str) -> bool {
    Edition::U18_0_2026.is_flag_id(id)
}

pub fn range_value<T: Copy + Default>(table: &[(u32, u32, T)], scalar: char) -> T {
    let cp = u32::from(scalar);
    let next = table.partition_point(|&(start, _, _)| start <= cp);
    next.checked_sub(1)
        .and_then(|i| table.get(i))
        .filter(|&&(_, end, _)| cp <= end)
        .map_or_else(T::default, |&(_, _, value)| value)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::collections::HashSet;

    use super::*;
    use crate::emoji::SequenceFacts;
    use crate::grapheme::InvalidCluster;
    use crate::normalization::NormalizationError;

    #[derive(Debug)]
    enum TestError {
        Normalization,
        Cluster,
    }

    impl From<NormalizationError> for TestError {
        fn from(_: NormalizationError) -> Self {
            Self::Normalization
        }
    }

    impl From<InvalidCluster> for TestError {
        fn from(_: InvalidCluster) -> Self {
            Self::Cluster
        }
    }

    struct TestAccounting;

    impl Accounting for TestAccounting {
        type Error = TestError;

        fn charge(&mut self, _steps: usize) -> Result<(), Self::Error> {
            Ok(())
        }

        fn record_reads(&mut self, _units: usize) {}

        fn next_char_index(
            &mut self,
            chars: &mut std::str::CharIndices<'_>,
        ) -> Result<Option<(usize, char)>, Self::Error> {
            Ok(chars.next())
        }

        fn next_entry<'a, T>(
            &mut self,
            entries: &mut std::slice::Iter<'a, T>,
        ) -> Result<Option<&'a T>, Self::Error> {
            Ok(entries.next())
        }
    }

    fn test_modern_hangul_lead(ch: char) -> bool {
        ch == 'H'
    }

    fn test_compose_hangul(first: char, second: char) -> Result<Option<char>, NormalizationError> {
        if first == 'H' && second == 'V' {
            Ok(Some('K'))
        } else {
            Ok(None)
        }
    }

    fn test_decompose_hangul(ch: char) -> Option<([u32; 3], usize)> {
        if ch == 'L' {
            Some(([u32::from('H'), u32::from('V'), 0], 2))
        } else {
            None
        }
    }

    static TEST_SCALAR_CLASSES: &[(u32, u32, u16)] = &[(0x41, 0x41, CLASS_WHITE_SPACE)];
    static TEST_MARKS: &[(u32, u32, bool)] = &[(0x5A, 0x5A, true)];
    static TEST_SCRIPT_NAMES: &[(&str, Script)] = &[
        ("TestA", Script::from_bit(4)),
        ("TestB", Script::from_bit(5)),
    ];
    static TEST_LETTER_SCRIPTS: &[(u32, u32, Option<ScriptSet>)] = &[
        (0x31, 0x31, Some(ScriptSet::from_raw([0x20, 0, 0]))),
        (0x41, 0x41, Some(ScriptSet::from_raw([0x10, 0, 0]))),
    ];
    static TEST_JOINING_TYPE: &[(u32, u32, JoiningType)] = &[(0x41, 0x41, JoiningType::Dual)];
    static TEST_FLAG_IDS: &[&str] = &["zz01", "zz99"];

    // Grapheme Break indices:
    // 3 = Control, 9 = Extend, 10 = ZWJ, 12 = Prepend, 13 = Regional_Indicator
    static TEST_GRAPHEME_BREAK: &[(u32, u32, u8)] = &[
        (0x41, 0x41, 9),  // 'A': Extend
        (0x42, 0x42, 12), // 'B': Prepend
        (0x43, 0x43, 3),  // 'C': Control
        (0x50, 0x50, 10), // 'P': ZWJ
        (0x51, 0x51, 13), // 'Q': Regional_Indicator
    ];
    static TEST_INDIC_CONJUNCT_BREAK: &[(u32, u32, u8)] = &[
        (0x58, 0x58, 1), // 'X': Linker
        (0x59, 0x59, 3), // 'Y': Consonant
    ];
    static TEST_EXTENDED_PICTOGRAPHIC: &[(u32, u32, u8)] = &[
        (0x45, 0x45, 1), // 'E': Extended_Pictographic
    ];

    static TEST_NFC_NOT_YES: &[(u32, u32, u8)] = &[
        (0x41, 0x41, 1), // 'A'
        (0x42, 0x42, 1), // 'B'
        (0x43, 0x43, 1), // 'C'
        (0x4C, 0x4C, 1), // 'L'
    ];
    static TEST_COMBINING_CLASS: &[(u32, u8)] = &[
        (0x42, 220), // 'B'
        (0x43, 230), // 'C'
    ];
    static TEST_DECOMPOSITION: &[(u32, u32, u8)] = &[
        (0x41, 0, 3), // 'A' -> ['D', 'C', 'B']
    ];
    static TEST_DECOMPOSITION_CHARS: &[u32] = &[0x44, 0x43, 0x42];
    static TEST_COMPOSITION: &[(u32, u32, u32)] = &[
        (0x44, 0x42, 0x45), // 'D' + 'B' -> 'E'
    ];

    static TEST_EMOJI_NODES: &[(usize, usize, u8, u8)] = &[
        (
            0,
            1,
            0,
            generated_properties::EMOJI_RGI | generated_properties::EMOJI_FULLY_QUALIFIED,
        ),
        (
            1,
            2,
            generated_properties::EMOJI_RGI,
            generated_properties::EMOJI_FULLY_QUALIFIED,
        ),
        (2, 2, generated_properties::EMOJI_FULLY_QUALIFIED, 0),
    ];
    static TEST_EMOJI_EDGES: &[(u32, usize)] = &[(0x78, 1), (0x79, 2)];
    static TEST_TEXT_PRESENTATION: &[u32] = &[0x7A];

    static TEST_EDITION_BACKEND: EditionBackend = EditionBackend {
        id: "u99.0.0-e99.0-cldr99-r1",
        digest: "0000000000000000000000000000000000000000000000000000000000000001",
        manifest_json: "{\"id\":\"u99.0.0-e99.0-cldr99-r1\",\"manifest_schema\":1}",
        unicode_version: "99.0.0",
        emoji_version: "99.0",
        cldr_version: "99",
        scalar_classes: TEST_SCALAR_CLASSES,
        marks: TEST_MARKS,
        script_names: TEST_SCRIPT_NAMES,
        letter_scripts: TEST_LETTER_SCRIPTS,
        joining_type: TEST_JOINING_TYPE,
        flag_ids: TEST_FLAG_IDS,
        grapheme_break: TEST_GRAPHEME_BREAK,
        indic_conjunct_break: TEST_INDIC_CONJUNCT_BREAK,
        extended_pictographic: TEST_EXTENDED_PICTOGRAPHIC,
        nfc_not_yes: TEST_NFC_NOT_YES,
        canonical_combining_class: TEST_COMBINING_CLASS,
        canonical_decomposition: TEST_DECOMPOSITION,
        canonical_decomposition_chars: TEST_DECOMPOSITION_CHARS,
        composition: TEST_COMPOSITION,
        modern_hangul_lead: test_modern_hangul_lead,
        compose_hangul: test_compose_hangul,
        decompose_hangul: test_decompose_hangul,
        emoji_nodes: TEST_EMOJI_NODES,
        emoji_edges: TEST_EMOJI_EDGES,
        text_presentation: TEST_TEXT_PRESENTATION,
    };

    const TEST_EDITION: Edition = Edition {
        backend: &TEST_EDITION_BACKEND,
    };

    #[test]
    fn u18_edition_identity_and_digest_parity() {
        let edition = Edition::U18_0_2026;
        assert_eq!(Edition::LATEST, edition);
        assert_eq!(Edition::SUPPORTED, &[edition]);
        assert_eq!(Edition::from_id("u18.0.0-e18.0-cldr49-r1"), Some(edition));
        assert_eq!(Edition::from_id("u99.0.0-e99.0-cldr99-r1"), None);

        assert_eq!(edition.id(), "u18.0.0-e18.0-cldr49-r1");
        assert_eq!(
            edition.digest(),
            "8b6d8c1471955b8c0d0138b8fff0c732dbc92035ad9e64a31549d317ae857fe7"
        );
        assert_eq!(edition.unicode_version(), "18.0.0");
        assert_eq!(edition.emoji_version(), "18.0");
        assert_eq!(edition.cldr_version(), "49");
        assert!(edition.manifest_json().starts_with("{\"algorithms\":"));
        assert!(edition.manifest_json().ends_with(
            ",\"id\":\"u18.0.0-e18.0-cldr49-r1\",\"manifest_schema\":1,\"unicode\":\"18.0.0\"}"
        ));
    }

    #[test]
    fn edition_trait_contracts_and_metadata_for_test_edition() {
        assert_ne!(TEST_EDITION, Edition::U18_0_2026);
        let mut set = HashSet::new();
        set.insert(Edition::U18_0_2026);
        set.insert(TEST_EDITION);
        assert_eq!(set.len(), 2);

        assert_eq!(TEST_EDITION.id(), "u99.0.0-e99.0-cldr99-r1");
        assert_eq!(
            TEST_EDITION.digest(),
            "0000000000000000000000000000000000000000000000000000000000000001"
        );
        assert_eq!(
            TEST_EDITION.manifest_json(),
            "{\"id\":\"u99.0.0-e99.0-cldr99-r1\",\"manifest_schema\":1}"
        );
        assert_eq!(TEST_EDITION.unicode_version(), "99.0.0");
        assert_eq!(TEST_EDITION.emoji_version(), "99.0");
        assert_eq!(TEST_EDITION.cldr_version(), "99");
        assert!(format!("{TEST_EDITION:?}").contains("u99.0.0-e99.0-cldr99-r1"));
    }

    #[test]
    fn dispatches_properties_through_edition_backend() {
        assert_eq!(TEST_EDITION.scalar_classes('A'), CLASS_WHITE_SPACE);
        assert_eq!(TEST_EDITION.scalar_classes(' '), 0);
        assert_eq!(Edition::U18_0_2026.scalar_classes('A'), 0);
        assert_eq!(Edition::U18_0_2026.scalar_classes(' '), CLASS_WHITE_SPACE);

        assert!(TEST_EDITION.is_mark('Z'));
        assert!(!TEST_EDITION.is_mark('\u{0301}'));
        assert!(!Edition::U18_0_2026.is_mark('Z'));
        assert!(Edition::U18_0_2026.is_mark('\u{0301}'));

        let test_a = TEST_EDITION.script_from_name("TestA").unwrap();
        let test_b = TEST_EDITION.script_from_name("TestB").unwrap();
        assert_eq!(TEST_EDITION.script_from_name("Latn"), None);
        assert_eq!(
            TEST_EDITION.letter_scripts('A'),
            Some(ScriptSet::singleton(test_a))
        );
        assert_eq!(
            TEST_EDITION.letter_scripts('1'),
            Some(ScriptSet::singleton(test_b))
        );
        assert_eq!(TEST_EDITION.letter_scripts('a'), None);
        assert_ne!(
            Edition::U18_0_2026.letter_scripts('A'),
            TEST_EDITION.letter_scripts('A')
        );
        assert_eq!(Edition::U18_0_2026.letter_scripts('1'), None);

        assert_eq!(TEST_EDITION.joining_type('A'), JoiningType::Dual);
        assert_eq!(
            TEST_EDITION.joining_type('\u{0628}'),
            JoiningType::NonJoining
        );
        assert_eq!(
            Edition::U18_0_2026.joining_type('A'),
            JoiningType::NonJoining
        );
        assert_eq!(
            Edition::U18_0_2026.joining_type('\u{0628}'),
            JoiningType::Dual
        );

        assert!(TEST_EDITION.is_flag_id("zz01"));
        assert!(!TEST_EDITION.is_flag_id("usca"));
        assert!(!Edition::U18_0_2026.is_flag_id("zz01"));
        assert!(Edition::U18_0_2026.is_flag_id("usca"));
    }

    #[test]
    fn dispatches_grapheme_boundaries_through_edition_backend() {
        let collect_starts = |edition: Edition, text: &str| -> Vec<bool> {
            let mut b = grapheme::Boundaries::for_edition(edition);
            text.chars().map(|c| b.starts_cluster(c)).collect()
        };
        let collect_clusters = |edition: Edition, text: &str| -> Vec<String> {
            let mut out = Vec::new();
            edition
                .grapheme_clusters(text, true, &mut TestAccounting, |_, cluster, _| {
                    out.push(cluster.to_owned());
                    Ok::<(), TestError>(())
                })
                .unwrap();
            out
        };

        // Prepend ('B') + Extend ('A') stays one cluster in TEST_EDITION, splits in U18.
        assert_eq!(collect_starts(TEST_EDITION, "BA"), vec![true, false]);
        assert_eq!(collect_starts(Edition::U18_0_2026, "BA"), vec![true, true]);
        assert_eq!(collect_clusters(TEST_EDITION, "BAC"), vec!["BA", "C"]);
        assert_eq!(
            collect_clusters(Edition::U18_0_2026, "BAC"),
            vec!["B", "A", "C"]
        );

        // GB9c Indic conjunct: Linker ('X') + Consonant ('Y') in TEST_EDITION.
        assert_eq!(collect_clusters(TEST_EDITION, "XY"), vec!["XY"]);
        assert_eq!(collect_clusters(Edition::U18_0_2026, "XY"), vec!["X", "Y"]);

        // GB11 Extended_Pictographic ('E') + ZWJ ('P') + Extended_Pictographic ('E') in TEST_EDITION.
        assert_eq!(collect_clusters(TEST_EDITION, "EPE"), vec!["EPE"]);
        assert_eq!(
            collect_clusters(Edition::U18_0_2026, "EPE"),
            vec!["E", "P", "E"]
        );

        // GB12-13 Regional Indicators ('Q') pair in TEST_EDITION.
        assert_eq!(collect_clusters(TEST_EDITION, "QQQ"), vec!["QQ", "Q"]);
        assert_eq!(
            collect_clusters(Edition::U18_0_2026, "QQQ"),
            vec!["Q", "Q", "Q"]
        );

        // grapheme_boundaries() helper and Boundaries::new() default.
        let mut b_latest = Edition::LATEST.grapheme_boundaries();
        let mut b_default = grapheme::Boundaries::new();
        assert_eq!(b_latest.starts_cluster('B'), b_default.starts_cluster('B'));
        assert_eq!(b_latest.starts_cluster('A'), b_default.starts_cluster('A'));
    }

    #[test]
    fn dispatches_normalization_through_edition_backend() {
        let changes_for = |edition: Edition, text: &str| -> Vec<(usize, String, String)> {
            let mut out = Vec::new();
            edition
                .normalization_changes(
                    text,
                    true,
                    &mut TestAccounting,
                    |offset, orig, nfc, _, _| {
                        out.push((offset, orig.to_owned(), nfc.iter().collect()));
                        Ok(())
                    },
                )
                .unwrap();
            out
        };

        assert_eq!(TEST_EDITION.combining_class('B'), 220);
        assert_eq!(TEST_EDITION.combining_class('C'), 230);
        assert_eq!(TEST_EDITION.combining_class('\u{0301}'), 0);
        assert_eq!(Edition::U18_0_2026.combining_class('\u{0301}'), 230);

        assert_eq!(
            TEST_EDITION.decomposition_values('A').unwrap(),
            Some(&[0x44, 0x43, 0x42][..])
        );
        assert_eq!(TEST_EDITION.decomposition_values('\u{00E9}').unwrap(), None);
        assert_eq!(Edition::U18_0_2026.decomposition_values('A').unwrap(), None);
        assert_eq!(
            Edition::U18_0_2026
                .decomposition_values('\u{00E9}')
                .unwrap(),
            Some(&[0x65, 0x301][..])
        );

        assert!(TEST_EDITION.modern_hangul_lead('H'));
        assert!(!TEST_EDITION.modern_hangul_lead('\u{1100}'));
        assert!(Edition::U18_0_2026.modern_hangul_lead('\u{1100}'));
        assert!(!Edition::U18_0_2026.modern_hangul_lead('H'));

        assert_eq!(TEST_EDITION.compose_hangul('H', 'V').unwrap(), Some('K'));
        assert_eq!(
            TEST_EDITION.compose_hangul('\u{1100}', '\u{1161}').unwrap(),
            None
        );
        assert_eq!(
            Edition::U18_0_2026
                .compose_hangul('\u{1100}', '\u{1161}')
                .unwrap(),
            Some('\u{AC00}')
        );

        // End-to-end normalization_changes:
        // 'A' decomposes to ['D', 'C'(230), 'B'(220)], reorders to ['D', 'B', 'C'],
        // then composes 'D'+'B' -> 'E', producing "EC".
        // 'L' decomposes via Hangul to ['H', 'V'] and composes back to 'K'.
        assert_eq!(
            changes_for(TEST_EDITION, "A"),
            vec![(0, "A".to_owned(), "EC".to_owned())]
        );
        assert_eq!(
            changes_for(TEST_EDITION, "L"),
            vec![(0, "L".to_owned(), "K".to_owned())]
        );
        assert_eq!(
            changes_for(TEST_EDITION, "xALe\u{0301}"),
            vec![(0, "xAL".to_owned(), "xECK".to_owned())]
        );
        assert_eq!(
            changes_for(Edition::U18_0_2026, "xALe\u{0301}"),
            vec![(3, "e\u{0301}".to_owned(), "\u{00E9}".to_owned())]
        );

        let nfc: String = TEST_EDITION
            .nfc_scalars("AL", &mut TestAccounting)
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(nfc, "ECK");
    }

    #[test]
    fn dispatches_emoji_through_edition_backend() {
        let node1 = TEST_EDITION.emoji_edge(0, 'x').unwrap();
        assert_eq!(node1, 1);
        assert!(
            TEST_EDITION
                .emoji_facts(node1)
                .intersects(SequenceFacts::RGI)
        );
        assert!(
            !TEST_EDITION
                .emoji_facts(node1)
                .intersects(SequenceFacts::FULLY_QUALIFIED)
        );
        assert!(
            TEST_EDITION
                .emoji_continuation_facts(node1)
                .intersects(SequenceFacts::FULLY_QUALIFIED)
        );

        let node2 = TEST_EDITION.emoji_edge(node1, 'y').unwrap();
        assert_eq!(node2, 2);
        assert!(
            TEST_EDITION
                .emoji_facts(node2)
                .intersects(SequenceFacts::FULLY_QUALIFIED)
        );
        assert_eq!(TEST_EDITION.emoji_edge(0, '\u{1F600}'), None);
        assert!(Edition::U18_0_2026.emoji_edge(0, '\u{1F600}').is_some());
        assert_eq!(Edition::U18_0_2026.emoji_edge(0, 'x'), None);

        assert!(TEST_EDITION.text_presentation_base('z'));
        assert!(!TEST_EDITION.text_presentation_base('#'));
        assert!(Edition::U18_0_2026.text_presentation_base('#'));
        assert!(!Edition::U18_0_2026.text_presentation_base('z'));
    }

    #[test]
    fn script_and_script_set_operations() {
        let u18 = Edition::U18_0_2026;
        assert!(u18.script_from_name("Zyyy").is_none());
        assert!(u18.script_from_name("Zinh").is_none());
        assert!(u18.script_from_name("NotAScript").is_none());

        let latn = u18.script_from_name("Latn").unwrap();
        let hani = u18.script_from_name("Hani").unwrap();
        let kana = u18.script_from_name("Kana").unwrap();
        let cyrl = u18.script_from_name("Cyrl").unwrap();

        assert!(ScriptSet::EMPTY.is_empty());
        assert_eq!(ScriptSet::default(), ScriptSet::EMPTY);
        assert!(!ScriptSet::EMPTY.contains(latn));

        let s_latn = ScriptSet::singleton(latn);
        assert!(!s_latn.is_empty());
        assert!(s_latn.contains(latn));
        assert!(!s_latn.contains(hani));

        let cjk_group = u18
            .script_set_from_names(&["Latn", "Hani", "Hira", "Kana"])
            .unwrap();
        let from_handles = ScriptSet::from_scripts(&[latn, hani]);
        assert!(from_handles.is_subset_of(cjk_group));
        assert!(!cjk_group.is_subset_of(from_handles));
        assert!(from_handles.intersects(ScriptSet::singleton(hani)));
        assert!(!from_handles.intersects(ScriptSet::singleton(cyrl)));
        assert!(
            from_handles
                .union(ScriptSet::singleton(kana))
                .contains(kana)
        );
        assert_eq!(
            from_handles.intersection(ScriptSet::singleton(hani)),
            ScriptSet::singleton(hani)
        );
        assert_eq!(
            from_handles.difference(ScriptSet::singleton(hani)),
            ScriptSet::singleton(latn)
        );
        assert!(
            u18.script_set_from_names(&["Latn", "NoSuchScript"])
                .is_none()
        );

        assert_eq!(u18.letter_scripts('A'), Some(s_latn));
        assert!(u18.letter_scripts('\u{02B9}').unwrap().is_empty()); // Common letter
        assert_eq!(u18.letter_scripts('1'), None);

        for [a, b] in generated_properties::SCRIPT_NAMES.array_windows() {
            assert!(a.0 < b.0, "SCRIPT_NAMES not strictly sorted");
        }
    }
}
