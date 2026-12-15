//! Authoritative, zero-interference evaluation trace observer and bounded recorder.
//!
//! Observers must never allocate from, reserve against, release to, or charge the engine's
//! mandatory or optional [`crate::Budget`] / [`crate::execution::Execution`] resource meters.

#![forbid(unsafe_code)]

use crate::PolicyMatcher;

/// Maximum trace events retained by [`BoundedTraceRecorder`] (Protocol 0.1 host cap).
pub const MAX_TRACE_EVENTS: usize = 4_096;

/// Maximum trace + snapshot bytes retained by [`BoundedTraceRecorder`] (1 MiB host cap).
pub const MAX_TRACE_BYTES: usize = 1_048_576;

/// Canonical semantic pipeline stage identifiers for `core@1` evaluations.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum SemanticStage {
    IntakeDecode,
    CleanFastPath,
    PrelimRepairs,
    CandidateChecks,
    NfcRepair,
    Postconditions,
    OutputLimits,
    AttributionLedger,
    OptionalReports,
}

impl SemanticStage {
    /// All semantic stages in canonical evaluation order.
    pub const ALL: [Self; 9] = [
        Self::IntakeDecode,
        Self::CleanFastPath,
        Self::PrelimRepairs,
        Self::CandidateChecks,
        Self::NfcRepair,
        Self::Postconditions,
        Self::OutputLimits,
        Self::AttributionLedger,
        Self::OptionalReports,
    ];

    /// Stable Protocol 0.1 identifier for this semantic stage.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IntakeDecode => "intake-decode",
            Self::CleanFastPath => "clean-fast-path",
            Self::PrelimRepairs => "prelim-repairs",
            Self::CandidateChecks => "candidate-checks",
            Self::NfcRepair => "nfc-repair",
            Self::Postconditions => "postconditions",
            Self::OutputLimits => "output-limits",
            Self::AttributionLedger => "attribution-ledger",
            Self::OptionalReports => "optional-reports",
        }
    }
}

/// Execution disposition of a semantic stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum StageDisposition {
    Executed,
    OmittedByPolicy,
    UnreachedProven,
    Unobserved,
}

impl StageDisposition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Executed => "executed",
            Self::OmittedByPolicy => "omitted-by-policy",
            Self::UnreachedProven => "unreached-proven",
            Self::Unobserved => "unobserved",
        }
    }
}

/// Execution completion status of a semantic stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum StageCompletion {
    Completed,
    ShortCircuited,
    Interrupted,
    InProgress,
    Unknown,
}

impl StageCompletion {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::ShortCircuited => "short-circuited",
            Self::Interrupted => "interrupted",
            Self::InProgress => "in-progress",
            Self::Unknown => "unknown",
        }
    }
}

/// How a semantic stage's conclusion was established.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum StageEstablishment {
    Scanned,
    Reused,
    ByConstruction,
    NotEstablished,
}

impl StageEstablishment {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scanned => "scanned",
            Self::Reused => "reused",
            Self::ByConstruction => "by-construction",
            Self::NotEstablished => "not-established",
        }
    }
}

/// Semantic outcome observed at a stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum StageResult {
    Satisfied,
    Matched,
    Changed,
    Unchanged,
    Unknown,
}

impl StageResult {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Satisfied => "satisfied",
            Self::Matched => "matched",
            Self::Changed => "changed",
            Self::Unchanged => "unchanged",
            Self::Unknown => "unknown",
        }
    }
}

/// Whether a stage established or contributed to the overall decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum StageDecidingRole {
    Decides,
    Contributes,
    DoesNotDecide,
    Unknown,
}

impl StageDecidingRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Decides => "decides",
            Self::Contributes => "contributes",
            Self::DoesNotDecide => "does-not-decide",
            Self::Unknown => "unknown",
        }
    }
}

/// Authoritative observation record for one semantic stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StageObservationRecord {
    pub stage: SemanticStage,
    pub implementation_pass: Option<&'static str>,
    pub disposition: StageDisposition,
    pub completion: StageCompletion,
    pub establishment: StageEstablishment,
    pub result: StageResult,
    pub deciding_role: StageDecidingRole,
    pub findings: Option<usize>,
    pub stop_reason: Option<&'static str>,
    pub exclusive_mandatory_work: Option<u64>,
}

/// Classification of a rule-level evaluation sub-event.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum RuleEventKind {
    PrelimRepair,
    CandidateMatcher,
    NfcRepair,
    PostconditionMatcher,
}

impl RuleEventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PrelimRepair => "prelim-repair",
            Self::CandidateMatcher => "candidate-matcher",
            Self::NfcRepair => "nfc-repair",
            Self::PostconditionMatcher => "postcondition-matcher",
        }
    }
}

/// Rule-level sub-event recorded during preliminary repairs, candidate checks, NFC, or postconditions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuleTraceEvent {
    pub stage: SemanticStage,
    pub kind: RuleEventKind,
    pub matcher: PolicyMatcher,
    pub matched: bool,
    pub changed: bool,
    pub span: Option<(usize, usize)>,
    pub work_delta: u64,
}

/// Intermediate or terminal UTF-8 stage snapshot kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum SnapshotKind {
    Decoded,
    PostPrelim,
    PostNfc,
}

impl SnapshotKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Decoded => "decoded",
            Self::PostPrelim => "post-prelim",
            Self::PostNfc => "post-nfc",
        }
    }
}

/// Retained intermediate stage UTF-8 text snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StageSnapshot {
    pub kind: SnapshotKind,
    pub text: String,
}

/// Zero-interference observer interface for `text-policy` evaluations.
///
/// Implementations must never affect evaluation control flow, work charges, or storage accounting.
pub trait EvaluationObserver {
    fn wants_rule_events(&self) -> bool {
        false
    }

    fn wants_snapshots(&self) -> bool {
        false
    }

    fn on_stage(&mut self, _record: StageObservationRecord) {}

    fn on_rule(&mut self, _event: RuleTraceEvent) {}

    fn on_snapshot(&mut self, _kind: SnapshotKind, _text: &str) {}

    fn on_finish(&mut self, _mandatory_work: u64, _optional_work: u64) {}
}

/// Zero-sized no-op observer used by default evaluation paths.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NoopObserver;

impl EvaluationObserver for NoopObserver {}

/// Bounded standalone trace recorder using its own independent event/byte limits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoundedTraceRecorder {
    max_events: usize,
    max_bytes: usize,
    record_rules: bool,
    record_snapshots: bool,
    stages: Vec<StageObservationRecord>,
    rule_events: Vec<RuleTraceEvent>,
    snapshots: Vec<StageSnapshot>,
    retained_bytes: usize,
    events_attempted: usize,
    events_truncated: bool,
    snapshots_truncated: bool,
    truncation_reason: Option<&'static str>,
    mandatory_work_total: u64,
    optional_work_total: u64,
}

impl BoundedTraceRecorder {
    /// Create a recorder capped at `max_events` (clamped to [`MAX_TRACE_EVENTS`]) and `max_bytes`
    /// (clamped to [`MAX_TRACE_BYTES`]), recording both rule events and intermediate snapshots.
    pub fn new(max_events: usize, max_bytes: usize) -> Self {
        Self::with_options(max_events, max_bytes, true, true)
    }

    /// Create a recorder with explicit toggles for rule-level events and intermediate snapshots.
    pub fn with_options(
        max_events: usize,
        max_bytes: usize,
        record_rules: bool,
        record_snapshots: bool,
    ) -> Self {
        Self {
            max_events: max_events.min(MAX_TRACE_EVENTS),
            max_bytes: max_bytes.min(MAX_TRACE_BYTES),
            record_rules,
            record_snapshots,
            stages: Vec::new(),
            rule_events: Vec::new(),
            snapshots: Vec::new(),
            retained_bytes: 0,
            events_attempted: 0,
            events_truncated: false,
            snapshots_truncated: false,
            truncation_reason: None,
            mandatory_work_total: 0,
            optional_work_total: 0,
        }
    }

    /// Recorded stage observations in emission order.
    pub fn stages(&self) -> &[StageObservationRecord] {
        &self.stages
    }

    /// Recorded rule-level sub-events in execution order.
    pub fn rule_events(&self) -> &[RuleTraceEvent] {
        &self.rule_events
    }

    /// Recorded intermediate UTF-8 stage snapshots.
    pub fn snapshots(&self) -> &[StageSnapshot] {
        &self.snapshots
    }

    /// Total bytes retained across trace events and snapshots.
    pub const fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }

    /// Total number of stage + rule events observed (including truncated ones).
    pub const fn events_attempted(&self) -> usize {
        self.events_attempted
    }

    /// Whether either the event stream or snapshot retention hit a configured cap.
    pub const fn is_truncated(&self) -> bool {
        self.events_truncated || self.snapshots_truncated
    }

    /// Whether stage/rule events hit `max_events` or `max_bytes`.
    pub const fn events_truncated(&self) -> bool {
        self.events_truncated
    }

    /// Whether intermediate snapshot capture hit `max_bytes`.
    pub const fn snapshots_truncated(&self) -> bool {
        self.snapshots_truncated
    }

    /// Reason for trace truncation, if truncated.
    pub const fn truncation_reason(&self) -> Option<&'static str> {
        self.truncation_reason
    }

    /// Total mandatory work reported by the engine at evaluation finish.
    pub const fn mandatory_work_total(&self) -> u64 {
        self.mandatory_work_total
    }

    /// Total optional report work reported by the engine at evaluation finish.
    pub const fn optional_work_total(&self) -> u64 {
        self.optional_work_total
    }

    /// Sum of exclusive mandatory work across all recorded stages.
    pub fn attributed_stage_work_sum(&self) -> u64 {
        self.stages
            .iter()
            .filter_map(|s| s.exclusive_mandatory_work)
            .fold(0u64, u64::saturating_add)
    }

    /// Mandatory work not attributed to a recorded stage (zero unless truncated or execution-overhead).
    pub fn unattributed_mandatory_work(&self) -> u64 {
        self.mandatory_work_total
            .saturating_sub(self.attributed_stage_work_sum())
    }

    fn total_recorded_events(&self) -> usize {
        self.stages.len().saturating_add(self.rule_events.len())
    }

    fn mark_events_truncated(&mut self, reason: &'static str) {
        self.events_truncated = true;
        if self.truncation_reason.is_none() {
            self.truncation_reason = Some(reason);
        }
    }

    fn mark_snapshots_truncated(&mut self, reason: &'static str) {
        self.snapshots_truncated = true;
        if self.truncation_reason.is_none() {
            self.truncation_reason = Some(reason);
        }
    }
}

impl EvaluationObserver for BoundedTraceRecorder {
    fn wants_rule_events(&self) -> bool {
        self.record_rules
            && !self.events_truncated
            && self.total_recorded_events() < self.max_events
    }

    fn wants_snapshots(&self) -> bool {
        self.record_snapshots && !self.snapshots_truncated && self.retained_bytes < self.max_bytes
    }

    fn on_stage(&mut self, record: StageObservationRecord) {
        self.events_attempted = self.events_attempted.saturating_add(1);
        if self.events_truncated {
            return;
        }
        if self.total_recorded_events() >= self.max_events {
            self.mark_events_truncated("trace event cap reached");
            return;
        }
        let cost = std::mem::size_of::<StageObservationRecord>();
        let Some(next_bytes) = self.retained_bytes.checked_add(cost) else {
            self.mark_events_truncated("trace retained byte overflow");
            return;
        };
        if next_bytes > self.max_bytes {
            self.mark_events_truncated("trace retained byte cap reached");
            return;
        }
        if self.stages.len() == self.stages.capacity() && self.stages.try_reserve(1).is_err() {
            self.mark_events_truncated("trace host allocation failed");
            return;
        }
        self.retained_bytes = next_bytes;
        self.stages.push(record);
    }

    fn on_rule(&mut self, event: RuleTraceEvent) {
        if !self.record_rules {
            return;
        }
        self.events_attempted = self.events_attempted.saturating_add(1);
        if self.events_truncated {
            return;
        }
        if self.total_recorded_events() >= self.max_events {
            self.mark_events_truncated("trace event cap reached");
            return;
        }
        let cost = std::mem::size_of::<RuleTraceEvent>();
        let Some(next_bytes) = self.retained_bytes.checked_add(cost) else {
            self.mark_events_truncated("trace retained byte overflow");
            return;
        };
        if next_bytes > self.max_bytes {
            self.mark_events_truncated("trace retained byte cap reached");
            return;
        }
        if self.rule_events.len() == self.rule_events.capacity()
            && self.rule_events.try_reserve(1).is_err()
        {
            self.mark_events_truncated("trace host allocation failed");
            return;
        }
        self.retained_bytes = next_bytes;
        self.rule_events.push(event);
    }

    fn on_snapshot(&mut self, kind: SnapshotKind, text: &str) {
        if !self.record_snapshots || self.snapshots_truncated {
            return;
        }
        let cost = std::mem::size_of::<StageSnapshot>().saturating_add(text.len());
        let Some(next_bytes) = self.retained_bytes.checked_add(cost) else {
            self.mark_snapshots_truncated("snapshot retained byte overflow");
            return;
        };
        if next_bytes > self.max_bytes {
            self.mark_snapshots_truncated("snapshot retained byte cap reached");
            return;
        }
        if self.snapshots.len() == self.snapshots.capacity()
            && self.snapshots.try_reserve(1).is_err()
        {
            self.mark_snapshots_truncated("snapshot host allocation failed");
            return;
        }
        let mut owned = String::new();
        if owned.try_reserve_exact(text.len()).is_err() {
            self.mark_snapshots_truncated("snapshot host allocation failed");
            return;
        }
        owned.push_str(text);
        self.retained_bytes = next_bytes;
        self.snapshots.push(StageSnapshot { kind, text: owned });
    }

    fn on_finish(&mut self, mandatory_work: u64, optional_work: u64) {
        self.mandatory_work_total = mandatory_work;
        self.optional_work_total = optional_work;
    }
}
