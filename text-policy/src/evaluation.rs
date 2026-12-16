//! Infallible `core@1` evaluation, refusal, measurement, and report types.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;

use crate::Edition;
use bounded_unicode::grapheme;

use crate::accounting::{Accounting, MatchControl, require_output_bytes};
use crate::execution::{StorageAccount, TrackedString, TrackedVec, merge_spans_to_attribution};
use crate::ingress::{TrackedIngressDecode, decode_ingress_tracked};
use crate::ledger::replay_entries_tracked;
use crate::location::{EditMap, EditPass, SourceList};
use crate::profile::{RepairConflictCause, rewrite};
use crate::{
    Attribution, BomMode, Classes, Counts, EncodingFailure, FindingKind, IngressConfig, Input,
    Offset, OffsetUnit, OperationError, Options, Policy, PolicyMatcher, RepairLedger, RepairRecord,
    RuleId, SourceEncoding, SourceId, SourceInfo, SourceStage, Span, Unit, scan,
};

const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
const DECODED_SOURCE: SourceId = SourceId::new(2);
const OUTPUT_SOURCE: SourceId = SourceId::new(3);
const REFUSED_CANDIDATE_SOURCE: SourceId = SourceId::new(4);

/// Complete result of a [`Policy::evaluate_with_options`] call.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evaluation<'a> {
    outcome: Outcome<'a>,
    report: Report,
    edition: Edition,
    _borrow: PhantomData<&'a ()>,
}

impl<'a> Evaluation<'a> {
    /// Borrow the admission outcome.
    pub const fn outcome(&self) -> &Outcome<'a> {
        &self.outcome
    }

    /// Consume this evaluation and return its admission outcome.
    pub fn into_outcome(self) -> Outcome<'a> {
        self.outcome
    }

    /// Borrow the accepted value if admission succeeded.
    pub const fn accepted(&self) -> Option<&Accepted<'a>> {
        match &self.outcome {
            Outcome::Pass(accepted) => Some(accepted),
            Outcome::Refuse(_) => None,
        }
    }

    /// Borrow the structured diagnostic and provenance report.
    pub const fn report(&self) -> &Report {
        &self.report
    }

    /// The edition of the policy under which this evaluation ran.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// Coalesced repair ledger (empty unless repairs occurred on a passing evaluation).
    pub fn ledger(&self) -> &RepairLedger {
        static EMPTY_LEDGER: RepairLedger = RepairLedger::new(Vec::new());
        match &self.outcome {
            Outcome::Pass(accepted) => accepted.ledger(),
            Outcome::Refuse(_) => &EMPTY_LEDGER,
        }
    }

    /// Copy any borrowed input into owned storage, failing rather than aborting when an
    /// allocation fails.
    pub fn try_into_owned(self) -> Result<Evaluation<'static>, OperationError> {
        let outcome = match self.outcome {
            Outcome::Pass(accepted) => Outcome::Pass(accepted.try_into_owned()?),
            Outcome::Refuse(refused) => Outcome::Refuse(refused.try_into_owned()?),
        };
        Ok(Evaluation {
            outcome,
            report: self.report,
            edition: self.edition,
            _borrow: PhantomData,
        })
    }
}

/// Admission outcome: the policy accepts the text, possibly repaired, or refuses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Pass(Accepted<'a>),
    Refuse(Refused<'a>),
}

/// Text accepted by a policy evaluation, bound to the edition of its policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted<'a> {
    text: Cow<'a, str>,
    edition: Edition,
    ledger: RepairLedger,
    consumed_signature: Option<Span>,
}

impl<'a> Accepted<'a> {
    /// Borrow the accepted UTF-8 text.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Consume this accepted value and return its UTF-8 text.
    pub fn into_cow(self) -> Cow<'a, str> {
        self.text
    }

    /// The edition of the policy that accepted this text.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// Complete coalesced repair ledger proving all authorized edits from decoded input to output.
    pub const fn ledger(&self) -> &RepairLedger {
        &self.ledger
    }

    /// Original-coordinate span of a consumed leading byte-order mark, if any.
    pub const fn consumed_signature(&self) -> Option<Span> {
        self.consumed_signature
    }

    fn try_into_owned(self) -> Result<Accepted<'static>, OperationError> {
        Ok(Accepted {
            text: try_cow_into_owned(self.text)?,
            edition: self.edition,
            ledger: self.ledger,
            consumed_signature: self.consumed_signature,
        })
    }
}

/// Admission refusal with its deciding refusal tuple, attribution, and optional candidate text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused<'a> {
    reason: RefusalReason,
    deciding_refusal: DecidingRefusal,
    attribution: Attribution,
    diagnostic_candidate: Option<Cow<'a, str>>,
    consumed_signature: Option<Span>,
}

impl<'a> Refused<'a> {
    /// Structured refusal reason and evidence.
    pub const fn reason(&self) -> &RefusalReason {
        &self.reason
    }

    /// Normative `core@1` deciding refusal tuple `(class, target, source)`.
    pub const fn deciding_refusal(&self) -> &DecidingRefusal {
        &self.deciding_refusal
    }

    /// Backward attribution of the deciding refusal to the original source.
    pub const fn attribution(&self) -> &Attribution {
        &self.attribution
    }

    /// Optional candidate text examined prior to refusal, when enabled in [`ReportOptions`].
    pub fn diagnostic_candidate(&self) -> Option<&str> {
        self.diagnostic_candidate.as_deref()
    }

    /// Original-coordinate span of a consumed leading byte-order mark, if any.
    pub const fn consumed_signature(&self) -> Option<Span> {
        self.consumed_signature
    }

    fn try_into_owned(self) -> Result<Refused<'static>, OperationError> {
        let diagnostic_candidate = match self.diagnostic_candidate {
            Some(candidate) => Some(try_cow_into_owned(candidate)?),
            None => None,
        };
        Ok(Refused {
            reason: self.reason,
            deciding_refusal: self.deciding_refusal,
            attribution: self.attribution,
            diagnostic_candidate,
            consumed_signature: self.consumed_signature,
        })
    }
}

fn try_cow_into_owned(cow: Cow<'_, str>) -> Result<Cow<'static, str>, OperationError> {
    match cow {
        Cow::Owned(owned) => Ok(Cow::Owned(owned)),
        Cow::Borrowed(borrowed) => {
            let mut owned = String::new();
            owned
                .try_reserve_exact(borrowed.len())
                .map_err(|_| OperationError::AllocationFailed)?;
            owned.push_str(borrowed);
            Ok(Cow::Owned(owned))
        }
    }
}

/// Refusal class component of [`DecidingRefusal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RefusalClass {
    Rule,
    RepairConflict(RepairConflictCause),
    MaxLimitExceeded,
    MinLimitNotMet,
    InvalidEncoding,
}

/// Target component of [`DecidingRefusal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DecidingTarget {
    Rule(RuleId),
    Repertoire,
    MaxLimit { unit: Unit, bound: u64 },
    MinLimit { unit: Unit, bound: u64 },
    Absent,
}

/// Normative `core@1` deciding refusal tuple `(class, target, source)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DecidingRefusal {
    class: RefusalClass,
    target: DecidingTarget,
    source: SourceId,
}

impl DecidingRefusal {
    pub(crate) const fn new(class: RefusalClass, target: DecidingTarget, source: SourceId) -> Self {
        Self {
            class,
            target,
            source,
        }
    }

    /// Refusal class in the deciding tuple.
    pub const fn class(&self) -> RefusalClass {
        self.class
    }

    /// Matcher, limit, or absent target in the deciding tuple.
    pub const fn target(&self) -> &DecidingTarget {
        &self.target
    }

    /// Source identifier of the offending input in the deciding tuple.
    pub const fn source(&self) -> SourceId {
        self.source
    }
}

/// Fitting prefix status for an exceeded maximum limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FitBoundary {
    /// A non-empty prefix through `offset` UTF-8 bytes fits the maximum bound.
    FitsThrough(Offset),
    /// Even the smallest non-empty unit or zero bound leaves no fitting prefix.
    NoFit,
    /// No prefix boundary applies: the unit has no maximum, or its count is not known.
    Unavailable,
}

/// Details of an exceeded inclusive maximum limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MaxLimitViolation {
    unit: Unit,
    max: u64,
    over_by: u64,
    fit_boundary: FitBoundary,
}

impl MaxLimitViolation {
    /// Length unit of the violated maximum.
    pub const fn unit(&self) -> Unit {
        self.unit
    }

    /// Configured inclusive maximum bound.
    pub const fn max(&self) -> u64 {
        self.max
    }

    /// Amount by which the measured output exceeded `max` (at least `1` if decided early).
    pub const fn over_by(&self) -> u64 {
        self.over_by
    }

    /// Fitting prefix boundary status for this exceeded maximum.
    pub const fn fit_boundary(&self) -> FitBoundary {
        self.fit_boundary
    }
}

/// Details of an unmet inclusive minimum limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MinLimitViolation {
    unit: Unit,
    min: u64,
    actual: u64,
}

impl MinLimitViolation {
    /// Length unit of the violated minimum.
    pub const fn unit(&self) -> Unit {
        self.unit
    }

    /// Configured inclusive minimum bound.
    pub const fn min(&self) -> u64 {
        self.min
    }

    /// Measured output length in `unit`.
    pub const fn actual(&self) -> u64 {
        self.actual
    }
}

/// Structured reason and evidence for an admission refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefusalReason {
    Rule {
        matcher: PolicyMatcher,
        kind: FindingKind,
    },
    RepairConflict {
        rule: RuleId,
        cause: RepairConflictCause,
    },
    MaxLimitExceeded(MaxLimitViolation),
    MinLimitNotMet(MinLimitViolation),
    InvalidEncoding(EncodingFailure),
}

impl RefusalReason {
    /// The reason in words, naming characters with `edition`'s data: the policy's edition.
    pub const fn describe(&self, edition: Edition) -> impl fmt::Display + '_ {
        DescribedRefusal {
            reason: self,
            edition,
        }
    }
}

struct DescribedRefusal<'a> {
    reason: &'a RefusalReason,
    edition: Edition,
}

impl fmt::Display for DescribedRefusal<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.reason {
            RefusalReason::Rule { matcher, kind } => {
                let name = match matcher {
                    PolicyMatcher::Rule(id) => id.as_str(),
                    PolicyMatcher::Repertoire => "repertoire@1",
                };
                if let FindingKind::Scalar { scalar, .. } = kind
                    && !self.edition.has_scalar_names()
                {
                    return write!(out, "{name} matched U+{:04X}", u32::from(*scalar));
                }
                write!(out, "{name} matched {}", kind.label(self.edition))
            }
            RefusalReason::RepairConflict { rule, cause } => {
                let msg = match cause {
                    RepairConflictCause::StillMatches => "still matches after repair",
                    RepairConflictCause::SplitsGrapheme => "would split a grapheme cluster",
                    RepairConflictCause::ChangesGraphemeSegmentation => {
                        "would change grapheme boundaries outside the repaired span"
                    }
                };
                write!(out, "{rule} {msg}")
            }
            RefusalReason::MaxLimitExceeded(v) => {
                write!(
                    out,
                    "maximum {} limit {} exceeded by {}",
                    v.unit.id(),
                    v.max,
                    v.over_by
                )
            }
            RefusalReason::MinLimitNotMet(v) => {
                write!(
                    out,
                    "minimum {} limit {} not met (actual {})",
                    v.unit.id(),
                    v.min,
                    v.actual
                )
            }
            RefusalReason::InvalidEncoding(failure) => write!(out, "{failure}"),
        }
    }
}

/// Why an internal step stopped; [`Options::error`] turns it into the public
/// [`OperationError`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Exhaustion {
    InputBytes,
    OutputBytes,
    WorkingStorage,
    AllocationFailed,
    Internal,
}

/// Completeness status of an optional report section.
///
/// Only [`SectionState::Complete`] means the section lists everything it found. A section that
/// found more entries than [`ReportOptions`] lets it keep is [`SectionState::Truncated`], and its
/// report counts the rest (for example [`Report::omitted_findings`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SectionState {
    /// The section finished and lists every entry it found.
    Complete,
    /// The section finished but kept only the entries the report options allow; the report
    /// counts the entries it left out.
    Truncated,
    /// The section was not requested.
    Omitted,
}

impl SectionState {
    /// The state of a section that finished after leaving out `omitted` entries at its cap:
    /// complete only when it left none out.
    pub const fn finished(omitted: usize) -> Self {
        if omitted == 0 {
            Self::Complete
        } else {
            Self::Truncated
        }
    }

    /// Lowercase identifier for reports: `complete`, `truncated` or `omitted`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Truncated => "truncated",
            Self::Omitted => "omitted",
        }
    }
}

/// Per-unit configured limit bounds, measured output length, and fitting boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LimitReport {
    unit: Unit,
    min: Option<u64>,
    max: Option<u64>,
    actual: Option<u64>,
    fit_boundary: FitBoundary,
}

impl LimitReport {
    /// Counting unit for this limit entry.
    pub const fn unit(&self) -> Unit {
        self.unit
    }

    /// Configured inclusive minimum bound, if any.
    pub const fn min(&self) -> Option<u64> {
        self.min
    }

    /// Configured inclusive maximum bound, if any.
    pub const fn max(&self) -> Option<u64> {
        self.max
    }

    /// Measured output length in `unit`, if it was counted.
    pub const fn actual(&self) -> Option<u64> {
        self.actual
    }

    /// Fitting prefix boundary status for `max`.
    pub const fn fit_boundary(&self) -> FitBoundary {
        self.fit_boundary
    }
}

/// A policy rule or repertoire match recorded during evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyFinding {
    matcher: PolicyMatcher,
    kind: FindingKind,
    attribution: Attribution,
}

impl PolicyFinding {
    /// Policy matcher that produced this finding.
    pub const fn matcher(&self) -> PolicyMatcher {
        self.matcher
    }

    /// Classification of the matched character or sequence.
    pub const fn kind(&self) -> FindingKind {
        self.kind
    }

    /// Backward attribution to the original source.
    pub const fn attribution(&self) -> &Attribution {
        &self.attribution
    }
}

/// Neutral Unicode scalar observation independent of policy rule selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextObservation {
    kind: FindingKind,
    scalar: Option<char>,
    classes: Classes,
    attribution: Attribution,
}

impl TextObservation {
    /// Classification payload for this observation.
    pub const fn kind(&self) -> FindingKind {
        self.kind
    }

    /// Scalar value if this is a single-scalar observation.
    pub const fn scalar(&self) -> Option<char> {
        self.scalar
    }

    /// General category and binary property classes for this scalar.
    pub const fn classes(&self) -> Classes {
        self.classes
    }

    /// Backward attribution to the original source.
    pub const fn attribution(&self) -> &Attribution {
        &self.attribution
    }
}

/// Caller preferences for optional report sections.
///
/// Reporting options never alter the admission [`Outcome`], accepted text, or [`DecidingRefusal`].
/// The counts here bound retained detail; a section with more entries than its count keeps the
/// first ones, counts the rest and is [`SectionState::Truncated`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportOptions {
    counts: bool,
    findings: usize,
    observations: usize,
    exclude_plain_ascii_whitespace: bool,
    refused_candidate: bool,
    edit_map: bool,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl ReportOptions {
    /// Default report options (`counts: true`, `findings: 64`, `observations: 0`,
    /// `refused_candidate: false`, `edit_map: false`).
    pub const fn new() -> Self {
        Self {
            counts: true,
            findings: 64,
            observations: 0,
            exclude_plain_ascii_whitespace: false,
            refused_candidate: false,
            edit_map: false,
        }
    }

    /// Include input, candidate, and output length measurements when available.
    pub const fn counts(mut self, enabled: bool) -> Self {
        self.counts = enabled;
        self
    }

    /// Maximum number of optional [`PolicyFinding`] entries to retain (`0` omits findings).
    pub const fn findings(mut self, cap: usize) -> Self {
        self.findings = cap;
        self
    }

    /// Maximum number of neutral [`TextObservation`] entries to retain (`0` omits observations).
    pub const fn observations(mut self, cap: usize) -> Self {
        self.observations = cap;
        self
    }

    /// Exclude ordinary ASCII space (`U+0020`) and line feed (`U+000A`) from [`TextObservation`] reports.
    ///
    /// When enabled (`false` by default), all other Unicode classes defined by [`Classes`]—including
    /// non-ASCII spaces, invisible format controls, bidi controls, joiners, unassigned code points,
    /// and non-LF controls—remain emitted from the pinned edition tables.
    pub const fn exclude_plain_ascii_whitespace(mut self, exclude: bool) -> Self {
        self.exclude_plain_ascii_whitespace = exclude;
        self
    }

    /// Retain examined candidate text on [`Refused::diagnostic_candidate`] when available.
    pub const fn refused_candidate(mut self, enabled: bool) -> Self {
        self.refused_candidate = enabled;
        self
    }

    /// Request the edit-map section, whose completeness [`Report::edit_map_state`] reports.
    pub const fn edit_map(mut self, enabled: bool) -> Self {
        self.edit_map = enabled;
        self
    }
}

const EMPTY_LIMIT_REPORT: LimitReport = LimitReport {
    unit: Unit::Bytes,
    min: None,
    max: None,
    actual: None,
    fit_boundary: FitBoundary::Unavailable,
};

/// Inline fixed-capacity limit report list (`Copy`, zero heap allocation).
#[derive(Clone, Copy)]
struct LimitList {
    items: [LimitReport; 4],
    len: u8,
}

impl LimitList {
    const fn empty() -> Self {
        Self {
            items: [EMPTY_LIMIT_REPORT; 4],
            len: 0,
        }
    }

    fn push(&mut self, report: LimitReport) {
        if let Some(slot) = self.items.get_mut(usize::from(self.len)) {
            *slot = report;
            self.len += 1;
        }
    }

    fn as_slice(&self) -> &[LimitReport] {
        let len = usize::from(self.len).min(self.items.len());
        self.items.get(..len).unwrap_or(&[])
    }
}

impl PartialEq for LimitList {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for LimitList {}

impl fmt::Debug for LimitList {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(out)
    }
}

/// Structured evaluation report with explicit per-section completeness states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    counts_state: SectionState,
    findings_state: SectionState,
    observations_state: SectionState,
    edit_map_state: SectionState,
    input_counts: Option<Counts>,
    candidate_counts: Option<Counts>,
    output_counts: Option<Counts>,
    sources: SourceList,
    findings: Vec<PolicyFinding>,
    omitted_findings: usize,
    observations: Vec<TextObservation>,
    omitted_observations: usize,
    limits: LimitList,
}

impl Report {
    /// Completeness state of the counts section.
    pub const fn counts_state(&self) -> SectionState {
        self.counts_state
    }

    /// Completeness state of the policy findings section.
    pub const fn findings_state(&self) -> SectionState {
        self.findings_state
    }

    /// Completeness state of the neutral observations section.
    pub const fn observations_state(&self) -> SectionState {
        self.observations_state
    }

    /// Completeness state of the correspondence edit map section.
    pub const fn edit_map_state(&self) -> SectionState {
        self.edit_map_state
    }

    /// Measurements of decoded input `x`, if computed and enabled.
    pub const fn input_counts(&self) -> Option<&Counts> {
        self.input_counts.as_ref()
    }

    /// Measurements of guarded pre-NFC candidate `c`, if reached, computed, and enabled.
    pub const fn candidate_counts(&self) -> Option<&Counts> {
        self.candidate_counts.as_ref()
    }

    /// Measurements of final output `y`, if reached, computed, and enabled.
    pub const fn output_counts(&self) -> Option<&Counts> {
        self.output_counts.as_ref()
    }

    /// Source coordinate-space descriptors referenced by spans in this evaluation.
    pub fn sources(&self) -> &[SourceInfo] {
        self.sources.as_slice()
    }

    /// Policy rule and repertoire findings retained up to [`ReportOptions::findings`].
    pub fn findings(&self) -> &[PolicyFinding] {
        &self.findings
    }

    /// Number of policy findings omitted due to the [`ReportOptions::findings`] cap.
    pub const fn omitted_findings(&self) -> usize {
        self.omitted_findings
    }

    /// Neutral scalar observations retained up to [`ReportOptions::observations`].
    pub fn observations(&self) -> &[TextObservation] {
        &self.observations
    }

    /// Number of neutral observations omitted due to the [`ReportOptions::observations`] cap.
    pub const fn omitted_observations(&self) -> usize {
        self.omitted_observations
    }

    /// Per-unit limit reports for all configured bounds.
    pub fn limits(&self) -> &[LimitReport] {
        self.limits.as_slice()
    }
}

/// Outcome of [`measure_input`] and [`inspect_input`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum MeasureOutcome {
    Complete(MeasureReport),
    InvalidEncoding(EncodingFailure),
}

/// Measurements, sources, and neutral scalar observations from [`measure_input`] / [`inspect_input`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeasureReport {
    edition: Edition,
    counts: Option<Counts>,
    counts_state: SectionState,
    observations: Vec<TextObservation>,
    observations_state: SectionState,
    omitted_observations: usize,
    sources: SourceList,
    consumed_signature: Option<Span>,
}

impl MeasureReport {
    /// Pinned Unicode edition used to measure and inspect this input.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// Domain-separated SHA-256 hex digest of the edition manifest.
    pub const fn edition_digest(&self) -> &'static str {
        self.edition.digest()
    }

    /// Measured counts in bytes, scalars, UTF-16 units, and grapheme clusters, if enabled.
    pub const fn counts(&self) -> Option<&Counts> {
        self.counts.as_ref()
    }

    /// Completeness state of the counts section.
    pub const fn counts_state(&self) -> SectionState {
        self.counts_state
    }

    /// Neutral scalar observations retained up to [`ReportOptions::observations`].
    pub fn observations(&self) -> &[TextObservation] {
        &self.observations
    }

    /// Completeness state of the observations section.
    pub const fn observations_state(&self) -> SectionState {
        self.observations_state
    }

    /// Number of neutral observations omitted due to the [`ReportOptions::observations`] cap.
    pub const fn omitted_observations(&self) -> usize {
        self.omitted_observations
    }

    /// Source metadata descriptors for original and decoded coordinate spaces.
    pub fn sources(&self) -> &[SourceInfo] {
        self.sources.as_slice()
    }

    /// Consumed leading byte-order mark span, if any.
    pub const fn consumed_signature(&self) -> Option<Span> {
        self.consumed_signature
    }
}

/// Decode and measure all four length units of `input` under `edition`, which segments
/// grapheme clusters.
pub fn measure_input<'a>(
    edition: Edition,
    input: impl Into<Input<'a>>,
    options: Options,
) -> Result<MeasureOutcome, OperationError> {
    let report = ReportOptions::new().counts(true).observations(0);
    inspect_input(edition, input, options, &report)
}

/// Decode, measure, and optionally inspect neutral scalar observations of `input` under
/// `edition`.
pub fn inspect_input<'a>(
    edition: Edition,
    input: impl Into<Input<'a>>,
    options: Options,
    report: &ReportOptions,
) -> Result<MeasureOutcome, OperationError> {
    let input = input.into();
    options.admit_input(input)?;
    let mut mandatory_storage = StorageAccount::new(options.storage_bytes());
    let mut acct = Accounting::new(Some(&mut mandatory_storage));
    let orig_info = input.source_info(ORIGINAL_SOURCE, SourceStage::Original);
    let dec_info = SourceInfo::new(
        DECODED_SOURCE,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );

    let decoded = match decode_ingress_tracked(
        input,
        IngressConfig::default(),
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        options.output_bytes(),
        &mut acct,
    ) {
        TrackedIngressDecode::Decoded(decoded) => decoded,
        TrackedIngressDecode::InvalidEncoding(failure) => {
            return Ok(MeasureOutcome::InvalidEncoding(failure));
        }
        TrackedIngressDecode::Failed(ex) => return Err(options.error(ex)),
    };

    let (text, ingress_map, consumed_signature) = decoded.into_parts();
    let (counts, counts_state) = if report.counts {
        (Some(measure_str(edition, &text)), SectionState::Complete)
    } else {
        (None, SectionState::Omitted)
    };

    let output_info = SourceInfo::new(
        OUTPUT_SOURCE,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );
    let (observations, observations_state, omitted_observations) = if report.observations > 0 {
        let edit_map =
            EditMap::with_ingress(ingress_map, output_info).ok_or(OperationError::Internal)?;
        collect_observations(
            edition,
            &text,
            &edit_map,
            report.observations,
            report.exclude_plain_ascii_whitespace,
        )
        .map_err(|ex| options.error(ex))?
    } else {
        (Vec::new(), SectionState::Omitted, 0)
    };

    Ok(MeasureOutcome::Complete(MeasureReport {
        edition,
        counts,
        counts_state,
        observations,
        observations_state,
        omitted_observations,
        sources: SourceList::from_2(orig_info, dec_info),
        consumed_signature,
    }))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StageKind {
    Candidate,
    Output,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DecidingMatch {
    pub(crate) matcher: PolicyMatcher,
    pub(crate) kind: FindingKind,
    pub(crate) is_repair_postcondition: bool,
    pub(crate) span: Range<usize>,
}

struct Provenance {
    edit_map: EditMap,
    replacements: Vec<rewrite::PassReplacements>,
    replacements_cap: usize,
}

impl Provenance {
    fn new(edit_map: EditMap) -> Self {
        Self {
            edit_map,
            replacements: Vec::new(),
            replacements_cap: 0,
        }
    }

    fn push_pass(
        &mut self,
        pass: EditPass,
        mut replacements: rewrite::PassReplacements,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if !self
            .edit_map
            .try_push_pass_tracked(pass, acct.storage.as_deref_mut())
            .map_err(Accounting::map_storage_fail)?
        {
            replacements.release(acct.storage.as_deref_mut());
            return Err(Exhaustion::Internal);
        }
        if let Err(ex) =
            acct.reserve_tracked_vec(&mut self.replacements, &mut self.replacements_cap, 1, true)
        {
            replacements.release(acct.storage.as_deref_mut());
            return Err(ex);
        }
        self.replacements.push(replacements);
        Ok(())
    }

    fn build_ledger(&mut self, acct: &mut Accounting<'_>) -> Result<RepairLedger, Exhaustion> {
        if self.edit_map.passes().is_empty() {
            return Ok(RepairLedger::default());
        }
        let total_records = self.edit_map.count_coalesced_records();
        let mut records = Vec::new();
        let mut records_cap = 0usize;
        acct.reserve_tracked_vec(&mut records, &mut records_cap, total_records, false)?;

        let mut cur_pass_idx = usize::MAX;
        let mut arena_cursor = 0usize;
        let replacements = &self.replacements;
        let res = self.edit_map.visit_coalesced_spans_tracked(
            acct.storage.as_deref_mut(),
            |pass_idx, rule, pass_input, pass_output, attribution, surviving, storage| {
                if pass_idx != cur_pass_idx {
                    cur_pass_idx = pass_idx;
                    arena_cursor = 0;
                }
                let pass_repl = replacements.get(pass_idx).ok_or(Exhaustion::Internal)?;
                let repl_len = pass_output
                    .end
                    .checked_sub(pass_output.start)
                    .and_then(|len| usize::try_from(len).ok())
                    .ok_or(Exhaustion::Internal)?;
                let repl_str = pass_repl
                    .slice_for_len(&mut arena_cursor, repl_len)
                    .ok_or(Exhaustion::Internal)?;
                let (Ok(start), Ok(end)) = (
                    usize::try_from(pass_input.start),
                    usize::try_from(pass_input.end),
                ) else {
                    return Err(Exhaustion::Internal);
                };
                let record = RepairRecord::try_new_tracked(
                    rule,
                    start..end,
                    repl_str,
                    attribution,
                    surviving,
                    storage,
                )?;
                records.push(record);
                Ok(())
            },
        );

        if let Err(ex) = res {
            acct.release_tracked_vec(&mut records, &mut records_cap);
            return Err(ex);
        }
        if records.len() != total_records {
            acct.release_tracked_vec(&mut records, &mut records_cap);
            return Err(Exhaustion::Internal);
        }
        for repl in &mut self.replacements {
            repl.release(acct.storage.as_deref_mut());
        }
        acct.release_tracked_vec(&mut self.replacements, &mut self.replacements_cap);

        Ok(RepairLedger::from_records(records))
    }
}

#[derive(Clone, Copy)]
struct DecidingMax {
    unit: Unit,
    max: u64,
    over_by: u64,
    fit_boundary: FitBoundary,
}

enum LimitOutcome {
    Pass {
        counts: Option<Counts>,
    },
    RefuseMax {
        deciding: DecidingMax,
        exceeded: [Option<MaxLimitViolation>; 4],
        attribution: Attribution,
        counts: Option<Counts>,
    },
    RefuseMin {
        unit: Unit,
        min: u64,
        actual: u64,
        attribution: Attribution,
        counts: Option<Counts>,
    },
}

struct OutputMeter {
    edition: Edition,
    bytes: u64,
    scalars: u64,
    utf16_units: u64,
    graphemes: u64,
    boundaries: grapheme::Boundaries,
    max_limits: [Option<u64>; 4],
    caps: [u64; 4],
}

#[allow(clippy::indexing_slicing)] // Unit selects fixed 4-element array slots.
impl OutputMeter {
    fn new(edition: Edition, max_limits: [Option<u64>; 4]) -> Self {
        Self {
            edition,
            bytes: 0,
            scalars: 0,
            utf16_units: 0,
            graphemes: 0,
            boundaries: edition.grapheme_boundaries(),
            max_limits,
            caps: [0; 4],
        }
    }

    fn unit_value(&self, unit: Unit) -> u64 {
        match unit {
            Unit::Bytes => self.bytes,
            Unit::Scalars => self.scalars,
            Unit::Utf16Units => self.utf16_units,
            Unit::Graphemes => self.graphemes,
        }
    }

    fn scalar(&mut self, offset: usize, scalar: char) {
        let boundary = self.boundaries.starts_cluster(scalar);
        let offset_u64 = u64::try_from(offset).unwrap_or(u64::MAX);
        if boundary {
            self.retain(Unit::Graphemes, offset_u64);
            self.graphemes += 1;
        }
        let end_u64 = offset_u64.saturating_add(u64::try_from(scalar.len_utf8()).unwrap_or(4));
        self.bytes = end_u64;
        self.scalars += 1;
        self.utf16_units += u64::try_from(scalar.len_utf16()).unwrap_or(2);
        for unit in [Unit::Bytes, Unit::Scalars, Unit::Utf16Units] {
            self.retain(unit, end_u64);
        }
    }

    fn retain(&mut self, unit: Unit, end: u64) {
        if self.max_limits[unit as usize].is_some_and(|max| self.unit_value(unit) <= max) {
            self.caps[unit as usize] = end;
        }
    }

    fn into_counts(self) -> Counts {
        Counts {
            bytes: usize::try_from(self.bytes).unwrap_or(usize::MAX),
            scalars: usize::try_from(self.scalars).unwrap_or(usize::MAX),
            utf16_units: usize::try_from(self.utf16_units).unwrap_or(usize::MAX),
            graphemes: usize::try_from(self.graphemes).unwrap_or(usize::MAX),
            unicode_version: self.edition.unicode_version(),
        }
    }

    fn evaluate_limits(
        &mut self,
        text: &str,
        min_limits: [Option<u64>; 4],
        needs_counts: bool,
        cand_bytes: u64,
        edit_map: &EditMap,
        acct: &mut Accounting<'_>,
    ) -> Result<LimitOutcome, Exhaustion> {
        let total_bytes = u64::try_from(text.len()).unwrap_or(u64::MAX);
        if !needs_counts {
            if let Some(max) =
                self.max_limits[Unit::Bytes as usize].filter(|&max| total_bytes > max)
            {
                let deciding = DecidingMax {
                    unit: Unit::Bytes,
                    max,
                    over_by: total_bytes - max,
                    fit_boundary: bytes_fit_boundary(text, max),
                };
                let mut exceeded = [None; 4];
                exceeded[Unit::Bytes as usize] = Some(MaxLimitViolation {
                    unit: deciding.unit,
                    max: deciding.max,
                    over_by: deciding.over_by,
                    fit_boundary: deciding.fit_boundary,
                });
                let attribution = whole_output_attribution_tracked(edit_map, cand_bytes, acct)?;
                return Ok(LimitOutcome::RefuseMax {
                    deciding,
                    exceeded,
                    attribution,
                    counts: None,
                });
            }
            if let Some(min) = min_limits[Unit::Bytes as usize]
                && total_bytes < min
            {
                let attribution = whole_output_attribution_tracked(edit_map, cand_bytes, acct)?;
                return Ok(LimitOutcome::RefuseMin {
                    unit: Unit::Bytes,
                    min,
                    actual: total_bytes,
                    attribution,
                    counts: None,
                });
            }
            return Ok(LimitOutcome::Pass { counts: None });
        }

        for (offset, scalar) in text.char_indices() {
            self.scalar(offset, scalar);
        }

        let mut exceeded = [None; 4];
        let mut first_exceeded: Option<DecidingMax> = None;
        for unit in Unit::ALL {
            let Some(max) = self.max_limits[unit as usize] else {
                continue;
            };
            let actual = self.unit_value(unit);
            if actual > max {
                let cap = self.caps[unit as usize];
                let fit_boundary = if cap == 0 {
                    FitBoundary::NoFit
                } else {
                    FitBoundary::FitsThrough(cap)
                };
                let violation = MaxLimitViolation {
                    unit,
                    max,
                    over_by: actual - max,
                    fit_boundary,
                };
                exceeded[unit as usize] = Some(violation);
                if first_exceeded.is_none() {
                    first_exceeded = Some(DecidingMax {
                        unit,
                        max,
                        over_by: violation.over_by,
                        fit_boundary,
                    });
                }
            }
        }

        let edition = self.edition;
        let counts_vals = [self.bytes, self.scalars, self.utf16_units, self.graphemes];
        let counts = Counts {
            bytes: usize::try_from(counts_vals[0]).unwrap_or(usize::MAX),
            scalars: usize::try_from(counts_vals[1]).unwrap_or(usize::MAX),
            utf16_units: usize::try_from(counts_vals[2]).unwrap_or(usize::MAX),
            graphemes: usize::try_from(counts_vals[3]).unwrap_or(usize::MAX),
            unicode_version: edition.unicode_version(),
        };

        if let Some(deciding) = first_exceeded {
            let attribution = whole_output_attribution_tracked(edit_map, cand_bytes, acct)?;
            return Ok(LimitOutcome::RefuseMax {
                deciding,
                exceeded,
                attribution,
                counts: Some(counts),
            });
        }

        for (unit, min) in Unit::ALL.into_iter().zip(min_limits) {
            let Some(min) = min else {
                continue;
            };
            let actual = counts_vals[unit as usize];
            if actual < min {
                let attribution = whole_output_attribution_tracked(edit_map, cand_bytes, acct)?;
                return Ok(LimitOutcome::RefuseMin {
                    unit,
                    min,
                    actual,
                    attribution,
                    counts: Some(counts),
                });
            }
        }

        Ok(LimitOutcome::Pass {
            counts: Some(counts),
        })
    }
}

fn bytes_fit_boundary(text: &str, max: u64) -> FitBoundary {
    if max == 0 {
        return FitBoundary::NoFit;
    }
    let capped = usize::try_from(max).unwrap_or(text.len()).min(text.len());
    let mut end = capped;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 {
        FitBoundary::NoFit
    } else {
        FitBoundary::FitsThrough(u64::try_from(end).unwrap_or(Offset::MAX))
    }
}

enum RefusalDetail {
    Rule {
        matcher: PolicyMatcher,
        kind: FindingKind,
        attribution: Attribution,
        stage: StageKind,
    },
    RepairConflict {
        rule: RuleId,
        cause: RepairConflictCause,
        attribution: Attribution,
        stage: Option<StageKind>,
    },
    MaxLimit {
        deciding: DecidingMax,
        exceeded: [Option<MaxLimitViolation>; 4],
        attribution: Attribution,
        counts: Option<Counts>,
        cand_bytes: u64,
    },
    MinLimit {
        unit: Unit,
        min: u64,
        actual: u64,
        attribution: Attribution,
        counts: Option<Counts>,
        cand_bytes: u64,
    },
}

#[allow(clippy::large_enum_variant)]
enum CoreOutcome {
    Pass {
        changed: bool,
        ledger: RepairLedger,
        output_counts: Option<Counts>,
        fast_counts: Option<Counts>,
        output_bytes: u64,
    },
    Refuse {
        changed: bool,
        detail: RefusalDetail,
    },
    Failed(Exhaustion),
}

pub(crate) fn evaluate_one_shot<'a>(
    profile: &Policy,
    input: Input<'a>,
    options: Options,
    report: &ReportOptions,
) -> Result<Evaluation<'a>, OperationError> {
    evaluate_one_shot_with_modes(profile, input, options, report, true, true)
}

fn evaluate_one_shot_with_modes<'a>(
    profile: &Policy,
    input: Input<'a>,
    options: Options,
    report: &ReportOptions,
    allow_fast_path: bool,
    allow_nfc_closure_skip: bool,
) -> Result<Evaluation<'a>, OperationError> {
    options.admit_input(input)?;
    let orig_info = input.source_info(ORIGINAL_SOURCE, SourceStage::Original);
    let policy_edition = profile.edition();

    let mut mandatory_storage = StorageAccount::new(options.storage_bytes());
    let mut acct = Accounting::new(Some(&mut mandatory_storage));

    let decoded_ingress = match decode_ingress_tracked(
        input,
        profile.plan().ingress,
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        options.output_bytes(),
        &mut acct,
    ) {
        TrackedIngressDecode::Decoded(d) => d,
        TrackedIngressDecode::InvalidEncoding(failure) => {
            let consumed_signature = consumed_signature_on_invalid_encoding(
                input,
                profile.plan().ingress,
                failure,
                ORIGINAL_SOURCE,
            );
            return Ok(invalid_encoding_evaluation(
                failure,
                consumed_signature,
                orig_info,
                policy_edition,
            ));
        }
        TrackedIngressDecode::Failed(ex) => return Err(options.error(ex)),
    };
    let (decoded, ingress_map, consumed_signature) = decoded_ingress.into_parts();

    let dec_info = decoded_info(DECODED_SOURCE);
    let out_info = output_info(OUTPUT_SOURCE);

    let edit_map = EditMap::with_ingress(ingress_map, out_info).ok_or(OperationError::Internal)?;
    let mut provenance = Provenance::new(edit_map);
    let mut output_buf = TrackedString::new();
    let mut temporary_buf = TrackedString::new();
    let output_limit = options.output_bytes();

    let core_out = run_core_with_modes(
        profile,
        decoded.as_ref(),
        output_limit,
        &mut provenance,
        &mut output_buf,
        &mut temporary_buf,
        &mut acct,
        allow_fast_path,
        allow_nfc_closure_skip,
    );

    // Retained detail draws on no storage cap: counts in `report` bound it.
    let mut detail_acct = Accounting::new(None);
    match core_out {
        CoreOutcome::Pass {
            changed,
            ledger,
            output_counts,
            fast_counts,
            output_bytes,
        } => {
            let (decoded_backup, output_text): (Option<Cow<'a, str>>, Cow<'a, str>) = if changed {
                (Some(decoded), Cow::Owned(output_buf.inner))
            } else {
                (None, decoded)
            };
            finish_pass_evaluation(
                profile,
                policy_edition,
                decoded_backup.as_deref(),
                output_text,
                ledger,
                consumed_signature,
                &provenance.edit_map,
                output_counts,
                fast_counts,
                output_bytes,
                orig_info,
                dec_info,
                out_info,
                report,
                &mut detail_acct,
            )
        }
        CoreOutcome::Refuse { changed, detail } => {
            let (decoded_backup, owned_cand): (Option<Cow<'a, str>>, Option<Cow<'a, str>>) =
                if changed {
                    (Some(decoded), Some(Cow::Owned(output_buf.inner)))
                } else {
                    (None, Some(decoded))
                };
            finish_refusal_evaluation(
                profile,
                detail,
                policy_edition,
                decoded_backup.as_deref(),
                owned_cand,
                consumed_signature,
                &provenance,
                orig_info,
                dec_info,
                REFUSED_CANDIDATE_SOURCE,
                report,
                output_limit,
                &mut detail_acct,
            )
        }
        CoreOutcome::Failed(ex) => Err(ex),
    }
    .map_err(|ex| options.error(ex))
}

#[allow(clippy::too_many_arguments)]
fn run_core_with_modes(
    profile: &Policy,
    decoded: &str,
    output_limit: u64,
    provenance: &mut Provenance,
    output_buf: &mut TrackedString,
    temporary_buf: &mut TrackedString,
    acct: &mut Accounting<'_>,
    allow_fast_path: bool,
    allow_nfc_closure_skip: bool,
) -> CoreOutcome {
    let plan = profile.plan();
    let edition = plan.edition;
    let packs = profile.repertoire().pack_set();
    if allow_fast_path && plan.supports_clean_fast_path() {
        match crate::fast_path::try_clean_fast_path(plan, packs, decoded, output_limit) {
            Ok(Some(cert)) => {
                return CoreOutcome::Pass {
                    changed: false,
                    ledger: RepairLedger::default(),
                    output_counts: plan.needs_output_counts.then_some(cert.counts),
                    fast_counts: Some(cert.counts),
                    output_bytes: cert.output_bytes,
                };
            }
            Ok(None) => {}
            Err(ex) => {
                return CoreOutcome::Failed(ex);
            }
        }
    }

    temporary_buf.inner.clear();
    let mut candidate = decoded;
    let mut changed = false;

    if plan.has_prelim_repairs() {
        for rule in plan.prelim_repairs() {
            let pass_idx = provenance.edit_map.passes().len();
            match rewrite::apply_repair(
                edition,
                rule,
                candidate,
                &mut output_buf.inner,
                &mut output_buf.requested_cap,
                output_limit,
                acct,
            ) {
                Ok(rewrite::PassOutcome::Unchanged) => {}
                Ok(rewrite::PassOutcome::Changed { pass, replacements }) => {
                    if let Err(ex) = provenance.push_pass(pass, replacements, acct) {
                        return CoreOutcome::Failed(ex);
                    }
                    std::mem::swap(output_buf, temporary_buf);
                    candidate = temporary_buf.inner.as_str();
                    changed = true;
                }
                Ok(rewrite::PassOutcome::Conflict { cause, mut sources }) => {
                    let attr = match attribute_pass_ranges(
                        &provenance.edit_map,
                        pass_idx,
                        &sources.vec,
                        acct,
                    ) {
                        Ok(attr) => attr,
                        Err(ex) => {
                            sources.release(acct);
                            return CoreOutcome::Failed(ex);
                        }
                    };
                    sources.release(acct);
                    if changed {
                        std::mem::swap(output_buf, temporary_buf);
                    }
                    return CoreOutcome::Refuse {
                        changed,
                        detail: RefusalDetail::RepairConflict {
                            rule,
                            cause,
                            attribution: attr,
                            stage: None,
                        },
                    };
                }
                Err(ex) => {
                    return CoreOutcome::Failed(ex);
                }
            }
        }
    }

    // Candidate guard runs before authorized NFC.
    let cand_pass_idx = provenance.edit_map.passes().len();
    let mut saw_contextual_trigger = false;
    if plan.has_candidate_matchers() {
        match check_matchers_with_triggers(
            edition,
            plan.candidate_matchers(),
            packs,
            candidate,
            acct,
            &mut saw_contextual_trigger,
        ) {
            Ok(Some(m)) => {
                let attr =
                    match attribute_pass_span(&provenance.edit_map, cand_pass_idx, &m.span, acct) {
                        Ok(attr) => attr,
                        Err(ex) => {
                            return CoreOutcome::Failed(ex);
                        }
                    };
                if changed {
                    std::mem::swap(output_buf, temporary_buf);
                }
                return CoreOutcome::Refuse {
                    changed,
                    detail: RefusalDetail::Rule {
                        matcher: m.matcher,
                        kind: m.kind,
                        attribution: attr,
                        stage: StageKind::Candidate,
                    },
                };
            }
            Ok(None) => {}
            Err(ex) => {
                return CoreOutcome::Failed(ex);
            }
        }
    }

    // Authorized NFC.
    let mut nfc_changed = false;
    if plan.repair_nfc {
        match rewrite::apply_repair(
            edition,
            RuleId::NON_NFC_V1,
            candidate,
            &mut output_buf.inner,
            &mut output_buf.requested_cap,
            output_limit,
            acct,
        ) {
            Ok(rewrite::PassOutcome::Unchanged) => {}
            Ok(rewrite::PassOutcome::Changed { pass, replacements }) => {
                if let Err(ex) = provenance.push_pass(pass, replacements, acct) {
                    return CoreOutcome::Failed(ex);
                }
                std::mem::swap(output_buf, temporary_buf);
                candidate = temporary_buf.inner.as_str();
                changed = true;
                nfc_changed = true;
            }
            Ok(rewrite::PassOutcome::Conflict { mut sources, .. }) => {
                sources.release(acct);
                return CoreOutcome::Failed(Exhaustion::Internal);
            }
            Err(ex) => {
                return CoreOutcome::Failed(ex);
            }
        }
    }

    // Output guard runs once in priority order over active output matchers.
    let output_pass_idx = provenance.edit_map.passes().len();
    let skip_output_after_nfc = allow_nfc_closure_skip
        && nfc_changed
        && plan.can_skip_output_after_nfc
        && !saw_contextual_trigger;
    if !skip_output_after_nfc {
        let has_active_post = if nfc_changed {
            plan.has_output_matchers_after_nfc()
        } else {
            plan.has_postcondition_matchers()
        };
        if has_active_post {
            let mut dummy_trigger = false;
            let out_match_res = if nfc_changed {
                check_matchers_with_triggers(
                    edition,
                    plan.output_matchers_after_nfc(),
                    packs,
                    candidate,
                    acct,
                    &mut dummy_trigger,
                )
            } else {
                check_matchers_with_triggers(
                    edition,
                    plan.postcondition_matchers(),
                    packs,
                    candidate,
                    acct,
                    &mut dummy_trigger,
                )
            };
            match out_match_res {
                Ok(Some(m)) => {
                    let attr = match attribute_pass_span(
                        &provenance.edit_map,
                        output_pass_idx,
                        &m.span,
                        acct,
                    ) {
                        Ok(attr) => attr,
                        Err(ex) => {
                            return CoreOutcome::Failed(ex);
                        }
                    };
                    if changed {
                        std::mem::swap(output_buf, temporary_buf);
                    }
                    let detail = if m.is_repair_postcondition {
                        let PolicyMatcher::Rule(rule) = m.matcher else {
                            return CoreOutcome::Failed(Exhaustion::Internal);
                        };
                        RefusalDetail::RepairConflict {
                            rule,
                            cause: RepairConflictCause::StillMatches,
                            attribution: attr,
                            stage: Some(StageKind::Output),
                        }
                    } else {
                        RefusalDetail::Rule {
                            matcher: m.matcher,
                            kind: m.kind,
                            attribution: attr,
                            stage: StageKind::Output,
                        }
                    };
                    return CoreOutcome::Refuse { changed, detail };
                }
                Ok(None) => {}
                Err(ex) => {
                    return CoreOutcome::Failed(ex);
                }
            }
        }
    }

    if changed {
        std::mem::swap(output_buf, temporary_buf);
    }
    let cand_text = if changed {
        output_buf.inner.as_str()
    } else {
        decoded
    };
    let cand_bytes = u64::try_from(cand_text.len()).unwrap_or(u64::MAX);

    let mut meter = OutputMeter::new(edition, plan.max_limits);
    match meter.evaluate_limits(
        cand_text,
        plan.min_limits,
        plan.needs_output_counts,
        cand_bytes,
        &provenance.edit_map,
        acct,
    ) {
        Ok(LimitOutcome::Pass { counts }) => {
            if let Err(ex) = require_output_bytes(cand_bytes, output_limit) {
                return CoreOutcome::Failed(ex);
            }
            let ledger = match provenance.build_ledger(acct) {
                Ok(ledger) => ledger,
                Err(ex) => {
                    return CoreOutcome::Failed(ex);
                }
            };
            CoreOutcome::Pass {
                changed,
                ledger,
                output_counts: counts,
                fast_counts: None,
                output_bytes: cand_bytes,
            }
        }
        Ok(LimitOutcome::RefuseMax {
            deciding,
            exceeded,
            attribution,
            counts,
        }) => CoreOutcome::Refuse {
            changed,
            detail: RefusalDetail::MaxLimit {
                deciding,
                exceeded,
                attribution,
                counts,
                cand_bytes,
            },
        },
        Ok(LimitOutcome::RefuseMin {
            unit,
            min,
            actual,
            attribution,
            counts,
        }) => CoreOutcome::Refuse {
            changed,
            detail: RefusalDetail::MinLimit {
                unit,
                min,
                actual,
                attribution,
                counts,
                cand_bytes,
            },
        },
        Err(ex) => CoreOutcome::Failed(ex),
    }
}

#[cfg(all(test, feature = "edition-u18", feature = "emoji-data"))]
pub(crate) fn check_matchers_for_test(
    edition: Edition,
    matchers: impl Iterator<Item = crate::profile::CompiledMatcher>,
    packs: Option<&crate::PackSet>,
    candidate: &str,
) -> Result<Option<DecidingMatch>, Exhaustion> {
    let mut acct = Accounting::new(None);
    check_matchers(edition, matchers, packs, candidate, &mut acct)
}

#[cfg(all(test, feature = "edition-u18", feature = "emoji-data"))]
fn check_matchers(
    edition: Edition,
    matchers: impl Iterator<Item = crate::profile::CompiledMatcher>,
    packs: Option<&crate::PackSet>,
    candidate: &str,
    acct: &mut Accounting<'_>,
) -> Result<Option<DecidingMatch>, Exhaustion> {
    let mut saw_trigger = false;
    check_matchers_with_triggers(edition, matchers, packs, candidate, acct, &mut saw_trigger)
}

#[allow(clippy::too_many_arguments)]
fn check_matchers_with_triggers(
    edition: Edition,
    matchers: impl Iterator<Item = crate::profile::CompiledMatcher>,
    packs: Option<&crate::PackSet>,
    candidate: &str,
    acct: &mut Accounting<'_>,
    saw_trigger: &mut bool,
) -> Result<Option<DecidingMatch>, Exhaustion> {
    for entry in matchers {
        let mut pending_kind: Option<FindingKind> = None;
        let mut decided: Option<DecidingMatch> = None;
        let res = match entry.matcher {
            PolicyMatcher::Repertoire => {
                let packs = packs.ok_or(Exhaustion::Internal)?;
                crate::profile::repertoire::matches_with_triggers(
                    edition,
                    packs,
                    candidate,
                    saw_trigger,
                    |span, kind| {
                        if let Some(span) = span {
                            decided = Some(DecidingMatch {
                                matcher: entry.matcher,
                                kind: pending_kind.unwrap_or(kind),
                                is_repair_postcondition: entry.is_repair_postcondition,
                                span,
                            });
                            Ok(MatchControl::Decided(()))
                        } else {
                            pending_kind.get_or_insert(kind);
                            Ok(MatchControl::Continue)
                        }
                    },
                )
            }
            PolicyMatcher::Rule(RuleId::NON_NFC_V1) => {
                scan::run_non_nfc(edition, candidate, acct, |span, _| {
                    decided = Some(DecidingMatch {
                        matcher: entry.matcher,
                        kind: pending_kind.unwrap_or(FindingKind::NonNfc),
                        is_repair_postcondition: entry.is_repair_postcondition,
                        span,
                    });
                    Ok(MatchControl::Decided(()))
                })
            }
            PolicyMatcher::Rule(rule) => scan::run_rule(edition, candidate, rule, |span, kind| {
                if let Some(span) = span {
                    decided = Some(DecidingMatch {
                        matcher: entry.matcher,
                        kind: pending_kind.unwrap_or(kind),
                        is_repair_postcondition: entry.is_repair_postcondition,
                        span,
                    });
                    Ok(MatchControl::Decided(()))
                } else {
                    pending_kind.get_or_insert(kind);
                    Ok(MatchControl::Continue)
                }
            }),
        };
        match res {
            Ok(control) => {
                if matches!(control, MatchControl::Decided(())) {
                    return Ok(Some(decided.ok_or(Exhaustion::Internal)?));
                }
            }
            Err(ex) => {
                return Err(ex);
            }
        }
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn finish_pass_evaluation<'a>(
    profile: &Policy,
    policy_edition: Edition,
    decoded_override: Option<&str>,
    output_text: Cow<'a, str>,
    ledger: RepairLedger,
    consumed_signature: Option<Span>,
    edit_map: &EditMap,
    mandatory_output_counts: Option<Counts>,
    fast_counts: Option<Counts>,
    output_bytes: u64,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    output_info: SourceInfo,
    options: &ReportOptions,
    detail_acct: &mut Accounting<'_>,
) -> Result<Evaluation<'a>, Exhaustion> {
    let edition = profile.edition();
    let resolved = profile;
    let decoded = decoded_override.unwrap_or(&output_text);
    let (input_counts, candidate_counts, output_counts, counts_state) = if options.counts {
        compute_pass_counts(
            edition,
            decoded,
            &output_text,
            &ledger,
            fast_counts,
            resolved,
            detail_acct,
        )?
    } else {
        (None, None, None, SectionState::Omitted)
    };

    let (observations, observations_state, omitted_observations) = if options.observations > 0 {
        collect_observations(
            edition,
            decoded,
            edit_map,
            options.observations,
            options.exclude_plain_ascii_whitespace,
        )?
    } else {
        (Vec::new(), SectionState::Omitted, 0)
    };

    let limits = build_limit_reports(
        resolved,
        &[None; 4],
        mandatory_output_counts.or(output_counts),
        Some(output_bytes),
    );

    let edit_map_state = if options.edit_map {
        SectionState::Complete
    } else {
        SectionState::Omitted
    };

    let findings_state = if options.findings == 0 {
        SectionState::Omitted
    } else {
        SectionState::Complete
    };

    let accepted = Accepted {
        text: output_text,
        edition: policy_edition,
        ledger,
        consumed_signature,
    };
    let report = Report {
        counts_state,
        findings_state,
        observations_state,
        edit_map_state,
        input_counts,
        candidate_counts,
        output_counts,
        sources: SourceList::from_3(orig_info, dec_info, output_info),
        findings: Vec::new(),
        omitted_findings: 0,
        observations,
        omitted_observations,
        limits,
    };
    Ok(Evaluation {
        outcome: Outcome::Pass(accepted),
        report,
        edition: policy_edition,
        _borrow: PhantomData,
    })
}

#[allow(clippy::too_many_arguments)]
fn finish_refusal_evaluation<'a>(
    profile: &Policy,
    detail: RefusalDetail,
    policy_edition: Edition,
    decoded_override: Option<&str>,
    owned_candidate: Option<Cow<'a, str>>,
    consumed_signature: Option<Span>,
    provenance: &Provenance,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    refused_cand_id: SourceId,
    options: &ReportOptions,
    output_limit: u64,
    detail_acct: &mut Accounting<'_>,
) -> Result<Evaluation<'a>, Exhaustion> {
    let orig_id = orig_info.id();
    let edition = profile.edition();
    let resolved = profile;
    let plan = profile.plan();
    let mut sources = SourceList::from_2(orig_info, dec_info);

    let (
        reason,
        deciding_refusal,
        attribution,
        stage_for_findings,
        is_prelim_conflict,
        exceeded,
        mandatory_counts,
        known_limit_bytes,
    ) = match detail {
        RefusalDetail::Rule {
            matcher,
            kind,
            attribution,
            stage,
        } => {
            let target = match matcher {
                PolicyMatcher::Rule(id) => DecidingTarget::Rule(id),
                PolicyMatcher::Repertoire => DecidingTarget::Repertoire,
            };
            (
                RefusalReason::Rule { matcher, kind },
                DecidingRefusal::new(RefusalClass::Rule, target, orig_id),
                attribution,
                Some(stage),
                false,
                [None; 4],
                None,
                None,
            )
        }
        RefusalDetail::RepairConflict {
            rule,
            cause,
            attribution,
            stage,
        } => {
            let is_prelim = matches!(
                cause,
                RepairConflictCause::ChangesGraphemeSegmentation
                    | RepairConflictCause::SplitsGrapheme
            );
            (
                RefusalReason::RepairConflict { rule, cause },
                DecidingRefusal::new(
                    RefusalClass::RepairConflict(cause),
                    DecidingTarget::Rule(rule),
                    orig_id,
                ),
                attribution,
                stage,
                is_prelim,
                [None; 4],
                None,
                None,
            )
        }
        RefusalDetail::MaxLimit {
            deciding,
            exceeded,
            attribution,
            counts,
            cand_bytes,
        } => {
            let violation = MaxLimitViolation {
                unit: deciding.unit,
                max: deciding.max,
                over_by: deciding.over_by,
                fit_boundary: deciding.fit_boundary,
            };
            (
                RefusalReason::MaxLimitExceeded(violation),
                DecidingRefusal::new(
                    RefusalClass::MaxLimitExceeded,
                    DecidingTarget::MaxLimit {
                        unit: deciding.unit,
                        bound: deciding.max,
                    },
                    orig_id,
                ),
                attribution,
                None,
                false,
                exceeded,
                counts,
                Some(cand_bytes),
            )
        }
        RefusalDetail::MinLimit {
            unit,
            min,
            actual,
            attribution,
            counts,
            cand_bytes,
        } => (
            RefusalReason::MinLimitNotMet(MinLimitViolation { unit, min, actual }),
            DecidingRefusal::new(
                RefusalClass::MinLimitNotMet,
                DecidingTarget::MinLimit { unit, bound: min },
                orig_id,
            ),
            attribution,
            None,
            false,
            [None; 4],
            counts,
            Some(cand_bytes),
        ),
    };

    let needs_candidate_text = options.refused_candidate
        || options.counts
        || (options.findings > 0 && stage_for_findings.is_some());
    let mut reconstructed_cand: Option<TrackedString> = None;
    let (candidate_str_opt, prelim_decoded_holder): (Option<Cow<'a, str>>, Option<Cow<'a, str>>) =
        if is_prelim_conflict {
            (None, owned_candidate)
        } else {
            let cand = match owned_candidate {
                Some(c) => Some(c),
                None if needs_candidate_text && !provenance.edit_map.passes().is_empty() => {
                    let dec = decoded_override.unwrap_or("");
                    reconstructed_cand =
                        reconstruct_stage_text(dec, provenance, resolved, false, detail_acct)?;
                    None
                }
                None => None,
            };
            (cand, None)
        };
    let candidate_as_str = reconstructed_cand
        .as_ref()
        .map(TrackedString::as_str)
        .or(candidate_str_opt.as_deref());
    let decoded = decoded_override
        .or(prelim_decoded_holder.as_deref())
        .or(candidate_str_opt.as_deref())
        .unwrap_or("");

    let (input_counts, candidate_counts, output_counts, counts_state) = if options.counts {
        compute_refuse_counts(
            edition,
            decoded,
            candidate_as_str,
            stage_for_findings,
            &reason,
            provenance,
            resolved,
            mandatory_counts,
            detail_acct,
        )?
    } else {
        (None, None, None, SectionState::Omitted)
    };

    let (findings, findings_state, omitted_findings) = if options.findings == 0 {
        (Vec::new(), SectionState::Omitted, 0)
    } else if let Some(stage) = stage_for_findings {
        let stage_text = candidate_as_str.unwrap_or(decoded);
        let pass_idx = provenance.edit_map.passes().len();
        let nfc_changed = provenance
            .edit_map
            .passes()
            .last()
            .is_some_and(|p| p.rule() == RuleId::NON_NFC_V1);
        let packs = resolved.repertoire().pack_set();
        let cap = options.findings;
        match stage {
            StageKind::Candidate => collect_policy_findings(
                edition,
                plan.candidate_matchers(),
                packs,
                stage_text,
                pass_idx,
                &provenance.edit_map,
                cap,
                detail_acct,
            )?,
            StageKind::Output if nfc_changed => collect_policy_findings(
                edition,
                plan.output_matchers_after_nfc(),
                packs,
                stage_text,
                pass_idx,
                &provenance.edit_map,
                cap,
                detail_acct,
            )?,
            StageKind::Output => collect_policy_findings(
                edition,
                plan.postcondition_matchers(),
                packs,
                stage_text,
                pass_idx,
                &provenance.edit_map,
                cap,
                detail_acct,
            )?,
        }
    } else {
        (Vec::new(), SectionState::Complete, 0)
    };

    let (observations, observations_state, omitted_observations) = if options.observations > 0 {
        collect_observations(
            edition,
            decoded,
            &provenance.edit_map,
            options.observations,
            options.exclude_plain_ascii_whitespace,
        )?
    } else {
        (Vec::new(), SectionState::Omitted, 0)
    };

    let known_output_bytes = mandatory_counts
        .map(|c| u64::try_from(c.bytes).unwrap_or(u64::MAX))
        .or(known_limit_bytes)
        .or_else(|| output_counts.map(|c| u64::try_from(c.bytes).unwrap_or(u64::MAX)));
    let limits = build_limit_reports(
        resolved,
        &exceeded,
        mandatory_counts.or(output_counts),
        known_output_bytes,
    );

    // The candidate is optional evidence: one longer than the output cap is left out rather
    // than turning the refusal into a capacity error.
    let fits = |text: &str| u64::try_from(text.len()).is_ok_and(|len| len <= output_limit);
    let diagnostic_candidate = if options.refused_candidate && !is_prelim_conflict {
        if let Some(ts) = reconstructed_cand.take() {
            fits(&ts.inner).then_some(Cow::Owned(ts.inner))
        } else if let Some(cand) = candidate_str_opt.as_ref().filter(|cand| fits(cand)) {
            match cand {
                Cow::Borrowed(s) => Some(Cow::Borrowed(*s)),
                Cow::Owned(s) => {
                    let mut owned = String::new();
                    let mut cap = 0usize;
                    detail_acct.push_str_tracked(&mut owned, &mut cap, s)?;
                    Some(Cow::Owned(owned))
                }
            }
        } else if candidate_str_opt.is_none()
            && provenance.edit_map.passes().is_empty()
            && fits(decoded)
        {
            let mut owned = String::new();
            let mut cap = 0usize;
            detail_acct.push_str_tracked(&mut owned, &mut cap, decoded)?;
            Some(Cow::Owned(owned))
        } else {
            None
        }
    } else {
        None
    };
    if diagnostic_candidate.is_some() {
        sources.push(SourceInfo::new(
            refused_cand_id,
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            SourceStage::RefusedCandidate,
        ));
    }

    let refused = Refused {
        reason,
        deciding_refusal,
        attribution,
        diagnostic_candidate,
        consumed_signature,
    };
    let report = Report {
        counts_state,
        findings_state,
        observations_state,
        edit_map_state: SectionState::Omitted,
        input_counts,
        candidate_counts,
        output_counts,
        sources,
        findings,
        omitted_findings,
        observations,
        omitted_observations,
        limits,
    };
    Ok(Evaluation {
        outcome: Outcome::Refuse(refused),
        report,
        edition: policy_edition,
        _borrow: PhantomData,
    })
}

const fn decoded_info(id: SourceId) -> SourceInfo {
    SourceInfo::new(
        id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    )
}

const fn output_info(id: SourceId) -> SourceInfo {
    SourceInfo::new(
        id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    )
}

fn invalid_encoding_evaluation<'a>(
    failure: EncodingFailure,
    consumed_signature: Option<Span>,
    orig_info: SourceInfo,
    policy_edition: Edition,
) -> Evaluation<'a> {
    let orig_id = orig_info.id();
    let refused = Refused {
        reason: RefusalReason::InvalidEncoding(failure),
        deciding_refusal: DecidingRefusal::new(
            RefusalClass::InvalidEncoding,
            DecidingTarget::Absent,
            orig_id,
        ),
        attribution: Attribution::Exact(failure.span()),
        diagnostic_candidate: None,
        consumed_signature,
    };
    let report = Report {
        counts_state: SectionState::Omitted,
        findings_state: SectionState::Omitted,
        observations_state: SectionState::Omitted,
        edit_map_state: SectionState::Omitted,
        input_counts: None,
        candidate_counts: None,
        output_counts: None,
        sources: SourceList::from_1(orig_info),
        findings: Vec::new(),
        omitted_findings: 0,
        observations: Vec::new(),
        omitted_observations: 0,
        limits: LimitList::empty(),
    };
    Evaluation {
        outcome: Outcome::Refuse(refused),
        report,
        edition: policy_edition,
        _borrow: PhantomData,
    }
}

fn consumed_signature_on_invalid_encoding(
    input: Input<'_>,
    config: IngressConfig,
    failure: EncodingFailure,
    orig_id: SourceId,
) -> Option<Span> {
    if config.bom != BomMode::StripEncodedSignature {
        return None;
    }
    let start = failure.span().start();
    match input {
        Input::Utf8Bytes(bytes) if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) && start >= 3 => {
            Span::new(orig_id, 0, 3)
        }
        Input::Utf16LeBytes(bytes) if bytes.starts_with(&[0xFF, 0xFE]) && start >= 2 => {
            Span::new(orig_id, 0, 2)
        }
        Input::Utf16BeBytes(bytes) if bytes.starts_with(&[0xFE, 0xFF]) && start >= 2 => {
            Span::new(orig_id, 0, 2)
        }
        _ => None,
    }
}

fn attribute_pass_span(
    edit_map: &EditMap,
    pass_idx: usize,
    span: &Range<usize>,
    acct: &mut Accounting<'_>,
) -> Result<Attribution, Exhaustion> {
    let (Ok(start), Ok(end)) = (Offset::try_from(span.start), Offset::try_from(span.end)) else {
        return Err(Exhaustion::Internal);
    };
    edit_map.try_attribute_pass_range_tracked(pass_idx, start, end, acct.storage.as_deref_mut())
}

fn attribute_pass_ranges(
    edit_map: &EditMap,
    pass_idx: usize,
    ranges: &[Range<Offset>],
    acct: &mut Accounting<'_>,
) -> Result<Attribution, Exhaustion> {
    if ranges.is_empty() {
        return Ok(Attribution::Unavailable);
    }
    let mut exact_spans = TrackedVec::<Span>::new();
    let mut approximate = false;
    for r in ranges {
        let mapped = match edit_map.try_attribute_pass_range_raw_tracked(
            pass_idx,
            r.start,
            r.end,
            acct.storage.as_deref_mut(),
        ) {
            Ok(out) => out,
            Err(err) => {
                exact_spans.release(acct.storage.as_deref_mut());
                return Err(err);
            }
        };
        match mapped {
            crate::location::AttributedOutcome::Exact(span) => {
                if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                    exact_spans.release(acct.storage.as_deref_mut());
                    return Err(Accounting::map_storage_fail(sf));
                }
            }
            crate::location::AttributedOutcome::Covering(span) => {
                approximate = true;
                if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                    exact_spans.release(acct.storage.as_deref_mut());
                    return Err(Accounting::map_storage_fail(sf));
                }
            }
            crate::location::AttributedOutcome::Disjoint(mut inner) => {
                for &span in inner.as_slice() {
                    if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                        inner.release(acct.storage.as_deref_mut());
                        exact_spans.release(acct.storage.as_deref_mut());
                        return Err(Accounting::map_storage_fail(sf));
                    }
                }
                inner.release(acct.storage.as_deref_mut());
            }
            crate::location::AttributedOutcome::Inserted(_)
            | crate::location::AttributedOutcome::Unavailable => {
                exact_spans.release(acct.storage.as_deref_mut());
                return Ok(Attribution::Unavailable);
            }
        }
    }
    if exact_spans.as_slice().is_empty() {
        exact_spans.release(acct.storage.as_deref_mut());
        return Ok(Attribution::Unavailable);
    }
    merge_spans_to_attribution(&mut exact_spans, approximate, acct.storage.as_deref_mut())
}

fn whole_output_attribution_tracked(
    edit_map: &EditMap,
    output_bytes: u64,
    acct: &mut Accounting<'_>,
) -> Result<Attribution, Exhaustion> {
    if output_bytes > edit_map.output_len() {
        return Ok(Span::new(
            edit_map.original_source().id(),
            0,
            edit_map.ingress().original_len(),
        )
        .map_or(Attribution::Unavailable, Attribution::Covering));
    }
    let attr =
        edit_map.attribute_output_range_tracked(0, output_bytes, acct.storage.as_deref_mut())?;
    if matches!(attr, Attribution::Unavailable) {
        Ok(Span::new(
            edit_map.original_source().id(),
            0,
            edit_map.ingress().original_len(),
        )
        .map_or(Attribution::Unavailable, Attribution::Covering))
    } else {
        Ok(attr)
    }
}

fn measure_str(edition: Edition, text: &str) -> Counts {
    let mut meter = OutputMeter::new(edition, [None; 4]);
    for (offset, scalar) in text.char_indices() {
        meter.scalar(offset, scalar);
    }
    meter.into_counts()
}

struct ProvenanceReplayEntries<'a> {
    passes: std::slice::Iter<'a, EditPass>,
    current_pass: Option<&'a EditPass>,
    edit_cursor: usize,
    pass_repls: std::slice::Iter<'a, rewrite::PassReplacements>,
    current_repl: Option<&'a rewrite::PassReplacements>,
    arena_cursor: usize,
}

impl<'a> ProvenanceReplayEntries<'a> {
    fn new(
        edit_map: &'a EditMap,
        keep_passes: usize,
        replacements: &'a [rewrite::PassReplacements],
    ) -> Self {
        let slice = edit_map.passes().get(..keep_passes).unwrap_or(&[]);
        let repl_slice = replacements.get(..keep_passes).unwrap_or(&[]);
        Self {
            passes: slice.iter(),
            current_pass: None,
            edit_cursor: 0,
            pass_repls: repl_slice.iter(),
            current_repl: None,
            arena_cursor: 0,
        }
    }
}

impl<'a> Iterator for ProvenanceReplayEntries<'a> {
    type Item = Result<(RuleId, Range<usize>, &'a str), Exhaustion>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let pass = match self.current_pass {
                Some(pass) => pass,
                None => {
                    let next_pass = self.passes.next()?;
                    self.current_repl = self.pass_repls.next();
                    self.current_pass = Some(next_pass);
                    self.edit_cursor = 0;
                    self.arena_cursor = 0;
                    next_pass
                }
            };
            let edits = pass.edits();
            let Some(first) = edits.get(self.edit_cursor) else {
                self.current_pass = None;
                self.current_repl = None;
                continue;
            };
            let in_start = first.record_before().start;
            let out_start = first.record_after().start;
            let mut in_end = first.record_before().end;
            let mut out_end = first.record_after().end;
            self.edit_cursor += 1;
            while let Some(next) = edits.get(self.edit_cursor) {
                if next.record_before().start != in_end {
                    break;
                }
                in_end = next.record_before().end;
                out_end = next.record_after().end;
                self.edit_cursor += 1;
            }
            let Some(pass_repl) = self.current_repl else {
                return Some(Err(Exhaustion::Internal));
            };
            let Some(repl_len) = out_end
                .checked_sub(out_start)
                .and_then(|len| usize::try_from(len).ok())
            else {
                return Some(Err(Exhaustion::Internal));
            };
            let Some(repl) = pass_repl.slice_for_len(&mut self.arena_cursor, repl_len) else {
                return Some(Err(Exhaustion::Internal));
            };
            let (Ok(start), Ok(end)) = (usize::try_from(in_start), usize::try_from(in_end)) else {
                return Some(Err(Exhaustion::Internal));
            };
            return Some(Ok((pass.rule(), start..end, repl)));
        }
    }
}

fn reconstruct_stage_text(
    decoded: &str,
    provenance: &Provenance,
    resolved: &Policy,
    exclude_non_nfc: bool,
    acct: &mut Accounting<'_>,
) -> Result<Option<TrackedString>, Exhaustion> {
    let passes = provenance.edit_map.passes();
    let keep_passes = if exclude_non_nfc
        && passes
            .last()
            .is_some_and(|p| p.rule() == RuleId::NON_NFC_V1)
    {
        passes.len().saturating_sub(1)
    } else {
        passes.len()
    };
    if keep_passes == 0 {
        return Ok(None);
    }

    let entries =
        ProvenanceReplayEntries::new(&provenance.edit_map, keep_passes, &provenance.replacements);
    replay_entries_tracked(entries, decoded, resolved, acct).map(Some)
}

/// Input, candidate and output counts, and the counts section's state.
type SectionCounts = (Option<Counts>, Option<Counts>, Option<Counts>, SectionState);

fn compute_pass_counts(
    edition: Edition,
    decoded: &str,
    output: &str,
    ledger: &RepairLedger,
    fast_counts: Option<Counts>,
    resolved: &Policy,
    acct: &mut Accounting<'_>,
) -> Result<SectionCounts, Exhaustion> {
    if ledger.is_empty()
        && let Some(counts) = fast_counts
    {
        return Ok((
            Some(counts),
            Some(counts),
            Some(counts),
            SectionState::Complete,
        ));
    }
    let input_counts = measure_str(edition, decoded);
    let output_counts = if ledger.is_empty() {
        input_counts
    } else {
        measure_str(edition, output)
    };
    let has_nfc = ledger
        .records()
        .iter()
        .any(|r| r.rule() == RuleId::NON_NFC_V1);
    let candidate_counts = if !has_nfc {
        output_counts
    } else {
        let has_non_nfc = ledger
            .records()
            .iter()
            .any(|r| r.rule() != RuleId::NON_NFC_V1);
        if has_non_nfc {
            let mut pre_nfc = RepairLedger::replay_records_tracked(
                ledger
                    .records()
                    .iter()
                    .filter(|r| r.rule() != RuleId::NON_NFC_V1),
                decoded,
                resolved,
                acct,
            )?;
            let counts = measure_str(edition, pre_nfc.as_str());
            pre_nfc.release(acct.storage.as_deref_mut());
            counts
        } else {
            input_counts
        }
    };
    Ok((
        Some(input_counts),
        Some(candidate_counts),
        Some(output_counts),
        SectionState::Complete,
    ))
}

#[allow(clippy::too_many_arguments)]
fn compute_refuse_counts(
    edition: Edition,
    decoded: &str,
    candidate_text: Option<&str>,
    stage: Option<StageKind>,
    reason: &RefusalReason,
    provenance: &Provenance,
    resolved: &Policy,
    mandatory_counts: Option<Counts>,
    acct: &mut Accounting<'_>,
) -> Result<SectionCounts, Exhaustion> {
    let input_counts = measure_str(edition, decoded);

    if matches!(
        reason,
        RefusalReason::RepairConflict {
            cause: RepairConflictCause::ChangesGraphemeSegmentation
                | RepairConflictCause::SplitsGrapheme,
            ..
        }
    ) {
        return Ok((Some(input_counts), None, None, SectionState::Complete));
    }

    if stage == Some(StageKind::Candidate) {
        let cand_counts = if provenance.edit_map.passes().is_empty() {
            Some(input_counts)
        } else {
            candidate_text.map(|cand| measure_str(edition, cand))
        };
        return Ok((
            Some(input_counts),
            cand_counts,
            None,
            SectionState::Complete,
        ));
    }

    let output_counts = if let Some(counts) = mandatory_counts {
        Some(counts)
    } else if provenance.edit_map.passes().is_empty() {
        Some(input_counts)
    } else {
        candidate_text.map(|cand| measure_str(edition, cand))
    };

    let passes = provenance.edit_map.passes();
    let has_nfc = passes
        .last()
        .is_some_and(|p| p.rule() == RuleId::NON_NFC_V1);
    let candidate_counts = if !has_nfc {
        output_counts
    } else if passes.len() == 1 {
        Some(input_counts)
    } else {
        match reconstruct_stage_text(decoded, provenance, resolved, true, acct)? {
            Some(mut pre_nfc) => {
                let counts = measure_str(edition, pre_nfc.as_str());
                pre_nfc.release(acct.storage.as_deref_mut());
                Some(counts)
            }
            None => None,
        }
    };

    Ok((
        Some(input_counts),
        candidate_counts,
        output_counts,
        SectionState::Complete,
    ))
}

/// Keep a finding while fewer than `cap` are kept, and count the rest in `omitted`. Findings are
/// detail: they draw on no storage cap.
#[allow(clippy::too_many_arguments)]
fn record_collected_finding(
    matcher: PolicyMatcher,
    span: Option<Range<usize>>,
    kind: FindingKind,
    pass_idx: usize,
    edit_map: &EditMap,
    cap: usize,
    findings: &mut Vec<PolicyFinding>,
    findings_cap: &mut usize,
    omitted: &mut usize,
) -> Result<MatchControl, Exhaustion> {
    let Some(span) = span else {
        return Ok(MatchControl::Continue);
    };
    if findings.len() >= cap {
        *omitted += 1;
        return Ok(MatchControl::Continue);
    }
    let attribution = match (Offset::try_from(span.start), Offset::try_from(span.end)) {
        (Ok(start), Ok(end)) => {
            edit_map.try_attribute_pass_range_tracked(pass_idx, start, end, None)?
        }
        _ => Attribution::Unavailable,
    };
    let needed = findings.len().checked_add(1).ok_or(Exhaustion::Internal)?;
    if needed > *findings_cap {
        crate::execution::grow_tracked_vec(findings, findings_cap, needed, true, None)
            .map_err(Accounting::map_storage_fail)?;
    }
    findings.push(PolicyFinding {
        matcher,
        kind,
        attribution,
    });
    Ok(MatchControl::Continue)
}

#[allow(clippy::too_many_arguments)]
fn collect_policy_findings(
    edition: Edition,
    matchers: impl Iterator<Item = crate::profile::CompiledMatcher>,
    packs: Option<&crate::PackSet>,
    stage_text: &str,
    pass_idx: usize,
    edit_map: &EditMap,
    cap: usize,
    acct: &mut Accounting<'_>,
) -> Result<(Vec<PolicyFinding>, SectionState, usize), Exhaustion> {
    let mut findings = Vec::new();
    let mut findings_cap = 0usize;
    let mut omitted = 0usize;

    for entry in matchers {
        let mut record = |span: Option<Range<usize>>, kind: FindingKind| {
            record_collected_finding(
                entry.matcher,
                span,
                kind,
                pass_idx,
                edit_map,
                cap,
                &mut findings,
                &mut findings_cap,
                &mut omitted,
            )
        };
        match entry.matcher {
            PolicyMatcher::Repertoire => {
                let packs = packs.ok_or(Exhaustion::Internal)?;
                crate::profile::repertoire::matches(edition, packs, stage_text, record)?
            }
            PolicyMatcher::Rule(RuleId::NON_NFC_V1) => {
                scan::run_non_nfc(edition, stage_text, acct, |span, _| {
                    record(Some(span), FindingKind::NonNfc)
                })?
            }
            PolicyMatcher::Rule(rule) => scan::run_rule(edition, stage_text, rule, record)?,
        };
    }

    Ok((findings, SectionState::finished(omitted), omitted))
}

/// Observations are detail: `cap` bounds them, and they draw on no storage cap.
fn collect_observations(
    edition: Edition,
    decoded: &str,
    edit_map: &EditMap,
    cap: usize,
    exclude_plain_ascii_whitespace: bool,
) -> Result<(Vec<TextObservation>, SectionState, usize), Exhaustion> {
    let mut observations = Vec::new();
    let mut observations_cap = 0usize;
    let mut omitted = 0usize;
    let mut acct = Accounting::new(None);

    for (offset, scalar) in decoded.char_indices() {
        if exclude_plain_ascii_whitespace && matches!(scalar, ' ' | '\n') {
            continue;
        }
        let classes = edition.classes(scalar);
        if classes.is_empty() {
            continue;
        }
        if observations.len() >= cap {
            omitted += 1;
            continue;
        }
        let start = Offset::try_from(offset).map_err(|_| Exhaustion::Internal)?;
        let end = Offset::try_from(offset + scalar.len_utf8()).map_err(|_| Exhaustion::Internal)?;
        let attribution = edit_map.try_attribute_pass_range_tracked(0, start, end, None)?;
        acct.push_tracked(
            &mut observations,
            &mut observations_cap,
            TextObservation {
                kind: FindingKind::Scalar { scalar, classes },
                scalar: Some(scalar),
                classes,
                attribution,
            },
        )?;
    }

    Ok((observations, SectionState::finished(omitted), omitted))
}

#[allow(clippy::indexing_slicing)] // Unit selects fixed 4-element array slots.
fn build_limit_reports(
    resolved: &Policy,
    exceeded: &[Option<MaxLimitViolation>; 4],
    counts: Option<Counts>,
    output_bytes: Option<u64>,
) -> LimitList {
    let mut reports = LimitList::empty();
    for unit in Unit::ALL {
        let bounds = resolved.limits().get(unit);
        if bounds.min.is_none() && bounds.max.is_none() {
            continue;
        }
        let actual = counts
            .and_then(|c| u64::try_from(unit.count(c)).ok())
            .or_else(|| (unit == Unit::Bytes).then_some(output_bytes).flatten());

        let fit_boundary = match (bounds.max, actual) {
            (None, _) | (Some(_), None) => FitBoundary::Unavailable,
            (Some(max), Some(act)) if act <= max => {
                output_bytes.map_or(FitBoundary::Unavailable, FitBoundary::FitsThrough)
            }
            (Some(max), Some(_)) => {
                if let Some(v) = exceeded[unit as usize] {
                    v.fit_boundary
                } else if max == 0 {
                    FitBoundary::NoFit
                } else {
                    FitBoundary::Unavailable
                }
            }
        };

        reports.push(LimitReport {
            unit,
            min: bounds.min,
            max: bounds.max,
            actual,
            fit_boundary,
        });
    }
    reports
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic",
    feature = "pack-cjk"
))]
mod slice_b_tests {
    #![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

    use super::*;
    use crate::{Action, LimitBounds, PackId, PackSet, PolicyBuilder, PresetId, Repertoire};

    fn assert_eval_parity(
        actual: &Result<Evaluation<'_>, OperationError>,
        oracle: &Result<Evaluation<'_>, OperationError>,
        ctx: &str,
    ) {
        let (actual, oracle) = match (actual, oracle) {
            (Ok(actual), Ok(oracle)) => (actual, oracle),
            (actual, oracle) => {
                assert_eq!(actual.as_ref().err(), oracle.as_ref().err(), "{ctx}: error");
                return;
            }
        };
        assert_eq!(actual.edition(), oracle.edition(), "{ctx}: edition");
        assert_eq!(actual.outcome(), oracle.outcome(), "{ctx}: outcome");
        let ar = actual.report();
        let or = oracle.report();
        assert_eq!(ar.counts_state(), or.counts_state(), "{ctx}: counts_state");
        assert_eq!(ar.input_counts(), or.input_counts(), "{ctx}: input_counts");
        assert_eq!(
            ar.candidate_counts(),
            or.candidate_counts(),
            "{ctx}: candidate_counts"
        );
        assert_eq!(
            ar.output_counts(),
            or.output_counts(),
            "{ctx}: output_counts"
        );
        assert_eq!(
            ar.findings_state(),
            or.findings_state(),
            "{ctx}: findings_state"
        );
        assert_eq!(ar.findings(), or.findings(), "{ctx}: findings");
        assert_eq!(
            ar.omitted_findings(),
            or.omitted_findings(),
            "{ctx}: omitted_findings"
        );
        assert_eq!(
            ar.observations_state(),
            or.observations_state(),
            "{ctx}: observations_state"
        );
        assert_eq!(ar.observations(), or.observations(), "{ctx}: observations");
        assert_eq!(
            ar.omitted_observations(),
            or.omitted_observations(),
            "{ctx}: omitted_observations"
        );
        assert_eq!(
            ar.edit_map_state(),
            or.edit_map_state(),
            "{ctx}: edit_map_state"
        );
        assert_eq!(ar.limits(), or.limits(), "{ctx}: limits");
        assert_eq!(ar.sources(), or.sources(), "{ctx}: sources");
    }

    #[test]
    fn differential_fast_path_matches_run_core_across_fields_packs_and_options() {
        let repertoires = [
            (
                "latin",
                Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
            ),
            (
                "greek",
                Repertoire::packs(PackSet::single(PackId::GREEK_LIMITED_V1)),
            ),
            (
                "cyrillic",
                Repertoire::packs(PackSet::single(PackId::CYRILLIC_LIMITED_V1)),
            ),
            (
                "cjk",
                Repertoire::packs(PackSet::single(PackId::CJK_LIMITED_V1)),
            ),
            ("euro", Repertoire::packs(PackSet::EUROPEAN_LIMITED)),
            ("multi", Repertoire::packs(PackSet::MULTILINGUAL_LIMITED)),
            ("unrestricted", Repertoire::unrestricted()),
        ];

        let mut samples: Vec<String> = vec![
            String::new(),
            "a".into(),
            " ".into(),
            "\n".into(),
            "  ".into(),
            " \n".into(),
            "\n ".into(),
            " a".into(),
            "a ".into(),
            "\r".into(),
            "\r\n".into(),
            "\t".into(),
            "\x7F".into(),
            "\0".into(),
            "Plain ASCII field with no repairs.".into(),
            "Plain ASCII\nline two\nline three.".into(),
            "Plain  ASCII with  double spaces.".into(),
            "Hyvää päivää! – Åbo. ‘test’ €100".into(),
            "Hawai\u{02BB}i a\u{02BC}b".into(),
            "𝾖".into(), // U+1DF96 Latin max clean
            "Καλημέρα Helsinki".into(),
            "Привет Helsinki".into(),
            "東京カナ 서울東京 〇、。「」".into(),
            "東京\u{3000}カナ".into(),
            "\u{3000}x".into(),
            "カナ서울".into(),
            "p\u{0430}ypal".into(),
            "cafe\u{0301}".into(),
            "A\u{00A0}B".into(),
            "A\u{2010}B".into(),
            "A\u{200B}B".into(),
            "\u{202E}abc".into(),
            "abc\u{202E}".into(),
            "\u{1100}\u{1161}".into(),
            "\u{1680}".into(),
            "𫟷𮕩".into(),
            "123 + 456 = 579\n(0)".into(),
            "123 + 456 = 579 (0)".into(),
        ];
        for len in [15, 16, 17, 31, 32, 33, 63, 64, 65, 255, 256, 257, 258, 513] {
            let base = "a".repeat(len);
            samples.push(base.clone());
            if len >= 2 {
                let mut dbl_space = base.clone().into_bytes();
                dbl_space[len - 2] = b' ';
                dbl_space[len - 1] = b' ';
                samples.push(String::from_utf8(dbl_space).unwrap());

                let mut space_lf = base.clone().into_bytes();
                space_lf[len - 2] = b' ';
                space_lf[len - 1] = b'\n';
                samples.push(String::from_utf8(space_lf).unwrap());

                let mut trail_space = base.clone().into_bytes();
                trail_space[len - 1] = b' ';
                samples.push(String::from_utf8(trail_space).unwrap());
            }
        }
        samples.push("a".repeat(257) + "ä");
        samples.push("a".repeat(256) + "ä");
        samples.push("a".repeat(256) + "  b");
        samples.push("a".repeat(256) + " \nb");
        samples.push("a".repeat(256) + "\u{202E}");
        samples.push("a".repeat(513) + " 東京");

        let option_sets = [
            ReportOptions::new().counts(false).findings(0),
            ReportOptions::new(),
            ReportOptions::new()
                .counts(true)
                .findings(64)
                .observations(64)
                .refused_candidate(true)
                .edit_map(true),
            ReportOptions::new().counts(false).observations(2),
        ];

        let budget = Options::for_max_input(65_536);

        for &edition in Edition::installed() {
            for field in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
                for (rep_name, rep) in &repertoires {
                    let profile = PolicyBuilder::new(edition)
                        .preset(field)
                        .repertoire(rep.clone())
                        .build()
                        .unwrap();
                    for text in &samples {
                        for opts in &option_sets {
                            let actual = evaluate_one_shot_with_modes(
                                &profile,
                                Input::str(text),
                                budget,
                                opts,
                                true,
                                true,
                            );
                            let oracle = evaluate_one_shot_with_modes(
                                &profile,
                                Input::str(text),
                                budget,
                                opts,
                                false,
                                false,
                            );
                            assert_eval_parity(
                                &actual,
                                &oracle,
                                &format!("{edition}/{field}/{rep_name}/len={}", text.len()),
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn differential_fast_path_limits_and_output_cap() {
        let limits = [
            (
                Unit::Bytes,
                LimitBounds {
                    min: Some(2),
                    max: Some(20),
                },
            ),
            (
                Unit::Scalars,
                LimitBounds {
                    min: Some(2),
                    max: Some(10),
                },
            ),
            (
                Unit::Utf16Units,
                LimitBounds {
                    min: None,
                    max: Some(12),
                },
            ),
            (
                Unit::Graphemes,
                LimitBounds {
                    min: Some(2),
                    max: Some(10),
                },
            ),
        ];

        let budget = Options::for_max_input(1024);
        let opts = ReportOptions::new()
            .counts(true)
            .findings(16)
            .observations(16)
            .refused_candidate(true)
            .edit_map(true);

        for field in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
            for rep in [
                Repertoire::packs(PackId::LATIN_V1.into()),
                Repertoire::packs(PackSet::MULTILINGUAL_LIMITED),
                Repertoire::unrestricted(),
            ] {
                let profile = limits
                    .iter()
                    .fold(
                        PolicyBuilder::new(Edition::U18_0_2026)
                            .preset(field)
                            .repertoire(rep),
                        |builder, &(unit, bounds)| builder.limit(unit, bounds),
                    )
                    .build()
                    .unwrap();
                for text in [
                    "",
                    "a",
                    "ab",
                    "abcdefghij",
                    "abcdefghijk",
                    "äöåäöåäöåä",
                    "𝾖𝾖𝾖𝾖𝾖𝾖𝾖",
                    "東京東京東京",
                    "e\u{0301}e\u{0301}",
                    "ab ",
                ] {
                    for out_cap in [0u64, 1, 2, 10, 1024] {
                        let b = budget.with_output_bytes(out_cap);
                        let actual = evaluate_one_shot_with_modes(
                            &profile,
                            Input::str(text),
                            b,
                            &opts,
                            true,
                            true,
                        );
                        let oracle = evaluate_one_shot_with_modes(
                            &profile,
                            Input::str(text),
                            b,
                            &opts,
                            false,
                            false,
                        );
                        assert_eval_parity(
                            &actual,
                            &oracle,
                            &format!("{field}/out_cap={out_cap}/text={text:?}"),
                        );
                    }
                }
            }
        }
    }

    /// Every storage cap gives the complete result or the storage capacity error, never a
    /// partial result, and a larger cap never turns a result back into an error.
    #[test]
    fn storage_caps_give_the_complete_result_or_the_capacity_error() {
        let prose_lat = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
            .build()
            .unwrap();
        let label_multi = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::LABEL_V1)
            .repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED))
            .build()
            .unwrap();
        let prose_open = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();

        let cases: &[(&Policy, &str)] = &[
            (&prose_lat, ""),
            (&prose_lat, "Plain ASCII field with no repairs."),
            (&prose_lat, &"a".repeat(300)),
            (&prose_lat, "Hyvää päivää!"),
            (&prose_lat, "a\u{00A0}\u{200B}b\r"),
            (&prose_lat, &("a".repeat(260) + "\u{202E}")),
            (&label_multi, "Καλημέρα Helsinki 東京"),
            (&label_multi, " leading"),
            (&label_multi, "double  space"),
            (&prose_open, "東京 Helsinki\n"),
            (&prose_open, "سلام नमस्ते"),
        ];

        let opts = ReportOptions::new();
        let options = Options::for_max_input(65_536);
        for (idx, &(profile, text)) in cases.iter().enumerate() {
            let units = text.encode_utf16().collect::<Vec<_>>();
            for input in [
                Input::str(text),
                Input::utf8_bytes(text.as_bytes()),
                Input::utf16_units(&units),
            ] {
                let full = profile
                    .evaluate_with_options(input, options, &opts)
                    .unwrap();
                let at = |storage: u64| {
                    profile.evaluate_with_options(input, options.with_storage_bytes(storage), &opts)
                };
                let (mut low, mut high) = (0u64, options.storage_bytes());
                while low < high {
                    let middle = low + (high - low) / 2;
                    if at(middle).is_ok() {
                        high = middle;
                    } else {
                        low = middle + 1;
                    }
                }
                let mut caps: Vec<u64> = (0..20).map(|shift| 1u64 << shift).collect();
                caps.extend([0, low.saturating_sub(1), low, low + 1]);
                for storage in caps {
                    match at(storage) {
                        Ok(ev) => {
                            assert!(
                                storage >= low,
                                "case {idx}: result below the boundary {low}"
                            );
                            assert_eq!(ev, full, "case {idx}: storage={storage}");
                        }
                        Err(error) => {
                            assert!(storage < low, "case {idx}: error above the boundary {low}");
                            assert_eq!(
                                error,
                                OperationError::Capacity {
                                    resource: crate::Resource::Storage,
                                    limit: storage,
                                },
                                "case {idx}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn differential_nfc_closure_skip_and_zwsp_witness() {
        let budget = Options::for_max_input(65_536);
        let opts = ReportOptions::new()
            .counts(true)
            .findings(64)
            .observations(64)
            .refused_candidate(true)
            .edit_map(true);

        for &edition in Edition::installed() {
            // 1. Every marked spelling of every pack, with Hangul and contextual triggers.
            for &pack in PackId::ALL {
                for field in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
                    let profile = PolicyBuilder::new(edition)
                        .preset(field)
                        .repertoire(Repertoire::packs(PackSet::single(pack)))
                        .build()
                        .unwrap();
                    for spelling in pack.marked_spellings(edition) {
                        for text in [
                            spelling.clone(),
                            format!("prefix {spelling} suffix"),
                            format!("{spelling}\u{3000}〇"),
                        ] {
                            let actual = evaluate_one_shot_with_modes(
                                &profile,
                                Input::str(&text),
                                budget,
                                &opts,
                                true,
                                true,
                            );
                            let oracle = evaluate_one_shot_with_modes(
                                &profile,
                                Input::str(&text),
                                budget,
                                &opts,
                                false,
                                false,
                            );
                            assert_eval_parity(
                                &actual,
                                &oracle,
                                &format!("{edition}/{field}/{pack}/spelling={text:?}"),
                            );
                        }
                    }
                }
            }

            // 2. Hangul L+V, L+V+T, LV+T and contextual triggers under CJK and MULTILINGUAL.
            let multi = PolicyBuilder::new(edition)
                .preset(PresetId::PROSE_V1)
                .repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED))
                .build()
                .unwrap();
            let multi_label = PolicyBuilder::new(edition)
                .preset(PresetId::LABEL_V1)
                .repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED))
                .build()
                .unwrap();
            for profile in [&multi, &multi_label] {
                for text in [
                    "\u{1100}\u{1161}",
                    "\u{1100}\u{1161}\u{11A8}",
                    "\u{AC00}\u{11A8}",
                    "e\u{0301} \u{1100}\u{1161}\u{3000}東京",
                    "\u{3000}\u{1100}\u{1161}e\u{0301}",
                    "e\u{0301}\u{200B}x",
                    "e\u{0301}\u{200C}x",
                    "e\u{0301}\u{200D}x",
                    "e\u{0301}\u{00AD}x",
                    "e\u{0301}\u{2060}x",
                    "e\u{0301}\u{FEFF}x",
                    "e\u{0301}\u{1680}x",
                    "a\u{0303}\u{200B}\u{0E01}",
                ] {
                    let actual = evaluate_one_shot_with_modes(
                        profile,
                        Input::str(text),
                        budget,
                        &opts,
                        true,
                        true,
                    );
                    let oracle = evaluate_one_shot_with_modes(
                        profile,
                        Input::str(text),
                        budget,
                        &opts,
                        false,
                        false,
                    );
                    assert_eval_parity(&actual, &oracle, &format!("{edition}/multi:{text:?}"));
                }
            }
        }

        // 3. Explicit U+0061 U+0303 U+200B U+0E01 witness on unrestricted custom policy:
        //    Before NFC: U+0303 has Thai in Script_Extensions, so ZWSP is retained.
        //    After NFC: U+00E3 (ã) lacks Thai, so invisibles@1 MUST refuse ZWSP!
        let witness = "\u{0061}\u{0303}\u{200B}\u{0E01}";
        let custom_unrestricted = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .build()
            .unwrap();
        let ev_witness = custom_unrestricted
            .evaluate_with_options(witness, budget, &opts)
            .unwrap();
        let Outcome::Refuse(refused) = ev_witness.outcome() else {
            panic!(
                "expected Refuse on ZWSP witness, got {:?}",
                ev_witness.outcome()
            );
        };
        assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
        );
        // Restricted prose@1 MUST also refuse the witness cleanly.
        let multi = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED))
            .build()
            .unwrap();
        let ev_restricted = multi.evaluate_with_options(witness, budget, &opts).unwrap();
        assert!(matches!(ev_restricted.outcome(), Outcome::Refuse(_)));
    }

    #[test]
    fn exhaustive_all_scalars_clean_tables_match_run_core() {
        let prose_open = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        let label_open = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::LABEL_V1)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        let budget = Options::for_max_input(1024);
        let opts = ReportOptions::new().counts(false).findings(0);

        let mut latin_count = 0usize;
        let mut union_count = 0usize;
        for scalar in (0..=0x10FFFF).filter_map(char::from_u32) {
            let row = crate::fast_path::singleton_clean_row(Edition::U18_0_2026.tables(), scalar);
            let is_latin =
                crate::fast_path::latin_clean_contains(Edition::U18_0_2026.tables(), scalar);
            assert_eq!(is_latin, (row & 8) != 0, "latin mismatch for {scalar:?}");
            if is_latin {
                latin_count += 1;
            }
            if row != 0 {
                union_count += 1;
                let wrapped = format!(".{scalar}.");
                let ev_p = evaluate_one_shot_with_modes(
                    &prose_open,
                    Input::str(&wrapped),
                    budget,
                    &opts,
                    false,
                    false,
                )
                .unwrap();
                let acc_p = ev_p.accepted().unwrap_or_else(|| {
                    panic!(
                        "prose@1 refused clean singleton {scalar:?}: {:?}",
                        ev_p.outcome()
                    )
                });
                assert_eq!(acc_p.as_str(), wrapped);
                assert!(acc_p.ledger().is_empty());

                if scalar != '\n' {
                    let ev_l = evaluate_one_shot_with_modes(
                        &label_open,
                        Input::str(&wrapped),
                        budget,
                        &opts,
                        false,
                        false,
                    )
                    .unwrap();
                    let acc_l = ev_l.accepted().unwrap_or_else(|| {
                        panic!(
                            "label@1 refused clean singleton {scalar:?}: {:?}",
                            ev_l.outcome()
                        )
                    });
                    assert_eq!(acc_l.as_str(), wrapped);
                    assert!(acc_l.ledger().is_empty());
                }
            }
        }
        assert_eq!(latin_count, 1384);
        assert_eq!(union_count, 36347);
    }
}
