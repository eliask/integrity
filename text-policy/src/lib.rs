//! Preserve source bytes, inspect Unicode text and apply publication rules.
#![forbid(unsafe_code)]

use std::fmt;
use std::ops::Range;

mod checks;
mod emoji;
mod generated_properties;
mod grapheme;
mod normalization;
mod profile;
mod scan;

pub use profile::*;

use generated_properties::*;

/// Unicode data used by the inspection and normalization algorithms.
pub const UNICODE_VERSION: &str = "18.0.0";
/// Unicode Emoji data used by the matcher.
pub const EMOJI_VERSION: &str = "18.0";
/// CLDR validity data used for flags.
pub const CLDR_VERSION: &str = "49";

/// Bounds chosen by the caller for one operation.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub input_bytes: usize,
    pub work: usize,
    pub findings: usize,
    pub output_bytes: usize,
}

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Completeness {
    Complete,
    Incomplete(Resource),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Utf8 {
    Valid,
    Invalid,
    Undecided,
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
            unicode_version: UNICODE_VERSION,
        }
    }
}

macro_rules! choices {
    ($name:ident { $($variant:ident => $id:literal),+ $(,)? }) => {
        /// A versioned matcher with fixed match boundaries and exceptions.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[non_exhaustive]
        pub enum $name { $($variant),+ }

        impl $name {
            /// Rules in deciding-finding order.
            pub const ALL: [Self; [$($id),+].len()] = [$(Self::$variant),+];

            pub const fn id(self) -> &'static str {
                match self { $(Self::$variant => $id),+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = UnknownId;

            fn from_str(id: &str) -> Result<Self, Self::Err> {
                match id { $($id => Ok(Self::$variant),)+ _ => Err(UnknownId) }
            }
        }
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnknownId;

impl fmt::Display for UnknownId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("unknown rule, unit or destination ID")
    }
}

impl std::error::Error for UnknownId {}

choices!(Rule {
    TagPayloads => "tag-payloads@1",
    Emoji => "emoji@1",
    BidiControls => "bidi-controls@1",
    Invisibles => "invisibles@1",
    Controls => "controls@1",
    ControlsExceptTabLf => "controls-except-tab-lf@1",
    StyledAlphanumerics => "styled-alphanumerics@1",
    PrivateUse => "private-use@1",
    Unassigned => "unassigned@1",
    NonNfc => "non-nfc@1",
    Cr => "cr@1",
    LineBreaks => "line-breaks@1",
});

impl Rule {
    pub const fn repairable(self) -> bool {
        matches!(self, Self::Cr | Self::Emoji | Self::NonNfc)
    }
}

/// Character classes can overlap. Unassigned excludes noncharacters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
#[non_exhaustive]
pub enum Class {
    Control = CLASS_CC,
    Format = CLASS_CF,
    PrivateUse = CLASS_CO,
    Unassigned = CLASS_CN,
    Noncharacter = CLASS_NONCHARACTER_CODE_POINT,
    WhiteSpace = CLASS_WHITE_SPACE,
    BidiControl = CLASS_BIDI_CONTROL,
    JoinControl = CLASS_JOIN_CONTROL,
    VariationSelector = CLASS_VARIATION_SELECTOR,
    DefaultIgnorable = CLASS_DEFAULT_IGNORABLE_CODE_POINT,
    TagPayload = CLASS_TAG_PAYLOAD,
    LanguageTag = CLASS_LANGUAGE_TAG,
    CancelTag = CLASS_CANCEL_TAG,
}

impl Class {
    const ALL: [Self; 13] = [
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
    /// Find all inspection classes that apply to a scalar.
    pub fn of(scalar: char) -> Self {
        Self(range_value(SCALAR_CLASSES, scalar))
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
pub enum Kind {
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
    HardBreak,
    XInvalidCharacter { scalar: char },
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Scalar { scalar, classes } => {
                let cp = u32::from(scalar);
                SCALAR_NAMES
                    .binary_search_by_key(&cp, |&(value, _)| value)
                    .ok()
                    .and_then(|index| SCALAR_NAMES.get(index))
                    .map_or_else(
                        || {
                            if classes.contains(Class::PrivateUse) {
                                "PRIVATE USE"
                            } else if classes.contains(Class::Noncharacter) {
                                "NONCHARACTER"
                            } else if classes.contains(Class::Unassigned) {
                                "UNASSIGNED"
                            } else {
                                "CONTROL"
                            }
                        },
                        |&(_, name)| name,
                    )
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
            Self::HardBreak => "hard break",
            Self::XInvalidCharacter { .. } => "invalid X post character",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Finding {
    pub source: Range<usize>,
    pub kind: Kind,
    /// The matching rule, or `None` for an inspection fact.
    pub rule: Option<Rule>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scan {
    pub scanned: Range<usize>,
    pub utf8: Utf8,
    pub completeness: Completeness,
    pub counts: Option<Counts>,
    pub findings: Vec<Finding>,
    pub omitted_findings: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Report<'a> {
    pub input: &'a [u8],
    pub scan: Scan,
    pub unicode_version: &'static str,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    Exhausted(Resource),
    FacetsRequireBluesky,
    WarningRequiresMastodon,
    TagRangesRequireYouTube,
    InvalidTagRanges,
    Internal,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exhausted(limit) => write!(out, "incomplete ({limit} budget exhausted)"),
            Self::FacetsRequireBluesky => out.write_str("facet ranges require the Bluesky preset"),
            Self::WarningRequiresMastodon => out
                .write_str("content warning and quote options require the Mastodon status preset"),
            Self::TagRangesRequireYouTube => {
                out.write_str("tag ranges require the YouTube tags preset")
            }
            Self::InvalidTagRanges => {
                out.write_str("tag ranges must partition the draft at UTF-8 boundaries")
            }
            Self::Internal => out.write_str("internal text processing failure"),
        }
    }
}

impl std::error::Error for Error {}

/// Inspect input without changing its bytes or applying a destination rule.
pub fn inspect(input: &[u8], budget: Budget) -> Result<Report<'_>, Error> {
    let mut work = Work(budget.work);
    let mut findings = scan::Findings::new(budget.findings);
    let mut meter = profile::Meter::default();
    let (mut scan, _) = scan::source(
        input,
        budget.input_bytes,
        &mut work,
        &mut findings,
        &mut meter,
        None,
    )?;
    findings.finish(&mut scan)?;
    Ok(Report {
        input,
        scan,
        unicode_version: UNICODE_VERSION,
    })
}

/// Measure valid text without collecting findings.
pub fn measure(input: &str, budget: Budget) -> Result<Counts, Error> {
    require(input.len(), budget.input_bytes, Resource::InputBytes)?;
    let mut meter = profile::Meter::default();
    meter.run(input, &mut Work(budget.work))?;
    Ok(meter.counts)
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

struct Work(usize);

impl Work {
    fn charge(&mut self, steps: usize) -> Result<(), Error> {
        self.0 = self
            .0
            .checked_sub(steps)
            .ok_or(Error::Exhausted(Resource::Work))?;
        Ok(())
    }

    fn next_char_index(
        &mut self,
        chars: &mut std::str::CharIndices<'_>,
    ) -> Result<Option<(usize, char)>, Error> {
        if chars.as_str().is_empty() {
            return Ok(None);
        }
        self.charge(1)?;
        Ok(chars.next())
    }
}

#[cfg(test)]
#[test]
fn exhausted_work_leaves_the_next_scalar_unread() {
    let mut chars = "\ré".char_indices();
    let mut work = Work(1);
    assert!(matches!(
        work.next_char_index(&mut chars),
        Ok(Some((0, '\r')))
    ));
    assert!(matches!(
        work.next_char_index(&mut chars),
        Err(Error::Exhausted(Resource::Work))
    ));
    assert_eq!(chars.as_str(), "é");
}

fn require(actual: usize, limit: usize, kind: Resource) -> Result<(), Error> {
    if actual > limit {
        Err(Error::Exhausted(kind))
    } else {
        Ok(())
    }
}

fn push<T>(values: &mut Vec<T>, value: T) -> Result<(), Error> {
    values.try_reserve(1).map_err(|_| Error::Internal)?;
    values.push(value);
    Ok(())
}

fn append(output: &mut String, text: &str, work: &mut Work, limit: usize) -> Result<(), Error> {
    require(
        output.len().saturating_add(text.len()),
        limit,
        Resource::OutputBytes,
    )?;
    work.charge(text.len())?;
    output
        .try_reserve(text.len())
        .map_err(|_| Error::Internal)?;
    output.push_str(text);
    Ok(())
}

fn range_value<T: Copy + Default>(table: &[(u32, u32, T)], scalar: char) -> T {
    let cp = u32::from(scalar);
    let next = table.partition_point(|&(start, _, _)| start <= cp);
    next.checked_sub(1)
        .and_then(|i| table.get(i))
        .filter(|&&(_, end, _)| cp <= end)
        .map_or_else(T::default, |&(_, _, value)| value)
}
