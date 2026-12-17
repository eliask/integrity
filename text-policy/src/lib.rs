//! Preserve source bytes, inspect Unicode text and apply publication rules.
#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::fmt;

mod accounting;
mod admission;
mod editions;
mod evaluation;
mod execution;
mod fast_path;
#[cfg(feature = "edition-u18")]
mod generated_properties;
mod ids;
mod ingress;
pub mod inspection;
// The command, the tests and the debugger include this file too and use the parts the library
// does not.
#[allow(dead_code)]
mod json;
mod ledger;
mod location;
mod matchers;
mod policy;
mod policy_string;
mod profile;
#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "anatomy",
    feature = "emoji-data",
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic",
    feature = "pack-cjk"
))]
mod s3_compare;
#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "anatomy",
    feature = "emoji-data",
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic",
    feature = "pack-cjk"
))]
mod s3_record;
#[cfg(feature = "anatomy")]
mod scripts;
// The command, the tests and the debugger include this file too.
#[allow(dead_code)]
mod sha256;

pub use admission::{
    Accepted, Admission, CheckPoint, Detail, Diagnostic, Direction, IngressInfo,
    MAX_LOCATION_SPANS, Reason, Refused, Subject, Violation, WITNESSES,
};
pub use evaluation::*;
pub use execution::Options;
pub use ids::{PolicyMatcher, RepairImpact, RuleDescriptor, RuleId};
pub use ingress::{
    DecodedIngress, EncodingErrorKind, EncodingFailure, IngressDecode, Input, decode_ingress,
};
#[cfg(feature = "anatomy")]
pub use inspection::ScriptCount;
pub use ledger::{RepairLedger, RepairRecord};
pub use location::{
    Affinity, Anchor, Attribution, Location, Offset, OffsetUnit, SourceEncoding, SourceId,
    SourceInfo, SourceStage, Span, SpanSet,
};
pub use policy::{
    Action, BomMode, IngressConfig, IngressMode, LimitBounds, MAX_POLICY_INT, Policy,
    PolicyBuilder, PresetId,
};
pub use policy_string::{PolicyStringError, PolicyStringErrorKind};
pub use profile::{BuildError, ConflictCause, PackId, PackSet, Repertoire, Unit};
#[cfg(feature = "anatomy")]
pub use scripts::{ScriptsOutcome, ScriptsReport, scripts_present};

#[cfg(feature = "anatomy")]
pub use bounded_unicode::RawScript;

use bounded_unicode::ScalarClasses;

pub use editions::Edition;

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

/// A capacity an [`Options`] cap bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum Resource {
    /// Bytes of UTF-8 text the call materializes.
    Output,
    /// Mandatory working storage held at once.
    Storage,
}

impl fmt::Display for Resource {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Output => "output",
            Self::Storage => "storage",
        })
    }
}

/// Why an operation gave no result.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum OperationError {
    /// The input is longer than the input cap of `limit` bytes, so it was not decoded or
    /// evaluated.
    InputTooLarge { limit: u64 },
    /// The operation needed more of `resource` than its cap of `limit` bytes.
    Capacity { resource: Resource, limit: u64 },
    /// An allocation failed.
    AllocationFailed,
    /// An internal consistency check failed.
    Internal,
}

impl fmt::Display for OperationError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge { limit } => {
                write!(
                    out,
                    "input not evaluated: longer than the {limit}-byte input cap"
                )
            }
            Self::Capacity { resource, limit } => {
                write!(out, "needs more {resource} than its {limit}-byte cap")
            }
            Self::AllocationFailed => out.write_str("memory allocation failed"),
            Self::Internal => out.write_str("internal evaluation failure"),
        }
    }
}

impl std::error::Error for OperationError {}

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnknownId;

impl fmt::Display for UnknownId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("unknown rule, unit, pack or preset ID")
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
    /// Every class, in report order.
    pub const ALL: [Self; 13] = [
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

    pub(crate) fn for_edition(edition: bounded_unicode::Edition, scalar: char) -> Self {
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

/// What a match found: its original character or sequence, such as a scalar, a break kind or a
/// mixed-script word.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum MatchKind {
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

impl MatchKind {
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

    /// What a reader calls this finding under `edition`, the edition of the policy or inspection
    /// that reported it: a scalar's Unicode name (a control's Unicode 1.0 name, or a label such as
    /// `PRIVATE USE`), or a description of the kind. A scalar without a name in this build is
    /// written `U+XXXX`.
    pub fn label(self, edition: Edition) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Scalar { scalar, .. } => {
                return edition
                    .scalar_display_name(scalar)
                    .unwrap_or_else(|| Cow::Owned(format!("U+{:04X}", u32::from(scalar))));
            }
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
        })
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
