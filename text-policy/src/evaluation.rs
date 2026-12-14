//! Infallible `core@1` evaluation, refusal, measurement, and report types.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;

use bounded_unicode::Edition;

use crate::execution::{
    AdmissionRequirements, Execution, ExecutionError, SourceHandle, StorageAccount, StorageFail,
    WeakIdentity, Workspace,
};
use crate::ingress::decode_ingress_tracked;
use crate::location::SpanComputeError;
use crate::profile::{
    Boundary, DecidingStage, Meter, ProvenanceCollector, Rules, take_candidate_owned,
};
use crate::{
    Attribution, BomMode, Budget, Classes, Counts, EditMap, EncodingFailure, Error, FieldId,
    IngressConfig, IngressDecode, Input, Kind, Length, Offset, OffsetUnit, PolicyMatcher, Profile,
    ProfileInput, RepairConflictCause, RepairLedger, RepairRecord, ResolvedPolicy, Resource, Rule,
    RuleId, SourceEncoding, SourceId, SourceInfo, SourceStage, Span, SpanSet, Unit, Work, scan,
};

const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
const DECODED_SOURCE: SourceId = SourceId::new(2);
const OUTPUT_SOURCE: SourceId = SourceId::new(3);
const REFUSED_CANDIDATE_SOURCE: SourceId = SourceId::new(4);

/// Alias for finding classification payloads across [`PolicyFinding`], [`TextObservation`], and
/// [`RefusalReason`].
pub type FindingKind = Kind;

/// Complete result of an infallible single-field [`Profile::evaluate`] call.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evaluation<'a> {
    outcome: Outcome<'a>,
    report: Report,
    policy: PolicyIdentity,
    _borrow: PhantomData<&'a ()>,
}

impl<'a> Evaluation<'a> {
    /// Borrow the exhaustive three-way admission outcome.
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
            Outcome::Refuse(_) | Outcome::Incomplete(_) => None,
        }
    }

    /// Borrow the structured diagnostic and provenance report.
    pub const fn report(&self) -> &Report {
        &self.report
    }

    /// Borrow the resolved policy identity under which this evaluation ran.
    pub const fn policy(&self) -> &PolicyIdentity {
        &self.policy
    }
}

/// Exhaustive admission outcome (`Pass`, `Refuse`, or `Incomplete`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Pass(Accepted<'a>),
    Refuse(Refused<'a>),
    Incomplete(Exhaustion),
}

/// Text accepted by a single-field policy evaluation, bound to its [`PolicyIdentity`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted<'a> {
    text: Cow<'a, str>,
    policy: PolicyIdentity,
    ledger: RepairLedger,
    edit_map: Option<EditMap>,
    consumed_signature: Option<Span>,
    source_id: Option<SourceId>,
    execution_identity: Option<WeakIdentity>,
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

    /// Policy identity under which this text was accepted.
    pub const fn policy(&self) -> &PolicyIdentity {
        &self.policy
    }

    /// Complete coalesced repair ledger proving all authorized edits from decoded input to output.
    pub const fn ledger(&self) -> &RepairLedger {
        &self.ledger
    }

    /// Optional correspondence map for projecting original spans forward to output.
    pub const fn edit_map(&self) -> Option<&EditMap> {
        self.edit_map.as_ref()
    }

    /// Original-coordinate span of a consumed leading byte-order mark, if any.
    pub const fn consumed_signature(&self) -> Option<Span> {
        self.consumed_signature
    }

    /// Assigned [`SourceId`] for this accepted output within its [`Execution`], if evaluated
    /// via [`Profile::apply_in`] or [`Profile::apply_into`].
    pub const fn source_id(&self) -> Option<SourceId> {
        self.source_id
    }

    /// Re-enter this accepted output as a [`SourceHandle`] on the same [`Execution`],
    /// preserving provenance back to the root registered source.
    ///
    /// Returns `None` for one-shot [`Profile::evaluate`] results or inside a branded
    /// [`Execution::with_scope`] block (use `BrandedAccepted::as_source_handle` there).
    pub fn as_source_handle(&self) -> Option<SourceHandle<'_>> {
        let id = self.source_id?;
        let identity = self.execution_identity.as_ref()?.to_handle_identity();
        Some(SourceHandle::new(id, Input::Str(self.as_str()), identity))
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
    /// Prefix boundary could not be determined within available resources or does not apply.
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

impl fmt::Display for RefusalReason {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rule { matcher, kind } => {
                let name = match matcher {
                    PolicyMatcher::Rule(id) => id.as_str(),
                    PolicyMatcher::Repertoire => "repertoire@1",
                };
                if let Kind::Scalar { scalar, .. } = kind
                    && crate::scalar_name(*scalar).is_none()
                {
                    #[cfg(not(feature = "scalar-names"))]
                    return write!(out, "{name} matched U+{:04X}", u32::from(*scalar));
                }
                write!(out, "{name} matched {}", kind.name())
            }
            Self::RepairConflict { rule, cause } => {
                let msg = match cause {
                    RepairConflictCause::StillMatches => "still matches after repair",
                    RepairConflictCause::SplitsGrapheme => "would split a grapheme cluster",
                    RepairConflictCause::ChangesGraphemeSegmentation => {
                        "would change grapheme boundaries outside the repaired span"
                    }
                };
                write!(out, "{rule} {msg}")
            }
            Self::MaxLimitExceeded(v) => {
                write!(
                    out,
                    "maximum {} limit {} exceeded by {}",
                    v.unit.id(),
                    v.max,
                    v.over_by
                )
            }
            Self::MinLimitNotMet(v) => {
                write!(
                    out,
                    "minimum {} limit {} not met (actual {})",
                    v.unit.id(),
                    v.min,
                    v.actual
                )
            }
            Self::InvalidEncoding(failure) => write!(out, "{failure}"),
        }
    }
}

/// Reason an evaluation or measurement could not complete within bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Exhaustion {
    InputBytes,
    OutputBytes,
    WorkingStorage,
    Work,
    Cancelled,
    AllocationFailed,
    Internal,
}

impl fmt::Display for Exhaustion {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InputBytes => "input byte budget exhausted",
            Self::OutputBytes => "output byte budget exhausted",
            Self::WorkingStorage => "working storage budget exhausted",
            Self::Work => "work budget exhausted",
            Self::Cancelled => "evaluation cancelled",
            Self::AllocationFailed => "memory allocation failed",
            Self::Internal => "internal evaluation failure",
        })
    }
}

/// Resolved contract identity `(edition, field, policy_digest)` for an evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyIdentity {
    edition: Edition,
    field: Option<FieldId>,
    policy_digest: Option<[u8; 32]>,
}

impl PolicyIdentity {
    /// Pinned Unicode, Emoji, and CLDR edition used for evaluation.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// Domain-separated SHA-256 hex digest of the edition manifest.
    pub const fn edition_digest(&self) -> &'static str {
        self.edition.digest()
    }

    /// Asserted catalogue field profile identifier, if any.
    pub const fn field(&self) -> Option<FieldId> {
        self.field
    }

    /// Domain-separated SHA-256 digest of the canonical schema-1 policy document, if available.
    pub const fn policy_digest(&self) -> Option<[u8; 32]> {
        self.policy_digest
    }

    /// Lowercase hex encoding of [`Self::policy_digest`], if available.
    pub fn policy_digest_hex(&self) -> Option<String> {
        self.policy_digest.map(|digest| crate::hex_digest(&digest))
    }
}

/// Completeness status of an optional report section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SectionState {
    Complete,
    Incomplete(Exhaustion),
    Omitted,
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

    /// Measured output length in `unit`, if counting completed.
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportOptions {
    counts: bool,
    findings: usize,
    observations: usize,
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

    /// Retain examined candidate text on [`Refused::diagnostic_candidate`] when available.
    pub const fn refused_candidate(mut self, enabled: bool) -> Self {
        self.refused_candidate = enabled;
        self
    }

    /// Retain [`EditMap`] on [`Accepted::edit_map`] and [`Report::edit_map`].
    pub const fn edit_map(mut self, enabled: bool) -> Self {
        self.edit_map = enabled;
        self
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
    sources: Vec<SourceInfo>,
    findings: Vec<PolicyFinding>,
    omitted_findings: usize,
    observations: Vec<TextObservation>,
    omitted_observations: usize,
    ledger: RepairLedger,
    edit_map: Option<EditMap>,
    limits: Vec<LimitReport>,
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
        &self.sources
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

    /// Coalesced repair ledger (empty unless repairs occurred on a passing evaluation).
    pub const fn ledger(&self) -> &RepairLedger {
        &self.ledger
    }

    /// Correspondence edit map when enabled via [`ReportOptions::edit_map`] on a pass.
    pub const fn edit_map(&self) -> Option<&EditMap> {
        self.edit_map.as_ref()
    }

    /// Per-unit limit reports for all configured bounds.
    pub fn limits(&self) -> &[LimitReport] {
        &self.limits
    }
}

/// Exhaustive outcome of infallible [`measure_input`] and [`inspect_input`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeasureOutcome {
    Complete(MeasureReport),
    InvalidEncoding(EncodingFailure),
    Incomplete(Exhaustion),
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
    sources: Vec<SourceInfo>,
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
        &self.sources
    }

    /// Consumed leading byte-order mark span, if any.
    pub const fn consumed_signature(&self) -> Option<Span> {
        self.consumed_signature
    }
}

/// Infallibly decode and measure all four length units of `input` under [`Edition::LATEST`].
pub fn measure_input<'a>(input: impl Into<Input<'a>>, budget: Budget) -> MeasureOutcome {
    let options = ReportOptions::new().counts(true).observations(0);
    inspect_input(input, budget, &options)
}

/// Infallibly decode, measure, and optionally inspect neutral scalar observations of `input`.
pub fn inspect_input<'a>(
    input: impl Into<Input<'a>>,
    budget: Budget,
    options: &ReportOptions,
) -> MeasureOutcome {
    let input = input.into();
    let Some(edition) = Edition::latest() else {
        return MeasureOutcome::Incomplete(Exhaustion::Internal);
    };
    let mut mandatory_storage = StorageAccount::new(budget.working_storage_bytes());
    let mut work = Work::with_execution(budget.work(), None, Some(&mut mandatory_storage));
    let input_limit = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    let output_limit = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);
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
        input_limit,
        output_limit,
        &mut work,
    ) {
        IngressDecode::Decoded(decoded) => decoded,
        IngressDecode::InvalidEncoding(failure) => return MeasureOutcome::InvalidEncoding(failure),
        IngressDecode::Incomplete(resource) => {
            return MeasureOutcome::Incomplete(
                work.exhaustion_override
                    .unwrap_or_else(|| map_resource(resource)),
            );
        }
    };

    let (text, ingress_map, consumed_signature) = decoded.into_parts();
    let (counts, counts_state) = if options.counts {
        let mut meter = Meter::for_edition(edition);
        match meter.run(&text, &mut work) {
            Ok(()) => (Some(meter.counts), SectionState::Complete),
            Err(err) => {
                return MeasureOutcome::Incomplete(
                    work.exhaustion_override.unwrap_or_else(|| map_error(err)),
                );
            }
        }
    } else {
        (None, SectionState::Omitted)
    };

    let remaining_mandatory_work = work.remaining;
    let remaining_mandatory_storage = mandatory_storage.remaining();
    let opt_work_limit = budget.optional_work().unwrap_or(remaining_mandatory_work);
    let opt_storage_limit = budget
        .optional_storage_bytes()
        .unwrap_or(remaining_mandatory_storage);
    let mut opt_storage = StorageAccount::new(opt_storage_limit);
    let mut opt_work = Work::with_execution(opt_work_limit, None, Some(&mut opt_storage));

    let output_info = SourceInfo::new(
        OUTPUT_SOURCE,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );
    let (observations, observations_state, omitted_observations) = if options.observations > 0 {
        if let Some(edit_map) = EditMap::with_ingress(ingress_map, output_info) {
            collect_observations(
                edition,
                &text,
                &edit_map,
                options.observations,
                &mut opt_work,
            )
        } else {
            (
                Vec::new(),
                SectionState::Incomplete(Exhaustion::Internal),
                0,
            )
        }
    } else {
        (Vec::new(), SectionState::Omitted, 0)
    };

    let mut sources = Vec::new();
    if sources.try_reserve(2).is_err() {
        return MeasureOutcome::Incomplete(Exhaustion::AllocationFailed);
    }
    sources.push(orig_info);
    sources.push(dec_info);

    MeasureOutcome::Complete(MeasureReport {
        edition,
        counts,
        counts_state,
        observations,
        observations_state,
        omitted_observations,
        sources,
        consumed_signature,
    })
}

pub(crate) fn inspect_in_execution(
    source: SourceHandle<'_>,
    edition: Edition,
    execution: &mut Execution<'_>,
    options: &ReportOptions,
) -> Result<MeasureOutcome, ExecutionError> {
    execution.validate_handle(&source)?;
    if execution.is_cancelled() {
        return Ok(MeasureOutcome::Incomplete(Exhaustion::Cancelled));
    }

    let baseline_live = execution.persistent_live_bytes();
    let orig_id = source.id();
    let Some(dec_id) = execution.alloc_source_id() else {
        return Ok(MeasureOutcome::Incomplete(Exhaustion::WorkingStorage));
    };
    let Some(out_id) = execution.alloc_source_id() else {
        return Ok(MeasureOutcome::Incomplete(Exhaustion::WorkingStorage));
    };

    let input = source.input();
    let orig_info = input.source_info(orig_id, SourceStage::Original);
    let dec_info = SourceInfo::new(
        dec_id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    let output_info = SourceInfo::new(
        out_id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );

    let output_limit = usize::try_from(execution.remaining_output_bytes()).unwrap_or(usize::MAX);
    let decoded = {
        let mut work = execution.mandatory_work();
        let decoded_res = decode_ingress_tracked(
            input,
            IngressConfig::default(),
            orig_id,
            dec_id,
            usize::MAX,
            output_limit,
            &mut work,
        );
        let rem = work.remaining;
        let ovr = work.exhaustion_override;
        execution.set_remaining_work(rem);
        match decoded_res {
            IngressDecode::Decoded(d) => d,
            IngressDecode::InvalidEncoding(failure) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return Ok(MeasureOutcome::InvalidEncoding(failure));
            }
            IngressDecode::Incomplete(resource) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return Ok(MeasureOutcome::Incomplete(
                    ovr.unwrap_or_else(|| map_resource(resource)),
                ));
            }
        }
    };

    let (text, ingress_map, consumed_signature) = decoded.into_parts();
    if let Cow::Owned(ref owned) = text
        && let Err(ex) =
            execution.charge_output_bytes(u64::try_from(owned.len()).unwrap_or(u64::MAX))
    {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        return Ok(MeasureOutcome::Incomplete(ex));
    }

    let (counts, counts_state) = if options.counts {
        let mut meter = Meter::for_edition(edition);
        let mut work = execution.mandatory_work();
        let res = meter.run(&text, &mut work);
        let rem = work.remaining;
        let ovr = work.exhaustion_override;
        execution.set_remaining_work(rem);
        match res {
            Ok(()) => (Some(meter.counts), SectionState::Complete),
            Err(err) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return Ok(MeasureOutcome::Incomplete(
                    ovr.unwrap_or_else(|| map_error(err)),
                ));
            }
        }
    } else {
        (None, SectionState::Omitted)
    };

    execution
        .mandatory_storage_mut()
        .restore_live(baseline_live);

    let (observations, observations_state, omitted_observations) = if options.observations > 0 {
        if let Some(edit_map) = EditMap::with_ingress(ingress_map, output_info) {
            let mut opt_work = execution.optional_work_ctx();
            let res = collect_observations(
                edition,
                &text,
                &edit_map,
                options.observations,
                &mut opt_work,
            );
            let opt_rem = opt_work.remaining;
            execution.set_remaining_optional_work(opt_rem);
            execution.optional_storage_mut().restore_live(0);
            res
        } else {
            (
                Vec::new(),
                SectionState::Incomplete(Exhaustion::Internal),
                0,
            )
        }
    } else {
        (Vec::new(), SectionState::Omitted, 0)
    };

    let mut sources = Vec::new();
    if sources.try_reserve_exact(2).is_err() {
        return Ok(MeasureOutcome::Incomplete(Exhaustion::AllocationFailed));
    }
    sources.push(orig_info);
    sources.push(dec_info);

    Ok(MeasureOutcome::Complete(MeasureReport {
        edition,
        counts,
        counts_state,
        observations,
        observations_state,
        omitted_observations,
        sources,
        consumed_signature,
    }))
}

impl Profile {
    /// Infallibly evaluate `input` under this profile with default [`ReportOptions`].
    pub fn evaluate<'a>(&self, input: impl Into<Input<'a>>, budget: Budget) -> Evaluation<'a> {
        self.evaluate_with_options(input, budget, &ReportOptions::default())
    }

    /// Infallibly evaluate `input` under this profile and explicit [`ReportOptions`].
    ///
    /// Reporting preferences in `options` never alter the admission [`Outcome`], accepted text,
    /// or [`DecidingRefusal`].
    pub fn evaluate_with_options<'a>(
        &self,
        input: impl Into<Input<'a>>,
        budget: Budget,
        options: &ReportOptions,
    ) -> Evaluation<'a> {
        let input = input.into();
        let orig_info = input.source_info(ORIGINAL_SOURCE, SourceStage::Original);

        if !self.is_core_policy() {
            let policy = PolicyIdentity {
                edition: self.edition,
                field: self.field,
                policy_digest: None,
            };
            return incomplete_evaluation(Exhaustion::Internal, policy, vec![orig_info], options);
        }

        let resolved = match self.resolved_policy() {
            Ok(resolved) => resolved,
            Err(_) => {
                let policy = PolicyIdentity {
                    edition: self.edition,
                    field: self.field,
                    policy_digest: None,
                };
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    vec![orig_info],
                    options,
                );
            }
        };

        let policy = PolicyIdentity {
            edition: resolved.edition(),
            field: resolved.field_id(),
            policy_digest: Some(resolved.policy_digest()),
        };

        let mut mandatory_storage = StorageAccount::new(budget.working_storage_bytes());
        let mut work = Work::with_execution(budget.work(), None, Some(&mut mandatory_storage));
        work.stop_on_deciding = true;
        let input_limit = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
        let output_limit = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);

        let decoded_ingress = match decode_ingress_tracked(
            input,
            self.ingress,
            ORIGINAL_SOURCE,
            DECODED_SOURCE,
            input_limit,
            output_limit,
            &mut work,
        ) {
            IngressDecode::Decoded(decoded) => decoded,
            IngressDecode::InvalidEncoding(failure) => {
                let consumed_signature = consumed_signature_on_invalid_encoding(
                    input,
                    self.ingress,
                    failure,
                    ORIGINAL_SOURCE,
                );
                return invalid_encoding_evaluation(failure, consumed_signature, orig_info, policy);
            }
            IngressDecode::Incomplete(resource) => {
                return incomplete_evaluation(
                    work.exhaustion_override
                        .unwrap_or_else(|| map_resource(resource)),
                    policy,
                    vec![orig_info],
                    options,
                );
            }
        };

        let (decoded, ingress_map, consumed_signature) = decoded_ingress.into_parts();
        let dec_info = SourceInfo::new(
            DECODED_SOURCE,
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            SourceStage::Decoded,
        );
        let output_info = SourceInfo::new(
            OUTPUT_SOURCE,
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            SourceStage::Output,
        );

        let Some(edit_map) = EditMap::with_ingress(ingress_map, output_info.clone()) else {
            return incomplete_evaluation(
                Exhaustion::Internal,
                policy,
                vec![orig_info, dec_info],
                options,
            );
        };

        let mut collector = ProvenanceCollector {
            edit_map,
            coalesced_replacements: Vec::new(),
            coalesced_replacements_cap: 0,
            ledger: None,
        };

        let mandatory_budget = budget.with_findings(0);
        let mut output_buf = String::new();
        let mut output_cap = 0usize;
        let mut temporary_buf = String::new();
        let mut temporary_cap = 0usize;
        let borrowed_source = match &decoded {
            Cow::Borrowed(text) => Some(*text),
            Cow::Owned(_) => None,
        };

        let (result, owned_candidate) = {
            let decoded_str: &str = decoded.as_ref();
            match self.run_inner_tracked(
                ProfileInput::from(decoded_str),
                &mut output_buf,
                &mut output_cap,
                &mut temporary_buf,
                &mut temporary_cap,
                mandatory_budget,
                &mut work,
                false,
                decoded_str.len(),
                Some(&mut collector),
            ) {
                Ok((result, candidate)) => {
                    let owned = match take_candidate_owned(
                        candidate,
                        &mut output_buf,
                        borrowed_source,
                        &mut work,
                    ) {
                        Ok(owned) => owned,
                        Err(err) => {
                            return incomplete_evaluation(
                                work.exhaustion_override.unwrap_or_else(|| map_error(err)),
                                policy,
                                vec![orig_info, dec_info],
                                options,
                            );
                        }
                    };
                    (result, owned)
                }
                Err(err) => {
                    return incomplete_evaluation(
                        work.exhaustion_override.unwrap_or_else(|| map_error(err)),
                        policy,
                        vec![orig_info, dec_info],
                        options,
                    );
                }
            }
        };

        let verdict = result.verdict.clone();
        match verdict {
            crate::Verdict::Pass => {
                let Some(output_text) = owned_candidate else {
                    return incomplete_evaluation(
                        Exhaustion::Internal,
                        policy,
                        vec![orig_info, dec_info],
                        options,
                    );
                };
                let Some(ledger) = collector.ledger.take() else {
                    return incomplete_evaluation(
                        Exhaustion::Internal,
                        policy,
                        vec![orig_info, dec_info],
                        options,
                    );
                };

                let rem_work = work.remaining;
                let rem_storage = mandatory_storage.remaining();
                let opt_work_limit = budget.optional_work().unwrap_or(rem_work);
                let opt_storage_limit = budget.optional_storage_bytes().unwrap_or(rem_storage);
                let mut opt_storage = StorageAccount::new(opt_storage_limit);
                let mut opt_work =
                    Work::with_execution(opt_work_limit, None, Some(&mut opt_storage));

                self.finish_pass_evaluation(
                    &resolved,
                    &policy,
                    &decoded,
                    output_text,
                    ledger,
                    consumed_signature,
                    &collector.edit_map,
                    &result,
                    orig_info,
                    dec_info,
                    output_info,
                    options,
                    false,
                    None,
                    None,
                    &mut opt_work,
                )
            }
            crate::Verdict::Refuse(refusal) => {
                let mut opt_storage = StorageAccount::new(0);
                let mut opt_work_holder = None;
                let mut opt_storage_holder = None;
                let eval = self.finish_refusal_evaluation(
                    refusal,
                    &resolved,
                    &policy,
                    &decoded,
                    owned_candidate,
                    consumed_signature,
                    &collector,
                    &result,
                    &mut work,
                    orig_info,
                    dec_info,
                    REFUSED_CANDIDATE_SOURCE,
                    options,
                    output_limit,
                    budget.optional_work(),
                    budget.optional_storage_bytes(),
                    &mut opt_storage,
                    &mut opt_work_holder,
                    &mut opt_storage_holder,
                );
                let _ = (opt_work_holder, opt_storage_holder);
                eval
            }
            crate::Verdict::Incomplete(resource) => incomplete_evaluation(
                work.exhaustion_override
                    .unwrap_or_else(|| map_resource(resource)),
                policy,
                vec![orig_info, dec_info],
                options,
            ),
            crate::Verdict::InvalidUtf8 => incomplete_evaluation(
                Exhaustion::Internal,
                policy,
                vec![orig_info, dec_info],
                options,
            ),
        }
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and default
    /// [`AdmissionRequirements`].
    pub fn apply_in<'a>(
        &self,
        source: SourceHandle<'a>,
        execution: &mut Execution<'_>,
        options: &ReportOptions,
    ) -> Result<Evaluation<'a>, ExecutionError> {
        self.apply_in_with_requirements(source, execution, &AdmissionRequirements::new(), options)
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and explicit
    /// [`AdmissionRequirements`].
    pub fn apply_in_with_requirements<'a>(
        &self,
        source: SourceHandle<'a>,
        execution: &mut Execution<'_>,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
    ) -> Result<Evaluation<'a>, ExecutionError> {
        execution.validate_handle(&source)?;
        Ok(apply_in_direct(
            self,
            source,
            execution,
            requirements,
            options,
        ))
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and caller-owned
    /// reusable [`Workspace`] with default [`AdmissionRequirements`].
    pub fn apply_into<'ws>(
        &self,
        source: SourceHandle<'_>,
        execution: &mut Execution<'_>,
        workspace: &'ws mut Workspace,
        options: &ReportOptions,
    ) -> Result<Evaluation<'ws>, ExecutionError> {
        self.apply_into_with_requirements(
            source,
            execution,
            workspace,
            &AdmissionRequirements::new(),
            options,
        )
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and caller-owned
    /// reusable [`Workspace`] with explicit [`AdmissionRequirements`].
    pub fn apply_into_with_requirements<'ws>(
        &self,
        source: SourceHandle<'_>,
        execution: &mut Execution<'_>,
        workspace: &'ws mut Workspace,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
    ) -> Result<Evaluation<'ws>, ExecutionError> {
        apply_in_execution(
            self,
            source,
            execution,
            Some(workspace),
            requirements,
            options,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_pass_evaluation<'a, 'r>(
        &self,
        resolved: &ResolvedPolicy,
        policy: &PolicyIdentity,
        decoded: &str,
        output_text: Cow<'a, str>,
        ledger: RepairLedger,
        consumed_signature: Option<Span>,
        edit_map: &EditMap,
        result: &crate::ProfileResult<'r>,
        orig_info: SourceInfo,
        dec_info: SourceInfo,
        output_info: SourceInfo,
        options: &ReportOptions,
        require_edit_map: bool,
        mandatory_edit_map: Option<(EditMap, EditMap)>,
        exec_source: Option<(SourceId, Option<WeakIdentity>)>,
        opt_work: &mut Work<'_>,
    ) -> Evaluation<'a> {
        let (input_counts, candidate_counts, output_counts, counts_state) = if options.counts {
            compute_pass_counts(
                self.edition,
                decoded,
                &output_text,
                &ledger,
                resolved,
                opt_work,
            )
        } else {
            (None, None, None, SectionState::Omitted)
        };

        let (observations, observations_state, omitted_observations) = if options.observations > 0 {
            collect_observations(
                self.edition,
                decoded,
                edit_map,
                options.observations,
                opt_work,
            )
        } else {
            (Vec::new(), SectionState::Omitted, 0)
        };

        let limits = build_limit_reports(
            resolved,
            result,
            result.counts.or(output_counts),
            Some(output_text.len()),
        );

        let (accepted_edit_map, report_edit_map, edit_map_state) = if let Some((acc_map, rep_map)) =
            mandatory_edit_map
        {
            let _ = require_edit_map;
            (Some(acc_map), Some(rep_map), SectionState::Complete)
        } else if options.edit_map {
            if let Err(err) = opt_work.charge(1) {
                let ex = opt_work
                    .exhaustion_override
                    .unwrap_or_else(|| map_error(err));
                (None, None, SectionState::Incomplete(ex))
            } else {
                match edit_map.try_clone_tracked(opt_work.mandatory_storage.as_deref_mut()) {
                    Ok(acc_map) => {
                        match edit_map.try_clone_tracked(opt_work.mandatory_storage.as_deref_mut())
                        {
                            Ok(rep_map) => (Some(acc_map), Some(rep_map), SectionState::Complete),
                            Err(sf) => (
                                None,
                                None,
                                SectionState::Incomplete(map_storage_fail_ex(sf)),
                            ),
                        }
                    }
                    Err(sf) => (
                        None,
                        None,
                        SectionState::Incomplete(map_storage_fail_ex(sf)),
                    ),
                }
            }
        } else {
            (None, None, SectionState::Omitted)
        };

        let findings_state = if options.findings == 0 {
            SectionState::Omitted
        } else {
            SectionState::Complete
        };

        let (source_id, execution_identity) = match exec_source {
            Some((id, weak)) => (Some(id), weak),
            None => (None, None),
        };
        let accepted = Accepted {
            text: output_text,
            policy: policy.clone(),
            ledger: ledger.clone(),
            edit_map: accepted_edit_map,
            consumed_signature,
            source_id,
            execution_identity,
        };
        let report = Report {
            counts_state,
            findings_state,
            observations_state,
            edit_map_state,
            input_counts,
            candidate_counts,
            output_counts,
            sources: vec![orig_info, dec_info, output_info],
            findings: Vec::new(),
            omitted_findings: 0,
            observations,
            omitted_observations,
            ledger,
            edit_map: report_edit_map,
            limits,
        };
        Evaluation {
            outcome: Outcome::Pass(accepted),
            report,
            policy: policy.clone(),
            _borrow: PhantomData,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_refusal_evaluation<'a, 'r>(
        &self,
        refusal: crate::Refusal,
        resolved: &ResolvedPolicy,
        policy: &PolicyIdentity,
        decoded: &str,
        owned_candidate: Option<Cow<'a, str>>,
        consumed_signature: Option<Span>,
        collector: &ProvenanceCollector,
        result: &crate::ProfileResult<'r>,
        work: &mut Work<'_>,
        orig_info: SourceInfo,
        dec_info: SourceInfo,
        refused_cand_id: SourceId,
        options: &ReportOptions,
        output_limit: usize,
        explicit_opt_work: Option<u64>,
        explicit_opt_storage: Option<u64>,
        fallback_opt_storage: &mut StorageAccount,
        _opt_work_out: &mut Option<u64>,
        _opt_storage_out: &mut Option<u64>,
    ) -> Evaluation<'a> {
        let orig_id = orig_info.id();
        let mut sources = vec![orig_info.clone(), dec_info.clone()];
        let is_prelim_conflict = matches!(
            refusal,
            crate::Refusal::RepairConflict {
                cause: RepairConflictCause::ChangesGraphemeSegmentation
                    | RepairConflictCause::SplitsGrapheme,
                ..
            }
        );

        let (reason, deciding_refusal, attribution, stage_for_findings) = match refusal {
            crate::Refusal::Rule { rule, kind, .. } => {
                let Some(pass_idx) = work.deciding_pass_index else {
                    return incomplete_evaluation(
                        Exhaustion::Internal,
                        policy.clone(),
                        sources,
                        options,
                    );
                };
                let Some(span) = work.deciding_pass_span.clone() else {
                    return incomplete_evaluation(
                        work.exhaustion_override.unwrap_or(Exhaustion::Work),
                        policy.clone(),
                        sources,
                        options,
                    );
                };
                let attr = match attribute_pass_span(&collector.edit_map, pass_idx, &span, work) {
                    Ok(attr) => attr,
                    Err(ex) => {
                        return incomplete_evaluation(ex, policy.clone(), sources, options);
                    }
                };
                let (matcher, target) = if rule == Rule::Repertoire {
                    (PolicyMatcher::Repertoire, DecidingTarget::Repertoire)
                } else {
                    let Some(rule_id) = rule.as_rule_id() else {
                        return incomplete_evaluation(
                            Exhaustion::Internal,
                            policy.clone(),
                            sources,
                            options,
                        );
                    };
                    (PolicyMatcher::Rule(rule_id), DecidingTarget::Rule(rule_id))
                };
                (
                    RefusalReason::Rule { matcher, kind },
                    DecidingRefusal::new(RefusalClass::Rule, target, orig_id),
                    attr,
                    work.deciding_stage,
                )
            }
            crate::Refusal::RepairConflict { rule, cause, .. } => {
                let Some(rule_id) = rule.as_rule_id() else {
                    return incomplete_evaluation(
                        Exhaustion::Internal,
                        policy.clone(),
                        sources,
                        options,
                    );
                };
                let attr = if cause == RepairConflictCause::StillMatches {
                    let Some(pass_idx) = work.deciding_pass_index else {
                        return incomplete_evaluation(
                            Exhaustion::Internal,
                            policy.clone(),
                            sources,
                            options,
                        );
                    };
                    let Some(span) = work.deciding_pass_span.clone() else {
                        return incomplete_evaluation(
                            work.exhaustion_override.unwrap_or(Exhaustion::Work),
                            policy.clone(),
                            sources,
                            options,
                        );
                    };
                    match attribute_pass_span(&collector.edit_map, pass_idx, &span, work) {
                        Ok(attr) => attr,
                        Err(ex) => {
                            return incomplete_evaluation(ex, policy.clone(), sources, options);
                        }
                    }
                } else {
                    if result.repair_conflict_sources.is_empty() {
                        return incomplete_evaluation(
                            work.exhaustion_override.unwrap_or(Exhaustion::Work),
                            policy.clone(),
                            sources,
                            options,
                        );
                    }
                    match attribute_decoded_ranges(
                        &collector.edit_map,
                        &result.repair_conflict_sources,
                        work,
                    ) {
                        Ok(attr) => attr,
                        Err(ex) => {
                            return incomplete_evaluation(ex, policy.clone(), sources, options);
                        }
                    }
                };
                let stage =
                    (cause == RepairConflictCause::StillMatches).then_some(DecidingStage::Output);
                (
                    RefusalReason::RepairConflict {
                        rule: rule_id,
                        cause,
                    },
                    DecidingRefusal::new(
                        RefusalClass::RepairConflict(cause),
                        DecidingTarget::Rule(rule_id),
                        orig_id,
                    ),
                    attr,
                    stage,
                )
            }
            crate::Refusal::Limits => {
                let Some((Length::Unit(unit), max_usize)) = result.deciding_limit() else {
                    return incomplete_evaluation(
                        Exhaustion::Internal,
                        policy.clone(),
                        sources,
                        options,
                    );
                };
                let max = resolved
                    .limits()
                    .get(unit)
                    .max
                    .unwrap_or(u64::try_from(max_usize).unwrap_or(u64::MAX));
                let (over_by, fit_boundary) = if result.unavailable_limit_count().is_some() {
                    let over = work
                        .partial_limit_actual
                        .and_then(|actual| u64::try_from(actual).ok())
                        .map_or(1, |actual| actual.saturating_sub(max).max(1));
                    (over, FitBoundary::Unavailable)
                } else if let Some(entry) = result
                    .exceeded_limits
                    .iter()
                    .find(|entry| entry.length == Length::Unit(unit))
                {
                    let fb = match result.boundary_status(entry) {
                        Boundary::Fits => FitBoundary::FitsThrough(
                            Offset::try_from(entry.last_boundary).unwrap_or(Offset::MAX),
                        ),
                        Boundary::NoFit => FitBoundary::NoFit,
                        Boundary::Unavailable => FitBoundary::Unavailable,
                    };
                    (u64::try_from(entry.over_by).unwrap_or(u64::MAX), fb)
                } else if let Some(counts) = result.counts {
                    let actual = u64::try_from(unit.count(counts)).unwrap_or(u64::MAX);
                    let fb = if max == 0 {
                        FitBoundary::NoFit
                    } else {
                        FitBoundary::Unavailable
                    };
                    (actual.saturating_sub(max).max(1), fb)
                } else {
                    let over = work
                        .partial_limit_actual
                        .and_then(|actual| u64::try_from(actual).ok())
                        .map_or(1, |actual| actual.saturating_sub(max).max(1));
                    let fb = if max == 0 {
                        FitBoundary::NoFit
                    } else {
                        FitBoundary::Unavailable
                    };
                    (over, fb)
                };

                let out_bytes = result
                    .counts
                    .map(|c| c.bytes)
                    .or_else(|| owned_candidate.as_ref().map(|s| s.len()))
                    .unwrap_or(0);
                let attr = whole_output_attribution(&collector.edit_map, out_bytes);
                (
                    RefusalReason::MaxLimitExceeded(MaxLimitViolation {
                        unit,
                        max,
                        over_by,
                        fit_boundary,
                    }),
                    DecidingRefusal::new(
                        RefusalClass::MaxLimitExceeded,
                        DecidingTarget::MaxLimit { unit, bound: max },
                        orig_id,
                    ),
                    attr,
                    None,
                )
            }
            crate::Refusal::MinLimitNotMet { unit, min, actual } => {
                let out_bytes = result
                    .counts
                    .map(|c| c.bytes)
                    .or_else(|| owned_candidate.as_ref().map(|s| s.len()))
                    .unwrap_or(0);
                let attr = whole_output_attribution(&collector.edit_map, out_bytes);
                (
                    RefusalReason::MinLimitNotMet(MinLimitViolation {
                        unit,
                        min,
                        actual: u64::try_from(actual).unwrap_or(u64::MAX),
                    }),
                    DecidingRefusal::new(
                        RefusalClass::MinLimitNotMet,
                        DecidingTarget::MinLimit { unit, bound: min },
                        orig_id,
                    ),
                    attr,
                    None,
                )
            }
            _ => {
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy.clone(),
                    sources,
                    options,
                );
            }
        };

        // Mandatory refusal outcome & attribution are now complete; switch to optional pools.
        let opt_work_limit = explicit_opt_work.unwrap_or(work.remaining);
        let opt_storage_limit = explicit_opt_storage.unwrap_or_else(|| {
            work.mandatory_storage
                .as_deref()
                .map_or(u64::MAX, StorageAccount::remaining)
        });
        *fallback_opt_storage = StorageAccount::new(opt_storage_limit);
        let mut opt_work =
            Work::with_execution(opt_work_limit, work.cancel, Some(fallback_opt_storage));

        let needs_candidate_text = options.refused_candidate
            || options.counts
            || (options.findings > 0 && stage_for_findings.is_some());
        let candidate_str_opt: Option<Cow<'a, str>> = match owned_candidate {
            Some(c) => Some(c),
            None if is_prelim_conflict => None,
            None if needs_candidate_text => {
                let reconstructed =
                    reconstruct_stage_text(decoded, collector, resolved, false, &mut opt_work);
                if reconstructed.is_some() {
                    reconstructed
                } else if opt_work.mandatory_storage.as_deref().is_some_and(|s| {
                    u64::try_from(decoded.len()).unwrap_or(u64::MAX) <= s.remaining()
                }) {
                    let mut owned = String::new();
                    let mut cap = 0usize;
                    if opt_work
                        .push_str_tracked(&mut owned, &mut cap, decoded)
                        .is_ok()
                    {
                        Some(Cow::Owned(owned))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            None => None,
        };

        let diagnostic_candidate = if options.refused_candidate {
            candidate_str_opt
                .as_ref()
                .filter(|cand| cand.len() <= output_limit)
                .and_then(|cand| match cand {
                    Cow::Borrowed(s) => Some(Cow::Borrowed(*s)),
                    Cow::Owned(s) => {
                        let mut owned = String::new();
                        let mut cap = 0usize;
                        opt_work
                            .push_str_tracked(&mut owned, &mut cap, s)
                            .ok()
                            .map(|()| Cow::Owned(owned))
                    }
                })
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

        let (input_counts, candidate_counts, output_counts, counts_state) = if options.counts {
            compute_refuse_counts(
                self.edition,
                decoded,
                candidate_str_opt.as_deref(),
                stage_for_findings,
                &reason,
                collector,
                resolved,
                result.counts,
                &mut opt_work,
            )
        } else {
            (None, None, None, SectionState::Omitted)
        };

        let (findings, findings_state, omitted_findings) = if options.findings == 0 {
            (Vec::new(), SectionState::Omitted, 0)
        } else if let Some(stage) = stage_for_findings {
            let stage_text = candidate_str_opt.as_deref().unwrap_or(decoded);
            let pass_idx = collector.edit_map.passes().len();
            let nfc_changed = collector
                .edit_map
                .passes()
                .last()
                .is_some_and(|p| p.rule() == RuleId::NON_NFC_V1);
            let selected = match stage {
                DecidingStage::Candidate => self.rejects,
                DecidingStage::Output => {
                    let mut out_rules = if nfc_changed {
                        self.rejects
                    } else {
                        Rules::default()
                    };
                    for rule in self
                        .repairs
                        .iter()
                        .filter(|rule| !matches!(rule, Rule::Cr | Rule::NonNfc))
                    {
                        out_rules.set(rule);
                    }
                    out_rules
                }
            };
            collect_policy_findings(
                self.edition,
                selected,
                self.repertoire.pack_set(),
                stage_text,
                pass_idx,
                &collector.edit_map,
                options.findings,
                &mut opt_work,
            )
        } else {
            (Vec::new(), SectionState::Complete, 0)
        };

        let (observations, observations_state, omitted_observations) = if options.observations > 0 {
            collect_observations(
                self.edition,
                decoded,
                &collector.edit_map,
                options.observations,
                &mut opt_work,
            )
        } else {
            (Vec::new(), SectionState::Omitted, 0)
        };

        let known_output_bytes = result
            .counts
            .map(|c| c.bytes)
            .or_else(|| match &reason {
                RefusalReason::MaxLimitExceeded(_) | RefusalReason::MinLimitNotMet(_) => {
                    candidate_str_opt.as_ref().map(|s| s.len())
                }
                _ => None,
            })
            .or_else(|| output_counts.map(|c| c.bytes));
        let limits = build_limit_reports(
            resolved,
            result,
            result.counts.or(output_counts),
            known_output_bytes,
        );

        *_opt_work_out = Some(opt_work.remaining);
        fallback_opt_storage.restore_live(0);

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
            ledger: RepairLedger::default(),
            edit_map: None,
            limits,
        };
        Evaluation {
            outcome: Outcome::Refuse(refused),
            report,
            policy: policy.clone(),
            _borrow: PhantomData,
        }
    }
}

pub(crate) fn apply_in_execution<'ws>(
    profile: &Profile,
    source: SourceHandle<'_>,
    execution: &mut Execution<'_>,
    workspace: Option<&'ws mut Workspace>,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
) -> Result<Evaluation<'ws>, ExecutionError> {
    execution.validate_handle(&source)?;
    let Some(ws) = workspace else {
        return Err(ExecutionError::InvalidSource);
    };
    Ok(apply_in_workspace(
        profile,
        source,
        execution,
        ws,
        requirements,
        options,
    ))
}

fn apply_in_direct<'a>(
    profile: &Profile,
    source: SourceHandle<'a>,
    execution: &mut Execution<'_>,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
) -> Evaluation<'a> {
    apply_in_shared(profile, source, execution, None, requirements, options)
}

fn apply_in_workspace<'ws>(
    profile: &Profile,
    source: SourceHandle<'_>,
    execution: &mut Execution<'_>,
    workspace: &'ws mut Workspace,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
) -> Evaluation<'ws> {
    apply_in_shared_ws(profile, source, execution, workspace, requirements, options)
}

fn apply_in_shared<'a>(
    profile: &Profile,
    source: SourceHandle<'a>,
    execution: &mut Execution<'_>,
    _unused: Option<&'a mut Workspace>,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
) -> Evaluation<'a> {
    let orig_id = source.id();
    let input = source.input();
    let orig_info = input.source_info(orig_id, SourceStage::Original);

    if execution.is_cancelled() {
        return incomplete_evaluation(
            Exhaustion::Cancelled,
            PolicyIdentity {
                edition: profile.edition,
                field: profile.field,
                policy_digest: None,
            },
            vec![orig_info],
            options,
        );
    }

    if !profile.is_core_policy() {
        return incomplete_evaluation(
            Exhaustion::Internal,
            PolicyIdentity {
                edition: profile.edition,
                field: profile.field,
                policy_digest: None,
            },
            vec![orig_info],
            options,
        );
    }

    let resolved = match profile.resolved_policy() {
        Ok(resolved) => resolved,
        Err(_) => {
            return incomplete_evaluation(
                Exhaustion::Internal,
                PolicyIdentity {
                    edition: profile.edition,
                    field: profile.field,
                    policy_digest: None,
                },
                vec![orig_info],
                options,
            );
        }
    };

    let policy = PolicyIdentity {
        edition: resolved.edition(),
        field: resolved.field_id(),
        policy_digest: Some(resolved.policy_digest()),
    };

    let Some(dec_id) = execution.alloc_source_id() else {
        return incomplete_evaluation(Exhaustion::WorkingStorage, policy, vec![orig_info], options);
    };
    let Some(out_id) = execution.alloc_source_id() else {
        return incomplete_evaluation(Exhaustion::WorkingStorage, policy, vec![orig_info], options);
    };
    let Some(refused_cand_id) = execution.alloc_source_id() else {
        return incomplete_evaluation(Exhaustion::WorkingStorage, policy, vec![orig_info], options);
    };

    let baseline_live = execution.persistent_live_bytes();
    let output_limit = usize::try_from(execution.remaining_output_bytes()).unwrap_or(usize::MAX);

    let decoded_ingress = {
        let mut work = execution.mandatory_work();
        let res = decode_ingress_tracked(
            input,
            profile.ingress,
            orig_id,
            dec_id,
            usize::MAX,
            output_limit,
            &mut work,
        );
        let rem = work.remaining;
        let ovr = work.exhaustion_override;
        execution.set_remaining_work(rem);
        match res {
            IngressDecode::Decoded(d) => d,
            IngressDecode::InvalidEncoding(failure) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                let consumed_signature = consumed_signature_on_invalid_encoding(
                    input,
                    profile.ingress,
                    failure,
                    orig_id,
                );
                return invalid_encoding_evaluation(failure, consumed_signature, orig_info, policy);
            }
            IngressDecode::Incomplete(resource) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(
                    ovr.unwrap_or_else(|| map_resource(resource)),
                    policy,
                    vec![orig_info],
                    options,
                );
            }
        }
    };

    let (decoded, ingress_map, consumed_signature) = decoded_ingress.into_parts();
    if let Cow::Owned(ref owned) = decoded
        && let Err(ex) =
            execution.charge_output_bytes(u64::try_from(owned.len()).unwrap_or(u64::MAX))
    {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        return incomplete_evaluation(ex, policy, vec![orig_info], options);
    }

    let dec_info = SourceInfo::new(
        dec_id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    let output_info = SourceInfo::new(
        out_id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );

    let Some(edit_map) = EditMap::with_ingress(ingress_map, output_info.clone()) else {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        return incomplete_evaluation(
            Exhaustion::Internal,
            policy,
            vec![orig_info, dec_info],
            options,
        );
    };

    let mut collector = ProvenanceCollector {
        edit_map,
        coalesced_replacements: Vec::new(),
        coalesced_replacements_cap: 0,
        ledger: None,
    };

    let mandatory_budget = execution
        .budget()
        .with_findings(0)
        .with_output_bytes(execution.remaining_output_bytes());
    let mut output_buf = String::new();
    let mut output_cap = 0usize;
    let mut temporary_buf = String::new();
    let mut temporary_cap = 0usize;
    let borrowed_source = match &decoded {
        Cow::Borrowed(text) => Some(*text),
        Cow::Owned(_) => None,
    };

    let rem_opt_work = execution.remaining_optional_work();
    let rem_opt_storage = execution.optional_storage_mut().remaining();
    let mut work = execution.mandatory_work();
    work.stop_on_deciding = true;

    let decoded_str: &str = decoded.as_ref();
    let run_res = profile.run_inner_tracked(
        ProfileInput::from(decoded_str),
        &mut output_buf,
        &mut output_cap,
        &mut temporary_buf,
        &mut temporary_cap,
        mandatory_budget,
        &mut work,
        false,
        decoded_str.len(),
        Some(&mut collector),
    );

    let (result, owned_candidate, mut work) = match run_res {
        Ok((result, candidate)) => {
            if matches!(candidate, crate::profile::Candidate::Changed) {
                let bytes = u64::try_from(output_buf.len()).unwrap_or(u64::MAX);
                if bytes > u64::try_from(output_limit).unwrap_or(u64::MAX) {
                    let rem = work.remaining;
                    execution.set_remaining_work(rem);
                    execution
                        .mandatory_storage_mut()
                        .restore_live(baseline_live);
                    return incomplete_evaluation(
                        Exhaustion::OutputBytes,
                        policy,
                        vec![orig_info, dec_info],
                        options,
                    );
                }
            }
            let owned = match take_candidate_owned(
                candidate,
                &mut output_buf,
                borrowed_source,
                &mut work,
            ) {
                Ok(owned) => owned,
                Err(err) => {
                    let ex = work.exhaustion_override.unwrap_or_else(|| map_error(err));
                    let rem = work.remaining;
                    execution.set_remaining_work(rem);
                    execution
                        .mandatory_storage_mut()
                        .restore_live(baseline_live);
                    return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
                }
            };
            (result, owned, work)
        }
        Err(err) => {
            let ex = work.exhaustion_override.unwrap_or_else(|| map_error(err));
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
        }
    };

    match result.verdict.clone() {
        crate::Verdict::Pass => {
            let Some(output_text) = owned_candidate else {
                let rem = work.remaining;
                execution.set_remaining_work(rem);
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            };
            let Some(ledger) = collector.ledger.take() else {
                let rem = work.remaining;
                execution.set_remaining_work(rem);
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            };

            let mandatory_edit_map = if requirements.require_edit_map() {
                if let Err(err) = work.charge(1) {
                    let ex = work.exhaustion_override.unwrap_or_else(|| map_error(err));
                    let rem = work.remaining;
                    execution.set_remaining_work(rem);
                    execution
                        .mandatory_storage_mut()
                        .restore_live(baseline_live);
                    return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
                }
                match collector
                    .edit_map
                    .try_clone_tracked(work.mandatory_storage.as_deref_mut())
                {
                    Ok(acc_map) => {
                        match collector
                            .edit_map
                            .try_clone_tracked(work.mandatory_storage.as_deref_mut())
                        {
                            Ok(rep_map) => Some((acc_map, rep_map)),
                            Err(sf) => {
                                let rem = work.remaining;
                                execution.set_remaining_work(rem);
                                execution
                                    .mandatory_storage_mut()
                                    .restore_live(baseline_live);
                                return incomplete_evaluation(
                                    map_storage_fail_ex(sf),
                                    policy,
                                    vec![orig_info, dec_info],
                                    options,
                                );
                            }
                        }
                    }
                    Err(sf) => {
                        let rem = work.remaining;
                        execution.set_remaining_work(rem);
                        execution
                            .mandatory_storage_mut()
                            .restore_live(baseline_live);
                        return incomplete_evaluation(
                            map_storage_fail_ex(sf),
                            policy,
                            vec![orig_info, dec_info],
                            options,
                        );
                    }
                }
            } else {
                None
            };

            let rem_work = work.remaining;
            execution.set_remaining_work(rem_work);

            if !ledger.is_empty()
                && let Err(ex) = execution
                    .charge_output_bytes(u64::try_from(output_text.len()).unwrap_or(u64::MAX))
            {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
            }

            let decoded_len = Offset::try_from(decoded.len()).unwrap_or(Offset::MAX);
            let output_len = Offset::try_from(output_text.len()).unwrap_or(Offset::MAX);
            if let Err(sf) = execution.commit_pass_provenance(
                dec_info.clone(),
                decoded_len,
                output_info.clone(),
                output_len,
                collector.edit_map,
            ) {
                let post_err_live = execution.persistent_live_bytes();
                execution
                    .mandatory_storage_mut()
                    .restore_live(post_err_live);
                return incomplete_evaluation(
                    map_storage_fail_ex(sf),
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            }
            let post_commit_live = execution.persistent_live_bytes();
            execution
                .mandatory_storage_mut()
                .restore_live(post_commit_live);

            let weak_id = execution.weak_identity();
            let req_edit_map = requirements.require_edit_map();
            let (mut opt_work, last_edit_map) = execution.optional_work_and_last_edit_map();
            let Some(committed_edit_map) = last_edit_map else {
                execution.optional_storage_mut().restore_live(0);
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            };
            let eval = profile.finish_pass_evaluation(
                &resolved,
                &policy,
                &decoded,
                output_text,
                ledger,
                consumed_signature,
                committed_edit_map,
                &result,
                orig_info,
                dec_info,
                output_info,
                options,
                req_edit_map,
                mandatory_edit_map,
                Some((out_id, weak_id)),
                &mut opt_work,
            );
            let opt_rem = opt_work.remaining;
            execution.set_remaining_optional_work(opt_rem);
            execution.optional_storage_mut().restore_live(0);
            eval
        }
        crate::Verdict::Refuse(refusal) => {
            let mut opt_work_left = None;
            let mut opt_storage_unused = None;
            let mut temp_opt_storage = StorageAccount::new(0);
            let eval = profile.finish_refusal_evaluation(
                refusal,
                &resolved,
                &policy,
                &decoded,
                owned_candidate,
                consumed_signature,
                &collector,
                &result,
                &mut work,
                orig_info,
                dec_info,
                refused_cand_id,
                options,
                output_limit,
                Some(rem_opt_work),
                Some(rem_opt_storage),
                &mut temp_opt_storage,
                &mut opt_work_left,
                &mut opt_storage_unused,
            );
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            if let Some(left) = opt_work_left {
                execution.set_remaining_optional_work(left);
            }
            execution
                .optional_storage_mut()
                .record_peak(temp_opt_storage.peak_bytes());
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            eval
        }
        crate::Verdict::Incomplete(resource) => {
            let ex = work
                .exhaustion_override
                .unwrap_or_else(|| map_resource(resource));
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options)
        }
        crate::Verdict::InvalidUtf8 => {
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            incomplete_evaluation(
                Exhaustion::Internal,
                policy,
                vec![orig_info, dec_info],
                options,
            )
        }
    }
}

fn apply_in_shared_ws<'ws>(
    profile: &Profile,
    source: SourceHandle<'_>,
    execution: &mut Execution<'_>,
    workspace: &'ws mut Workspace,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
) -> Evaluation<'ws> {
    let orig_id = source.id();
    let input = source.input();
    let orig_info = input.source_info(orig_id, SourceStage::Original);

    if execution.is_cancelled() {
        return incomplete_evaluation(
            Exhaustion::Cancelled,
            PolicyIdentity {
                edition: profile.edition,
                field: profile.field,
                policy_digest: None,
            },
            vec![orig_info],
            options,
        );
    }

    if !profile.is_core_policy() {
        return incomplete_evaluation(
            Exhaustion::Internal,
            PolicyIdentity {
                edition: profile.edition,
                field: profile.field,
                policy_digest: None,
            },
            vec![orig_info],
            options,
        );
    }

    let resolved = match profile.resolved_policy() {
        Ok(resolved) => resolved,
        Err(_) => {
            return incomplete_evaluation(
                Exhaustion::Internal,
                PolicyIdentity {
                    edition: profile.edition,
                    field: profile.field,
                    policy_digest: None,
                },
                vec![orig_info],
                options,
            );
        }
    };

    let policy = PolicyIdentity {
        edition: resolved.edition(),
        field: resolved.field_id(),
        policy_digest: Some(resolved.policy_digest()),
    };

    let Some(dec_id) = execution.alloc_source_id() else {
        return incomplete_evaluation(Exhaustion::WorkingStorage, policy, vec![orig_info], options);
    };
    let Some(out_id) = execution.alloc_source_id() else {
        return incomplete_evaluation(Exhaustion::WorkingStorage, policy, vec![orig_info], options);
    };
    let Some(refused_cand_id) = execution.alloc_source_id() else {
        return incomplete_evaluation(Exhaustion::WorkingStorage, policy, vec![orig_info], options);
    };

    workspace.reset();
    let baseline_live = execution.persistent_live_bytes();
    let ws_retained = workspace.retained_bytes();
    if execution
        .mandatory_storage_mut()
        .reserve(ws_retained)
        .is_err()
    {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        return incomplete_evaluation(Exhaustion::WorkingStorage, policy, vec![orig_info], options);
    }

    let output_limit = usize::try_from(execution.remaining_output_bytes()).unwrap_or(usize::MAX);

    let decoded_ingress = {
        let mut work = execution.mandatory_work();
        let res = decode_ingress_tracked(
            input,
            profile.ingress,
            orig_id,
            dec_id,
            usize::MAX,
            output_limit,
            &mut work,
        );
        let rem = work.remaining;
        let ovr = work.exhaustion_override;
        execution.set_remaining_work(rem);
        match res {
            IngressDecode::Decoded(d) => d,
            IngressDecode::InvalidEncoding(failure) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                let consumed_signature = consumed_signature_on_invalid_encoding(
                    input,
                    profile.ingress,
                    failure,
                    orig_id,
                );
                return invalid_encoding_evaluation(failure, consumed_signature, orig_info, policy);
            }
            IngressDecode::Incomplete(resource) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(
                    ovr.unwrap_or_else(|| map_resource(resource)),
                    policy,
                    vec![orig_info],
                    options,
                );
            }
        }
    };

    let (decoded, ingress_map, consumed_signature) = decoded_ingress.into_parts();
    if let Cow::Owned(ref owned) = decoded
        && let Err(ex) =
            execution.charge_output_bytes(u64::try_from(owned.len()).unwrap_or(u64::MAX))
    {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        return incomplete_evaluation(ex, policy, vec![orig_info], options);
    }

    let dec_info = SourceInfo::new(
        dec_id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    let output_info = SourceInfo::new(
        out_id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );

    let Some(edit_map) = EditMap::with_ingress(ingress_map, output_info.clone()) else {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        return incomplete_evaluation(
            Exhaustion::Internal,
            policy,
            vec![orig_info, dec_info],
            options,
        );
    };

    let mut collector = ProvenanceCollector {
        edit_map,
        coalesced_replacements: Vec::new(),
        coalesced_replacements_cap: 0,
        ledger: None,
    };

    let mandatory_budget = execution
        .budget()
        .with_findings(0)
        .with_output_bytes(execution.remaining_output_bytes());

    let rem_opt_work = execution.remaining_optional_work();
    let rem_opt_storage = execution.optional_storage_mut().remaining();
    let mut work = execution.mandatory_work();
    work.stop_on_deciding = true;

    let decoded_str: &str = decoded.as_ref();
    let run_res = profile.run_inner_tracked(
        ProfileInput::from(decoded_str),
        &mut workspace.output.inner,
        &mut workspace.output.requested_cap,
        &mut workspace.temporary.inner,
        &mut workspace.temporary.requested_cap,
        mandatory_budget,
        &mut work,
        false,
        decoded_str.len(),
        Some(&mut collector),
    );

    let (result, candidate_changed, candidate_unchanged_len) = match run_res {
        Ok((result, candidate)) => {
            let changed = matches!(candidate, crate::profile::Candidate::Changed);
            let unchanged_present = matches!(candidate, crate::profile::Candidate::Unchanged(_));
            (result, changed, unchanged_present)
        }
        Err(err) => {
            let ex = work.exhaustion_override.unwrap_or_else(|| map_error(err));
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
        }
    };

    match result.verdict.clone() {
        crate::Verdict::Pass => {
            if candidate_changed {
                let bytes = u64::try_from(workspace.output.inner.len()).unwrap_or(u64::MAX);
                if bytes > u64::try_from(output_limit).unwrap_or(u64::MAX) {
                    let rem = work.remaining;
                    execution.set_remaining_work(rem);
                    execution
                        .mandatory_storage_mut()
                        .restore_live(baseline_live);
                    return incomplete_evaluation(
                        Exhaustion::OutputBytes,
                        policy,
                        vec![orig_info, dec_info],
                        options,
                    );
                }
            } else if candidate_unchanged_len {
                workspace.output.inner.clear();
                if let Err(err) = work.push_str_tracked(
                    &mut workspace.output.inner,
                    &mut workspace.output.requested_cap,
                    decoded.as_ref(),
                ) {
                    let ex = work.exhaustion_override.unwrap_or_else(|| map_error(err));
                    let rem = work.remaining;
                    execution.set_remaining_work(rem);
                    execution
                        .mandatory_storage_mut()
                        .restore_live(baseline_live);
                    return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
                }
            } else {
                let rem = work.remaining;
                execution.set_remaining_work(rem);
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            }

            let Some(ledger) = collector.ledger.take() else {
                let rem = work.remaining;
                execution.set_remaining_work(rem);
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            };

            let mandatory_edit_map = if requirements.require_edit_map() {
                if let Err(err) = work.charge(1) {
                    let ex = work.exhaustion_override.unwrap_or_else(|| map_error(err));
                    let rem = work.remaining;
                    execution.set_remaining_work(rem);
                    execution
                        .mandatory_storage_mut()
                        .restore_live(baseline_live);
                    return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
                }
                match collector
                    .edit_map
                    .try_clone_tracked(work.mandatory_storage.as_deref_mut())
                {
                    Ok(acc_map) => {
                        match collector
                            .edit_map
                            .try_clone_tracked(work.mandatory_storage.as_deref_mut())
                        {
                            Ok(rep_map) => Some((acc_map, rep_map)),
                            Err(sf) => {
                                let rem = work.remaining;
                                execution.set_remaining_work(rem);
                                execution
                                    .mandatory_storage_mut()
                                    .restore_live(baseline_live);
                                return incomplete_evaluation(
                                    map_storage_fail_ex(sf),
                                    policy,
                                    vec![orig_info, dec_info],
                                    options,
                                );
                            }
                        }
                    }
                    Err(sf) => {
                        let rem = work.remaining;
                        execution.set_remaining_work(rem);
                        execution
                            .mandatory_storage_mut()
                            .restore_live(baseline_live);
                        return incomplete_evaluation(
                            map_storage_fail_ex(sf),
                            policy,
                            vec![orig_info, dec_info],
                            options,
                        );
                    }
                }
            } else {
                None
            };

            let rem_work = work.remaining;
            execution.set_remaining_work(rem_work);

            if !ledger.is_empty()
                && let Err(ex) = execution.charge_output_bytes(
                    u64::try_from(workspace.output.inner.len()).unwrap_or(u64::MAX),
                )
            {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options);
            }

            let decoded_len = Offset::try_from(decoded.len()).unwrap_or(Offset::MAX);
            let output_len = Offset::try_from(workspace.output.inner.len()).unwrap_or(Offset::MAX);
            if let Err(sf) = execution.commit_pass_provenance(
                dec_info.clone(),
                decoded_len,
                output_info.clone(),
                output_len,
                collector.edit_map,
            ) {
                let post_err_live = execution.persistent_live_bytes();
                execution
                    .mandatory_storage_mut()
                    .restore_live(post_err_live);
                return incomplete_evaluation(
                    map_storage_fail_ex(sf),
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            }
            let post_commit_live = execution.persistent_live_bytes();
            execution
                .mandatory_storage_mut()
                .restore_live(post_commit_live);

            let weak_id = execution.weak_identity();
            let req_edit_map = requirements.require_edit_map();
            let (mut opt_work, last_edit_map) = execution.optional_work_and_last_edit_map();
            let Some(committed_edit_map) = last_edit_map else {
                execution.optional_storage_mut().restore_live(0);
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    vec![orig_info, dec_info],
                    options,
                );
            };
            let output_text: Cow<'ws, str> = Cow::Borrowed(workspace.output.as_str());
            let eval = profile.finish_pass_evaluation(
                &resolved,
                &policy,
                &decoded,
                output_text,
                ledger,
                consumed_signature,
                committed_edit_map,
                &result,
                orig_info,
                dec_info,
                output_info,
                options,
                req_edit_map,
                mandatory_edit_map,
                Some((out_id, weak_id)),
                &mut opt_work,
            );
            let opt_rem = opt_work.remaining;
            execution.set_remaining_optional_work(opt_rem);
            execution.optional_storage_mut().restore_live(0);
            eval
        }
        crate::Verdict::Refuse(refusal) => {
            let owned_candidate: Option<Cow<'ws, str>> = if candidate_changed {
                Some(Cow::Borrowed(workspace.output.as_str()))
            } else {
                None
            };
            let mut opt_work_left = None;
            let mut opt_storage_unused = None;
            let mut temp_opt_storage = StorageAccount::new(0);
            let eval = profile.finish_refusal_evaluation(
                refusal,
                &resolved,
                &policy,
                &decoded,
                owned_candidate,
                consumed_signature,
                &collector,
                &result,
                &mut work,
                orig_info,
                dec_info,
                refused_cand_id,
                options,
                output_limit,
                Some(rem_opt_work),
                Some(rem_opt_storage),
                &mut temp_opt_storage,
                &mut opt_work_left,
                &mut opt_storage_unused,
            );
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            if let Some(left) = opt_work_left {
                execution.set_remaining_optional_work(left);
            }
            execution
                .optional_storage_mut()
                .record_peak(temp_opt_storage.peak_bytes());
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            eval
        }
        crate::Verdict::Incomplete(resource) => {
            let ex = work
                .exhaustion_override
                .unwrap_or_else(|| map_resource(resource));
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            incomplete_evaluation(ex, policy, vec![orig_info, dec_info], options)
        }
        crate::Verdict::InvalidUtf8 => {
            let rem = work.remaining;
            execution.set_remaining_work(rem);
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            incomplete_evaluation(
                Exhaustion::Internal,
                policy,
                vec![orig_info, dec_info],
                options,
            )
        }
    }
}

fn invalid_encoding_evaluation<'a>(
    failure: EncodingFailure,
    consumed_signature: Option<Span>,
    orig_info: SourceInfo,
    policy: PolicyIdentity,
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
        sources: vec![orig_info],
        findings: Vec::new(),
        omitted_findings: 0,
        observations: Vec::new(),
        omitted_observations: 0,
        ledger: RepairLedger::default(),
        edit_map: None,
        limits: Vec::new(),
    };
    Evaluation {
        outcome: Outcome::Refuse(refused),
        report,
        policy,
        _borrow: PhantomData,
    }
}

fn map_storage_fail_ex(sf: StorageFail) -> Exhaustion {
    match sf {
        StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
        StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
    }
}

fn map_resource(resource: Resource) -> Exhaustion {
    match resource {
        Resource::InputBytes => Exhaustion::InputBytes,
        Resource::OutputBytes => Exhaustion::OutputBytes,
        Resource::Work => Exhaustion::Work,
    }
}

fn map_error(error: Error) -> Exhaustion {
    match error {
        Error::Exhausted(resource) => map_resource(resource),
        _ => Exhaustion::Internal,
    }
}

fn incomplete_evaluation<'a>(
    exhaustion: Exhaustion,
    policy: PolicyIdentity,
    sources: Vec<SourceInfo>,
    options: &ReportOptions,
) -> Evaluation<'a> {
    let report = Report {
        counts_state: if options.counts {
            SectionState::Incomplete(exhaustion)
        } else {
            SectionState::Omitted
        },
        findings_state: if options.findings > 0 {
            SectionState::Incomplete(exhaustion)
        } else {
            SectionState::Omitted
        },
        observations_state: if options.observations > 0 {
            SectionState::Incomplete(exhaustion)
        } else {
            SectionState::Omitted
        },
        edit_map_state: if options.edit_map {
            SectionState::Incomplete(exhaustion)
        } else {
            SectionState::Omitted
        },
        input_counts: None,
        candidate_counts: None,
        output_counts: None,
        sources,
        findings: Vec::new(),
        omitted_findings: 0,
        observations: Vec::new(),
        omitted_observations: 0,
        ledger: RepairLedger::default(),
        edit_map: None,
        limits: Vec::new(),
    };
    Evaluation {
        outcome: Outcome::Incomplete(exhaustion),
        report,
        policy,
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
    work: &mut Work<'_>,
) -> Result<Attribution, Exhaustion> {
    let (Ok(start), Ok(end)) = (Offset::try_from(span.start), Offset::try_from(span.end)) else {
        return Err(Exhaustion::Internal);
    };
    let (mut meter, storage) = work.split_meter_and_storage();
    match edit_map.try_attribute_pass_range_tracked(pass_idx, start, end, &mut meter, storage) {
        Ok(attr) => Ok(attr),
        Err(SpanComputeError::Meter(err)) => {
            Err(work.exhaustion_override.unwrap_or_else(|| map_error(err)))
        }
        Err(SpanComputeError::AllocationFailed) => Err(Exhaustion::AllocationFailed),
        Err(SpanComputeError::WorkingStorage) => Err(Exhaustion::WorkingStorage),
    }
}

fn attribute_decoded_ranges(
    edit_map: &EditMap,
    ranges: &[Range<usize>],
    work: &mut Work<'_>,
) -> Result<Attribution, Exhaustion> {
    let mut exact_spans = crate::execution::TrackedVec::<Span>::new();
    let mut approximate = false;
    for r in ranges {
        let (Ok(start), Ok(end)) = (Offset::try_from(r.start), Offset::try_from(r.end)) else {
            exact_spans.release(work.mandatory_storage.as_deref_mut());
            return Ok(Attribution::Unavailable);
        };
        match edit_map.attribute_decoded_range(start, end) {
            Attribution::Exact(span) => {
                if let Err(sf) = exact_spans.try_push(span, work.mandatory_storage.as_deref_mut()) {
                    exact_spans.release(work.mandatory_storage.as_deref_mut());
                    return Err(map_storage_fail_ex(sf));
                }
            }
            Attribution::Covering(span) => {
                approximate = true;
                if let Err(sf) = exact_spans.try_push(span, work.mandatory_storage.as_deref_mut()) {
                    exact_spans.release(work.mandatory_storage.as_deref_mut());
                    return Err(map_storage_fail_ex(sf));
                }
            }
            Attribution::Disjoint(set) => {
                for &span in set.spans() {
                    if let Err(sf) =
                        exact_spans.try_push(span, work.mandatory_storage.as_deref_mut())
                    {
                        exact_spans.release(work.mandatory_storage.as_deref_mut());
                        return Err(map_storage_fail_ex(sf));
                    }
                }
            }
            Attribution::Inserted(_) | Attribution::Unavailable => {
                exact_spans.release(work.mandatory_storage.as_deref_mut());
                return Ok(Attribution::Unavailable);
            }
        }
    }
    if exact_spans.as_slice().is_empty() {
        exact_spans.release(work.mandatory_storage.as_deref_mut());
        return Ok(Attribution::Unavailable);
    }
    exact_spans.inner.sort_by_key(|s| (s.start(), s.end()));
    let mut merged = crate::execution::TrackedVec::<Span>::new();
    for span in exact_spans.as_slice().iter().copied() {
        if let Some(last) = merged.as_slice().last().copied()
            && span.start() <= last.end()
            && let Some(combined) =
                Span::new(last.source(), last.start(), last.end().max(span.end()))
            && let Some(slot) = merged.inner.last_mut()
        {
            *slot = combined;
            continue;
        }
        if let Err(sf) = merged.try_push(span, work.mandatory_storage.as_deref_mut()) {
            merged.release(work.mandatory_storage.as_deref_mut());
            exact_spans.release(work.mandatory_storage.as_deref_mut());
            return Err(map_storage_fail_ex(sf));
        }
    }
    exact_spans.release(work.mandatory_storage.as_deref_mut());
    if approximate {
        let first = merged.as_slice().first().copied();
        let last = merged.as_slice().last().copied();
        merged.release(work.mandatory_storage.as_deref_mut());
        let (Some(first), Some(last)) = (first, last) else {
            return Ok(Attribution::Unavailable);
        };
        return Ok(Span::new(first.source(), first.start(), last.end())
            .map_or(Attribution::Unavailable, Attribution::Covering));
    }
    if merged.as_slice().len() == 1 {
        let first = merged.as_slice().first().copied();
        merged.release(work.mandatory_storage.as_deref_mut());
        return Ok(first.map_or(Attribution::Unavailable, Attribution::Exact));
    }
    if let Some(set) = SpanSet::new(std::mem::take(&mut merged.inner)) {
        Ok(Attribution::Disjoint(set))
    } else {
        merged.release(work.mandatory_storage.as_deref_mut());
        Ok(Attribution::Unavailable)
    }
}

fn whole_output_attribution(edit_map: &EditMap, output_bytes: usize) -> Attribution {
    let Ok(end) = Offset::try_from(output_bytes) else {
        return Attribution::Unavailable;
    };
    if end > edit_map.output_len() {
        return Span::new(
            edit_map.original_source().id(),
            0,
            edit_map.ingress().original_len(),
        )
        .map_or(Attribution::Unavailable, Attribution::Covering);
    }
    let attr = edit_map.attribute_output_range(0, end);
    if matches!(attr, Attribution::Unavailable) {
        Span::new(
            edit_map.original_source().id(),
            0,
            edit_map.ingress().original_len(),
        )
        .map_or(Attribution::Unavailable, Attribution::Covering)
    } else {
        attr
    }
}

fn measure_str(edition: Edition, text: &str, work: &mut Work<'_>) -> Result<Counts, Exhaustion> {
    let mut meter = Meter::for_edition(edition);
    meter
        .run(text, work)
        .map_err(|err| work.exhaustion_override.unwrap_or_else(|| map_error(err)))?;
    Ok(meter.counts)
}

fn reconstruct_stage_text<'a>(
    decoded: &str,
    collector: &ProvenanceCollector,
    resolved: &ResolvedPolicy,
    exclude_non_nfc: bool,
    work: &mut Work<'_>,
) -> Option<Cow<'a, str>> {
    let passes = collector.edit_map.passes();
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
        return None;
    }

    let coalesced = {
        let (mut meter, storage) = work.split_meter_and_storage();
        collector
            .edit_map
            .compute_surviving_spans_tracked(&mut meter, storage)
            .ok()?
    };
    let mut records = Vec::new();
    let mut records_cap = 0usize;
    let mut repl_iter = collector.coalesced_replacements.iter().flatten();
    for rec in coalesced {
        let repl = repl_iter.next()?;
        if rec.pass_index() >= keep_passes {
            continue;
        }
        let start = usize::try_from(rec.pass_input().start).ok()?;
        let end = usize::try_from(rec.pass_input().end).ok()?;
        let mut owned_repl = String::new();
        let mut owned_repl_cap = 0usize;
        work.push_str_tracked(&mut owned_repl, &mut owned_repl_cap, repl)
            .ok()?;
        let record = RepairRecord::new(
            rec.rule(),
            start..end,
            owned_repl,
            rec.attribution().clone(),
            rec.surviving(),
        )?;
        work.push_tracked(&mut records, &mut records_cap, record)
            .ok()?;
    }
    let ledger = RepairLedger::from_records(records);
    let replayed = ledger.replay(decoded, resolved).ok()?;
    let bytes = u64::try_from(replayed.len()).ok()?;
    if let Some(storage) = work.mandatory_storage.as_deref_mut()
        && storage.reserve(bytes).is_err()
    {
        return None;
    }
    Some(Cow::Owned(replayed))
}

fn compute_pass_counts(
    edition: Edition,
    decoded: &str,
    output: &str,
    ledger: &RepairLedger,
    resolved: &ResolvedPolicy,
    work: &mut Work<'_>,
) -> (Option<Counts>, Option<Counts>, Option<Counts>, SectionState) {
    let input_counts = match measure_str(edition, decoded, work) {
        Ok(counts) => counts,
        Err(ex) => return (None, None, None, SectionState::Incomplete(ex)),
    };
    let output_counts = if ledger.is_empty() {
        input_counts
    } else {
        match measure_str(edition, output, work) {
            Ok(counts) => counts,
            Err(ex) => return (Some(input_counts), None, None, SectionState::Incomplete(ex)),
        }
    };
    let has_nfc = ledger
        .records()
        .iter()
        .any(|r| r.rule() == RuleId::NON_NFC_V1);
    let candidate_counts = if !has_nfc {
        output_counts
    } else {
        let mut non_nfc = Vec::new();
        let mut non_nfc_cap = 0usize;
        for r in ledger
            .records()
            .iter()
            .filter(|r| r.rule() != RuleId::NON_NFC_V1)
        {
            if work
                .push_tracked(&mut non_nfc, &mut non_nfc_cap, r.clone())
                .is_err()
            {
                let ex = work
                    .exhaustion_override
                    .unwrap_or(Exhaustion::WorkingStorage);
                return (
                    Some(input_counts),
                    None,
                    Some(output_counts),
                    SectionState::Incomplete(ex),
                );
            }
        }
        if non_nfc.is_empty() {
            input_counts
        } else {
            let pre_nfc_ledger = RepairLedger::from_records(non_nfc);
            match pre_nfc_ledger.replay(decoded, resolved) {
                Ok(pre_nfc) => {
                    let bytes = u64::try_from(pre_nfc.len()).unwrap_or(u64::MAX);
                    if let Some(storage) = work.mandatory_storage.as_deref_mut()
                        && storage.reserve(bytes).is_err()
                    {
                        return (
                            Some(input_counts),
                            None,
                            Some(output_counts),
                            SectionState::Incomplete(Exhaustion::WorkingStorage),
                        );
                    }
                    let res = measure_str(edition, &pre_nfc, work);
                    if let Some(storage) = work.mandatory_storage.as_deref_mut() {
                        storage.release(bytes);
                    }
                    match res {
                        Ok(counts) => counts,
                        Err(ex) => {
                            return (
                                Some(input_counts),
                                None,
                                Some(output_counts),
                                SectionState::Incomplete(ex),
                            );
                        }
                    }
                }
                Err(_) => {
                    return (
                        Some(input_counts),
                        None,
                        Some(output_counts),
                        SectionState::Incomplete(Exhaustion::Internal),
                    );
                }
            }
        }
    };
    (
        Some(input_counts),
        Some(candidate_counts),
        Some(output_counts),
        SectionState::Complete,
    )
}

#[allow(clippy::too_many_arguments)]
fn compute_refuse_counts(
    edition: Edition,
    decoded: &str,
    candidate_text: Option<&str>,
    stage: Option<DecidingStage>,
    reason: &RefusalReason,
    collector: &ProvenanceCollector,
    resolved: &ResolvedPolicy,
    mandatory_counts: Option<Counts>,
    work: &mut Work<'_>,
) -> (Option<Counts>, Option<Counts>, Option<Counts>, SectionState) {
    let input_counts = match measure_str(edition, decoded, work) {
        Ok(counts) => counts,
        Err(ex) => return (None, None, None, SectionState::Incomplete(ex)),
    };

    if matches!(
        reason,
        RefusalReason::RepairConflict {
            cause: RepairConflictCause::ChangesGraphemeSegmentation
                | RepairConflictCause::SplitsGrapheme,
            ..
        }
    ) {
        return (Some(input_counts), None, None, SectionState::Complete);
    }

    if stage == Some(DecidingStage::Candidate) {
        let cand_counts = if collector.edit_map.passes().is_empty() {
            Some(input_counts)
        } else if let Some(cand) = candidate_text {
            match measure_str(edition, cand, work) {
                Ok(counts) => Some(counts),
                Err(ex) => {
                    return (Some(input_counts), None, None, SectionState::Incomplete(ex));
                }
            }
        } else {
            None
        };
        return (
            Some(input_counts),
            cand_counts,
            None,
            SectionState::Complete,
        );
    }

    let output_counts = if let Some(counts) = mandatory_counts {
        Some(counts)
    } else if collector.edit_map.passes().is_empty() {
        Some(input_counts)
    } else if let Some(cand) = candidate_text {
        match measure_str(edition, cand, work) {
            Ok(counts) => Some(counts),
            Err(ex) => {
                return (Some(input_counts), None, None, SectionState::Incomplete(ex));
            }
        }
    } else {
        None
    };

    let passes = collector.edit_map.passes();
    let has_nfc = passes
        .last()
        .is_some_and(|p| p.rule() == RuleId::NON_NFC_V1);
    let candidate_counts = if !has_nfc {
        output_counts
    } else if passes.len() == 1 {
        Some(input_counts)
    } else if let Some(pre_nfc) = reconstruct_stage_text(decoded, collector, resolved, true, work) {
        match measure_str(edition, &pre_nfc, work) {
            Ok(counts) => Some(counts),
            Err(ex) => {
                return (
                    Some(input_counts),
                    None,
                    output_counts,
                    SectionState::Incomplete(ex),
                );
            }
        }
    } else {
        None
    };

    (
        Some(input_counts),
        candidate_counts,
        output_counts,
        SectionState::Complete,
    )
}

#[allow(clippy::too_many_arguments)]
fn collect_policy_findings(
    edition: Edition,
    selected: Rules,
    packs: Option<&crate::PackSet>,
    stage_text: &str,
    pass_idx: usize,
    edit_map: &EditMap,
    cap: usize,
    work: &mut Work<'_>,
) -> (Vec<PolicyFinding>, SectionState, usize) {
    let mut findings = Vec::new();
    let mut findings_cap = 0usize;
    let mut omitted = 0usize;
    let mut state = SectionState::Complete;

    for rule in selected.iter() {
        let mut emit =
            |span: Option<Range<usize>>, kind: Kind, matched: Option<Rule>, work: &mut Work<'_>| {
                let (Some(span), Some(matched_rule)) = (span, matched) else {
                    return Ok(());
                };
                if findings.len() >= cap {
                    omitted += 1;
                    return Ok(());
                }
                let matcher = if matched_rule == Rule::Repertoire {
                    PolicyMatcher::Repertoire
                } else {
                    let Some(rule_id) = matched_rule.as_rule_id() else {
                        return Err(Error::Internal);
                    };
                    PolicyMatcher::Rule(rule_id)
                };
                let attribution = match attribute_pass_span(edit_map, pass_idx, &span, work) {
                    Ok(attr) => attr,
                    Err(ex) => {
                        state = SectionState::Incomplete(ex);
                        Attribution::Unavailable
                    }
                };
                work.push_tracked(
                    &mut findings,
                    &mut findings_cap,
                    PolicyFinding {
                        matcher,
                        kind,
                        attribution,
                    },
                )?;
                Ok(())
            };

        let res = if rule == Rule::Repertoire {
            let Some(packs) = packs else {
                return (
                    findings,
                    SectionState::Incomplete(Exhaustion::Internal),
                    omitted,
                );
            };
            crate::profile::repertoire::matches(
                edition,
                packs,
                stage_text,
                work,
                |span, kind, work| emit(span, kind, Some(rule), work),
            )
        } else {
            scan::rules_for_edition(edition, stage_text, true, Some(rule.into()), work, emit)
        };

        if let Err(err) = res {
            let ex = work
                .exhaustion_override
                .take()
                .unwrap_or_else(|| map_error(err));
            return (findings, SectionState::Incomplete(ex), omitted);
        }
    }

    (findings, state, omitted)
}

fn collect_observations(
    edition: Edition,
    decoded: &str,
    edit_map: &EditMap,
    cap: usize,
    work: &mut Work<'_>,
) -> (Vec<TextObservation>, SectionState, usize) {
    let mut observations = Vec::new();
    let mut observations_cap = 0usize;
    let mut omitted = 0usize;
    let mut chars = decoded.char_indices();

    loop {
        let (offset, scalar) = match work.next_char_index(&mut chars) {
            Ok(Some(pair)) => pair,
            Ok(None) => break,
            Err(err) => {
                let ex = work
                    .exhaustion_override
                    .take()
                    .unwrap_or_else(|| map_error(err));
                return (observations, SectionState::Incomplete(ex), omitted);
            }
        };
        let classes = Classes::for_edition(edition, scalar);
        if classes.is_empty() {
            continue;
        }
        if observations.len() >= cap {
            omitted += 1;
            continue;
        }
        let Ok(start) = Offset::try_from(offset) else {
            return (
                observations,
                SectionState::Incomplete(Exhaustion::Internal),
                omitted,
            );
        };
        let Ok(end) = Offset::try_from(offset + scalar.len_utf8()) else {
            return (
                observations,
                SectionState::Incomplete(Exhaustion::Internal),
                omitted,
            );
        };
        let attribution = edit_map.attribute_decoded_range(start, end);
        if work
            .push_tracked(
                &mut observations,
                &mut observations_cap,
                TextObservation {
                    kind: Kind::Scalar { scalar, classes },
                    scalar: Some(scalar),
                    classes,
                    attribution,
                },
            )
            .is_err()
        {
            let ex = work
                .exhaustion_override
                .take()
                .unwrap_or(Exhaustion::AllocationFailed);
            return (observations, SectionState::Incomplete(ex), omitted);
        }
    }

    (observations, SectionState::Complete, omitted)
}

fn build_limit_reports(
    resolved: &ResolvedPolicy,
    result: &crate::ProfileResult<'_>,
    counts: Option<Counts>,
    output_bytes: Option<usize>,
) -> Vec<LimitReport> {
    let mut reports = Vec::new();
    for unit in Unit::ALL {
        let bounds = resolved.limits().get(unit);
        if bounds.min.is_none() && bounds.max.is_none() {
            continue;
        }
        let actual = counts
            .map(|c| unit.count(c))
            .or_else(|| (unit == Unit::Bytes).then_some(output_bytes).flatten())
            .and_then(|v| u64::try_from(v).ok());

        let fit_boundary = match (bounds.max, actual) {
            (None, _) => FitBoundary::Unavailable,
            (Some(_), None) => FitBoundary::Unavailable,
            (Some(max), Some(act)) if act <= max => output_bytes
                .and_then(|b| Offset::try_from(b).ok())
                .map_or(FitBoundary::Unavailable, FitBoundary::FitsThrough),
            (Some(max), Some(_)) => {
                if let Some(entry) = result
                    .exceeded_limits
                    .iter()
                    .find(|entry| entry.length == Length::Unit(unit))
                {
                    match result.boundary_status(entry) {
                        Boundary::Fits => FitBoundary::FitsThrough(
                            Offset::try_from(entry.last_boundary).unwrap_or(Offset::MAX),
                        ),
                        Boundary::NoFit => FitBoundary::NoFit,
                        Boundary::Unavailable => FitBoundary::Unavailable,
                    }
                } else if max == 0 && result.unavailable_limit_count().is_none() {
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
