//! `review@1`: which parts of a text deserve a reader's attention, with no policy and no repairs.
//!
//! [`review`] runs a fixed set of rule matchers and one scan of scalar facts over the strictly
//! decoded original, classifies every match in its context, groups the matches into locations
//! and ranks them. A location is one place in the text: matches with overlapping extents, a run
//! of tag characters or a run of variation selectors. It has one primary [`Reason`], which gives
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
//! classified from their scalar facts and context by [`Classifier::scalar_reason`], whichever
//! rule matched them, if any. The catalogue is moving these scalars between rules
//! (`direction-marks@1`, `blank-substitutes@1`, `object-replacements@1` split out of
//! `bidi-controls@1` and `invisibles@1`), and this classification must not change when a rule ID
//! does. The other reasons come from the rules in [`RULES`], whose matchers define the contexts
//! (exemptions for real writing systems, emoji and registered variation sequences).

use std::cell::Cell;
use std::collections::BinaryHeap;
use std::fmt;
use std::ops::Range;

use bounded_unicode::{MajorCategory, RawScript, ScriptExtensions};

use crate::accounting::Accounting;
use crate::admission::{DECODED_SOURCE, Detail, IngressInfo, ORIGINAL_SOURCE, measure};
use crate::coordinates::range_of;
use crate::execution::StorageAccount;
use crate::ingress::{IngressDecode, decode_ingress};
use crate::location::IngressMap;
use crate::matchers::{self, Event, Matcher, Start};
use crate::policy::check_rule_feature;
use crate::{
    BuildError, Class, Counts, DecompositionTag, Edition, EncodingFailure, Exhaustion,
    IngressConfig, Input, MatchKind, OperationError, Options, RuleId, Span, range_value,
};

mod json;

pub use crate::c1::CodePageReadings;
pub use json::{write_complete_json_in_position_order, write_json};

/// The classification this module implements. A change to which findings warrant attention
/// changes this ID.
pub const CLASSIFICATION: &str = "review@1";

/// Locations a review keeps by default.
pub const DEFAULT_SHOWN: usize = 64;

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

/// The rules a review runs, in catalogue order. `controls@1`, `controls-except-tab-lf@1`,
/// `controls-except-lf@1`, `source-controls@1` and `line-breaks@1` are left out: controls, TAB
/// and line feeds come from the scan of scalar facts, which also classifies what `direction-marks@1`,
/// `object-replacements@1`, `replacement-characters@1` and `blank-substitutes@1` match; those
/// four run so that a review counts their matches.
pub const RULES: [RuleId; 26] = [
    RuleId::TAG_PAYLOADS_V1,
    RuleId::EMOJI_V1,
    RuleId::BIDI_CONTROLS_V1,
    RuleId::DIRECTION_MARKS_V1,
    RuleId::INVISIBLES_V1,
    RuleId::STYLED_ALPHANUMERICS_V1,
    RuleId::PRIVATE_USE_V1,
    RuleId::UNASSIGNED_V1,
    RuleId::OBJECT_REPLACEMENTS_V1,
    RuleId::NON_NFC_V1,
    RuleId::CR_V1,
    RuleId::PASTE_DEBRIS_V1,
    RuleId::SPACE_VARIANTS_V1,
    RuleId::HYPHEN_VARIANTS_V1,
    RuleId::SOFT_HYPHENS_V1,
    RuleId::NONSTANDARD_SEPARATORS_V1,
    RuleId::LINE_END_WHITESPACE_V1,
    RuleId::OUTER_WHITESPACE_V1,
    RuleId::REPEATED_SPACES_V1,
    RuleId::DETACHED_MARKS_V1,
    RuleId::EXCESSIVE_MARKS_V1,
    RuleId::BLANK_V1,
    RuleId::BLANK_SUBSTITUTES_V1,
    RuleId::MIXED_SCRIPT_WORDS_V1,
    RuleId::WORD_JOINERS_V1,
    RuleId::REPLACEMENT_CHARACTERS_V1,
];

/// The source index of the scan of scalar facts, after the rules.
#[allow(clippy::cast_possible_truncation, reason = "26 rules")]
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

            /// Stable identifier, such as `direction-override`.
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
    DirectionOverride => DirectionAndControls, "direction-override", "Direction override";
    DirectionEmbedding => DirectionAndControls, "direction-embedding", "Direction embedding";
    DirectionIsolate => DirectionAndControls, "direction-isolate", "Direction isolate";
    DirectionTerminator => DirectionAndControls, "direction-terminator", "End of direction formatting";
    Escape => DirectionAndControls, "escape", "Escape character";
    LoneCarriageReturn => DirectionAndControls, "lone-carriage-return", "Carriage return without a line feed";
    Control => DirectionAndControls, "control", "Control character";
    C1Control => DirectionAndControls, "c1-control", "C1 control character";
    TagPayload => HiddenContent, "tag-payload", "Hidden tag characters";
    VariationSelectors => HiddenContent, "variation-selectors", "Unexplained variation selectors";
    Joiner => HiddenContent, "joiner", "Unjustified joiner";
    UnresolvedSpelling => HiddenContent, "unresolved-spelling", "Spelling with an unresolved joiner";
    ByteOrderMarkInText => HiddenContent, "byte-order-mark-in-text", "Byte-order mark inside text";
    ZeroWidthSpace => HiddenContent, "zero-width-space", "Hidden spacing";
    Invisible => HiddenContent, "invisible", "Invisible character";
    MixedScriptWord => DeceptiveSpelling, "mixed-script-word", "Mixed-script word";
    DirectionMarkInWord => DeceptiveSpelling, "direction-mark-in-word", "Direction mark between letters or digits";
    StyledLetter => DeceptiveSpelling, "styled-letter", "Styled lookalike";
    BlankSubstitute => DeceptiveSpelling, "blank-substitute", "Blank substitute";
    ObjectPlaceholder => DeceptiveSpelling, "object-placeholder", "Object placeholder";
    DetachedMark => UnusualText, "detached-mark", "Detached combining mark";
    ExcessiveMarks => UnusualText, "excessive-marks", "Excessive combining marks";
    Unassigned => UnusualText, "unassigned", "Unassigned character";
    ReplacementCharacter => UnusualText, "replacement-character", "Replacement character";
    Separator => UnusualText, "separator", "Nonstandard separator";
    BomBeforeShebang => UnusualText, "bom-before-shebang", "Byte-order mark before #!";
    DirectionMark => Typography, "direction-mark", "Direction mark";
    Typography => Typography, "typography", "Compatibility character";
    Emoji => Typography, "emoji", "Emoji";
    BoundaryNonJoiner => Typography, "boundary-non-joiner", "Non-joiner at a word boundary";
    NotNfc => Typography, "not-nfc", "Not in NFC";
    PrivateUse => Typography, "private-use", "Private-use character";
    SpaceVariant => Typography, "space-variant", "Space variant";
    HyphenVariant => Typography, "hyphen-variant", "Hyphen variant";
    SoftHyphen => Typography, "soft-hyphen", "Soft hyphen";
    WordJoiner => Typography, "word-joiner", "Word joiner";
    Tab => Layout, "tab", "Tab";
    LineEnding => Layout, "line-ending", "CRLF line ending";
    RepeatedSpaces => Layout, "repeated-spaces", "Repeated spaces";
    OuterWhitespace => Layout, "outer-whitespace", "Outer whitespace";
    LineEndWhitespace => Layout, "line-end-whitespace", "Line-end whitespace";
    BlankText => Layout, "blank-text", "Blank text";
    FileSignature => Layout, "file-signature", "File signature";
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

    /// Whether adjacent matches for this reason are one construct: a tag run or a selector run.
    const fn joins_adjacent(self) -> bool {
        matches!(self, Self::TagPayload | Self::VariationSelectors)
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
    let mut storage = StorageAccount::new(options.storage_bytes());
    let mut acct = Accounting::new(Some(&mut storage));
    let (text, map, signature) = match decode_ingress(
        input,
        IngressConfig::default(),
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        options.output_bytes(),
        &mut acct,
    ) {
        IngressDecode::Decoded(decoded) => decoded.into_parts(),
        IngressDecode::InvalidEncoding(failure) => {
            return Ok(ReviewOutcome::InvalidEncoding(
                failure,
                IngressInfo::of(input, None),
            ));
        }
        IngressDecode::Failed(ex) => return Err(options.error(ex)),
    };
    let classifier = Classifier {
        edition: request.edition,
        medium: request.medium,
        text: &text,
        blank_run: Cell::new(None),
        mark_run: Cell::new(None),
    };
    classifier
        .run(request, &map, IngressInfo::of(input, signature), &mut acct)
        .map(ReviewOutcome::Complete)
        .map_err(|ex| options.error(ex))
}

/// One classified match, in decoded byte offsets.
#[derive(Clone, Copy)]
struct Finding {
    start: u32,
    end: u32,
    source: u8,
    reason: Reason,
    attached: bool,
}

impl Finding {
    const fn source_bit(&self) -> u32 {
        if self.source < SCAN {
            1 << self.source
        } else {
            0
        }
    }

    const fn overlaps(&self, start: u32, end: u32) -> bool {
        self.start < end && start < self.end
    }
}

/// One location while counting: its extent in decoded offsets and its reasons.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Loc {
    start: u32,
    end: u32,
    reason: Reason,
    secondary: u64,
    rules: u32,
}

impl Loc {
    const fn key(&self) -> (Reason, u32, u32) {
        (self.reason, self.start, self.end)
    }
}

impl PartialOrd for Loc {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Loc {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

/// A location being built from findings.
struct Group {
    /// The union of every finding's extent, which a later finding must overlap to join.
    start: u32,
    end: u32,
    /// The extent of the findings of the best class so far: the location's extent, so a tag run
    /// inside an emoji cluster is marked without its visible base.
    best: (ReviewClass, u32, u32),
    /// Reasons of every finding, primary included.
    reasons: u64,
    rules: u32,
    /// Where the latest tag or selector run of the group ends, for joining an adjacent one.
    run_end: Option<(Reason, u32)>,
}

impl Group {
    fn new(finding: &Finding) -> Self {
        Self {
            start: finding.start,
            end: finding.end,
            best: (finding.reason.class(), finding.start, finding.end),
            reasons: finding.reason.bit(),
            rules: finding.source_bit(),
            run_end: finding
                .reason
                .joins_adjacent()
                .then_some((finding.reason, finding.end)),
        }
    }

    fn takes(&self, finding: &Finding) -> bool {
        finding.start < self.end
            || (finding.start == self.start && finding.end == self.end)
            || self.run_end == Some((finding.reason, finding.start))
    }

    fn add(&mut self, finding: &Finding) {
        self.end = self.end.max(finding.end);
        let class = finding.reason.class();
        let (best, start, end) = self.best;
        if class < best {
            self.best = (class, finding.start, finding.end);
        } else if class == best {
            self.best = (best, start.min(finding.start), end.max(finding.end));
        }
        self.reasons |= finding.reason.bit();
        self.rules |= finding.source_bit();
        if finding.reason.joins_adjacent() {
            self.run_end = Some((finding.reason, finding.end));
        }
    }

    /// The location: its best reason is primary. A non-joiner at a word boundary between
    /// Arabic-script letters, or after a virama at the end of a word, is quiet whatever else
    /// matched it, as the extension decided for the first.
    fn finish(&self) -> Loc {
        let mut reasons = Reasons(self.reasons);
        if reasons.contains(Reason::BoundaryNonJoiner) {
            let warnings = Reason::ALL
                .iter()
                .filter(|reason| reason.class().is_warning())
                .fold(0, |mask, reason| mask | reason.bit());
            reasons = Reasons(reasons.0 & !warnings);
        }
        let reason = reasons.iter().next().unwrap_or(Reason::Invisible);
        let (best, start, end) = self.best;
        let (start, end) = if best == reason.class() {
            (start, end)
        } else {
            (self.start, self.end)
        };
        Loc {
            start,
            end,
            reason,
            secondary: reasons.0 & !reason.bit(),
            rules: self.rules,
        }
    }
}

/// Counts every location and keeps the ones a review shows.
struct Tally {
    classes: [u64; 6],
    reasons: [u64; Reason::COUNT],
    total: u64,
    /// The `shown` best-ranked locations, the worst on top.
    best: BinaryHeap<Loc>,
    shown: usize,
    /// The first location of each reason, by position.
    first: [Option<Loc>; Reason::COUNT],
}

impl Tally {
    fn record(&mut self, loc: Loc) -> Result<(), Exhaustion> {
        let class = self
            .classes
            .get_mut(loc.reason.class().index())
            .ok_or(Exhaustion::Internal)?;
        *class = class.saturating_add(1);
        let count = self
            .reasons
            .get_mut(loc.reason.index())
            .ok_or(Exhaustion::Internal)?;
        *count = count.saturating_add(1);
        self.total = self.total.saturating_add(1);
        let first = self
            .first
            .get_mut(loc.reason.index())
            .ok_or(Exhaustion::Internal)?;
        if first.is_none_or(|kept| (loc.start, loc.end) < (kept.start, kept.end)) {
            *first = Some(loc);
        }
        if self.shown == 0 {
            return Ok(());
        }
        if self.best.len() >= self.shown {
            match self.best.peek() {
                Some(worst) if loc < *worst => {
                    self.best.pop();
                }
                _ => return Ok(()),
            }
        } else {
            self.best
                .try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
        }
        self.best.push(loc);
        Ok(())
    }

    /// The locations shown, in rank order: a representative of each nonempty class, then the
    /// first location of each nonempty reason, then the best-ranked others.
    fn shown(self) -> Result<Vec<Loc>, Exhaustion> {
        let mut chosen: Vec<Loc> = Vec::new();
        chosen
            .try_reserve_exact(self.shown.min(Reason::COUNT + self.best.len()))
            .map_err(|_| Exhaustion::AllocationFailed)?;
        let class_representatives = ReviewClass::ALL.iter().filter_map(|&class| {
            Reason::ALL
                .iter()
                .filter(|reason| reason.class() == class)
                .find_map(|reason| self.first.get(reason.index()).copied().flatten())
        });
        let reason_representatives = self.first.iter().flatten().copied();
        let mut best = self.best.into_vec();
        best.sort_unstable();
        for loc in class_representatives
            .chain(reason_representatives)
            .chain(best)
        {
            if chosen.len() >= self.shown {
                break;
            }
            if !chosen.contains(&loc) {
                chosen.push(loc);
            }
        }
        chosen.sort_unstable();
        Ok(chosen)
    }
}

/// Classifies matches of one text in their context.
struct Classifier<'t> {
    edition: Edition,
    medium: Medium,
    text: &'t str,
    /// The latest run of U+2800 read, and whether it is inside Braille text.
    blank_run: Cell<Option<(usize, usize, bool)>>,
    /// The latest run of direction marks read, and whether a letter or digit is on each side.
    mark_run: Cell<Option<(usize, usize, bool)>>,
}

impl Classifier<'_> {
    fn run(
        &self,
        request: &ReviewRequest,
        map: &IngressMap,
        ingress: IngressInfo,
        acct: &mut Accounting<'_>,
    ) -> Result<Review, Exhaustion> {
        let text = self.text;
        let mut findings: Vec<Finding> = Vec::new();
        let mut findings_cap = 0usize;
        let mut rule_counts = [0u64; RULES.len()];
        for (index, (&rule, count)) in RULES.iter().zip(rule_counts.iter_mut()).enumerate() {
            let source = u8::try_from(index).map_err(|_| Exhaustion::Internal)?;
            matchers::run(
                self.edition,
                text,
                Start::Input,
                Matcher::Rule(rule),
                acct,
                |event, acct| {
                    let Event::Complete { span, kind, .. } = event else {
                        return Ok(());
                    };
                    *count = count.saturating_add(1);
                    if rule == RuleId::OUTER_WHITESPACE_V1 && self.final_line_ending(span.clone()) {
                        return Ok(());
                    }
                    let reason = self.rule_reason(rule, span.clone(), kind);
                    let finding = finding(span, source, reason)?;
                    acct.push_tracked_sublinear(&mut findings, &mut findings_cap, finding)
                },
            )?;
        }
        for (at, scalar) in text.char_indices() {
            if let Some(reason) = self.scan_reason(scalar, at) {
                let finding = finding(at..at + scalar.len_utf8(), SCAN, reason)?;
                acct.push_tracked_sublinear(&mut findings, &mut findings_cap, finding)?;
            }
        }
        // Narrow findings first, each kind in text order.
        findings.sort_unstable_by_key(|f| (f.reason.is_wide(), f.start, f.end));
        let split = findings.partition_point(|f| !f.reason.is_wide());
        let (narrow, wide) = findings.split_at_mut(split);
        let mut tally = Tally {
            classes: [0; 6],
            reasons: [0; Reason::COUNT],
            total: 0,
            best: BinaryHeap::new(),
            shown: request.shown,
            first: [None; Reason::COUNT],
        };
        group_narrow(narrow, wide, &mut tally)?;
        group_wide(wide, &mut tally)?;
        let classes = tally.classes;
        let reasons = tally.reasons;
        let total = tally.total;
        let shown = tally.shown()?;
        acct.release_tracked_vec(&mut findings, &mut findings_cap);
        let locations = self.describe(&shown, map)?;
        Ok(Review {
            edition: self.edition,
            medium: self.medium,
            ingress,
            counts: measure(self.edition, text),
            classes,
            reasons,
            rules: rule_counts,
            locations: Detail::new(locations, total),
        })
    }

    /// The reason a scalar's facts give it, whatever rule matched it, or `None` when its
    /// reason depends on the rule. See the module's note on coupling.
    fn scalar_reason(&self, scalar: char, at: usize) -> Option<Reason> {
        Some(match scalar {
            '\u{200E}' | '\u{200F}' | '\u{061C}' if self.mark_between_letters(at) => {
                Reason::DirectionMarkInWord
            }
            '\u{200E}' | '\u{200F}' | '\u{061C}' => Reason::DirectionMark,
            '\u{202D}' | '\u{202E}' => Reason::DirectionOverride,
            '\u{202A}' | '\u{202B}' => Reason::DirectionEmbedding,
            '\u{2066}'..='\u{2068}' => Reason::DirectionIsolate,
            '\u{202C}' | '\u{2069}' => Reason::DirectionTerminator,
            '\t' => Reason::Tab,
            // A CR that `cr@1` matches alone, with no LF after it: printed to a terminal it
            // returns to the start of the line, and the text after it covers the text before.
            '\r' => Reason::LoneCarriageReturn,
            '\u{1B}' => Reason::Escape,
            '\u{2800}' if !self.inside_braille(at) => Reason::BlankSubstitute,
            '\u{FFFC}' => Reason::ObjectPlaceholder,
            '\u{FFFD}' => Reason::ReplacementCharacter,
            // A script's first two bytes must be #! for the system to run the interpreter it
            // names, so a signature before them stops the script from running as one.
            '\u{FEFF}'
                if at == 0
                    && self
                        .text
                        .get(3..)
                        .is_some_and(|rest| rest.starts_with("#!")) =>
            {
                Reason::BomBeforeShebang
            }
            '\u{FEFF}' if at == 0 => match self.medium {
                Medium::File => Reason::FileSignature,
                Medium::String => Reason::Invisible,
            },
            // Inside the text it can be an old spelling of a word joiner or the signature of a
            // file joined onto another, and no rule can tell which.
            '\u{FEFF}' => Reason::ByteOrderMarkInText,
            '\u{0080}'..='\u{009F}' => Reason::C1Control,
            _ if scalar != '\n' && self.edition.classes(scalar).contains(Class::Control) => {
                Reason::Control
            }
            _ => return None,
        })
    }

    /// What the scan of scalar facts reports: the scalars [`Classifier::scalar_reason`] fixes,
    /// except CR, which `cr@1` reports with its LF; and each compatibility character that no
    /// rule of the review reports, such as a ligature, which NFKC spells with other characters,
    /// or a superscript two or three ending a unit symbol, which `styled-alphanumerics@1` passes.
    fn scan_reason(&self, scalar: char, at: usize) -> Option<Reason> {
        if scalar == '\r' {
            return None;
        }
        self.scalar_reason(scalar, at).or_else(|| {
            (range_value(self.edition.tables().compatibility_notes, scalar)
                || (matches!(scalar, '\u{00B2}' | '\u{00B3}')
                    && matchers::context::is_unit_exponent(
                        self.edition,
                        self.text.get(..at).unwrap_or(""),
                        self.text.get(at + scalar.len_utf8()..).unwrap_or(""),
                    )))
            .then_some(Reason::Typography)
        })
    }

    /// The reason of a rule's match in its context.
    fn rule_reason(&self, rule: RuleId, span: Range<usize>, kind: MatchKind) -> Reason {
        let single = self
            .text
            .get(span.clone())
            .and_then(|matched| {
                let mut chars = matched.chars();
                chars.next().filter(|_| chars.next().is_none())
            })
            .filter(|_| !wide_rule(rule));
        if let Some(reason) = single.and_then(|scalar| self.scalar_reason(scalar, span.start)) {
            return reason;
        }
        match rule {
            RuleId::TAG_PAYLOADS_V1 => Reason::TagPayload,
            RuleId::EMOJI_V1 => Reason::Emoji,
            // Every bidi control has a scalar reason; an unknown one counts as the worst.
            RuleId::BIDI_CONTROLS_V1 => Reason::DirectionOverride,
            // These match single scalars that the scalar facts classify; the arms name the
            // reason a match without one would get.
            RuleId::DIRECTION_MARKS_V1 => Reason::DirectionMark,
            RuleId::OBJECT_REPLACEMENTS_V1 => Reason::ObjectPlaceholder,
            RuleId::REPLACEMENT_CHARACTERS_V1 => Reason::ReplacementCharacter,
            RuleId::BLANK_SUBSTITUTES_V1 => Reason::BlankSubstitute,
            RuleId::INVISIBLES_V1 | RuleId::PASTE_DEBRIS_V1 => match kind {
                MatchKind::Scalar {
                    scalar: '\u{200C}', ..
                } if rule == RuleId::PASTE_DEBRIS_V1
                    && (self.non_joiner_in_arabic(span.clone())
                        || self.non_joiner_after_virama(span.start)) =>
                {
                    Reason::BoundaryNonJoiner
                }
                // A soft hyphen that repeats the one before it is the paste-debris match.
                MatchKind::Scalar {
                    scalar: '\u{00AD}', ..
                } => Reason::SoftHyphen,
                MatchKind::Scalar { scalar, classes } => invisible_reason(scalar, classes),
                MatchKind::RepeatedWordBreak { .. } => Reason::ZeroWidthSpace,
                MatchKind::MarkAfterJoiner { .. } => Reason::Joiner,
                kind if kind.is_unresolved_spelling() => Reason::UnresolvedSpelling,
                _ => Reason::TagPayload,
            },
            RuleId::STYLED_ALPHANUMERICS_V1 => match kind {
                MatchKind::StyledCompatibility { scalar, tag }
                    if self.ordinary_typography(scalar, tag, span) =>
                {
                    Reason::Typography
                }
                _ => Reason::StyledLetter,
            },
            RuleId::PRIVATE_USE_V1 => Reason::PrivateUse,
            RuleId::UNASSIGNED_V1 => Reason::Unassigned,
            RuleId::NON_NFC_V1 => Reason::NotNfc,
            RuleId::CR_V1 => Reason::LineEnding,
            RuleId::SPACE_VARIANTS_V1 => Reason::SpaceVariant,
            RuleId::HYPHEN_VARIANTS_V1 => Reason::HyphenVariant,
            RuleId::SOFT_HYPHENS_V1 => Reason::SoftHyphen,
            RuleId::WORD_JOINERS_V1 => Reason::WordJoiner,
            RuleId::NONSTANDARD_SEPARATORS_V1 => Reason::Separator,
            RuleId::LINE_END_WHITESPACE_V1 => Reason::LineEndWhitespace,
            RuleId::OUTER_WHITESPACE_V1 => Reason::OuterWhitespace,
            RuleId::REPEATED_SPACES_V1 => Reason::RepeatedSpaces,
            RuleId::DETACHED_MARKS_V1 => Reason::DetachedMark,
            RuleId::EXCESSIVE_MARKS_V1 => Reason::ExcessiveMarks,
            RuleId::BLANK_V1 => Reason::BlankText,
            // mixed-script-words@1 and any rule added to RULES without a reason here.
            _ => Reason::MixedScriptWord,
        }
    }

    /// Whether the run of direction marks holding the one at `at` stands directly between two
    /// letters or digits, past combining marks on the left: the position where a mark can
    /// reorder what right-to-left text displays, as in `photo.png` U+200F `x.exe`. Each run is
    /// read once per pass, since every pass asks in text order.
    fn mark_between_letters(&self, at: usize) -> bool {
        if let Some((start, end, inside)) = self.mark_run.get()
            && (start..end).contains(&at)
        {
            return inside;
        }
        let unicode = self.edition.unicode();
        let marks: &[char] = &['\u{200E}', '\u{200F}', '\u{061C}'];
        let head = self.text.get(..at).unwrap_or("");
        let tail = self.text.get(at..).unwrap_or("");
        let start = head.trim_end_matches(marks).len();
        let end = self.text.len() - tail.trim_start_matches(marks).len();
        let letter_or_digit = |scalar: char| {
            matches!(
                unicode.major_category(scalar),
                MajorCategory::Letter | MajorCategory::Number
            )
        };
        let before = self
            .text
            .get(..start)
            .and_then(|head| head.chars().rev().find(|&c| !unicode.is_mark(c)));
        let after = self.text.get(end..).and_then(|tail| tail.chars().next());
        let inside = before.is_some_and(letter_or_digit) && after.is_some_and(letter_or_digit);
        self.mark_run.set(Some((start, end, inside)));
        inside
    }

    /// Whether `span` is exactly the one LF or CRLF that ends the text: a file's line
    /// terminator, or the line ending that copying a line almost always brings along, not outer
    /// whitespace of the text.
    fn final_line_ending(&self, span: Range<usize>) -> bool {
        span.end == self.text.len() && matches!(self.text.get(span), Some("\n" | "\r\n"))
    }

    /// Whether the nearest scalars other than U+2800 on either side of the one at `at` include a
    /// non-blank Braille pattern: a blank inside Braille text, which is quiet. Each run of
    /// blanks is read once per pass, since every pass asks in text order.
    fn inside_braille(&self, at: usize) -> bool {
        if let Some((start, end, inside)) = self.blank_run.get()
            && (start..end).contains(&at)
        {
            return inside;
        }
        let braille = |scalar: char| ('\u{2801}'..='\u{28FF}').contains(&scalar);
        let head = self.text.get(..at).unwrap_or("");
        let tail = self.text.get(at..).unwrap_or("");
        let start = head.trim_end_matches('\u{2800}').len();
        let end = self.text.len() - tail.trim_start_matches('\u{2800}').len();
        let before = self
            .text
            .get(..start)
            .and_then(|head| head.chars().next_back());
        let after = self.text.get(end..).and_then(|tail| tail.chars().next());
        let inside = before.is_some_and(braille) || after.is_some_and(braille);
        self.blank_run.set(Some((start, end, inside)));
        inside
    }

    /// Whether a styled character is ordinary typography: a superscript or subscript number, as
    /// in m² and CO₂, a Roman numeral, a styled letter or symbol with no letter beside it (as ℝ,
    /// a mathematical italic x in a formula, a standalone circled or parenthesized letter, or a
    /// unit square such as U+339E after a digit), or an enclosed or punctuated number (such as a
    /// circled, parenthesized or full-stop digit) with no decimal digit or non-CJK letter beside
    /// it. Beside a letter of Hangul, Han, Hiragana, Katakana or Bopomofo it is a list marker.
    /// A styled letter or symbol beside a letter, such as a bold a in "paypal" or U+2120 after a
    /// word, stays a warning, as do all mathematical `<font>` digits and any enclosed or
    /// punctuated digit beside a decimal digit or a non-CJK letter.
    fn ordinary_typography(&self, scalar: char, tag: DecompositionTag, span: Range<usize>) -> bool {
        let unicode = self.edition.unicode();
        match unicode.major_category(scalar) {
            MajorCategory::Number => match tag {
                DecompositionTag::Super | DecompositionTag::Sub => true,
                // The Roman numerals are letter numbers (Nl); the enclosed and decorated digits
                // tagged <compat> are other numbers (No).
                DecompositionTag::Compat => match unicode
                    .general_category(scalar)
                    .map(|category| category.code())
                {
                    Some("Nl") => true,
                    Some("No") => !self.non_cjk_letter_or_decimal_digit_beside(span),
                    _ => false,
                },
                DecompositionTag::Circle => !self.non_cjk_letter_or_decimal_digit_beside(span),
                _ => false,
            },
            MajorCategory::Letter | MajorCategory::Symbol => !self.letter_beside(span),
            _ => false,
        }
    }

    /// Whether the nearest scalar before or after `span`, past combining marks, is a letter.
    fn letter_beside(&self, span: Range<usize>) -> bool {
        let unicode = self.edition.unicode();
        let letter = |scalar: char| unicode.major_category(scalar) == MajorCategory::Letter;
        let before = self
            .text
            .get(..span.start)
            .and_then(|head| head.chars().rev().find(|&c| !unicode.is_mark(c)));
        let after = self
            .text
            .get(span.end..)
            .and_then(|tail| tail.chars().find(|&c| !unicode.is_mark(c)));
        before.is_some_and(letter) || after.is_some_and(letter)
    }

    /// Whether the nearest scalar before or after `span`, past combining marks, is a decimal
    /// digit (`Nd`) or a letter outside the CJK scripts (`Hani`, `Hira`, `Kana`, `Hang`, `Bopo`).
    fn non_cjk_letter_or_decimal_digit_beside(&self, span: Range<usize>) -> bool {
        let unicode = self.edition.unicode();
        let cjk = matchers::context::cjk_scripts(self.edition);
        let neighbor = |scalar: char| {
            let is_cjk_letter = unicode
                .letter_scripts(scalar)
                .is_some_and(|scripts| !scripts.is_empty() && scripts.is_subset_of(cjk));
            (unicode.major_category(scalar) == MajorCategory::Letter && !is_cjk_letter)
                || unicode
                    .general_category(scalar)
                    .is_some_and(|category| category.code() == "Nd")
        };
        let before = self
            .text
            .get(..span.start)
            .and_then(|head| head.chars().rev().find(|&c| !unicode.is_mark(c)));
        let after = self
            .text
            .get(span.end..)
            .and_then(|tail| tail.chars().find(|&c| !unicode.is_mark(c)));
        before.is_some_and(neighbor) || after.is_some_and(neighbor)
    }

    /// Whether the non-joiner that starts at `at`, which `paste-debris@1` matched, follows a
    /// virama, past the earlier non-joiners of its run: one that ends a word, which keyboards for
    /// the Indic scripts delete before a space or punctuation and which changes nothing there.
    fn non_joiner_after_virama(&self, at: usize) -> bool {
        self.text.get(..at).is_some_and(|head| {
            head.chars()
                .rev()
                .find(|&c| c != '\u{200C}')
                .is_some_and(|c| matchers::context::is_virama(self.edition, c))
        })
    }

    /// Whether the nearest letters on each side of a non-joiner, looked for past at most four
    /// marks, format characters, spaces and punctuation, are all Arabic-script letters, and at
    /// least one is found: a non-joiner a Persian keyboard leaves beside a space or punctuation.
    fn non_joiner_in_arabic(&self, span: Range<usize>) -> bool {
        let unicode = self.edition.unicode();
        let passed = |scalar: char| {
            let classes = self.edition.classes(scalar);
            unicode.is_mark(scalar)
                || classes.contains(Class::Format)
                || classes.contains(Class::WhiteSpace)
                || unicode.major_category(scalar) == MajorCategory::Punctuation
        };
        let nearest_letter = |chars: &mut dyn Iterator<Item = char>| {
            for scalar in chars.take(NON_JOINER_REACH + 1) {
                if unicode.major_category(scalar) == MajorCategory::Letter {
                    return Some(scalar);
                }
                if !passed(scalar) {
                    return None;
                }
            }
            None
        };
        let head = self.text.get(..span.start).unwrap_or("");
        let tail = self.text.get(span.end..).unwrap_or("");
        let letters = [
            nearest_letter(&mut head.chars().rev()),
            nearest_letter(&mut tail.chars()),
        ];
        let arabic = |scalar: char| {
            unicode
                .script_extensions(scalar)
                .is_some_and(|scripts| scripts.iter().any(|script| script.code() == "Arab"))
        };
        letters.iter().flatten().next().is_some()
            && letters.iter().flatten().all(|&scalar| arabic(scalar))
    }

    /// The detail of each location shown.
    fn describe(&self, shown: &[Loc], map: &IngressMap) -> Result<Vec<ReviewLocation>, Exhaustion> {
        let positions = line_columns(self.text, shown)?;
        let mut locations = Vec::new();
        locations
            .try_reserve_exact(shown.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        for loc in shown {
            let (line, column) = positions
                .iter()
                .find(|(start, _)| *start == loc.start)
                .map_or((1, 1), |&(_, position)| position);
            let range = usize_range(loc.start, loc.end)?;
            let extent = self.text.get(range.clone()).ok_or(Exhaustion::Internal)?;
            let reasons = Reasons(loc.secondary | loc.reason.bit());
            let tags = reasons
                .contains(Reason::TagPayload)
                .then(|| tag_text(extent))
                .transpose()?;
            // Selectors that read as no byte, such as Mongolian free variation selectors, give
            // no reading at all rather than an empty one.
            let bytes = (loc.reason == Reason::VariationSelectors)
                .then(|| possible_bytes(extent))
                .transpose()?
                .filter(|bytes| bytes.length > 0);
            let word = (loc.reason == Reason::MixedScriptWord)
                .then(|| {
                    let start = range.start;
                    word_letters(self.edition, extent, |letter| {
                        locate(map, start + letter.start..start + letter.end)
                    })
                })
                .transpose()?;
            let scalars = kept_scalars(extent)?;
            let code_page_readings = (loc.reason == Reason::C1Control)
                .then(|| {
                    scalars
                        .items()
                        .first()
                        .copied()
                        .and_then(crate::c1::readings)
                })
                .flatten();
            locations.push(ReviewLocation {
                reason: loc.reason,
                secondary: Reasons(loc.secondary),
                rules: Rules(loc.rules),
                location: locate(map, range)?,
                line,
                column,
                scalars,
                tags,
                bytes,
                word,
                code_page_readings,
            });
        }
        Ok(locations)
    }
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
        RuleId::MIXED_SCRIPT_WORDS_V1,
        RuleId::REPEATED_SPACES_V1,
        RuleId::OUTER_WHITESPACE_V1,
        RuleId::LINE_END_WHITESPACE_V1,
        RuleId::BLANK_V1,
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

fn finding(span: Range<usize>, source: u8, reason: Reason) -> Result<Finding, Exhaustion> {
    Ok(Finding {
        start: u32::try_from(span.start).map_err(|_| Exhaustion::Internal)?,
        end: u32::try_from(span.end).map_err(|_| Exhaustion::Internal)?,
        source,
        reason,
        attached: false,
    })
}

fn usize_range(start: u32, end: u32) -> Result<Range<usize>, Exhaustion> {
    Ok(usize::try_from(start).map_err(|_| Exhaustion::Internal)?
        ..usize::try_from(end).map_err(|_| Exhaustion::Internal)?)
}

/// Group the narrow findings into locations, attach each wide finding that overlaps a location
/// of the same or a higher class to it, and record each location.
fn group_narrow(
    narrow: &[Finding],
    wide: &mut [Finding],
    tally: &mut Tally,
) -> Result<(), Exhaustion> {
    // Wide findings that may still overlap a later location; few, since each wide rule's matches
    // are disjoint.
    let mut active: Vec<usize> = Vec::new();
    let mut next_wide = 0usize;
    let mut close = |group: &Group, tally: &mut Tally| -> Result<(), Exhaustion> {
        let mut loc = group.finish();
        while let Some(finding) = wide.get(next_wide) {
            if finding.start >= loc.end {
                break;
            }
            active
                .try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            active.push(next_wide);
            next_wide += 1;
        }
        active.retain(|&index| wide.get(index).is_some_and(|f| f.end > loc.start));
        for &index in &active {
            let finding = wide.get_mut(index).ok_or(Exhaustion::Internal)?;
            // A match on exactly a quiet non-joiner is quiet too, such as `detached-marks@1` on
            // one after a comma, as the extension decided.
            let quiet_non_joiner = loc.reason == Reason::BoundaryNonJoiner
                && (finding.start, finding.end) == (loc.start, loc.end);
            if finding.overlaps(loc.start, loc.end)
                && (finding.reason.class() >= loc.reason.class() || quiet_non_joiner)
            {
                finding.attached = true;
                loc.secondary |= finding.reason.bit();
                loc.rules |= finding.source_bit();
            }
        }
        loc.secondary &= !loc.reason.bit();
        tally.record(loc)
    };
    let mut group: Option<Group> = None;
    for finding in narrow {
        if let Some(current) = group.as_mut()
            && current.takes(finding)
        {
            current.add(finding);
        } else if let Some(done) = group.replace(Group::new(finding)) {
            close(&done, tally)?;
        }
    }
    if let Some(done) = group {
        close(&done, tally)?;
    }
    Ok(())
}

/// Record the wide findings no location took, overlapping ones together.
fn group_wide(wide: &[Finding], tally: &mut Tally) -> Result<(), Exhaustion> {
    let mut group: Option<Group> = None;
    for finding in wide.iter().filter(|finding| !finding.attached) {
        if let Some(current) = group.as_mut()
            && current.takes(finding)
        {
            current.add(finding);
        } else if let Some(done) = group.replace(Group::new(finding)) {
            tally.record(done.finish())?;
        }
    }
    if let Some(done) = group {
        tally.record(done.finish())?;
    }
    Ok(())
}

/// The original location of a decoded range.
fn locate(map: &IngressMap, range: Range<usize>) -> Result<Span, Exhaustion> {
    let (Ok(start), Ok(end)) = (u64::try_from(range.start), u64::try_from(range.end)) else {
        return Err(Exhaustion::Internal);
    };
    map.map_decoded_range_backward(start, end)
        .map(|(span, _)| span)
        .ok_or(Exhaustion::Internal)
}

/// A 1-based line and column.
type LineColumn = (u64, u64);

/// The 1-based line and column, in scalars, of the start of each location, in one pass.
fn line_columns(text: &str, shown: &[Loc]) -> Result<Vec<(u32, LineColumn)>, Exhaustion> {
    if shown.is_empty() {
        return Ok(Vec::new());
    }
    let mut starts: Vec<(u32, LineColumn)> = Vec::new();
    starts
        .try_reserve_exact(shown.len())
        .map_err(|_| Exhaustion::AllocationFailed)?;
    starts.extend(shown.iter().map(|loc| (loc.start, (1, 1))));
    starts.sort_unstable_by_key(|&(start, _)| start);
    let mut line = 1u64;
    let mut column = 1u64;
    let mut pending = starts.iter_mut().peekable();
    for (at, scalar) in text.char_indices() {
        let at = u32::try_from(at).map_err(|_| Exhaustion::Internal)?;
        while let Some(entry) = pending.next_if(|entry| entry.0 <= at) {
            entry.1 = (line, column);
        }
        if pending.peek().is_none() {
            break;
        }
        if scalar == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    for entry in pending {
        entry.1 = (line, column);
    }
    Ok(starts)
}

fn kept_scalars(extent: &str) -> Result<Detail<char>, Exhaustion> {
    let mut kept = Vec::new();
    kept.try_reserve_exact(SCALARS_KEPT)
        .map_err(|_| Exhaustion::AllocationFailed)?;
    kept.extend(extent.chars().take(SCALARS_KEPT));
    let total = u64::try_from(extent.chars().count()).map_err(|_| Exhaustion::Internal)?;
    Ok(Detail::new(kept, total))
}

/// The ASCII the tag payload characters of `extent` spell.
fn tag_text(extent: &str) -> Result<TagText, Exhaustion> {
    let mut text = String::new();
    let mut length = 0u64;
    for scalar in extent.chars() {
        let Some(ascii) = u32::from(scalar)
            .checked_sub(0xE0000)
            .and_then(|code| u8::try_from(code).ok())
            .filter(|code| (0x20..=0x7E).contains(code))
        else {
            continue;
        };
        length += 1;
        if text.len() < TAG_TEXT_KEPT {
            text.try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            text.push(char::from(ascii));
        }
    }
    Ok(TagText { text, length })
}

/// The selectors of `extent` read as bytes.
fn possible_bytes(extent: &str) -> Result<PossibleBytes, Exhaustion> {
    let mut bytes = Vec::new();
    let mut length = 0u64;
    for scalar in extent.chars() {
        let code = u32::from(scalar);
        let byte = match code {
            0xFE00..=0xFE0F => code - 0xFE00,
            0xE0100..=0xE01EF => code - 0xE0100 + 16,
            _ => continue,
        };
        length += 1;
        if bytes.len() < BYTES_KEPT {
            bytes
                .try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            bytes.push(u8::try_from(byte).map_err(|_| Exhaustion::Internal)?);
        }
    }
    let whole = u64::try_from(bytes.len()).is_ok_and(|kept| kept == length);
    // Text only where it reads as text: whole, valid UTF-8, no controls but TAB, LF and CR.
    let text = whole
        .then(|| std::str::from_utf8(&bytes).ok())
        .flatten()
        .filter(|text| {
            !text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        })
        .map(str::to_owned);
    Ok(PossibleBytes {
        bytes,
        length,
        text,
    })
}

/// Whether `scripts` is only Common, Inherited or Unknown.
fn no_script_of_its_own(scripts: ScriptExtensions) -> bool {
    let mut values = scripts.iter();
    matches!(
        (values.next(), values.next()),
        (Some(only), None) if only.is_common() || only.is_inherited() || only.is_unknown()
    )
}
