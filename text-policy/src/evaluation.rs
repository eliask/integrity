//! Infallible `core@1` evaluation, refusal, measurement, and report types.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;

use bounded_unicode::{Edition, grapheme};

use crate::accounting::{Accounting, MatchControl, WorkMeter, require_output_bytes};
use crate::execution::{
    AdmissionRequirements, Execution, ExecutionError, ExecutionUsage, SourceHandle, StorageAccount,
    TrackedString, TrackedVec, WeakIdentity, Workspace, input_byte_len, merge_spans_to_attribution,
};
use crate::ingress::{TrackedIngressDecode, decode_ingress_tracked};
use crate::ledger::replay_entries_tracked;
use crate::location::{SourceList, SpanComputeError};
use crate::profile::{RepairConflictCause, rewrite};
use crate::trace::{
    EvaluationObserver, RuleEventKind, RuleTraceEvent, SemanticStage, SnapshotKind,
    StageCompletion, StageDecidingRole, StageDisposition, StageEstablishment,
    StageObservationRecord, StageResult,
};
use crate::{
    Attribution, BomMode, Budget, Classes, Counts, EditMap, EditPass, EncodingFailure, FieldId,
    FindingKind, IngressConfig, Input, Offset, OffsetUnit, PolicyMatcher, Profile, RepairLedger,
    RepairRecord, ResolvedPolicy, RuleId, SourceEncoding, SourceId, SourceInfo, SourceStage, Span,
    Unit, scan,
};

const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
const DECODED_SOURCE: SourceId = SourceId::new(2);
const OUTPUT_SOURCE: SourceId = SourceId::new(3);
const REFUSED_CANDIDATE_SOURCE: SourceId = SourceId::new(4);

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

    /// Coalesced repair ledger (empty unless repairs occurred on a passing evaluation).
    pub fn ledger(&self) -> &RepairLedger {
        static EMPTY_LEDGER: RepairLedger = RepairLedger::new(Vec::new());
        match &self.outcome {
            Outcome::Pass(accepted) => accepted.ledger(),
            Outcome::Refuse(_) | Outcome::Incomplete(_) => &EMPTY_LEDGER,
        }
    }

    /// Convert any borrowed input slices into owned storage fallibly without cloning reports.
    pub fn try_into_owned(self) -> Result<Evaluation<'static>, Exhaustion> {
        let outcome = match self.outcome {
            Outcome::Pass(accepted) => Outcome::Pass(accepted.try_into_owned()?),
            Outcome::Refuse(refused) => Outcome::Refuse(refused.try_into_owned()?),
            Outcome::Incomplete(ex) => Outcome::Incomplete(ex),
        };
        Ok(Evaluation {
            outcome,
            report: self.report,
            policy: self.policy,
            _borrow: PhantomData,
        })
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
    /// via [`Profile::evaluate_in`] or [`Profile::evaluate_into`].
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

    fn try_into_owned(self) -> Result<Accepted<'static>, Exhaustion> {
        Ok(Accepted {
            text: try_cow_into_owned(self.text)?,
            policy: self.policy,
            ledger: self.ledger,
            edit_map: self.edit_map,
            consumed_signature: self.consumed_signature,
            source_id: self.source_id,
            execution_identity: self.execution_identity,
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

    fn try_into_owned(self) -> Result<Refused<'static>, Exhaustion> {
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

fn try_cow_into_owned(cow: Cow<'_, str>) -> Result<Cow<'static, str>, Exhaustion> {
    match cow {
        Cow::Owned(owned) => Ok(Cow::Owned(owned)),
        Cow::Borrowed(borrowed) => {
            let mut owned = String::new();
            owned
                .try_reserve_exact(borrowed.len())
                .map_err(|_| Exhaustion::AllocationFailed)?;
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
                if let FindingKind::Scalar { scalar, .. } = kind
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// A budget ran out before the section finished, so further entries may exist uncounted.
    Incomplete(Exhaustion),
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

    /// Lowercase identifier for reports: `complete`, `truncated`, `incomplete` or `omitted`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Truncated => "truncated",
            Self::Incomplete(_) => "incomplete",
            Self::Omitted => "omitted",
        }
    }

    /// The state of a section that stopped in `state` after leaving out `omitted` entries.
    const fn after_cap(state: Self, omitted: usize) -> Self {
        match state {
            Self::Complete => Self::finished(omitted),
            other => other,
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

    /// Retain [`EditMap`] on [`Accepted::edit_map`] and [`Report::edit_map`].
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
    edit_map: Option<EditMap>,
    limits: LimitList,
    usage: ExecutionUsage,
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

    /// Correspondence edit map when enabled via [`ReportOptions::edit_map`] on a pass.
    pub const fn edit_map(&self) -> Option<&EditMap> {
        self.edit_map.as_ref()
    }

    /// Per-unit limit reports for all configured bounds.
    pub fn limits(&self) -> &[LimitReport] {
        self.limits.as_slice()
    }

    /// Resource usage observed during this evaluation.
    pub const fn usage(&self) -> ExecutionUsage {
        self.usage
    }
}

/// Exhaustive outcome of infallible [`measure_input`] and [`inspect_input`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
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
    sources: SourceList,
    consumed_signature: Option<Span>,
    usage: ExecutionUsage,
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

    /// Resource usage observed during this measurement or inspection.
    pub const fn usage(&self) -> ExecutionUsage {
        self.usage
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
    let mut acct = Accounting::new(
        WorkMeter::with_cancel(budget.work(), None),
        Some(&mut mandatory_storage),
    );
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
        budget.input_bytes(),
        budget.output_bytes(),
        &mut acct,
    ) {
        TrackedIngressDecode::Decoded(decoded) => decoded,
        TrackedIngressDecode::InvalidEncoding(failure) => {
            return MeasureOutcome::InvalidEncoding(failure);
        }
        TrackedIngressDecode::Incomplete(ex) => return MeasureOutcome::Incomplete(ex),
    };

    let (text, ingress_map, consumed_signature) = decoded.into_parts();
    let input_bytes = input_byte_len(input).unwrap_or(0);
    let output_bytes = match text {
        Cow::Owned(ref owned) => u64::try_from(owned.len()).unwrap_or(u64::MAX),
        Cow::Borrowed(_) => 0,
    };
    let (counts, counts_state) = if options.counts {
        match measure_str(edition, &text, &mut acct.work) {
            Ok(counts) => (Some(counts), SectionState::Complete),
            Err(ex) => return MeasureOutcome::Incomplete(ex),
        }
    } else {
        (None, SectionState::Omitted)
    };

    let mandatory_work_spent = acct.work.spent();
    let remaining_mandatory_work = acct.work.remaining();
    let remaining_mandatory_storage = mandatory_storage.remaining();
    let opt_work_limit = budget.optional_work().unwrap_or(remaining_mandatory_work);
    let opt_storage_limit = budget
        .optional_storage_bytes()
        .unwrap_or(remaining_mandatory_storage);
    let mut opt_storage = StorageAccount::new(opt_storage_limit);
    let mut opt_acct = Accounting::new(
        WorkMeter::with_cancel(opt_work_limit, None),
        Some(&mut opt_storage),
    );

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
                options.exclude_plain_ascii_whitespace,
                &mut opt_acct,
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

    let usage = ExecutionUsage {
        input_bytes,
        output_bytes,
        work: mandatory_work_spent,
        optional_work: opt_acct.work.spent(),
        live_working_storage_bytes: 0,
        peak_working_storage_bytes: mandatory_storage.peak_bytes(),
        live_optional_storage_bytes: 0,
        peak_optional_storage_bytes: opt_storage.peak_bytes(),
    };

    MeasureOutcome::Complete(MeasureReport {
        edition,
        counts,
        counts_state,
        observations,
        observations_state,
        omitted_observations,
        sources: SourceList::from_2(orig_info, dec_info),
        consumed_signature,
        usage,
    })
}

pub(crate) fn inspect_in_execution(
    source: SourceHandle<'_>,
    edition: Edition,
    execution: &mut Execution<'_>,
    options: &ReportOptions,
    mandatory_counts: bool,
) -> Result<MeasureOutcome, ExecutionError> {
    execution.validate_handle(&source)?;
    if execution.is_cancelled() {
        return Ok(MeasureOutcome::Incomplete(Exhaustion::Cancelled));
    }

    let usage_before = execution.usage();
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

    let output_limit = execution.remaining_output_bytes();
    let decoded = {
        let mut acct = execution.mandatory_accounting();
        let res = decode_ingress_tracked(
            input,
            IngressConfig::default(),
            orig_id,
            dec_id,
            u64::MAX,
            output_limit,
            &mut acct,
        );
        let rem = acct.work.remaining();
        execution.set_remaining_work(rem);
        match res {
            TrackedIngressDecode::Decoded(d) => d,
            TrackedIngressDecode::InvalidEncoding(failure) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return Ok(MeasureOutcome::InvalidEncoding(failure));
            }
            TrackedIngressDecode::Incomplete(ex) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return Ok(MeasureOutcome::Incomplete(ex));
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

    let (counts, counts_state) = if mandatory_counts {
        let mut acct = execution.mandatory_accounting();
        let res = measure_str(edition, &text, &mut acct.work);
        let rem = acct.work.remaining();
        execution.set_remaining_work(rem);
        match res {
            Ok(counts) => (Some(counts), SectionState::Complete),
            Err(ex) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                return Ok(MeasureOutcome::Incomplete(ex));
            }
        }
    } else if options.counts {
        let mut opt_acct = execution.optional_accounting();
        let res = measure_str(edition, &text, &mut opt_acct.work);
        let opt_rem = opt_acct.work.remaining();
        execution.set_remaining_optional_work(opt_rem);
        match res {
            Ok(counts) => (Some(counts), SectionState::Complete),
            Err(ex) => (None, SectionState::Incomplete(ex)),
        }
    } else {
        (None, SectionState::Omitted)
    };

    execution
        .mandatory_storage_mut()
        .restore_live(baseline_live);

    let (observations, observations_state, omitted_observations) = if options.observations > 0 {
        if let Some(edit_map) = EditMap::with_ingress(ingress_map, output_info) {
            let mut opt_acct = execution.optional_accounting();
            let res = collect_observations(
                edition,
                &text,
                &edit_map,
                options.observations,
                options.exclude_plain_ascii_whitespace,
                &mut opt_acct,
            );
            let opt_rem = opt_acct.work.remaining();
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

    let usage = usage_delta(usage_before, execution.usage());

    Ok(MeasureOutcome::Complete(MeasureReport {
        edition,
        counts,
        counts_state,
        observations,
        observations_state,
        omitted_observations,
        sources: SourceList::from_2(orig_info, dec_info),
        consumed_signature,
        usage,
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
        let res = self
            .edit_map
            .visit_coalesced_spans_tracked(
                &mut acct.work,
                acct.storage.as_deref_mut(),
                |pass_idx, rule, pass_input, pass_output, attribution, surviving, work, storage| {
                    work.charge_u64(1).map_err(SpanComputeError::Meter)?;
                    if pass_idx != cur_pass_idx {
                        cur_pass_idx = pass_idx;
                        arena_cursor = 0;
                    }
                    let pass_repl = replacements
                        .get(pass_idx)
                        .ok_or(SpanComputeError::Meter(Exhaustion::Internal))?;
                    let repl_len = pass_output
                        .end
                        .checked_sub(pass_output.start)
                        .and_then(|len| usize::try_from(len).ok())
                        .ok_or(SpanComputeError::Meter(Exhaustion::Internal))?;
                    let repl_str = pass_repl
                        .slice_for_len(&mut arena_cursor, repl_len)
                        .ok_or(SpanComputeError::Meter(Exhaustion::Internal))?;
                    let (Ok(start), Ok(end)) = (
                        usize::try_from(pass_input.start),
                        usize::try_from(pass_input.end),
                    ) else {
                        return Err(SpanComputeError::Meter(Exhaustion::Internal));
                    };
                    let record = RepairRecord::try_new_tracked(
                        rule,
                        start..end,
                        repl_str,
                        attribution,
                        surviving,
                        storage,
                    )
                    .map_err(SpanComputeError::Meter)?;
                    records.push(record);
                    Ok(())
                },
            )
            .map_err(map_span_compute_err);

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
            boundaries: grapheme::Boundaries::for_edition(edition),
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
        let mut deciding: Option<DecidingMax> = self.max_limits[Unit::Bytes as usize]
            .filter(|&max| total_bytes > max)
            .map(|max| DecidingMax {
                unit: Unit::Bytes,
                max,
                over_by: total_bytes - max,
                fit_boundary: bytes_fit_boundary(text, max),
            });
        let mut decided_attr = if deciding.is_some() {
            Some(whole_output_attribution_tracked(
                edit_map, cand_bytes, acct,
            )?)
        } else {
            None
        };

        if !needs_counts {
            if let Some(d) = deciding {
                let mut exceeded = [None; 4];
                exceeded[Unit::Bytes as usize] = Some(MaxLimitViolation {
                    unit: d.unit,
                    max: d.max,
                    over_by: d.over_by,
                    fit_boundary: d.fit_boundary,
                });
                let attribution = match decided_attr {
                    Some(attr) => attr,
                    None => whole_output_attribution_tracked(edit_map, cand_bytes, acct)?,
                };
                return Ok(LimitOutcome::RefuseMax {
                    deciding: d,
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

        let mut chars = text.char_indices();
        loop {
            let next = match acct.work.next_char_index(&mut chars) {
                Ok(pair) => pair,
                Err(ex) => {
                    if ex != Exhaustion::Cancelled
                        && let Some(d) = deciding
                        && let Some(attribution) = decided_attr
                    {
                        let mut exceeded = [None; 4];
                        exceeded[d.unit as usize] = Some(MaxLimitViolation {
                            unit: d.unit,
                            max: d.max,
                            over_by: d.over_by,
                            fit_boundary: d.fit_boundary,
                        });
                        return Ok(LimitOutcome::RefuseMax {
                            deciding: d,
                            exceeded,
                            attribution,
                            counts: None,
                        });
                    }
                    return Err(ex);
                }
            };
            let Some((offset, scalar)) = next else {
                break;
            };
            self.scalar(offset, scalar);
            if deciding.is_none() {
                let remaining_bytes = total_bytes.saturating_sub(self.bytes);
                for (unit, max) in Unit::ALL.into_iter().zip(self.max_limits) {
                    let Some(max) = max else {
                        continue;
                    };
                    let actual = if unit == Unit::Bytes {
                        total_bytes
                    } else {
                        self.unit_value(unit)
                    };
                    if actual > max {
                        let fit_boundary = if unit == Unit::Bytes {
                            bytes_fit_boundary(text, max)
                        } else if max == 0 {
                            FitBoundary::NoFit
                        } else {
                            FitBoundary::Unavailable
                        };
                        deciding = Some(DecidingMax {
                            unit,
                            max,
                            over_by: actual.saturating_sub(max).max(1),
                            fit_boundary,
                        });
                        decided_attr = Some(whole_output_attribution_tracked(
                            edit_map, cand_bytes, acct,
                        )?);
                        break;
                    }
                    // Do not decide a lower-priority unit early while a higher-priority unit can still exceed.
                    if unit != Unit::Bytes && actual.saturating_add(remaining_bytes) > max {
                        break;
                    }
                }
            }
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

        if let Some(d) = first_exceeded.or(deciding) {
            let attribution = match decided_attr {
                Some(attr) => attr,
                None => whole_output_attribution_tracked(edit_map, cand_bytes, acct)?,
            };
            return Ok(LimitOutcome::RefuseMax {
                deciding: d,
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
    Incomplete(Exhaustion),
}

const fn exhaustion_reason(ex: Exhaustion) -> &'static str {
    match ex {
        Exhaustion::InputBytes => "input-bytes",
        Exhaustion::OutputBytes => "output-bytes",
        Exhaustion::WorkingStorage => "working-storage",
        Exhaustion::Work => "work",
        Exhaustion::Cancelled => "cancelled",
        Exhaustion::AllocationFailed => "allocation-failed",
        Exhaustion::Internal => "internal",
    }
}

fn emit_unreached_range<O: EvaluationObserver>(
    observer: &mut O,
    from_idx: usize,
    to_inclusive: usize,
    stop_reason: &'static str,
) {
    let Some(stages) = SemanticStage::ALL.get(from_idx..=to_inclusive) else {
        return;
    };
    for &stage in stages {
        observer.on_stage(StageObservationRecord {
            stage,
            implementation_pass: None,
            disposition: StageDisposition::UnreachedProven,
            completion: StageCompletion::Unknown,
            establishment: StageEstablishment::NotEstablished,
            result: StageResult::Unknown,
            deciding_role: StageDecidingRole::DoesNotDecide,
            findings: None,
            stop_reason: Some(stop_reason),
            exclusive_mandatory_work: Some(0),
        });
    }
}

fn emit_optional_unreached<O: EvaluationObserver>(observer: &mut O, stop_reason: &'static str) {
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::OptionalReports,
        implementation_pass: None,
        disposition: StageDisposition::UnreachedProven,
        completion: StageCompletion::Unknown,
        establishment: StageEstablishment::NotEstablished,
        result: StageResult::Unknown,
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: None,
        stop_reason: Some(stop_reason),
        exclusive_mandatory_work: Some(0),
    });
}

fn emit_fast_path_certified_stages<O: EvaluationObserver>(
    plan: &crate::profile::CompiledPlan,
    observer: &mut O,
) {
    let reason = "certified by clean-fast-path";
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::PrelimRepairs,
        implementation_pass: None,
        disposition: if plan.has_prelim_repairs() {
            StageDisposition::UnreachedProven
        } else {
            StageDisposition::OmittedByPolicy
        },
        completion: StageCompletion::ShortCircuited,
        establishment: StageEstablishment::ByConstruction,
        result: StageResult::Unchanged,
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: Some(reason),
        exclusive_mandatory_work: Some(0),
    });
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::CandidateChecks,
        implementation_pass: None,
        disposition: if plan.has_candidate_matchers() {
            StageDisposition::UnreachedProven
        } else {
            StageDisposition::OmittedByPolicy
        },
        completion: StageCompletion::ShortCircuited,
        establishment: StageEstablishment::ByConstruction,
        result: StageResult::Satisfied,
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: Some(reason),
        exclusive_mandatory_work: Some(0),
    });
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::NfcRepair,
        implementation_pass: None,
        disposition: if plan.repair_nfc {
            StageDisposition::UnreachedProven
        } else {
            StageDisposition::OmittedByPolicy
        },
        completion: StageCompletion::ShortCircuited,
        establishment: StageEstablishment::ByConstruction,
        result: StageResult::Unchanged,
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: Some(reason),
        exclusive_mandatory_work: Some(0),
    });
    let has_post = plan.has_postcondition_matchers() || plan.has_output_matchers_after_nfc();
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::Postconditions,
        implementation_pass: None,
        disposition: if has_post {
            StageDisposition::UnreachedProven
        } else {
            StageDisposition::OmittedByPolicy
        },
        completion: StageCompletion::ShortCircuited,
        establishment: StageEstablishment::ByConstruction,
        result: StageResult::Satisfied,
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: Some(reason),
        exclusive_mandatory_work: Some(0),
    });
    let has_limits = plan.has_any_limits();
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::OutputLimits,
        implementation_pass: None,
        disposition: if has_limits {
            StageDisposition::Executed
        } else {
            StageDisposition::OmittedByPolicy
        },
        completion: StageCompletion::ShortCircuited,
        establishment: StageEstablishment::Reused,
        result: StageResult::Satisfied,
        deciding_role: if has_limits {
            StageDecidingRole::Contributes
        } else {
            StageDecidingRole::DoesNotDecide
        },
        findings: Some(0),
        stop_reason: Some("limits checked by clean-fast-path"),
        exclusive_mandatory_work: Some(0),
    });
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::AttributionLedger,
        implementation_pass: None,
        disposition: StageDisposition::Executed,
        completion: StageCompletion::ShortCircuited,
        establishment: StageEstablishment::ByConstruction,
        result: StageResult::Unchanged,
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: Some("zero edits certified by clean-fast-path"),
        exclusive_mandatory_work: Some(0),
    });
}

pub(crate) fn evaluate_one_shot_observed<'a, O: EvaluationObserver>(
    profile: &Profile,
    input: Input<'a>,
    budget: Budget,
    options: &ReportOptions,
    observer: &mut O,
) -> Evaluation<'a> {
    evaluate_one_shot_with_modes_observed(profile, input, budget, options, true, true, observer)
}

#[cfg(test)]
#[allow(dead_code)]
fn evaluate_one_shot_with_modes<'a>(
    profile: &Profile,
    input: Input<'a>,
    budget: Budget,
    options: &ReportOptions,
    allow_fast_path: bool,
    allow_nfc_closure_skip: bool,
) -> Evaluation<'a> {
    let mut noop = crate::trace::NoopObserver;
    evaluate_one_shot_with_modes_observed(
        profile,
        input,
        budget,
        options,
        allow_fast_path,
        allow_nfc_closure_skip,
        &mut noop,
    )
}

fn evaluate_one_shot_with_modes_observed<'a, O: EvaluationObserver>(
    profile: &Profile,
    input: Input<'a>,
    budget: Budget,
    options: &ReportOptions,
    allow_fast_path: bool,
    allow_nfc_closure_skip: bool,
    observer: &mut O,
) -> Evaluation<'a> {
    let orig_info = input.source_info(ORIGINAL_SOURCE, SourceStage::Original);
    let policy = policy_identity(profile);

    let mut mandatory_storage = StorageAccount::new(budget.working_storage_bytes());
    let mut acct = Accounting::new(
        WorkMeter::with_cancel(budget.work(), None),
        Some(&mut mandatory_storage),
    );

    let decode_work_before = acct.work.spent();
    let decoded_ingress = match decode_ingress_tracked(
        input,
        profile.plan().ingress,
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        budget.input_bytes(),
        budget.output_bytes(),
        &mut acct,
    ) {
        TrackedIngressDecode::Decoded(d) => d,
        TrackedIngressDecode::InvalidEncoding(failure) => {
            let decode_work_delta = acct.work.spent().saturating_sub(decode_work_before);
            let consumed_signature = consumed_signature_on_invalid_encoding(
                input,
                profile.plan().ingress,
                failure,
                ORIGINAL_SOURCE,
            );
            let scanned = match input {
                Input::Utf16Units(_) => failure.span().end().saturating_mul(2),
                _ => failure.span().end(),
            };
            let usage = ExecutionUsage {
                input_bytes: scanned,
                output_bytes: 0,
                work: acct.work.spent(),
                optional_work: 0,
                live_working_storage_bytes: 0,
                peak_working_storage_bytes: mandatory_storage.peak_bytes(),
                live_optional_storage_bytes: 0,
                peak_optional_storage_bytes: 0,
            };
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::IntakeDecode,
                implementation_pass: Some("strict-ingress-decode"),
                disposition: StageDisposition::Executed,
                completion: StageCompletion::Interrupted,
                establishment: StageEstablishment::Scanned,
                result: StageResult::Matched,
                deciding_role: StageDecidingRole::Decides,
                findings: Some(1),
                stop_reason: Some("invalid-encoding"),
                exclusive_mandatory_work: Some(decode_work_delta),
            });
            emit_unreached_range(observer, 1, 8, "stopped at intake-decode");
            observer.on_finish(usage.work, usage.optional_work);
            return invalid_encoding_evaluation(
                failure,
                consumed_signature,
                orig_info,
                policy,
                usage,
            );
        }
        TrackedIngressDecode::Incomplete(ex) => {
            let decode_work_delta = acct.work.spent().saturating_sub(decode_work_before);
            let usage = ExecutionUsage {
                input_bytes: 0,
                output_bytes: 0,
                work: acct.work.spent(),
                optional_work: 0,
                live_working_storage_bytes: 0,
                peak_working_storage_bytes: mandatory_storage.peak_bytes(),
                live_optional_storage_bytes: 0,
                peak_optional_storage_bytes: 0,
            };
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::IntakeDecode,
                implementation_pass: Some("strict-ingress-decode"),
                disposition: StageDisposition::Executed,
                completion: StageCompletion::Interrupted,
                establishment: StageEstablishment::NotEstablished,
                result: StageResult::Unknown,
                deciding_role: StageDecidingRole::Decides,
                findings: None,
                stop_reason: Some(exhaustion_reason(ex)),
                exclusive_mandatory_work: Some(decode_work_delta),
            });
            emit_unreached_range(observer, 1, 8, "stopped at intake-decode");
            observer.on_finish(usage.work, usage.optional_work);
            return incomplete_evaluation(
                ex,
                policy,
                SourceList::from_1(orig_info),
                options,
                usage,
            );
        }
    };
    let decode_work_delta = acct.work.spent().saturating_sub(decode_work_before);
    let (decoded, ingress_map, consumed_signature) = decoded_ingress.into_parts();
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::IntakeDecode,
        implementation_pass: Some("strict-ingress-decode"),
        disposition: StageDisposition::Executed,
        completion: StageCompletion::Completed,
        establishment: StageEstablishment::Scanned,
        result: if consumed_signature.is_some() {
            StageResult::Changed
        } else {
            StageResult::Unchanged
        },
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: None,
        exclusive_mandatory_work: Some(decode_work_delta),
    });
    if observer.wants_snapshots() {
        observer.on_snapshot(SnapshotKind::Decoded, decoded.as_ref());
    }

    let input_bytes = input_byte_len(input).unwrap_or(0);
    let decoded_output_bytes = match decoded {
        Cow::Owned(ref owned) => u64::try_from(owned.len()).unwrap_or(u64::MAX),
        Cow::Borrowed(_) => 0,
    };
    let dec_info = decoded_info(DECODED_SOURCE);
    let out_info = output_info(OUTPUT_SOURCE);

    let Some(edit_map) = EditMap::with_ingress(ingress_map, out_info) else {
        let usage = ExecutionUsage {
            input_bytes,
            output_bytes: decoded_output_bytes,
            work: acct.work.spent(),
            optional_work: 0,
            live_working_storage_bytes: 0,
            peak_working_storage_bytes: mandatory_storage.peak_bytes(),
            live_optional_storage_bytes: 0,
            peak_optional_storage_bytes: 0,
        };
        emit_unreached_range(observer, 1, 8, "internal edit-map error");
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(
            Exhaustion::Internal,
            policy,
            SourceList::from_2(orig_info, dec_info),
            options,
            usage,
        );
    };
    let mut provenance = Provenance::new(edit_map);
    let mut output_buf = TrackedString::new();
    let mut temporary_buf = TrackedString::new();
    let output_limit = budget.output_bytes();

    let core_out = run_core_with_modes_observed(
        profile,
        decoded.as_ref(),
        output_limit,
        false,
        &mut provenance,
        &mut output_buf,
        &mut temporary_buf,
        &mut acct,
        allow_fast_path,
        allow_nfc_closure_skip,
        observer,
    );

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
            let mandatory_work_spent = acct.work.spent();
            let rem_work = acct.work.remaining();
            let rem_storage = mandatory_storage.remaining();
            let opt_work_limit = budget.optional_work().unwrap_or(rem_work);
            let opt_storage_limit = budget.optional_storage_bytes().unwrap_or(rem_storage);
            let mut opt_storage = StorageAccount::new(opt_storage_limit);
            let mut opt_acct = Accounting::new(
                WorkMeter::with_cancel(opt_work_limit, None),
                Some(&mut opt_storage),
            );
            let mut usage = ExecutionUsage {
                input_bytes,
                output_bytes: decoded_output_bytes.saturating_add(if changed {
                    output_bytes
                } else {
                    0
                }),
                work: mandatory_work_spent,
                optional_work: 0,
                live_working_storage_bytes: 0,
                peak_working_storage_bytes: mandatory_storage.peak_bytes(),
                live_optional_storage_bytes: 0,
                peak_optional_storage_bytes: 0,
            };
            finish_pass_evaluation_observed(
                profile,
                policy,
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
                options,
                None,
                None,
                &mut opt_acct,
                &mut usage,
                observer,
            )
        }
        CoreOutcome::Refuse { changed, detail } => {
            let mandatory_work_spent = acct.work.spent();
            let opt_work_limit = budget.optional_work().unwrap_or(acct.work.remaining());
            let opt_storage_limit = budget
                .optional_storage_bytes()
                .unwrap_or(mandatory_storage.remaining());
            let mut opt_storage = StorageAccount::new(opt_storage_limit);
            let mut opt_acct = Accounting::new(
                WorkMeter::with_cancel(opt_work_limit, None),
                Some(&mut opt_storage),
            );
            let (decoded_backup, owned_cand): (Option<Cow<'a, str>>, Option<Cow<'a, str>>) =
                if changed {
                    let cand = if u64::try_from(output_buf.inner.len()).unwrap_or(u64::MAX)
                        <= output_limit
                    {
                        Some(Cow::Owned(output_buf.inner))
                    } else {
                        None
                    };
                    (Some(decoded), cand)
                } else {
                    (None, Some(decoded))
                };
            let mut usage = ExecutionUsage {
                input_bytes,
                output_bytes: decoded_output_bytes,
                work: mandatory_work_spent,
                optional_work: 0,
                live_working_storage_bytes: 0,
                peak_working_storage_bytes: mandatory_storage.peak_bytes(),
                live_optional_storage_bytes: 0,
                peak_optional_storage_bytes: 0,
            };
            finish_refusal_evaluation_observed(
                profile,
                detail,
                policy,
                decoded_backup.as_deref(),
                owned_cand,
                consumed_signature,
                &provenance,
                orig_info,
                dec_info,
                REFUSED_CANDIDATE_SOURCE,
                options,
                output_limit,
                &mut opt_acct,
                &mut usage,
                observer,
            )
        }
        CoreOutcome::Incomplete(ex) => {
            let usage = ExecutionUsage {
                input_bytes,
                output_bytes: decoded_output_bytes,
                work: acct.work.spent(),
                optional_work: 0,
                live_working_storage_bytes: 0,
                peak_working_storage_bytes: mandatory_storage.peak_bytes(),
                live_optional_storage_bytes: 0,
                peak_optional_storage_bytes: 0,
            };
            emit_optional_unreached(observer, exhaustion_reason(ex));
            observer.on_finish(usage.work, usage.optional_work);
            incomplete_evaluation(
                ex,
                policy,
                SourceList::from_2(orig_info, dec_info),
                options,
                usage,
            )
        }
    }
}

trait SharedBuffers<'src, 'out> {
    fn reserve_on_entry(&mut self, execution: &mut Execution<'_>) -> Result<(), Exhaustion>;
    fn buffers(&mut self) -> (&mut TrackedString, &mut TrackedString);
    fn into_pass_text(
        self,
        changed: bool,
        decoded_already_charged: bool,
        decoded: Cow<'src, str>,
        execution: &mut Execution<'_>,
    ) -> Result<(Option<Cow<'src, str>>, Cow<'out, str>), Exhaustion>;
    fn into_refused_candidate(
        self,
        changed: bool,
        decoded: Cow<'src, str>,
        output_limit: u64,
    ) -> (Option<Cow<'src, str>>, Option<Cow<'out, str>>);
}

struct DirectBuffers {
    output: TrackedString,
    temporary: TrackedString,
}

impl<'a> SharedBuffers<'a, 'a> for DirectBuffers {
    fn reserve_on_entry(&mut self, _execution: &mut Execution<'_>) -> Result<(), Exhaustion> {
        Ok(())
    }

    fn buffers(&mut self) -> (&mut TrackedString, &mut TrackedString) {
        (&mut self.output, &mut self.temporary)
    }

    fn into_pass_text(
        self,
        changed: bool,
        _decoded_already_charged: bool,
        decoded: Cow<'a, str>,
        _execution: &mut Execution<'_>,
    ) -> Result<(Option<Cow<'a, str>>, Cow<'a, str>), Exhaustion> {
        if changed {
            Ok((Some(decoded), Cow::Owned(self.output.inner)))
        } else {
            Ok((None, decoded))
        }
    }

    fn into_refused_candidate(
        self,
        changed: bool,
        decoded: Cow<'a, str>,
        output_limit: u64,
    ) -> (Option<Cow<'a, str>>, Option<Cow<'a, str>>) {
        if changed {
            let cand = if u64::try_from(self.output.inner.len()).unwrap_or(u64::MAX) <= output_limit
            {
                Some(Cow::Owned(self.output.inner))
            } else {
                None
            };
            (Some(decoded), cand)
        } else {
            (None, Some(decoded))
        }
    }
}

struct WorkspaceBuffers<'ws> {
    workspace: &'ws mut Workspace,
}

impl<'src, 'ws> SharedBuffers<'src, 'ws> for WorkspaceBuffers<'ws> {
    fn reserve_on_entry(&mut self, execution: &mut Execution<'_>) -> Result<(), Exhaustion> {
        self.workspace.reset();
        let ws_retained = self.workspace.retained_bytes();
        execution
            .mandatory_storage_mut()
            .reserve(ws_retained)
            .map_err(|()| Exhaustion::WorkingStorage)
    }

    fn buffers(&mut self) -> (&mut TrackedString, &mut TrackedString) {
        (&mut self.workspace.output, &mut self.workspace.temporary)
    }

    fn into_pass_text(
        self,
        changed: bool,
        decoded_already_charged: bool,
        decoded: Cow<'src, str>,
        execution: &mut Execution<'_>,
    ) -> Result<(Option<Cow<'src, str>>, Cow<'ws, str>), Exhaustion> {
        if !changed {
            let bytes = u64::try_from(decoded.len()).unwrap_or(u64::MAX);
            if !decoded_already_charged {
                require_output_bytes(bytes, execution.remaining_output_bytes())?;
            }
            self.workspace.output.inner.clear();
            let mut acct = execution.mandatory_accounting();
            let res = acct.work.read(decoded.len()).and_then(|()| {
                acct.push_str_tracked(
                    &mut self.workspace.output.inner,
                    &mut self.workspace.output.requested_cap,
                    decoded.as_ref(),
                )
            });
            let rem = acct.work.remaining();
            execution.set_remaining_work(rem);
            res?;
            if !decoded_already_charged {
                execution.charge_output_bytes(bytes)?;
            }
        }
        Ok((Some(decoded), Cow::Borrowed(self.workspace.output.as_str())))
    }

    fn into_refused_candidate(
        self,
        changed: bool,
        decoded: Cow<'src, str>,
        output_limit: u64,
    ) -> (Option<Cow<'src, str>>, Option<Cow<'ws, str>>) {
        let cand = if changed
            && u64::try_from(self.workspace.output.inner.len()).unwrap_or(u64::MAX) <= output_limit
        {
            Some(Cow::Borrowed(self.workspace.output.as_str()))
        } else {
            None
        };
        (Some(decoded), cand)
    }
}

pub(crate) fn evaluate_in_execution_observed<'a, O: EvaluationObserver>(
    profile: &Profile,
    source: SourceHandle<'a>,
    execution: &mut Execution<'_>,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
    observer: &mut O,
) -> Evaluation<'a> {
    evaluate_shared_observed(
        profile,
        source,
        execution,
        DirectBuffers {
            output: TrackedString::new(),
            temporary: TrackedString::new(),
        },
        requirements,
        options,
        observer,
    )
}

pub(crate) fn evaluate_into_execution_observed<'ws, O: EvaluationObserver>(
    profile: &Profile,
    source: SourceHandle<'_>,
    execution: &mut Execution<'_>,
    workspace: &'ws mut Workspace,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
    observer: &mut O,
) -> Evaluation<'ws> {
    evaluate_shared_observed(
        profile,
        source,
        execution,
        WorkspaceBuffers { workspace },
        requirements,
        options,
        observer,
    )
}

const fn usage_delta(before: ExecutionUsage, after: ExecutionUsage) -> ExecutionUsage {
    ExecutionUsage {
        input_bytes: after.input_bytes.saturating_sub(before.input_bytes),
        output_bytes: after.output_bytes.saturating_sub(before.output_bytes),
        work: after.work.saturating_sub(before.work),
        optional_work: after.optional_work.saturating_sub(before.optional_work),
        live_working_storage_bytes: after.live_working_storage_bytes,
        peak_working_storage_bytes: after.peak_working_storage_bytes,
        live_optional_storage_bytes: after.live_optional_storage_bytes,
        peak_optional_storage_bytes: after.peak_optional_storage_bytes,
    }
}

fn evaluate_shared_observed<'src, 'out, B: SharedBuffers<'src, 'out>, O: EvaluationObserver>(
    profile: &Profile,
    source: SourceHandle<'src>,
    execution: &mut Execution<'_>,
    mut buffers: B,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
    observer: &mut O,
) -> Evaluation<'out> {
    let usage_before = execution.usage();
    let orig_id = source.id();
    let input = source.input();
    let orig_info = input.source_info(orig_id, SourceStage::Original);
    let policy = policy_identity(profile);

    if execution.is_cancelled() {
        let usage = usage_delta(usage_before, execution.usage());
        emit_unreached_range(observer, 0, 8, "cancelled before intake-decode");
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(
            Exhaustion::Cancelled,
            policy,
            SourceList::from_1(orig_info),
            options,
            usage,
        );
    }
    let Some(dec_id) = execution.alloc_source_id() else {
        let usage = usage_delta(usage_before, execution.usage());
        emit_unreached_range(
            observer,
            0,
            8,
            "working storage exhausted before intake-decode",
        );
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(
            Exhaustion::WorkingStorage,
            policy,
            SourceList::from_1(orig_info),
            options,
            usage,
        );
    };
    let Some(out_id) = execution.alloc_source_id() else {
        let usage = usage_delta(usage_before, execution.usage());
        emit_unreached_range(
            observer,
            0,
            8,
            "working storage exhausted before intake-decode",
        );
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(
            Exhaustion::WorkingStorage,
            policy,
            SourceList::from_1(orig_info),
            options,
            usage,
        );
    };
    let Some(refused_cand_id) = execution.alloc_source_id() else {
        let usage = usage_delta(usage_before, execution.usage());
        emit_unreached_range(
            observer,
            0,
            8,
            "working storage exhausted before intake-decode",
        );
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(
            Exhaustion::WorkingStorage,
            policy,
            SourceList::from_1(orig_info),
            options,
            usage,
        );
    };

    let baseline_live = execution.persistent_live_bytes();
    if let Err(ex) = buffers.reserve_on_entry(execution) {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        let usage = usage_delta(usage_before, execution.usage());
        emit_unreached_range(observer, 0, 8, exhaustion_reason(ex));
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(ex, policy, SourceList::from_1(orig_info), options, usage);
    }

    let output_limit = execution.remaining_output_bytes();
    let (decoded_ingress, decode_work_delta) = {
        let mut acct = execution.mandatory_accounting();
        let decode_before = acct.work.spent();
        let res = decode_ingress_tracked(
            input,
            profile.plan().ingress,
            orig_id,
            dec_id,
            u64::MAX,
            output_limit,
            &mut acct,
        );
        let decode_delta = acct.work.spent().saturating_sub(decode_before);
        let rem = acct.work.remaining();
        execution.set_remaining_work(rem);
        match res {
            TrackedIngressDecode::Decoded(d) => (d, decode_delta),
            TrackedIngressDecode::InvalidEncoding(failure) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                let consumed_signature = consumed_signature_on_invalid_encoding(
                    input,
                    profile.plan().ingress,
                    failure,
                    orig_id,
                );
                let usage = usage_delta(usage_before, execution.usage());
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::IntakeDecode,
                    implementation_pass: Some("strict-ingress-decode"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Interrupted,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Matched,
                    deciding_role: StageDecidingRole::Decides,
                    findings: Some(1),
                    stop_reason: Some("invalid-encoding"),
                    exclusive_mandatory_work: Some(decode_delta),
                });
                emit_unreached_range(observer, 1, 8, "stopped at intake-decode");
                observer.on_finish(usage.work, usage.optional_work);
                return invalid_encoding_evaluation(
                    failure,
                    consumed_signature,
                    orig_info,
                    policy,
                    usage,
                );
            }
            TrackedIngressDecode::Incomplete(ex) => {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                let usage = usage_delta(usage_before, execution.usage());
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::IntakeDecode,
                    implementation_pass: Some("strict-ingress-decode"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Interrupted,
                    establishment: StageEstablishment::NotEstablished,
                    result: StageResult::Unknown,
                    deciding_role: StageDecidingRole::Decides,
                    findings: None,
                    stop_reason: Some(exhaustion_reason(ex)),
                    exclusive_mandatory_work: Some(decode_delta),
                });
                emit_unreached_range(observer, 1, 8, "stopped at intake-decode");
                observer.on_finish(usage.work, usage.optional_work);
                return incomplete_evaluation(
                    ex,
                    policy,
                    SourceList::from_1(orig_info),
                    options,
                    usage,
                );
            }
        }
    };

    let (decoded, ingress_map, consumed_signature) = decoded_ingress.into_parts();
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::IntakeDecode,
        implementation_pass: Some("strict-ingress-decode"),
        disposition: StageDisposition::Executed,
        completion: StageCompletion::Completed,
        establishment: StageEstablishment::Scanned,
        result: if consumed_signature.is_some() {
            StageResult::Changed
        } else {
            StageResult::Unchanged
        },
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: None,
        exclusive_mandatory_work: Some(decode_work_delta),
    });
    if observer.wants_snapshots() {
        observer.on_snapshot(SnapshotKind::Decoded, decoded.as_ref());
    }
    if let Cow::Owned(ref owned) = decoded
        && let Err(ex) =
            execution.charge_output_bytes(u64::try_from(owned.len()).unwrap_or(u64::MAX))
    {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        let usage = usage_delta(usage_before, execution.usage());
        emit_unreached_range(observer, 1, 8, exhaustion_reason(ex));
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(ex, policy, SourceList::from_1(orig_info), options, usage);
    }

    let dec_info = decoded_info(dec_id);
    let out_info = output_info(out_id);
    let Some(edit_map) = EditMap::with_ingress(ingress_map, out_info) else {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        let usage = usage_delta(usage_before, execution.usage());
        emit_unreached_range(observer, 1, 8, "internal edit-map error");
        observer.on_finish(usage.work, usage.optional_work);
        return incomplete_evaluation(
            Exhaustion::Internal,
            policy,
            SourceList::from_2(orig_info, dec_info),
            options,
            usage,
        );
    };

    let decoded_already_charged = matches!(decoded, Cow::Owned(_));
    let mut provenance = Provenance::new(edit_map);
    let run_output_limit = execution.remaining_output_bytes();

    let core_out = {
        let (output_buf, temporary_buf) = buffers.buffers();
        let mut acct = execution.mandatory_accounting();
        let out = run_core_with_modes_observed(
            profile,
            decoded.as_ref(),
            run_output_limit,
            decoded_already_charged,
            &mut provenance,
            output_buf,
            temporary_buf,
            &mut acct,
            true,
            true,
            observer,
        );
        let rem = acct.work.remaining();
        execution.set_remaining_work(rem);
        out
    };

    match core_out {
        CoreOutcome::Pass {
            changed,
            ledger,
            output_counts,
            fast_counts,
            output_bytes,
        } => {
            if changed && output_bytes > run_output_limit {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                let usage = usage_delta(usage_before, execution.usage());
                emit_optional_unreached(observer, "output-bytes");
                observer.on_finish(usage.work, usage.optional_work);
                return incomplete_evaluation(
                    Exhaustion::OutputBytes,
                    policy,
                    SourceList::from_2(orig_info, dec_info),
                    options,
                    usage,
                );
            }
            let decoded_len = Offset::try_from(decoded.len()).unwrap_or(Offset::MAX);
            let (decoded_backup, output_text) = match buffers.into_pass_text(
                changed,
                decoded_already_charged,
                decoded,
                execution,
            ) {
                Ok(pair) => pair,
                Err(ex) => {
                    execution
                        .mandatory_storage_mut()
                        .restore_live(baseline_live);
                    let usage = usage_delta(usage_before, execution.usage());
                    emit_optional_unreached(observer, exhaustion_reason(ex));
                    observer.on_finish(usage.work, usage.optional_work);
                    return incomplete_evaluation(
                        ex,
                        policy,
                        SourceList::from_2(orig_info, dec_info),
                        options,
                        usage,
                    );
                }
            };

            if !ledger.is_empty()
                && let Err(ex) = execution.charge_output_bytes(output_bytes)
            {
                execution
                    .mandatory_storage_mut()
                    .restore_live(baseline_live);
                let usage = usage_delta(usage_before, execution.usage());
                emit_optional_unreached(observer, exhaustion_reason(ex));
                observer.on_finish(usage.work, usage.optional_work);
                return incomplete_evaluation(
                    ex,
                    policy,
                    SourceList::from_2(orig_info, dec_info),
                    options,
                    usage,
                );
            }

            let mandatory_edit_map = match prepare_mandatory_edit_map(
                execution,
                &provenance.edit_map,
                requirements,
                baseline_live,
            ) {
                Ok(maps) => maps,
                Err(ex) => {
                    let usage = usage_delta(usage_before, execution.usage());
                    emit_optional_unreached(observer, exhaustion_reason(ex));
                    observer.on_finish(usage.work, usage.optional_work);
                    return incomplete_evaluation(
                        ex,
                        policy,
                        SourceList::from_2(orig_info, dec_info),
                        options,
                        usage,
                    );
                }
            };

            let output_len = Offset::try_from(output_bytes).unwrap_or(Offset::MAX);
            if let Err(sf) = execution.commit_pass_provenance(
                dec_info,
                decoded_len,
                out_info,
                output_len,
                provenance.edit_map,
            ) {
                let post_err_live = execution.persistent_live_bytes();
                execution
                    .mandatory_storage_mut()
                    .restore_live(post_err_live);
                let ex = Accounting::map_storage_fail(sf);
                let usage = usage_delta(usage_before, execution.usage());
                emit_optional_unreached(observer, exhaustion_reason(ex));
                observer.on_finish(usage.work, usage.optional_work);
                return incomplete_evaluation(
                    ex,
                    policy,
                    SourceList::from_2(orig_info, dec_info),
                    options,
                    usage,
                );
            }
            let post_commit_live = execution.persistent_live_bytes();
            execution
                .mandatory_storage_mut()
                .restore_live(post_commit_live);

            let weak_id = execution.weak_identity();
            let mut usage = usage_delta(usage_before, execution.usage());
            let (mut opt_acct, last_edit_map) = execution.optional_accounting_and_last_edit_map();
            let Some(committed_edit_map) = last_edit_map else {
                execution.optional_storage_mut().restore_live(0);
                emit_optional_unreached(observer, "internal");
                observer.on_finish(usage.work, usage.optional_work);
                return incomplete_evaluation(
                    Exhaustion::Internal,
                    policy,
                    SourceList::from_2(orig_info, dec_info),
                    options,
                    usage,
                );
            };
            let eval = finish_pass_evaluation_observed(
                profile,
                policy,
                decoded_backup.as_deref(),
                output_text,
                ledger,
                consumed_signature,
                committed_edit_map,
                output_counts,
                fast_counts,
                output_bytes,
                orig_info,
                dec_info,
                out_info,
                options,
                mandatory_edit_map,
                Some((out_id, weak_id)),
                &mut opt_acct,
                &mut usage,
                observer,
            );
            let opt_rem = opt_acct.work.remaining();
            execution.set_remaining_optional_work(opt_rem);
            execution.optional_storage_mut().restore_live(0);
            eval
        }
        CoreOutcome::Refuse { changed, detail } => {
            let refusal_output_limit = if changed {
                run_output_limit
            } else {
                output_limit
            };
            let (decoded_backup, owned_cand) =
                buffers.into_refused_candidate(changed, decoded, refusal_output_limit);
            let mut usage = usage_delta(usage_before, execution.usage());
            let mut opt_acct = execution.optional_accounting();
            let eval = finish_refusal_evaluation_observed(
                profile,
                detail,
                policy,
                decoded_backup.as_deref(),
                owned_cand,
                consumed_signature,
                &provenance,
                orig_info,
                dec_info,
                refused_cand_id,
                options,
                refusal_output_limit,
                &mut opt_acct,
                &mut usage,
                observer,
            );
            let opt_rem = opt_acct.work.remaining();
            execution.set_remaining_optional_work(opt_rem);
            execution.optional_storage_mut().restore_live(0);
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            eval
        }
        CoreOutcome::Incomplete(ex) => {
            execution
                .mandatory_storage_mut()
                .restore_live(baseline_live);
            let usage = usage_delta(usage_before, execution.usage());
            emit_optional_unreached(observer, exhaustion_reason(ex));
            observer.on_finish(usage.work, usage.optional_work);
            incomplete_evaluation(
                ex,
                policy,
                SourceList::from_2(orig_info, dec_info),
                options,
                usage,
            )
        }
    }
}

fn prepare_mandatory_edit_map(
    execution: &mut Execution<'_>,
    edit_map: &EditMap,
    requirements: &AdmissionRequirements,
    baseline_live: u64,
) -> Result<Option<(EditMap, EditMap)>, Exhaustion> {
    if !requirements.require_edit_map() {
        return Ok(None);
    }
    if let Err(ex) = execution.charge_work(1) {
        execution
            .mandatory_storage_mut()
            .restore_live(baseline_live);
        return Err(ex);
    }
    let storage = execution.mandatory_storage_mut();
    let acc_map = match edit_map.try_clone_tracked(Some(storage)) {
        Ok(m) => m,
        Err(sf) => {
            storage.restore_live(baseline_live);
            return Err(Accounting::map_storage_fail(sf));
        }
    };
    let rep_map = match edit_map.try_clone_tracked(Some(storage)) {
        Ok(m) => m,
        Err(sf) => {
            storage.restore_live(baseline_live);
            return Err(Accounting::map_storage_fail(sf));
        }
    };
    Ok(Some((acc_map, rep_map)))
}

#[allow(clippy::too_many_arguments)]
fn run_core_with_modes_observed<O: EvaluationObserver>(
    profile: &Profile,
    decoded: &str,
    output_limit: u64,
    decoded_already_charged: bool,
    provenance: &mut Provenance,
    output_buf: &mut TrackedString,
    temporary_buf: &mut TrackedString,
    acct: &mut Accounting<'_>,
    allow_fast_path: bool,
    allow_nfc_closure_skip: bool,
    observer: &mut O,
) -> CoreOutcome {
    let plan = profile.plan();
    let edition = plan.edition;
    let packs = profile.resolved_policy().repertoire().pack_set();
    if allow_fast_path && plan.supports_clean_fast_path() {
        let fp_before = acct.work.spent();
        match crate::fast_path::try_clean_fast_path(
            plan,
            packs,
            decoded,
            output_limit,
            decoded_already_charged,
            &mut acct.work,
        ) {
            Ok(Some(cert)) => {
                let fp_delta = acct.work.spent().saturating_sub(fp_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::CleanFastPath,
                    implementation_pass: Some(cert.kind.as_str()),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Completed,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Satisfied,
                    deciding_role: StageDecidingRole::Decides,
                    findings: Some(0),
                    stop_reason: None,
                    exclusive_mandatory_work: Some(fp_delta),
                });
                emit_fast_path_certified_stages(plan, observer);
                return CoreOutcome::Pass {
                    changed: false,
                    ledger: RepairLedger::default(),
                    output_counts: plan.needs_output_counts.then_some(cert.counts),
                    fast_counts: Some(cert.counts),
                    output_bytes: cert.output_bytes,
                };
            }
            Ok(None) => {
                let fp_delta = acct.work.spent().saturating_sub(fp_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::CleanFastPath,
                    implementation_pass: Some("clean-fast-path"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::ShortCircuited,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Unknown,
                    deciding_role: StageDecidingRole::DoesNotDecide,
                    findings: None,
                    stop_reason: Some("fell back to full pipeline"),
                    exclusive_mandatory_work: Some(fp_delta),
                });
            }
            Err(ex) => {
                let fp_delta = acct.work.spent().saturating_sub(fp_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::CleanFastPath,
                    implementation_pass: Some("clean-fast-path"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Interrupted,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Unknown,
                    deciding_role: StageDecidingRole::Decides,
                    findings: None,
                    stop_reason: Some(exhaustion_reason(ex)),
                    exclusive_mandatory_work: Some(fp_delta),
                });
                emit_unreached_range(observer, 2, 7, "stopped at clean-fast-path");
                return CoreOutcome::Incomplete(ex);
            }
        }
    } else {
        observer.on_stage(StageObservationRecord {
            stage: SemanticStage::CleanFastPath,
            implementation_pass: None,
            disposition: if allow_fast_path {
                StageDisposition::OmittedByPolicy
            } else {
                StageDisposition::Unobserved
            },
            completion: StageCompletion::Completed,
            establishment: StageEstablishment::ByConstruction,
            result: StageResult::Unknown,
            deciding_role: StageDecidingRole::DoesNotDecide,
            findings: None,
            stop_reason: Some(if allow_fast_path {
                "clean-fast-path applies to prose@1 and label@1 only"
            } else {
                "fast-path disabled by caller mode"
            }),
            exclusive_mandatory_work: Some(0),
        });
    }

    temporary_buf.inner.clear();
    let mut candidate = decoded;
    let mut changed = false;

    if !plan.has_prelim_repairs() {
        observer.on_stage(StageObservationRecord {
            stage: SemanticStage::PrelimRepairs,
            implementation_pass: None,
            disposition: StageDisposition::OmittedByPolicy,
            completion: StageCompletion::Completed,
            establishment: StageEstablishment::ByConstruction,
            result: StageResult::Unchanged,
            deciding_role: StageDecidingRole::DoesNotDecide,
            findings: Some(0),
            stop_reason: None,
            exclusive_mandatory_work: Some(0),
        });
    } else {
        let prelim_before = acct.work.spent();
        let mut prelim_changed = false;
        let mut prelim_passes = 0usize;
        for rule in plan.prelim_repairs() {
            let pass_idx = provenance.edit_map.passes().len();
            let rule_before = acct.work.spent();
            match rewrite::apply_repair(
                edition,
                rule,
                candidate,
                &mut output_buf.inner,
                &mut output_buf.requested_cap,
                output_limit,
                acct,
            ) {
                Ok(rewrite::PassOutcome::Unchanged) => {
                    if observer.wants_rule_events() {
                        let rule_delta = acct.work.spent().saturating_sub(rule_before);
                        observer.on_rule(RuleTraceEvent {
                            stage: SemanticStage::PrelimRepairs,
                            kind: RuleEventKind::PrelimRepair,
                            matcher: PolicyMatcher::Rule(rule),
                            matched: false,
                            changed: false,
                            span: None,
                            work_delta: rule_delta,
                        });
                    }
                }
                Ok(rewrite::PassOutcome::Changed { pass, replacements }) => {
                    if let Err(ex) = provenance.push_pass(pass, replacements, acct) {
                        if observer.wants_rule_events() {
                            let rule_delta = acct.work.spent().saturating_sub(rule_before);
                            observer.on_rule(RuleTraceEvent {
                                stage: SemanticStage::PrelimRepairs,
                                kind: RuleEventKind::PrelimRepair,
                                matcher: PolicyMatcher::Rule(rule),
                                matched: true,
                                changed: true,
                                span: None,
                                work_delta: rule_delta,
                            });
                        }
                        let prelim_delta = acct.work.spent().saturating_sub(prelim_before);
                        observer.on_stage(StageObservationRecord {
                            stage: SemanticStage::PrelimRepairs,
                            implementation_pass: Some("prelim-repair-sequence"),
                            disposition: StageDisposition::Executed,
                            completion: StageCompletion::Interrupted,
                            establishment: StageEstablishment::Scanned,
                            result: StageResult::Unknown,
                            deciding_role: StageDecidingRole::Decides,
                            findings: None,
                            stop_reason: Some(exhaustion_reason(ex)),
                            exclusive_mandatory_work: Some(prelim_delta),
                        });
                        emit_unreached_range(observer, 3, 7, "stopped at prelim-repairs");
                        return CoreOutcome::Incomplete(ex);
                    }
                    if observer.wants_rule_events() {
                        let rule_delta = acct.work.spent().saturating_sub(rule_before);
                        observer.on_rule(RuleTraceEvent {
                            stage: SemanticStage::PrelimRepairs,
                            kind: RuleEventKind::PrelimRepair,
                            matcher: PolicyMatcher::Rule(rule),
                            matched: true,
                            changed: true,
                            span: None,
                            work_delta: rule_delta,
                        });
                    }
                    std::mem::swap(output_buf, temporary_buf);
                    candidate = temporary_buf.inner.as_str();
                    changed = true;
                    prelim_changed = true;
                    prelim_passes = prelim_passes.saturating_add(1);
                }
                Ok(rewrite::PassOutcome::Conflict { cause, mut sources }) => {
                    let conflict_span = sources.vec.first().and_then(|r| {
                        usize::try_from(r.start)
                            .ok()
                            .zip(usize::try_from(r.end).ok())
                    });
                    let attr = match attribute_pass_ranges(
                        &provenance.edit_map,
                        pass_idx,
                        &sources.vec,
                        acct,
                    ) {
                        Ok(attr) => attr,
                        Err(ex) => {
                            sources.release(acct);
                            let prelim_delta = acct.work.spent().saturating_sub(prelim_before);
                            observer.on_stage(StageObservationRecord {
                                stage: SemanticStage::PrelimRepairs,
                                implementation_pass: Some("prelim-repair-sequence"),
                                disposition: StageDisposition::Executed,
                                completion: StageCompletion::Interrupted,
                                establishment: StageEstablishment::Scanned,
                                result: StageResult::Unknown,
                                deciding_role: StageDecidingRole::Decides,
                                findings: None,
                                stop_reason: Some(exhaustion_reason(ex)),
                                exclusive_mandatory_work: Some(prelim_delta),
                            });
                            emit_unreached_range(observer, 3, 7, "stopped at prelim-repairs");
                            return CoreOutcome::Incomplete(ex);
                        }
                    };
                    sources.release(acct);
                    if observer.wants_rule_events() {
                        let rule_delta = acct.work.spent().saturating_sub(rule_before);
                        observer.on_rule(RuleTraceEvent {
                            stage: SemanticStage::PrelimRepairs,
                            kind: RuleEventKind::PrelimRepair,
                            matcher: PolicyMatcher::Rule(rule),
                            matched: true,
                            changed: false,
                            span: conflict_span,
                            work_delta: rule_delta,
                        });
                    }
                    if changed {
                        std::mem::swap(output_buf, temporary_buf);
                    }
                    let prelim_delta = acct.work.spent().saturating_sub(prelim_before);
                    observer.on_stage(StageObservationRecord {
                        stage: SemanticStage::PrelimRepairs,
                        implementation_pass: Some("prelim-repair-sequence"),
                        disposition: StageDisposition::Executed,
                        completion: StageCompletion::Interrupted,
                        establishment: StageEstablishment::Scanned,
                        result: StageResult::Matched,
                        deciding_role: StageDecidingRole::Decides,
                        findings: Some(1),
                        stop_reason: Some("repair-conflict"),
                        exclusive_mandatory_work: Some(prelim_delta),
                    });
                    emit_unreached_range(observer, 3, 7, "stopped at prelim-repairs");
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
                    if observer.wants_rule_events() {
                        let rule_delta = acct.work.spent().saturating_sub(rule_before);
                        observer.on_rule(RuleTraceEvent {
                            stage: SemanticStage::PrelimRepairs,
                            kind: RuleEventKind::PrelimRepair,
                            matcher: PolicyMatcher::Rule(rule),
                            matched: false,
                            changed: false,
                            span: None,
                            work_delta: rule_delta,
                        });
                    }
                    let prelim_delta = acct.work.spent().saturating_sub(prelim_before);
                    observer.on_stage(StageObservationRecord {
                        stage: SemanticStage::PrelimRepairs,
                        implementation_pass: Some("prelim-repair-sequence"),
                        disposition: StageDisposition::Executed,
                        completion: StageCompletion::Interrupted,
                        establishment: StageEstablishment::Scanned,
                        result: StageResult::Unknown,
                        deciding_role: StageDecidingRole::Decides,
                        findings: None,
                        stop_reason: Some(exhaustion_reason(ex)),
                        exclusive_mandatory_work: Some(prelim_delta),
                    });
                    emit_unreached_range(observer, 3, 7, "stopped at prelim-repairs");
                    return CoreOutcome::Incomplete(ex);
                }
            }
        }
        let prelim_delta = acct.work.spent().saturating_sub(prelim_before);
        observer.on_stage(StageObservationRecord {
            stage: SemanticStage::PrelimRepairs,
            implementation_pass: Some("prelim-repair-sequence"),
            disposition: StageDisposition::Executed,
            completion: StageCompletion::Completed,
            establishment: StageEstablishment::Scanned,
            result: if prelim_changed {
                StageResult::Changed
            } else {
                StageResult::Unchanged
            },
            deciding_role: if prelim_changed {
                StageDecidingRole::Contributes
            } else {
                StageDecidingRole::DoesNotDecide
            },
            findings: Some(prelim_passes),
            stop_reason: None,
            exclusive_mandatory_work: Some(prelim_delta),
        });
        if prelim_changed && observer.wants_snapshots() {
            observer.on_snapshot(SnapshotKind::PostPrelim, candidate);
        }
    }

    // Candidate guard runs before authorized NFC.
    let cand_pass_idx = provenance.edit_map.passes().len();
    let mut saw_contextual_trigger = false;
    if !plan.has_candidate_matchers() {
        observer.on_stage(StageObservationRecord {
            stage: SemanticStage::CandidateChecks,
            implementation_pass: None,
            disposition: StageDisposition::OmittedByPolicy,
            completion: StageCompletion::Completed,
            establishment: StageEstablishment::ByConstruction,
            result: StageResult::Satisfied,
            deciding_role: StageDecidingRole::DoesNotDecide,
            findings: Some(0),
            stop_reason: None,
            exclusive_mandatory_work: Some(0),
        });
    } else {
        let cand_before = acct.work.spent();
        match check_matchers_with_triggers_observed(
            edition,
            plan.candidate_matchers(),
            packs,
            candidate,
            acct,
            &mut saw_contextual_trigger,
            SemanticStage::CandidateChecks,
            RuleEventKind::CandidateMatcher,
            observer,
        ) {
            Ok(Some(m)) => {
                let attr =
                    match attribute_pass_span(&provenance.edit_map, cand_pass_idx, &m.span, acct) {
                        Ok(attr) => attr,
                        Err(ex) => {
                            let cand_delta = acct.work.spent().saturating_sub(cand_before);
                            observer.on_stage(StageObservationRecord {
                                stage: SemanticStage::CandidateChecks,
                                implementation_pass: Some("candidate-guard-scan"),
                                disposition: StageDisposition::Executed,
                                completion: StageCompletion::Interrupted,
                                establishment: StageEstablishment::Scanned,
                                result: StageResult::Unknown,
                                deciding_role: StageDecidingRole::Decides,
                                findings: None,
                                stop_reason: Some(exhaustion_reason(ex)),
                                exclusive_mandatory_work: Some(cand_delta),
                            });
                            emit_unreached_range(observer, 4, 7, "stopped at candidate-checks");
                            return CoreOutcome::Incomplete(ex);
                        }
                    };
                let cand_delta = acct.work.spent().saturating_sub(cand_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::CandidateChecks,
                    implementation_pass: Some("candidate-guard-scan"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::ShortCircuited,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Matched,
                    deciding_role: StageDecidingRole::Decides,
                    findings: Some(1),
                    stop_reason: Some("refused by candidate rule"),
                    exclusive_mandatory_work: Some(cand_delta),
                });
                emit_unreached_range(observer, 4, 7, "stopped at candidate-checks");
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
            Ok(None) => {
                let cand_delta = acct.work.spent().saturating_sub(cand_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::CandidateChecks,
                    implementation_pass: Some("candidate-guard-scan"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Completed,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Satisfied,
                    deciding_role: StageDecidingRole::DoesNotDecide,
                    findings: Some(0),
                    stop_reason: None,
                    exclusive_mandatory_work: Some(cand_delta),
                });
            }
            Err(ex) => {
                let cand_delta = acct.work.spent().saturating_sub(cand_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::CandidateChecks,
                    implementation_pass: Some("candidate-guard-scan"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Interrupted,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Unknown,
                    deciding_role: StageDecidingRole::Decides,
                    findings: None,
                    stop_reason: Some(exhaustion_reason(ex)),
                    exclusive_mandatory_work: Some(cand_delta),
                });
                emit_unreached_range(observer, 4, 7, "stopped at candidate-checks");
                return CoreOutcome::Incomplete(ex);
            }
        }
    }

    // Authorized NFC.
    let mut nfc_changed = false;
    if !plan.repair_nfc {
        observer.on_stage(StageObservationRecord {
            stage: SemanticStage::NfcRepair,
            implementation_pass: None,
            disposition: StageDisposition::OmittedByPolicy,
            completion: StageCompletion::Completed,
            establishment: StageEstablishment::ByConstruction,
            result: StageResult::Unchanged,
            deciding_role: StageDecidingRole::DoesNotDecide,
            findings: Some(0),
            stop_reason: None,
            exclusive_mandatory_work: Some(0),
        });
    } else {
        let nfc_before = acct.work.spent();
        match rewrite::apply_repair(
            edition,
            RuleId::NON_NFC_V1,
            candidate,
            &mut output_buf.inner,
            &mut output_buf.requested_cap,
            output_limit,
            acct,
        ) {
            Ok(rewrite::PassOutcome::Unchanged) => {
                let nfc_delta = acct.work.spent().saturating_sub(nfc_before);
                if observer.wants_rule_events() {
                    observer.on_rule(RuleTraceEvent {
                        stage: SemanticStage::NfcRepair,
                        kind: RuleEventKind::NfcRepair,
                        matcher: PolicyMatcher::Rule(RuleId::NON_NFC_V1),
                        matched: false,
                        changed: false,
                        span: None,
                        work_delta: nfc_delta,
                    });
                }
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::NfcRepair,
                    implementation_pass: Some("uax15-nfc-segment-repair"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Completed,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Unchanged,
                    deciding_role: StageDecidingRole::DoesNotDecide,
                    findings: Some(0),
                    stop_reason: None,
                    exclusive_mandatory_work: Some(nfc_delta),
                });
            }
            Ok(rewrite::PassOutcome::Changed { pass, replacements }) => {
                if let Err(ex) = provenance.push_pass(pass, replacements, acct) {
                    let nfc_delta = acct.work.spent().saturating_sub(nfc_before);
                    if observer.wants_rule_events() {
                        observer.on_rule(RuleTraceEvent {
                            stage: SemanticStage::NfcRepair,
                            kind: RuleEventKind::NfcRepair,
                            matcher: PolicyMatcher::Rule(RuleId::NON_NFC_V1),
                            matched: true,
                            changed: true,
                            span: None,
                            work_delta: nfc_delta,
                        });
                    }
                    observer.on_stage(StageObservationRecord {
                        stage: SemanticStage::NfcRepair,
                        implementation_pass: Some("uax15-nfc-segment-repair"),
                        disposition: StageDisposition::Executed,
                        completion: StageCompletion::Interrupted,
                        establishment: StageEstablishment::Scanned,
                        result: StageResult::Unknown,
                        deciding_role: StageDecidingRole::Decides,
                        findings: None,
                        stop_reason: Some(exhaustion_reason(ex)),
                        exclusive_mandatory_work: Some(nfc_delta),
                    });
                    emit_unreached_range(observer, 5, 7, "stopped at nfc-repair");
                    return CoreOutcome::Incomplete(ex);
                }
                let nfc_delta = acct.work.spent().saturating_sub(nfc_before);
                if observer.wants_rule_events() {
                    observer.on_rule(RuleTraceEvent {
                        stage: SemanticStage::NfcRepair,
                        kind: RuleEventKind::NfcRepair,
                        matcher: PolicyMatcher::Rule(RuleId::NON_NFC_V1),
                        matched: true,
                        changed: true,
                        span: None,
                        work_delta: nfc_delta,
                    });
                }
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::NfcRepair,
                    implementation_pass: Some("uax15-nfc-segment-repair"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Completed,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Changed,
                    deciding_role: StageDecidingRole::Contributes,
                    findings: Some(1),
                    stop_reason: None,
                    exclusive_mandatory_work: Some(nfc_delta),
                });
                std::mem::swap(output_buf, temporary_buf);
                candidate = temporary_buf.inner.as_str();
                changed = true;
                nfc_changed = true;
                if observer.wants_snapshots() {
                    observer.on_snapshot(SnapshotKind::PostNfc, candidate);
                }
            }
            Ok(rewrite::PassOutcome::Conflict { mut sources, .. }) => {
                sources.release(acct);
                let nfc_delta = acct.work.spent().saturating_sub(nfc_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::NfcRepair,
                    implementation_pass: Some("uax15-nfc-segment-repair"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Interrupted,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Unknown,
                    deciding_role: StageDecidingRole::Decides,
                    findings: None,
                    stop_reason: Some("internal"),
                    exclusive_mandatory_work: Some(nfc_delta),
                });
                emit_unreached_range(observer, 5, 7, "stopped at nfc-repair");
                return CoreOutcome::Incomplete(Exhaustion::Internal);
            }
            Err(ex) => {
                let nfc_delta = acct.work.spent().saturating_sub(nfc_before);
                if observer.wants_rule_events() {
                    observer.on_rule(RuleTraceEvent {
                        stage: SemanticStage::NfcRepair,
                        kind: RuleEventKind::NfcRepair,
                        matcher: PolicyMatcher::Rule(RuleId::NON_NFC_V1),
                        matched: false,
                        changed: false,
                        span: None,
                        work_delta: nfc_delta,
                    });
                }
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::NfcRepair,
                    implementation_pass: Some("uax15-nfc-segment-repair"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Interrupted,
                    establishment: StageEstablishment::Scanned,
                    result: StageResult::Unknown,
                    deciding_role: StageDecidingRole::Decides,
                    findings: None,
                    stop_reason: Some(exhaustion_reason(ex)),
                    exclusive_mandatory_work: Some(nfc_delta),
                });
                emit_unreached_range(observer, 5, 7, "stopped at nfc-repair");
                return CoreOutcome::Incomplete(ex);
            }
        }
    }

    // Output guard runs once in priority order over active output matchers.
    let output_pass_idx = provenance.edit_map.passes().len();
    let skip_output_after_nfc = allow_nfc_closure_skip
        && nfc_changed
        && plan.can_skip_output_after_nfc
        && !saw_contextual_trigger;
    if skip_output_after_nfc {
        observer.on_stage(StageObservationRecord {
            stage: SemanticStage::Postconditions,
            implementation_pass: Some("nfc-closure-skip-proof"),
            disposition: StageDisposition::Executed,
            completion: StageCompletion::ShortCircuited,
            establishment: StageEstablishment::ByConstruction,
            result: StageResult::Satisfied,
            deciding_role: StageDecidingRole::DoesNotDecide,
            findings: Some(0),
            stop_reason: Some("output guards proved preserved under NFC closure"),
            exclusive_mandatory_work: Some(0),
        });
    } else {
        let has_active_post = if nfc_changed {
            plan.has_output_matchers_after_nfc()
        } else {
            plan.has_postcondition_matchers()
        };
        if !has_active_post {
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::Postconditions,
                implementation_pass: None,
                disposition: StageDisposition::OmittedByPolicy,
                completion: StageCompletion::Completed,
                establishment: StageEstablishment::ByConstruction,
                result: StageResult::Satisfied,
                deciding_role: StageDecidingRole::DoesNotDecide,
                findings: Some(0),
                stop_reason: None,
                exclusive_mandatory_work: Some(0),
            });
        } else {
            let post_before = acct.work.spent();
            let mut dummy_trigger = false;
            let out_match_res = if nfc_changed {
                check_matchers_with_triggers_observed(
                    edition,
                    plan.output_matchers_after_nfc(),
                    packs,
                    candidate,
                    acct,
                    &mut dummy_trigger,
                    SemanticStage::Postconditions,
                    RuleEventKind::PostconditionMatcher,
                    observer,
                )
            } else {
                check_matchers_with_triggers_observed(
                    edition,
                    plan.postcondition_matchers(),
                    packs,
                    candidate,
                    acct,
                    &mut dummy_trigger,
                    SemanticStage::Postconditions,
                    RuleEventKind::PostconditionMatcher,
                    observer,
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
                            let post_delta = acct.work.spent().saturating_sub(post_before);
                            observer.on_stage(StageObservationRecord {
                                stage: SemanticStage::Postconditions,
                                implementation_pass: Some("output-guard-scan"),
                                disposition: StageDisposition::Executed,
                                completion: StageCompletion::Interrupted,
                                establishment: StageEstablishment::Scanned,
                                result: StageResult::Unknown,
                                deciding_role: StageDecidingRole::Decides,
                                findings: None,
                                stop_reason: Some(exhaustion_reason(ex)),
                                exclusive_mandatory_work: Some(post_delta),
                            });
                            emit_unreached_range(observer, 6, 7, "stopped at postconditions");
                            return CoreOutcome::Incomplete(ex);
                        }
                    };
                    let post_delta = acct.work.spent().saturating_sub(post_before);
                    observer.on_stage(StageObservationRecord {
                        stage: SemanticStage::Postconditions,
                        implementation_pass: Some("output-guard-scan"),
                        disposition: StageDisposition::Executed,
                        completion: StageCompletion::ShortCircuited,
                        establishment: StageEstablishment::Scanned,
                        result: StageResult::Matched,
                        deciding_role: StageDecidingRole::Decides,
                        findings: Some(1),
                        stop_reason: Some(if m.is_repair_postcondition {
                            "repair postcondition still matched"
                        } else {
                            "refused by output guard"
                        }),
                        exclusive_mandatory_work: Some(post_delta),
                    });
                    emit_unreached_range(observer, 6, 7, "stopped at postconditions");
                    if changed {
                        std::mem::swap(output_buf, temporary_buf);
                    }
                    let detail = if m.is_repair_postcondition {
                        let PolicyMatcher::Rule(rule) = m.matcher else {
                            return CoreOutcome::Incomplete(Exhaustion::Internal);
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
                Ok(None) => {
                    let post_delta = acct.work.spent().saturating_sub(post_before);
                    observer.on_stage(StageObservationRecord {
                        stage: SemanticStage::Postconditions,
                        implementation_pass: Some("output-guard-scan"),
                        disposition: StageDisposition::Executed,
                        completion: StageCompletion::Completed,
                        establishment: StageEstablishment::Scanned,
                        result: StageResult::Satisfied,
                        deciding_role: StageDecidingRole::DoesNotDecide,
                        findings: Some(0),
                        stop_reason: None,
                        exclusive_mandatory_work: Some(post_delta),
                    });
                }
                Err(ex) => {
                    let post_delta = acct.work.spent().saturating_sub(post_before);
                    observer.on_stage(StageObservationRecord {
                        stage: SemanticStage::Postconditions,
                        implementation_pass: Some("output-guard-scan"),
                        disposition: StageDisposition::Executed,
                        completion: StageCompletion::Interrupted,
                        establishment: StageEstablishment::Scanned,
                        result: StageResult::Unknown,
                        deciding_role: StageDecidingRole::Decides,
                        findings: None,
                        stop_reason: Some(exhaustion_reason(ex)),
                        exclusive_mandatory_work: Some(post_delta),
                    });
                    emit_unreached_range(observer, 6, 7, "stopped at postconditions");
                    return CoreOutcome::Incomplete(ex);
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

    let limits_before = acct.work.spent();
    let has_limits = plan.has_any_limits();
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
            let limits_delta = acct.work.spent().saturating_sub(limits_before);
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::OutputLimits,
                implementation_pass: if has_limits {
                    Some("output-meter")
                } else {
                    None
                },
                disposition: if has_limits {
                    StageDisposition::Executed
                } else {
                    StageDisposition::OmittedByPolicy
                },
                completion: StageCompletion::Completed,
                establishment: if !has_limits {
                    StageEstablishment::ByConstruction
                } else if plan.needs_output_counts {
                    StageEstablishment::Scanned
                } else {
                    StageEstablishment::Reused
                },
                result: StageResult::Satisfied,
                deciding_role: StageDecidingRole::DoesNotDecide,
                findings: Some(0),
                stop_reason: None,
                exclusive_mandatory_work: Some(limits_delta),
            });

            let ledger_before = acct.work.spent();
            if (changed || !decoded_already_charged)
                && let Err(ex) = require_output_bytes(cand_bytes, output_limit)
            {
                let ledger_delta = acct.work.spent().saturating_sub(ledger_before);
                observer.on_stage(StageObservationRecord {
                    stage: SemanticStage::AttributionLedger,
                    implementation_pass: Some("coalesced-repair-ledger"),
                    disposition: StageDisposition::Executed,
                    completion: StageCompletion::Interrupted,
                    establishment: StageEstablishment::NotEstablished,
                    result: StageResult::Unknown,
                    deciding_role: StageDecidingRole::Decides,
                    findings: None,
                    stop_reason: Some(exhaustion_reason(ex)),
                    exclusive_mandatory_work: Some(ledger_delta),
                });
                return CoreOutcome::Incomplete(ex);
            }
            let ledger = match provenance.build_ledger(acct) {
                Ok(ledger) => ledger,
                Err(ex) => {
                    let ledger_delta = acct.work.spent().saturating_sub(ledger_before);
                    observer.on_stage(StageObservationRecord {
                        stage: SemanticStage::AttributionLedger,
                        implementation_pass: Some("coalesced-repair-ledger"),
                        disposition: StageDisposition::Executed,
                        completion: StageCompletion::Interrupted,
                        establishment: StageEstablishment::NotEstablished,
                        result: StageResult::Unknown,
                        deciding_role: StageDecidingRole::Decides,
                        findings: None,
                        stop_reason: Some(exhaustion_reason(ex)),
                        exclusive_mandatory_work: Some(ledger_delta),
                    });
                    return CoreOutcome::Incomplete(ex);
                }
            };
            let ledger_delta = acct.work.spent().saturating_sub(ledger_before);
            let ledger_count = ledger.records().len();
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::AttributionLedger,
                implementation_pass: Some("coalesced-repair-ledger"),
                disposition: StageDisposition::Executed,
                completion: StageCompletion::Completed,
                establishment: if ledger_count == 0 {
                    StageEstablishment::ByConstruction
                } else {
                    StageEstablishment::Scanned
                },
                result: if ledger_count == 0 {
                    StageResult::Unchanged
                } else {
                    StageResult::Changed
                },
                deciding_role: if ledger_count == 0 {
                    StageDecidingRole::DoesNotDecide
                } else {
                    StageDecidingRole::Contributes
                },
                findings: Some(ledger_count),
                stop_reason: None,
                exclusive_mandatory_work: Some(ledger_delta),
            });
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
        }) => {
            let limits_delta = acct.work.spent().saturating_sub(limits_before);
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::OutputLimits,
                implementation_pass: Some("output-meter"),
                disposition: StageDisposition::Executed,
                completion: StageCompletion::ShortCircuited,
                establishment: if plan.needs_output_counts {
                    StageEstablishment::Scanned
                } else {
                    StageEstablishment::Reused
                },
                result: StageResult::Matched,
                deciding_role: StageDecidingRole::Decides,
                findings: Some(1),
                stop_reason: Some("max-limit-exceeded"),
                exclusive_mandatory_work: Some(limits_delta),
            });
            emit_unreached_range(observer, 7, 7, "stopped at output-limits");
            CoreOutcome::Refuse {
                changed,
                detail: RefusalDetail::MaxLimit {
                    deciding,
                    exceeded,
                    attribution,
                    counts,
                    cand_bytes,
                },
            }
        }
        Ok(LimitOutcome::RefuseMin {
            unit,
            min,
            actual,
            attribution,
            counts,
        }) => {
            let limits_delta = acct.work.spent().saturating_sub(limits_before);
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::OutputLimits,
                implementation_pass: Some("output-meter"),
                disposition: StageDisposition::Executed,
                completion: StageCompletion::ShortCircuited,
                establishment: if plan.needs_output_counts {
                    StageEstablishment::Scanned
                } else {
                    StageEstablishment::Reused
                },
                result: StageResult::Matched,
                deciding_role: StageDecidingRole::Decides,
                findings: Some(1),
                stop_reason: Some("min-limit-not-met"),
                exclusive_mandatory_work: Some(limits_delta),
            });
            emit_unreached_range(observer, 7, 7, "stopped at output-limits");
            CoreOutcome::Refuse {
                changed,
                detail: RefusalDetail::MinLimit {
                    unit,
                    min,
                    actual,
                    attribution,
                    counts,
                    cand_bytes,
                },
            }
        }
        Err(ex) => {
            let limits_delta = acct.work.spent().saturating_sub(limits_before);
            observer.on_stage(StageObservationRecord {
                stage: SemanticStage::OutputLimits,
                implementation_pass: Some("output-meter"),
                disposition: StageDisposition::Executed,
                completion: StageCompletion::Interrupted,
                establishment: StageEstablishment::Scanned,
                result: StageResult::Unknown,
                deciding_role: StageDecidingRole::Decides,
                findings: None,
                stop_reason: Some(exhaustion_reason(ex)),
                exclusive_mandatory_work: Some(limits_delta),
            });
            emit_unreached_range(observer, 7, 7, "stopped at output-limits");
            CoreOutcome::Incomplete(ex)
        }
    }
}

#[cfg(all(test, feature = "edition-u18", feature = "emoji-data"))]
pub(crate) fn check_matchers_for_test(
    edition: Edition,
    matchers: impl Iterator<Item = crate::profile::CompiledMatcher>,
    packs: Option<&crate::PackSet>,
    candidate: &str,
    work: &mut WorkMeter<'_>,
) -> Result<Option<DecidingMatch>, Exhaustion> {
    let mut acct = Accounting::new(WorkMeter::with_cancel(work.remaining(), None), None);
    let res = check_matchers(edition, matchers, packs, candidate, &mut acct);
    let spent = acct.work.spent();
    if spent > 0 {
        let _ = work.charge_u64(spent);
    }
    res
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
    let mut noop = crate::trace::NoopObserver;
    check_matchers_with_triggers_observed(
        edition,
        matchers,
        packs,
        candidate,
        acct,
        &mut saw_trigger,
        SemanticStage::CandidateChecks,
        RuleEventKind::CandidateMatcher,
        &mut noop,
    )
}

#[allow(clippy::too_many_arguments)]
fn check_matchers_with_triggers_observed<O: EvaluationObserver>(
    edition: Edition,
    matchers: impl Iterator<Item = crate::profile::CompiledMatcher>,
    packs: Option<&crate::PackSet>,
    candidate: &str,
    acct: &mut Accounting<'_>,
    saw_trigger: &mut bool,
    stage: SemanticStage,
    rule_kind: RuleEventKind,
    observer: &mut O,
) -> Result<Option<DecidingMatch>, Exhaustion> {
    for entry in matchers {
        let rule_before = if observer.wants_rule_events() {
            acct.work.spent()
        } else {
            0
        };
        let mut pending_kind: Option<FindingKind> = None;
        let mut decided: Option<DecidingMatch> = None;
        let res = match entry.matcher {
            PolicyMatcher::Repertoire => {
                let packs = packs.ok_or(Exhaustion::Internal)?;
                crate::profile::repertoire::matches_with_triggers(
                    edition,
                    packs,
                    candidate,
                    &mut acct.work,
                    saw_trigger,
                    |span, kind, _| {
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
                scan::run_non_nfc(edition, candidate, true, acct, |span, _| {
                    decided = Some(DecidingMatch {
                        matcher: entry.matcher,
                        kind: pending_kind.unwrap_or(FindingKind::NonNfc),
                        is_repair_postcondition: entry.is_repair_postcondition,
                        span,
                    });
                    Ok(MatchControl::Decided(()))
                })
            }
            PolicyMatcher::Rule(rule) => scan::run_rule(
                edition,
                candidate,
                true,
                rule,
                &mut acct.work,
                |span, kind, _| {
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
            ),
        };
        match res {
            Ok(control) => {
                if observer.wants_rule_events() {
                    let rule_delta = acct.work.spent().saturating_sub(rule_before);
                    observer.on_rule(RuleTraceEvent {
                        stage,
                        kind: rule_kind,
                        matcher: entry.matcher,
                        matched: matches!(control, MatchControl::Decided(())),
                        changed: false,
                        span: decided.as_ref().map(|d| (d.span.start, d.span.end)),
                        work_delta: rule_delta,
                    });
                }
                if matches!(control, MatchControl::Decided(())) {
                    return Ok(Some(decided.ok_or(Exhaustion::Internal)?));
                }
            }
            Err(ex) => {
                if observer.wants_rule_events() {
                    let rule_delta = acct.work.spent().saturating_sub(rule_before);
                    observer.on_rule(RuleTraceEvent {
                        stage,
                        kind: rule_kind,
                        matcher: entry.matcher,
                        matched: false,
                        changed: false,
                        span: None,
                        work_delta: rule_delta,
                    });
                }
                return Err(ex);
            }
        }
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn finish_pass_evaluation_observed<'a, O: EvaluationObserver>(
    profile: &Profile,
    policy: PolicyIdentity,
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
    mandatory_edit_map: Option<(EditMap, EditMap)>,
    exec_source: Option<(SourceId, Option<WeakIdentity>)>,
    opt_acct: &mut Accounting<'_>,
    usage: &mut ExecutionUsage,
    observer: &mut O,
) -> Evaluation<'a> {
    let edition = profile.edition();
    let resolved = profile.resolved_policy();
    let decoded = decoded_override.unwrap_or(&output_text);
    let (input_counts, candidate_counts, output_counts, counts_state) = if options.counts {
        compute_pass_counts(
            edition,
            decoded,
            &output_text,
            &ledger,
            fast_counts,
            resolved,
            opt_acct,
        )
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
            opt_acct,
        )
    } else {
        (Vec::new(), SectionState::Omitted, 0)
    };

    let limits = build_limit_reports(
        resolved,
        &[None; 4],
        mandatory_output_counts.or(output_counts),
        Some(output_bytes),
    );

    let (accepted_edit_map, report_edit_map, edit_map_state) = if let Some((acc_map, rep_map)) =
        mandatory_edit_map
    {
        (Some(acc_map), Some(rep_map), SectionState::Complete)
    } else if options.edit_map {
        if let Err(ex) = opt_acct.work.charge_u64(1) {
            (None, None, SectionState::Incomplete(ex))
        } else {
            match edit_map.try_clone_tracked(opt_acct.storage.as_deref_mut()) {
                Ok(acc_map) => match edit_map.try_clone_tracked(opt_acct.storage.as_deref_mut()) {
                    Ok(rep_map) => (Some(acc_map), Some(rep_map), SectionState::Complete),
                    Err(sf) => (
                        None,
                        None,
                        SectionState::Incomplete(Accounting::map_storage_fail(sf)),
                    ),
                },
                Err(sf) => (
                    None,
                    None,
                    SectionState::Incomplete(Accounting::map_storage_fail(sf)),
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

    usage.optional_work = usage.optional_work.saturating_add(opt_acct.work.spent());
    if let Some(storage) = opt_acct.storage.as_deref() {
        usage.peak_optional_storage_bytes =
            usage.peak_optional_storage_bytes.max(storage.peak_bytes());
    }

    let any_opt_requested =
        options.counts || options.findings > 0 || options.observations > 0 || options.edit_map;
    let any_opt_incomplete = matches!(counts_state, SectionState::Incomplete(_))
        || matches!(findings_state, SectionState::Incomplete(_))
        || matches!(observations_state, SectionState::Incomplete(_))
        || matches!(edit_map_state, SectionState::Incomplete(_));
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::OptionalReports,
        implementation_pass: if any_opt_requested {
            Some("optional-report-builders")
        } else {
            None
        },
        disposition: if any_opt_requested {
            StageDisposition::Executed
        } else {
            StageDisposition::OmittedByPolicy
        },
        completion: if any_opt_incomplete {
            StageCompletion::Interrupted
        } else {
            StageCompletion::Completed
        },
        establishment: if any_opt_requested {
            StageEstablishment::Scanned
        } else {
            StageEstablishment::ByConstruction
        },
        result: if any_opt_requested {
            StageResult::Satisfied
        } else {
            StageResult::Unchanged
        },
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(0),
        stop_reason: if any_opt_incomplete {
            Some("optional report budget exhausted")
        } else {
            None
        },
        exclusive_mandatory_work: Some(0),
    });
    observer.on_finish(usage.work, usage.optional_work);

    let (source_id, execution_identity) = match exec_source {
        Some((id, weak)) => (Some(id), weak),
        None => (None, None),
    };
    let accepted = Accepted {
        text: output_text,
        policy,
        ledger,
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
        sources: SourceList::from_3(orig_info, dec_info, output_info),
        findings: Vec::new(),
        omitted_findings: 0,
        observations,
        omitted_observations,
        edit_map: report_edit_map,
        limits,
        usage: *usage,
    };
    Evaluation {
        outcome: Outcome::Pass(accepted),
        report,
        policy,
        _borrow: PhantomData,
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_refusal_evaluation_observed<'a, O: EvaluationObserver>(
    profile: &Profile,
    detail: RefusalDetail,
    policy: PolicyIdentity,
    decoded_override: Option<&str>,
    owned_candidate: Option<Cow<'a, str>>,
    consumed_signature: Option<Span>,
    provenance: &Provenance,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    refused_cand_id: SourceId,
    options: &ReportOptions,
    output_limit: u64,
    opt_acct: &mut Accounting<'_>,
    usage: &mut ExecutionUsage,
    observer: &mut O,
) -> Evaluation<'a> {
    let orig_id = orig_info.id();
    let edition = profile.edition();
    let resolved = profile.resolved_policy();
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
    let mut reconstruct_err: Option<Exhaustion> = None;
    let (candidate_str_opt, prelim_decoded_holder): (Option<Cow<'a, str>>, Option<Cow<'a, str>>) =
        if is_prelim_conflict {
            (None, owned_candidate)
        } else {
            let cand = match owned_candidate {
                Some(c) => Some(c),
                None if needs_candidate_text && !provenance.edit_map.passes().is_empty() => {
                    let dec = decoded_override.unwrap_or("");
                    match reconstruct_stage_text(dec, provenance, resolved, false, opt_acct) {
                        Ok(Some(ts)) => {
                            reconstructed_cand = Some(ts);
                            None
                        }
                        Ok(None) => None,
                        Err(ex) => {
                            reconstruct_err = Some(ex);
                            None
                        }
                    }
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
            reconstruct_err,
            stage_for_findings,
            &reason,
            provenance,
            resolved,
            mandatory_counts,
            opt_acct,
        )
    } else {
        (None, None, None, SectionState::Omitted)
    };

    let (findings, findings_state, omitted_findings) = if options.findings == 0 {
        (Vec::new(), SectionState::Omitted, 0)
    } else if let Some(stage) = stage_for_findings {
        if let Some(ex) = reconstruct_err
            && candidate_as_str.is_none()
        {
            (Vec::new(), SectionState::Incomplete(ex), 0)
        } else {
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
                    opt_acct,
                ),
                StageKind::Output if nfc_changed => collect_policy_findings(
                    edition,
                    plan.output_matchers_after_nfc(),
                    packs,
                    stage_text,
                    pass_idx,
                    &provenance.edit_map,
                    cap,
                    opt_acct,
                ),
                StageKind::Output => collect_policy_findings(
                    edition,
                    plan.postcondition_matchers(),
                    packs,
                    stage_text,
                    pass_idx,
                    &provenance.edit_map,
                    cap,
                    opt_acct,
                ),
            }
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
            opt_acct,
        )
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

    let diagnostic_candidate = if options.refused_candidate && !is_prelim_conflict {
        if let Some(ts) = reconstructed_cand.take() {
            if u64::try_from(ts.inner.len()).unwrap_or(u64::MAX) <= output_limit {
                Some(Cow::Owned(ts.inner))
            } else {
                let mut ts = ts;
                ts.release(opt_acct.storage.as_deref_mut());
                None
            }
        } else if let Some(cand) = candidate_str_opt.as_ref() {
            if u64::try_from(cand.len()).unwrap_or(u64::MAX) <= output_limit {
                match cand {
                    Cow::Borrowed(s) => Some(Cow::Borrowed(*s)),
                    Cow::Owned(s) => {
                        let mut owned = String::new();
                        let mut cap = 0usize;
                        opt_acct
                            .push_str_tracked(&mut owned, &mut cap, s)
                            .ok()
                            .map(|()| Cow::Owned(owned))
                    }
                }
            } else {
                None
            }
        } else if provenance.edit_map.passes().is_empty()
            && u64::try_from(decoded.len()).unwrap_or(u64::MAX) <= output_limit
        {
            let mut owned = String::new();
            let mut cap = 0usize;
            opt_acct
                .push_str_tracked(&mut owned, &mut cap, decoded)
                .ok()
                .map(|()| Cow::Owned(owned))
        } else {
            None
        }
    } else {
        if let Some(mut ts) = reconstructed_cand.take() {
            ts.release(opt_acct.storage.as_deref_mut());
        }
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

    usage.optional_work = usage.optional_work.saturating_add(opt_acct.work.spent());
    if let Some(storage) = opt_acct.storage.as_deref() {
        usage.peak_optional_storage_bytes =
            usage.peak_optional_storage_bytes.max(storage.peak_bytes());
    }

    let any_opt_requested = options.counts
        || options.findings > 0
        || options.observations > 0
        || options.refused_candidate;
    let any_opt_incomplete = matches!(counts_state, SectionState::Incomplete(_))
        || matches!(findings_state, SectionState::Incomplete(_))
        || matches!(observations_state, SectionState::Incomplete(_))
        || (options.refused_candidate && !is_prelim_conflict && diagnostic_candidate.is_none());
    observer.on_stage(StageObservationRecord {
        stage: SemanticStage::OptionalReports,
        implementation_pass: if any_opt_requested {
            Some("optional-report-builders")
        } else {
            None
        },
        disposition: if any_opt_requested {
            StageDisposition::Executed
        } else {
            StageDisposition::OmittedByPolicy
        },
        completion: if any_opt_incomplete {
            StageCompletion::Interrupted
        } else {
            StageCompletion::Completed
        },
        establishment: if any_opt_requested {
            StageEstablishment::Scanned
        } else {
            StageEstablishment::ByConstruction
        },
        result: if any_opt_requested {
            StageResult::Satisfied
        } else {
            StageResult::Unchanged
        },
        deciding_role: StageDecidingRole::DoesNotDecide,
        findings: Some(findings.len()),
        stop_reason: if any_opt_incomplete {
            Some("optional report budget exhausted")
        } else {
            None
        },
        exclusive_mandatory_work: Some(0),
    });
    observer.on_finish(usage.work, usage.optional_work);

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
        edit_map: None,
        limits,
        usage: *usage,
    };
    Evaluation {
        outcome: Outcome::Refuse(refused),
        report,
        policy,
        _borrow: PhantomData,
    }
}

fn policy_identity(profile: &Profile) -> PolicyIdentity {
    PolicyIdentity {
        edition: profile.edition(),
        field: profile.field_id(),
        policy_digest: Some(profile.digest_bytes()),
    }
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
    policy: PolicyIdentity,
    usage: ExecutionUsage,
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
        edit_map: None,
        limits: LimitList::empty(),
        usage,
    };
    Evaluation {
        outcome: Outcome::Refuse(refused),
        report,
        policy,
        _borrow: PhantomData,
    }
}

fn incomplete_evaluation<'a>(
    exhaustion: Exhaustion,
    policy: PolicyIdentity,
    sources: SourceList,
    options: &ReportOptions,
    usage: ExecutionUsage,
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
        edit_map: None,
        limits: LimitList::empty(),
        usage,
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

fn map_span_compute_err(err: SpanComputeError<Exhaustion>) -> Exhaustion {
    match err {
        SpanComputeError::Meter(ex) => ex,
        SpanComputeError::AllocationFailed => Exhaustion::AllocationFailed,
        SpanComputeError::WorkingStorage => Exhaustion::WorkingStorage,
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
    edit_map
        .try_attribute_pass_range_tracked(
            pass_idx,
            start,
            end,
            &mut acct.work,
            acct.storage.as_deref_mut(),
        )
        .map_err(map_span_compute_err)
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
            &mut acct.work,
            acct.storage.as_deref_mut(),
        ) {
            Ok(out) => out,
            Err(err) => {
                exact_spans.release(acct.storage.as_deref_mut());
                return Err(map_span_compute_err(err));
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
    acct.work.check_cancelled()?;
    if output_bytes > edit_map.output_len() {
        return Ok(Span::new(
            edit_map.original_source().id(),
            0,
            edit_map.ingress().original_len(),
        )
        .map_or(Attribution::Unavailable, Attribution::Covering));
    }
    let attr = edit_map
        .attribute_output_range_tracked(
            0,
            output_bytes,
            &mut acct.work,
            acct.storage.as_deref_mut(),
        )
        .map_err(map_span_compute_err)?;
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

fn measure_str(
    edition: Edition,
    text: &str,
    work: &mut WorkMeter<'_>,
) -> Result<Counts, Exhaustion> {
    let mut meter = OutputMeter::new(edition, [None; 4]);
    let mut chars = text.char_indices();
    while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
        meter.scalar(offset, scalar);
    }
    Ok(meter.into_counts())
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
    resolved: &ResolvedPolicy,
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

fn compute_pass_counts(
    edition: Edition,
    decoded: &str,
    output: &str,
    ledger: &RepairLedger,
    fast_counts: Option<Counts>,
    resolved: &ResolvedPolicy,
    acct: &mut Accounting<'_>,
) -> (Option<Counts>, Option<Counts>, Option<Counts>, SectionState) {
    if ledger.is_empty()
        && let Some(counts) = fast_counts
    {
        if let Err(ex) = acct
            .work
            .charge_u64(u64::try_from(counts.scalars).unwrap_or(u64::MAX))
        {
            return (None, None, None, SectionState::Incomplete(ex));
        }
        return (
            Some(counts),
            Some(counts),
            Some(counts),
            SectionState::Complete,
        );
    }
    let input_counts = match measure_str(edition, decoded, &mut acct.work) {
        Ok(counts) => counts,
        Err(ex) => return (None, None, None, SectionState::Incomplete(ex)),
    };
    let output_counts = if ledger.is_empty() {
        input_counts
    } else {
        match measure_str(edition, output, &mut acct.work) {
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
        let has_non_nfc = ledger
            .records()
            .iter()
            .any(|r| r.rule() != RuleId::NON_NFC_V1);
        if !has_non_nfc {
            input_counts
        } else {
            let mut pre_nfc = match RepairLedger::replay_records_tracked(
                ledger
                    .records()
                    .iter()
                    .filter(|r| r.rule() != RuleId::NON_NFC_V1),
                decoded,
                resolved,
                acct,
            ) {
                Ok(pre_nfc) => pre_nfc,
                Err(ex) => {
                    return (
                        Some(input_counts),
                        None,
                        Some(output_counts),
                        SectionState::Incomplete(ex),
                    );
                }
            };
            let res = measure_str(edition, pre_nfc.as_str(), &mut acct.work);
            pre_nfc.release(acct.storage.as_deref_mut());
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
    reconstruct_err: Option<Exhaustion>,
    stage: Option<StageKind>,
    reason: &RefusalReason,
    provenance: &Provenance,
    resolved: &ResolvedPolicy,
    mandatory_counts: Option<Counts>,
    acct: &mut Accounting<'_>,
) -> (Option<Counts>, Option<Counts>, Option<Counts>, SectionState) {
    let input_counts = match measure_str(edition, decoded, &mut acct.work) {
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

    if stage == Some(StageKind::Candidate) {
        let cand_counts = if provenance.edit_map.passes().is_empty() {
            Some(input_counts)
        } else if let Some(cand) = candidate_text {
            match measure_str(edition, cand, &mut acct.work) {
                Ok(counts) => Some(counts),
                Err(ex) => {
                    return (Some(input_counts), None, None, SectionState::Incomplete(ex));
                }
            }
        } else if let Some(ex) = reconstruct_err {
            return (Some(input_counts), None, None, SectionState::Incomplete(ex));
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
    } else if provenance.edit_map.passes().is_empty() {
        Some(input_counts)
    } else if let Some(cand) = candidate_text {
        match measure_str(edition, cand, &mut acct.work) {
            Ok(counts) => Some(counts),
            Err(ex) => {
                return (Some(input_counts), None, None, SectionState::Incomplete(ex));
            }
        }
    } else if let Some(ex) = reconstruct_err {
        return (Some(input_counts), None, None, SectionState::Incomplete(ex));
    } else {
        None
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
        match reconstruct_stage_text(decoded, provenance, resolved, true, acct) {
            Ok(Some(mut pre_nfc)) => {
                let res = measure_str(edition, pre_nfc.as_str(), &mut acct.work);
                pre_nfc.release(acct.storage.as_deref_mut());
                match res {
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
            }
            Ok(None) => None,
            Err(ex) => {
                return (
                    Some(input_counts),
                    None,
                    output_counts,
                    SectionState::Incomplete(ex),
                );
            }
        }
    };

    (
        Some(input_counts),
        candidate_counts,
        output_counts,
        SectionState::Complete,
    )
}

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
    state: &mut SectionState,
    work: &mut WorkMeter<'_>,
    mut storage: Option<&mut StorageAccount>,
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
            match edit_map.try_attribute_pass_range_tracked(
                pass_idx,
                start,
                end,
                work,
                storage.as_deref_mut(),
            ) {
                Ok(attr) => attr,
                Err(err) => {
                    *state = SectionState::Incomplete(map_span_compute_err(err));
                    Attribution::Unavailable
                }
            }
        }
        _ => Attribution::Unavailable,
    };
    let needed = findings
        .len()
        .checked_add(1)
        .ok_or(Exhaustion::WorkingStorage)?;
    if needed > *findings_cap {
        crate::execution::grow_tracked_vec(findings, findings_cap, needed, true, storage)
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
) -> (Vec<PolicyFinding>, SectionState, usize) {
    let mut findings = Vec::new();
    let mut findings_cap = 0usize;
    let mut omitted = 0usize;
    let mut state = SectionState::Complete;

    for entry in matchers {
        let res = match entry.matcher {
            PolicyMatcher::Repertoire => {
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
                    &mut acct.work,
                    |span, kind, work| {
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
                            &mut state,
                            work,
                            acct.storage.as_deref_mut(),
                        )
                    },
                )
            }
            PolicyMatcher::Rule(RuleId::NON_NFC_V1) => {
                scan::run_non_nfc(edition, stage_text, true, acct, |span, acct| {
                    record_collected_finding(
                        entry.matcher,
                        Some(span),
                        FindingKind::NonNfc,
                        pass_idx,
                        edit_map,
                        cap,
                        &mut findings,
                        &mut findings_cap,
                        &mut omitted,
                        &mut state,
                        &mut acct.work,
                        acct.storage.as_deref_mut(),
                    )
                })
            }
            PolicyMatcher::Rule(rule) => scan::run_rule(
                edition,
                stage_text,
                true,
                rule,
                &mut acct.work,
                |span, kind, work| {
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
                        &mut state,
                        work,
                        acct.storage.as_deref_mut(),
                    )
                },
            ),
        };

        if let Err(ex) = res {
            return (findings, SectionState::Incomplete(ex), omitted);
        }
    }

    (findings, SectionState::after_cap(state, omitted), omitted)
}

fn collect_observations(
    edition: Edition,
    decoded: &str,
    edit_map: &EditMap,
    cap: usize,
    exclude_plain_ascii_whitespace: bool,
    acct: &mut Accounting<'_>,
) -> (Vec<TextObservation>, SectionState, usize) {
    let mut observations = Vec::new();
    let mut observations_cap = 0usize;
    let mut omitted = 0usize;
    let mut chars = decoded.char_indices();

    loop {
        let (offset, scalar) = match acct.work.next_char_index(&mut chars) {
            Ok(Some(pair)) => pair,
            Ok(None) => break,
            Err(ex) => return (observations, SectionState::Incomplete(ex), omitted),
        };
        if exclude_plain_ascii_whitespace && matches!(scalar, ' ' | '\n') {
            continue;
        }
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
        if let Err(ex) = acct.push_tracked(
            &mut observations,
            &mut observations_cap,
            TextObservation {
                kind: FindingKind::Scalar { scalar, classes },
                scalar: Some(scalar),
                classes,
                attribution,
            },
        ) {
            return (observations, SectionState::Incomplete(ex), omitted);
        }
    }

    (observations, SectionState::finished(omitted), omitted)
}

#[allow(clippy::indexing_slicing)] // Unit selects fixed 4-element array slots.
fn build_limit_reports(
    resolved: &ResolvedPolicy,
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

    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::{CancelSignal, Limits, PackId, PackSet, PolicyBuilder, Repertoire};

    fn assert_eval_parity(actual: &Evaluation<'_>, oracle: &Evaluation<'_>, ctx: &str) {
        assert_eq!(actual.policy(), oracle.policy(), "{ctx}: policy");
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
        assert_eq!(ar.edit_map(), or.edit_map(), "{ctx}: edit_map");
        assert_eq!(ar.limits(), or.limits(), "{ctx}: limits");
        assert_eq!(ar.sources(), or.sources(), "{ctx}: sources");
        assert_eq!(
            ar.usage().input_bytes(),
            or.usage().input_bytes(),
            "{ctx}: input_bytes"
        );
        assert_eq!(
            ar.usage().output_bytes(),
            or.usage().output_bytes(),
            "{ctx}: output_bytes"
        );
        assert_eq!(
            ar.usage().optional_work(),
            or.usage().optional_work(),
            "{ctx}: optional_work"
        );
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

        let budget = Budget::for_max_input(65_536);

        for field in [FieldId::PROSE_V1, FieldId::LABEL_V1] {
            for (rep_name, rep) in &repertoires {
                let profile = Profile::from_field(
                    field,
                    rep.clone(),
                    Limits::empty(),
                    IngressConfig::default(),
                )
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
                            &format!("{field}/{rep_name}/len={}", text.len()),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn differential_fast_path_limits_output_cap_and_cancel() {
        let mut limits = Limits::empty();
        limits.bytes.min = Some(2);
        limits.bytes.max = Some(20);
        limits.scalars.min = Some(2);
        limits.scalars.max = Some(10);
        limits.utf16.max = Some(12);
        limits.graphemes.min = Some(2);
        limits.graphemes.max = Some(10);

        let budget = Budget::for_max_input(1024);
        let opts = ReportOptions::new()
            .counts(true)
            .findings(16)
            .observations(16)
            .refused_candidate(true)
            .edit_map(true);

        for field in [FieldId::PROSE_V1, FieldId::LABEL_V1] {
            for rep in [
                Repertoire::packs(PackId::LATIN_V1.into()),
                Repertoire::packs(PackSet::MULTILINGUAL_LIMITED),
                Repertoire::unrestricted(),
            ] {
                let profile =
                    Profile::from_field(field, rep, limits, IngressConfig::default()).unwrap();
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

        // Verify CancelSignal halts cleanly on clean fast-path inputs via Execution.
        struct TripAfter {
            limit: usize,
            polls: AtomicUsize,
        }
        impl CancelSignal for TripAfter {
            fn is_cancelled(&self) -> bool {
                self.polls.fetch_add(1, Ordering::Relaxed) >= self.limit
            }
        }

        let prose = Profile::field("prose@1", PackId::LATIN_V1).unwrap();
        let long_ascii = "Plain ASCII line.\n".repeat(64);
        let long_latin = "Hyvää päivää! – Åbo. ".repeat(32);
        for text in [&long_ascii, &long_latin] {
            for limit in [0, 1, 2, 4, 8] {
                let signal = TripAfter {
                    limit,
                    polls: AtomicUsize::new(0),
                };
                let mut exec = Execution::with_cancel_signal(Budget::for_max_input(8192), &signal);
                if let Ok(src) = exec.register_source(Input::str(text)) {
                    let ev = prose
                        .evaluate_in(src, &mut exec, &ReportOptions::new())
                        .unwrap();
                    if limit <= 6 {
                        assert_eq!(ev.outcome(), &Outcome::Incomplete(Exhaustion::Cancelled));
                    }
                }
            }
        }
    }

    #[test]
    fn fast_path_work_budgets_are_strictly_monotonic_from_zero() {
        let prose_lat = Profile::field("prose@1", PackId::LATIN_V1).unwrap();
        let label_multi = Profile::field("label@1", PackSet::MULTILINGUAL_LIMITED).unwrap();
        let prose_open = Profile::from_field(
            FieldId::PROSE_V1,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();

        let cases: &[(&Profile, &str)] = &[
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
        for (idx, &(profile, text)) in cases.iter().enumerate() {
            for input in [
                Input::str(text),
                Input::utf8_bytes(text.as_bytes()),
                Input::utf16_units(&text.encode_utf16().collect::<Vec<_>>()),
            ] {
                let full_ev =
                    profile.evaluate_with_options(input, Budget::for_max_input(65_536), &opts);
                let ceiling = full_ev.report().usage().work() + 16;
                let mut decided: Option<Outcome<'_>> = None;
                for w in 0..=ceiling {
                    let b = Budget::for_max_input(65_536).with_work(w);
                    let ev = profile.evaluate_with_options(input, b, &opts);
                    match ev.outcome() {
                        Outcome::Incomplete(Exhaustion::Work) => {
                            assert!(
                                decided.is_none(),
                                "case {idx} regressed at work={w} after deciding {decided:?}"
                            );
                        }
                        other => {
                            assert_eq!(
                                other,
                                full_ev.outcome(),
                                "case {idx} changed outcome at work={w}"
                            );
                            if let Some(prev) = &decided {
                                assert_eq!(other, prev, "case {idx} changed outcome at work={w}");
                            } else {
                                decided = Some(other.clone());
                            }
                        }
                    }
                }
                assert!(decided.is_some(), "case {idx} never decided by {ceiling}");
            }
        }
    }

    #[test]
    fn differential_nfc_closure_skip_and_zwsp_witness() {
        let budget = Budget::for_max_input(65_536);
        let opts = ReportOptions::new()
            .counts(true)
            .findings(64)
            .observations(64)
            .refused_candidate(true)
            .edit_map(true);

        // 1. All 874 marked spellings across every pack + Hangul + contextual triggers.
        for &pack in PackId::ALL {
            for field in [FieldId::PROSE_V1, FieldId::LABEL_V1] {
                let profile = Profile::from_field(
                    field,
                    Repertoire::packs(PackSet::single(pack)),
                    Limits::empty(),
                    IngressConfig::default(),
                )
                .unwrap();
                for spelling in pack.marked_spellings() {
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
                            &format!("{field}/{pack}/spelling={text:?}"),
                        );
                    }
                }
            }
        }

        // 2. Hangul L+V, L+V+T, LV+T and contextual triggers under CJK and MULTILINGUAL.
        let multi = Profile::field("prose@1", PackSet::MULTILINGUAL_LIMITED).unwrap();
        let multi_label = Profile::field("label@1", PackSet::MULTILINGUAL_LIMITED).unwrap();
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
                assert_eval_parity(&actual, &oracle, &format!("multi:{text:?}"));
            }
        }

        // 3. Explicit U+0061 U+0303 U+200B U+0E01 witness on unrestricted custom policy:
        //    Before NFC: U+0303 has Thai in Script_Extensions, so ZWSP is retained.
        //    After NFC: U+00E3 (ã) lacks Thai, so invisibles@1 MUST refuse ZWSP!
        let witness = "\u{0061}\u{0303}\u{200B}\u{0E01}";
        let custom_unrestricted = PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::PASTE_DEBRIS_V1)
            .repair(RuleId::NON_NFC_V1)
            .reject(RuleId::INVISIBLES_V1)
            .compile()
            .unwrap();
        let ev_witness = custom_unrestricted.evaluate_with_options(witness, budget, &opts);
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
        let ev_restricted = multi.evaluate_with_options(witness, budget, &opts);
        assert!(matches!(ev_restricted.outcome(), Outcome::Refuse(_)));
    }

    #[test]
    fn exhaustive_all_scalars_clean_tables_match_run_core() {
        let prose_open = Profile::from_field(
            FieldId::PROSE_V1,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        let label_open = Profile::from_field(
            FieldId::LABEL_V1,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        let budget = Budget::for_max_input(1024);
        let opts = ReportOptions::new().counts(false).findings(0);

        let mut latin_count = 0usize;
        let mut union_count = 0usize;
        for scalar in (0..=0x10FFFF).filter_map(char::from_u32) {
            let row = crate::fast_path::singleton_clean_row(scalar);
            let is_latin = crate::fast_path::latin_clean_contains(scalar);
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
                );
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
                    );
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

    #[test]
    fn differential_fast_path_matches_across_execution_and_workspace_paths() {
        let prose_lat = Profile::field("prose@1", PackId::LATIN_V1).unwrap();
        let label_multi = Profile::field("label@1", PackSet::MULTILINGUAL_LIMITED).unwrap();
        let prose_open = Profile::from_field(
            FieldId::PROSE_V1,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        let budget = Budget::for_max_input(65_536);
        let opts = ReportOptions::new()
            .counts(true)
            .findings(16)
            .observations(16)
            .refused_candidate(true)
            .edit_map(true);

        let mut ws = Workspace::new();
        for profile in [&prose_lat, &label_multi, &prose_open] {
            for text in [
                "",
                "Plain ASCII field with no repairs.",
                "Hyvää päivää! – Åbo.",
                "Καλημέρα Helsinki",
                "東京カナ",
                "cafe\u{0301}",
                "a\u{00A0}b\r\n",
                "\u{202E}bad",
            ] {
                let one = profile.evaluate_with_options(Input::str(text), budget, &opts);
                let mut ex_in = Execution::new(budget);
                let h_in = ex_in.register_source(Input::str(text)).unwrap();
                let shared = profile.evaluate_in(h_in, &mut ex_in, &opts).unwrap();
                assert_eq!(
                    shared.accepted().map(|a| a.as_str()),
                    one.accepted().map(|a| a.as_str())
                );
                assert_eq!(shared.ledger(), one.ledger());
                assert_eq!(shared.report().input_counts(), one.report().input_counts());
                assert_eq!(
                    shared.report().output_counts(),
                    one.report().output_counts()
                );

                let mut ex_into = Execution::new(budget);
                let h_into = ex_into.register_source(Input::str(text)).unwrap();
                ws.reset();
                let into = profile
                    .evaluate_into(h_into, &mut ex_into, &mut ws, &opts)
                    .unwrap();
                assert_eq!(
                    into.accepted().map(|a| a.as_str()),
                    one.accepted().map(|a| a.as_str())
                );
                assert_eq!(into.ledger(), one.ledger());
                assert_eq!(into.report().input_counts(), one.report().input_counts());
                assert_eq!(into.report().output_counts(), one.report().output_counts());
            }
        }
    }
}
