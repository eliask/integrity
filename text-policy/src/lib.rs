//! Preserve source bytes, inspect Unicode text and apply publication rules.
#![cfg_attr(not(feature = "simd"), forbid(unsafe_code))]

use std::borrow::Cow;
use std::fmt;

#[forbid(unsafe_code)]
mod accounting;
#[forbid(unsafe_code)]
mod admission;
#[forbid(unsafe_code)]
pub mod c1;
#[forbid(unsafe_code)]
pub mod catalogue;
#[forbid(unsafe_code)]
pub mod changes;
#[forbid(unsafe_code)]
pub mod check;
#[forbid(unsafe_code)]
mod compiled_skim;
#[forbid(unsafe_code)]
mod coordinates;
#[forbid(unsafe_code)]
pub mod describe;
#[forbid(unsafe_code)]
mod diagnostics;
#[forbid(unsafe_code)]
mod editions;
#[forbid(unsafe_code)]
mod execution;
#[forbid(unsafe_code)]
pub mod field;
#[forbid(unsafe_code)]
#[cfg(feature = "edition-u18")]
mod generated_properties;
// The test-only fixture edition's tables, which only edition-matrix test builds compile
// (text-policy/tests/edition-matrix/fixture.py).
#[forbid(unsafe_code)]
#[cfg(edition_fixture)]
mod generated_properties_fixture {
    include!(concat!(
        env!("EDITION_FIXTURE_DIR"),
        "/text-policy/generated_properties.rs"
    ));
}
#[forbid(unsafe_code)]
#[allow(clippy::indexing_slicing)] // Generated tables that catalogue.rs indexes.
mod generated_catalogue;
#[forbid(unsafe_code)]
mod ids;
#[forbid(unsafe_code)]
mod ingress;
#[forbid(unsafe_code)]
pub mod inspection;
// The command, the tests and the debugger include this file too and use the parts the library
// does not.
#[forbid(unsafe_code)]
#[allow(dead_code)]
mod json;
#[forbid(unsafe_code)]
mod ledger;
#[forbid(unsafe_code)]
mod location;
#[forbid(unsafe_code)]
mod matchers;
#[forbid(unsafe_code)]
mod policy;
#[forbid(unsafe_code)]
mod policy_string;
#[forbid(unsafe_code)]
mod profile;
// Fuzz targets read the restart guard's count; nothing else outside the crate does.
#[doc(hidden)]
#[forbid(unsafe_code)]
#[cfg(feature = "unstable-fuzz-oracle")]
pub mod scan_meter;
#[forbid(unsafe_code)]
#[cfg(not(feature = "unstable-fuzz-oracle"))]
mod scan_meter;
// The command, the tests and the debugger include this file too.
#[forbid(unsafe_code)]
#[allow(dead_code)]
mod sha256;
mod simd;
#[forbid(unsafe_code)]
pub mod stream;
#[forbid(unsafe_code)]
pub mod transform;

pub use admission::{
    Accepted, Admission, CheckPoint, Diagnostic, Direction, IngressInfo, MAX_LOCATION_SPANS,
    Reason, Refused, Subject, Violation, WITNESSES,
};
pub use coordinates::{Attribution, Location, Spans, SpansIter};
pub use diagnostics::{Check, Checks, Finding, Findings};
pub(crate) use execution::Exhaustion;
pub use execution::Options;
pub(crate) use ids::PolicyMatcher;
pub use ids::{RepairImpact, RuleId};
pub use ingress::{EncodingErrorKind, EncodingFailure, Input};
pub use ledger::{Repair, RepairLedger, Repairs};
pub(crate) use location::{Offset, SourceId, SourceInfo, Span};
pub use location::{OffsetUnit, SourceEncoding};
pub(crate) use policy::IngressConfig;
pub use policy::{Action, BomMode, LimitBounds, MAX_POLICY_INT, Policy, PolicyBuilder, PresetId};
pub use policy_string::{PolicyStringError, PolicyStringErrorKind};
pub use profile::{
    BuildError, ConflictCause, MAX_REPERTOIRE_SPANS, PackId, PackSet, Repertoire,
    RepertoireWarning, RepertoireWarningKind, ScalarSet, ScalarSpan, Unit, repertoire_warnings,
};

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
    /// Bytes of input supplied, two per UTF-16 code unit.
    Input,
    /// Bytes of UTF-8 text the call materializes.
    Output,
    /// Mandatory working storage held at once.
    Storage,
}

impl Resource {
    /// `input`, `output` or `storage`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Storage => "storage",
        }
    }
}

impl fmt::Display for Resource {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.id())
    }
}

/// A cap that stopped a call, so that an application can say "too large to check, maximum
/// 64 KiB" without inventing a length violation. Every amount is in bytes: supplied bytes for the
/// input, two per UTF-16 code unit, and UTF-8 or storage bytes otherwise.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub struct ResourceFailure {
    /// The capacity that ran out.
    pub resource: Resource,
    /// The configured maximum, the cap.
    pub limit: u64,
    /// A lower bound on what the call needed: more than the cap, or the exact amount when it is
    /// known.
    pub at_least: u64,
    /// The exact amount the call needed, when it is known: the input's length for an input over
    /// the input cap.
    pub observed: Option<u64>,
}

/// Why an operation gave no result.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum OperationError {
    /// The input is longer than the input cap of `limit` bytes, so it was not decoded or
    /// evaluated. `size` is its length in supplied bytes, which the library always measures; a
    /// caller that stops reading past the cap gives `None`.
    InputTooLarge { limit: u64, size: Option<u64> },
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
            Self::InputTooLarge {
                limit,
                size: Some(size),
            } => write!(
                out,
                "input not evaluated: {size} bytes, longer than the {limit}-byte input cap"
            ),
            Self::InputTooLarge { limit, size: None } => write!(
                out,
                "input not evaluated: longer than the {limit}-byte input cap"
            ),
            Self::Capacity { resource, limit } => {
                write!(out, "needs more {resource} than its {limit}-byte cap")
            }
            Self::AllocationFailed => out.write_str("memory allocation failed"),
            Self::Internal => out.write_str("internal evaluation failure"),
        }
    }
}

impl std::error::Error for OperationError {}

impl OperationError {
    /// The cap that stopped the call, or `None` for an allocation or internal failure.
    pub const fn resource_failure(&self) -> Option<ResourceFailure> {
        let (resource, limit, observed) = match *self {
            Self::InputTooLarge { limit, size } => (Resource::Input, limit, size),
            Self::Capacity { resource, limit } => (resource, limit, None),
            Self::AllocationFailed | Self::Internal => return None,
        };
        Some(ResourceFailure {
            resource,
            limit,
            at_least: match observed {
                Some(size) => size,
                None => limit.saturating_add(1),
            },
            observed,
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

    /// Convert from [`ScalarClasses`] in constant time without an extra table lookup.
    #[inline]
    pub(crate) const fn from_scalar_classes(sc: ScalarClasses) -> Self {
        const _: () = {
            assert!(ScalarClasses::CC.bits() == Class::Control as u16);
            assert!(ScalarClasses::CF.bits() == Class::Format as u16);
            assert!(ScalarClasses::CO.bits() == Class::PrivateUse as u16);
            assert!(ScalarClasses::CN.bits() == Class::Unassigned as u16);
            assert!(ScalarClasses::NONCHARACTER.bits() == Class::Noncharacter as u16);
            assert!(ScalarClasses::WHITE_SPACE.bits() == Class::WhiteSpace as u16);
            assert!(ScalarClasses::BIDI_CONTROL.bits() == Class::BidiControl as u16);
            assert!(ScalarClasses::JOIN_CONTROL.bits() == Class::JoinControl as u16);
            assert!(ScalarClasses::VARIATION_SELECTOR.bits() == Class::VariationSelector as u16);
            assert!(ScalarClasses::DEFAULT_IGNORABLE.bits() == Class::DefaultIgnorable as u16);
            assert!(ScalarClasses::TAG_PAYLOAD.bits() == Class::TagPayload as u16);
            assert!(ScalarClasses::LANGUAGE_TAG.bits() == Class::LanguageTag as u16);
            assert!(ScalarClasses::CANCEL_TAG.bits() == Class::CancelTag as u16);
        };
        let mut mask = sc.bits();
        if (mask & (Class::Noncharacter as u16)) != 0 {
            mask &= !(Class::Unassigned as u16);
        }
        Self(mask)
    }

    pub(crate) fn for_edition(edition: bounded_unicode::Edition, scalar: char) -> Self {
        Self::from_scalar_classes(edition.scalar_classes(scalar))
    }

    #[inline]
    pub const fn contains(self, class: Class) -> bool {
        self.0 & class as u16 != 0
    }

    pub fn iter(self) -> impl Iterator<Item = Class> {
        Class::ALL
            .into_iter()
            .filter(move |&class| self.contains(class))
    }
}

/// Compatibility decomposition tags reported by `styled-alphanumerics`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DecompositionTag {
    Font,
    Super,
    Sub,
    Circle,
    Square,
    /// `<compat>`, which the Roman numerals U+2160 to U+217F and the enclosed and punctuated
    /// letters and digits U+2474 to U+24B5, U+1F100 to U+1F10A and U+1F110 to U+1F12A carry.
    Compat,
}

impl DecompositionTag {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Font => "<font>",
            Self::Super => "<super>",
            Self::Sub => "<sub>",
            Self::Circle => "<circle>",
            Self::Square => "<square>",
            Self::Compat => "<compat>",
        }
    }
}

/// What a match found: its original character or sequence, such as a scalar, a break kind or a
/// mixed-script word.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum MatchKind {
    Scalar {
        scalar: char,
        classes: Classes,
    },
    StyledCompatibility {
        scalar: char,
        tag: DecompositionTag,
    },
    TagPayload,
    Emoji,
    NonNfc,
    CrLf,
    Cr,
    HardBreak {
        scalar: char,
    },
    LineEndWhitespace,
    OuterWhitespace,
    RepeatedSpaces,
    OutsideRepertoire {
        scalar: char,
    },
    /// A combining sequence whose base the packs admit but whose spelling no pack supports, such
    /// as Yoruba U+1ECD U+0301 under `latin-text`.
    UnsupportedSpelling,
    /// A combining mark with no base to attach to.
    InvalidMarkSequence,
    ExcessiveMarks,
    BlankField,
    IdeographicSpaceContext,
    MixedScriptWord,
    /// A U+200B after the first of a run at a Southeast Asian word break, where one already
    /// marks the break.
    RepeatedWordBreak {
        scalar: char,
    },
    /// A U+200C or U+200D directly before an Arabic-script combining mark after an Arabic
    /// letter: the mark belongs before the joiner.
    MarkAfterJoiner {
        scalar: char,
    },
    /// U+200D U+200C, or U+200C U+200D, directly after a virama, as one match over both joiners:
    /// found in real Kannada text, with no source for which of them the word needs.
    ViramaJoinerPair,
    /// A U+200C after a Malayalam chillu, a letter that already has no inherent vowel.
    ChilluNonJoiner {
        scalar: char,
    },
    /// A U+200B between a virama and a letter of its script, which deleting would join into a
    /// conjunct: found in real Telugu text, with its purpose unresolved.
    ViramaZeroWidthSpace {
        scalar: char,
    },
    /// A U+200C after an Ol Chiki letter, inside a word or at its end.
    OlChikiNonJoiner {
        scalar: char,
    },
    /// A U+200C, or each of a run, after a Sinhala vowel sign.
    SinhalaVowelSignNonJoiner {
        scalar: char,
    },
}

impl MatchKind {
    /// The kind's name in records, such as `scalar` or `mixed_script_word`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Scalar { .. } => "scalar",
            Self::StyledCompatibility { .. } => "styled_compatibility",
            Self::TagPayload => "tag_payload",
            Self::Emoji => "emoji",
            Self::NonNfc => "non_nfc",
            Self::CrLf => "crlf",
            Self::Cr => "cr",
            Self::HardBreak { .. } => "hard_break",
            Self::LineEndWhitespace => "line_end_whitespace",
            Self::OuterWhitespace => "outer_whitespace",
            Self::RepeatedSpaces => "repeated_spaces",
            Self::OutsideRepertoire { .. } => "outside_repertoire",
            Self::UnsupportedSpelling => "unsupported_spelling",
            Self::InvalidMarkSequence => "invalid_mark_sequence",
            Self::ExcessiveMarks => "excessive_marks",
            Self::BlankField => "blank_field",
            Self::IdeographicSpaceContext => "ideographic_space_context",
            Self::MixedScriptWord => "mixed_script_word",
            Self::RepeatedWordBreak { .. } => "repeated_word_break",
            Self::MarkAfterJoiner { .. } => "mark_after_joiner",
            Self::ViramaJoinerPair => "virama_joiner_pair",
            Self::ChilluNonJoiner { .. } => "chillu_non_joiner",
            Self::ViramaZeroWidthSpace { .. } => "virama_zero_width_space",
            Self::OlChikiNonJoiner { .. } => "ol_chiki_non_joiner",
            Self::SinhalaVowelSignNonJoiner { .. } => "sinhala_vowel_sign_non_joiner",
        }
    }

    /// Whether this is a joiner or zero-width space of a spelling that real text uses but no
    /// source documents, such as a non-joiner after a Malayalam chillu: its purpose is
    /// unresolved, so no repair or suggested cleaning removes it.
    pub const fn is_unresolved_spelling(self) -> bool {
        matches!(
            self,
            Self::ViramaJoinerPair
                | Self::ChilluNonJoiner { .. }
                | Self::ViramaZeroWidthSpace { .. }
                | Self::OlChikiNonJoiner { .. }
                | Self::SinhalaVowelSignNonJoiner { .. }
        )
    }

    /// The scalar for a single-character finding.
    pub fn scalar(self) -> Option<char> {
        match self {
            Self::Scalar { scalar, .. }
            | Self::StyledCompatibility { scalar, .. }
            | Self::HardBreak { scalar }
            | Self::OutsideRepertoire { scalar }
            | Self::RepeatedWordBreak { scalar }
            | Self::MarkAfterJoiner { scalar }
            | Self::ChilluNonJoiner { scalar }
            | Self::ViramaZeroWidthSpace { scalar }
            | Self::OlChikiNonJoiner { scalar }
            | Self::SinhalaVowelSignNonJoiner { scalar } => Some(scalar),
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
                    .unicode()
                    .scalar_display_name(scalar)
                    .unwrap_or_else(|| Cow::Owned(format!("U+{:04X}", u32::from(scalar))));
            }
            Self::StyledCompatibility { .. } => "styled compatibility character",
            Self::TagPayload => "tag payload",
            Self::Emoji => "emoji",
            Self::NonNfc => "non-NFC segment",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
            Self::HardBreak { .. } => "hard break",
            Self::LineEndWhitespace => "line-end whitespace",
            Self::OuterWhitespace => "outer whitespace",
            Self::RepeatedSpaces => "repeated spaces",
            Self::OutsideRepertoire { .. } => "character outside the selected repertoire",
            Self::UnsupportedSpelling => "spelling not supported by the selected packs",
            Self::InvalidMarkSequence => "invalid combining mark sequence",
            Self::ExcessiveMarks => "excessive combining marks",
            Self::BlankField => "blank field",
            Self::IdeographicSpaceContext => "ideographic space without CJK context",
            Self::MixedScriptWord => "word with incompatible scripts",
            Self::RepeatedWordBreak { .. } => "repeated zero width space at a word break",
            Self::MarkAfterJoiner { .. } => "joiner before a vowel mark",
            Self::ViramaJoinerPair => "joiner and non-joiner together after a virama",
            Self::ChilluNonJoiner { .. } => "non-joiner after a Malayalam chillu",
            Self::ViramaZeroWidthSpace { .. } => "zero width space between a virama and a letter",
            Self::OlChikiNonJoiner { .. } => "non-joiner after an Ol Chiki letter",
            Self::SinhalaVowelSignNonJoiner { .. } => "non-joiner after a Sinhala vowel sign",
        })
    }
}

/// The length of the longest prefix of `bytes` in printable ASCII (`U+0020..=U+007E`), and TAB
/// and LF too when `tab_lf` is true: text no terminal acts on. It scans with the SIMD span
/// scanner where the CPU has one, so a caller passes such text on at close to copy speed.
///
/// For the co-shipped inspector, outside the compatibility promise.
pub fn printable_ascii_prefix(bytes: &[u8], tab_lf: bool) -> usize {
    simd::scan_ascii_span(bytes, tab_lf, tab_lf, false, false, false, false).consumed
}

/// A printable ASCII view of source bytes. Backslashes are doubled, valid
/// non-ASCII and non-printing scalars use \u{...}, and malformed bytes use \xNN.
///
/// This is the notation of the co-shipped inspector's reports, outside the
/// compatibility promise: it changes with them.
pub fn escape(input: &[u8]) -> impl fmt::Display + fmt::Debug + '_ {
    #[derive(Debug)]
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
