#![forbid(unsafe_code)]

//! Unicode normalization with metered scratch storage, grapheme segmentation and property lookups.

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
// The in-place sort text-policy shares, outside this crate's interface.
#[doc(hidden)]
pub mod sort;

pub use anatomy::{
    DecodeFailure, DecodeFailureReason, DecodePrefixOutcome, DecodedScalar, GeneralCategory,
    RawScript, RawSource, ScriptExtensions, observe_verified_prefix,
};
pub use emoji::EmojiCursor;
pub use names::ScalarName;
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

    /// Raw bit representation of the property flags.
    pub const fn bits(self) -> u16 {
        self.0
    }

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
        leaf: &'static [u64],
        ccc_values: &'static [u8],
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
        combining_class: &'static [u32],
        decomposition_keys: &'static [u32],
        composition: &'static [u64],
    },
}

#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
impl CommonPropsSource {
    #[inline]
    pub(crate) fn lookup(&self, scalar: char) -> u64 {
        match self {
            Self::Paged {
                top,
                mid,
                pages,
                leaf,
                ccc_values: _,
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
                combining_class,
                decomposition_keys,
                composition,
            } => {
                let classes = u64::from(range_value(scalar_classes, scalar));
                let cat = match range_value(major_category, scalar) {
                    MajorCategory::Other => 0u64,
                    MajorCategory::Letter => 1,
                    MajorCategory::Mark => 2,
                    MajorCategory::Number => 3,
                    MajorCategory::Punctuation => 4,
                    MajorCategory::Symbol => 5,
                    MajorCategory::Separator => 6,
                };
                let jt = match range_value(joining_type, scalar) {
                    JoiningType::NonJoining => 0u64,
                    JoiningType::JoinCausing => 1,
                    JoiningType::Dual => 2,
                    JoiningType::Left => 3,
                    JoiningType::Right => 4,
                    JoiningType::Transparent => 5,
                };
                let is_mark = range_value(marks, scalar);
                let mark = u64::from(is_mark);
                let gcb = range_value(grapheme_break, scalar);
                let ep = u8::from(range_value(extended_pictographic, scalar) != 0);
                let incb = range_value(indic_conjunct_break, scalar);
                let gclass = u64::from(grapheme::class_from_triple(gcb, ep, incb));
                let nfc = u64::from(range_value(nfc_not_yes, scalar) != 0);
                let cp = u32::from(scalar);
                let ccc_idx = combining_class
                    .binary_search_by_key(&cp, |&e| e >> 8)
                    .ok()
                    .map_or(0u64, |i| (i as u64) + 1);
                let has_decomp = u64::from(decomposition_keys.binary_search(&cp).is_ok());
                let nfd_resets = u64::from(!is_mark);
                let nfd_marks = u64::from(is_mark);
                let comp_first = u64::from(composition.iter().any(|&e| ((e >> 42) as u32) == cp));
                let comp_second = u64::from(
                    composition
                        .iter()
                        .any(|&e| (((e >> 21) & 0x1F_FFFF) as u32) == cp),
                );
                classes
                    | (cat << 13)
                    | (jt << 16)
                    | (mark << 19)
                    | (gclass << 20)
                    | (nfc << 25)
                    | (ccc_idx << 26)
                    | (nfd_resets << 32)
                    | (nfd_marks << 33)
                    | (has_decomp << 35)
                    | (comp_first << 36)
                    | (comp_second << 37)
            }
        }
    }

    #[inline]
    pub(crate) fn ccc_value(&self, props: ScalarProps) -> u8 {
        match self {
            Self::Paged { ccc_values, .. } => ccc_values.get(props.ccc_idx()).copied().unwrap_or(0),
            #[cfg(test)]
            Self::Ranges {
                combining_class, ..
            } => props
                .ccc_idx()
                .checked_sub(1)
                .and_then(|i| combining_class.get(i))
                .and_then(|&e| u8::try_from(e & 0xFF).ok())
                .unwrap_or(0),
        }
    }
}

/// Packed single-lookup scalar properties for an [`Edition`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScalarProps(u64);

impl ScalarProps {
    /// Zeroed placeholder properties (used only in uninitialized memo slots).
    pub const EMPTY: Self = Self(0);

    /// General category and binary property flags.
    #[inline]
    pub const fn scalar_classes(self) -> ScalarClasses {
        #[allow(clippy::cast_possible_truncation)]
        ScalarClasses((self.0 & 0x1FFF) as u16)
    }

    /// Major `General_Category` group.
    #[inline]
    pub const fn major_category(self) -> MajorCategory {
        match (self.0 >> 13) & 0x7 {
            1 => MajorCategory::Letter,
            2 => MajorCategory::Mark,
            3 => MajorCategory::Number,
            4 => MajorCategory::Punctuation,
            5 => MajorCategory::Symbol,
            6 => MajorCategory::Separator,
            _ => MajorCategory::Other,
        }
    }

    /// Joining type.
    #[inline]
    pub const fn joining_type(self) -> JoiningType {
        match (self.0 >> 16) & 0x7 {
            1 => JoiningType::JoinCausing,
            2 => JoiningType::Dual,
            3 => JoiningType::Left,
            4 => JoiningType::Right,
            5 => JoiningType::Transparent,
            _ => JoiningType::NonJoining,
        }
    }

    /// Whether the scalar is a combining mark (`Mn`, `Mc` or `Me`).
    #[inline]
    pub const fn is_mark(self) -> bool {
        (self.0 & (1 << 19)) != 0
    }

    /// Whether the scalar has `NFC_Quick_Check = Yes`.
    #[inline]
    pub const fn is_nfc_quick_check_yes(self) -> bool {
        (self.0 & (1 << 25)) == 0
    }

    /// Compact canonical combining class index (0 iff `CCC == 0`).
    #[inline]
    pub const fn ccc_idx(self) -> usize {
        ((self.0 >> 26) & 0x3F) as usize
    }

    /// Whether `Canonical_Combining_Class == 0`.
    #[inline]
    pub const fn ccc_is_zero(self) -> bool {
        (self.0 & (0x3F << 26)) == 0
    }

    /// Whether `CCC == 0` and `NFC_Quick_Check = Yes` (a segment-starting NFC starter).
    #[inline]
    pub const fn is_nfc_starter_yes(self) -> bool {
        (self.0 & ((0x3F << 26) | (1 << 25))) == 0
    }

    /// Whether the scalar's canonical decomposition begins with a non-mark (resetting a mark run).
    #[inline]
    pub const fn nfd_resets_mark_run(self) -> bool {
        (self.0 & (1 << 32)) != 0
    }

    /// Number of combining marks (`0..=3`) contributed by the scalar's canonical decomposition.
    #[inline]
    pub const fn nfd_mark_count(self) -> u8 {
        #[allow(clippy::cast_possible_truncation)]
        {
            ((self.0 >> 33) & 0x3) as u8
        }
    }

    /// Whether the scalar has a non-Hangul canonical decomposition.
    #[inline]
    pub const fn has_non_hangul_decomp(self) -> bool {
        (self.0 & (1 << 35)) != 0
    }

    /// Whether the scalar can appear as the first element of a canonical composition pair
    /// (including algorithmic Hangul `L` and `LV`).
    #[inline]
    pub const fn can_compose_first(self) -> bool {
        (self.0 & (1 << 36)) != 0
    }

    /// Whether the scalar can appear as the second element of a canonical composition pair
    /// (including algorithmic Hangul `V` and `T`).
    #[inline]
    pub const fn can_compose_second(self) -> bool {
        (self.0 & (1 << 37)) != 0
    }

    /// Whether the scalar has `(GCB=Other, EP=0, InCB=None)` grapheme properties.
    #[inline]
    pub const fn is_grapheme_neutral(self) -> bool {
        ((self.0 >> 20) & 0x1F) == 0
    }

    /// Whether the scalar is a valid grapheme class index (internal).
    #[inline]
    pub(crate) const fn grapheme_class(self) -> usize {
        ((self.0 >> 20) & 0x1F) as usize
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
    pub grapheme_classes: usize,
    pub grapheme_extender_mask: u32,
    pub grapheme_dfa: &'static [u8],
    pub script_codes: &'static [u8],
    pub script_sets: &'static [ScriptSet],
    pub letter_scripts: &'static [(u32, u16, u16)],
    pub mark_scripts: &'static [(u32, u16, u16)],
    pub flag_ids_bytes: &'static [u8],
    pub flag_ids_offsets: &'static [u16],
    pub rgi_flag_ids_bytes: &'static [u8],
    pub rgi_flag_ids_offsets: &'static [u16],
    pub canonical_decomposition_keys: &'static [u32],
    pub canonical_decomposition_offsets: &'static [u16],
    pub canonical_decomposition_chars: &'static [u32],
    pub has_non_mark_ccc: bool,
    pub composition: &'static [u64],
    pub modern_hangul_lead: fn(char) -> bool,
    pub compose_hangul: fn(char, char) -> Result<Option<char>, normalization::NormalizationError>,
    pub decompose_hangul: fn(char) -> Option<([u32; 3], usize)>,
    pub standardized_variants: &'static [u32],
    pub has_ivd_data: bool,
    #[cfg(feature = "ivd")]
    pub ivd_selector_sets: &'static [u32],
    #[cfg(feature = "ivd")]
    pub ivd_block_first: &'static [u32],
    #[cfg(feature = "ivd")]
    pub ivd_block_offsets: &'static [u16],
    #[cfg(feature = "ivd")]
    pub ivd_stream: &'static [u8],
    pub has_emoji_data: bool,
    #[cfg(feature = "emoji")]
    pub emoji_records: &'static [(u16, u8, u8)],
    #[cfg(feature = "emoji")]
    pub emoji_arcs: &'static [u32],
    #[cfg(feature = "emoji")]
    pub emoji_prefix_multiplier: u32,
    #[cfg(feature = "emoji")]
    pub text_presentation: &'static [u32],
    /// 256-bit bitmap over BMP pages (`cp >> 8` in `0..256`) that contain at least one emoji
    /// trie root starter or text-presentation base.
    #[cfg(feature = "emoji")]
    pub emoji_bmp_pages: [u64; 4],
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

#[cfg(feature = "emoji")]
#[cfg_attr(
    not(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only)),
    allow(dead_code)
)]
#[allow(clippy::indexing_slicing)] // All indices are explicitly bounds-checked below.
const fn build_emoji_bmp_pages(
    records: &[(u16, u8, u8)],
    arcs: &[u32],
    text_presentation: &[u32],
) -> [u64; 4] {
    let mut pages = [0u64; 4];
    if records.len() >= 2 {
        let start = records[0].0 as usize;
        let end = records[1].0 as usize;
        let mut i = start;
        while i < end && i < arcs.len() {
            let cp = arcs[i] >> 11;
            if cp < 0x10000 {
                let page = (cp >> 8) as usize;
                pages[page / 64] |= 1u64 << (page % 64);
            }
            i += 1;
        }
    }
    let mut i = 0usize;
    while i < text_presentation.len() {
        let cp = text_presentation[i];
        if cp < 0x10000 {
            let page = (cp >> 8) as usize;
            pages[page / 64] |= 1u64 << (page % 64);
        }
        i += 1;
    }
    pages
}

#[cfg_attr(
    not(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only)),
    allow(dead_code)
)]
#[allow(clippy::indexing_slicing)] // All indices stay within `leaf.len()`.
const fn has_non_mark_ccc_from_leaf(leaf: &[u64]) -> bool {
    let mut i = 0usize;
    while i < leaf.len() {
        let row = leaf[i];
        if (row & (0x3F << 26)) != 0 && (row & (1 << 19)) == 0 {
            return true;
        }
        i += 1;
    }
    false
}

/// The backend of an edition whose generated tables are in modules `$properties` and `$names`
/// in scope and whose normalization tables are in `$normalization`, with its name and anatomy
/// table statics. Every edition uses this one definition, so editions differ only in their tables.
#[cfg_attr(
    not(any(feature = "edition-u18", edition_fixture, edition_fixture_unicode_only)),
    allow(unused_macros)
)]
macro_rules! edition_backend {
    (
        $properties:ident,
        $names:ident,
        $($normalization:ident)::+,
        $compressed_names:path,
        $anatomy:path
    ) => {
        crate::EditionBackend {
            id: $properties::EDITION_ID,
            digest: $properties::EDITION_DIGEST,
            manifest_json: $properties::EDITION_MANIFEST_JSON,
            unicode_version: $properties::UNICODE_VERSION,
            emoji_version: $properties::EMOJI_VERSION,
            cldr_version: $properties::CLDR_VERSION,
            common_props: crate::CommonPropsSource::Paged {
                top: $properties::COMMON_PROPS_TOP,
                mid: $properties::COMMON_PROPS_MID,
                pages: $properties::COMMON_PROPS_PAGES,
                leaf: $properties::COMMON_PROPS_LEAF,
                ccc_values: $properties::CCC_VALUES,
            },
            grapheme_classes: $properties::GRAPHEME_CLASSES,
            grapheme_extender_mask: $properties::GRAPHEME_EXTENDER_MASK,
            grapheme_dfa: $properties::GRAPHEME_DFA,
            script_codes: $properties::SCRIPT_CODES,
            script_sets: $properties::SCRIPT_SETS,
            letter_scripts: $properties::LETTER_SCRIPTS,
            mark_scripts: $properties::MARK_SCRIPTS,
            #[cfg(feature = "emoji")]
            flag_ids_bytes: &[],
            #[cfg(feature = "emoji")]
            flag_ids_offsets: &[],
            #[cfg(feature = "emoji")]
            rgi_flag_ids_bytes: &[],
            #[cfg(feature = "emoji")]
            rgi_flag_ids_offsets: &[],
            #[cfg(not(feature = "emoji"))]
            flag_ids_bytes: $properties::FLAG_IDS_BYTES,
            #[cfg(not(feature = "emoji"))]
            flag_ids_offsets: $properties::FLAG_IDS_OFFSETS,
            #[cfg(not(feature = "emoji"))]
            rgi_flag_ids_bytes: $properties::RGI_FLAG_IDS_BYTES,
            #[cfg(not(feature = "emoji"))]
            rgi_flag_ids_offsets: $properties::RGI_FLAG_IDS_OFFSETS,
            canonical_decomposition_keys: $($normalization)::+::CANONICAL_DECOMPOSITION_KEYS,
            canonical_decomposition_offsets:
                $($normalization)::+::CANONICAL_DECOMPOSITION_OFFSETS,
            canonical_decomposition_chars:
                $($normalization)::+::CANONICAL_DECOMPOSITION_CHARS,
            has_non_mark_ccc: crate::has_non_mark_ccc_from_leaf($properties::COMMON_PROPS_LEAF),
            composition: $($normalization)::+::COMPOSITION,
            modern_hangul_lead: $($normalization)::+::unicode_modern_hangul_lead,
            compose_hangul: $($normalization)::+::unicode_compose_hangul,
            decompose_hangul: $($normalization)::+::unicode_decompose_hangul,
            standardized_variants: $properties::STANDARDIZED_VARIANTS,
            has_ivd_data: cfg!(feature = "ivd"),
            #[cfg(feature = "ivd")]
            ivd_selector_sets: $properties::IVD_SELECTOR_SETS,
            #[cfg(feature = "ivd")]
            ivd_block_first: $properties::IVD_BLOCK_FIRST,
            #[cfg(feature = "ivd")]
            ivd_block_offsets: $properties::IVD_BLOCK_OFFSETS,
            #[cfg(feature = "ivd")]
            ivd_stream: $properties::IVD_STREAM,
            has_emoji_data: cfg!(feature = "emoji"),
            #[cfg(feature = "emoji")]
            emoji_records: $properties::EMOJI_RECORDS,
            #[cfg(feature = "emoji")]
            emoji_arcs: $properties::EMOJI_ARCS,
            #[cfg(feature = "emoji")]
            emoji_prefix_multiplier: $properties::EMOJI_PREFIX_MULTIPLIER,
            #[cfg(feature = "emoji")]
            text_presentation: $properties::TEXT_PRESENTATION,
            #[cfg(feature = "emoji")]
            emoji_bmp_pages: crate::build_emoji_bmp_pages(
                $properties::EMOJI_RECORDS,
                $properties::EMOJI_ARCS,
                $properties::TEXT_PRESENTATION,
            ),
            scalar_name_prefixes: $names::SCALAR_NAME_PREFIXES,
            has_hangul_names: true,
            has_scalar_names: cfg!(feature = "scalar-names"),
            #[cfg(feature = "scalar-names")]
            compressed_names: Some(&$compressed_names),
            has_anatomy: cfg!(feature = "anatomy"),
            #[cfg(feature = "anatomy")]
            anatomy: Some(&$anatomy),
        }
    };
}

#[cfg(feature = "edition-u18")]
static U18_BACKEND: EditionBackend = edition_backend!(
    generated_properties,
    generated_scalar_names,
    normalization::tables,
    names::U18_COMPRESSED_NAMES,
    anatomy::U18_ANATOMY_TABLES
);

#[cfg(any(edition_fixture, edition_fixture_unicode_only))]
mod fixture_edition;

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

/// The first selector of Ideographic Variation Sequences; the tables hold VS17 to VS48.
#[cfg(feature = "ivd")]
const IVD_FIRST_SELECTOR: u32 = 0xE0100;

/// Whether `(base, selector)` is a registered Ideographic Variation Sequence. Each base is one
/// byte in its block of the stream: its gap from the previous base in the top three bits (0 when
/// a ULEB128 gap follows; ignored for a block's first base) and its selector set below.
#[cfg(feature = "ivd")]
fn is_ivd_sequence(backend: &EditionBackend, base: char, selector: char) -> bool {
    let Some(bit) = (selector as u32)
        .checked_sub(IVD_FIRST_SELECTOR)
        .filter(|&bit| bit < 32)
    else {
        return false;
    };
    let target = base as u32;
    let firsts = backend.ivd_block_first;
    let Some(block) = firsts
        .partition_point(|&first| first <= target)
        .checked_sub(1)
    else {
        return false;
    };
    let (Some(&first), Some(&start), Some(&end)) = (
        firsts.get(block),
        backend.ivd_block_offsets.get(block),
        backend.ivd_block_offsets.get(block + 1),
    ) else {
        return false;
    };
    let Some(mut slice) = backend.ivd_stream.get(usize::from(start)..usize::from(end)) else {
        return false;
    };
    let mut cur = first;
    let mut head = true;
    while let Some((&byte, rest)) = slice.split_first() {
        slice = rest;
        if !head {
            let mut gap = u32::from(byte >> 5);
            if gap == 0 {
                let mut shift = 0u32;
                loop {
                    let Some((&b, rest)) = slice.split_first() else {
                        return false;
                    };
                    slice = rest;
                    if shift > 28 {
                        return false;
                    }
                    gap |= u32::from(b & 0x7F) << shift;
                    if b & 0x80 == 0 {
                        break;
                    }
                    shift += 7;
                }
            }
            let Some(next) = cur.checked_add(gap) else {
                return false;
            };
            cur = next;
        }
        head = false;
        if cur >= target {
            return cur == target
                && backend
                    .ivd_selector_sets
                    .get(usize::from(byte & 0x1F))
                    .is_some_and(|&set| set >> bit & 1 == 1);
        }
    }
    false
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
    /// Pinned Unicode 18.0.0 / Emoji 18.0 / CLDR 49 edition (`u18.0r1`).
    #[cfg(feature = "edition-u18")]
    pub const U18: Self = Self {
        backend: &U18_BACKEND,
    };

    /// The test-only fixture edition (`u18.0r99`), which only edition-matrix test
    /// builds compile. [fixture_edition.rs](fixture_edition.rs)
    #[cfg(any(edition_fixture, edition_fixture_unicode_only))]
    pub const TEST_FIXTURE: Self = Self {
        backend: &fixture_edition::BACKEND,
    };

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

    /// Look up packed common properties for `scalar` in a single table lookup.
    #[inline]
    pub fn scalar_props(&self, scalar: char) -> ScalarProps {
        ScalarProps(self.backend.common_props.lookup(scalar))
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

    /// Whether `scalar` extends a preceding grapheme cluster (`Extend` or `SpacingMark` under UAX #29),
    /// using already-fetched [`ScalarProps`].
    #[inline]
    pub const fn is_grapheme_extender_props(&self, props: ScalarProps) -> bool {
        ((self.backend.grapheme_extender_mask >> props.grapheme_class()) & 1) != 0
    }

    /// Whether `scalar` extends a preceding grapheme cluster (`Extend` or `SpacingMark` under UAX #29).
    pub fn is_grapheme_extender(&self, scalar: char) -> bool {
        grapheme::is_extender_in(self.backend, scalar)
    }

    /// Look up a concrete script handle by its UCD short script name (for example `"Latn"`).
    pub const fn script_from_name(&self, name: &str) -> Option<Script> {
        if name.len() != 4 {
            return None;
        }
        let codes = self.backend.script_codes;
        let count = codes.len() / 4;
        let mut lo = 0usize;
        let mut hi = count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (_, right) = codes.split_at(mid * 4);
            if right.len() < 4 {
                return None;
            }
            let (entry, _) = right.split_at(4);
            match cmp_bytes(entry, name.as_bytes()) {
                Ordering::Equal => {
                    if mid > u16::MAX as usize {
                        return None;
                    }
                    #[allow(clippy::cast_possible_truncation)]
                    return Some(Script::from_bit(mid as u16));
                }
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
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
        script_range_value(
            self.backend.letter_scripts,
            self.backend.script_sets,
            scalar,
        )
    }

    /// Effective scripts for a letter together with its inclusive code-point range `(start, end)`.
    #[inline]
    pub fn letter_scripts_range(&self, scalar: char) -> Option<(u32, u32, ScriptSet)> {
        let table = self.backend.letter_scripts;
        let cp = u32::from(scalar);
        let next = table.partition_point(|&(start, _, _)| start <= cp);
        let &(start, len_minus_1, set_idx) = next.checked_sub(1).and_then(|i| table.get(i))?;
        let end = start.checked_add(u32::from(len_minus_1))?;
        if cp <= end {
            let set = self
                .backend
                .script_sets
                .get(usize::from(set_idx))
                .copied()?;
            Some((start, end, set))
        } else {
            None
        }
    }

    /// Effective scripts for a combining mark, excluding Common and Inherited, under this edition.
    pub fn mark_scripts(&self, scalar: char) -> Option<ScriptSet> {
        script_range_value(self.backend.mark_scripts, self.backend.script_sets, scalar)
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

    /// Whether `id` is an RGI emoji flag tag payload (`RGI_Emoji_Tag_Sequence`) under this edition.
    pub fn is_rgi_flag_id(&self, id: &str) -> bool {
        #[cfg(feature = "emoji")]
        if self.has_emoji_data() && self.backend.rgi_flag_ids_offsets.is_empty() {
            return self.flag_id_has_fact(id, emoji::SequenceFacts::RGI);
        }
        Self::lookup_flag_id(
            self.backend.rgi_flag_ids_bytes,
            self.backend.rgi_flag_ids_offsets,
            id,
        )
    }

    /// Whether `id` is a valid CLDR Annex C flag tag payload under this edition.
    pub fn is_flag_id(&self, id: &str) -> bool {
        #[cfg(feature = "emoji")]
        if self.has_emoji_data() && self.backend.flag_ids_offsets.is_empty() {
            return self.flag_id_has_fact(id, emoji::SequenceFacts::VALID_FLAG_TAG);
        }
        Self::lookup_flag_id(
            self.backend.flag_ids_bytes,
            self.backend.flag_ids_offsets,
            id,
        )
    }

    #[cfg(feature = "emoji")]
    fn flag_id_has_fact(&self, id: &str, fact: emoji::SequenceFacts) -> bool {
        let Some(mut cursor) = self.emoji_cursor().step('\u{1F3F4}') else {
            return false;
        };
        for byte in id.bytes() {
            if !(0x20..=0x7E).contains(&byte) {
                return false;
            }
            let Some(tag) = char::from_u32(0xE0000 + u32::from(byte)) else {
                return false;
            };
            let Some(next) = cursor.step(tag) else {
                return false;
            };
            cursor = next;
        }
        cursor
            .step('\u{E007F}')
            .is_some_and(|end| end.facts().contains(fact))
    }

    fn lookup_flag_id(bytes: &[u8], offsets: &[u16], id: &str) -> bool {
        let target = id.as_bytes();
        let mut lo = 0usize;
        let mut hi = offsets.len().saturating_sub(1);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (Some(&start), Some(&end)) = (offsets.get(mid), offsets.get(mid + 1)) else {
                return false;
            };
            let Some(entry) = bytes.get(usize::from(start)..usize::from(end)) else {
                return false;
            };
            match entry.cmp(target) {
                Ordering::Equal => return true,
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
            }
        }
        false
    }

    /// Create a grapheme-boundary scanner for this edition.
    pub const fn grapheme_boundaries(&self) -> grapheme::Boundaries {
        grapheme::Boundaries::for_edition(*self)
    }

    /// Visit extended grapheme clusters in `text` under this edition, each with its byte offset.
    /// The first error `visit` returns ends the visit and is returned.
    pub fn grapheme_clusters<E: From<grapheme::InvalidCluster>>(
        &self,
        text: &str,
        closed: bool,
        visit: impl FnMut(usize, &str) -> Result<(), E>,
    ) -> Result<(), E> {
        grapheme::clusters_for_edition(*self, text, closed, visit)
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

    /// Normalize `input` to NFC scalar values into `scratch` under this edition, returning the
    /// borrowed slice of composed scalars without copying them into a separate buffer.
    pub fn nfc_into_scratch<'s, M: Meter + ?Sized>(
        &self,
        input: &str,
        meter: &mut M,
        scratch: &'s mut normalization::NormalizationScratch,
    ) -> Result<&'s [char], M::Error>
    where
        M::Error: From<normalization::NormalizationError>,
    {
        normalization::nfc_into_scratch_for_edition(*self, input, meter, scratch)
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

    /// Canonical combining class (`ccc`) of `scalar` from already-fetched [`ScalarProps`].
    #[inline]
    pub fn combining_class_props(&self, props: ScalarProps) -> u8 {
        self.backend.common_props.ccc_value(props)
    }

    /// Canonical combining class (`ccc`) of `scalar` under this edition.
    #[inline]
    pub fn combining_class(&self, scalar: char) -> u8 {
        self.combining_class_props(self.scalar_props(scalar))
    }

    /// Canonical decomposition scalar values of `scalar` under this edition, if any.
    pub fn decomposition_values(
        &self,
        scalar: char,
    ) -> Result<Option<&'static [u32]>, normalization::NormalizationError> {
        normalization::tables::decomposition_values_for_scalar_in(self.backend, scalar)
    }

    /// Whether `scalar` has `NFC_Quick_Check = Yes` under this edition.
    pub fn is_nfc_quick_check_yes(&self, scalar: char) -> bool {
        !self.backend.is_nfc_not_yes(scalar)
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

    /// Whether Ideographic Variation Database (IVD) sequence tables are compiled in for this edition.
    pub const fn has_ivd_data(&self) -> bool {
        self.backend.has_ivd_data
    }

    /// Whether emoji sequence and text-presentation tables are compiled in for this edition.
    pub const fn has_emoji_data(&self) -> bool {
        self.backend.has_emoji_data
    }

    /// Create a cursor positioned at the root of the emoji sequence trie for this edition.
    pub const fn emoji_cursor(&self) -> emoji::EmojiCursor {
        emoji::EmojiCursor::new(*self)
    }

    /// Canonically compose `(first, second)` under this edition, if a primary composite exists.
    pub fn compose_pair(
        &self,
        first: char,
        second: char,
    ) -> Result<Option<char>, normalization::NormalizationError> {
        normalization::tables::compose_in(self.backend, first, second)
    }

    /// Whether `scalar` followed by U+FE0E is a registered text-presentation pair under this edition.
    pub fn text_presentation_base(&self, scalar: char) -> bool {
        emoji::text_presentation_base_in(self.backend, scalar)
    }

    /// Whether this edition has any non-mark scalar with nonzero `Canonical_Combining_Class`.
    #[inline]
    pub fn has_non_mark_ccc(&self) -> bool {
        self.backend.has_non_mark_ccc
    }

    /// Whether `scalar` has a non-Hangul canonical decomposition in this edition.
    #[inline]
    pub fn has_non_hangul_canonical_decomposition(&self, scalar: char) -> bool {
        self.scalar_props(scalar).has_non_hangul_decomp()
    }

    /// Whether `scalar` can start a listed emoji sequence or registered text-presentation pair.
    #[inline]
    pub fn is_emoji_starter(&self, scalar: char) -> bool {
        #[cfg(feature = "emoji")]
        {
            let cp = u32::from(scalar);
            if cp < 0x00A9 && !matches!(cp, 0x23 | 0x2A | 0x30..=0x39) {
                return false;
            }
            if cp < 0x10000 {
                let page = (cp >> 8) as usize;
                let word = match page / 64 {
                    0 => self.backend.emoji_bmp_pages[0],
                    1 => self.backend.emoji_bmp_pages[1],
                    2 => self.backend.emoji_bmp_pages[2],
                    _ => self.backend.emoji_bmp_pages[3],
                };
                if (word & (1u64 << (page % 64))) == 0 {
                    return false;
                }
            }
            self.emoji_cursor().step(scalar).is_some() || self.text_presentation_base(scalar)
        }
        #[cfg(not(feature = "emoji"))]
        {
            let _ = scalar;
            false
        }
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
        #[cfg(feature = "ivd")]
        if self.has_ivd_data() && is_ivd_sequence(self.backend, base, selector) {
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

    /// Write the name [`scalar_display_name`](Self::scalar_display_name) gives to `out`,
    /// allocating nothing, and return whether `scalar` has one. A writer that must not abort on
    /// an allocation failure uses this.
    ///
    /// # Errors
    ///
    /// The error `out` returns.
    pub fn write_scalar_display_name(
        &self,
        scalar: char,
        out: &mut (impl std::fmt::Write + ?Sized),
    ) -> Result<bool, std::fmt::Error> {
        names::write_scalar_display_name_in(self.backend, scalar, out)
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
            let id = self.backend.anatomy?.raw_script(scalar)?;
            Some(RawScript::new(self.backend, id))
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = scalar;
            None
        }
    }

    /// Raw UCD `Script_Extensions` of `scalar` (its raw `Script` when absent from
    /// `ScriptExtensions.txt`, per UAX #24) under this edition, or `None` when `anatomy` is
    /// disabled.
    pub fn script_extensions(&self, scalar: char) -> Option<ScriptExtensions> {
        #[cfg(feature = "anatomy")]
        {
            let ids = self.backend.anatomy?.script_extensions(scalar)?;
            Some(ScriptExtensions::new(self.backend, ids))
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
        {
            let backend = self.backend;
            let count = backend.anatomy.map_or(0, |tables| tables.script_count);
            (0..count).map(move |id| RawScript::new(backend, id))
        }
        #[cfg(not(feature = "anatomy"))]
        {
            std::iter::empty()
        }
    }

    /// Look up a raw UCD `Script` by its four-letter ISO-15924 code (for example `"Latn"`,
    /// `"Zyyy"`, `"Zinh"`, `"Zzzz"`), or `None` if unknown or when `anatomy` is disabled.
    pub fn raw_script_from_code(&self, code: &str) -> Option<RawScript> {
        #[cfg(feature = "anatomy")]
        {
            let id = self.backend.anatomy?.raw_script_from_code(code)?;
            Some(RawScript::new(self.backend, id))
        }
        #[cfg(not(feature = "anatomy"))]
        {
            let _ = code;
            None
        }
    }
}

/// Dyn-compatible scratch-storage meter for normalization: decides whether its scratch buffers
/// may grow. The provided methods reserve nothing, for callers that bound storage otherwise.
pub trait Meter {
    type Error;

    /// Request `delta_bytes` of additional scratch heap capacity prior to allocation.
    fn reserve_scratch_bytes(&mut self, _delta_bytes: usize) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Release `delta_bytes` of previously reserved scratch heap capacity.
    fn release_scratch_bytes(&mut self, _delta_bytes: usize) {}
}

impl<M: Meter + ?Sized> Meter for &mut M {
    type Error = M::Error;

    fn reserve_scratch_bytes(&mut self, delta_bytes: usize) -> Result<(), Self::Error> {
        (**self).reserve_scratch_bytes(delta_bytes)
    }

    fn release_scratch_bytes(&mut self, delta_bytes: usize) {
        (**self).release_scratch_bytes(delta_bytes);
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

pub(crate) fn script_range_value(
    table: &[(u32, u16, u16)],
    sets: &[ScriptSet],
    scalar: char,
) -> Option<ScriptSet> {
    let cp = u32::from(scalar);
    let next = table.partition_point(|&(start, _, _)| start <= cp);
    let &(start, len_minus_1, set_idx) = next.checked_sub(1).and_then(|i| table.get(i))?;
    let end = start.checked_add(u32::from(len_minus_1))?;
    if cp <= end {
        sets.get(usize::from(set_idx)).copied()
    } else {
        None
    }
}

#[cfg(test)]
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
        /// The meter refused scratch storage.
        Exhausted,
        Normalization(NormalizationError),
        Cluster,
        /// A visit asked to stop.
        Stopped,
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

    /// A scratch meter that grants up to `limit` bytes and counts what is held.
    struct TestMeter {
        limit: usize,
        held: usize,
    }

    impl TestMeter {
        fn unlimited() -> Self {
            Self::with_limit(usize::MAX)
        }

        fn with_limit(limit: usize) -> Self {
            Self { limit, held: 0 }
        }
    }

    impl Meter for TestMeter {
        type Error = TestError;

        fn reserve_scratch_bytes(&mut self, delta_bytes: usize) -> Result<(), Self::Error> {
            let held = self.held.saturating_add(delta_bytes);
            if held > self.limit {
                return Err(TestError::Exhausted);
            }
            self.held = held;
            Ok(())
        }

        fn release_scratch_bytes(&mut self, delta_bytes: usize) {
            self.held = self.held.saturating_sub(delta_bytes);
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
    static TEST_SCRIPT_CODES: &[u8] = b"TstATstB";
    static TEST_SCRIPT_SETS: &[ScriptSet] = &[
        ScriptSet::from_raw([1, 0, 0]),
        ScriptSet::from_raw([2, 0, 0]),
    ];
    static TEST_LETTER_SCRIPTS: &[(u32, u16, u16)] = &[(0x31, 0, 1), (0x41, 0, 0)];
    static TEST_MARK_SCRIPTS: &[(u32, u16, u16)] = &[(0x5A, 0, 0)];
    static TEST_JOINING_TYPE: &[(u32, u32, JoiningType)] = &[(0x41, 0x41, JoiningType::Dual)];
    static TEST_FLAG_IDS_BYTES: &[u8] = b"zz01zz99";
    static TEST_FLAG_IDS_OFFSETS: &[u16] = &[0, 4, 8];
    static TEST_RGI_FLAG_IDS_BYTES: &[u8] = b"zz01";
    static TEST_RGI_FLAG_IDS_OFFSETS: &[u16] = &[0, 4];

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
    static TEST_COMBINING_CLASS: &[u32] = &[
        (0x42 << 8) | 220, // 'B'
        (0x43 << 8) | 230, // 'C'
    ];
    static TEST_DECOMPOSITION_KEYS: &[u32] = &[0x41]; // 'A' -> ['D', 'C', 'B']
    static TEST_DECOMPOSITION_OFFSETS: &[u16] = &[0, 3];
    static TEST_DECOMPOSITION_CHARS: &[u32] = &[0x44, 0x43, 0x42];
    static TEST_COMPOSITION: &[u64] = &[
        (0x44 << 42) | (0x42 << 21) | 0x45, // 'D' + 'B' -> 'E'
    ];
    static TEST_STANDARDIZED_VARIANTS: &[u32] = &[((0x41u32) << 9) | 5]; // ('A', '\u{FE00}')
    #[cfg(feature = "ivd")]
    static TEST_IVD_SELECTOR_SETS: &[u32] = &[1]; // U+E0100 alone
    #[cfg(feature = "ivd")]
    static TEST_IVD_BLOCK_FIRST: &[u32] = &[0x42]; // 'B'
    #[cfg(feature = "ivd")]
    static TEST_IVD_BLOCK_OFFSETS: &[u16] = &[0, 1];
    #[cfg(feature = "ivd")]
    static TEST_IVD_STREAM: &[u8] = &[0];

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
    static TEST_TEXT_PRESENTATION: &[u32] = &[0x7A];

    pub(crate) static TEST_EDITION_BACKEND: EditionBackend = EditionBackend {
        id: "u99",
        digest: "0000000000000000000000000000000000000000000000000000000000000001",
        manifest_json: "{\"id\":\"u99\",\"manifest_schema\":1}",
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
            combining_class: TEST_COMBINING_CLASS,
            decomposition_keys: TEST_DECOMPOSITION_KEYS,
            composition: TEST_COMPOSITION,
        },
        grapheme_classes: generated_properties::GRAPHEME_CLASSES,
        grapheme_extender_mask: generated_properties::GRAPHEME_EXTENDER_MASK,
        grapheme_dfa: generated_properties::GRAPHEME_DFA,
        script_codes: TEST_SCRIPT_CODES,
        script_sets: TEST_SCRIPT_SETS,
        letter_scripts: TEST_LETTER_SCRIPTS,
        mark_scripts: TEST_MARK_SCRIPTS,
        flag_ids_bytes: TEST_FLAG_IDS_BYTES,
        flag_ids_offsets: TEST_FLAG_IDS_OFFSETS,
        rgi_flag_ids_bytes: TEST_RGI_FLAG_IDS_BYTES,
        rgi_flag_ids_offsets: TEST_RGI_FLAG_IDS_OFFSETS,
        canonical_decomposition_keys: TEST_DECOMPOSITION_KEYS,
        canonical_decomposition_offsets: TEST_DECOMPOSITION_OFFSETS,
        canonical_decomposition_chars: TEST_DECOMPOSITION_CHARS,
        has_non_mark_ccc: true,
        composition: TEST_COMPOSITION,
        modern_hangul_lead: test_modern_hangul_lead,
        compose_hangul: test_compose_hangul,
        decompose_hangul: test_decompose_hangul,
        standardized_variants: TEST_STANDARDIZED_VARIANTS,
        has_ivd_data: cfg!(feature = "ivd"),
        #[cfg(feature = "ivd")]
        ivd_selector_sets: TEST_IVD_SELECTOR_SETS,
        #[cfg(feature = "ivd")]
        ivd_block_first: TEST_IVD_BLOCK_FIRST,
        #[cfg(feature = "ivd")]
        ivd_block_offsets: TEST_IVD_BLOCK_OFFSETS,
        #[cfg(feature = "ivd")]
        ivd_stream: TEST_IVD_STREAM,
        has_emoji_data: cfg!(feature = "emoji"),
        #[cfg(feature = "emoji")]
        emoji_records: TEST_EMOJI_RECORDS,
        #[cfg(feature = "emoji")]
        emoji_arcs: TEST_EMOJI_ARCS,
        #[cfg(feature = "emoji")]
        emoji_prefix_multiplier: 31,
        #[cfg(feature = "emoji")]
        text_presentation: TEST_TEXT_PRESENTATION,
        #[cfg(feature = "emoji")]
        emoji_bmp_pages: build_emoji_bmp_pages(
            TEST_EMOJI_RECORDS,
            TEST_EMOJI_ARCS,
            TEST_TEXT_PRESENTATION,
        ),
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
        let edition = Edition::U18;
        assert_eq!(edition.id(), "u18.0r1");
        assert_eq!(
            edition.digest(),
            "89a772f732d54cee75484d0534adf822bf7bac1f7a8fbeddde61163a6c9f86de"
        );
        assert_eq!(edition.unicode_version(), "18.0.0");
        assert_eq!(edition.emoji_version(), "18.0");
        assert_eq!(edition.cldr_version(), "49");
        assert!(edition.manifest_json().starts_with("{\"algorithms\":"));
        assert!(
            edition
                .manifest_json()
                .ends_with(",\"id\":\"u18.0r1\",\"manifest_schema\":1,\"unicode\":\"18.0.0\"}")
        );
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn edition_trait_contracts_and_metadata_for_test_edition() {
        assert_ne!(TEST_EDITION, Edition::U18);
        let mut set = HashSet::new();
        set.insert(Edition::U18);
        set.insert(TEST_EDITION);
        assert_eq!(set.len(), 2);

        assert_eq!(TEST_EDITION.id(), "u99");
        assert_eq!(
            TEST_EDITION.digest(),
            "0000000000000000000000000000000000000000000000000000000000000001"
        );
        assert_eq!(
            TEST_EDITION.manifest_json(),
            "{\"id\":\"u99\",\"manifest_schema\":1}"
        );
        assert_eq!(TEST_EDITION.unicode_version(), "99.0.0");
        assert_eq!(TEST_EDITION.emoji_version(), "99.0");
        assert_eq!(TEST_EDITION.cldr_version(), "99");
        assert!(format!("{TEST_EDITION:?}").contains("u99"));
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn dispatches_properties_through_edition_backend() {
        assert_eq!(TEST_EDITION.scalar_classes('A'), ScalarClasses::WHITE_SPACE);
        assert_eq!(TEST_EDITION.scalar_classes(' '), ScalarClasses::EMPTY);
        assert_eq!(Edition::U18.scalar_classes('A'), ScalarClasses::EMPTY);
        assert_eq!(Edition::U18.scalar_classes(' '), ScalarClasses::WHITE_SPACE);

        assert!(TEST_EDITION.is_mark('Z'));
        assert!(!TEST_EDITION.is_mark('\u{0301}'));
        assert!(!Edition::U18.is_mark('Z'));
        assert!(Edition::U18.is_mark('\u{0301}'));

        let test_a = TEST_EDITION.script_from_name("TstA").unwrap();
        let test_b = TEST_EDITION.script_from_name("TstB").unwrap();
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
        let thai = Edition::U18.script_from_name("Thai").unwrap();
        assert_eq!(
            Edition::U18.mark_scripts('\u{0E35}'),
            Some(ScriptSet::singleton(thai))
        );
        assert_eq!(TEST_EDITION.major_category('A'), MajorCategory::Symbol);
        assert_eq!(Edition::U18.major_category('A'), MajorCategory::Letter);
        assert_eq!(Edition::U18.major_category('\u{0301}'), MajorCategory::Mark);
        assert_eq!(Edition::U18.major_category('1'), MajorCategory::Number);
        assert_eq!(Edition::U18.major_category('#'), MajorCategory::Punctuation);
        assert_eq!(Edition::U18.major_category('='), MajorCategory::Symbol);
        assert_eq!(Edition::U18.major_category(' '), MajorCategory::Separator);
        assert_eq!(Edition::U18.major_category('\n'), MajorCategory::Other);
        assert_ne!(
            Edition::U18.letter_scripts('A'),
            TEST_EDITION.letter_scripts('A')
        );
        assert_eq!(Edition::U18.letter_scripts('1'), None);

        assert_eq!(TEST_EDITION.joining_type('A'), JoiningType::Dual);
        assert_eq!(
            TEST_EDITION.joining_type('\u{0628}'),
            JoiningType::NonJoining
        );
        assert_eq!(Edition::U18.joining_type('A'), JoiningType::NonJoining);
        assert_eq!(Edition::U18.joining_type('\u{0628}'), JoiningType::Dual);

        assert!(TEST_EDITION.is_flag_id("zz01"));
        assert!(!TEST_EDITION.is_flag_id("usca"));
        assert!(TEST_EDITION.is_rgi_flag_id("zz01"));
        assert!(!TEST_EDITION.is_rgi_flag_id("zz99"));
        assert!(!Edition::U18.is_flag_id("zz01"));
        assert!(Edition::U18.is_flag_id("usca"));
        assert!(Edition::U18.is_rgi_flag_id("gbeng"));
        assert!(Edition::U18.is_rgi_flag_id("gbsct"));
        assert!(Edition::U18.is_rgi_flag_id("gbwls"));
        assert!(!Edition::U18.is_rgi_flag_id("usca"));
        assert!(!Edition::U18.is_rgi_flag_id("usny"));
        assert!(!Edition::U18.is_rgi_flag_id("001"));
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
            edition
                .grapheme_clusters(text, true, |_, cluster| {
                    out.push(cluster.to_owned());
                    Ok::<(), TestError>(())
                })
                .unwrap();
            out
        };

        // Prepend ('B') + Extend ('A') stays one cluster in TEST_EDITION, splits in U18.
        assert_eq!(collect_starts(TEST_EDITION, "BA"), vec![true, false]);
        assert_eq!(collect_starts(Edition::U18, "BA"), vec![true, true]);
        assert_eq!(collect_clusters(TEST_EDITION, "BAC"), vec!["BA", "C"]);
        assert_eq!(collect_clusters(Edition::U18, "BAC"), vec!["B", "A", "C"]);

        // GB9c Indic conjunct: Linker ('X') + Consonant ('Y') in TEST_EDITION.
        assert_eq!(collect_clusters(TEST_EDITION, "XY"), vec!["XY"]);
        assert_eq!(collect_clusters(Edition::U18, "XY"), vec!["X", "Y"]);

        // GB11 Extended_Pictographic ('E') + ZWJ ('P') + Extended_Pictographic ('E') in TEST_EDITION.
        assert_eq!(collect_clusters(TEST_EDITION, "EPE"), vec!["EPE"]);
        assert_eq!(collect_clusters(Edition::U18, "EPE"), vec!["E", "P", "E"]);

        // GB12-13 Regional Indicators ('Q') pair in TEST_EDITION.
        assert_eq!(collect_clusters(TEST_EDITION, "QQQ"), vec!["QQ", "Q"]);
        assert_eq!(collect_clusters(Edition::U18, "QQQ"), vec!["Q", "Q", "Q"]);

        // grapheme_boundaries() helper and Boundaries::for_edition.
        let mut b_helper = Edition::U18.grapheme_boundaries();
        let mut b_default = grapheme::Boundaries::for_edition(Edition::U18);
        assert_eq!(b_helper.starts_cluster('B'), b_default.starts_cluster('B'));
        assert_eq!(b_helper.starts_cluster('A'), b_default.starts_cluster('A'));

        let u18 = Edition::U18;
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
        assert_eq!(Edition::U18.combining_class('\u{0301}'), 230);

        assert_eq!(
            TEST_EDITION.decomposition_values('A').unwrap(),
            Some(&[0x44, 0x43, 0x42][..])
        );
        assert_eq!(TEST_EDITION.decomposition_values('\u{00E9}').unwrap(), None);
        assert_eq!(Edition::U18.decomposition_values('A').unwrap(), None);
        assert_eq!(
            Edition::U18.decomposition_values('\u{00E9}').unwrap(),
            Some(&[0x65, 0x301][..])
        );

        assert!(TEST_EDITION.modern_hangul_lead('H'));
        assert!(!TEST_EDITION.modern_hangul_lead('\u{1100}'));
        assert!(Edition::U18.modern_hangul_lead('\u{1100}'));
        assert!(!Edition::U18.modern_hangul_lead('H'));

        assert_eq!(TEST_EDITION.compose_hangul('H', 'V').unwrap(), Some('K'));
        assert_eq!(
            TEST_EDITION.compose_hangul('\u{1100}', '\u{1161}').unwrap(),
            None
        );
        assert_eq!(
            Edition::U18.compose_hangul('\u{1100}', '\u{1161}').unwrap(),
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
            changes_for(Edition::U18, "xALe\u{0301}"),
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
        assert!(Edition::U18.emoji_cursor().step('\u{1F600}').is_some());
        assert_eq!(Edition::U18.emoji_cursor().step('x'), None);

        assert!(TEST_EDITION.text_presentation_base('z'));
        assert!(!TEST_EDITION.text_presentation_base('#'));
        assert!(Edition::U18.text_presentation_base('#'));
        assert!(!Edition::U18.text_presentation_base('z'));

        // Two distinct prefixes that share a minimized DFA suffix state must remain distinct cursors.
        let c1 = Edition::U18
            .emoji_cursor()
            .step('\u{1F44D}')
            .unwrap()
            .step('\u{1F3FB}')
            .unwrap();
        let c2 = Edition::U18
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
        let u18 = Edition::U18;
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
            if cfg!(feature = "ivd") {
                Some(VariationSequenceKind::Ideographic)
            } else {
                None
            }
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
            if cfg!(feature = "ivd") {
                Some(VariationSequenceKind::Ideographic)
            } else {
                None
            }
        );
        assert_eq!(
            TEST_EDITION.registered_variation_sequence('0', '\u{FE00}'),
            None
        );
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji"))]
    #[test]
    #[allow(clippy::indexing_slicing)]
    fn every_emoji_prefix_is_a_distinct_cursor() {
        // Walk every prefix of every sequence: cursors compare by their prefix hash, which must
        // differ for any two prefixes.
        let backend = Edition::U18.backend;
        let mut seen = std::collections::HashSet::new();
        let mut stack = vec![Edition::U18.emoji_cursor()];
        while let Some(cursor) = stack.pop() {
            assert!(
                seen.insert(cursor.prefix),
                "two emoji prefixes share a cursor"
            );
            let state = usize::from(cursor.state);
            let (start, end) = (
                backend.emoji_records[state].0,
                backend.emoji_records[state + 1].0,
            );
            for &arc in &backend.emoji_arcs[usize::from(start)..usize::from(end)] {
                stack.push(cursor.step(char::from_u32(arc >> 11).unwrap()).unwrap());
            }
        }
        assert!(seen.len() > 10_000, "{} prefixes", seen.len());
    }

    #[cfg(all(feature = "edition-u18", feature = "ivd"))]
    #[test]
    fn ivd_tables_hold_exactly_the_registered_sequences() {
        let registered: std::collections::HashSet<(u32, u32)> =
            include_str!("../tools/ucd-18.0.0/IVD_Sequences.txt")
                .lines()
                .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
                .map(|line| {
                    let mut scalars = line.split(';').next().unwrap().split_whitespace();
                    let mut next = || u32::from_str_radix(scalars.next().unwrap(), 16).unwrap();
                    (next(), next())
                })
                .collect();
        // 39,509 rows register 29,642 distinct sequences, some in several collections.
        assert_eq!(registered.len(), 29642);
        // Every registered base and its neighbours, with every ideographic selector the tables
        // hold and the first one beyond.
        let bases: std::collections::BTreeSet<u32> = registered
            .iter()
            .flat_map(|&(base, _)| base.saturating_sub(2)..=base + 2)
            .collect();
        for base in bases.into_iter().filter_map(char::from_u32) {
            for selector in (0xE0100..=0xE0120).filter_map(char::from_u32) {
                let expected = registered.contains(&(base as u32, selector as u32));
                assert_eq!(
                    Edition::U18.registered_variation_sequence(base, selector)
                        == Some(VariationSequenceKind::Ideographic),
                    expected,
                    "(U+{:04X}, U+{:04X})",
                    base as u32,
                    selector as u32
                );
            }
        }
    }

    #[test]
    fn edition_ivd_data_availability_matches_feature() {
        assert_eq!(Edition::U18.has_ivd_data(), cfg!(feature = "ivd"));
        assert_eq!(TEST_EDITION.has_ivd_data(), cfg!(feature = "ivd"));
    }

    #[test]
    fn edition_emoji_data_availability_matches_feature() {
        assert_eq!(Edition::U18.has_emoji_data(), cfg!(feature = "emoji"));
        assert_eq!(TEST_EDITION.has_emoji_data(), cfg!(feature = "emoji"));
        if !cfg!(feature = "emoji") {
            assert_eq!(Edition::U18.emoji_cursor().step('\u{1F600}'), None);
            assert!(!Edition::U18.text_presentation_base('#'));
        }
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn script_and_script_set_operations() {
        let u18 = Edition::U18;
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

        for [a, b] in generated_properties::SCRIPT_CODES
            .chunks_exact(4)
            .collect::<Vec<_>>()
            .array_windows()
        {
            assert!(a < b, "SCRIPT_CODES not strictly sorted");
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

        let u18 = Edition::U18;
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
    fn a_visit_ends_early_and_a_dyn_meter_holds_only_what_the_scratch_does() {
        // The first error a visit returns ends grapheme segmentation there.
        let mut clusters = Vec::new();
        let stopped = Edition::U18.grapheme_clusters("e\u{0301}xy", true, |start, cluster| {
            clusters.push((start, cluster.to_owned()));
            if clusters.len() == 2 {
                Err(TestError::Stopped)
            } else {
                Ok(())
            }
        });
        assert_eq!(stopped, Err(TestError::Stopped));
        assert_eq!(
            clusters,
            vec![(0, "e\u{0301}".to_owned()), (3, "x".to_owned())]
        );

        // Through a `dyn Meter`, normalization with its own scratch releases all it reserved.
        let mut meter = TestMeter::unlimited();
        let dyn_meter: &mut dyn Meter<Error = TestError> = &mut meter;
        let mut changes = Vec::new();
        Edition::U18
            .normalization_changes("ae\u{0301}", true, dyn_meter, |change, _| {
                changes.push((
                    change.start(),
                    change.source().to_owned(),
                    change.normalized_scalars().iter().collect::<String>(),
                    change.normalized_utf8_len(),
                ));
                Ok(())
            })
            .unwrap();
        assert_eq!(
            changes,
            vec![(1, "e\u{0301}".to_owned(), "é".to_owned(), 2)]
        );
        let nfc_vec = Edition::U18.nfc_scalars("e\u{0301}", dyn_meter).unwrap();
        assert_eq!(nfc_vec, vec!['é']);
        assert_eq!(
            meter.held, 0,
            "owned scratch is released when the call returns"
        );

        // A caller-owned scratch keeps its reservation until the caller drops it.
        let mut scratch = NormalizationScratch::new();
        let mut nfc_out = Vec::new();
        Edition::U18
            .nfc_scalars_into("e\u{0301}", &mut meter, &mut scratch, &mut nfc_out)
            .unwrap();
        assert_eq!(nfc_out, vec!['é']);
        assert!(meter.held > 0);
        assert!(meter.held <= scratch.reserved_bytes());

        // A meter that grants too little scratch stops normalization with its error.
        let mut tiny = TestMeter::with_limit(1);
        let err = Edition::U18
            .nfc_scalars("e\u{0301}", &mut tiny)
            .unwrap_err();
        assert_eq!(err, TestError::Exhausted);
        assert_eq!(tiny.held, 0);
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
        let err = Edition::U18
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
        Edition::U18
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
        let err = Edition::U18
            .nfc_scalars_into("e\u{0301}", &mut meter, &mut too_small, &mut out)
            .unwrap_err();
        assert!(matches!(
            err,
            TestError::Normalization(NormalizationError::SegmentTooLarge { .. })
        ));
        assert_eq!(out, vec!['x']);

        larger.clear();
        let reserved_before = larger.reserved_bytes();
        Edition::U18
            .nfc_scalars_into("e\u{0301}", &mut meter, &mut larger, &mut out)
            .unwrap();
        assert_eq!(out, vec!['é']);
        assert_eq!(larger.reserved_bytes(), reserved_before);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn scalar_props_compose_pair_and_emoji_starter_match_existing_lookups() {
        let edition = Edition::U18;
        let mut b1 = edition.grapheme_boundaries();
        let mut b2 = edition.grapheme_boundaries();
        for ch in '\0'..=char::MAX {
            let props = edition.scalar_props(ch);
            assert_eq!(props.scalar_classes(), edition.scalar_classes(ch));
            assert_eq!(props.major_category(), edition.major_category(ch));
            assert_eq!(props.joining_type(), edition.joining_type(ch));
            assert_eq!(props.is_mark(), edition.is_mark(ch));
            assert_eq!(
                props.is_nfc_quick_check_yes(),
                edition.is_nfc_quick_check_yes(ch)
            );
            assert_eq!(
                edition.is_grapheme_extender_props(props),
                edition.is_grapheme_extender(ch)
            );
            assert_eq!(b1.starts_cluster_props(props), b2.starts_cluster(ch));
            let expected_starter =
                edition.emoji_cursor().step(ch).is_some() || edition.text_presentation_base(ch);
            assert_eq!(edition.is_emoji_starter(ch), expected_starter);
        }
        assert_eq!(
            edition.compose_pair('e', '\u{0301}').unwrap(),
            Some('\u{00E9}')
        );
        assert_eq!(
            edition.compose_pair('\u{1100}', '\u{1161}').unwrap(),
            Some('\u{AC00}')
        );
        assert_eq!(edition.compose_pair('a', 'b').unwrap(), None);
        assert!(!edition.has_non_mark_ccc());
        let mut letter_range = None;
        for ch in '\0'..=char::MAX {
            if edition.combining_class(ch) != 0 {
                assert!(edition.is_mark(ch));
            }
            assert_eq!(
                edition.has_non_hangul_canonical_decomposition(ch),
                !('\u{AC00}'..='\u{D7A3}').contains(&ch)
                    && edition.decomposition_values(ch).unwrap().is_some(),
                "U+{:04X}",
                u32::from(ch)
            );
            let props = edition.scalar_props(ch);
            assert_eq!(
                edition.combining_class_props(props),
                edition.combining_class(ch),
                "ccc U+{:04X}",
                u32::from(ch)
            );
            assert_eq!(
                props.ccc_is_zero(),
                edition.combining_class(ch) == 0,
                "ccc_is_zero U+{:04X}",
                u32::from(ch)
            );
            assert_eq!(
                props.is_nfc_starter_yes(),
                edition.combining_class(ch) == 0 && edition.is_nfc_quick_check_yes(ch),
                "is_nfc_starter_yes U+{:04X}",
                u32::from(ch)
            );
            assert_eq!(
                props.has_non_hangul_decomp(),
                edition.decomposition_values(ch).unwrap().is_some(),
                "has_non_hangul_decomp U+{:04X}",
                u32::from(ch)
            );
            let mut pat = Vec::new();
            fn collect_bm(ed: Edition, c: char, out: &mut Vec<bool>) {
                if let Some(vals) = ed.decomposition_values(c).unwrap() {
                    for &v in vals {
                        collect_bm(ed, char::from_u32(v).unwrap(), out);
                    }
                } else {
                    out.push(ed.is_mark(c));
                }
            }
            collect_bm(edition, ch, &mut pat);
            assert_eq!(
                props.nfd_resets_mark_run(),
                !pat.first().copied().unwrap(),
                "nfd_resets U+{:04X}",
                u32::from(ch)
            );
            let mark_count = u8::try_from(pat.iter().filter(|&&m| m).count()).unwrap();
            assert_eq!(
                props.nfd_mark_count(),
                mark_count,
                "nfd_mark_count U+{:04X}",
                u32::from(ch)
            );
            // Exhaustive check of grapheme-neutral fast predicate.
            if props.is_grapheme_neutral() {
                let mut ba = edition.grapheme_boundaries();
                assert!(ba.starts_cluster('a'));
                assert!(ba.starts_cluster(ch));
                assert!(ba.starts_cluster('a'));
                let mut bi = edition.grapheme_boundaries();
                assert!(bi.starts_cluster('\u{0915}'));
                assert!(bi.starts_cluster(ch));
                let mut bl = edition.grapheme_boundaries();
                assert!(bl.starts_cluster('\u{0915}'));
                assert!(!bl.starts_cluster('\u{094D}'));
                assert!(bl.starts_cluster(ch));
                assert!(!matches!(ch, '\r' | '\n'));
            }
            // Every scalar of a letter's range has the range and the letter's scripts, so a
            // cache may keep the range.
            let range = edition.letter_scripts_range(ch);
            let cp = u32::from(ch);
            if let Some((start, end, _)) = letter_range
                && (start..=end).contains(&cp)
            {
                assert_eq!(range, letter_range, "U+{cp:04X}");
            }
            if let Some((start, end, set)) = range {
                assert!(start <= cp && cp <= end);
                assert_eq!(edition.letter_scripts(ch), Some(set));
                letter_range = range;
            } else {
                assert_eq!(edition.letter_scripts(ch), None);
            }
        }
        // Hangul syllables decompose solely into Jamo letters (never marks) via `decompose_hangul`.
        for cp in 0xAC00..=0xD7A3u32 {
            let ch = char::from_u32(cp).unwrap();
            let (vals, len) = (edition.backend.decompose_hangul)(ch).unwrap();
            for &v in vals.iter().take(len) {
                let sub = char::from_u32(v).unwrap();
                assert!(!edition.is_mark(sub));
                assert!(edition.decomposition_values(sub).unwrap().is_none());
            }
        }
    }
}
