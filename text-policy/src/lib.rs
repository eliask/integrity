//! Preserve source bytes, inspect Unicode text and apply publication rules.
#![forbid(unsafe_code)]

use std::fmt;

mod accounting;
mod canonical;
mod checks;
mod emoji;
mod evaluation;
mod execution;
mod fast_path;
mod generated_properties;
mod ids;
mod ingress;
pub mod inspection;
mod ledger;
mod location;
mod policy;
mod policy_string;
mod profile;
mod scan;
#[cfg(feature = "anatomy")]
mod scripts;

pub use canonical::{
    CANONICAL_POLICY_DIGEST_DOMAIN, EDITION_MANIFEST_DIGEST_DOMAIN, JcsInt, JcsObject, JcsValue,
    MAX_POLICY_INT, ParseLimits, PolicyDocumentError, PolicySpec, Sha256, canonical_policy_digest,
    canonical_policy_digest_hex, cmp_utf16, edition_manifest_digest, edition_manifest_digest_hex,
    hex_digest, sha256, sha256_hex, write_jcs_string,
};
pub use evaluation::*;
pub use execution::{ACCOUNTING_EDITION, Budget, ExecutionUsage};
pub use ids::{FieldId, PolicyMatcher, RepairImpact, RuleDescriptor, RuleId};
pub use ingress::{
    DecodedIngress, EncodingErrorKind, EncodingFailure, IngressDecode, Input, decode_ingress,
    decode_ingress_with_accounting,
};
pub use ledger::{RawReplayRecord, RepairLedger, RepairRecord, ReplayError};
pub use location::{
    Affinity, Anchor, Attribution, CoalescedRecord, EditBlock, EditMap, EditPass, IngressMap,
    IngressMapBuildError, IngressMapBuilder, Offset, OffsetUnit, ProjectedSpan, SourceEncoding,
    SourceId, SourceInfo, SourceStage, Span, SpanSet,
};
pub use policy::{
    BomMode, IngressConfig, IngressMode, LimitBounds, Limits, PolicyBuilder, ResolvedPolicy,
    RuleAction, RuleEntry, RuleIdSet, Stage,
};
pub use policy_string::{PolicyStringError, PolicyStringErrorKind};
pub use profile::{BuildError, PackId, PackSet, Profile, RepairConflictCause, Repertoire, Unit};
#[cfg(feature = "anatomy")]
pub use scripts::{ScriptCount, ScriptsOutcome, ScriptsReport, scripts_present};

#[cfg(feature = "anatomy")]
pub use bounded_unicode::RawScript;

use bounded_unicode::ScalarClasses;
#[cfg(feature = "scalar-names")]
use generated_properties::SCALAR_NAMES;

#[cfg(feature = "edition-u18")]
pub use bounded_unicode::{CLDR_VERSION, EMOJI_VERSION, UNICODE_VERSION};
pub use bounded_unicode::{Edition, Meter, WorkBudget, WorkExhausted};

const fn str_eq(a: &str, b: &str) -> bool {
    let mut a = a.as_bytes();
    let mut b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    while let ([first_a, rest_a @ ..], [first_b, rest_b @ ..]) = (a, b) {
        if *first_a != *first_b {
            return false;
        }
        a = rest_a;
        b = rest_b;
    }
    true
}

#[cfg(feature = "edition-u18")]
const _: () = {
    assert!(str_eq(
        generated_properties::EDITION_ID,
        Edition::U18_0_2026.id(),
    ));
    assert!(str_eq(
        generated_properties::EDITION_DIGEST,
        Edition::U18_0_2026.digest(),
    ));
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Resource {
    InputBytes,
    Work,
    OutputBytes,
}

impl fmt::Display for Resource {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InputBytes => "input byte",
            Self::Work => "work",
            Self::OutputBytes => "output byte",
        })
    }
}

/// Measurements of one valid UTF-8 spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Counts {
    pub bytes: usize,
    pub scalars: usize,
    pub utf16_units: usize,
    pub graphemes: usize,
    /// Unicode data used to count grapheme clusters.
    pub unicode_version: &'static str,
}

impl Default for Counts {
    fn default() -> Self {
        Self {
            bytes: 0,
            scalars: 0,
            utf16_units: 0,
            graphemes: 0,
            unicode_version: Edition::latest().map_or("", |edition| edition.unicode_version()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnknownId;

impl fmt::Display for UnknownId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("unknown rule, unit, pack or profile ID")
    }
}

impl std::error::Error for UnknownId {}

pub(crate) fn range_value<T: Copy + Default>(table: &[(u32, u32, T)], scalar: char) -> T {
    let cp = u32::from(scalar);
    let next = table.partition_point(|&(start, _, _)| start <= cp);
    next.checked_sub(1)
        .and_then(|i| table.get(i))
        .filter(|&&(_, end, _)| cp <= end)
        .map_or_else(T::default, |&(_, _, value)| value)
}

/// Character classes can overlap. Unassigned excludes noncharacters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
#[non_exhaustive]
pub enum Class {
    Control = 1 << 0,
    Format = 1 << 1,
    PrivateUse = 1 << 2,
    Unassigned = 1 << 3,
    Noncharacter = 1 << 4,
    WhiteSpace = 1 << 5,
    BidiControl = 1 << 6,
    JoinControl = 1 << 7,
    VariationSelector = 1 << 8,
    DefaultIgnorable = 1 << 9,
    TagPayload = 1 << 10,
    LanguageTag = 1 << 11,
    CancelTag = 1 << 12,
}

impl Class {
    pub(crate) const ALL: [Self; 13] = [
        Self::Control,
        Self::Format,
        Self::WhiteSpace,
        Self::BidiControl,
        Self::JoinControl,
        Self::VariationSelector,
        Self::DefaultIgnorable,
        Self::TagPayload,
        Self::LanguageTag,
        Self::CancelTag,
        Self::PrivateUse,
        Self::Noncharacter,
        Self::Unassigned,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Control => "Cc",
            Self::Format => "Cf",
            Self::PrivateUse => "Co",
            Self::Unassigned => "Cn",
            Self::Noncharacter => "Noncharacter_Code_Point",
            Self::WhiteSpace => "White_Space",
            Self::BidiControl => "Bidi_Control",
            Self::JoinControl => "Join_Control",
            Self::VariationSelector => "Variation_Selector",
            Self::DefaultIgnorable => "Default_Ignorable_Code_Point",
            Self::TagPayload => "Tag_Payload",
            Self::LanguageTag => "Language_Tag",
            Self::CancelTag => "Cancel_Tag",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Classes(u16);

impl Classes {
    /// Empty class mask.
    pub const EMPTY: Self = Self(0);

    /// Whether no inspection classes apply.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Find all inspection classes that apply to a scalar under [`Edition::LATEST`].
    pub fn of(scalar: char) -> Self {
        Edition::latest().map_or(Self::EMPTY, |edition| Self::for_edition(edition, scalar))
    }

    pub(crate) fn for_edition(edition: Edition, scalar: char) -> Self {
        let sc = edition.scalar_classes(scalar);
        if sc.is_empty() {
            return Self::EMPTY;
        }
        let mut mask = 0u16;
        if sc.contains(ScalarClasses::CC) {
            mask |= Class::Control as u16;
        }
        if sc.contains(ScalarClasses::CF) {
            mask |= Class::Format as u16;
        }
        if sc.contains(ScalarClasses::CO) {
            mask |= Class::PrivateUse as u16;
        }
        if sc.contains(ScalarClasses::CN) && !sc.contains(ScalarClasses::NONCHARACTER) {
            mask |= Class::Unassigned as u16;
        }
        if sc.contains(ScalarClasses::NONCHARACTER) {
            mask |= Class::Noncharacter as u16;
        }
        if sc.contains(ScalarClasses::WHITE_SPACE) {
            mask |= Class::WhiteSpace as u16;
        }
        if sc.contains(ScalarClasses::BIDI_CONTROL) {
            mask |= Class::BidiControl as u16;
        }
        if sc.contains(ScalarClasses::JOIN_CONTROL) {
            mask |= Class::JoinControl as u16;
        }
        if sc.contains(ScalarClasses::VARIATION_SELECTOR) {
            mask |= Class::VariationSelector as u16;
        }
        if sc.contains(ScalarClasses::DEFAULT_IGNORABLE) {
            mask |= Class::DefaultIgnorable as u16;
        }
        if sc.contains(ScalarClasses::TAG_PAYLOAD) {
            mask |= Class::TagPayload as u16;
        }
        if sc.contains(ScalarClasses::LANGUAGE_TAG) {
            mask |= Class::LanguageTag as u16;
        }
        if sc.contains(ScalarClasses::CANCEL_TAG) {
            mask |= Class::CancelTag as u16;
        }
        Self(mask)
    }

    pub fn contains(self, class: Class) -> bool {
        self.0 & class as u16 != 0
    }

    pub fn iter(self) -> impl Iterator<Item = Class> {
        Class::ALL
            .into_iter()
            .filter(move |&class| self.contains(class))
    }
}

/// Compatibility decomposition tags reported by `styled-alphanumerics@1`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DecompositionTag {
    Font,
    Super,
    Sub,
    Circle,
    Square,
}

impl DecompositionTag {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Font => "<font>",
            Self::Super => "<super>",
            Self::Sub => "<sub>",
            Self::Circle => "<circle>",
            Self::Square => "<square>",
        }
    }
}

/// A finding names its original character or sequence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FindingKind {
    Scalar { scalar: char, classes: Classes },
    StyledCompatibility { scalar: char, tag: DecompositionTag },
    MalformedUtf8,
    TagPayload,
    FlagTagSequence,
    LegacyLanguageTag,
    Emoji,
    NonNfc,
    CrLf,
    Cr,
    HardBreak { scalar: char },
    LineEndWhitespace,
    OuterWhitespace,
    RepeatedSpaces,
    OutsideRepertoire { scalar: char },
    InvalidMarkSequence,
    ExcessiveMarks,
    BlankField,
    IdeographicSpaceContext,
    MixedScriptWord,
}

impl FindingKind {
    /// The scalar for a single-character finding.
    pub fn scalar(self) -> Option<char> {
        match self {
            Self::Scalar { scalar, .. }
            | Self::StyledCompatibility { scalar, .. }
            | Self::HardBreak { scalar }
            | Self::OutsideRepertoire { scalar } => Some(scalar),
            Self::Cr => Some('\r'),
            Self::IdeographicSpaceContext => Some('\u{3000}'),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Scalar { scalar, classes } => scalar_name(scalar).unwrap_or_else(|| {
                if classes.contains(Class::PrivateUse) {
                    "PRIVATE USE"
                } else if classes.contains(Class::Noncharacter) {
                    "NONCHARACTER"
                } else if classes.contains(Class::Unassigned) {
                    "UNASSIGNED"
                } else {
                    "CONTROL"
                }
            }),
            Self::StyledCompatibility { .. } => "styled compatibility character",
            Self::MalformedUtf8 => "malformed UTF-8",
            Self::TagPayload => "tag payload",
            Self::FlagTagSequence => "flag tag sequence",
            Self::LegacyLanguageTag => "legacy language tag",
            Self::Emoji => "emoji",
            Self::NonNfc => "non-NFC segment",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
            Self::HardBreak { .. } => "hard break",
            Self::LineEndWhitespace => "line-end whitespace",
            Self::OuterWhitespace => "outer whitespace",
            Self::RepeatedSpaces => "repeated spaces",
            Self::OutsideRepertoire { .. } => "character outside the selected repertoire",
            Self::InvalidMarkSequence => "invalid combining mark sequence",
            Self::ExcessiveMarks => "excessive combining marks",
            Self::BlankField => "blank field",
            Self::IdeographicSpaceContext => "ideographic space without CJK context",
            Self::MixedScriptWord => "word with incompatible scripts",
        }
    }
}

pub(crate) fn scalar_name(scalar: char) -> Option<&'static str> {
    #[cfg(feature = "scalar-names")]
    {
        SCALAR_NAMES
            .binary_search_by_key(&u32::from(scalar), |&(value, _)| value)
            .ok()
            .and_then(|index| SCALAR_NAMES.get(index))
            .map(|&(_, name)| name)
    }
    #[cfg(not(feature = "scalar-names"))]
    {
        let _ = scalar;
        None
    }
}

/// A printable ASCII view of source bytes. Backslashes are doubled, valid
/// non-ASCII and non-printing scalars use \u{...}, and malformed bytes use \xNN.
pub fn escape(input: &[u8]) -> impl fmt::Display + '_ {
    struct Escaped<'a>(&'a [u8]);
    impl fmt::Display for Escaped<'_> {
        fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            for chunk in self.0.utf8_chunks() {
                for c in chunk.valid().chars() {
                    match c {
                        '\\' => out.write_str(r"\\")?,
                        ' '..='~' => write!(out, "{c}")?,
                        _ => write!(out, "\\u{{{:04X}}}", u32::from(c))?,
                    }
                }
                for byte in chunk.invalid() {
                    write!(out, "\\x{byte:02X}")?;
                }
            }
            Ok(())
        }
    }
    Escaped(input)
}

#[cfg(all(test, feature = "edition-u18"))]
#[test]
fn policy_tables_match_bounded_unicode_edition() {
    assert_eq!(generated_properties::EDITION_ID, Edition::U18_0_2026.id());
    assert_eq!(
        generated_properties::EDITION_DIGEST,
        Edition::U18_0_2026.digest()
    );
}
