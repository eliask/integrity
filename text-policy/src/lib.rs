//! Preserve source bytes, inspect Unicode text and apply publication rules.
#![forbid(unsafe_code)]

use std::fmt;
use std::ops::Range;

mod canonical;
mod checks;
mod emoji;
mod evaluation;
mod execution;
mod generated_properties;
mod ids;
mod ingress;
mod ledger;
mod location;
mod policy;
mod profile;
mod scan;

pub use canonical::{
    CANONICAL_POLICY_DIGEST_DOMAIN, EDITION_MANIFEST_DIGEST_DOMAIN, JcsInt, JcsObject, JcsValue,
    MAX_POLICY_INT, ParseLimits, PolicyDocumentError, PolicySpec, Sha256, canonical_policy_digest,
    canonical_policy_digest_hex, cmp_utf16, edition_manifest_digest, edition_manifest_digest_hex,
    hex_digest, sha256, sha256_hex, write_jcs_string,
};
pub use evaluation::*;
pub use execution::*;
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
pub use profile::*;

use bounded_unicode::{Edition, Meter, ScalarClasses, grapheme, normalization};
#[cfg(feature = "scalar-names")]
use generated_properties::SCALAR_NAMES;

#[cfg(feature = "edition-u18")]
pub use bounded_unicode::{CLDR_VERSION, EMOJI_VERSION, UNICODE_VERSION};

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
            unicode_version: Edition::latest().map_or("", |edition| edition.unicode_version()),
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
        out.write_str("unknown rule, unit, pack or profile ID")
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
    PasteDebris => "paste-debris@1",
    SpaceVariants => "space-variants@1",
    HyphenVariants => "hyphen-variants@1",
    LineEndWhitespace => "line-end-whitespace@1",
    OuterWhitespace => "outer-whitespace@1",
    RepeatedSpaces => "repeated-spaces@1",
    Repertoire => "repertoire@1",
    MixedScriptWords => "mixed-script-words@1",
});

impl Rule {
    pub const fn repairable(self) -> bool {
        matches!(
            self,
            Self::Cr
                | Self::Emoji
                | Self::NonNfc
                | Self::PasteDebris
                | Self::SpaceVariants
                | Self::HyphenVariants
                | Self::LineEndWhitespace
                | Self::OuterWhitespace
        )
    }
}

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
    HardBreak { scalar: char },
    LineEndWhitespace,
    OuterWhitespace,
    RepeatedSpaces,
    OutsideRepertoire { scalar: char },
    InvalidMarkSequence,
    IdeographicSpaceContext,
    MixedScriptWord,
    XInvalidCharacter { scalar: char },
}

impl Kind {
    /// The scalar for a single-character finding.
    pub fn scalar(self) -> Option<char> {
        match self {
            Self::Scalar { scalar, .. }
            | Self::StyledCompatibility { scalar, .. }
            | Self::HardBreak { scalar }
            | Self::OutsideRepertoire { scalar }
            | Self::XInvalidCharacter { scalar } => Some(scalar),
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
            Self::IdeographicSpaceContext => "ideographic space without CJK context",
            Self::MixedScriptWord => "word with incompatible scripts",
            Self::XInvalidCharacter { .. } => "invalid X post character",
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

/// The original text a finding or repair is relative to.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum SourceText {
    #[default]
    Input,
    MastodonWarning,
    /// Zero-based index in the submitted tag list.
    YouTubeTag(usize),
}

impl fmt::Display for SourceText {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input => out.write_str("source"),
            Self::MastodonWarning => out.write_str("content warning"),
            Self::YouTubeTag(index) => write!(out, "YouTube tag {}", index.saturating_add(1)),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Finding {
    pub text: SourceText,
    /// Half-open byte range in `text`.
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
pub struct InspectReport<'a> {
    pub input: &'a [u8],
    pub scan: Scan,
    pub unicode_version: &'static str,
    malformed_source: Option<Range<usize>>,
    work_remaining: usize,
}

impl InspectReport<'_> {
    /// Byte range of the first malformed UTF-8 sequence, independent of the findings cap.
    pub fn malformed_source(&self) -> Option<&Range<usize>> {
        self.malformed_source.as_ref()
    }

    /// Work units left after inspection, available for processing the report.
    pub fn work_remaining(&self) -> usize {
        self.work_remaining
    }
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    Exhausted(Resource),
    ContextMismatch {
        required: &'static str,
    },
    InvalidTagRanges,
    InvalidMastodonWarning,
    Internal,
    #[doc(hidden)]
    Decided,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exhausted(limit) => write!(out, "incomplete ({limit} budget exhausted)"),
            Self::ContextMismatch { required } => {
                write!(out, "this context requires the {required} preset")
            }
            Self::InvalidTagRanges => {
                out.write_str("tag ranges must partition the draft at UTF-8 boundaries")
            }
            Self::InvalidMastodonWarning => {
                out.write_str("the Mastodon content warning requires UTF-8 text")
            }
            Self::Internal => out.write_str("internal text processing failure"),
            Self::Decided => out.write_str("evaluation decided"),
        }
    }
}

impl std::error::Error for Error {}

/// Inspect input without changing its bytes or applying a destination rule.
pub fn inspect(input: &[u8], budget: Budget) -> Result<InspectReport<'_>, Error> {
    let edition = Edition::latest().ok_or(Error::Internal)?;
    let mut work = Work::new(budget.work());
    let mut findings = scan::Findings::new(budget.findings(), false);
    let mut meter = profile::Meter::for_edition(edition);
    let input_limit = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    let (mut scan, _) = scan::source(
        input,
        input_limit,
        &mut work,
        &mut findings,
        &mut meter,
        None,
    )?;
    findings.finish(&mut scan);
    Ok(InspectReport {
        input,
        scan,
        unicode_version: edition.unicode_version(),
        malformed_source: work.refusal_source,
        work_remaining: usize::try_from(work.remaining).unwrap_or(usize::MAX),
    })
}

/// Measure valid text without collecting findings.
pub fn measure(input: &str, budget: Budget) -> Result<Counts, Error> {
    let edition = Edition::latest().ok_or(Error::Internal)?;
    let input_limit = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    require(input.len(), input_limit, Resource::InputBytes)?;
    let mut meter = profile::Meter::for_edition(edition);
    meter.run(input, &mut Work::new(budget.work()))?;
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

pub(crate) struct Work<'w> {
    pub(crate) remaining: u64,
    pub(crate) decision: Option<Verdict>,
    pub(crate) refusal_source: Option<Range<usize>>,
    refusal_source_is_raw: bool,
    pub(crate) repair_conflict_sources: Vec<Range<usize>>,
    pub(crate) repair_conflict_sources_cap: usize,
    pub(crate) repairs_cap: usize,
    pub(crate) exceeded: Option<(Length, usize)>,
    pub(crate) deciding_stage: Option<profile::DecidingStage>,
    pub(crate) deciding_pass_index: Option<usize>,
    pub(crate) deciding_pass_span: Option<Range<usize>>,
    pub(crate) partial_limit_actual: Option<usize>,
    pub(crate) cancel: Option<&'w dyn CancelSignal>,
    pub(crate) mandatory_storage: Option<&'w mut StorageAccount>,
    pub(crate) exhaustion_override: Option<Exhaustion>,
    pub(crate) stop_on_deciding: bool,
    #[cfg(debug_assertions)]
    initial: u64,
    #[cfg(debug_assertions)]
    decided_at: Option<u64>,
    #[cfg(debug_assertions)]
    // Source bytes and entries pulled from input or intermediate iterators.
    reads: u64,
    #[cfg(debug_assertions)]
    // Largest materialized UTF-8 repair buffer, measured in used bytes.
    peak_scratch_bytes: usize,
}

impl Work<'static> {
    pub(crate) fn new(work: u64) -> Self {
        Self::with_execution(work, None, None)
    }
}

impl<'w> Work<'w> {
    pub(crate) fn with_execution(
        work: u64,
        cancel: Option<&'w dyn CancelSignal>,
        mandatory_storage: Option<&'w mut StorageAccount>,
    ) -> Self {
        Self {
            remaining: work,
            decision: None,
            refusal_source: None,
            refusal_source_is_raw: false,
            repair_conflict_sources: Vec::new(),
            repair_conflict_sources_cap: 0,
            repairs_cap: 0,
            exceeded: None,
            deciding_stage: None,
            deciding_pass_index: None,
            deciding_pass_span: None,
            partial_limit_actual: None,
            cancel,
            mandatory_storage,
            exhaustion_override: None,
            stop_on_deciding: false,
            #[cfg(debug_assertions)]
            initial: work,
            #[cfg(debug_assertions)]
            decided_at: None,
            #[cfg(debug_assertions)]
            reads: 0,
            #[cfg(debug_assertions)]
            peak_scratch_bytes: 0,
        }
    }

    fn decide(&mut self, verdict: Verdict) -> bool {
        if self.decision.is_some() {
            return false;
        }
        self.decision = Some(verdict);
        #[cfg(debug_assertions)]
        {
            self.decided_at = Some(self.initial - self.remaining);
        }
        true
    }

    fn refuse(&mut self, refusal: Refusal) -> bool {
        self.decide(Verdict::Refuse(refusal))
    }

    fn exceed(&mut self, length: Length, max: usize) {
        if self.refuse(Refusal::Limits) {
            self.exceeded = Some((length, max));
        }
    }

    fn read(&mut self, units: usize) -> Result<(), Error> {
        self.charge(units)?;
        self.record_reads(units);
        Ok(())
    }

    fn record_reads(&mut self, _units: usize) {
        #[cfg(debug_assertions)]
        {
            self.reads = self.reads.saturating_add(_units as u64);
            debug_assert!(self.reads <= Self::read_bound(self.initial - self.remaining));
        }
    }

    fn record_scratch_bytes(&mut self, _bytes: usize) {
        #[cfg(debug_assertions)]
        {
            self.peak_scratch_bytes = self.peak_scratch_bytes.max(_bytes);
        }
    }

    #[cfg(debug_assertions)]
    fn read_bound(charged: u64) -> u64 {
        // A step can inspect two UTF-8 scalars. Allow fixed-size probes at a cutoff.
        charged.saturating_mul(8).saturating_add(8)
    }

    pub(crate) fn check_cancelled(&mut self) -> Result<(), Error> {
        if let Some(cancel) = self.cancel
            && cancel.is_cancelled()
        {
            self.exhaustion_override = Some(Exhaustion::Cancelled);
            return Err(Error::Exhausted(Resource::Work));
        }
        Ok(())
    }

    fn charge(&mut self, steps: usize) -> Result<(), Error> {
        self.charge_u64(u64::try_from(steps).unwrap_or(u64::MAX))
    }

    fn charge_u64(&mut self, steps: u64) -> Result<(), Error> {
        self.check_cancelled()?;
        self.remaining = self
            .remaining
            .checked_sub(steps)
            .ok_or(Error::Exhausted(Resource::Work))?;
        Ok(())
    }

    pub(crate) fn map_storage_fail(&mut self, fail: StorageFail) -> Error {
        match fail {
            StorageFail::WorkingStorage => {
                self.exhaustion_override = Some(Exhaustion::WorkingStorage);
                Error::Exhausted(Resource::Work)
            }
            StorageFail::AllocationFailed => {
                self.exhaustion_override = Some(Exhaustion::AllocationFailed);
                Error::Internal
            }
        }
    }

    pub(crate) fn push_tracked<T>(
        &mut self,
        vec: &mut Vec<T>,
        requested_cap: &mut usize,
        value: T,
    ) -> Result<(), Error> {
        let needed = vec.len().checked_add(1).ok_or_else(|| {
            self.exhaustion_override = Some(Exhaustion::WorkingStorage);
            Error::Exhausted(Resource::Work)
        })?;
        if needed > *requested_cap {
            let res = grow_tracked_vec(
                vec,
                requested_cap,
                needed,
                true,
                self.mandatory_storage.as_deref_mut(),
            );
            if let Err(sf) = res {
                return Err(self.map_storage_fail(sf));
            }
        }
        vec.push(value);
        Ok(())
    }

    pub(crate) fn reserve_tracked_vec<T>(
        &mut self,
        vec: &mut Vec<T>,
        requested_cap: &mut usize,
        additional: usize,
        doubling: bool,
    ) -> Result<(), Error> {
        let needed = vec.len().checked_add(additional).ok_or_else(|| {
            self.exhaustion_override = Some(Exhaustion::WorkingStorage);
            Error::Exhausted(Resource::Work)
        })?;
        if needed > *requested_cap {
            let res = grow_tracked_vec(
                vec,
                requested_cap,
                needed,
                doubling,
                self.mandatory_storage.as_deref_mut(),
            );
            if let Err(sf) = res {
                return Err(self.map_storage_fail(sf));
            }
        }
        Ok(())
    }

    pub(crate) fn push_repair_conflict_source(
        &mut self,
        source: Range<usize>,
    ) -> Result<(), Error> {
        let needed = self
            .repair_conflict_sources
            .len()
            .checked_add(1)
            .ok_or_else(|| {
                self.exhaustion_override = Some(Exhaustion::WorkingStorage);
                Error::Exhausted(Resource::Work)
            })?;
        if needed > self.repair_conflict_sources_cap
            && let Err(sf) = grow_tracked_vec(
                &mut self.repair_conflict_sources,
                &mut self.repair_conflict_sources_cap,
                needed,
                true,
                self.mandatory_storage.as_deref_mut(),
            )
        {
            return Err(self.map_storage_fail(sf));
        }
        self.repair_conflict_sources.push(source);
        Ok(())
    }

    pub(crate) fn take_repair_conflict_sources(&mut self) -> Vec<Range<usize>> {
        let cap = std::mem::take(&mut self.repair_conflict_sources_cap);
        let bytes = u64::try_from(cap)
            .unwrap_or(u64::MAX)
            .saturating_mul(u64::try_from(size_of::<Range<usize>>()).unwrap_or(u64::MAX));
        if let Some(acc) = self.mandatory_storage.as_deref_mut() {
            acc.release(bytes);
        }
        std::mem::take(&mut self.repair_conflict_sources)
    }

    pub(crate) fn push_repair(
        &mut self,
        repairs: &mut Vec<Repair>,
        repair: Repair,
    ) -> Result<(), Error> {
        let needed = repairs.len().checked_add(1).ok_or_else(|| {
            self.exhaustion_override = Some(Exhaustion::WorkingStorage);
            Error::Exhausted(Resource::Work)
        })?;
        if needed > self.repairs_cap
            && let Err(sf) = grow_tracked_vec(
                repairs,
                &mut self.repairs_cap,
                needed,
                true,
                self.mandatory_storage.as_deref_mut(),
            )
        {
            return Err(self.map_storage_fail(sf));
        }
        repairs.push(repair);
        Ok(())
    }

    pub(crate) fn release_tracked_vec<T>(&mut self, vec: &mut Vec<T>, requested_cap: &mut usize) {
        let cap = std::mem::take(requested_cap);
        *vec = Vec::new();
        let bytes = u64::try_from(cap)
            .unwrap_or(u64::MAX)
            .saturating_mul(u64::try_from(size_of::<T>()).unwrap_or(u64::MAX));
        if let Some(acc) = self.mandatory_storage.as_deref_mut() {
            acc.release(bytes);
        }
    }

    pub(crate) fn push_str_tracked(
        &mut self,
        buf: &mut String,
        requested_cap: &mut usize,
        text: &str,
    ) -> Result<(), Error> {
        if text.is_empty() {
            return Ok(());
        }
        let needed = buf.len().checked_add(text.len()).ok_or_else(|| {
            self.exhaustion_override = Some(Exhaustion::WorkingStorage);
            Error::Exhausted(Resource::Work)
        })?;
        if needed > *requested_cap {
            let res = grow_tracked_string(
                buf,
                requested_cap,
                needed,
                true,
                self.mandatory_storage.as_deref_mut(),
            );
            if let Err(sf) = res {
                return Err(self.map_storage_fail(sf));
            }
        }
        buf.push_str(text);
        Ok(())
    }

    pub(crate) fn reserve_str_tracked(
        &mut self,
        buf: &mut String,
        requested_cap: &mut usize,
        additional: usize,
    ) -> Result<(), Error> {
        if additional == 0 {
            return Ok(());
        }
        let needed = buf.len().checked_add(additional).ok_or_else(|| {
            self.exhaustion_override = Some(Exhaustion::WorkingStorage);
            Error::Exhausted(Resource::Work)
        })?;
        if needed > *requested_cap {
            let res = grow_tracked_string(
                buf,
                requested_cap,
                needed,
                true,
                self.mandatory_storage.as_deref_mut(),
            );
            if let Err(sf) = res {
                return Err(self.map_storage_fail(sf));
            }
        }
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
        let next = chars.next();
        self.record_reads(next.map_or(0, |(_, scalar)| scalar.len_utf8()));
        Ok(next)
    }

    fn next_entry<'a, T>(
        &mut self,
        entries: &mut std::slice::Iter<'a, T>,
    ) -> Result<Option<&'a T>, Error> {
        if entries.as_slice().is_empty() {
            return Ok(None);
        }
        self.charge(1)?;
        let next = entries.next();
        self.record_reads(usize::from(next.is_some()));
        Ok(next)
    }
}

impl Meter for Work<'_> {
    type Error = Error;

    fn charge(&mut self, units: u64) -> Result<(), Error> {
        self.charge_u64(units)
    }
}

pub(crate) struct WorkSplitMeter<'a> {
    remaining: &'a mut u64,
    cancel: Option<&'a dyn CancelSignal>,
    exhaustion_override: &'a mut Option<Exhaustion>,
}

impl Meter for WorkSplitMeter<'_> {
    type Error = Error;

    fn charge(&mut self, units: u64) -> Result<(), Error> {
        if let Some(cancel) = self.cancel
            && cancel.is_cancelled()
        {
            *self.exhaustion_override = Some(Exhaustion::Cancelled);
            return Err(Error::Exhausted(Resource::Work));
        }
        *self.remaining = self
            .remaining
            .checked_sub(units)
            .ok_or(Error::Exhausted(Resource::Work))?;
        Ok(())
    }
}

impl<'w> Work<'w> {
    pub(crate) fn split_meter_and_storage(
        &mut self,
    ) -> (WorkSplitMeter<'_>, Option<&mut StorageAccount>) {
        (
            WorkSplitMeter {
                remaining: &mut self.remaining,
                cancel: self.cancel,
                exhaustion_override: &mut self.exhaustion_override,
            },
            self.mandatory_storage.as_deref_mut(),
        )
    }
}

impl From<normalization::NormalizationError> for Error {
    fn from(_: normalization::NormalizationError) -> Self {
        Self::Internal
    }
}

impl From<grapheme::InvalidCluster> for Error {
    fn from(_: grapheme::InvalidCluster) -> Self {
        Self::Internal
    }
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

#[cfg(test)]
#[test]
fn exhausted_work_leaves_the_next_scalar_unread() {
    let mut chars = "\ré".char_indices();
    let mut work = Work::new(1);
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

pub(crate) fn require(actual: usize, limit: usize, kind: Resource) -> Result<(), Error> {
    if actual > limit {
        Err(Error::Exhausted(kind))
    } else {
        Ok(())
    }
}

pub(crate) fn push<T>(values: &mut Vec<T>, value: T) -> Result<(), Error> {
    values.try_reserve(1).map_err(|_| Error::Internal)?;
    values.push(value);
    Ok(())
}

fn append_tracked(
    output: &mut String,
    requested_cap: &mut usize,
    text: &str,
    work: &mut Work<'_>,
    limit: usize,
) -> Result<(), Error> {
    require(
        output.len().saturating_add(text.len()),
        limit,
        Resource::OutputBytes,
    )?;
    work.read(text.len())?;
    work.push_str_tracked(output, requested_cap, text)?;
    work.record_scratch_bytes(output.len());
    Ok(())
}
