//! `review`: which parts of a text deserve a reader's attention, with no policy and no repairs.
//!
//! [`review`] runs a fixed set of rule matchers and one scan of scalar facts over the strictly
//! decoded original, classifies every match in its context, groups the matches into locations
//! and ranks them. A location is one place in the text: matches with overlapping extents, a run
//! of tag characters, a run of variation selectors, or a run of consecutive tabs. It has one primary [`Reason`], which gives
//! its [`ReviewClass`], and secondary reasons. A word-level or whole-text match (a mixed-script
//! word, a blank text or a whitespace run) that overlaps a location of the same or a higher
//! class becomes one of its secondary reasons instead of a location of its own, so two
//! independent characters are never merged because a wide match covers both.
//!
//! Classes 1 to 4 warn; 5 and 6 describe. The outcome is [`Outcome::Attention`] when any
//! location warns. Counts of locations, by class and by reason, and the raw match count of each
//! rule are exact; only the list of locations is bounded, by [`ReviewRequest::shown`], and it
//! keeps a representative of every nonempty class, then the first location of every nonempty
//! reason, before filling the rest by rank. A review that cannot finish, because the input is
//! over its cap or the matches need more storage than the caps allow, returns an
//! [`OperationError`] and never a partial result, so it can never be read as clear.
//!
//! The classification is versioned by [`CLASSIFICATION`]; the result's members, the reason
//! vocabulary and the counting contract by the inspection format,
//! [`INSPECTION_FORMAT`](super::INSPECTION_FORMAT). Both are experimental.
//!
//! **Coupling to the rule catalogue.** Direction marks (U+200E, U+200F, U+061C), U+2800 BRAILLE
//! PATTERN BLANK, U+FFFC OBJECT REPLACEMENT CHARACTER, controls, TAB and a leading U+FEFF are
//! classified from their scalar facts and context by [`ReviewStream`], whichever
//! rule matched them, if any. The catalogue is moving these scalars between rules
//! (`direction-marks`, `blank-substitutes`, `object-replacements` split out of
//! `bidi-controls` and `invisibles`), and this classification must not change when a rule ID
//! does. The other reasons come from the rules in [`RULES`], whose matchers define the contexts
//! (exemptions for real writing systems, emoji and registered variation sequences).

use std::fmt;
use std::ops::Range;

use bounded_unicode::{RawScript, ScriptExtensions};

use crate::admission::{Detail, IngressInfo};
use crate::coordinates::range_of;
use crate::policy::check_rule_feature;
use crate::{
    BuildError, Class, Counts, Edition, EncodingFailure, Exhaustion, Input, OperationError,
    Options, RuleId, Span,
};

mod json;
mod stream;

pub use crate::c1::CodePageReadings;
pub use json::{write_complete_json_in_position_order, write_json};
pub use stream::ReviewStream;

/// The classification this module implements. A change to which findings warrant attention
/// changes this ID.
pub const CLASSIFICATION: &str = "review@1";

/// Locations a review keeps by default.
pub const DEFAULT_SHOWN: usize = 64;

/// Contiguous departing line ranges kept for each summarized repetitive layout convention.
pub const LAYOUT_DEPARTURES_KEPT: usize = 8;

/// Minimum lines required before a repetitive layout convention is summarized.
const LAYOUT_CONVENTION_MIN_LINES: u64 = 5;

/// Scalars of a location's extent kept in its detail.
const SCALARS_KEPT: usize = 8;
/// Decoded tag payload characters kept.
const TAG_TEXT_KEPT: usize = 256;
/// Bytes of a possible variation-selector byte encoding kept.
const BYTES_KEPT: usize = 64;
/// Longest mixed-script word, in bytes, whose letters are described.
const WORD_PROBE_BYTES: usize = 256;
/// Odd letters of a mixed-script word kept.
const ODD_LETTERS_KEPT: usize = 8;
/// Characters looked past on each side of a non-joiner to find the letter beside it.
const NON_JOINER_REACH: usize = 4;

/// The rules a review runs, in catalogue order. `controls`, `controls-except-tab-lf`,
/// `controls-except-lf`, `source-controls` and `line-breaks` are left out: controls, TAB
/// and line feeds come from the scan of scalar facts, which also classifies what `direction-marks`,
/// `object-replacements`, `replacement-characters` and `blank-substitutes` match; those
/// four run so that a review counts their matches.
pub const RULES: [RuleId; 27] = [
    RuleId::TAG_PAYLOADS,
    RuleId::EMOJI,
    RuleId::BIDI_CONTROLS,
    RuleId::DIRECTION_MARKS,
    RuleId::INVISIBLES,
    RuleId::STYLED_ALPHANUMERICS,
    RuleId::PRIVATE_USE,
    RuleId::UNASSIGNED,
    RuleId::OBJECT_REPLACEMENTS,
    RuleId::NON_NFC,
    RuleId::CR,
    RuleId::PASTE_DEBRIS,
    RuleId::SPACE_VARIANTS,
    RuleId::HYPHEN_VARIANTS,
    RuleId::SOFT_HYPHENS,
    RuleId::NONSTANDARD_SEPARATORS,
    RuleId::LINE_END_WHITESPACE,
    RuleId::OUTER_WHITESPACE,
    RuleId::REPEATED_SPACES,
    RuleId::DETACHED_MARKS,
    RuleId::EXCESSIVE_MARKS,
    RuleId::BLANK,
    RuleId::BLANK_SUBSTITUTES,
    RuleId::MIXED_SCRIPT_WORDS,
    RuleId::WORD_JOINERS,
    RuleId::REPLACEMENT_CHARACTERS,
    RuleId::IDEOGRAPHIC_SPACE,
];

/// The source index of the scan of scalar facts, after the rules.
#[allow(clippy::cast_possible_truncation, reason = "27 rules")]
const SCAN: u8 = RULES.len() as u8;

/// Where the text came from, which decides what a leading U+FEFF is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Medium {
    /// A file: a leading U+FEFF is the file's encoding signature, described as layout.
    File,
    /// A copied or typed string: a leading U+FEFF is debris, hidden spacing that warns.
    String,
}

impl Medium {
    pub const fn id(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::String => "string",
        }
    }
}

/// A class of locations, in priority order. Classes 1 to 4 warn; 5 and 6 only describe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ReviewClass {
    /// Direction formatting controls, ESC, controls other than TAB, LF and CR, and a CR with no
    /// LF after it.
    DirectionAndControls,
    /// Tag payloads, unexplained variation selectors, unjustified joiners, zero-width spacing.
    HiddenContent,
    /// Mixed-script words, styled lookalikes, blank substitutes, object placeholders.
    DeceptiveSpelling,
    /// Detached or excessive marks, unassigned characters, nonstandard separators.
    UnusualText,
    /// Direction marks, compatibility characters, emoji, legitimate joiners, non-NFC, private use.
    Typography,
    /// TAB, line endings, repeated spaces, outer and line-end whitespace.
    Layout,
}

impl ReviewClass {
    pub const ALL: [Self; 6] = [
        Self::DirectionAndControls,
        Self::HiddenContent,
        Self::DeceptiveSpelling,
        Self::UnusualText,
        Self::Typography,
        Self::Layout,
    ];

    /// The class's priority, 1 to 6.
    pub const fn number(self) -> u8 {
        match self {
            Self::DirectionAndControls => 1,
            Self::HiddenContent => 2,
            Self::DeceptiveSpelling => 3,
            Self::UnusualText => 4,
            Self::Typography => 5,
            Self::Layout => 6,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::DirectionAndControls => "direction-and-controls",
            Self::HiddenContent => "hidden-content",
            Self::DeceptiveSpelling => "deceptive-spelling",
            Self::UnusualText => "unusual-text",
            Self::Typography => "typography",
            Self::Layout => "layout",
        }
    }

    /// Whether a location of this class warns.
    pub const fn is_warning(self) -> bool {
        matches!(
            self,
            Self::DirectionAndControls
                | Self::HiddenContent
                | Self::DeceptiveSpelling
                | Self::UnusualText
        )
    }

    const fn index(self) -> usize {
        self.number() as usize - 1
    }
}

macro_rules! reasons {
    ($($variant:ident => $class:ident, $id:literal, $label:literal;)*) => {
        /// Why a location is listed. Reasons are declared in rank order: by class, then by
        /// severity within the class.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u8)]
        #[non_exhaustive]
        pub enum Reason {
            $($variant,)*
        }

        impl Reason {
            /// Every reason, in rank order.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            pub const fn class(self) -> ReviewClass {
                match self {
                    $(Self::$variant => ReviewClass::$class,)*
                }
            }

            /// Stable identifier, such as `review:direction-override`.
            pub const fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id,)*
                }
            }

            /// A short English heading for a summary line, such as `Direction override`.
            pub const fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label,)*
                }
            }
        }
    };
}

reasons! {
    DirectionOverride => DirectionAndControls, "review:direction-override", "Direction override";
    DirectionEmbedding => DirectionAndControls, "review:direction-embedding", "Direction embedding";
    DirectionIsolate => DirectionAndControls, "review:direction-isolate", "Direction isolate";
    DirectionTerminator => DirectionAndControls, "review:direction-terminator", "End of direction formatting";
    Escape => DirectionAndControls, "review:escape", "Escape character";
    LoneCarriageReturn => DirectionAndControls, "review:lone-carriage-return", "Carriage return without a line feed";
    Control => DirectionAndControls, "review:control", "Control character";
    C1Control => DirectionAndControls, "review:c1-control", "C1 control character";
    TagPayload => HiddenContent, "review:tag-payload", "Hidden tag characters";
    VariationSelectors => HiddenContent, "review:variation-selectors", "Unexplained variation selectors";
    Joiner => HiddenContent, "review:joiner", "Unjustified joiner";
    UnresolvedSpelling => HiddenContent, "review:unresolved-spelling", "Spelling with an unresolved joiner";
    ByteOrderMarkInText => HiddenContent, "review:byte-order-mark-in-text", "Byte-order mark inside text";
    ZeroWidthSpace => HiddenContent, "review:zero-width-space", "Hidden spacing";
    Invisible => HiddenContent, "review:invisible", "Invisible character";
    MixedScriptWord => DeceptiveSpelling, "review:mixed-script-word", "Mixed-script word";
    DirectionMarkInWord => DeceptiveSpelling, "review:direction-mark-in-word", "Direction mark between letters or digits";
    StyledLetter => DeceptiveSpelling, "review:styled-letter", "Styled lookalike";
    BlankSubstitute => DeceptiveSpelling, "review:blank-substitute", "Blank substitute";
    ObjectPlaceholder => DeceptiveSpelling, "review:object-placeholder", "Object placeholder";
    DetachedMark => UnusualText, "review:detached-mark", "Detached combining mark";
    ExcessiveMarks => UnusualText, "review:excessive-marks", "Excessive combining marks";
    Unassigned => UnusualText, "review:unassigned", "Unassigned character";
    ReplacementCharacter => UnusualText, "review:replacement-character", "Replacement character";
    Separator => UnusualText, "review:separator", "Nonstandard separator";
    BomBeforeShebang => UnusualText, "review:bom-before-shebang", "Byte-order mark before #!";
    DirectionMark => Typography, "review:direction-mark", "Direction mark";
    Typography => Typography, "review:typography", "Compatibility character";
    Emoji => Typography, "review:emoji", "Emoji";
    BoundaryNonJoiner => Typography, "review:boundary-non-joiner", "Non-joiner at a word boundary";
    NotNfc => Typography, "review:not-nfc", "Not in NFC";
    PrivateUse => Typography, "review:private-use", "Private-use character";
    SpaceVariant => Typography, "review:space-variant", "Space variant";
    HyphenVariant => Typography, "review:hyphen-variant", "Hyphen variant";
    SoftHyphen => Typography, "review:soft-hyphen", "Soft hyphen";
    WordJoiner => Typography, "review:word-joiner", "Word joiner";
    Tab => Layout, "review:tab", "Tab";
    LineEnding => Layout, "review:line-ending", "CRLF line ending";
    RepeatedSpaces => Layout, "review:repeated-spaces", "Repeated spaces";
    OuterWhitespace => Layout, "review:outer-whitespace", "Outer whitespace";
    LineEndWhitespace => Layout, "review:line-end-whitespace", "Line-end whitespace";
    BlankText => Layout, "review:blank-text", "Blank text";
    FileSignature => Layout, "review:file-signature", "File signature";
}

// A set of reasons is a 64-bit mask.
const _: () = assert!(Reason::ALL.len() <= 64);

impl Reason {
    const COUNT: usize = Self::ALL.len();

    const fn index(self) -> usize {
        self as usize
    }

    /// Whether a match for this reason is context: it covers a word, a whitespace run, a mark
    /// sequence or the whole text, which can hold several characters that are each at fault.
    /// Such a match is a secondary reason of the locations it overlaps, never a bridge that
    /// joins them.
    const fn is_wide(self) -> bool {
        matches!(
            self,
            Self::MixedScriptWord
                | Self::DetachedMark
                | Self::ExcessiveMarks
                | Self::NotNfc
                | Self::RepeatedSpaces
                | Self::OuterWhitespace
                | Self::LineEndWhitespace
                | Self::BlankText
        )
    }

    /// Whether adjacent matches for this reason are one construct: a tag run, a selector run,
    /// or a run of consecutive tabs.
    const fn joins_adjacent(self) -> bool {
        matches!(
            self,
            Self::TagPayload | Self::VariationSelectors | Self::Tab
        )
    }

    const fn bit(self) -> u64 {
        1 << self as u8
    }
}

/// A set of reasons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Reasons(u64);

impl Reasons {
    pub const fn contains(self, reason: Reason) -> bool {
        self.0 & reason.bit() != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The reasons, in rank order.
    pub fn iter(self) -> impl Iterator<Item = Reason> {
        Reason::ALL
            .iter()
            .copied()
            .filter(move |&reason| self.contains(reason))
    }
}

/// The rules whose matches a location holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rules(u32);

impl Rules {
    /// The rules, in catalogue order.
    pub fn iter(self) -> impl Iterator<Item = RuleId> {
        RULES
            .iter()
            .enumerate()
            .filter(move |&(index, _)| self.0 & (1 << index) != 0)
            .map(|(_, &rule)| rule)
    }
}

/// Whether a review warns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Outcome {
    /// A complete review found no location of a warning class.
    Clear,
    /// At least one location warns.
    Attention,
}

impl Outcome {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Attention => "attention",
        }
    }
}

/// The determination of one review call, including the calls that give no review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Verdict {
    /// Exit 0: a completed review with no warning.
    Clear,
    /// Exit 1: at least one warning.
    Attention,
    /// Exit 1: the input is malformed in its encoding.
    Invalid,
    /// Exit 3: the input is over the input cap and was not read.
    NotEvaluated,
    /// Exit 3: the review stopped at a storage, output or allocation limit.
    Stopped,
}

impl Verdict {
    /// The verdict of a call's result.
    pub const fn of(result: &Result<ReviewOutcome, OperationError>) -> Self {
        match result {
            Ok(ReviewOutcome::Complete(review)) => match review.outcome() {
                Outcome::Clear => Self::Clear,
                Outcome::Attention => Self::Attention,
            },
            Ok(ReviewOutcome::InvalidEncoding(..)) => Self::Invalid,
            Err(OperationError::InputTooLarge { .. }) => Self::NotEvaluated,
            Err(_) => Self::Stopped,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Attention => "attention",
            Self::Invalid => "invalid",
            Self::NotEvaluated => "not-evaluated",
            Self::Stopped => "stopped",
        }
    }

    /// The process exit status a command reports for this verdict.
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Clear => 0,
            Self::Attention | Self::Invalid => 1,
            Self::NotEvaluated | Self::Stopped => 3,
        }
    }
}

/// What [`review`] classifies and how many locations it keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewRequest {
    edition: Edition,
    medium: Medium,
    shown: usize,
}

impl ReviewRequest {
    /// A review under `edition` of a text from `medium`, keeping [`DEFAULT_SHOWN`] locations.
    ///
    /// # Errors
    ///
    /// [`BuildError::FeatureDisabled`] when the build leaves out the `anatomy` tables or a
    /// matcher's data, such as `emoji-data`.
    pub fn new(edition: Edition, medium: Medium) -> Result<Self, BuildError> {
        if !edition.unicode().has_anatomy() {
            return Err(BuildError::FeatureDisabled {
                feature: "anatomy",
                id: CLASSIFICATION,
            });
        }
        for rule in RULES {
            check_rule_feature(rule)?;
        }
        Ok(Self {
            edition,
            medium,
            shown: DEFAULT_SHOWN,
        })
    }

    /// Keep at most `limit` locations. Counts never depend on it.
    #[must_use]
    pub const fn shown(mut self, limit: usize) -> Self {
        self.shown = limit;
        self
    }

    pub const fn edition(&self) -> Edition {
        self.edition
    }

    pub const fn medium(&self) -> Medium {
        self.medium
    }

    /// The most locations kept.
    pub const fn shown_limit(&self) -> usize {
        self.shown
    }
}

/// The decoded ASCII of a run of tag characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagText {
    text: String,
    length: u64,
}

impl TagText {
    /// The ASCII the tag payload characters (U+E0020..U+E007E) spell, up to 256 characters.
    /// Language and cancel tags spell nothing.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// How many tag payload characters the run has.
    pub const fn length(&self) -> u64 {
        self.length
    }

    pub fn is_truncated(&self) -> bool {
        u64::try_from(self.text.len()).map_or(true, |kept| kept < self.length)
    }
}

/// One reading of a run of variation selectors that no registered sequence explains: as bytes,
/// U+FE00..U+FE0F standing for 0 to 15 and U+E0100..U+E01EF for 16 to 255, a convention used to
/// hide data in text. It is a possibility, never a claim about the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PossibleBytes {
    bytes: Vec<u8>,
    length: u64,
    text: Option<String>,
}

impl PossibleBytes {
    /// The first 64 bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// How many selectors, so bytes, the run has.
    pub const fn length(&self) -> u64 {
        self.length
    }

    /// The bytes as text, when the run was kept whole and is valid UTF-8.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }
}

/// A letter of a mixed-script word outside the script most of its letters share.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OddLetter {
    scalar: char,
    location: Span,
    scripts: ScriptExtensions,
}

impl OddLetter {
    pub const fn scalar(&self) -> char {
        self.scalar
    }

    /// Where in the original input, in its units.
    pub fn location(&self) -> Range<usize> {
        range_of(self.location)
    }

    /// The letter's `Script_Extensions` value.
    pub const fn scripts(&self) -> ScriptExtensions {
        self.scripts
    }
}

impl fmt::Debug for OddLetter {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("OddLetter")
            .field("scalar", &self.scalar)
            .field("location", &self.location())
            .finish_non_exhaustive()
    }
}

/// The letters of a mixed-script word: the script most of them can belong to and the ones that
/// cannot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordLetters {
    majority: Option<RawScript>,
    odd: Detail<OddLetter>,
}

impl WordLetters {
    /// The script most letters can belong to; `None` for a word too long to describe.
    pub const fn majority(&self) -> Option<RawScript> {
        self.majority
    }

    /// The letters outside the majority script, up to eight.
    pub const fn odd(&self) -> &Detail<OddLetter> {
        &self.odd
    }
}

/// One location of a review.
#[derive(Clone, PartialEq, Eq)]
pub struct ReviewLocation {
    reason: Reason,
    secondary: Reasons,
    rules: Rules,
    location: Span,
    line: u64,
    column: u64,
    scalars: Detail<char>,
    tags: Option<TagText>,
    bytes: Option<PossibleBytes>,
    word: Option<WordLetters>,
    code_page_readings: Option<CodePageReadings>,
}

impl ReviewLocation {
    /// The primary reason, which gives the class.
    pub const fn reason(&self) -> Reason {
        self.reason
    }

    pub const fn class(&self) -> ReviewClass {
        self.reason.class()
    }

    /// The other reasons found at this location, including word-level and whole-text ones.
    pub const fn secondary(&self) -> Reasons {
        self.secondary
    }

    /// The rules that matched here; empty for a location found only by the scan of scalar facts.
    pub const fn rules(&self) -> Rules {
        self.rules
    }

    /// Where in the original input, in its units: bytes, or UTF-16 code units for UTF-16 input.
    pub fn location(&self) -> Range<usize> {
        range_of(self.location)
    }

    /// The 1-based line of its start, counting LF line feeds.
    pub const fn line(&self) -> u64 {
        self.line
    }

    /// The 1-based column of its start, in scalars from the start of the line.
    pub const fn column(&self) -> u64 {
        self.column
    }

    /// The first eight scalars of the location, with their total.
    pub const fn scalars(&self) -> &Detail<char> {
        &self.scalars
    }

    /// The decoded tag payload, for a location with tag characters.
    pub const fn tags(&self) -> Option<&TagText> {
        self.tags.as_ref()
    }

    /// A possible byte encoding, for a run of unexplained variation selectors.
    pub const fn possible_bytes(&self) -> Option<&PossibleBytes> {
        self.bytes.as_ref()
    }

    /// The odd letters, for a mixed-script word.
    pub const fn word(&self) -> Option<&WordLetters> {
        self.word.as_ref()
    }

    /// Windows-1252 and code page 850 readings, for a C1 control character (`U+0080..=U+009F`).
    pub const fn code_page_readings(&self) -> Option<CodePageReadings> {
        self.code_page_readings
    }
}

impl fmt::Debug for ReviewLocation {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("ReviewLocation")
            .field("reason", &self.reason)
            .field("secondary", &self.secondary.iter().collect::<Vec<_>>())
            .field("location", &self.location())
            .field("line", &self.line)
            .field("column", &self.column)
            .field("scalars", &self.scalars.items())
            .field("tags", &self.tags)
            .field("bytes", &self.bytes)
            .field("word", &self.word)
            .finish_non_exhaustive()
    }
}

/// A repetitive layout convention detected across a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LayoutConventionKind {
    /// CRLF (`U+000D` `U+000A`) line endings account for at least 80% of CRLF/LF line breaks
    /// (minimum 5).
    CrlfLineEndings,
    /// Reported tab runs (`Reason::Tab`, excluding leading indentation) appear on more than 50%
    /// of lines (minimum 5).
    StructuralTabs,
    /// Reported interior repeated-space runs (`Reason::RepeatedSpaces`, excluding leading
    /// indentation) appear on more than 50% of lines (minimum 5).
    RepeatedSpaces,
}

impl LayoutConventionKind {
    /// Stable identifier for JSON records.
    pub const fn id(self) -> &'static str {
        match self {
            Self::CrlfLineEndings => "crlf-line-endings",
            Self::StructuralTabs => "structural-tabs",
            Self::RepeatedSpaces => "repeated-spaces",
        }
    }

    /// Short human label for summaries.
    pub const fn label(self) -> &'static str {
        match self {
            Self::CrlfLineEndings => "CRLF line endings",
            Self::StructuralTabs => "Structural tabs",
            Self::RepeatedSpaces => "Repeated spaces",
        }
    }

    /// The `review` primary reason summarized by this convention.
    pub const fn reason(self) -> Reason {
        match self {
            Self::CrlfLineEndings => Reason::LineEnding,
            Self::StructuralTabs => Reason::Tab,
            Self::RepeatedSpaces => Reason::RepeatedSpaces,
        }
    }
}

/// One contiguous 1-based inclusive range of lines departing from a summarized layout
/// convention (`start_line <= end_line`; a single line has `start_line == end_line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayoutDeparture {
    start_line: u64,
    end_line: u64,
}

impl LayoutDeparture {
    /// The first 1-based line in the departing range.
    pub const fn start_line(&self) -> u64 {
        self.start_line
    }

    /// The last 1-based line in the departing range, inclusive.
    pub const fn end_line(&self) -> u64 {
        self.end_line
    }

    /// How many lines this contiguous range covers.
    pub const fn line_count(&self) -> u64 {
        self.end_line
            .saturating_sub(self.start_line)
            .saturating_add(1)
    }
}

/// The first [`LAYOUT_DEPARTURES_KEPT`] contiguous line ranges departing from a summarized
/// layout convention, with the exact total number of departing lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutDepartures {
    items: Vec<LayoutDeparture>,
    total: u64,
}

impl LayoutDepartures {
    pub(crate) const fn new(items: Vec<LayoutDeparture>, total: u64) -> Self {
        Self { items, total }
    }

    /// The kept contiguous line ranges, in ascending order.
    pub fn items(&self) -> &[LayoutDeparture] {
        &self.items
    }

    /// The exact total number of departing lines, kept or not.
    pub const fn total(&self) -> u64 {
        self.total
    }

    /// The total number of departing lines covered by [`Self::items`].
    pub fn kept_lines(&self) -> u64 {
        self.items
            .iter()
            .fold(0u64, |acc, dep| acc.saturating_add(dep.line_count()))
    }

    /// Whether departing lines were left out: [`Self::kept_lines`] is less than [`Self::total`].
    pub fn is_truncated(&self) -> bool {
        self.kept_lines() < self.total
    }
}

/// Summary of one repetitive layout convention, with exact counts and the first
/// [`LAYOUT_DEPARTURES_KEPT`] contiguous departing line ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutConvention {
    kind: LayoutConventionKind,
    matching_lines: u64,
    total_lines: u64,
    locations: u64,
    departures: LayoutDepartures,
}

impl LayoutConvention {
    pub const fn kind(&self) -> LayoutConventionKind {
        self.kind
    }

    pub const fn reason(&self) -> Reason {
        self.kind.reason()
    }

    /// Exact count of lines (or CRLF line breaks) matching the convention.
    pub const fn matching_lines(&self) -> u64 {
        self.matching_lines
    }

    /// Exact denominator: all CRLF/LF line breaks for [`LayoutConventionKind::CrlfLineEndings`],
    /// or all lines otherwise.
    pub const fn total_lines(&self) -> u64 {
        self.total_lines
    }

    /// Exact count of `review` locations of [`Self::reason`].
    pub const fn locations(&self) -> u64 {
        self.locations
    }

    /// Whether every counted line/break matched the convention (`matching_lines == total_lines`).
    pub const fn is_uniform(&self) -> bool {
        self.matching_lines == self.total_lines
    }

    /// The first [`LAYOUT_DEPARTURES_KEPT`] contiguous departing line ranges, with the exact total
    /// number of departing lines. Always empty for [`LayoutConventionKind::RepeatedSpaces`].
    pub const fn departures(&self) -> &LayoutDepartures {
        &self.departures
    }
}

/// A completed review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    edition: Edition,
    medium: Medium,
    ingress: IngressInfo,
    counts: Counts,
    classes: [u64; 6],
    reasons: [u64; Reason::COUNT],
    rules: [u64; RULES.len()],
    layout_conventions: Vec<LayoutConvention>,
    locations: Detail<ReviewLocation>,
}

impl Review {
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    pub const fn medium(&self) -> Medium {
        self.medium
    }

    /// The input's encoding and offset unit.
    pub const fn ingress(&self) -> &IngressInfo {
        &self.ingress
    }

    /// Lengths of the decoded text.
    pub const fn counts(&self) -> &Counts {
        &self.counts
    }

    pub const fn outcome(&self) -> Outcome {
        if self.warnings() > 0 {
            Outcome::Attention
        } else {
            Outcome::Clear
        }
    }

    /// Locations of the warning classes, 1 to 4.
    pub const fn warnings(&self) -> u64 {
        let [one, two, three, four, _, _] = self.classes;
        one.saturating_add(two)
            .saturating_add(three)
            .saturating_add(four)
    }

    /// Locations whose primary reason is in `class`.
    pub fn class_count(&self, class: ReviewClass) -> u64 {
        self.classes.get(class.index()).copied().unwrap_or(0)
    }

    /// Locations whose primary reason is `reason`.
    pub fn reason_count(&self, reason: Reason) -> u64 {
        self.reasons.get(reason.index()).copied().unwrap_or(0)
    }

    /// Each reason with at least one location, in rank order, with its count.
    pub fn reason_counts(&self) -> impl Iterator<Item = (Reason, u64)> + '_ {
        Reason::ALL
            .iter()
            .zip(self.reasons)
            .filter(|&(_, count)| count > 0)
            .map(|(&reason, count)| (reason, count))
    }

    /// Each rule the review ran, in catalogue order, with its raw match count. Several rules can
    /// match one location.
    pub fn rule_counts(&self) -> impl Iterator<Item = (RuleId, u64)> + '_ {
        RULES.iter().copied().zip(self.rules)
    }

    /// Repetitive layout conventions summarized by this review, in fixed order.
    pub fn layout_conventions(&self) -> &[LayoutConvention] {
        &self.layout_conventions
    }

    /// The locations kept, in rank order: by class, then by severity, then by position. The
    /// total counts every location.
    pub const fn locations(&self) -> &Detail<ReviewLocation> {
        &self.locations
    }

    /// This review with the locations it kept in position order, by where each starts and ends,
    /// for a reader going through the text from the top. Every count is unchanged.
    #[must_use]
    pub fn in_position_order(&self) -> Self {
        let mut kept = self.locations.items().to_vec();
        kept.sort_by_key(|location| {
            let range = location.location();
            (range.start, range.end)
        });
        Self {
            locations: Detail::new(kept, self.locations.total()),
            ..self.clone()
        }
    }

    /// This review keeping only its first `limit` locations, for a report that must fit a
    /// smaller space. Every count is unchanged.
    #[must_use]
    pub fn truncated(&self, limit: usize) -> Self {
        let items = self.locations.items();
        let kept = items.get(..limit).unwrap_or(items).to_vec();
        Self {
            locations: Detail::new(kept, self.locations.total()),
            ..self.clone()
        }
    }
}

/// Outcome of [`review`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum ReviewOutcome {
    /// The review finished.
    Complete(Review),
    /// The input is not valid in its declared encoding; nothing was classified.
    InvalidEncoding(EncodingFailure, IngressInfo),
}

/// Review `input` under `request`, within `options`.
///
/// # Errors
///
/// [`OperationError`] when `input` is over the input cap, or decoding or the matches need more
/// output or storage than `options` allows, or an allocation fails. No error gives a partial
/// result.
pub fn review<'a>(
    input: impl Into<Input<'a>>,
    request: &ReviewRequest,
    options: &Options,
) -> Result<ReviewOutcome, OperationError> {
    let input = input.into();
    options.admit_input(input)?;
    let mut stream = ReviewStream::for_input(*request, input, *options);
    match input {
        Input::Str(text) => stream.feed_str_eof(text)?,
        Input::Utf8Bytes(bytes) => stream.feed_eof(bytes)?,
        Input::Utf16LeBytes(bytes) | Input::Utf16BeBytes(bytes) => {
            stream.feed(bytes)?;
        }
        Input::Utf16Units(units) => stream.feed_utf16_units(units)?,
    }
    stream.finish()
}

/// For a mixed-script word, the script most of its letters can belong to, and the letters that
/// cannot. Characters with no script of their own, such as many accents, belong anywhere.
/// `locate` gives where a letter, as a UTF-8 range of `word`, is in the input.
pub(crate) fn word_letters(
    edition: Edition,
    word: &str,
    locate: impl Fn(Range<usize>) -> Result<Span, Exhaustion>,
) -> Result<WordLetters, Exhaustion> {
    let unicode = edition.unicode();
    let own_scripts = |scalar: char| {
        if crate::matchers::is_word_transparent(scalar) {
            return None;
        }
        unicode
            .script_extensions(scalar)
            .filter(|scripts| !no_script_of_its_own(*scripts))
    };
    if word.len() > WORD_PROBE_BYTES {
        return Ok(WordLetters {
            majority: None,
            odd: Detail::new(Vec::new(), 0),
        });
    }
    // At most 256 bytes, so at most 256 tallied scripts.
    let mut tally: Vec<(RawScript, u32)> = Vec::new();
    for scalar in word.chars() {
        for script in own_scripts(scalar)
            .iter()
            .flat_map(|scripts| scripts.iter())
        {
            match tally.iter_mut().find(|(known, _)| *known == script) {
                Some((_, count)) => *count += 1,
                None => {
                    tally
                        .try_reserve(1)
                        .map_err(|_| Exhaustion::AllocationFailed)?;
                    tally.push((script, 1));
                }
            }
        }
    }
    let mut majority: Option<(RawScript, u32)> = None;
    for &(script, count) in &tally {
        if majority.is_none_or(|(_, most)| count > most) {
            majority = Some((script, count));
        }
    }
    let majority = majority.map(|(script, _)| script);
    let mut odd = Vec::new();
    let mut total = 0u64;
    for (offset, scalar) in word.char_indices() {
        let Some(scripts) = own_scripts(scalar) else {
            continue;
        };
        if majority.is_some_and(|script| scripts.contains(script)) {
            continue;
        }
        total += 1;
        if odd.len() < ODD_LETTERS_KEPT {
            odd.try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            odd.push(OddLetter {
                scalar,
                location: locate(offset..offset + scalar.len_utf8())?,
                scripts,
            });
        }
    }
    Ok(WordLetters {
        majority,
        odd: Detail::new(odd, total),
    })
}

/// Whether the matches of `rule` cover a word, a whitespace run or the whole text, so that even
/// a one-scalar match is about the run, never about that scalar's own facts.
fn wide_rule(rule: RuleId) -> bool {
    [
        RuleId::MIXED_SCRIPT_WORDS,
        RuleId::REPEATED_SPACES,
        RuleId::OUTER_WHITESPACE,
        RuleId::LINE_END_WHITESPACE,
        RuleId::BLANK,
    ]
    .contains(&rule)
}

/// The reason of an invisible scalar no context explains.
fn invisible_reason(scalar: char, classes: crate::Classes) -> Reason {
    if classes.contains(Class::VariationSelector) {
        Reason::VariationSelectors
    } else if classes.contains(Class::TagPayload)
        || classes.contains(Class::LanguageTag)
        || classes.contains(Class::CancelTag)
    {
        Reason::TagPayload
    } else {
        // U+2060 WORD JOINER and U+FEFF, which inside text works as one, join words rather than
        // split them, so they are not counted as zero width spaces.
        match scalar {
            '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}' => Reason::Joiner,
            '\u{200B}' => Reason::ZeroWidthSpace,
            _ => Reason::Invisible,
        }
    }
}

/// Whether `scripts` is only Common, Inherited or Unknown.
fn no_script_of_its_own(scripts: ScriptExtensions) -> bool {
    let mut values = scripts.iter();
    matches!(
        (values.next(), values.next()),
        (Some(only), None) if only.is_common() || only.is_inherited() || only.is_unknown()
    )
}
