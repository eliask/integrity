#![forbid(unsafe_code)]

//! Metered Unicode normalization, grapheme segmentation and property lookups.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

pub mod anatomy;
pub mod emoji;
#[cfg(all(feature = "edition-u18", feature = "anatomy"))]
mod generated_anatomy;
#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
mod generated_properties;
#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
mod generated_scalar_names;
pub mod grapheme;
pub mod names;
pub mod normalization;

pub use anatomy::{
    DecodeFailure, DecodeFailureReason, DecodePrefixOutcome, DecodedScalar, GeneralCategory,
    RawScript, RawSource, observe_verified_prefix,
};
pub use emoji::EmojiCursor;
pub use names::ScalarName;
pub use normalization::explain::{
    CanonicalForm, CanonicalNormalizationExplanation, CanonicalStep, CanonicalStepKind,
    ExplainedScalar,
};
pub use normalization::{NormalizationChange, NormalizationError, NormalizationScratch};

/// Opaque general category and binary property flags for a Unicode scalar value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScalarClasses(u16);

impl ScalarClasses {
    /// No property flags set.
    pub const EMPTY: Self = Self(0);
    /// General_Category = Control (`Cc`).
    pub const CC: Self = Self(generated_properties::CLASS_CC);
    /// General_Category = Format (`Cf`).
    pub const CF: Self = Self(generated_properties::CLASS_CF);
    /// General_Category = Private_Use (`Co`).
    pub const CO: Self = Self(generated_properties::CLASS_CO);
    /// General_Category = Unassigned (`Cn`).
    pub const CN: Self = Self(generated_properties::CLASS_CN);
    /// Binary property `Noncharacter_Code_Point`.
    pub const NONCHARACTER: Self = Self(generated_properties::CLASS_NONCHARACTER_CODE_POINT);
    /// Binary property `White_Space`.
    pub const WHITE_SPACE: Self = Self(generated_properties::CLASS_WHITE_SPACE);
    /// Binary property `Bidi_Control`.
    pub const BIDI_CONTROL: Self = Self(generated_properties::CLASS_BIDI_CONTROL);
    /// Binary property `Join_Control`.
    pub const JOIN_CONTROL: Self = Self(generated_properties::CLASS_JOIN_CONTROL);
    /// Binary property `Variation_Selector`.
    pub const VARIATION_SELECTOR: Self = Self(generated_properties::CLASS_VARIATION_SELECTOR);
    /// Binary property `Default_Ignorable_Code_Point`.
    pub const DEFAULT_IGNORABLE: Self =
        Self(generated_properties::CLASS_DEFAULT_IGNORABLE_CODE_POINT);
    /// Tag payload scalar (`U+E0020..=U+E007E`).
    pub const TAG_PAYLOAD: Self = Self(generated_properties::CLASS_TAG_PAYLOAD);
    /// Legacy language tag scalar (`U+E0001`).
    pub const LANGUAGE_TAG: Self = Self(generated_properties::CLASS_LANGUAGE_TAG);
    /// Cancel tag scalar (`U+E007F`).
    pub const CANCEL_TAG: Self = Self(generated_properties::CLASS_CANCEL_TAG);

    /// Whether no property flags are set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether all flags in `other` are present in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Whether `self` and `other` share at least one flag.
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    /// Return the union of `self` and `other`.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Return the intersection of `self` and `other`.
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Return the flags in `self` that are not in `other`.
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// Unicode Character Database release used by the generated tables.
#[cfg(feature = "edition-u18")]
pub const UNICODE_VERSION: &str = Edition::U18_0_2026.unicode_version();
/// Unicode Emoji release used by the generated tables.
#[cfg(feature = "edition-u18")]
pub const EMOJI_VERSION: &str = Edition::U18_0_2026.emoji_version();
/// CLDR release used for flag tag identifiers.
#[cfg(feature = "edition-u18")]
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

#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
pub(crate) enum CommonPropsSource {
    Paged {
        top: &'static [u8],
        mid: &'static [u16],
        pages: &'static [u8],
        leaf: &'static [u32],
    },
    #[cfg(test)]
    Ranges {
        scalar_classes: &'static [(u32, u32, u16)],
        major_category: &'static [(u32, u32, MajorCategory)],
        marks: &'static [(u32, u32, bool)],
        joining_type: &'static [(u32, u32, JoiningType)],
        grapheme_break: &'static [(u32, u32, u8)],
        indic_conjunct_break: &'static [(u32, u32, u8)],
        extended_pictographic: &'static [(u32, u32, u8)],
        nfc_not_yes: &'static [(u32, u32, u8)],
    },
}

#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
impl CommonPropsSource {
    #[inline]
    pub(crate) fn lookup(&self, scalar: char) -> u32 {
        match self {
            Self::Paged {
                top,
                mid,
                pages,
                leaf,
            } => {
                let Ok(cp) = usize::try_from(u32::from(scalar)) else {
                    return 0;
                };
                let Some(&group) = top.get(cp >> 9) else {
                    return 0;
                };
                let Some(&page) = mid.get((usize::from(group) << 5) | ((cp >> 4) & 0x1F)) else {
                    return 0;
                };
                let Some(&row) = pages.get((usize::from(page) << 4) | (cp & 0x0F)) else {
                    return 0;
                };
                leaf.get(usize::from(row)).copied().unwrap_or(0)
            }
            #[cfg(test)]
            Self::Ranges {
                scalar_classes,
                major_category,
                marks,
                joining_type,
                grapheme_break,
                indic_conjunct_break,
                extended_pictographic,
                nfc_not_yes,
            } => {
                let classes = u32::from(range_value(scalar_classes, scalar));
                let cat = match range_value(major_category, scalar) {
                    MajorCategory::Other => 0u32,
                    MajorCategory::Letter => 1,
                    MajorCategory::Mark => 2,
                    MajorCategory::Number => 3,
                    MajorCategory::Punctuation => 4,
                    MajorCategory::Symbol => 5,
                    MajorCategory::Separator => 6,
                };
                let jt = match range_value(joining_type, scalar) {
                    JoiningType::NonJoining => 0u32,
                    JoiningType::JoinCausing => 1,
                    JoiningType::Dual => 2,
                    JoiningType::Left => 3,
                    JoiningType::Right => 4,
                    JoiningType::Transparent => 5,
                };
                let mark = u32::from(range_value(marks, scalar));
                let gcb = range_value(grapheme_break, scalar);
                let ep = u8::from(range_value(extended_pictographic, scalar) != 0);
                let incb = range_value(indic_conjunct_break, scalar);
                let gclass = u32::from(grapheme::class_from_triple(gcb, ep, incb));
                let nfc = u32::from(range_value(nfc_not_yes, scalar) != 0);
                classes | (cat << 13) | (jt << 16) | (mark << 19) | (gclass << 20) | (nfc << 25)
            }
        }
    }
}

pub(crate) struct EditionBackend {
    pub id: &'static str,
    pub digest: &'static str,
    pub manifest_json: &'static str,
    pub unicode_version: &'static str,
    pub emoji_version: &'static str,
    pub cldr_version: &'static str,
    pub common_props: CommonPropsSource,
    pub script_names: &'static [(&'static str, Script)],
    pub letter_scripts: &'static [(u32, u32, Option<ScriptSet>)],
    pub mark_scripts: &'static [(u32, u32, Option<ScriptSet>)],
    pub flag_ids: &'static [&'static str],
    pub canonical_combining_class: &'static [(u32, u8)],
    pub canonical_decomposition: &'static [(u32, u32, u8)],
    pub canonical_decomposition_chars: &'static [u32],
    pub composition: &'static [(u32, u32, u32)],
    pub modern_hangul_lead: fn(char) -> bool,
    pub compose_hangul: fn(char, char) -> Result<Option<char>, normalization::NormalizationError>,
    pub decompose_hangul: fn(char) -> Option<([u32; 3], usize)>,
    pub standardized_variants: &'static [u32],
    pub ivd_sequences: &'static [u32],
    pub has_emoji_data: bool,
    #[cfg(feature = "emoji")]
    pub emoji_records: &'static [(u16, u8, u8)],
    #[cfg(feature = "emoji")]
    pub emoji_arcs: &'static [u32],
    #[cfg(feature = "emoji")]
    pub emoji_ranks: &'static [u16],
    #[cfg(feature = "emoji")]
    pub text_presentation: &'static [u32],
    pub scalar_name_prefixes: &'static [(u32, u32, &'static str)],
    pub has_hangul_names: bool,
    pub has_scalar_names: bool,
    #[cfg(feature = "scalar-names")]
    pub compressed_names: Option<&'static names::CompressedNames>,
    pub has_anatomy: bool,
    #[cfg(feature = "anatomy")]
    pub anatomy: Option<&'static anatomy::AnatomyTables>,
}

impl EditionBackend {
    #[inline]
    pub(crate) fn is_nfc_not_yes(&self, scalar: char) -> bool {
        (self.common_props.lookup(scalar) & (1 << 25)) != 0
    }
}

#[cfg(feature = "edition-u18")]
static U18_0_2026_BACKEND: EditionBackend = EditionBackend {
    id: generated_properties::EDITION_ID,
    digest: generated_properties::EDITION_DIGEST,
    manifest_json: generated_properties::EDITION_MANIFEST_JSON,
    unicode_version: "18.0.0",
    emoji_version: "18.0",
    cldr_version: "49",
    common_props: CommonPropsSource::Paged {
        top: generated_properties::COMMON_PROPS_TOP,
        mid: generated_properties::COMMON_PROPS_MID,
        pages: generated_properties::COMMON_PROPS_PAGES,
        leaf: generated_properties::COMMON_PROPS_LEAF,
    },
    script_names: generated_properties::SCRIPT_NAMES,
    letter_scripts: generated_properties::LETTER_SCRIPTS,
    mark_scripts: generated_properties::MARK_SCRIPTS,
    flag_ids: generated_properties::FLAG_IDS,
    canonical_combining_class: normalization::tables::CANONICAL_COMBINING_CLASS,
    canonical_decomposition: normalization::tables::CANONICAL_DECOMPOSITION,
    canonical_decomposition_chars: normalization::tables::CANONICAL_DECOMPOSITION_CHARS,
    composition: normalization::tables::COMPOSITION,
    modern_hangul_lead: normalization::tables::unicode_modern_hangul_lead,
    compose_hangul: normalization::tables::unicode_compose_hangul,
    decompose_hangul: normalization::tables::unicode_decompose_hangul,
    standardized_variants: generated_properties::STANDARDIZED_VARIANTS,
    ivd_sequences: generated_properties::IVD_SEQUENCES,
    has_emoji_data: cfg!(feature = "emoji"),
    #[cfg(feature = "emoji")]
    emoji_records: generated_properties::EMOJI_RECORDS,
    #[cfg(feature = "emoji")]
    emoji_arcs: generated_properties::EMOJI_ARCS,
    #[cfg(feature = "emoji")]
    emoji_ranks: generated_properties::EMOJI_RANKS,
    #[cfg(feature = "emoji")]
    text_presentation: generated_properties::TEXT_PRESENTATION,
    scalar_name_prefixes: generated_scalar_names::SCALAR_NAME_PREFIXES,
    has_hangul_names: true,
    has_scalar_names: cfg!(feature = "scalar-names"),
    #[cfg(feature = "scalar-names")]
    compressed_names: Some(&names::U18_COMPRESSED_NAMES),
    has_anatomy: cfg!(feature = "anatomy"),
    #[cfg(feature = "anatomy")]
    anatomy: Some(&anatomy::U18_ANATOMY_TABLES),
};

/// Kind of sanctioned two-scalar Unicode variation sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VariationSequenceKind {
    Standardized,
    Ideographic,
    Emoji,
}

const fn pack_variation_selector(selector: char) -> Option<u32> {
    let cp = selector as u32;
    if cp >= 0x180B && cp <= 0x180F {
        Some(cp - 0x180B)
    } else if cp >= 0xFE00 && cp <= 0xFE0F {
        Some(5 + (cp - 0xFE00))
    } else if cp >= 0xE0100 && cp <= 0xE01EF {
        Some(21 + (cp - 0xE0100))
    } else {
        None
    }
}

pub(crate) const fn pack_variation_sequence(base: char, selector: char) -> Option<u32> {
    let Some(vs_idx) = pack_variation_selector(selector) else {
        return None;
    };
    Some(((base as u32) << 9) | vs_idx)
}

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
    #[cfg(feature = "edition-u18")]
    pub const U18_0_2026: Self = Self {
        backend: &U18_0_2026_BACKEND,
    };

    /// Newest edition supported by this build of `bounded-unicode`.
    #[cfg(feature = "edition-u18")]
    pub const LATEST: Self = Self::U18_0_2026;

    /// Newest edition supported by this build of `bounded-unicode`, if any edition is enabled.
    pub const fn latest() -> Option<Self> {
        #[cfg(feature = "edition-u18")]
        {
            Some(Self::U18_0_2026)
        }
        #[cfg(not(feature = "edition-u18"))]
        {
            None
        }
    }

    /// All compiled-in editions supported by this build.
    pub const SUPPORTED: &'static [Self] = &[
        #[cfg(feature = "edition-u18")]
        Self::U18_0_2026,
    ];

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
    pub fn scalar_classes(&self, scalar: char) -> ScalarClasses {
        let bits = self.backend.common_props.lookup(scalar) & 0x1FFF;
        ScalarClasses(u16::try_from(bits).unwrap_or(0))
    }

    /// Major `General_Category` group of `scalar` under this edition.
    pub fn major_category(&self, scalar: char) -> MajorCategory {
        match (self.backend.common_props.lookup(scalar) >> 13) & 0x7 {
            1 => MajorCategory::Letter,
            2 => MajorCategory::Mark,
            3 => MajorCategory::Number,
            4 => MajorCategory::Punctuation,
            5 => MajorCategory::Symbol,
            6 => MajorCategory::Separator,
            _ => MajorCategory::Other,
        }
    }

    /// Whether `scalar` is a combining mark (`Mn`, `Mc` or `Me`) under this edition.
    pub fn is_mark(&self, scalar: char) -> bool {
        (self.backend.common_props.lookup(scalar) & (1 << 19)) != 0
    }

    /// Whether `scalar` extends a preceding grapheme cluster (`Extend` or `SpacingMark` under UAX #29).
    pub fn is_grapheme_extender(&self, scalar: char) -> bool {
        grapheme::is_extender_in(self.backend, scalar)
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

    /// Effective scripts for a combining mark, excluding Common and Inherited, under this edition.
    pub fn mark_scripts(&self, scalar: char) -> Option<ScriptSet> {
        range_value(self.backend.mark_scripts, scalar)
    }

    /// Joining type of `scalar` under this edition.
    pub fn joining_type(&self, scalar: char) -> JoiningType {
        match (self.backend.common_props.lookup(scalar) >> 16) & 0x7 {
            1 => JoiningType::JoinCausing,
            2 => JoiningType::Dual,
            3 => JoiningType::Left,
            4 => JoiningType::Right,
            5 => JoiningType::Transparent,
            _ => JoiningType::NonJoining,
        }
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
    pub fn grapheme_clusters<M: Meter + ?Sized, E: From<M::Error>>(
        &self,
        text: &str,
        closed: bool,
        meter: &mut M,
        visit: impl FnMut(usize, &str, &mut M) -> Result<(), E>,
    ) -> Result<(), E>
    where
        M::Error: From<grapheme::InvalidCluster>,
    {
        grapheme::clusters_for_edition(*self, text, closed, meter, visit)
    }

    /// Visit segments of `text` that change under NFC normalization in this edition.
    pub fn normalization_changes<M: Meter + ?Sized>(
        &self,
        text: &str,
        closed: bool,
        meter: &mut M,
        visit: impl FnMut(normalization::NormalizationChange<'_>, &mut M) -> Result<(), M::Error>,
    ) -> Result<(), M::Error>
    where
        M::Error: From<normalization::NormalizationError>,
    {
        normalization::changes_for_edition(*self, text, closed, meter, visit)
    }

    /// Visit segments of `text` that change under NFC normalization in this edition using
    /// caller-owned bounded scratch storage.
    pub fn normalization_changes_with_scratch<M: Meter + ?Sized>(
        &self,
        text: &str,
        closed: bool,
        meter: &mut M,
        scratch: &mut normalization::NormalizationScratch,
        visit: impl FnMut(normalization::NormalizationChange<'_>, &mut M) -> Result<(), M::Error>,
    ) -> Result<(), M::Error>
    where
        M::Error: From<normalization::NormalizationError>,
    {
        normalization::changes_for_edition_with_scratch(*self, text, closed, meter, scratch, visit)
    }

    /// Normalize `input` to NFC scalar values under this edition.
    pub fn nfc_scalars<M: Meter + ?Sized>(
        &self,
        input: &str,
        meter: &mut M,
    ) -> Result<Vec<char>, M::Error>
    where
        M::Error: From<normalization::NormalizationError>,
    {
        normalization::nfc_scalars_for_edition(*self, input, meter)
    }

    /// Normalize `input` to NFC scalar values into `output` under this edition using
    /// caller-owned bounded scratch storage.
    pub fn nfc_scalars_into<M: Meter + ?Sized>(
        &self,
        input: &str,
        meter: &mut M,
        scratch: &mut normalization::NormalizationScratch,
        output: &mut Vec<char>,
    ) -> Result<(), M::Error>
    where
        M::Error: From<normalization::NormalizationError>,
    {
        normalization::nfc_scalars_into_for_edition(*self, input, meter, scratch, output)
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

    /// Explain canonical normalization (`decomposition -> canonical-ordering -> composition`)
    /// for a bounded scalar prefix of `text` under this edition.
    pub fn explain_canonical_normalization<M: Meter + ?Sized>(
        &self,
        text: &str,
        max_scalars: usize,
        max_steps: usize,
        meter: &mut M,
    ) -> Result<CanonicalNormalizationExplanation, M::Error>
    where
        M::Error: From<normalization::NormalizationError>,
    {
        normalization::explain::explain_canonical_normalization_for_edition(
            *self,
            text,
            max_scalars,
            max_steps,
            meter,
        )
    }

    /// Whether emoji sequence and text-presentation tables are compiled in for this edition.
    pub const fn has_emoji_data(&self) -> bool {
        self.backend.has_emoji_data
    }

    /// Create a cursor positioned at the root of the emoji sequence trie for this edition.
    pub const fn emoji_cursor(&self) -> emoji::EmojiCursor {
        emoji::EmojiCursor::new(*self)
    }

    /// Whether `scalar` followed by U+FE0E is a registered text-presentation pair under this edition.
    pub fn text_presentation_base(&self, scalar: char) -> bool {
        emoji::text_presentation_base_in(self.backend, scalar)
    }

    /// Classify a sanctioned two-scalar `(base, selector)` variation sequence under this edition.
    pub fn registered_variation_sequence(
        &self,
        base: char,
        selector: char,
    ) -> Option<VariationSequenceKind> {
        let packed = pack_variation_sequence(base, selector)?;
        if self
            .backend
            .standardized_variants
            .binary_search(&packed)
            .is_ok()
        {
            return Some(VariationSequenceKind::Standardized);
        }
        if self.backend.ivd_sequences.binary_search(&packed).is_ok() {
            return Some(VariationSequenceKind::Ideographic);
        }
        if self.has_emoji_data()
            && self
                .emoji_cursor()
                .step(base)
                .and_then(|c| c.step(selector))
                .is_some_and(|c| c.facts().contains(emoji::SequenceFacts::EMOJI_VARIATION))
        {
            return Some(VariationSequenceKind::Emoji);
        }
        None
    }

    /// Whether full non-algorithmic Unicode character name tables are compiled in for this edition.
    pub const fn has_scalar_names(&self) -> bool {
        self.backend.has_scalar_names
    }

    /// Return the Unicode name (or Unicode 1.0 control name) of `scalar` under this edition, if any.
    ///
    /// Algorithmic names (Hangul syllables, CJK Unified Ideographs, Tangut, Jurchen, and Small Seal)
    /// are always available when present on the edition; the remaining ~41k scalar names require the
    /// `scalar-names` feature.
    pub fn scalar_name(&self, scalar: char) -> Option<Cow<'static, str>> {
        names::scalar_name_in(self.backend, scalar)
    }

    /// Return the Unicode name of `scalar` or its fallback category label (`"CONTROL"`,
    /// `"PRIVATE USE"`, `"NONCHARACTER"`, or `"UNASSIGNED"`), or `None` for assigned scalars
    /// whose formal name is unavailable (for example when `scalar-names` is disabled).
    pub fn scalar_display_name(&self, scalar: char) -> Option<Cow<'static, str>> {
        names::scalar_display_name_in(self.backend, scalar)
    }

    /// Classify `scalar` as a formal Unicode name, control character (with optional Unicode 1.0
    /// name), private-use scalar, noncharacter, unassigned scalar, or unavailable assigned name.
    pub fn classify_scalar_name(&self, scalar: char) -> ScalarName {
        names::classify_scalar_name_in(self.backend, scalar)
    }

    /// Whether full UCD `General_Category`, raw `Script`, and raw `Script_Extensions` anatomy
    /// tables are compiled in for this edition.
    pub const fn has_anatomy(&self) -> bool {
        self.backend.has_anatomy
    }

    /// Full two-letter UCD `General_Category` of `scalar` under this edition, or `None` when the
    /// `anatomy` feature is disabled.
    pub fn general_category(&self, scalar: char) -> Option<GeneralCategory> {
        #[cfg(feature = "anatomy")]
        {
            self.backend.anatomy?.general_category(scalar)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = scalar;
            None
        }
    }

    /// Raw UCD `Script` of `scalar` (including `Zyyy`, `Zinh`, and `Zzzz`) under this edition, or
    /// `None` when the `anatomy` feature is disabled.
    pub fn raw_script(&self, scalar: char) -> Option<RawScript> {
        #[cfg(feature = "anatomy")]
        {
            self.backend.anatomy?.raw_script(scalar)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = scalar;
            None
        }
    }

    /// Raw UCD `Script_Extensions` slice of `scalar` (returning `[raw_script]` when absent from
    /// `ScriptExtensions.txt` per UAX #24) under this edition, or `None` when `anatomy` is disabled.
    pub fn script_extensions(&self, scalar: char) -> Option<&'static [RawScript]> {
        #[cfg(feature = "anatomy")]
        {
            self.backend.anatomy?.script_extensions(scalar)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = scalar;
            None
        }
    }

    /// Every raw UCD `Script` value of this edition, including `Zyyy`, `Zinh` and `Zzzz`, in
    /// ascending code order; empty when `anatomy` is disabled.
    pub fn raw_scripts(&self) -> impl Iterator<Item = RawScript> + use<> {
        #[cfg(feature = "anatomy")]
        let count = self.backend.anatomy.map_or(0, |tables| tables.script_count);
        #[cfg(not(feature = "anatomy"))]
        let count = 0;
        (0..count).map(RawScript::from_id)
    }

    /// Look up a raw UCD `Script` by its four-letter ISO-15924 code (for example `"Latn"`,
    /// `"Zyyy"`, `"Zinh"`, `"Zzzz"`), or `None` if unknown or when `anatomy` is disabled.
    pub fn raw_script_from_code(&self, code: &str) -> Option<RawScript> {
        #[cfg(feature = "anatomy")]
        {
            self.backend.anatomy?.raw_script_from_code(code)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = code;
            None
        }
    }

    /// Short four-letter ISO-15924 code of `script` under this edition, or `None` when unavailable.
    pub fn raw_script_code(&self, script: RawScript) -> Option<&'static str> {
        #[cfg(feature = "anatomy")]
        {
            self.backend.anatomy?.raw_script_code(script)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = script;
            None
        }
    }

    /// Long UCD alias of `script` (for example `"Latin"`) under this edition, or `None` when unavailable.
    pub fn raw_script_name(&self, script: RawScript) -> Option<&'static str> {
        #[cfg(feature = "anatomy")]
        {
            self.backend.anatomy?.raw_script_name(script)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = script;
            None
        }
    }
}

/// Dyn-compatible work meter: decides whether Unicode processing continues.
pub trait Meter {
    type Error;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error>;

    /// Request `delta_bytes` of additional scratch heap capacity prior to allocation.
    fn reserve_scratch_bytes(&mut self, _delta_bytes: usize) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Release `delta_bytes` of previously reserved scratch heap capacity.
    fn release_scratch_bytes(&mut self, _delta_bytes: usize) {}
}

impl<M: Meter + ?Sized> Meter for &mut M {
    type Error = M::Error;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        (**self).charge(units)
    }

    fn reserve_scratch_bytes(&mut self, delta_bytes: usize) -> Result<(), Self::Error> {
        (**self).reserve_scratch_bytes(delta_bytes)
    }

    fn release_scratch_bytes(&mut self, delta_bytes: usize) {
        (**self).release_scratch_bytes(delta_bytes);
    }
}

/// Error returned by [`WorkBudget`] when an operation would exceed its work allowance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct WorkExhausted;

impl fmt::Display for WorkExhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("work budget exhausted")
    }
}

impl std::error::Error for WorkExhausted {}

/// Standalone [`Meter`] backed by a `u64` work allowance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkBudget {
    remaining: u64,
    consumed: u64,
}

impl WorkBudget {
    /// Create a new work budget with `limit` available units.
    pub const fn new(limit: u64) -> Self {
        Self {
            remaining: limit,
            consumed: 0,
        }
    }

    /// Remaining unspent work units.
    pub const fn remaining(&self) -> u64 {
        self.remaining
    }

    /// Cumulative charged work units.
    pub const fn consumed(&self) -> u64 {
        self.consumed
    }
}

impl Meter for WorkBudget {
    type Error = WorkExhausted;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        let next = self.remaining.checked_sub(units).ok_or(WorkExhausted)?;
        self.remaining = next;
        self.consumed = self.consumed.saturating_add(units);
        Ok(())
    }
}

/// Major Unicode `General_Category` group of a scalar value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MajorCategory {
    Letter,
    Mark,
    Number,
    Punctuation,
    Symbol,
    Separator,
    #[default]
    Other,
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

pub(crate) fn range_value<T: Copy + Default>(table: &[(u32, u32, T)], scalar: char) -> T {
    let cp = u32::from(scalar);
    let next = table.partition_point(|&(start, _, _)| start <= cp);
    next.checked_sub(1)
        .and_then(|i| table.get(i))
        .filter(|&&(_, end, _)| cp <= end)
        .map_or_else(T::default, |&(_, _, value)| value)
}

#[cfg(all(test, feature = "edition-u18"))]
mod tests {
    #![allow(clippy::panic, clippy::unwrap_used)]

    use std::collections::HashSet;

    use super::*;
    #[cfg(feature = "emoji")]
    use crate::emoji::SequenceFacts;
    use crate::grapheme::InvalidCluster;
    use crate::normalization::NormalizationError;

    #[derive(Debug, PartialEq, Eq)]
    enum TestError {
        Exhausted,
        Normalization(NormalizationError),
        Cluster,
    }

    impl From<WorkExhausted> for TestError {
        fn from(_: WorkExhausted) -> Self {
            Self::Exhausted
        }
    }

    impl From<NormalizationError> for TestError {
        fn from(err: NormalizationError) -> Self {
            Self::Normalization(err)
        }
    }

    impl From<InvalidCluster> for TestError {
        fn from(_: InvalidCluster) -> Self {
            Self::Cluster
        }
    }

    struct TestMeter {
        budget: WorkBudget,
    }

    impl TestMeter {
        fn unlimited() -> Self {
            Self {
                budget: WorkBudget::new(u64::MAX),
            }
        }

        fn with_limit(limit: u64) -> Self {
            Self {
                budget: WorkBudget::new(limit),
            }
        }
    }

    impl Meter for TestMeter {
        type Error = TestError;

        fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
            self.budget.charge(units).map_err(TestError::from)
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

    static TEST_SCALAR_CLASSES: &[(u32, u32, u16)] =
        &[(0x41, 0x41, generated_properties::CLASS_WHITE_SPACE)];
    static TEST_MAJOR_CATEGORY: &[(u32, u32, MajorCategory)] =
        &[(0x41, 0x41, MajorCategory::Symbol)];
    static TEST_MARKS: &[(u32, u32, bool)] = &[(0x5A, 0x5A, true)];
    static TEST_SCRIPT_NAMES: &[(&str, Script)] = &[
        ("TestA", Script::from_bit(4)),
        ("TestB", Script::from_bit(5)),
    ];
    static TEST_LETTER_SCRIPTS: &[(u32, u32, Option<ScriptSet>)] = &[
        (0x31, 0x31, Some(ScriptSet::from_raw([0x20, 0, 0]))),
        (0x41, 0x41, Some(ScriptSet::from_raw([0x10, 0, 0]))),
    ];
    static TEST_MARK_SCRIPTS: &[(u32, u32, Option<ScriptSet>)] =
        &[(0x5A, 0x5A, Some(ScriptSet::from_raw([0x10, 0, 0])))];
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
    static TEST_STANDARDIZED_VARIANTS: &[u32] = &[((0x41u32) << 9) | 5]; // ('A', '\u{FE00}')
    static TEST_IVD_SEQUENCES: &[u32] = &[((0x42u32) << 9) | 21]; // ('B', '\u{E0100}')

    #[cfg(feature = "emoji")]
    static TEST_EMOJI_RECORDS: &[(u16, u8, u8)] = &[
        (
            0,
            0,
            generated_properties::EMOJI_RGI | generated_properties::EMOJI_FULLY_QUALIFIED,
        ),
        (
            1,
            generated_properties::EMOJI_RGI,
            generated_properties::EMOJI_FULLY_QUALIFIED,
        ),
        (2, generated_properties::EMOJI_FULLY_QUALIFIED, 0),
        (2, 0, 0),
    ];
    #[cfg(feature = "emoji")]
    static TEST_EMOJI_ARCS: &[u32] = &[(0x78 << 11) | 1, (0x79 << 11) | 2];
    #[cfg(feature = "emoji")]
    static TEST_EMOJI_RANKS: &[u16] = &[1, 1];
    #[cfg(feature = "emoji")]
    static TEST_TEXT_PRESENTATION: &[u32] = &[0x7A];

    static TEST_EDITION_BACKEND: EditionBackend = EditionBackend {
        id: "u99.0.0-e99.0-cldr99-r1",
        digest: "0000000000000000000000000000000000000000000000000000000000000001",
        manifest_json: "{\"id\":\"u99.0.0-e99.0-cldr99-r1\",\"manifest_schema\":1}",
        unicode_version: "99.0.0",
        emoji_version: "99.0",
        cldr_version: "99",
        common_props: CommonPropsSource::Ranges {
            scalar_classes: TEST_SCALAR_CLASSES,
            major_category: TEST_MAJOR_CATEGORY,
            marks: TEST_MARKS,
            joining_type: TEST_JOINING_TYPE,
            grapheme_break: TEST_GRAPHEME_BREAK,
            indic_conjunct_break: TEST_INDIC_CONJUNCT_BREAK,
            extended_pictographic: TEST_EXTENDED_PICTOGRAPHIC,
            nfc_not_yes: TEST_NFC_NOT_YES,
        },
        script_names: TEST_SCRIPT_NAMES,
        letter_scripts: TEST_LETTER_SCRIPTS,
        mark_scripts: TEST_MARK_SCRIPTS,
        flag_ids: TEST_FLAG_IDS,
        canonical_combining_class: TEST_COMBINING_CLASS,
        canonical_decomposition: TEST_DECOMPOSITION,
        canonical_decomposition_chars: TEST_DECOMPOSITION_CHARS,
        composition: TEST_COMPOSITION,
        modern_hangul_lead: test_modern_hangul_lead,
        compose_hangul: test_compose_hangul,
        decompose_hangul: test_decompose_hangul,
        standardized_variants: TEST_STANDARDIZED_VARIANTS,
        ivd_sequences: TEST_IVD_SEQUENCES,
        has_emoji_data: cfg!(feature = "emoji"),
        #[cfg(feature = "emoji")]
        emoji_records: TEST_EMOJI_RECORDS,
        #[cfg(feature = "emoji")]
        emoji_arcs: TEST_EMOJI_ARCS,
        #[cfg(feature = "emoji")]
        emoji_ranks: TEST_EMOJI_RANKS,
        #[cfg(feature = "emoji")]
        text_presentation: TEST_TEXT_PRESENTATION,
        scalar_name_prefixes: &[],
        has_hangul_names: false,
        has_scalar_names: false,
        #[cfg(feature = "scalar-names")]
        compressed_names: None,
        has_anatomy: false,
        #[cfg(feature = "anatomy")]
        anatomy: None,
    };

    const TEST_EDITION: Edition = Edition {
        backend: &TEST_EDITION_BACKEND,
    };

    #[cfg(feature = "edition-u18")]
    #[test]
    fn u18_edition_identity_and_digest_parity() {
        let edition = Edition::U18_0_2026;
        assert_eq!(Edition::LATEST, edition);
        assert_eq!(Edition::latest(), Some(edition));
        assert_eq!(Edition::SUPPORTED, &[edition]);
        assert_eq!(Edition::from_id("u18.0.0-e18.0-cldr49-r1"), Some(edition));
        assert_eq!(Edition::from_id("u99.0.0-e99.0-cldr99-r1"), None);

        assert_eq!(edition.id(), "u18.0.0-e18.0-cldr49-r1");
        assert_eq!(
            edition.digest(),
            "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded"
        );
        assert_eq!(edition.unicode_version(), "18.0.0");
        assert_eq!(edition.emoji_version(), "18.0");
        assert_eq!(edition.cldr_version(), "49");
        assert!(edition.manifest_json().starts_with("{\"algorithms\":"));
        assert!(edition.manifest_json().ends_with(
            ",\"id\":\"u18.0.0-e18.0-cldr49-r1\",\"manifest_schema\":1,\"unicode\":\"18.0.0\"}"
        ));
    }

    #[cfg(feature = "edition-u18")]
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

    #[cfg(feature = "edition-u18")]
    #[test]
    fn dispatches_properties_through_edition_backend() {
        assert_eq!(TEST_EDITION.scalar_classes('A'), ScalarClasses::WHITE_SPACE);
        assert_eq!(TEST_EDITION.scalar_classes(' '), ScalarClasses::EMPTY);
        assert_eq!(
            Edition::U18_0_2026.scalar_classes('A'),
            ScalarClasses::EMPTY
        );
        assert_eq!(
            Edition::U18_0_2026.scalar_classes(' '),
            ScalarClasses::WHITE_SPACE
        );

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
        assert_eq!(
            TEST_EDITION.mark_scripts('Z'),
            Some(ScriptSet::singleton(test_a))
        );
        assert_eq!(TEST_EDITION.mark_scripts('\u{0E35}'), None);
        let thai = Edition::U18_0_2026.script_from_name("Thai").unwrap();
        assert_eq!(
            Edition::U18_0_2026.mark_scripts('\u{0E35}'),
            Some(ScriptSet::singleton(thai))
        );
        assert_eq!(TEST_EDITION.major_category('A'), MajorCategory::Symbol);
        assert_eq!(
            Edition::U18_0_2026.major_category('A'),
            MajorCategory::Letter
        );
        assert_eq!(
            Edition::U18_0_2026.major_category('\u{0301}'),
            MajorCategory::Mark
        );
        assert_eq!(
            Edition::U18_0_2026.major_category('1'),
            MajorCategory::Number
        );
        assert_eq!(
            Edition::U18_0_2026.major_category('#'),
            MajorCategory::Punctuation
        );
        assert_eq!(
            Edition::U18_0_2026.major_category('='),
            MajorCategory::Symbol
        );
        assert_eq!(
            Edition::U18_0_2026.major_category(' '),
            MajorCategory::Separator
        );
        assert_eq!(
            Edition::U18_0_2026.major_category('\n'),
            MajorCategory::Other
        );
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

    #[cfg(feature = "edition-u18")]
    #[test]
    fn dispatches_grapheme_boundaries_through_edition_backend() {
        let collect_starts = |edition: Edition, text: &str| -> Vec<bool> {
            let mut b = grapheme::Boundaries::for_edition(edition);
            text.chars().map(|c| b.starts_cluster(c)).collect()
        };
        let collect_clusters = |edition: Edition, text: &str| -> Vec<String> {
            let mut out = Vec::new();
            let mut meter = TestMeter::unlimited();
            edition
                .grapheme_clusters(text, true, &mut meter, |_, cluster, _| {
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

        // grapheme_boundaries() helper and Boundaries::for_edition.
        let mut b_latest = Edition::LATEST.grapheme_boundaries();
        let mut b_default = grapheme::Boundaries::for_edition(Edition::U18_0_2026);
        assert_eq!(b_latest.starts_cluster('B'), b_default.starts_cluster('B'));
        assert_eq!(b_latest.starts_cluster('A'), b_default.starts_cluster('A'));

        let u18 = Edition::U18_0_2026;
        for ch in [
            '\u{0E33}',
            '\u{0EB3}',
            '\u{FF9E}',
            '\u{FF9F}',
            '\u{1F3FB}',
            '\u{1F3FF}',
            '\u{200C}',
            '\u{E0020}',
            '\u{0301}',
        ] {
            assert!(
                u18.is_grapheme_extender(ch),
                "expected grapheme extender: U+{:04X}",
                u32::from(ch)
            );
        }
        for ch in ['a', ' ', '\u{200D}', '\u{102B}'] {
            assert!(
                !u18.is_grapheme_extender(ch),
                "expected non-extender: U+{:04X}",
                u32::from(ch)
            );
        }
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn dispatches_normalization_through_edition_backend() {
        let changes_for = |edition: Edition, text: &str| -> Vec<(usize, String, String)> {
            let mut out = Vec::new();
            let mut meter = TestMeter::unlimited();
            edition
                .normalization_changes(text, true, &mut meter, |change, _| {
                    out.push((
                        change.start(),
                        change.source().to_owned(),
                        change.normalized_scalars().iter().collect(),
                    ));
                    Ok(())
                })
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
            .nfc_scalars("AL", &mut TestMeter::unlimited())
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(nfc, "ECK");
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji"))]
    #[test]
    fn dispatches_emoji_through_edition_backend() {
        let root = TEST_EDITION.emoji_cursor();
        assert!(!format!("{root:?}").contains("node"));
        let node1 = root.step('x').unwrap();
        assert_ne!(node1, root);
        assert!(node1.facts().intersects(SequenceFacts::RGI));
        assert!(!node1.facts().intersects(SequenceFacts::FULLY_QUALIFIED));
        assert!(
            node1
                .continuation_facts()
                .intersects(SequenceFacts::FULLY_QUALIFIED)
        );

        let node2 = node1.step('y').unwrap();
        assert!(node2.facts().intersects(SequenceFacts::FULLY_QUALIFIED));
        assert_eq!(root.step('\u{1F600}'), None);
        assert!(
            Edition::U18_0_2026
                .emoji_cursor()
                .step('\u{1F600}')
                .is_some()
        );
        assert_eq!(Edition::U18_0_2026.emoji_cursor().step('x'), None);

        assert!(TEST_EDITION.text_presentation_base('z'));
        assert!(!TEST_EDITION.text_presentation_base('#'));
        assert!(Edition::U18_0_2026.text_presentation_base('#'));
        assert!(!Edition::U18_0_2026.text_presentation_base('z'));

        // Two distinct prefixes that share a minimized DFA suffix state must remain distinct cursors.
        let c1 = Edition::U18_0_2026
            .emoji_cursor()
            .step('\u{1F44D}')
            .unwrap()
            .step('\u{1F3FB}')
            .unwrap();
        let c2 = Edition::U18_0_2026
            .emoji_cursor()
            .step('\u{1F44E}')
            .unwrap()
            .step('\u{1F3FB}')
            .unwrap();
        assert_ne!(c1, c2);
        assert_eq!(c1.facts(), c2.facts());
        assert_eq!(c1.continuation_facts(), c2.continuation_facts());
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn classifies_and_dispatches_registered_variation_sequences() {
        let u18 = Edition::U18_0_2026;
        for (base, vs) in [
            ('0', '\u{FE00}'),
            ('\u{2229}', '\u{FE00}'),
            ('\u{2018}', '\u{FE00}'),
            ('\u{1820}', '\u{180B}'),
            ('\u{1031}', '\u{FE00}'),
        ] {
            assert_eq!(
                u18.registered_variation_sequence(base, vs),
                Some(VariationSequenceKind::Standardized),
                "expected Standardized for (U+{:04X}, U+{:04X})",
                u32::from(base),
                u32::from(vs)
            );
        }
        assert_eq!(
            u18.registered_variation_sequence('\u{3402}', '\u{E0100}'),
            Some(VariationSequenceKind::Ideographic)
        );
        assert_eq!(
            u18.registered_variation_sequence('\u{203C}', '\u{FE0F}'),
            if cfg!(feature = "emoji") {
                Some(VariationSequenceKind::Emoji)
            } else {
                None
            }
        );
        assert_eq!(u18.registered_variation_sequence('A', '\u{FE00}'), None);
        assert_eq!(
            u18.registered_variation_sequence('\u{E0100}', '\u{3402}'),
            None
        );
        assert_eq!(
            u18.registered_variation_sequence('\u{3402}', '\u{0301}'),
            None
        );

        // Synthetic second backend dispatch:
        assert_eq!(
            TEST_EDITION.registered_variation_sequence('A', '\u{FE00}'),
            Some(VariationSequenceKind::Standardized)
        );
        assert_eq!(
            TEST_EDITION.registered_variation_sequence('B', '\u{E0100}'),
            Some(VariationSequenceKind::Ideographic)
        );
        assert_eq!(
            TEST_EDITION.registered_variation_sequence('0', '\u{FE00}'),
            None
        );
    }

    #[test]
    fn edition_emoji_data_availability_matches_feature() {
        assert_eq!(
            Edition::U18_0_2026.has_emoji_data(),
            cfg!(feature = "emoji")
        );
        assert_eq!(TEST_EDITION.has_emoji_data(), cfg!(feature = "emoji"));
        if !cfg!(feature = "emoji") {
            assert_eq!(Edition::U18_0_2026.emoji_cursor().step('\u{1F600}'), None);
            assert!(!Edition::U18_0_2026.text_presentation_base('#'));
        }
    }

    #[cfg(feature = "edition-u18")]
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

    #[cfg(feature = "edition-u18")]
    #[test]
    fn scalar_classes_set_operations_and_u18_flags() {
        assert!(ScalarClasses::EMPTY.is_empty());
        assert_eq!(ScalarClasses::default(), ScalarClasses::EMPTY);

        let combined = ScalarClasses::CF
            .union(ScalarClasses::DEFAULT_IGNORABLE)
            .union(ScalarClasses::TAG_PAYLOAD);
        assert!(!combined.is_empty());
        assert!(combined.contains(ScalarClasses::CF));
        assert!(combined.contains(ScalarClasses::CF.union(ScalarClasses::TAG_PAYLOAD)));
        assert!(!combined.contains(ScalarClasses::WHITE_SPACE));
        assert!(combined.intersects(ScalarClasses::TAG_PAYLOAD));
        assert!(!combined.intersects(ScalarClasses::BIDI_CONTROL));
        assert_eq!(
            combined.intersection(ScalarClasses::CF.union(ScalarClasses::WHITE_SPACE)),
            ScalarClasses::CF
        );
        assert_eq!(
            combined.difference(ScalarClasses::TAG_PAYLOAD),
            ScalarClasses::CF.union(ScalarClasses::DEFAULT_IGNORABLE)
        );

        let u18 = Edition::U18_0_2026;
        assert!(u18.scalar_classes('\0').contains(ScalarClasses::CC));
        assert!(u18.scalar_classes('\u{200B}').contains(ScalarClasses::CF));
        assert!(u18.scalar_classes('\u{E000}').contains(ScalarClasses::CO));
        assert!(u18.scalar_classes('\u{0378}').contains(ScalarClasses::CN));
        assert!(
            u18.scalar_classes('\u{FDD0}')
                .contains(ScalarClasses::NONCHARACTER)
        );
        assert!(
            u18.scalar_classes('\u{202E}')
                .contains(ScalarClasses::BIDI_CONTROL)
        );
        assert!(
            u18.scalar_classes('\u{200C}')
                .contains(ScalarClasses::JOIN_CONTROL)
        );
        assert!(
            u18.scalar_classes('\u{FE0F}')
                .contains(ScalarClasses::VARIATION_SELECTOR)
        );
        assert!(
            u18.scalar_classes('\u{00AD}')
                .contains(ScalarClasses::DEFAULT_IGNORABLE)
        );
        assert!(
            u18.scalar_classes('\u{E0061}')
                .contains(ScalarClasses::TAG_PAYLOAD)
        );
        assert!(
            u18.scalar_classes('\u{E0001}')
                .contains(ScalarClasses::LANGUAGE_TAG)
        );
        assert!(
            u18.scalar_classes('\u{E007F}')
                .contains(ScalarClasses::CANCEL_TAG)
        );
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn work_budget_and_dyn_meter_dispatch() {
        let mut budget = WorkBudget::new(10);
        assert_eq!(budget.remaining(), 10);
        assert_eq!(budget.consumed(), 0);
        {
            let dyn_budget: &mut dyn Meter<Error = WorkExhausted> = &mut budget;
            assert_eq!(dyn_budget.charge(4), Ok(()));
            assert_eq!(dyn_budget.charge(6), Ok(()));
            assert_eq!(dyn_budget.charge(1), Err(WorkExhausted));
        }
        assert_eq!(budget.remaining(), 0);
        assert_eq!(budget.consumed(), 10);
        assert_eq!(format!("{WorkExhausted}"), "work budget exhausted");

        let mut meter = TestMeter::with_limit(50);
        let dyn_meter: &mut dyn Meter<Error = TestError> = &mut meter;
        let mut clusters = Vec::new();
        Edition::U18_0_2026
            .grapheme_clusters("e\u{0301}x", true, dyn_meter, |start, cluster, m| {
                m.charge(1)?;
                clusters.push((start, cluster.to_owned()));
                Ok::<(), TestError>(())
            })
            .unwrap();
        assert_eq!(
            clusters,
            vec![(0, "e\u{0301}".to_owned()), (3, "x".to_owned())]
        );

        let mut scratch = NormalizationScratch::new();
        let mut changes = Vec::new();
        Edition::U18_0_2026
            .normalization_changes_with_scratch(
                "ae\u{0301}",
                true,
                dyn_meter,
                &mut scratch,
                |change, m| {
                    m.charge(1)?;
                    changes.push((
                        change.start(),
                        change.source().to_owned(),
                        change.normalized_scalars().iter().collect::<String>(),
                        change.normalized_utf8_len(),
                    ));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(
            changes,
            vec![(1, "e\u{0301}".to_owned(), "é".to_owned(), 2)]
        );

        let mut nfc_out = Vec::new();
        Edition::U18_0_2026
            .nfc_scalars_into("e\u{0301}", dyn_meter, &mut scratch, &mut nfc_out)
            .unwrap();
        assert_eq!(nfc_out, vec!['é']);

        let nfc_vec = Edition::U18_0_2026
            .nfc_scalars("e\u{0301}", dyn_meter)
            .unwrap();
        assert_eq!(nfc_vec, vec!['é']);

        let mut tiny = TestMeter::with_limit(1);
        let err = Edition::U18_0_2026
            .nfc_scalars("e\u{0301}", &mut tiny)
            .unwrap_err();
        assert_eq!(err, TestError::Exhausted);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn normalization_scratch_enforces_max_bytes_and_allows_exact_offset_resume() {
        let input = "e\u{0301}a\u{0301}\u{0323}";
        // Segment 1: "e\u{0301}" (bytes 0..3) -> 2 decomposed, 1 composed.
        // Segment 2: "a\u{0301}\u{0323}" (bytes 3..8) -> 3 decomposed, 2 composed ("\u{1EA1}\u{0301}").
        let one_item = std::mem::size_of::<(u8, usize, char)>();
        let one_char = std::mem::size_of::<char>();
        let seg1_need = 2 * one_item + one_char;
        let seg2_need = 3 * one_item + 2 * one_char;

        let mut scratch = NormalizationScratch::with_max_bytes(seg1_need);
        assert_eq!(scratch.max_bytes(), Some(seg1_need));
        assert_eq!(scratch.reserved_bytes(), 0);

        let mut meter = TestMeter::unlimited();
        let mut emitted = Vec::new();
        let mut resume_at = 0usize;
        let err = Edition::U18_0_2026
            .normalization_changes_with_scratch(
                input,
                true,
                &mut meter,
                &mut scratch,
                |change, _| {
                    let next_offset = change.start() + change.source().len();
                    emitted.push((
                        change.start(),
                        change.source().to_owned(),
                        change.normalized_scalars().iter().collect::<String>(),
                    ));
                    resume_at = next_offset;
                    Ok(())
                },
            )
            .unwrap_err();

        let required = match err {
            TestError::Normalization(NormalizationError::SegmentTooLarge { required_bytes }) => {
                required_bytes
            }
            other => panic!("unexpected error: {other:?}"),
        };
        assert!(required > seg1_need);
        assert!(required <= seg2_need);
        assert!(scratch.reserved_bytes() <= seg1_need);
        assert_eq!(emitted, vec![(0, "e\u{0301}".to_owned(), "é".to_owned())]);
        assert_eq!(resume_at, 3);

        // Retry from the exact failing offset with a scratch sized for segment 2.
        let mut larger = NormalizationScratch::with_max_bytes(seg2_need);
        Edition::U18_0_2026
            .normalization_changes_with_scratch(
                &input[resume_at..],
                true,
                &mut meter,
                &mut larger,
                |change, _| {
                    emitted.push((
                        resume_at + change.start(),
                        change.source().to_owned(),
                        change.normalized_scalars().iter().collect::<String>(),
                    ));
                    Ok(())
                },
            )
            .unwrap();
        assert!(larger.reserved_bytes() <= seg2_need);
        assert_eq!(
            emitted,
            vec![
                (0, "e\u{0301}".to_owned(), "é".to_owned()),
                (
                    3,
                    "a\u{0301}\u{0323}".to_owned(),
                    "\u{1EA1}\u{0301}".to_owned()
                ),
            ]
        );

        // nfc_scalars_into enforces max_bytes and leaves output untouched on failure.
        let mut out = vec!['x'];
        let mut too_small = NormalizationScratch::with_max_bytes(one_item);
        let err = Edition::U18_0_2026
            .nfc_scalars_into("e\u{0301}", &mut meter, &mut too_small, &mut out)
            .unwrap_err();
        assert!(matches!(
            err,
            TestError::Normalization(NormalizationError::SegmentTooLarge { .. })
        ));
        assert_eq!(out, vec!['x']);

        larger.clear();
        let reserved_before = larger.reserved_bytes();
        Edition::U18_0_2026
            .nfc_scalars_into("e\u{0301}", &mut meter, &mut larger, &mut out)
            .unwrap();
        assert_eq!(out, vec!['é']);
        assert_eq!(larger.reserved_bytes(), reserved_before);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn explain_canonical_normalization_covers_nfd_ordering_composition_hangul_and_blocking() {
        let mut meter = TestMeter::unlimited();

        // 1. "e\u{0301}" -> composition to "é"
        let expl = Edition::U18_0_2026
            .explain_canonical_normalization("e\u{0301}", 256, 256, &mut meter)
            .unwrap();
        assert!(expl.complete && !expl.truncated);
        assert_eq!(
            expl.original_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['e', '\u{0301}']
        );
        assert_eq!(
            expl.nfc_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['é']
        );
        assert_eq!(expl.steps.len(), 1);
        assert_eq!(
            expl.steps.first().map(|s| s.kind),
            Some(CanonicalStepKind::Composition)
        );

        // 2. "é" -> decomposition to e + \u{0301}, then composition back to "é"
        let expl_pre = Edition::U18_0_2026
            .explain_canonical_normalization("é", 256, 256, &mut meter)
            .unwrap();
        assert_eq!(
            expl_pre
                .decomposed_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['e', '\u{0301}']
        );
        assert_eq!(
            expl_pre
                .nfc_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['é']
        );
        assert!(
            expl_pre
                .steps
                .iter()
                .any(|s| s.kind == CanonicalStepKind::Decomposition)
        );
        assert!(
            expl_pre
                .steps
                .iter()
                .any(|s| s.kind == CanonicalStepKind::Composition)
        );

        // 3. "\u{0344}" -> recursive decomposition to \u{0308}\u{0301}, composition exclusion stays decomposed
        let expl_excl = Edition::U18_0_2026
            .explain_canonical_normalization("\u{0344}", 256, 256, &mut meter)
            .unwrap();
        assert_eq!(
            expl_excl
                .nfd_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['\u{0308}', '\u{0301}']
        );
        assert_eq!(
            expl_excl
                .nfc_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['\u{0308}', '\u{0301}']
        );

        // 4. "e\u{0301}\u{0323}" -> CCC reordering then composition to "\u{1EB9}\u{0301}", matching nfc_scalars
        let expl_ccc = Edition::U18_0_2026
            .explain_canonical_normalization("e\u{0301}\u{0323}", 256, 256, &mut meter)
            .unwrap();
        assert!(
            expl_ccc
                .steps
                .iter()
                .any(|s| s.kind == CanonicalStepKind::CanonicalOrdering)
        );
        assert_eq!(
            expl_ccc
                .nfd_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['e', '\u{0323}', '\u{0301}']
        );
        assert_eq!(
            expl_ccc
                .nfc_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            Edition::U18_0_2026
                .nfc_scalars("e\u{0301}\u{0323}", &mut meter)
                .unwrap()
        );

        // 5. Hangul decomposition and composition
        let expl_hangul = Edition::U18_0_2026
            .explain_canonical_normalization("\u{AC00}\u{1100}\u{1161}", 256, 256, &mut meter)
            .unwrap();
        assert_eq!(
            expl_hangul
                .nfd_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['\u{1100}', '\u{1161}', '\u{1100}', '\u{1161}']
        );
        assert_eq!(
            expl_hangul
                .nfc_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['\u{AC00}', '\u{AC00}']
        );

        // 6. Blocked composition ("e\u{030A}\u{0301}" -> \u{030A} blocks \u{0301} from e)
        let expl_blocked = Edition::U18_0_2026
            .explain_canonical_normalization("e\u{030A}\u{0301}", 256, 256, &mut meter)
            .unwrap();
        assert!(
            expl_blocked
                .steps
                .iter()
                .any(|s| s.kind == CanonicalStepKind::BlockedComposition)
        );
        assert_eq!(
            expl_blocked
                .nfc_scalars
                .iter()
                .map(|s| s.scalar)
                .collect::<Vec<_>>(),
            vec!['e', '\u{030A}', '\u{0301}']
        );
    }
}

#[cfg(all(test, not(feature = "edition-u18")))]
mod no_edition_tests {
    use super::*;

    #[test]
    fn no_editions_compiled_in_leaves_supported_empty() {
        assert!(Edition::SUPPORTED.is_empty());
        assert_eq!(Edition::latest(), None);
        assert_eq!(Edition::from_id("u18.0.0-e18.0-cldr49-r1"), None);
    }
}
