//! One streaming admission engine shared by [`Policy::admit`](crate::Policy::admit) and
//! [`AdmitStream`].
//!
//! All 11 repairs run through the resumable [`RepairMachine`](super::repairs) implementations,
//! candidate/output guards run through [`FusedDispatcher`], and counts run through
//! [`MeasureCounter`]. Output and ledger collection are parameterized over [`AdmitSink`]:
//! - `WholeSink<'a>` (used by `Policy::admit`): zero-copy `Cow<'a, str>` when unchanged, complete
//!   [`RepairLedger`] with exact `source()` and `surviving()` spans, exact `Violations` with
//!   `Edited`, and optional `Diagnostic`.
//! - `StreamSink` (used by `AdmitStream`): byte callback, bounded `StreamPassRepairs` (default
//!   100 kept repairs / 4,096 B kept replacement text per pass), and bounded `ProvWindow` per
//!   pass so memory stays constant on arbitrarily long inputs.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;

use bounded_unicode::grapheme;

use super::decoder::{DecodeError, StreamDecoder, StreamEncoding};
use super::measure::{MeasureCounter, MeasureCounts};
use super::repairs::{
    NonNfcRepair, PasteDebrisRepair, PrelimRepair, RepairChunk, RepairConflict, RepairContext,
    StreamingSegCheck, prelim_bit, prelim_trigger_mask,
};
use crate::accounting::{Accounting, require_output_bytes};
use crate::admission::{
    Accepted, Admission, Detail, Diagnostic, Edited, IngressInfo, MAX_LOCATION_SPANS,
    ORIGINAL_SOURCE, Reason, SUBJECTS, Violation, Violations, WITNESSES, output_info,
};
use crate::compiled_skim::BoringTailCtx;
use crate::execution::{StorageAccount, TrackedString};
use crate::location::{Attr, EditMap, IngressMap, Loc, Pass};
use crate::matchers::core::ScalarFacts;
use crate::matchers::{self, Event, FusedDispatcher, Start, is_regional_indicator};
use crate::profile::PRELIMINARY_REPAIR_ORDER;
use crate::{
    CheckPoint, ConflictCause, Counts, Direction, Edition, Exhaustion, MatchKind, OffsetUnit,
    OperationError, Options, Policy, PolicyMatcher, RepairLedger, Resource, RuleId, SourceEncoding,
    Span, Subject, Unit,
};

const DEFAULT_STREAM_STORAGE_BYTES: u64 = 4 * 1024 * 1024;
const DEFAULT_KEPT_REPAIRS_CAP: usize = 100;
const MAX_KEPT_REPLACEMENT_BYTES: usize = 4_096;
const PROV_WINDOW_CAP: usize = 256;
const MAX_PRELIM: usize = PRELIMINARY_REPAIR_ORDER.len();
const MAX_PASSES: usize = MAX_PRELIM + 1;
const NFC_STAGE_ID: usize = MAX_PRELIM;
const OUTPUT_STAGE_ID: usize = MAX_PRELIM + 1;
/// Bytes of output a deferred run of the output guards scans between handing events to the sink.
const DEFERRED_OUT_SLICE: usize = 4_096;

// ---------------------------------------------------------------------------------------------
// Public streaming admission types
// ---------------------------------------------------------------------------------------------

/// Options for [`AdmitStream`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamOptions {
    storage_bytes: u64,
    kept_repairs_cap: usize,
    input_bytes: u64,
    output_bytes: u64,
}

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            storage_bytes: DEFAULT_STREAM_STORAGE_BYTES,
            kept_repairs_cap: DEFAULT_KEPT_REPAIRS_CAP,
            input_bytes: u64::MAX,
            output_bytes: u64::MAX,
        }
    }
}

impl StreamOptions {
    /// Default streaming caps (4 MiB mandatory working storage, 100 kept repairs per pass).
    pub const fn new() -> Self {
        Self {
            storage_bytes: DEFAULT_STREAM_STORAGE_BYTES,
            kept_repairs_cap: DEFAULT_KEPT_REPAIRS_CAP,
            input_bytes: u64::MAX,
            output_bytes: u64::MAX,
        }
    }

    /// Cap mandatory working storage held at once, in bytes (0 fails closed on any allocation).
    #[must_use]
    pub const fn with_storage_bytes(mut self, bytes: u64) -> Self {
        self.storage_bytes = bytes;
        self
    }

    /// Cap kept coalesced repairs per pass (exact `total` is always maintained).
    #[must_use]
    pub const fn with_kept_repairs_cap(mut self, cap: usize) -> Self {
        self.kept_repairs_cap = cap;
        self
    }

    /// Cap total supplied input bytes.
    #[must_use]
    pub const fn with_input_bytes(mut self, bytes: u64) -> Self {
        self.input_bytes = bytes;
        self
    }

    /// Cap total accepted UTF-8 output bytes.
    #[must_use]
    pub const fn with_output_bytes(mut self, bytes: u64) -> Self {
        self.output_bytes = bytes;
        self
    }

    /// Configured working-storage cap in bytes.
    pub const fn storage_bytes(&self) -> u64 {
        self.storage_bytes
    }

    /// Configured per-pass kept repair cap.
    pub const fn kept_repairs_cap(&self) -> usize {
        self.kept_repairs_cap
    }
}

/// 64-bit location in original stream units.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamLocation {
    Exact(Range<u64>),
    Covering(Range<u64>),
    Disjoint(Vec<Range<u64>>),
    WholeField,
}

impl StreamLocation {
    fn start(&self) -> u64 {
        match self {
            Self::Exact(r) | Self::Covering(r) => r.start,
            Self::Disjoint(rs) => rs.first().map_or(0, |r| r.start),
            Self::WholeField => 0,
        }
    }

    fn end(&self) -> u64 {
        match self {
            Self::Exact(r) | Self::Covering(r) => r.end,
            Self::Disjoint(rs) => rs.last().map_or(0, |r| r.end),
            Self::WholeField => 0,
        }
    }

    fn is_whole_field(&self) -> bool {
        matches!(self, Self::WholeField)
    }
}

/// One violation reported by [`AdmitStream`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamViolation {
    pub at: CheckPoint,
    pub reason: Reason,
    pub location: StreamLocation,
}

/// One bounded repair record kept by [`AdmitStream`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamRepair {
    pub before: Range<u64>,
    pub replacement: String,
    pub source: StreamLocation,
}

/// Bounded summary of repairs performed by one rule pass in [`AdmitStream`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamPassRepairs {
    pub rule: RuleId,
    pub total: u64,
    pub kept: Vec<StreamRepair>,
    pub truncated: bool,
}

/// Result of [`AdmitStream::finish`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum StreamAdmission {
    Pass(StreamAccepted),
    Refuse(StreamRefused),
}

/// Accepted streaming admission result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamAccepted {
    output_bytes: u64,
    counts: MeasureCounts,
    repairs: Vec<StreamPassRepairs>,
    ingress: IngressInfo,
}

impl StreamAccepted {
    /// Total accepted UTF-8 bytes emitted to the output sink.
    pub const fn output_bytes(&self) -> u64 {
        self.output_bytes
    }

    /// Exact 64-bit measurements of the accepted output.
    pub const fn counts(&self) -> &MeasureCounts {
        &self.counts
    }

    /// Bounded per-pass repair summaries in repair order.
    pub fn repairs(&self) -> &[StreamPassRepairs] {
        &self.repairs
    }

    /// Input encoding, offset unit, and any consumed leading byte-order mark.
    pub const fn ingress(&self) -> &IngressInfo {
        &self.ingress
    }
}

/// Refused streaming admission result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamRefused {
    at: CheckPoint,
    violations: Detail<StreamViolation>,
    counts: [u64; SUBJECTS],
    ingress: IngressInfo,
}

impl StreamRefused {
    pub const fn at(&self) -> CheckPoint {
        self.at
    }

    pub fn violations(&self) -> &[StreamViolation] {
        self.violations.items()
    }

    pub const fn total(&self) -> u64 {
        self.violations.total()
    }

    pub fn is_truncated(&self) -> bool {
        self.violations.is_truncated()
    }

    pub fn count(&self, subject: Subject) -> u64 {
        self.counts.get(subject.position()).copied().unwrap_or(0)
    }

    pub fn counts(&self) -> impl Iterator<Item = (Subject, u64)> + '_ {
        Subject::ORDER
            .iter()
            .zip(self.counts)
            .filter(|&(_, count)| count > 0)
            .map(|(&subject, count)| (subject, count))
    }

    pub const fn ingress(&self) -> &IngressInfo {
        &self.ingress
    }
}

// ---------------------------------------------------------------------------------------------
// Internal AdmitSink trait abstracting WholeSink vs StreamSink
// ---------------------------------------------------------------------------------------------

pub(crate) trait OutGuardSlot<'p> {
    fn from_opt(opt: Option<FusedDispatcher<'p>>) -> Self;
    fn as_ref(&self) -> Option<&FusedDispatcher<'p>>;
    fn as_mut(&mut self) -> Option<&mut FusedDispatcher<'p>>;
}

impl<'p> OutGuardSlot<'p> for () {
    #[inline(always)]
    fn from_opt(_opt: Option<FusedDispatcher<'p>>) -> Self {}
    #[inline(always)]
    fn as_ref(&self) -> Option<&FusedDispatcher<'p>> {
        None
    }
    #[inline(always)]
    fn as_mut(&mut self) -> Option<&mut FusedDispatcher<'p>> {
        None
    }
}

impl<'p> OutGuardSlot<'p> for Option<FusedDispatcher<'p>> {
    #[inline(always)]
    fn from_opt(opt: Option<FusedDispatcher<'p>>) -> Self {
        opt
    }
    #[inline(always)]
    fn as_ref(&self) -> Option<&FusedDispatcher<'p>> {
        self.as_ref()
    }
    #[inline(always)]
    fn as_mut(&mut self) -> Option<&mut FusedDispatcher<'p>> {
        self.as_mut()
    }
}

pub(crate) trait AdmitSink {
    /// Storage slot for the live output dispatcher (`()` when deferred, `Option<FusedDispatcher>`
    /// when streamed).
    type OutGuard<'p>: OutGuardSlot<'p>;

    /// Record an edit emitted by preliminary pass `stage_idx` (`0..prelim_len`) or NFC
    /// (`NFC_STAGE_ID`).
    fn on_pass_edit(
        &mut self,
        stage_idx: usize,
        rule: RuleId,
        in_start: u64,
        in_end: u64,
        out_start: u64,
        replacement: &str,
        prefix: usize,
        suffix: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion>;

    fn on_pass_delete_repeat(
        &mut self,
        stage_idx: usize,
        rule: RuleId,
        in_start: u64,
        scalar: char,
        count: u64,
        out_start: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion>;

    fn on_pass_finished(
        &mut self,
        stage_idx: usize,
        in_len: u64,
        out_len: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion>;

    /// Record candidate text for optional diagnostic (only when `options.diagnostic() &&
    /// plan.repair_nfc`).
    fn on_candidate_keep(&mut self, _text: &str) {}
    fn on_candidate_keep_repeat(&mut self, _scalar: char, _count: u64) {}

    /// Emit final output bytes (after NFC if enabled).
    fn on_output_keep(
        &mut self,
        text: &str,
        from_edit: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion>;

    fn on_output_keep_repeat(
        &mut self,
        scalar: char,
        count: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion>;

    fn on_output_replacement(
        &mut self,
        replacement: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion>;

    /// Record a violation at `at` whose coordinates are in stage `pass_idx`'s input space
    /// (`0` = decoded input).
    fn on_violation(
        &mut self,
        at: CheckPoint,
        pass_idx: usize,
        reason: Reason,
        span: Range<u64>,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion>;

    /// Record a whole-field violation (e.g. a length limit).
    fn on_whole_field_violation(
        &mut self,
        at: CheckPoint,
        reason: Reason,
    ) -> Result<(), Exhaustion>;

    /// Record a structural repair conflict at preliminary pass `stage_idx`.
    /// Returns `Ok(true)` to keep scanning or `Ok(false)` to stop.
    fn on_repair_conflict(
        &mut self,
        stage_idx: usize,
        rule: RuleId,
        conflict: RepairConflict,
        acct: &mut Accounting<'_>,
    ) -> Result<bool, Exhaustion>;

    /// Whether the sink already recorded any candidate refusal.
    fn has_candidate_refusal(&self) -> bool;

    /// True iff further candidate rule violations starting at or after original byte `orig_offset`
    /// are saturated (cannot enter kept witnesses) and original offsets match identity mapping.
    fn is_candidate_saturated_at(&self, _orig_offset: u64) -> bool {
        false
    }

    /// Record `count` saturated candidate rule violations for `rule`.
    fn record_bulk_candidate_rule(&mut self, _rule: RuleId, _count: u64) {}

    /// Whether the sink keeps the candidate's text for a diagnostic, so a bulk pass cannot leave a
    /// repair out of it.
    fn keeps_candidate_text(&self) -> bool {
        false
    }

    /// Notify the sink that `output_bytes` exceeded its configured cap during an edit at
    /// `stage_idx` (`0..=NFC_STAGE_ID`).
    fn on_output_cap_exceeded(&mut self, stage_idx: usize) -> Result<(), Exhaustion>;

    /// Whether [`Self::output_so_far`] gives the whole output at the end, so the output guards
    /// can run once over it then instead of alongside.
    const KEEPS_OUTPUT: bool = false;

    /// Whether the engine may take the stream's clean-ASCII fast path and feed the output
    /// guards alongside. A sink that gets the text whole says no: the clean-text fast path has
    /// already read it, and its output guards are deferred, so the compiler drops that code.
    const USE_STREAM_FAST_PATH: bool = true;

    /// Every output byte so far, or `None` if the sink does not keep it or an output cap was
    /// exceeded, which ends the admission before the output guards count.
    fn output_so_far(&self) -> Option<&str> {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// WholeSink<'a>: zero-copy Cow<'a, str> + complete exact RepairLedger + optional Diagnostic
// ---------------------------------------------------------------------------------------------

pub(crate) struct WholeSink<'a> {
    decoded: &'a str,
    ingress: IngressMap,
    options: &'a Options,
    witnesses: usize,
    prelim_len: usize,
    passes_len: usize,
    /// Per-stage live `Pass` (index 0..prelim_len for prelim repairs, index `prelim_len` for NFC),
    /// stored sparsely in ascending slot order with metered fallible growth.
    passes: Vec<(usize, Pass)>,
    passes_cap: usize,
    /// Whether each stage emitted at least one edit.
    stage_has_edit: [bool; MAX_PASSES],
    /// Repair violations per preliminary stage (lazily pushed only on conflict).
    repair_violations: Vec<(usize, Violations)>,
    repair_violations_cap: usize,
    candidate_violations: Violations,
    output_violations: Violations,
    /// Zero-copy output tracking: while `!output_materialized`, bytes are borrowed from `decoded`.
    borrowed_len: usize,
    output_materialized: bool,
    output_buf: TrackedString,
    /// Optional unmetered candidate diagnostic (populated when `options.diagnostic()`).
    track_candidate_diag: bool,
    candidate_diag: String,
    candidate_diag_overflow: bool,
    candidate_diag_alloc_failed: bool,
    /// Latched stage index where an edited pass exceeded `options.output_bytes()`.
    output_cap_exceeded_stage: Option<usize>,
}

impl<'a> WholeSink<'a> {
    pub(crate) fn new(
        decoded: &'a str,
        ingress: IngressMap,
        options: &'a Options,
        witnesses: usize,
        prelim_len: usize,
        repair_nfc: bool,
    ) -> Self {
        let passes_len = prelim_len + usize::from(repair_nfc);
        debug_assert!(prelim_len <= MAX_PRELIM && passes_len <= MAX_PASSES);
        Self {
            decoded,
            ingress,
            options,
            witnesses,
            prelim_len,
            passes_len,
            passes: Vec::new(),
            passes_cap: 0,
            stage_has_edit: [false; MAX_PASSES],
            repair_violations: Vec::new(),
            repair_violations_cap: 0,
            candidate_violations: Violations::new(CheckPoint::Candidate, witnesses),
            output_violations: Violations::new(CheckPoint::Output, witnesses),
            borrowed_len: 0,
            output_materialized: false,
            output_buf: TrackedString::new(),
            track_candidate_diag: options.diagnostic(),
            candidate_diag: String::new(),
            candidate_diag_overflow: false,
            candidate_diag_alloc_failed: false,
            output_cap_exceeded_stage: None,
        }
    }

    fn slot_index(&self, stage_idx: usize) -> Option<usize> {
        if stage_idx == NFC_STAGE_ID {
            (self.passes_len > self.prelim_len).then_some(self.prelim_len)
        } else if stage_idx < self.prelim_len {
            Some(stage_idx)
        } else {
            None
        }
    }

    fn ensure_materialized(
        &mut self,
        stage_idx: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if self.output_materialized {
            return Ok(());
        }
        self.output_materialized = true;
        if u64::try_from(self.borrowed_len).unwrap_or(u64::MAX) > self.options.output_bytes() {
            let _ = self.on_output_cap_exceeded(stage_idx);
            return Ok(());
        }
        let prefix = self
            .decoded
            .get(..self.borrowed_len)
            .ok_or(Exhaustion::Internal)?;
        if !prefix.is_empty() {
            acct.push_str_tracked(
                &mut self.output_buf.inner,
                &mut self.output_buf.requested_cap,
                prefix,
            )?;
        }
        Ok(())
    }

    fn attribute_live(
        &self,
        pass_idx: usize,
        start: u64,
        end: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<Loc, Exhaustion> {
        let mut refs: [&Pass; PRELIMINARY_REPAIR_ORDER.len() + 1] =
            [const { &EMPTY_PASS }; PRELIMINARY_REPAIR_ORDER.len() + 1];
        let mut n = 0usize;
        let max_idx = if pass_idx == NFC_STAGE_ID {
            self.prelim_len
        } else if pass_idx == OUTPUT_STAGE_ID {
            self.passes_len
        } else {
            pass_idx.min(self.prelim_len)
        };
        for (slot_idx, p) in &self.passes {
            if *slot_idx < max_idx
                && !p.is_empty()
                && let Some(dst) = refs.get_mut(n)
            {
                *dst = p;
                n += 1;
            }
        }
        let slice = refs.get(..n).unwrap_or(&[]);
        let attr = EditMap::try_attribute_live_passes(
            &self.ingress,
            slice,
            start,
            end,
            acct.storage.as_deref_mut(),
        )?;
        Ok(match attr {
            Attr::Exact(span) => Loc::Exact(span),
            Attr::Covering(span) => Loc::Covering(span),
            Attr::Disjoint(set) if set.spans().len() > MAX_LOCATION_SPANS => {
                Loc::Covering(set.covering_span())
            }
            Attr::Disjoint(set) => Loc::Disjoint(set),
            Attr::Unavailable => {
                Span::new(self.ingress.original().id(), 0, self.ingress.original_len())
                    .map_or(Loc::WholeField, Loc::Covering)
            }
        })
    }

    fn attribute_live_ranges(
        &self,
        pass_idx: usize,
        ranges: &[Range<u64>],
        acct: &mut Accounting<'_>,
    ) -> Result<Loc, Exhaustion> {
        if ranges.is_empty() {
            return Ok(
                Span::new(self.ingress.original().id(), 0, self.ingress.original_len())
                    .map_or(Loc::WholeField, Loc::Covering),
            );
        }
        if let [only] = ranges {
            return self.attribute_live(pass_idx, only.start, only.end, acct);
        }
        // Build a temporary EditMap view using live passes? Use direct merge via EditMap helpers
        // by attributing each range and merging.
        let mut exact_spans = crate::execution::TrackedVec::<Span>::new();
        let mut approximate = false;
        for r in ranges {
            let loc = self.attribute_live(pass_idx, r.start, r.end, acct)?;
            match loc {
                Loc::Exact(span) => {
                    if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                        exact_spans.release(acct.storage.as_deref_mut());
                        return Err(Accounting::map_storage_fail(sf));
                    }
                }
                Loc::Covering(span) => {
                    approximate = true;
                    if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                        exact_spans.release(acct.storage.as_deref_mut());
                        return Err(Accounting::map_storage_fail(sf));
                    }
                }
                Loc::Disjoint(set) => {
                    for &span in set.spans() {
                        if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                            exact_spans.release(acct.storage.as_deref_mut());
                            return Err(Accounting::map_storage_fail(sf));
                        }
                    }
                }
                Loc::WholeField => {
                    exact_spans.release(acct.storage.as_deref_mut());
                    return Ok(Loc::WholeField);
                }
            }
        }
        let attr = crate::execution::merge_spans_to_attribution(
            &mut exact_spans,
            approximate,
            acct.storage.as_deref_mut(),
        )?;
        Ok(match attr {
            Attr::Exact(span) => Loc::Exact(span),
            Attr::Covering(span) => Loc::Covering(span),
            Attr::Disjoint(set) if set.spans().len() > MAX_LOCATION_SPANS => {
                Loc::Covering(set.covering_span())
            }
            Attr::Disjoint(set) => Loc::Disjoint(set),
            Attr::Unavailable => {
                Span::new(self.ingress.original().id(), 0, self.ingress.original_len())
                    .map_or(Loc::WholeField, Loc::Covering)
            }
        })
    }

    fn make_diagnostic(
        &self,
        at: CheckPoint,
        text: &str,
    ) -> Result<Option<Diagnostic>, Exhaustion> {
        if !self.options.diagnostic()
            || u64::try_from(text.len()).map_or(true, |len| len > self.options.output_bytes())
        {
            return Ok(None);
        }
        let mut copy = String::new();
        copy.try_reserve_exact(text.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        copy.push_str(text);
        Ok(Some(Diagnostic::new(at, copy)))
    }

    fn release_passes(&mut self, acct: &mut Accounting<'_>) {
        for (_, mut pass) in std::mem::take(&mut self.passes) {
            pass.release(acct);
        }
        acct.release_tracked_vec(&mut self.passes, &mut self.passes_cap);
        acct.release_tracked_vec(&mut self.repair_violations, &mut self.repair_violations_cap);
    }

    fn release_on_err(&mut self, acct: &mut Accounting<'_>) {
        self.release_passes(acct);
        self.output_buf.release(acct.storage.as_deref_mut());
    }

    fn get_or_insert_pass(
        &mut self,
        slot: usize,
        rule: RuleId,
        acct: &mut Accounting<'_>,
    ) -> Result<&mut Pass, Exhaustion> {
        if let Some(pos) = self.passes.iter().position(|(s, _)| *s == slot) {
            return self
                .passes
                .get_mut(pos)
                .map(|(_, p)| p)
                .ok_or(Exhaustion::Internal);
        }
        let insert_at = self
            .passes
            .iter()
            .position(|(s, _)| *s > slot)
            .unwrap_or(self.passes.len());
        acct.reserve_tracked_vec(&mut self.passes, &mut self.passes_cap, 1, false)?;
        self.passes.insert(insert_at, (slot, Pass::new(rule)));
        self.passes
            .get_mut(insert_at)
            .map(|(_, p)| p)
            .ok_or(Exhaustion::Internal)
    }

    pub(crate) fn finish(
        &mut self,
        ingress_info: IngressInfo,
        counts: Counts,
        acct: &mut Accounting<'_>,
    ) -> Result<WholeOutcome, Exhaustion> {
        // Check exact stage precedence:
        // 1. Each preliminary repair stage (OutputBytes cap before conflicts of later stages).
        for i in 0..self.prelim_len {
            if self.output_cap_exceeded_stage == Some(i) {
                self.release_on_err(acct);
                return Err(Exhaustion::OutputBytes);
            }
            if let Some((_, violations)) = self.repair_violations.iter_mut().find(|(s, _)| *s == i)
                && violations.found()
            {
                let v = violations.take_out();
                self.release_on_err(acct);
                let (refused, all) = v.finish(ingress_info, None)?;
                return Ok(WholeOutcome::Refuse(refused, all));
            }
        }
        // 2. Candidate guards.
        if self.candidate_violations.found() {
            self.release_passes(acct);
            self.output_buf.release(acct.storage.as_deref_mut());
            let diagnostic = if self.track_candidate_diag {
                if self.candidate_diag_alloc_failed {
                    return Err(Exhaustion::AllocationFailed);
                } else if self.candidate_diag_overflow
                    || u64::try_from(self.candidate_diag.len())
                        .map_or(true, |len| len > self.options.output_bytes())
                {
                    None
                } else {
                    Some(Diagnostic::new(
                        CheckPoint::Candidate,
                        std::mem::take(&mut self.candidate_diag),
                    ))
                }
            } else {
                None
            };
            let (refused, all) = self
                .candidate_violations
                .take_out()
                .finish(ingress_info, diagnostic)?;
            return Ok(WholeOutcome::Refuse(refused, all));
        }
        // 3. NFC edit output cap.
        if self.output_cap_exceeded_stage == Some(NFC_STAGE_ID) {
            self.release_passes(acct);
            self.output_buf.release(acct.storage.as_deref_mut());
            return Err(Exhaustion::OutputBytes);
        }
        // 4. Output guards, postconditions, and limits.
        if self.output_violations.found() {
            self.release_passes(acct);
            let diagnostic = if !self.options.diagnostic() {
                self.output_buf.release(acct.storage.as_deref_mut());
                None
            } else if self.output_materialized {
                let diag = if self.output_cap_exceeded_stage.is_some()
                    || u64::try_from(self.output_buf.inner.len())
                        .map_or(true, |len| len > self.options.output_bytes())
                {
                    None
                } else {
                    Some(Diagnostic::new(
                        CheckPoint::Output,
                        std::mem::take(&mut self.output_buf.inner),
                    ))
                };
                self.output_buf.release(acct.storage.as_deref_mut());
                diag
            } else {
                self.make_diagnostic(CheckPoint::Output, self.decoded)?
            };
            let (refused, all) = self
                .output_violations
                .take_out()
                .finish(ingress_info, diagnostic)?;
            return Ok(WholeOutcome::Refuse(refused, all));
        }
        // 5. Final output cap check on Pass.
        let final_len = if self.output_materialized {
            self.output_buf.inner.len()
        } else {
            self.decoded.len()
        };
        if let Err(ex) = require_output_bytes(
            u64::try_from(final_len).unwrap_or(u64::MAX),
            self.options.output_bytes(),
        ) {
            self.release_passes(acct);
            self.output_buf.release(acct.storage.as_deref_mut());
            return Err(ex);
        }
        // 6. Build exact RepairLedger from non-empty passes (stored in ascending slot order).
        let mut edit_map = EditMap::with_ingress(self.ingress.clone(), output_info())
            .ok_or(Exhaustion::Internal)?;
        let passes = std::mem::take(&mut self.passes);
        for (_, pass) in passes {
            if pass.is_empty() {
                let mut p = pass;
                p.release(acct);
            } else {
                edit_map.push_pass(pass, acct)?;
            }
        }
        acct.release_tracked_vec(&mut self.passes, &mut self.passes_cap);
        acct.release_tracked_vec(&mut self.repair_violations, &mut self.repair_violations_cap);
        let repairs = edit_map.finish(acct)?;
        let materialized = if self.output_materialized {
            Some(std::mem::take(&mut self.output_buf.inner))
        } else {
            None
        };
        Ok(WholeOutcome::Pass {
            materialized,
            counts,
            repairs,
            ingress: ingress_info,
        })
    }
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum WholeOutcome {
    Pass {
        materialized: Option<String>,
        counts: Counts,
        repairs: RepairLedger,
        ingress: IngressInfo,
    },
    Refuse(crate::Refused, Vec<Violation>),
}

static EMPTY_PASS: Pass = Pass::new(RuleId::CR);

impl AdmitSink for WholeSink<'_> {
    type OutGuard<'p> = ();

    const USE_STREAM_FAST_PATH: bool = false;

    fn on_pass_edit(
        &mut self,
        stage_idx: usize,
        rule: RuleId,
        in_start: u64,
        in_end: u64,
        out_start: u64,
        replacement: &str,
        prefix: usize,
        suffix: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(slot) = self.slot_index(stage_idx) else {
            return Err(Exhaustion::Internal);
        };
        self.ensure_materialized(stage_idx, acct)?;
        let (s, e) = (
            usize::try_from(in_start).map_err(|_| Exhaustion::Internal)?,
            usize::try_from(in_end).map_err(|_| Exhaustion::Internal)?,
        );
        let o = usize::try_from(out_start).map_err(|_| Exhaustion::Internal)?;
        if let Some(flag) = self.stage_has_edit.get_mut(slot) {
            *flag = true;
        }
        let pass = self.get_or_insert_pass(slot, rule, acct)?;
        pass.push(s..e, o, replacement, prefix, suffix, acct)
    }

    fn on_pass_delete_repeat(
        &mut self,
        stage_idx: usize,
        rule: RuleId,
        in_start: u64,
        scalar: char,
        count: u64,
        out_start: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(slot) = self.slot_index(stage_idx) else {
            return Err(Exhaustion::Internal);
        };
        self.ensure_materialized(stage_idx, acct)?;
        let s = usize::try_from(in_start).map_err(|_| Exhaustion::Internal)?;
        let o = usize::try_from(out_start).map_err(|_| Exhaustion::Internal)?;
        if let Some(flag) = self.stage_has_edit.get_mut(slot) {
            *flag = true;
        }
        let pass = self.get_or_insert_pass(slot, rule, acct)?;
        pass.push_delete_repeat(s, scalar.len_utf8(), count, o, acct)
    }

    fn on_pass_finished(
        &mut self,
        stage_idx: usize,
        in_len: u64,
        out_len: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(slot) = self.slot_index(stage_idx) else {
            return Ok(());
        };
        let has_edit = self.stage_has_edit.get(slot).copied().unwrap_or(false);
        if has_edit && out_len > self.options.output_bytes() {
            let _ = self.on_output_cap_exceeded(stage_idx);
        }
        if let Some(pos) = self.passes.iter().position(|(s, _)| *s == slot)
            && let Some(entry) = self.passes.get_mut(pos)
        {
            if entry.1.is_empty() {
                let (_, mut p) = self.passes.remove(pos);
                p.release(acct);
            } else {
                let il = usize::try_from(in_len).map_err(|_| Exhaustion::Internal)?;
                let ol = usize::try_from(out_len).map_err(|_| Exhaustion::Internal)?;
                let (_, pass) = self.passes.remove(pos);
                let finished = pass.finish(il, ol)?;
                self.passes.insert(pos, (slot, finished));
            }
        }
        Ok(())
    }

    fn on_candidate_keep(&mut self, text: &str) {
        if !self.track_candidate_diag || self.candidate_diag_overflow {
            return;
        }
        let next = self.candidate_diag.len().saturating_add(text.len());
        if u64::try_from(next).map_or(true, |n| n > self.options.output_bytes()) {
            self.candidate_diag_overflow = true;
            self.candidate_diag = String::new();
            return;
        }
        if self.candidate_diag.try_reserve(text.len()).is_err() {
            self.candidate_diag_overflow = true;
            self.candidate_diag_alloc_failed = true;
            self.candidate_diag = String::new();
            return;
        }
        self.candidate_diag.push_str(text);
    }

    fn on_candidate_keep_repeat(&mut self, scalar: char, count: u64) {
        if !self.track_candidate_diag || self.candidate_diag_overflow || count == 0 {
            return;
        }
        let mut buf = [0u8; 4];
        let s = scalar.encode_utf8(&mut buf);
        let add = (s.len() as u64).saturating_mul(count);
        let next = (self.candidate_diag.len() as u64).saturating_add(add);
        if next > self.options.output_bytes() {
            self.candidate_diag_overflow = true;
            self.candidate_diag = String::new();
            return;
        }
        let Ok(add_usize) = usize::try_from(add) else {
            self.candidate_diag_overflow = true;
            self.candidate_diag = String::new();
            return;
        };
        if self.candidate_diag.try_reserve(add_usize).is_err() {
            self.candidate_diag_overflow = true;
            self.candidate_diag_alloc_failed = true;
            self.candidate_diag = String::new();
            return;
        }
        for _ in 0..count {
            self.candidate_diag.push_str(s);
        }
    }

    fn on_output_keep(
        &mut self,
        text: &str,
        from_edit: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if text.is_empty() {
            return Ok(());
        }
        if from_edit && !self.output_materialized {
            self.ensure_materialized(NFC_STAGE_ID, acct)?;
        }
        if !self.output_materialized {
            self.borrowed_len = self.borrowed_len.saturating_add(text.len());
            return Ok(());
        }
        if self.output_cap_exceeded_stage.is_some() {
            return Ok(());
        }
        let next = u64::try_from(self.output_buf.inner.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
        if next > self.options.output_bytes() {
            let _ = self.on_output_cap_exceeded(NFC_STAGE_ID);
            return Ok(());
        }
        acct.push_str_tracked(
            &mut self.output_buf.inner,
            &mut self.output_buf.requested_cap,
            text,
        )
    }

    fn on_output_keep_repeat(
        &mut self,
        scalar: char,
        count: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if count == 0 {
            return Ok(());
        }
        let mut buf = [0u8; 4];
        let s = scalar.encode_utf8(&mut buf);
        let add = (s.len() as u64).saturating_mul(count);
        if !self.output_materialized {
            let add_u = usize::try_from(add).map_err(|_| Exhaustion::OutputBytes)?;
            self.borrowed_len = self.borrowed_len.saturating_add(add_u);
            return Ok(());
        }
        if self.output_cap_exceeded_stage.is_some() {
            return Ok(());
        }
        let next = u64::try_from(self.output_buf.inner.len())
            .unwrap_or(u64::MAX)
            .saturating_add(add);
        if next > self.options.output_bytes() {
            let _ = self.on_output_cap_exceeded(NFC_STAGE_ID);
            return Ok(());
        }
        let add_u = usize::try_from(add).map_err(|_| Exhaustion::OutputBytes)?;
        acct.reserve_str_tracked(
            &mut self.output_buf.inner,
            &mut self.output_buf.requested_cap,
            add_u,
        )?;
        for _ in 0..count {
            self.output_buf.inner.push_str(s);
        }
        Ok(())
    }

    fn on_output_replacement(
        &mut self,
        replacement: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.ensure_materialized(NFC_STAGE_ID, acct)?;
        if self.output_cap_exceeded_stage.is_some() || replacement.is_empty() {
            return Ok(());
        }
        let next = u64::try_from(self.output_buf.inner.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(replacement.len()).unwrap_or(u64::MAX));
        if next > self.options.output_bytes() {
            let _ = self.on_output_cap_exceeded(NFC_STAGE_ID);
            return Ok(());
        }
        acct.push_str_tracked(
            &mut self.output_buf.inner,
            &mut self.output_buf.requested_cap,
            replacement,
        )
    }

    fn on_violation(
        &mut self,
        at: CheckPoint,
        pass_idx: usize,
        reason: Reason,
        span: Range<u64>,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let loc = self.attribute_live(pass_idx, span.start, span.end, acct)?;
        match at {
            CheckPoint::Candidate => self.candidate_violations.push(reason, loc),
            CheckPoint::Output => self.output_violations.push(reason, loc),
            _ => Err(Exhaustion::Internal),
        }
    }

    fn on_whole_field_violation(
        &mut self,
        at: CheckPoint,
        reason: Reason,
    ) -> Result<(), Exhaustion> {
        match at {
            CheckPoint::Output => self.output_violations.push(reason, Loc::WholeField),
            CheckPoint::Candidate => self.candidate_violations.push(reason, Loc::WholeField),
            _ => Err(Exhaustion::Internal),
        }
    }

    fn on_repair_conflict(
        &mut self,
        stage_idx: usize,
        rule: RuleId,
        conflict: RepairConflict,
        acct: &mut Accounting<'_>,
    ) -> Result<bool, Exhaustion> {
        let is_covering = conflict.sources.is_covering();
        let loc = match self.attribute_live_ranges(stage_idx, conflict.sources.as_slice(), acct)? {
            Loc::Exact(span) if is_covering => Loc::Covering(span),
            other => other,
        };
        let edited = match (conflict.edited, conflict.edited_char) {
            (Some(range), Some(scalar)) => {
                let eloc = self.attribute_live(stage_idx, range.start, range.end, acct)?;
                Some(Edited {
                    scalar,
                    location: eloc,
                })
            }
            _ => None,
        };
        let violations = if let Some(pos) = self
            .repair_violations
            .iter()
            .position(|(s, _)| *s == stage_idx)
        {
            &mut self
                .repair_violations
                .get_mut(pos)
                .ok_or(Exhaustion::Internal)?
                .1
        } else {
            acct.push_tracked(
                &mut self.repair_violations,
                &mut self.repair_violations_cap,
                (
                    stage_idx,
                    Violations::new(CheckPoint::Repair(rule), self.witnesses),
                ),
            )?;
            &mut self
                .repair_violations
                .last_mut()
                .ok_or(Exhaustion::Internal)?
                .1
        };
        violations.push_edited(
            Reason::RepairConflict {
                id: rule,
                cause: ConflictCause::ChangesGraphemeSegmentation,
            },
            loc,
            edited,
        )?;
        Ok(true)
    }

    fn has_candidate_refusal(&self) -> bool {
        self.candidate_violations.found()
    }

    fn is_candidate_saturated_at(&self, orig_offset: u64) -> bool {
        self.ingress.is_utf8_identity() && self.candidate_violations.is_saturated_after(orig_offset)
    }

    fn record_bulk_candidate_rule(&mut self, rule: RuleId, count: u64) {
        self.candidate_violations
            .record_bulk(crate::admission::Subject::Rule(rule), count);
    }

    fn keeps_candidate_text(&self) -> bool {
        self.track_candidate_diag && !self.candidate_diag_overflow
    }

    fn on_output_cap_exceeded(&mut self, stage_idx: usize) -> Result<(), Exhaustion> {
        if self
            .output_cap_exceeded_stage
            .is_none_or(|prev| stage_idx < prev)
        {
            self.output_cap_exceeded_stage = Some(stage_idx);
        }
        Ok(())
    }

    const KEEPS_OUTPUT: bool = true;

    fn output_so_far(&self) -> Option<&str> {
        if self.output_cap_exceeded_stage.is_some() {
            None
        } else if self.output_materialized {
            Some(&self.output_buf.inner)
        } else {
            self.decoded.get(..self.borrowed_len)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// StreamSink: byte callback, bounded kept repairs, bounded ProvWindow (constant memory!)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct ProvEdit {
    before_start: u64,
    before_end: u64,
    after_start: u64,
    after_end: u64,
}

struct ProvWindow {
    ring: VecDeque<ProvEdit>,
    /// Cumulative (before_end - after_end) of evicted edits; once evicted, offsets before
    /// `evicted_after_end` collapse to `Covering`.
    evicted_after_end: u64,
    evicted_before_end: u64,
    has_eviction: bool,
    ring_cap: usize,
}

impl ProvWindow {
    const fn new() -> Self {
        Self {
            ring: VecDeque::new(),
            evicted_after_end: 0,
            evicted_before_end: 0,
            has_eviction: false,
            ring_cap: 0,
        }
    }

    fn push(&mut self, edit: ProvEdit, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        if self.ring.len() >= PROV_WINDOW_CAP
            && let Some(ev) = self.ring.pop_front()
        {
            self.has_eviction = true;
            self.evicted_before_end = ev.before_end;
            self.evicted_after_end = ev.after_end;
        }
        acct.push_tracked_deque(&mut self.ring, &mut self.ring_cap, edit)
    }

    fn map_back(&self, start: u64, end: u64) -> (Range<u64>, bool) {
        if self.ring.is_empty() && !self.has_eviction {
            return (start..end, false);
        }
        if self.has_eviction && start < self.evicted_after_end {
            let approx_s = start.saturating_add(
                self.evicted_before_end
                    .saturating_sub(self.evicted_after_end),
            );
            let approx_e = end.saturating_add(
                self.evicted_before_end
                    .saturating_sub(self.evicted_after_end),
            );
            return (approx_s..approx_e, true);
        }
        let mut approx = false;
        let mut prev_before_end = self.evicted_before_end;
        let mut prev_after_end = self.evicted_after_end;
        let mut mapped_start: Option<u64> = None;
        let mut mapped_end: Option<u64> = None;
        for ed in &self.ring {
            if ed.after_end <= start {
                prev_before_end = ed.before_end;
                prev_after_end = ed.after_end;
                continue;
            }
            if mapped_start.is_none() {
                mapped_start = Some(if start < ed.after_start {
                    prev_before_end.saturating_add(start.saturating_sub(prev_after_end))
                } else {
                    if start > ed.after_start {
                        approx = true;
                    }
                    ed.before_start
                });
            }
            if end <= ed.after_start {
                mapped_end =
                    Some(prev_before_end.saturating_add(end.saturating_sub(prev_after_end)));
                break;
            }
            if end <= ed.after_end {
                if end < ed.after_end {
                    approx = true;
                }
                mapped_end = Some(ed.before_end);
                break;
            }
            prev_before_end = ed.before_end;
            prev_after_end = ed.after_end;
        }
        let ms = mapped_start.unwrap_or_else(|| {
            prev_before_end.saturating_add(start.saturating_sub(prev_after_end))
        });
        let me = mapped_end
            .unwrap_or_else(|| prev_before_end.saturating_add(end.saturating_sub(prev_after_end)));
        (ms..me.max(ms), approx)
    }

    fn release(&mut self, acct: &mut Accounting<'_>) {
        if self.ring_cap > 0 {
            acct.release_tracked_deque(&mut self.ring, &mut self.ring_cap);
        }
    }
}

struct StreamPassState {
    rule: RuleId,
    total: u64,
    last_before_end: Option<u64>,
    kept: Vec<StreamRepair>,
    kept_bytes: usize,
    kept_cap: usize,
    truncated: bool,
    prov: ProvWindow,
}

impl StreamPassState {
    const fn new(rule: RuleId, kept_cap: usize) -> Self {
        Self {
            rule,
            total: 0,
            last_before_end: None,
            kept: Vec::new(),
            kept_bytes: 0,
            kept_cap,
            truncated: false,
            prov: ProvWindow::new(),
        }
    }

    fn release(&mut self, acct: &mut Accounting<'_>) {
        if self.prov.ring_cap > 0 {
            self.prov.release(acct);
        }
    }
}

/// Segments an [`IngressWindow`] keeps. Each but the latest holds 32 scalars or more, so the
/// window locates at least the latest 8,160 scalars exactly, and any number in runs of one length.
const INGRESS_WINDOW_SEGS: usize = 256;
/// Scalars of a mixed segment, two bits of length each.
const MIXED_SEG_SCALARS: u32 = 32;

/// Scalars from decoded offset `dec`, `units` UTF-16 code units into the original: `count`
/// scalars of one UTF-8 length `lens + 1` (`run`), or up to [`MIXED_SEG_SCALARS`] with each
/// length minus one in two bits of `lens`, as [`IngressMap`] keeps them.
#[derive(Clone, Copy)]
struct IngressSeg {
    dec: u64,
    units: u64,
    lens: u64,
    count: u32,
    run: bool,
}

/// UTF-16 code units of a scalar of `len` UTF-8 bytes.
const fn utf16_units_of(len: u64) -> u64 {
    if len == 4 { 2 } else { 1 }
}

/// Where the latest decoded text of a UTF-16 stream is in the original, so the stream locates a
/// span the way [`IngressMap`] does for the whole text. An offset older than the window maps to
/// the range it must lie in, since a scalar's UTF-16 units are between a third of its UTF-8 bytes
/// and all of them. Its 8 KiB are allocated once and, like the engine's own state, not charged
/// to working storage, so a check that holds nothing still needs none.
struct IngressWindow {
    segs: VecDeque<IngressSeg>,
    end_dec: u64,
    end_units: u64,
}

impl IngressWindow {
    const fn new() -> Self {
        Self {
            segs: VecDeque::new(),
            end_dec: 0,
            end_units: 0,
        }
    }

    /// Record the next decoded text, which the engine is about to read.
    fn record(&mut self, text: &str) -> Result<(), Exhaustion> {
        let bytes = text.as_bytes();
        let len_at = |i: usize| match bytes.get(i) {
            Some(&b) if b < 0x80 => 1,
            Some(&b) if b < 0xE0 => 2,
            Some(&b) if b < 0xF0 => 3,
            Some(_) => 4,
            None => 0,
        };
        let mut i = 0;
        while i < bytes.len() {
            let len = len_at(i);
            let mut j = i + len;
            while len_at(j) == len {
                j += len;
            }
            self.push(len as u64, ((j - i) / len) as u64)?;
            i = j;
        }
        Ok(())
    }

    /// Append `n` scalars of `len` UTF-8 bytes.
    fn push(&mut self, len: u64, mut n: u64) -> Result<(), Exhaustion> {
        while n > 0 {
            let take = match self.segs.back_mut() {
                Some(seg) if seg.run && seg.lens + 1 == len && seg.count < u32::MAX => {
                    let take = u32::try_from(n)
                        .unwrap_or(u32::MAX)
                        .min(u32::MAX - seg.count);
                    seg.count += take;
                    u64::from(take)
                }
                Some(seg) if seg.run && seg.count < MIXED_SEG_SCALARS => {
                    // A short run before a scalar of another length joins it in a mixed segment.
                    let len_bits = seg.lens;
                    seg.lens = (0..seg.count).fold(0, |acc, k| acc | (len_bits << (2 * k)));
                    seg.run = false;
                    continue;
                }
                Some(seg) if !seg.run && seg.count < MIXED_SEG_SCALARS => {
                    let take = u32::try_from(n)
                        .unwrap_or(u32::MAX)
                        .min(MIXED_SEG_SCALARS - seg.count);
                    for k in seg.count..seg.count + take {
                        seg.lens |= (len - 1) << (2 * k);
                    }
                    seg.count += take;
                    u64::from(take)
                }
                _ => {
                    if self.segs.len() == INGRESS_WINDOW_SEGS {
                        self.segs.pop_front();
                    } else if self.segs.capacity() == 0 {
                        self.segs
                            .try_reserve_exact(INGRESS_WINDOW_SEGS)
                            .map_err(|_| Exhaustion::AllocationFailed)?;
                    }
                    self.segs.push_back(IngressSeg {
                        dec: self.end_dec,
                        units: self.end_units,
                        lens: len - 1,
                        count: 0,
                        run: true,
                    });
                    continue;
                }
            };
            self.end_dec += take * len;
            self.end_units += take * utf16_units_of(len);
            n -= take;
        }
        Ok(())
    }

    /// The UTF-16 code units before decoded offset `dec`, and whether that is only a bound: the
    /// lower one for a start, the upper one for an end (`is_end`).
    fn units_at(&self, dec: u64, is_end: bool) -> (u64, bool) {
        if dec >= self.end_dec {
            return (self.end_units, dec > self.end_dec);
        }
        let Some(first) = self.segs.front().filter(|first| first.dec <= dec) else {
            if dec == 0 {
                return (0, false);
            }
            let (anchor_dec, anchor_units) = self
                .segs
                .front()
                .map_or((self.end_dec, self.end_units), |seg| (seg.dec, seg.units));
            let gap = anchor_dec - dec;
            return if is_end {
                (anchor_units.saturating_sub(gap.div_ceil(3)).min(dec), true)
            } else {
                (anchor_units.saturating_sub(gap).max(dec.div_ceil(3)), true)
            };
        };
        let index = self.segs.partition_point(|seg| seg.dec <= dec) - 1;
        let seg = self.segs.get(index).copied().unwrap_or(*first);
        let mut at = seg.dec;
        let mut units = seg.units;
        let mut step_lens = seg.lens;
        if seg.run {
            let len = seg.lens + 1;
            let whole = (dec - at) / len;
            at += whole * len;
            units += whole * utf16_units_of(len);
        }
        loop {
            let len = if seg.run {
                seg.lens + 1
            } else {
                (step_lens & 3) + 1
            };
            if dec == at {
                return (units, false);
            }
            if dec < at + len {
                return (units + if is_end { utf16_units_of(len) } else { 0 }, true);
            }
            at += len;
            units += utf16_units_of(len);
            step_lens >>= 2;
        }
    }
}

struct StreamSink<'w> {
    options: StreamOptions,
    /// For UTF-16 input, where the decoded text is in the original.
    ingress: Option<IngressWindow>,
    sig_bytes: u64,
    prelim_len: usize,
    passes_len: usize,
    passes: [Option<StreamPassState>; MAX_PASSES],
    refused_at: Option<CheckPoint>,
    refused_stage_order: usize,
    counts: [u64; SUBJECTS],
    kept_violations: Vec<StreamViolation>,
    total_violations: u64,
    out_bytes: u64,
    callback: &'w mut StreamOutputCallback<'w>,
    callback_err: Option<OperationError>,
    stopped_output: bool,
}

impl<'w> StreamSink<'w> {
    fn new(
        options: StreamOptions,
        encoding: SourceEncoding,
        prelim_rules: &[RuleId],
        repair_nfc: bool,
        callback: &'w mut StreamOutputCallback<'w>,
    ) -> Self {
        let mut passes: [Option<StreamPassState>; MAX_PASSES] = [const { None }; MAX_PASSES];
        let mut len = 0usize;
        for &rule in prelim_rules {
            if let Some(slot) = passes.get_mut(len) {
                *slot = Some(StreamPassState::new(rule, options.kept_repairs_cap));
                len += 1;
            }
        }
        if repair_nfc && let Some(slot) = passes.get_mut(len) {
            *slot = Some(StreamPassState::new(
                RuleId::NON_NFC,
                options.kept_repairs_cap,
            ));
            len += 1;
        }
        Self {
            options,
            ingress: (encoding != SourceEncoding::Utf8).then(IngressWindow::new),
            sig_bytes: 0,
            prelim_len: prelim_rules.len(),
            passes_len: len,
            passes,
            refused_at: None,
            refused_stage_order: usize::MAX,
            counts: [0; SUBJECTS],
            kept_violations: Vec::new(),
            total_violations: 0,
            out_bytes: 0,
            callback,
            callback_err: None,
            stopped_output: false,
        }
    }

    fn slot_index(&self, stage_idx: usize) -> Option<usize> {
        if stage_idx == NFC_STAGE_ID {
            (self.passes_len > self.prelim_len).then_some(self.prelim_len)
        } else if stage_idx < self.prelim_len {
            Some(stage_idx)
        } else {
            None
        }
    }

    fn stage_order(at: CheckPoint, prelim_rules: &[Option<StreamPassState>]) -> usize {
        match at {
            CheckPoint::Ingress => 0,
            CheckPoint::Repair(rule) => prelim_rules
                .iter()
                .position(|p| p.as_ref().is_some_and(|s| s.rule == rule))
                .map_or(1, |i| i + 1),
            CheckPoint::Candidate => prelim_rules.len() + 1,
            CheckPoint::Output => prelim_rules.len() + 2,
        }
    }

    fn map_to_original(&self, pass_idx: usize, start: u64, end: u64) -> StreamLocation {
        let mut cur = start..end;
        let mut approx = false;
        let max_idx = if pass_idx == NFC_STAGE_ID {
            self.prelim_len
        } else if pass_idx == OUTPUT_STAGE_ID {
            self.passes_len
        } else {
            pass_idx.min(self.prelim_len)
        };
        for p in self.passes.iter().take(max_idx).rev().flatten() {
            let (mapped, a) = p.prov.map_back(cur.start, cur.end);
            cur = mapped;
            approx |= a;
        }
        // A UTF-16 original holds two bytes per code unit of the decoded text before an offset.
        if let Some(window) = &self.ingress {
            let (start, approx_start) = window.units_at(cur.start, false);
            let (end, approx_end) = window.units_at(cur.end, true);
            cur = start.saturating_mul(2)..end.saturating_mul(2);
            approx |= approx_start || approx_end;
        }
        cur.start = cur.start.saturating_add(self.sig_bytes);
        cur.end = cur.end.saturating_add(self.sig_bytes);
        if approx {
            StreamLocation::Covering(cur)
        } else {
            StreamLocation::Exact(cur)
        }
    }

    fn record_violation(&mut self, at: CheckPoint, reason: Reason, location: StreamLocation) {
        let prelim = self.passes.get(..self.prelim_len).unwrap_or(&[]);
        let order = Self::stage_order(at, prelim);
        if order > self.refused_stage_order {
            return;
        }
        if order < self.refused_stage_order {
            self.refused_at = Some(at);
            self.refused_stage_order = order;
            self.counts = [0; SUBJECTS];
            self.kept_violations.clear();
            self.total_violations = 0;
            self.stopped_output = true;
        }
        let pos = reason.subject().position();
        if let Some(c) = self.counts.get_mut(pos) {
            *c = c.saturating_add(1);
        }
        self.total_violations = self.total_violations.saturating_add(1);
        let item = StreamViolation {
            at,
            reason,
            location,
        };
        if self.kept_violations.len() < WITNESSES {
            self.kept_violations.push(item);
            self.kept_violations.sort_unstable_by_key(|v| {
                (
                    v.location.is_whole_field(),
                    v.location.start(),
                    v.location.end(),
                    v.reason.subject().position(),
                )
            });
        } else if let Some(last) = self.kept_violations.last() {
            let key = |v: &StreamViolation| {
                (
                    v.location.is_whole_field(),
                    v.location.start(),
                    v.location.end(),
                    v.reason.subject().position(),
                )
            };
            if key(&item) < key(last) {
                self.kept_violations.pop();
                self.kept_violations.push(item);
                self.kept_violations.sort_unstable_by_key(key);
            }
        }
    }

    fn emit_str(&mut self, text: &str) -> Result<(), Exhaustion> {
        if self.stopped_output || self.callback_err.is_some() || text.is_empty() {
            return Ok(());
        }
        let next = self.out_bytes.saturating_add(text.len() as u64);
        if next > self.options.output_bytes {
            return Err(Exhaustion::OutputBytes);
        }
        if let Err(err) = (self.callback)(text) {
            self.callback_err = Some(err);
            return Err(Exhaustion::Internal);
        }
        self.out_bytes = next;
        Ok(())
    }

    fn record_repair(
        &mut self,
        stage_idx: usize,
        in_start: u64,
        in_end: u64,
        out_start: u64,
        replacement: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(slot) = self.slot_index(stage_idx) else {
            return Err(Exhaustion::Internal);
        };
        let source = self.map_to_original(stage_idx, in_start, in_end);
        let Some(Some(pass)) = self.passes.get_mut(slot) else {
            return Err(Exhaustion::Internal);
        };
        pass.prov.push(
            ProvEdit {
                before_start: in_start,
                before_end: in_end,
                after_start: out_start,
                after_end: out_start.saturating_add(replacement.len() as u64),
            },
            acct,
        )?;
        // Coalesce adjacent edits into the same logical repair regardless of whether `kept` is
        // capped or truncated so `pass.total` always matches the whole-text ledger.
        let adjacent = pass.last_before_end == Some(in_start);
        pass.last_before_end = Some(in_end);
        if adjacent {
            if !pass.truncated {
                if let Some(last) = pass.kept.last_mut()
                    && pass.kept_bytes.saturating_add(replacement.len())
                        <= MAX_KEPT_REPLACEMENT_BYTES
                {
                    last.before.end = in_end;
                    last.source = match (&last.source, &source) {
                        (StreamLocation::Exact(a), StreamLocation::Exact(b))
                            if a.end == b.start =>
                        {
                            StreamLocation::Exact(a.start..b.end)
                        }
                        (
                            StreamLocation::Exact(a) | StreamLocation::Covering(a),
                            StreamLocation::Exact(b) | StreamLocation::Covering(b),
                        ) => StreamLocation::Covering(a.start.min(b.start)..a.end.max(b.end)),
                        (StreamLocation::WholeField, _) | (_, StreamLocation::WholeField) => {
                            StreamLocation::WholeField
                        }
                        _ => {
                            let s = last.source.start().min(source.start());
                            let e = last.source.end().max(source.end());
                            StreamLocation::Covering(s..e)
                        }
                    };
                    last.replacement.push_str(replacement);
                    pass.kept_bytes = pass.kept_bytes.saturating_add(replacement.len());
                } else {
                    pass.truncated = true;
                }
            }
            return Ok(());
        }
        pass.total = pass.total.saturating_add(1);
        if !pass.truncated
            && pass.kept.len() < pass.kept_cap
            && pass.kept_bytes.saturating_add(replacement.len()) <= MAX_KEPT_REPLACEMENT_BYTES
        {
            let mut rep = String::new();
            rep.try_reserve_exact(replacement.len())
                .map_err(|_| Exhaustion::AllocationFailed)?;
            rep.push_str(replacement);
            pass.kept_bytes = pass.kept_bytes.saturating_add(rep.len());
            pass.kept.push(StreamRepair {
                before: in_start..in_end,
                replacement: rep,
                source,
            });
        } else {
            pass.truncated = true;
        }
        Ok(())
    }

    fn finish(
        mut self,
        counts: MeasureCounts,
        ingress: IngressInfo,
        acct: &mut Accounting<'_>,
    ) -> StreamAdmission {
        for p in self.passes.iter_mut().flatten() {
            p.release(acct);
        }
        if let Some(at) = self.refused_at {
            return StreamAdmission::Refuse(StreamRefused {
                at,
                violations: Detail::new(self.kept_violations, self.total_violations),
                counts: self.counts,
                ingress,
            });
        }
        let repairs = self
            .passes
            .into_iter()
            .flatten()
            .filter(|p| p.total > 0)
            .map(|p| StreamPassRepairs {
                rule: p.rule,
                total: p.total,
                kept: p.kept,
                truncated: p.truncated,
            })
            .collect();
        StreamAdmission::Pass(StreamAccepted {
            output_bytes: self.out_bytes,
            counts,
            repairs,
            ingress,
        })
    }
}

impl AdmitSink for StreamSink<'_> {
    type OutGuard<'p> = Option<FusedDispatcher<'p>>;

    fn on_pass_edit(
        &mut self,
        stage_idx: usize,
        _rule: RuleId,
        in_start: u64,
        in_end: u64,
        out_start: u64,
        replacement: &str,
        _prefix: usize,
        _suffix: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.record_repair(stage_idx, in_start, in_end, out_start, replacement, acct)
    }

    fn on_pass_delete_repeat(
        &mut self,
        stage_idx: usize,
        _rule: RuleId,
        in_start: u64,
        scalar: char,
        count: u64,
        out_start: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let in_end = in_start.saturating_add(count.saturating_mul(scalar.len_utf8() as u64));
        self.record_repair(stage_idx, in_start, in_end, out_start, "", acct)
    }

    fn on_pass_finished(
        &mut self,
        _stage_idx: usize,
        _in_len: u64,
        _out_len: u64,
        _acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        Ok(())
    }

    fn on_output_keep(
        &mut self,
        text: &str,
        _from_edit: bool,
        _acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.emit_str(text)
    }

    fn on_output_keep_repeat(
        &mut self,
        scalar: char,
        mut count: u64,
        _acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let mut ch_buf = [0u8; 4];
        let s = scalar.encode_utf8(&mut ch_buf).as_bytes();
        let mut batch = [0u8; 256];
        let mut filled = 0usize;
        let max_copies = usize::try_from(count).unwrap_or(usize::MAX);
        while filled + s.len() <= batch.len() && (filled / s.len()) < max_copies {
            if let Some(dst) = batch.get_mut(filled..filled + s.len()) {
                dst.copy_from_slice(s);
            }
            filled += s.len();
        }
        let per_batch = (filled / s.len()) as u64;
        if per_batch == 0 {
            return Ok(());
        }
        while count >= per_batch {
            let chunk = batch.get(..filled).unwrap_or(&[]);
            if let Ok(text) = std::str::from_utf8(chunk) {
                self.emit_str(text)?;
            }
            count -= per_batch;
        }
        if count > 0 {
            let rem = usize::try_from(count).unwrap_or(0).saturating_mul(s.len());
            let chunk = batch.get(..rem).unwrap_or(&[]);
            if let Ok(text) = std::str::from_utf8(chunk) {
                self.emit_str(text)?;
            }
        }
        Ok(())
    }

    fn on_output_replacement(
        &mut self,
        replacement: &str,
        _acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.emit_str(replacement)
    }

    fn on_violation(
        &mut self,
        at: CheckPoint,
        pass_idx: usize,
        reason: Reason,
        span: Range<u64>,
        _acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let loc = self.map_to_original(pass_idx, span.start, span.end);
        self.record_violation(at, reason, loc);
        Ok(())
    }

    fn on_whole_field_violation(
        &mut self,
        at: CheckPoint,
        reason: Reason,
    ) -> Result<(), Exhaustion> {
        self.record_violation(at, reason, StreamLocation::WholeField);
        Ok(())
    }

    fn on_repair_conflict(
        &mut self,
        stage_idx: usize,
        rule: RuleId,
        conflict: RepairConflict,
        _acct: &mut Accounting<'_>,
    ) -> Result<bool, Exhaustion> {
        let loc = match conflict.sources.bounds() {
            Some(b)
                if !conflict.sources.is_covering() && conflict.sources.as_slice().len() == 1 =>
            {
                self.map_to_original(stage_idx, b.start, b.end)
            }
            Some(b) => {
                StreamLocation::Covering(match self.map_to_original(stage_idx, b.start, b.end) {
                    StreamLocation::Exact(r) | StreamLocation::Covering(r) => r,
                    _ => b,
                })
            }
            None => StreamLocation::WholeField,
        };
        self.record_violation(
            CheckPoint::Repair(rule),
            Reason::RepairConflict {
                id: rule,
                cause: ConflictCause::ChangesGraphemeSegmentation,
            },
            loc,
        );
        Ok(true)
    }

    fn has_candidate_refusal(&self) -> bool {
        self.refused_stage_order <= self.prelim_len + 1
    }

    fn is_candidate_saturated_at(&self, orig_offset: u64) -> bool {
        self.ingress.is_none()
            && self.sig_bytes == 0
            && self.refused_at == Some(CheckPoint::Candidate)
            && self.kept_violations.len() >= WITNESSES
            && self
                .kept_violations
                .last()
                .is_some_and(|v| !v.location.is_whole_field() && v.location.start() < orig_offset)
    }

    fn record_bulk_candidate_rule(&mut self, rule: RuleId, count: u64) {
        if count == 0 {
            return;
        }
        let pos = crate::admission::Subject::Rule(rule).position();
        if let Some(c) = self.counts.get_mut(pos) {
            *c = c.saturating_add(count);
        }
        self.total_violations = self.total_violations.saturating_add(count);
    }

    fn on_output_cap_exceeded(&mut self, _stage_idx: usize) -> Result<(), Exhaustion> {
        Err(Exhaustion::OutputBytes)
    }
}

// ---------------------------------------------------------------------------------------------
// Shared AdmitEngine<'p, S: AdmitSink>
// ---------------------------------------------------------------------------------------------

/// Zero-alloc single-slot buffer for conflicts emitted inside `PrelimRepair::push_scalar` /
/// `finish` (only `LineEndWhitespace` emits conflicts there), drained immediately afterward so
/// `emit` and `on_conflict` never alias `tail.sink`.
#[derive(Default)]
struct PendingConflicts {
    first: Option<RepairConflict>,
    extra: Vec<RepairConflict>,
}

impl PendingConflicts {
    const fn new() -> Self {
        Self {
            first: None,
            extra: Vec::new(),
        }
    }

    fn push(&mut self, conflict: RepairConflict) {
        if self.first.is_none() {
            self.first = Some(conflict);
        } else {
            self.extra.push(conflict);
        }
    }

    #[inline]
    const fn is_empty(&self) -> bool {
        self.first.is_none()
    }

    fn drain_into<S: AdmitSink>(
        self,
        stage_idx: usize,
        rule: RuleId,
        sink: &mut S,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(c) = self.first {
            let _ = sink.on_repair_conflict(stage_idx, rule, c, acct)?;
        }
        for c in self.extra {
            let _ = sink.on_repair_conflict(stage_idx, rule, c, acct)?;
        }
        Ok(())
    }
}

/// Sparse, lazily allocated, metered table of per-stage [`StreamingSegCheck`] instances so
/// `PrelimStage` stays compact on the stack.
struct SegTable {
    entries: Vec<(usize, StreamingSegCheck)>,
    cap: usize,
}

impl SegTable {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
            cap: 0,
        }
    }

    #[inline]
    fn get_mut(&mut self, stage_idx: usize) -> Option<&mut StreamingSegCheck> {
        self.entries
            .iter_mut()
            .find(|(idx, _)| *idx == stage_idx)
            .map(|(_, seg)| seg)
    }

    fn ensure_active(
        &mut self,
        edition: Edition,
        stage_idx: usize,
        state: &StageState,
        in_start: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if !state.needs_seg {
            return Ok(());
        }
        let seg = if let Some(pos) = self.entries.iter().position(|(idx, _)| *idx == stage_idx) {
            &mut self.entries.get_mut(pos).ok_or(Exhaustion::Internal)?.1
        } else {
            acct.push_tracked(
                &mut self.entries,
                &mut self.cap,
                (stage_idx, StreamingSegCheck::new(edition)),
            )?;
            &mut self.entries.last_mut().ok_or(Exhaustion::Internal)?.1
        };
        if !seg.is_active() {
            let prev_span = (in_start > state.prefix_cluster_start)
                .then_some(state.prefix_cluster_start..in_start);
            seg.activate_from(
                state.prefix_b,
                state.prefix_cluster_start,
                in_start,
                prev_span,
            );
        }
        Ok(())
    }

    #[inline(always)]
    fn all_settled(&self) -> bool {
        for (_, seg) in &self.entries {
            if !seg.is_settled_for_boring() {
                return false;
            }
        }
        true
    }

    #[inline(always)]
    fn sync_boring_run(&mut self, synced: u16, len_u64: u64, last_char: char) {
        for (idx, seg) in &mut self.entries {
            if *idx < 16 && (synced & (1u16 << *idx)) == 0 {
                seg.sync_boring_run(len_u64, last_char);
            }
        }
    }

    fn release(&mut self, acct: &mut Accounting<'_>) {
        acct.release_tracked_vec(&mut self.entries, &mut self.cap);
    }
}

struct StageState {
    rule: RuleId,
    /// `prelim_bit(rule)`, the stage's bit in a trigger mask.
    bit: u16,
    ctx: RepairContext,
    in_offset: u64,
    out_offset: u64,
    edited_start: bool,
    any_edit: bool,
    needs_seg: bool,
    needs_seed: bool,
    prefix_b: grapheme::Boundaries,
    prefix_cluster_start: u64,
}

impl StageState {
    fn advance_prefix_str(&mut self, edition: Edition, in_start: u64, text: &str) {
        if !self.needs_seg || self.any_edit {
            return;
        }
        let mut at = in_start;
        for ch in text.chars() {
            let props = edition.unicode().scalar_props(ch);
            if self.prefix_b.starts_cluster_props(props) {
                self.prefix_cluster_start = at;
            }
            at = at.saturating_add(ch.len_utf8() as u64);
        }
    }

    fn advance_prefix_repeat(&mut self, edition: Edition, in_start: u64, scalar: char, count: u64) {
        if !self.needs_seg || self.any_edit || count == 0 {
            return;
        }
        let step = scalar.len_utf8() as u64;
        let props = edition.unicode().scalar_props(scalar);
        if count <= 3 || is_regional_indicator(scalar) {
            if is_regional_indicator(scalar) && count > 3 {
                // Step first copy to determine parity, then map the final 2 copies.
                if self.prefix_b.starts_cluster_props(props) {
                    self.prefix_cluster_start = in_start;
                }
                let rem = count - 1;
                let tail = if rem.is_multiple_of(2) { 2 } else { 1 };
                let tail_start = in_start.saturating_add((count - tail).saturating_mul(step));
                for i in 0..tail {
                    let at = tail_start.saturating_add(i.saturating_mul(step));
                    if self.prefix_b.starts_cluster_props(props) {
                        self.prefix_cluster_start = at;
                    }
                }
            } else {
                for i in 0..count {
                    let at = in_start.saturating_add(i.saturating_mul(step));
                    if self.prefix_b.starts_cluster_props(props) {
                        self.prefix_cluster_start = at;
                    }
                }
            }
            return;
        }
        // For non-RI identical scalars, UAX #29 converges within 2 copies.
        let mut started_first = false;
        let mut started_second = false;
        if self.prefix_b.starts_cluster_props(props) {
            self.prefix_cluster_start = in_start;
            started_first = true;
        }
        if self.prefix_b.starts_cluster_props(props) {
            self.prefix_cluster_start = in_start.saturating_add(step);
            started_second = true;
        }
        if started_second {
            self.prefix_cluster_start = in_start.saturating_add((count - 1).saturating_mul(step));
        } else if started_first {
            // Joined with each other, not with prior cluster.
            self.prefix_cluster_start = in_start;
        }
    }

    #[inline(always)]
    fn seed_if_needed(
        &mut self,
        repair: &mut PrelimRepair,
        paste_debris: Option<&mut PasteDebrisRepair>,
    ) {
        if !self.needs_seed {
            return;
        }
        self.needs_seed = false;
        match repair {
            PrelimRepair::PasteDebris => {
                if let Some(m) = paste_debris {
                    m.seed_from_ctx(&self.ctx);
                }
            }
            PrelimRepair::WordJoiners(m) => m.seed_from_ctx(&self.ctx),
            PrelimRepair::LineEndWhitespace(m) => {
                m.seed_boundaries(self.prefix_b, self.prefix_cluster_start);
            }
            PrelimRepair::OuterWhitespace(m) if self.ctx.seen_any => m.mark_seen_non_ws(),
            _ => {}
        }
    }
}

struct PrelimStage {
    repair: PrelimRepair,
    state: StageState,
}

impl PrelimStage {
    fn init_into(
        slot: &mut Option<Self>,
        edition: Edition,
        rule: RuleId,
        start_mode: Start,
    ) -> bool {
        let Some(repair) = PrelimRepair::new(edition, rule, start_mode) else {
            return false;
        };
        let needs_seg = rule != RuleId::CR;
        *slot = Some(Self {
            repair,
            state: StageState {
                rule,
                bit: prelim_bit(rule),
                ctx: RepairContext::new(),
                in_offset: 0,
                out_offset: 0,
                edited_start: false,
                any_edit: false,
                needs_seg,
                needs_seed: false,
                prefix_b: edition.unicode().grapheme_boundaries(),
                prefix_cluster_start: 0,
            },
        });
        true
    }

    fn set_start(&mut self, start_mode: Start, paste_debris: Option<&mut PasteDebrisRepair>) {
        if matches!(self.repair, PrelimRepair::PasteDebris)
            && let Some(m) = paste_debris
        {
            m.set_start_mode(start_mode);
        }
    }

    /// The repair machine's part of [`LeadState::sync_boring_run`], for a stage whose state the
    /// [`LeadState`] keeps.
    fn sync_repair_boring_run(&mut self, offset: u64) {
        if let PrelimRepair::OuterWhitespace(m) = &mut self.repair
            && offset > 0
        {
            m.mark_seen_non_ws();
        }
    }

    /// Whether this stage passes `trig`'s scalar through unchanged without running its repair.
    #[inline]
    fn bypasses(&self, trig: u16, paste_debris: Option<&PasteDebrisRepair>) -> bool {
        self.repair.is_idle(paste_debris) && (trig & self.state.bit) == 0
    }
}

/// The state every preliminary stage tracks while it has seen exactly the decoded input, edited
/// nothing and holds nothing: its repair context, offsets and grapheme prefix are then the same
/// for all such stages. The engine keeps one copy, advanced once per input scalar, for the stages
/// in `AdmitEngine::synced`, instead of advancing each stage's own copy. A stage takes its own
/// copy (`materialize`) before it runs its repair or falls behind the input, and shares again once
/// its own state equals this one.
#[derive(Clone, Copy)]
struct LeadState {
    ctx: RepairContext,
    offset: u64,
    prefix_b: grapheme::Boundaries,
    prefix_cluster_start: u64,
}

impl LeadState {
    fn new(edition: Edition) -> Self {
        Self {
            ctx: RepairContext::new(),
            offset: 0,
            prefix_b: edition.unicode().grapheme_boundaries(),
            prefix_cluster_start: 0,
        }
    }

    /// What a bypassed stage after the first does with `ch` (stage 0 differs only when it reads a
    /// leading U+FEFF as a signature, which the caller handles).
    #[inline]
    fn advance(&mut self, ch: char, facts: ScalarFacts, step: u64, is_mark: bool) {
        let s = self.offset;
        self.offset = s.saturating_add(step);
        if self.prefix_b.starts_cluster_props(facts.props) {
            self.prefix_cluster_start = s;
        }
        self.ctx.advance(ch, is_mark, Start::Later);
    }

    /// What [`PrelimStage::sync_boring_run`] does to the state of a stage that tracks a prefix.
    #[inline(always)]
    fn sync_boring_run(&mut self, offset: u64, tail: &BoringTailCtx) {
        self.offset = offset;
        self.ctx.sync_boring_run(offset > 0, tail);
        let last = tail.last_char;
        let _ = self.prefix_b.starts_cluster(last);
        self.prefix_cluster_start = offset.saturating_sub(last.len_utf8() as u64);
    }

    /// Whether `state` is exactly what this lead holds, so the stage can share it from here on.
    fn matches(&self, state: &StageState) -> bool {
        !state.any_edit
            && state.in_offset == self.offset
            && state.out_offset == self.offset
            && state.ctx == self.ctx
            && (!state.needs_seg
                || (state.prefix_b == self.prefix_b
                    && state.prefix_cluster_start == self.prefix_cluster_start))
    }

    /// Give `state` its own copy of the shared state. A stage that shared the lead over at least
    /// one scalar bypassed it, so it reseeds its repair machine when it next runs.
    fn materialize_into(&self, state: &mut StageState) {
        state.ctx = self.ctx;
        state.in_offset = self.offset;
        state.out_offset = self.offset;
        if state.needs_seg {
            state.prefix_b = self.prefix_b;
            state.prefix_cluster_start = self.prefix_cluster_start;
        }
        if self.offset > 0 {
            state.needs_seed = true;
        }
    }
}

/// The bits of the first `len` stages.
const fn stage_mask(len: usize) -> u16 {
    if len >= 16 {
        u16::MAX
    } else {
        (1u16 << len) - 1
    }
}

/// Give each stage from `from` on that shares `lead` its own copy of it.
fn materialize_from(
    stages: &mut [Option<PrelimStage>],
    from: usize,
    lead: &LeadState,
    synced: &mut u16,
) {
    let pending = *synced >> from;
    if pending == 0 {
        return;
    }
    for (rel, stage) in stages.iter_mut().enumerate().skip(from) {
        let bit = 1u16 << rel;
        if *synced & bit != 0
            && let Some(stage) = stage
        {
            lead.materialize_into(&mut stage.state);
            *synced &= !bit;
        }
    }
}

/// Tail of the pipeline after all preliminary stages: `candidate_dispatcher` -> `NonNfcRepair`
/// -> `output_dispatcher` -> `MeasureCounter` -> `sink`.
struct PipelineTail<'p, S: AdmitSink> {
    edition: Edition,
    policy: &'p Policy,
    stages_len: usize,
    start_mode: Start,
    enabled_prelim_mask: u16,
    repair_nfc: bool,
    cand_dispatcher: FusedDispatcher<'p>,
    cand_post_mask: u64,
    non_nfc: Option<NonNfcRepair>,
    /// The output guards after NFC, fed alongside unless `out_deferred` (in which case this stays
    /// `None` until `nfc_changed` triggers lazy construction at finish). Zero-sized `()` for
    /// sinks whose output is kept and checked at finish.
    out_dispatcher: S::OutGuard<'p>,
    /// With a sink that keeps the output, the output guards run once over it at the end, and
    /// only when they can count: not after a candidate refusal, and, while NFC changed nothing,
    /// only the repair postconditions (`out_post_mask`), since the output is then the candidate
    /// and the other guards are the candidate guards from the same start, which found nothing.
    out_deferred: bool,
    /// Saved output guard mask and repertoire flag for lazy `out_dispatcher` construction.
    out_mask: u64,
    out_has_rep: bool,
    /// The start the output guards read from, for the postconditions run alone.
    out_start: Start,
    out_post_mask: u64,
    cand_offset: u64,
    out_offset: u64,
    nfc_changed: bool,
    counter: MeasureCounter,
    /// With a sink that keeps the output, `counter` counts it once at the end instead of piece
    /// by piece.
    count_deferred: bool,
    sink: S,
    cand_pruned: bool,
    /// Whether the engine may skim boring runs using `policy.plan().skim`.
    can_skim_boring: bool,
    /// Last scalar seen by the candidate stream (used for `prev_char` when entering the skim).
    last_char: Option<char>,
}

impl<'p, S: AdmitSink> PipelineTail<'p, S> {
    fn emit_cand_event(
        cand_post_mask: u64,
        stages_len: usize,
        sink: &mut S,
        matcher: PolicyMatcher,
        event: Event,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Event::Complete { span, kind, .. } = event else {
            return Ok(());
        };
        let reason = match matcher {
            PolicyMatcher::Rule(id) if (cand_post_mask & matchers::rule_bit(id)) != 0 => {
                Reason::RepairConflict {
                    id,
                    cause: ConflictCause::StillMatches,
                }
            }
            PolicyMatcher::Rule(id) => Reason::Rule { id, kind },
            PolicyMatcher::Repertoire => Reason::OutsideRepertoire { kind },
        };
        let at = match matcher {
            PolicyMatcher::Rule(id) if (cand_post_mask & matchers::rule_bit(id)) != 0 => {
                CheckPoint::Output
            }
            _ => CheckPoint::Candidate,
        };
        sink.on_violation(
            at,
            stages_len,
            reason,
            span.start as u64..span.end as u64,
            acct,
        )
    }

    fn emit_out_event(
        out_post_mask: u64,
        sink: &mut S,
        matcher: PolicyMatcher,
        event: Event,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Event::Complete { span, kind, .. } = event else {
            return Ok(());
        };
        let reason = match matcher {
            PolicyMatcher::Rule(id) if (out_post_mask & matchers::rule_bit(id)) != 0 => {
                Reason::RepairConflict {
                    id,
                    cause: ConflictCause::StillMatches,
                }
            }
            PolicyMatcher::Rule(id) => Reason::Rule { id, kind },
            PolicyMatcher::Repertoire => Reason::OutsideRepertoire { kind },
        };
        sink.on_violation(
            CheckPoint::Output,
            OUTPUT_STAGE_ID,
            reason,
            span.start as u64..span.end as u64,
            acct,
        )
    }

    fn set_start(&mut self, start: Start) {
        self.cand_dispatcher.set_start(start);
        self.set_out_start(start);
    }

    /// The preliminary repairs `ch` triggers.
    #[inline]
    fn prelim_triggers(&self, ch: char, facts: ScalarFacts) -> u16 {
        match self.policy.plan().prelim_ascii_triggers.get(ch as usize) {
            Some(&mask) => mask,
            None => prelim_trigger_mask(self.edition, ch, facts, self.enabled_prelim_mask),
        }
    }

    /// Every such call comes before the output guards read a byte: it follows an edit at the
    /// start, before which nothing reached the output.
    fn set_out_start(&mut self, start: Start) {
        self.out_start = start;
        if let Some(out) = self.out_dispatcher.as_mut() {
            out.set_start(start);
        }
    }

    /// Run the deferred output guards once over the whole output, as feeding them alongside
    /// would have: their events locate the same through the finished passes, which hold every
    /// edit before a span's end, and one matcher's events keep their order.
    fn run_deferred_out_guards(&mut self, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        if !self.out_deferred || self.sink.has_candidate_refusal() {
            return Ok(());
        }
        let Some(len) = self.sink.output_so_far().map(str::len) else {
            // An output cap was exceeded: the admission fails before output guards count.
            return Ok(());
        };
        if u64::try_from(len).ok() != Some(self.out_offset) {
            return Err(Exhaustion::Internal);
        }
        let mut lazy_out;
        let mut post_only;
        let out_d = if self.nfc_changed {
            match self.out_dispatcher.as_mut() {
                Some(out_d) => out_d,
                None => {
                    let out_rep = self
                        .out_has_rep
                        .then(|| (self.policy.repertoire(), self.policy.plan().delegated));
                    lazy_out = FusedDispatcher::with_repertoire(
                        self.edition,
                        self.out_start,
                        self.out_mask,
                        out_rep,
                    );
                    &mut lazy_out
                }
            }
        } else if self.out_post_mask != 0 {
            post_only = FusedDispatcher::with_repertoire(
                self.edition,
                self.out_start,
                self.out_post_mask,
                None,
            );
            &mut post_only
        } else {
            return Ok(());
        };
        let out_post_mask = self.out_post_mask;
        // The output stays borrowed from the sink while a slice is scanned, so each slice's
        // events wait in a metered buffer and reach the sink after it.
        let mut events: Vec<(PolicyMatcher, Range<usize>, MatchKind)> = Vec::new();
        let mut events_cap = 0usize;
        let mut at = 0usize;
        let mut last_ch: Option<char> = None;
        let skim = &self.policy.plan().skim;
        // The skim waits until the scalars a skim gave back are scanned (`BoringRunResult::scanned`).
        let mut skim_from = 0usize;
        let edition = self.edition;
        let result = (|| -> Result<(), Exhaustion> {
            while at < len {
                let text = self.sink.output_so_far().ok_or(Exhaustion::Internal)?;
                let mut end = at.saturating_add(DEFERRED_OUT_SLICE).min(len);
                while !text.is_char_boundary(end) {
                    end += 1;
                }
                let mut pos = at;
                while pos < end {
                    let can_skim = pos >= skim_from && out_d.can_enter_boring_skim();
                    if can_skim && let Some(rem) = text.get(pos..end) {
                        let prior_word = out_d.boring_skim_word_state().flatten();
                        let res = skim.skim_boring_run(
                            edition,
                            rem.as_bytes(),
                            pos == 0,
                            pos,
                            last_ch,
                            prior_word,
                            false,
                        );
                        skim_from = pos + res.scanned;
                        if res.consumed > 0
                            && (pos == 0 || res.scalars >= 2)
                            && let Some(ref tail_ctx) = res.tail
                            && let Some(run_s) = rem.get(..res.consumed)
                        {
                            let first_ch = run_s.chars().next().unwrap_or(tail_ctx.last_char);
                            pos += res.consumed;
                            let _ = out_d.sync_after_boring_run(
                                pos,
                                tail_ctx,
                                first_ch,
                                res.scalars,
                                res.word,
                            );
                            last_ch = Some(tail_ctx.last_char);
                            continue;
                        }
                    }
                    let Some(ch) = text.get(pos..end).and_then(|s| s.chars().next()) else {
                        break;
                    };
                    let step = ch.len_utf8();
                    let _ = out_d.step_scalar_with_facts(
                        ch,
                        pos,
                        pos + step,
                        acct,
                        &mut |m, ev, a| {
                            if let Event::Complete { span, kind, .. } = ev {
                                a.push_tracked(&mut events, &mut events_cap, (m, span, kind))?;
                            }
                            Ok(())
                        },
                    )?;
                    last_ch = Some(ch);
                    pos += step;
                }
                for (m, span, kind) in events.drain(..) {
                    Self::emit_out_event(
                        out_post_mask,
                        &mut self.sink,
                        m,
                        Event::complete(span, kind),
                        acct,
                    )?;
                }
                at = end;
            }
            let sink = &mut self.sink;
            out_d.finish(acct, &mut |m, ev, a| {
                Self::emit_out_event(out_post_mask, sink, m, ev, a)
            })
        })();
        acct.release_tracked_vec(&mut events, &mut events_cap);
        result
    }

    fn push_output_keep(
        &mut self,
        text: &str,
        from_edit: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if S::USE_STREAM_FAST_PATH
            && !self.out_deferred
            && let Some(out_d) = self.out_dispatcher.as_mut()
        {
            let out_post_mask = self.out_post_mask;
            let sink = &mut self.sink;
            out_d.feed_str(text, acct, &mut |m, ev, a| {
                Self::emit_out_event(out_post_mask, sink, m, ev, a)
            })?;
        }
        if !self.count_deferred {
            self.counter.feed_str(text);
        }
        self.out_offset = self.out_offset.saturating_add(text.len() as u64);
        self.sink.on_output_keep(text, from_edit, acct)
    }

    fn push_output_keep_scalar_precomputed(
        &mut self,
        ch: char,
        facts: ScalarFacts,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        let at = usize::try_from(self.out_offset).unwrap_or(0);
        let end = at.wrapping_add(s.len());
        if S::USE_STREAM_FAST_PATH
            && !self.out_deferred
            && let Some(out_d) = self.out_dispatcher.as_mut()
        {
            let out_post_mask = self.out_post_mask;
            let sink = &mut self.sink;
            out_d.step_scalar_precomputed(ch, facts, at, end, acct, &mut |m, ev, a| {
                Self::emit_out_event(out_post_mask, sink, m, ev, a)
            })?;
        }
        if !self.count_deferred {
            self.counter.feed_scalar(ch);
        }
        self.out_offset = self.out_offset.saturating_add(s.len() as u64);
        self.sink.on_output_keep(s, false, acct)
    }

    fn push_output_keep_repeat(
        &mut self,
        scalar: char,
        count: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if count == 0 {
            return Ok(());
        }
        if !self.out_deferred
            && let Some(out_d) = self.out_dispatcher.as_mut()
        {
            let mut buf = [0u8; 4];
            let s = scalar.encode_utf8(&mut buf);
            let out_post_mask = self.out_post_mask;
            let sink = &mut self.sink;
            for _ in 0..count {
                out_d.feed_str(s, acct, &mut |m, ev, a| {
                    Self::emit_out_event(out_post_mask, sink, m, ev, a)
                })?;
            }
        }
        if !self.count_deferred {
            self.counter.feed_repeat(scalar, count);
        }
        self.out_offset = self
            .out_offset
            .saturating_add(count.saturating_mul(scalar.len_utf8() as u64));
        self.sink.on_output_keep_repeat(scalar, count, acct)
    }

    fn handle_nfc_chunk(
        &mut self,
        chunk: RepairChunk<'_>,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        match chunk {
            RepairChunk::Keep { text, .. } => self.push_output_keep(text, false, acct),
            RepairChunk::KeepRepeat { scalar, count, .. } => {
                self.push_output_keep_repeat(scalar, count, acct)
            }
            RepairChunk::Edit {
                in_start,
                in_end,
                replacement,
                prefix,
                suffix,
                ..
            } => {
                self.nfc_changed = true;
                let out_start = self.out_offset;
                if in_start == 0 {
                    self.set_out_start(Start::Later);
                }
                self.sink.on_pass_edit(
                    NFC_STAGE_ID,
                    RuleId::NON_NFC,
                    in_start,
                    in_end,
                    out_start,
                    replacement,
                    prefix,
                    suffix,
                    acct,
                )?;
                if S::USE_STREAM_FAST_PATH
                    && !self.out_deferred
                    && let Some(out_d) = self.out_dispatcher.as_mut()
                {
                    let out_post_mask = self.out_post_mask;
                    let sink = &mut self.sink;
                    out_d.feed_str(replacement, acct, &mut |m, ev, a| {
                        Self::emit_out_event(out_post_mask, sink, m, ev, a)
                    })?;
                }
                if !self.count_deferred {
                    self.counter.feed_str(replacement);
                }
                self.out_offset = self.out_offset.saturating_add(replacement.len() as u64);
                self.sink.on_output_replacement(replacement, acct)
            }
            RepairChunk::DeleteRepeat { .. } => Ok(()),
        }
    }

    fn push_cand_scalar_precomputed(
        &mut self,
        ch: char,
        facts: ScalarFacts,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        let at = usize::try_from(self.cand_offset).unwrap_or(0);
        let end = at.wrapping_add(s.len());
        let cand_post_mask = self.cand_post_mask;
        let stages_len = self.stages_len;
        let sink = &mut self.sink;
        self.cand_dispatcher.step_scalar_precomputed(
            ch,
            facts,
            at,
            end,
            acct,
            &mut |m, ev, a| Self::emit_cand_event(cand_post_mask, stages_len, sink, m, ev, a),
        )?;
        self.cand_offset = self.cand_offset.saturating_add(s.len() as u64);
        self.sink.on_candidate_keep(s);

        // If candidate refused, stop feeding NonNfcRepair and output immediately (bounds 2M
        // combining marks under prose / label in O(1)!).
        if self.sink.has_candidate_refusal()
            || self.cand_dispatcher.has_guaranteed_excessive_marks()
        {
            if !self.cand_pruned {
                self.cand_pruned = true;
                if let Some(nfc) = &mut self.non_nfc {
                    nfc.release(acct);
                }
            }
            return Ok(());
        }
        if let Some(mut nfc) = self.non_nfc.take() {
            let start = self.cand_offset.saturating_sub(s.len() as u64);
            let res = nfc.push_scalar(ch, facts, start, self.cand_offset, acct, &mut |c, a| {
                self.handle_nfc_chunk(c, a)
            });
            self.non_nfc = Some(nfc);
            res
        } else {
            self.push_output_keep_scalar_precomputed(ch, facts, acct)
        }
    }

    /// [`Self::push_cand_scalar_precomputed`] when nothing follows the candidate guards but the
    /// kept output, as with no repair at all and a sink that keeps the output: the guards see the
    /// scalar, and [`AdmitEngine::feed_str`] gives the sink the text once. After a candidate
    /// refusal it takes the rest of the output too, which nothing then reads.
    fn push_unrepaired_scalar(
        &mut self,
        ch: char,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let facts = ScalarFacts::of(self.edition, ch);
        let step = ch.len_utf8();
        let at = usize::try_from(self.cand_offset).unwrap_or(0);
        let cand_post_mask = self.cand_post_mask;
        let stages_len = self.stages_len;
        let sink = &mut self.sink;
        self.cand_dispatcher.step_scalar_precomputed(
            ch,
            facts,
            at,
            at.wrapping_add(step),
            acct,
            &mut |m, ev, a| Self::emit_cand_event(cand_post_mask, stages_len, sink, m, ev, a),
        )?;
        self.cand_offset = self.cand_offset.saturating_add(step as u64);
        if !self.count_deferred && !self.sink.has_candidate_refusal() {
            self.counter.feed_scalar(ch);
        }
        Ok(())
    }

    fn push_cand_str(&mut self, text: &str, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        for ch in text.chars() {
            let facts = ScalarFacts::of(self.edition, ch);
            self.push_cand_scalar_precomputed(ch, facts, acct)?;
        }
        Ok(())
    }

    fn push_cand_repeat(
        &mut self,
        scalar: char,
        count: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if count == 0 {
            return Ok(());
        }
        let mut buf = [0u8; 4];
        let s = scalar.encode_utf8(&mut buf);
        let step = s.len() as u64;
        // Fast path for non-trigger repeated scalars (e.g., spaces).
        let facts = ScalarFacts::of(self.edition, scalar);
        if !self.repair_nfc && count > 4 && !self.sink.has_candidate_refusal() {
            // Feed first 2 + last 2 into cand_dispatcher only if scalar can never emit per-copy
            // events; for simplicity feed exact copies when `count <= 8` or `cand_dispatcher`
            // is active, keeping repeats of harmless scalars O(1).
            let harmless = scalar == ' ' || scalar == '\t';
            if harmless {
                for _ in 0..2 {
                    self.push_cand_scalar_precomputed(scalar, facts, acct)?;
                }
                let mid = count - 4;
                self.cand_offset = self.cand_offset.saturating_add(mid.saturating_mul(step));
                self.sink.on_candidate_keep_repeat(scalar, mid);
                if !self.count_deferred {
                    self.counter.feed_repeat(scalar, mid);
                }
                self.out_offset = self.out_offset.saturating_add(mid.saturating_mul(step));
                self.sink.on_output_keep_repeat(scalar, mid, acct)?;
                for _ in 0..2 {
                    self.push_cand_scalar_precomputed(scalar, facts, acct)?;
                }
                return Ok(());
            }
        }
        for _ in 0..count {
            self.push_cand_scalar_precomputed(scalar, facts, acct)?;
        }
        Ok(())
    }

    fn finish_tail(&mut self, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        let cand_post_mask = self.cand_post_mask;
        let stages_len = self.stages_len;
        let sink = &mut self.sink;
        self.cand_dispatcher.finish(acct, &mut |m, ev, a| {
            Self::emit_cand_event(cand_post_mask, stages_len, sink, m, ev, a)
        })?;
        if let Some(mut nfc) = self.non_nfc.take() {
            if !self.cand_pruned && !self.sink.has_candidate_refusal() {
                nfc.finish(acct, &mut |c, a| self.handle_nfc_chunk(c, a))?;
                self.sink.on_pass_finished(
                    NFC_STAGE_ID,
                    self.cand_offset,
                    self.out_offset,
                    acct,
                )?;
            } else {
                nfc.release(acct);
            }
        }
        if self.out_deferred {
            self.run_deferred_out_guards(acct)?;
        } else if let Some(out_d) = self.out_dispatcher.as_mut() {
            let out_post_mask = self.out_post_mask;
            let sink = &mut self.sink;
            out_d.finish(acct, &mut |m, ev, a| {
                Self::emit_out_event(out_post_mask, sink, m, ev, a)
            })?;
        }
        if self.count_deferred
            && let Some(output) = self.sink.output_so_far()
        {
            // Counting is chunk-invariant, so one pass over the output counts what feeding each
            // piece would have. Without the output, a cap was exceeded and the counts never count.
            self.counter.feed_str(output);
        }
        // Check length limits at Output stage from MeasureCounter.
        let vals = [
            self.counter.bytes(),
            self.counter.scalars(),
            self.counter.utf16_units(),
            self.counter.graphemes(),
        ];
        for (i, &unit) in Unit::ALL.iter().enumerate() {
            let bounds = self.policy.limit(unit);
            let actual = vals.get(i).copied().unwrap_or(0);
            if let Some(max) = bounds.max
                && actual > max
            {
                self.sink.on_whole_field_violation(
                    CheckPoint::Output,
                    Reason::Limit {
                        unit,
                        direction: Direction::Max,
                        bound: max,
                        actual,
                    },
                )?;
            }
            if let Some(min) = bounds.min
                && actual < min
            {
                self.sink.on_whole_field_violation(
                    CheckPoint::Output,
                    Reason::Limit {
                        unit,
                        direction: Direction::Min,
                        bound: min,
                        actual,
                    },
                )?;
            }
        }
        Ok(())
    }
}

/// Advance an idle stage over one scalar it passes through unchanged.
#[inline]
fn bypass_stage<S: AdmitSink>(
    stage: &mut PrelimStage,
    segs: &mut SegTable,
    stage_idx: usize,
    stage_start: Start,
    ch: char,
    facts: ScalarFacts,
    tail: &mut PipelineTail<'_, S>,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let step = ch.len_utf8() as u64;
    let rule = stage.state.rule;
    let s = stage.state.in_offset;
    stage.state.in_offset = s.saturating_add(step);
    stage.state.out_offset = stage.state.out_offset.saturating_add(step);
    if let Some(seg) = segs.get_mut(stage_idx) {
        let mut buf = [0u8; 4];
        let mut on_conflict =
            |conf: RepairConflict, a: &mut Accounting<'_>| -> Result<bool, Exhaustion> {
                tail.sink.on_repair_conflict(stage_idx, rule, conf, a)
            };
        seg.push_keep(s, ch.encode_utf8(&mut buf), acct, &mut on_conflict)?;
    }
    // `line-end-whitespace` reseeds its mark check from the prefix even after it has edited.
    if stage.state.needs_seg
        && (!stage.state.any_edit || rule == RuleId::LINE_END_WHITESPACE)
        && stage.state.prefix_b.starts_cluster_props(facts.props)
    {
        stage.state.prefix_cluster_start = s;
    }
    stage.state.ctx.advance(ch, facts.is_mark(), stage_start);
    stage.state.needs_seed = true;
    Ok(())
}

/// Run the repair of `stages[rel]` on one scalar, forwarding what it emits through the stages
/// after it.
fn run_stage<S: AdmitSink>(
    edition: Edition,
    stages: &mut [Option<PrelimStage>],
    paste_debris: Option<&mut PasteDebrisRepair>,
    segs: &mut SegTable,
    rel: usize,
    stage_idx: usize,
    stage_start: Start,
    ch: char,
    facts: ScalarFacts,
    tail: &mut PipelineTail<'_, S>,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let Some((Some(stage), rest)) = stages.get_mut(rel..).and_then(<[_]>::split_first_mut) else {
        return tail.push_cand_scalar_precomputed(ch, facts, acct);
    };
    let rule = stage.state.rule;
    let state = &mut stage.state;
    let repair = &mut stage.repair;
    let s = state.in_offset;
    let e = s.saturating_add(ch.len_utf8() as u64);
    state.in_offset = e;
    // The paste-debris stage borrows the engine's repair, and the stages after it see none;
    // passing a borrowed `Option<&mut _>` avoids a ~240-byte stack `None` slot per call.
    let (mut repair_pd, mut later_pd) = if matches!(repair, PrelimRepair::PasteDebris) {
        (paste_debris, None)
    } else {
        (None, paste_debris)
    };
    state.seed_if_needed(repair, repair_pd.as_deref_mut());
    let prev_non_mark = state.ctx.prev_non_mark;
    let mut pending = PendingConflicts::new();
    let mut on_conflict =
        |conf: RepairConflict, _a: &mut Accounting<'_>| -> Result<bool, Exhaustion> {
            pending.push(conf);
            Ok(true)
        };
    let mut emit = |c: RepairChunk<'_>, a: &mut Accounting<'_>| -> Result<(), Exhaustion> {
        handle_stage_chunk(
            edition,
            state,
            rest,
            later_pd.as_deref_mut(),
            segs,
            stage_idx,
            c,
            tail,
            a,
        )
    };
    repair.push_scalar(
        repair_pd,
        ch,
        facts,
        s,
        e,
        prev_non_mark,
        acct,
        &mut emit,
        &mut on_conflict,
    )?;
    state.ctx.advance(ch, facts.is_mark(), stage_start);
    // Once `line-end-whitespace` has edited, its output no longer tracks the prefix of its
    // input, so the prefix it reseeds from on waking comes from its own mark check whenever it
    // goes idle.
    if state.any_edit
        && let PrelimRepair::LineEndWhitespace(m) = repair
        && m.is_idle()
    {
        (state.prefix_b, state.prefix_cluster_start) = m.boundaries();
    }
    if !pending.is_empty() {
        pending.drain_into(stage_idx, rule, &mut tail.sink, acct)?;
    }
    Ok(())
}

/// Forward a single scalar with precomputed `ScalarFacts` through `stages` using a flat
/// per-stage idle bypass, recursing into `handle_stage_chunk` only for an active or triggered
/// stage.
fn forward_scalar_from<S: AdmitSink>(
    edition: Edition,
    stages: &mut [Option<PrelimStage>],
    paste_debris: Option<&mut PasteDebrisRepair>,
    segs: &mut SegTable,
    base_idx: usize,
    ch: char,
    facts: ScalarFacts,
    tail: &mut PipelineTail<'_, S>,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    if stages.is_empty() {
        return tail.push_cand_scalar_precomputed(ch, facts, acct);
    }
    let trig = tail.prelim_triggers(ch, facts);
    for rel in 0..stages.len() {
        let stage_idx = base_idx + rel;
        let stage_start = if stage_idx == 0 {
            tail.start_mode
        } else {
            Start::Later
        };
        let Some(Some(stage)) = stages.get_mut(rel) else {
            continue;
        };
        if stage.bypasses(trig, paste_debris.as_deref()) {
            bypass_stage(stage, segs, stage_idx, stage_start, ch, facts, tail, acct)?;
            continue;
        }
        return run_stage(
            edition,
            stages,
            paste_debris,
            segs,
            rel,
            stage_idx,
            stage_start,
            ch,
            facts,
            tail,
            acct,
        );
    }
    tail.push_cand_scalar_precomputed(ch, facts, acct)
}

/// Forward one input scalar through every stage, as [`forward_scalar_from`] does from stage 0,
/// letting the stages in `synced` share `lead`: a bypassed stage there costs nothing, and the lead
/// advances once for all of them.
fn forward_input_scalar<S: AdmitSink>(
    edition: Edition,
    stages: &mut [Option<PrelimStage>],
    paste_debris: Option<&mut PasteDebrisRepair>,
    segs: &mut SegTable,
    lead: &mut LeadState,
    synced: &mut u16,
    ch: char,
    facts: ScalarFacts,
    tail: &mut PipelineTail<'_, S>,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    if stages.is_empty() {
        return tail.push_cand_scalar_precomputed(ch, facts, acct);
    }
    let trig = tail.prelim_triggers(ch, facts);
    let step = ch.len_utf8() as u64;
    let is_mark = facts.is_mark();
    if *synced & 1 != 0 && !lead.ctx.seen_any && tail.start_mode == Start::Input && ch == '\u{FEFF}'
    {
        // Stage 0 reads a leading U+FEFF as a signature in its context; the lead does not.
        materialize_from(stages, 0, lead, synced);
    }
    if trig == 0 && *synced == stage_mask(stages.len()) {
        lead.advance(ch, facts, step, is_mark);
        return tail.push_cand_scalar_precomputed(ch, facts, acct);
    }
    let mut prior_unedited = true;
    for rel in 0..stages.len() {
        let bit = 1u16 << rel;
        let stage_start = if rel == 0 {
            tail.start_mode
        } else {
            Start::Later
        };
        let Some(Some(stage)) = stages.get_mut(rel) else {
            continue;
        };
        if *synced & bit != 0 {
            if trig & stage.state.bit == 0 {
                continue;
            }
            materialize_from(stages, rel, lead, synced);
        } else if stage.bypasses(trig, paste_debris.as_deref()) {
            if prior_unedited && lead.matches(&stage.state) {
                stage.state.needs_seed = true;
                *synced |= bit;
            } else {
                prior_unedited &= !stage.state.any_edit;
                bypass_stage(stage, segs, rel, stage_start, ch, facts, tail, acct)?;
            }
            continue;
        } else {
            materialize_from(stages, rel + 1, lead, synced);
        }
        run_stage(
            edition,
            stages,
            paste_debris,
            segs,
            rel,
            rel,
            stage_start,
            ch,
            facts,
            tail,
            acct,
        )?;
        lead.advance(ch, facts, step, is_mark);
        return Ok(());
    }
    lead.advance(ch, facts, step, is_mark);
    tail.push_cand_scalar_precomputed(ch, facts, acct)
}

/// Forward a single `RepairChunk` emitted by `stages[0]` through `stages[1..]` and into `tail`.
/// Bounded recursion depth <= `PRELIMINARY_REPAIR_ORDER.len()` (11), zero allocations, single
/// monomorphized helper per sink type.
fn forward_from<S: AdmitSink>(
    edition: Edition,
    stages: &mut [Option<PrelimStage>],
    mut paste_debris: Option<&mut PasteDebrisRepair>,
    segs: &mut SegTable,
    stage_idx: usize,
    chunk: RepairChunk<'_>,
    tail: &mut PipelineTail<'_, S>,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    if stages.is_empty() {
        return match chunk {
            RepairChunk::Keep { text, .. } => tail.push_cand_str(text, acct),
            RepairChunk::KeepRepeat { scalar, count, .. } => {
                tail.push_cand_repeat(scalar, count, acct)
            }
            RepairChunk::Edit { replacement, .. } => tail.push_cand_str(replacement, acct),
            RepairChunk::DeleteRepeat { .. } => Ok(()),
        };
    }
    match chunk {
        RepairChunk::Keep { text, .. } => {
            for ch in text.chars() {
                let facts = ScalarFacts::of(edition, ch);
                forward_scalar_from(
                    edition,
                    stages,
                    paste_debris.as_deref_mut(),
                    segs,
                    stage_idx,
                    ch,
                    facts,
                    tail,
                    acct,
                )?;
            }
            Ok(())
        }
        RepairChunk::KeepRepeat { scalar, count, .. } => {
            let facts = ScalarFacts::of(edition, scalar);
            for _ in 0..count {
                forward_scalar_from(
                    edition,
                    stages,
                    paste_debris.as_deref_mut(),
                    segs,
                    stage_idx,
                    scalar,
                    facts,
                    tail,
                    acct,
                )?;
            }
            Ok(())
        }
        RepairChunk::Edit { replacement, .. } => {
            for ch in replacement.chars() {
                let facts = ScalarFacts::of(edition, ch);
                forward_scalar_from(
                    edition,
                    stages,
                    paste_debris.as_deref_mut(),
                    segs,
                    stage_idx,
                    ch,
                    facts,
                    tail,
                    acct,
                )?;
            }
            Ok(())
        }
        RepairChunk::DeleteRepeat { .. } => Ok(()),
    }
}

fn handle_stage_chunk<S: AdmitSink>(
    edition: Edition,
    stage: &mut StageState,
    rest: &mut [Option<PrelimStage>],
    mut paste_debris: Option<&mut PasteDebrisRepair>,
    segs: &mut SegTable,
    stage_idx: usize,
    chunk: RepairChunk<'_>,
    tail: &mut PipelineTail<'_, S>,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let rule = stage.rule;
    match chunk {
        RepairChunk::Keep { in_start, text, .. } => {
            if let Some(seg) = segs.get_mut(stage_idx) {
                let mut on_conflict =
                    |conf: RepairConflict, a: &mut Accounting<'_>| -> Result<bool, Exhaustion> {
                        tail.sink.on_repair_conflict(stage_idx, rule, conf, a)
                    };
                seg.push_keep(in_start, text, acct, &mut on_conflict)?;
            } else {
                stage.advance_prefix_str(edition, in_start, text);
            }
            stage.out_offset = stage.out_offset.saturating_add(text.len() as u64);
            forward_from(
                edition,
                rest,
                paste_debris,
                segs,
                stage_idx + 1,
                chunk,
                tail,
                acct,
            )
        }
        RepairChunk::KeepRepeat {
            in_start,
            scalar,
            count,
        } => {
            if let Some(seg) = segs.get_mut(stage_idx) {
                let mut on_conflict =
                    |conf: RepairConflict, a: &mut Accounting<'_>| -> Result<bool, Exhaustion> {
                        tail.sink.on_repair_conflict(stage_idx, rule, conf, a)
                    };
                seg.push_keep_repeat(in_start, scalar, count, acct, &mut on_conflict)?;
            } else {
                stage.advance_prefix_repeat(edition, in_start, scalar, count);
            }
            stage.out_offset = stage
                .out_offset
                .saturating_add(count.saturating_mul(scalar.len_utf8() as u64));
            forward_from(
                edition,
                rest,
                paste_debris,
                segs,
                stage_idx + 1,
                chunk,
                tail,
                acct,
            )
        }
        RepairChunk::Edit {
            in_start,
            in_end,
            before_char,
            replacement,
            prefix,
            suffix,
        } => {
            stage.any_edit = true;
            if in_start == 0 && !stage.edited_start {
                stage.edited_start = true;
                for d in rest.iter_mut().flatten() {
                    d.set_start(Start::Later, paste_debris.as_deref_mut());
                }
                tail.set_start(Start::Later);
            }
            segs.ensure_active(edition, stage_idx, stage, in_start, acct)?;
            if let Some(seg) = segs.get_mut(stage_idx) {
                let mut ch_buf = [0u8; 4];
                let before_s = before_char.map_or("", |c| c.encode_utf8(&mut ch_buf));
                let mut on_conflict =
                    |conf: RepairConflict, a: &mut Accounting<'_>| -> Result<bool, Exhaustion> {
                        tail.sink.on_repair_conflict(stage_idx, rule, conf, a)
                    };
                seg.push_edit(
                    in_start,
                    in_end,
                    before_s,
                    replacement,
                    acct,
                    &mut on_conflict,
                )?;
            }
            let out_start = stage.out_offset;
            tail.sink.on_pass_edit(
                stage_idx,
                rule,
                in_start,
                in_end,
                out_start,
                replacement,
                prefix,
                suffix,
                acct,
            )?;
            stage.out_offset = stage.out_offset.saturating_add(replacement.len() as u64);
            forward_from(
                edition,
                rest,
                paste_debris,
                segs,
                stage_idx + 1,
                chunk,
                tail,
                acct,
            )
        }
        RepairChunk::DeleteRepeat {
            in_start,
            scalar,
            count,
        } => {
            stage.any_edit = true;
            if in_start == 0 && !stage.edited_start {
                stage.edited_start = true;
                for d in rest.iter_mut().flatten() {
                    d.set_start(Start::Later, paste_debris.as_deref_mut());
                }
                tail.set_start(Start::Later);
            }
            segs.ensure_active(edition, stage_idx, stage, in_start, acct)?;
            if let Some(seg) = segs.get_mut(stage_idx) {
                let mut on_conflict =
                    |conf: RepairConflict, a: &mut Accounting<'_>| -> Result<bool, Exhaustion> {
                        tail.sink.on_repair_conflict(stage_idx, rule, conf, a)
                    };
                seg.push_delete_repeat(in_start, scalar, count, acct, &mut on_conflict)?;
            }
            let out_start = stage.out_offset;
            tail.sink
                .on_pass_delete_repeat(stage_idx, rule, in_start, scalar, count, out_start, acct)?;
            Ok(())
        }
    }
}

pub(crate) struct AdmitEngine<'p, S: AdmitSink> {
    edition: Edition,
    stages: [Option<PrelimStage>; MAX_PRELIM],
    stages_len: usize,
    paste_debris: Option<PasteDebrisRepair>,
    segs: SegTable,
    /// The state the stages in `synced` share.
    lead: LeadState,
    /// Bit `i` set: stage `i` reads its context, offsets and prefix from `lead`, not its own.
    synced: u16,
    tail: PipelineTail<'p, S>,
}

impl<'p, S: AdmitSink> AdmitEngine<'p, S> {
    #[inline(always)]
    fn new_empty(policy: &'p Policy, start_mode: Start, fast_path_enabled: bool, sink: S) -> Self {
        let plan = policy.plan();
        let edition = plan.edition;
        let repertoire = policy.repertoire();

        let mut cand_mask = 0u64;
        let mut cand_post_mask = 0u64;
        let mut cand_rep = None;
        for entry in plan.candidate_matchers() {
            match entry.matcher {
                PolicyMatcher::Rule(rule) => cand_mask |= matchers::rule_bit(rule),
                PolicyMatcher::Repertoire => {
                    debug_assert!(!repertoire.is_unrestricted());
                    cand_rep = Some((repertoire, plan.delegated));
                }
            }
        }
        if !plan.repair_nfc {
            for entry in plan.postcondition_matchers() {
                if let PolicyMatcher::Rule(rule) = entry.matcher {
                    let bit = matchers::rule_bit(rule);
                    cand_mask |= bit;
                    cand_post_mask |= bit;
                }
            }
        }

        let can_skim_boring = fast_path_enabled;

        let mut out_mask = 0u64;
        let mut out_post_mask = 0u64;
        let mut out_rep = None;
        let mut out_has_rep = false;
        let out_deferred = S::KEEPS_OUTPUT && plan.repair_nfc;
        let out_dispatcher = S::OutGuard::from_opt(if plan.repair_nfc {
            for entry in plan.output_matchers_after_nfc() {
                match entry.matcher {
                    PolicyMatcher::Rule(rule) => {
                        let bit = matchers::rule_bit(rule);
                        out_mask |= bit;
                        if entry.is_repair_postcondition {
                            out_post_mask |= bit;
                        }
                    }
                    PolicyMatcher::Repertoire => {
                        debug_assert!(!repertoire.is_unrestricted());
                        out_rep = Some((repertoire, plan.delegated));
                        out_has_rep = true;
                    }
                }
            }
            if out_deferred {
                None
            } else {
                Some(FusedDispatcher::with_repertoire(
                    edition, start_mode, out_mask, out_rep,
                ))
            }
        } else {
            None
        });

        let cand_dispatcher =
            FusedDispatcher::with_repertoire(edition, start_mode, cand_mask, cand_rep);
        let non_nfc = plan.repair_nfc.then(|| NonNfcRepair::new(edition));
        // Always count inline so skimmed runs never re-scan the entire output at finish.
        let count_deferred = false;

        Self {
            edition,
            stages: [const { None }; MAX_PRELIM],
            stages_len: 0,
            paste_debris: None,
            segs: SegTable::new(),
            lead: LeadState::new(edition),
            synced: 0,
            tail: PipelineTail {
                edition,
                policy,
                stages_len: 0,
                start_mode,
                enabled_prelim_mask: 0,
                repair_nfc: plan.repair_nfc,
                cand_dispatcher,
                cand_post_mask,
                non_nfc,
                out_dispatcher,
                out_deferred,
                out_mask,
                out_has_rep,
                out_start: start_mode,
                out_post_mask,
                cand_offset: 0,
                out_offset: 0,
                nfc_changed: false,
                counter: MeasureCounter::new(edition),
                count_deferred,
                sink,
                cand_pruned: false,
                can_skim_boring,
                last_char: None,
            },
        }
    }

    fn init_stages(&mut self) {
        let edition = self.edition;
        let start_mode = self.tail.start_mode;
        let mut enabled_prelim_mask = 0u16;
        for rule in self.tail.policy.plan().prelim_repairs() {
            enabled_prelim_mask |= prelim_bit(rule);
            if rule == RuleId::PASTE_DEBRIS {
                self.paste_debris = Some(PasteDebrisRepair::new(edition, start_mode));
            }
            if let Some(slot) = self.stages.get_mut(self.stages_len)
                && PrelimStage::init_into(slot, edition, rule, start_mode)
            {
                self.stages_len += 1;
            }
        }
        self.tail.enabled_prelim_mask = enabled_prelim_mask;
        self.tail.stages_len = self.stages_len;
        self.synced = stage_mask(self.stages_len);
    }

    pub(crate) fn new(
        policy: &'p Policy,
        start_mode: Start,
        fast_path_enabled: bool,
        sink: S,
    ) -> Self {
        let mut engine = Self::new_empty(policy, start_mode, fast_path_enabled, sink);
        engine.init_stages();
        engine
    }

    fn feed_scalar_cold(&mut self, ch: char, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        let facts = ScalarFacts::of(self.edition, ch);
        let stages = self.stages.get_mut(..self.stages_len).unwrap_or(&mut []);
        forward_input_scalar(
            self.edition,
            stages,
            self.paste_debris.as_mut(),
            &mut self.segs,
            &mut self.lead,
            &mut self.synced,
            ch,
            facts,
            &mut self.tail,
            acct,
        )?;
        self.tail.last_char = Some(ch);
        Ok(())
    }

    pub(crate) fn feed_str(
        &mut self,
        text: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.feed_str_with_prefix(text, None, acct)
    }

    fn feed_str_with_prefix(
        &mut self,
        text: &str,
        initial_prefix: Option<crate::compiled_skim::BoringRunResult>,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if text.is_empty() {
            return Ok(());
        }
        // With no repair and a sink that keeps the output, the sink takes the text once.
        let unrepaired = self.stages_len == 0 && self.tail.non_nfc.is_none() && S::KEEPS_OUTPUT;
        let mut rest = text;
        // The skim waits until the scalars a skim gave back are fed (`BoringRunResult::scanned`).
        let mut skim_from = 0usize;
        let mut bulk_from = 0usize;
        if let Some(res) = initial_prefix
            && self.tail.can_skim_boring
            && self.skim_entry_word().is_some()
            && let Some(run) = rest.get(..res.consumed)
            && self.skim_boring_run_apply(run, &res, !unrepaired, acct)?
        {
            rest = rest.get(res.consumed..).unwrap_or("");
            skim_from = res.consumed;
            bulk_from = res.consumed;
        }
        let skim = &self.tail.policy.plan().skim;
        let can_bulk = self.tail.can_skim_boring
            && skim.certs.ascii_label
            && skim.certs.reject_lf
            && !skim.certs.reject_space_lf
            && self.tail.cand_dispatcher.has_no_repertoire();
        while !rest.is_empty() {
            let pos = text.len() - rest.len();
            // Resolve skim entry once per position so the bulk path and skim share it.
            let mut skim_entry: Option<Option<Option<crate::compiled_skim::BoringWord>>> = None;
            if can_bulk
                && pos >= bulk_from
                && self.tail.cand_pruned
                && self.lead.offset > 0
                && !matches!(self.tail.last_char, Some(' ' | '\t'))
                && rest.as_bytes().first().is_some_and(|&b| {
                    b == b' ' || b == b'\n' || b == b'\t' || (0x21..=0x7E).contains(&b) || b == 0xC3
                })
                && self.tail.sink.has_candidate_refusal()
                && self.tail.sink.is_candidate_saturated_at(self.lead.offset)
            {
                let (consumed, scanned) =
                    self.try_bulk_saturated_label(rest, !unrepaired, &mut skim_entry);
                if consumed > 0 {
                    rest = rest.get(consumed..).unwrap_or("");
                    skim_from = pos + consumed;
                    bulk_from = pos + consumed;
                    continue;
                }
                bulk_from = pos + scanned;
            }
            if pos >= skim_from
                && self.tail.can_skim_boring
                && !skim.fast_reject_prefix(rest.as_bytes())
                && !skim.starts_line_end_run(rest.as_bytes())
                && let Some(prior_word) = skim_entry.unwrap_or_else(|| self.skim_entry_word())
            {
                let res = skim.skim_boring_run_prechecked(
                    self.edition,
                    rest.as_bytes(),
                    self.tail.cand_offset == 0,
                    usize::try_from(self.tail.cand_offset).unwrap_or(0),
                    self.tail.last_char,
                    prior_word,
                    false,
                );
                skim_from = pos + res.scanned;
                if res.consumed == 0 && prior_word.is_some_and(|w| w.failed) {
                    self.tail.cand_dispatcher.note_failed_word_skim();
                }
                let worth_skim =
                    res.consumed > 0 && (self.tail.cand_offset == 0 || res.scalars >= 2);
                if worth_skim
                    && let Some(run) = rest.get(..res.consumed)
                    && self.skim_boring_run_apply(run, &res, !unrepaired, acct)?
                {
                    rest = rest.get(res.consumed..).unwrap_or("");
                    continue;
                }
            }

            let mut chars = rest.chars();
            let Some(ch) = chars.next() else {
                break;
            };
            crate::scan_meter::examined!(ch.len_utf8());
            if unrepaired {
                self.tail.push_unrepaired_scalar(ch, acct)?;
                self.tail.last_char = Some(ch);
            } else {
                self.feed_scalar_cold(ch, acct)?;
            }
            rest = chars.as_str();
        }
        if unrepaired {
            self.tail.sink.on_candidate_keep(text);
            self.tail.out_offset = self.tail.out_offset.saturating_add(text.len() as u64);
            self.tail.sink.on_output_keep(text, false, acct)?;
        }
        Ok(())
    }

    /// Bulk saturated fast path for multi-line single-line-policy (`label`) inputs after
    /// `candidate_violations` is saturated. Consumes ASCII `0x20..=0x7E`, `'\n'`, `'\t'`, and
    /// certified 2-byte `0xC3` Latin-1, stopping at a whitespace byte (`'\n'`, `' '`, `'\t'`)
    /// preceded by safe state and followed by an ASCII graphic byte so `active_state_mask == 0`
    /// and `outer-whitespace` is exact. Returns `(consumed, scanned)`.
    /// `skim_entry` receives `skim_entry_word()` if this evaluates it, for the caller to reuse.
    fn try_bulk_saturated_label(
        &mut self,
        rest: &str,
        keep: bool,
        skim_entry: &mut Option<Option<Option<crate::compiled_skim::BoringWord>>>,
    ) -> (usize, usize) {
        let policy = self.tail.policy;
        let certs = &policy.plan().skim.certs;
        // Do not start mid-horizontal-whitespace run or on a byte the bulk loop rejects.
        if matches!(self.tail.last_char, Some(' ' | '\t')) {
            return (0, 1);
        }
        let Some(&b0) = rest.as_bytes().first() else {
            return (0, 1);
        };
        if !(b0 == b' '
            || b0 == b'\n'
            || b0 == b'\t'
            || (0x21..=0x7E).contains(&b0)
            || (b0 == 0xC3 && certs.latin1_c3))
        {
            return (0, 1);
        }
        if !certs.ascii_label
            || !certs.reject_lf
            || certs.reject_space_lf
            || !self.tail.cand_dispatcher.has_no_repertoire()
        {
            return (0, 1);
        }
        use crate::Action;
        if policy.action(RuleId::CONTROLS) != Action::Permit
            || policy.action(RuleId::LINE_END_WHITESPACE) != Action::Permit
        {
            return (0, 1);
        }
        let post_mask = self.tail.cand_post_mask;
        if policy.action(RuleId::LINE_BREAKS) != Action::Reject
            || (post_mask & matchers::rule_bit(RuleId::LINE_BREAKS)) != 0
        {
            return (0, 1);
        }
        let entry = self.skim_entry_word();
        *skim_entry = Some(entry);
        let Some(open_word) = entry else {
            return (0, 1);
        };
        if open_word.is_some_and(|bw| bw.failed || bw.sg != crate::compiled_skim::SG_LATIN) {
            return (0, 1);
        }
        let rej_rs = policy.action(RuleId::REPEATED_SPACES) == Action::Reject
            && (post_mask & matchers::rule_bit(RuleId::REPEATED_SPACES)) == 0;
        let rej_ctrl = policy.action(RuleId::CONTROLS_EXCEPT_LF) == Action::Reject
            && (post_mask & matchers::rule_bit(RuleId::CONTROLS_EXCEPT_LF)) == 0;
        // Repaired runs and tabs leave nothing for the candidate guards to count, and in ASCII a
        // tab or a run that becomes one space cannot change a grapheme boundary.
        let skip_repairs = !self.tail.sink.keeps_candidate_text();
        let repair_rs = skip_repairs && policy.action(RuleId::REPEATED_SPACES) == Action::Repair;
        let repair_tab =
            skip_repairs && policy.action(RuleId::CONTROLS_EXCEPT_LF) == Action::Repair;
        let latin1_ok = certs.latin1_c3;

        let bytes = rest.as_bytes();
        let mut i = 0usize;
        let mut add_lf = 0u64;
        let mut add_rs = 0u64;
        let mut add_ctrl = 0u64;
        let mut add_c3 = 0u64;

        let mut safe_end = 0usize;
        let mut safe_lf = 0u64;
        let mut safe_rs = 0u64;
        let mut safe_ctrl = 0u64;
        let mut safe_c3 = 0u64;

        let mut last_span_start = 0usize;
        let mut last_span_end = 0usize;
        let mut last_span_lf = 0u64;
        let mut last_span_rs = 0u64;
        let mut last_span_ctrl = 0u64;
        let mut last_span_c3 = 0u64;

        while let Some(&b) = bytes.get(i) {
            if b == b' ' || b == b'\t' {
                let mut k = 0usize;
                let mut tabs = 0u64;
                while let Some(&c) = bytes.get(i + k) {
                    match c {
                        b' ' => {}
                        b'\t' => tabs += 1,
                        _ => break,
                    }
                    k += 1;
                }
                if tabs > 0 && !repair_tab {
                    if rej_ctrl && tabs == k as u64 {
                        add_ctrl += tabs;
                    } else {
                        break;
                    }
                }
                if k >= 2 {
                    if rej_rs {
                        add_rs += 1;
                    } else if !repair_rs {
                        break;
                    }
                }
                i += k;
                if bytes.get(i).is_some_and(u8::is_ascii_graphic) {
                    safe_end = i;
                    safe_lf = add_lf;
                    safe_rs = add_rs;
                    safe_ctrl = add_ctrl;
                    safe_c3 = add_c3;
                }
                continue;
            }
            if b < 0x80 || (latin1_ok && b == 0xC3) {
                let sp = crate::simd::scan_ascii_span(
                    bytes.get(i..).unwrap_or(&[]),
                    true,
                    false,
                    latin1_ok,
                    true,
                    false,
                    false,
                );
                if sp.consumed == 0 {
                    break;
                }
                let mut take = sp.consumed;
                if sp.end_sp {
                    // Leave trailing `' '` for the `b == b' '` branch so multi-space runs are
                    // counted accurately (`' '` is 1 byte = 1 scalar and not LF).
                    take -= 1;
                }
                if take == 0 {
                    break;
                }
                last_span_start = i;
                add_lf += sp.lf_count;
                add_c3 += (sp.consumed as u64).saturating_sub(sp.scalars);
                i += take;
                last_span_end = i;
                last_span_lf = add_lf;
                last_span_rs = add_rs;
                last_span_ctrl = add_ctrl;
                last_span_c3 = add_c3;
                if bytes.get(i - 1) == Some(&b'\n')
                    && bytes.get(i).is_some_and(u8::is_ascii_graphic)
                {
                    safe_end = i;
                    safe_lf = add_lf;
                    safe_rs = add_rs;
                    safe_ctrl = add_ctrl;
                    safe_c3 = add_c3;
                }
                continue;
            }
            break;
        }

        crate::scan_meter::examined!((i + 1).min(bytes.len()));
        if last_span_end > safe_end && last_span_end > last_span_start {
            let mut dropped_lf = 0u64;
            let mut dropped_c3 = 0u64;
            let mut p = last_span_end;
            while p > last_span_start && p > safe_end {
                crate::scan_meter::examined!(1);
                if matches!(bytes.get(p - 1), Some(b'\n' | b' '))
                    && bytes.get(p).is_some_and(u8::is_ascii_graphic)
                {
                    safe_end = p;
                    safe_lf = last_span_lf.saturating_sub(dropped_lf);
                    safe_c3 = last_span_c3.saturating_sub(dropped_c3);
                    safe_rs = last_span_rs;
                    safe_ctrl = last_span_ctrl;
                    break;
                }
                p -= 1;
                match bytes.get(p).copied() {
                    Some(b'\n') => dropped_lf += 1,
                    Some(0xC3) => dropped_c3 += 1,
                    _ => {}
                }
            }
        }

        if safe_end == 0 {
            return (0, i.max(1));
        }
        let Some(slice) = rest.get(..safe_end) else {
            return (0, 1);
        };
        let Some(last_ch) = slice.chars().next_back() else {
            return (0, 1);
        };
        let mut last3 = [None, None, None];
        for (l3_len, ch) in slice.chars().rev().take(3).enumerate() {
            if let Some(slot) = last3.get_mut(2 - l3_len) {
                *slot = Some(ch);
            }
        }
        let tail_ctx = crate::compiled_skim::BoringTailCtx {
            last3,
            prev_before_non_mark: last3[1],
            last_char: last_ch,
        };
        let first_ch = slice.chars().next().unwrap_or(last_ch);
        let len_u64 = safe_end as u64;
        let scalars = len_u64.saturating_sub(safe_c3);

        if keep {
            self.tail.sink.on_candidate_keep(slice);
        }
        self.tail
            .sink
            .record_bulk_candidate_rule(RuleId::LINE_BREAKS, safe_lf);
        self.tail
            .sink
            .record_bulk_candidate_rule(RuleId::REPEATED_SPACES, safe_rs);
        self.tail
            .sink
            .record_bulk_candidate_rule(RuleId::CONTROLS_EXCEPT_LF, safe_ctrl);

        let new_lead_offset = self.lead.offset.saturating_add(len_u64);
        self.lead.sync_boring_run(new_lead_offset, &tail_ctx);
        for (rel, st) in self.stages.iter_mut().take(self.stages_len).enumerate() {
            let Some(st) = st else { continue };
            if self.synced & (1u16 << rel) != 0 {
                st.sync_repair_boring_run(new_lead_offset);
            } else {
                st.state.in_offset = st.state.in_offset.saturating_add(len_u64);
                st.state.out_offset = st.state.out_offset.saturating_add(len_u64);
                st.state.ctx.sync_boring_run(true, &tail_ctx);
                st.state.needs_seed = true;
                st.sync_repair_boring_run(st.state.in_offset);
                if st.state.needs_seg {
                    let _ = st.state.prefix_b.starts_cluster(last_ch);
                    st.state.prefix_cluster_start =
                        st.state.in_offset.saturating_sub(last_ch.len_utf8() as u64);
                }
            }
        }
        self.segs.sync_boring_run(self.synced, len_u64, last_ch);
        self.tail.cand_offset = self.tail.cand_offset.saturating_add(len_u64);
        let cand_after = usize::try_from(self.tail.cand_offset).unwrap_or(0);
        let _ = self
            .tail
            .cand_dispatcher
            .sync_after_boring_run(cand_after, &tail_ctx, first_ch, scalars, None);
        self.tail.last_char = Some(last_ch);
        (safe_end, safe_end)
    }

    /// Whether every stage and the candidate guards would pass a boring run through unchanged and
    /// come out of it in a state [`sync_state_boring_run`] can set: each repair holds nothing,
    /// each grapheme check is settled, `non-nfc`'s repair holds at most a starter, and the only
    /// guard with state is optionally `mixed-script-words` in a non-forked single-script or
    /// Han/Kana word (or `blank` at offset 0).
    #[inline(always)]
    fn skim_entry_word(&self) -> Option<Option<crate::compiled_skim::BoringWord>> {
        let entry = self.tail.cand_dispatcher.skim_entry_word()?;
        if !self.tail.cand_pruned
            && self
                .tail
                .non_nfc
                .as_ref()
                .is_some_and(|n| !n.is_ready_for_boring())
        {
            return None;
        }
        if !self.segs.all_settled() {
            return None;
        }
        let mut unsynced = stage_mask(self.stages_len) & !self.synced;
        while unsynced != 0 {
            let rel = unsynced.trailing_zeros() as usize;
            unsynced &= unsynced - 1;
            if self
                .stages
                .get(rel)
                .and_then(Option::as_ref)
                .is_some_and(|s| !s.repair.is_idle(self.paste_debris.as_ref()))
            {
                return None;
            }
        }
        Some(entry)
    }

    /// Apply a skimmed boring prefix `run` to every stage, dispatcher, counter, and (if `keep`)
    /// sink. Returns `false`, having applied nothing, if live output guards cannot skim it.
    #[inline(always)]
    fn skim_boring_run_apply(
        &mut self,
        run: &str,
        res: &crate::compiled_skim::BoringRunResult,
        keep: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<bool, Exhaustion> {
        let Some(ref tail_ctx) = res.tail else {
            return Ok(false);
        };
        let emit_output = !self.tail.cand_pruned && !self.tail.sink.has_candidate_refusal();
        let live_out = S::USE_STREAM_FAST_PATH && emit_output && !self.tail.out_deferred;
        if emit_output && let Some(mut nfc) = self.tail.non_nfc.take() {
            let r =
                nfc.flush_starter_for_boring(acct, &mut |c, a| self.tail.handle_nfc_chunk(c, a));
            self.tail.non_nfc = Some(nfc);
            r?;
        }
        if live_out
            && let Some(out_d) = self.tail.out_dispatcher.as_ref()
            && !out_d.can_enter_boring_skim()
        {
            return Ok(false);
        }

        let len_u64 = res.consumed as u64;
        let new_lead_offset = self.lead.offset.saturating_add(len_u64);
        self.lead.sync_boring_run(new_lead_offset, tail_ctx);
        for (rel, st) in self.stages.iter_mut().take(self.stages_len).enumerate() {
            let Some(st) = st else { continue };
            if self.synced & (1u16 << rel) != 0 {
                st.sync_repair_boring_run(new_lead_offset);
            } else {
                st.state.in_offset = st.state.in_offset.saturating_add(len_u64);
                st.state.out_offset = st.state.out_offset.saturating_add(len_u64);
                st.state.ctx.sync_boring_run(true, tail_ctx);
                st.state.needs_seed = true;
                st.sync_repair_boring_run(st.state.in_offset);
                if st.state.needs_seg {
                    let last = tail_ctx.last_char;
                    let _ = st.state.prefix_b.starts_cluster(last);
                    st.state.prefix_cluster_start =
                        st.state.in_offset.saturating_sub(last.len_utf8() as u64);
                }
            }
        }
        self.segs
            .sync_boring_run(self.synced, len_u64, tail_ctx.last_char);

        let first_char = if let Some(&b0) = run.as_bytes().first()
            && b0 < 0x80
        {
            char::from(b0)
        } else {
            run.chars().next().unwrap_or(tail_ctx.last_char)
        };
        self.tail.cand_offset = self.tail.cand_offset.saturating_add(len_u64);
        let cand_after = usize::try_from(self.tail.cand_offset).unwrap_or(0);
        let _ = self.tail.cand_dispatcher.sync_after_boring_run(
            cand_after,
            tail_ctx,
            first_char,
            res.scalars,
            res.word,
        );
        if live_out && let Some(out_d) = self.tail.out_dispatcher.as_mut() {
            let out_after =
                usize::try_from(self.tail.out_offset.saturating_add(len_u64)).unwrap_or(0);
            let out_word = if self.tail.out_offset == self.tail.cand_offset.saturating_sub(len_u64)
            {
                res.word
            } else {
                let base = usize::try_from(self.tail.out_offset).unwrap_or(0);
                let delta = base.wrapping_sub(cand_after.wrapping_sub(res.consumed));
                res.word.map(|mut w| {
                    w.start = w.start.wrapping_add(delta);
                    w.last_end = w.last_end.wrapping_add(delta);
                    w
                })
            };
            let _ =
                out_d.sync_after_boring_run(out_after, tail_ctx, first_char, res.scalars, out_word);
        }
        self.tail.last_char = Some(tail_ctx.last_char);

        if keep {
            self.tail.sink.on_candidate_keep(run);
            if emit_output {
                if !self.tail.count_deferred {
                    self.tail.counter.sync_boring_run(
                        len_u64,
                        res.scalars,
                        res.graphemes,
                        res.lf_count,
                        first_char,
                        tail_ctx.last_char,
                    );
                }
                self.tail.out_offset = self.tail.out_offset.saturating_add(len_u64);
                self.tail.sink.on_output_keep(run, false, acct)?;
            }
        } else if emit_output && !self.tail.count_deferred {
            // `unrepaired` whole-text path still counts inline so finish never re-scans.
            self.tail.counter.sync_boring_run(
                len_u64,
                res.scalars,
                res.graphemes,
                res.lf_count,
                first_char,
                tail_ctx.last_char,
            );
        }
        Ok(true)
    }

    fn finish_in_place(&mut self, acct: &mut Accounting<'_>) -> Result<MeasureCounts, Exhaustion> {
        // Finish preliminary stages in order, draining each into downstream stages.
        let edition = self.edition;
        let n = self.stages_len;
        if let Some(stages) = self.stages.get_mut(..n) {
            materialize_from(stages, 0, &self.lead, &mut self.synced);
        }
        for idx in 0..n {
            if let Some(slice) = self.stages.get_mut(idx..n)
                && let Some((Some(stage), rest)) = slice.split_first_mut()
            {
                let tail = &mut self.tail;
                let stage_rule = stage.state.rule;
                let stage_state = &mut stage.state;
                let stage_repair = &mut stage.repair;
                let mut pending = PendingConflicts::new();
                let segs = &mut self.segs;
                let mut on_conflict =
                    |conf: RepairConflict, _a: &mut Accounting<'_>| -> Result<bool, Exhaustion> {
                        pending.push(conf);
                        Ok(true)
                    };
                let (finish_pd, mut later_pd) = if matches!(stage_repair, PrelimRepair::PasteDebris)
                {
                    (self.paste_debris.as_mut(), None)
                } else {
                    (None, self.paste_debris.as_mut())
                };
                let mut emit_stage =
                    |c: RepairChunk<'_>, a: &mut Accounting<'_>| -> Result<(), Exhaustion> {
                        handle_stage_chunk(
                            edition,
                            stage_state,
                            rest,
                            later_pd.as_deref_mut(),
                            segs,
                            idx,
                            c,
                            tail,
                            a,
                        )
                    };
                stage_repair.finish(finish_pd, acct, &mut emit_stage, &mut on_conflict)?;
                if !pending.is_empty() {
                    pending.drain_into(idx, stage_rule, &mut tail.sink, acct)?;
                }
                if let Some(seg) = segs.get_mut(idx) {
                    let mut on_seg_conflict = |conf: RepairConflict,
                                               a: &mut Accounting<'_>|
                     -> Result<bool, Exhaustion> {
                        tail.sink.on_repair_conflict(idx, stage_rule, conf, a)
                    };
                    seg.finish(acct, &mut on_seg_conflict)?;
                }
                stage_repair.release(self.paste_debris.as_mut(), acct);
                tail.sink.on_pass_finished(
                    idx,
                    stage_state.in_offset,
                    stage_state.out_offset,
                    acct,
                )?;
            }
        }
        self.segs.release(acct);
        self.tail.finish_tail(acct)?;
        Ok(self.tail.counter.finish(self.edition, None))
    }

    pub(crate) fn finish(
        mut self,
        acct: &mut Accounting<'_>,
    ) -> Result<(S, MeasureCounts), Exhaustion> {
        let counts = self.finish_in_place(acct)?;
        Ok((self.tail.sink, counts))
    }
}

/// Whole-text admission entry point: certifies clean inputs in a tiny stack frame and
/// dispatches everything else into [`run_whole_slow`].
pub(crate) fn run_whole<'a>(
    policy: &Policy,
    input_info: IngressInfo,
    decoded: Cow<'a, str>,
    ingress_map: IngressMap,
    start: Start,
    options: &Options,
    fast_path: bool,
    witnesses: usize,
    acct: &mut Accounting<'_>,
) -> Result<(Admission<'a>, Vec<Violation>), Exhaustion> {
    let plan = policy.plan();
    let initial_prefix = if fast_path {
        match plan
            .skim
            .skim_whole_clean(plan, &decoded, options.output_bytes())?
        {
            crate::compiled_skim::WholeCleanResult::Clean(cert) => {
                return Ok((
                    Admission::Pass(Accepted::new(
                        decoded,
                        Counts {
                            bytes: cert.bytes,
                            scalars: cert.scalars,
                            utf16_units: cert.utf16_units,
                            graphemes: cert.graphemes,
                            unicode_version: plan.edition.unicode_version(),
                        },
                        RepairLedger::default(),
                        input_info,
                    )),
                    Vec::new(),
                ));
            }
            crate::compiled_skim::WholeCleanResult::Prefix(res) => Some(res),
            crate::compiled_skim::WholeCleanResult::None => None,
        }
    } else {
        None
    };

    run_whole_slow(
        policy,
        input_info,
        decoded,
        ingress_map,
        start,
        options,
        fast_path,
        initial_prefix,
        witnesses,
        acct,
    )
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn run_whole_slow<'a>(
    policy: &Policy,
    input_info: IngressInfo,
    decoded: Cow<'a, str>,
    ingress_map: IngressMap,
    start: Start,
    options: &Options,
    fast_path: bool,
    initial_prefix: Option<crate::compiled_skim::BoringRunResult>,
    witnesses: usize,
    acct: &mut Accounting<'_>,
) -> Result<(Admission<'a>, Vec<Violation>), Exhaustion> {
    let plan = policy.plan();
    let prelim_len = plan.prelim_repairs().count();
    let outcome = {
        // `skim_whole_clean` already checked the whole-text fast path above; the engine skims
        // boring runs unless the fast paths are off.
        let mut engine = AdmitEngine::new_empty(
            policy,
            start,
            fast_path,
            WholeSink::new(
                &decoded,
                ingress_map,
                options,
                witnesses,
                prelim_len,
                plan.repair_nfc,
            ),
        );
        engine.init_stages();
        let run_res = engine
            .feed_str_with_prefix(&decoded, initial_prefix, acct)
            .and_then(|()| engine.finish_in_place(acct));
        let measured = match run_res {
            Ok(m) => m,
            Err(ex) => {
                engine.segs.release(acct);
                engine.tail.sink.release_on_err(acct);
                return Err(ex);
            }
        };
        let counts = match measured.to_counts() {
            Some(c) => c,
            None => {
                engine.segs.release(acct);
                engine.tail.sink.release_on_err(acct);
                return Err(Exhaustion::Internal);
            }
        };
        engine.tail.sink.finish(input_info, counts, acct)?
    };
    match outcome {
        WholeOutcome::Pass {
            materialized,
            counts,
            repairs,
            ingress,
        } => {
            let text = match materialized {
                Some(owned) => Cow::Owned(owned),
                None => decoded,
            };
            Ok((
                Admission::Pass(Accepted::new(text, counts, repairs, ingress)),
                Vec::new(),
            ))
        }
        WholeOutcome::Refuse(refused, all) => Ok((Admission::Refuse(refused), all)),
    }
}

// ---------------------------------------------------------------------------------------------
// Public AdmitStream
// ---------------------------------------------------------------------------------------------

type StreamOutputCallback<'w> = dyn FnMut(&str) -> Result<(), OperationError> + 'w;

/// Cold, outlined initializer so `AdmitStream::feed` and `finish` closures never reserve a
/// multi-kilobyte `AdmitEngine` slot on their hot-path stack frames.
#[cold]
#[inline(never)]
fn init_stream_engine<'p, 'w, 'e>(
    policy: &'p Policy,
    options: StreamOptions,
    encoding: StreamEncoding,
    sig_len: u64,
    engine_opt: &'e mut Option<AdmitEngine<'p, StreamSink<'w>>>,
    cb_opt: &mut Option<&'w mut StreamOutputCallback<'w>>,
) -> Result<&'e mut AdmitEngine<'p, StreamSink<'w>>, Exhaustion> {
    let Some(cb) = cb_opt.take() else {
        return Err(Exhaustion::Internal);
    };
    let mut prelim_rules = [RuleId::CR; MAX_PRELIM];
    let mut prelim_len = 0usize;
    for rule in policy.plan().prelim_repairs() {
        if let Some(slot) = prelim_rules.get_mut(prelim_len) {
            *slot = rule;
            prelim_len += 1;
        }
    }
    let start = if sig_len > 0 {
        Start::Later
    } else {
        Start::Input
    };
    let mut sink = StreamSink::new(
        options,
        encoding.source_encoding(),
        prelim_rules.get(..prelim_len).unwrap_or(&[]),
        policy.plan().repair_nfc,
        cb,
    );
    sink.sig_bytes = sig_len;
    let created = AdmitEngine::new(policy, start, true, sink);
    Ok(engine_opt.insert(created))
}

/// Streaming single-pass admission on the shared [`AdmitEngine`] and [`StreamDecoder`].
pub struct AdmitStream<'p, 'w> {
    policy: &'p Policy,
    options: StreamOptions,
    encoding: StreamEncoding,
    decoder: StreamDecoder,
    input_bytes: u64,
    storage: StorageAccount,
    engine: Option<AdmitEngine<'p, StreamSink<'w>>>,
    callback_slot: Option<&'w mut StreamOutputCallback<'w>>,
    latched_enc_err: Option<(crate::EncodingFailure, Option<Span>)>,
    latched_op_err: Option<OperationError>,
}

impl<'p, 'w> AdmitStream<'p, 'w> {
    /// Construct a streaming admission engine for `policy` and `encoding`, handing the accepted
    /// output to `output` as UTF-8 text in order.
    pub fn new(
        policy: &'p Policy,
        encoding: StreamEncoding,
        options: StreamOptions,
        output: &'w mut dyn FnMut(&str) -> Result<(), OperationError>,
    ) -> Self {
        let bom = policy.plan().ingress.bom;
        Self {
            policy,
            options,
            encoding,
            decoder: StreamDecoder::new(encoding, bom),
            input_bytes: 0,
            storage: StorageAccount::new(options.storage_bytes),
            engine: None,
            callback_slot: Some(output),
            latched_enc_err: None,
            latched_op_err: None,
        }
    }

    fn ensure_engine(
        &mut self,
        sig_len: u64,
    ) -> Result<&mut AdmitEngine<'p, StreamSink<'w>>, OperationError> {
        if self.engine.is_none() {
            let Some(cb) = self.callback_slot.take() else {
                return Err(OperationError::Internal);
            };
            let start = if sig_len > 0 {
                Start::Later
            } else {
                Start::Input
            };
            let mut prelim_rules = [RuleId::CR; MAX_PRELIM];
            let mut prelim_len = 0usize;
            for rule in self.policy.plan().prelim_repairs() {
                if let Some(slot) = prelim_rules.get_mut(prelim_len) {
                    *slot = rule;
                    prelim_len += 1;
                }
            }
            let mut sink = StreamSink::new(
                self.options,
                self.encoding.source_encoding(),
                prelim_rules.get(..prelim_len).unwrap_or(&[]),
                self.policy.plan().repair_nfc,
                cb,
            );
            sink.sig_bytes = sig_len;
            let engine = AdmitEngine::new(self.policy, start, true, sink);
            self.engine = Some(engine);
        }
        self.engine.as_mut().ok_or(OperationError::Internal)
    }

    fn map_error(&self, ex: Exhaustion) -> OperationError {
        match ex {
            Exhaustion::InputBytes => OperationError::InputTooLarge {
                limit: self.options.input_bytes,
                size: Some(self.input_bytes),
            },
            Exhaustion::OutputBytes => OperationError::Capacity {
                resource: Resource::Output,
                limit: self.options.output_bytes,
            },
            Exhaustion::WorkingStorage => OperationError::Capacity {
                resource: Resource::Storage,
                limit: self.options.storage_bytes,
            },
            Exhaustion::AllocationFailed => OperationError::AllocationFailed,
            Exhaustion::Internal => OperationError::Internal,
        }
    }

    /// Feed raw input bytes in the configured encoding.
    ///
    /// # Errors
    ///
    /// Returns [`OperationError`] when input/output/storage caps are exceeded or an allocation or
    /// output callback fails. Strict encoding failures are latched and reported by [`Self::finish`]
    /// as [`StreamAdmission::Refuse`] at [`CheckPoint::Ingress`].
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), OperationError> {
        if self.latched_enc_err.is_some() {
            return Ok(());
        }
        if let Some(err) = self.latched_op_err {
            return Err(err);
        }
        let next = self.input_bytes.saturating_add(bytes.len() as u64);
        if next > self.options.input_bytes {
            let err = OperationError::InputTooLarge {
                limit: self.options.input_bytes,
                size: None,
            };
            self.latched_op_err = Some(err);
            return Err(err);
        }
        self.input_bytes = next;

        let mut sink_err: Option<Exhaustion> = None;
        let Self {
            policy,
            options,
            encoding,
            decoder,
            storage,
            engine: engine_opt,
            callback_slot: cb_opt,
            ..
        } = self;
        let policy = *policy;
        let options = *options;
        let encoding = *encoding;

        let mut tail_bytes = bytes;
        let mut fast_enc_err = None;
        if let Some(body) = decoder.resolve_bom_slice_utf8(bytes) {
            if body.len() >= 16 {
                let (validated, sp) =
                    crate::simd::scan_ascii_span_str(body, true, true, true, false, false, false);
                if sp.consumed > 0 {
                    let sig_len = decoder.consumed_signature().map_or(0, |r| r.end);
                    let fast_res = (|| -> Result<(), Exhaustion> {
                        let engine = match engine_opt.as_mut() {
                            Some(e) => e,
                            None => init_stream_engine(
                                policy, options, encoding, sig_len, engine_opt, cb_opt,
                            )?,
                        };
                        if let Some(window) = &mut engine.tail.sink.ingress {
                            window.record(validated)?;
                        }
                        let mut acct = Accounting::new(Some(storage));
                        engine.feed_str(validated, &mut acct)
                    })();
                    match fast_res {
                        Ok(()) => {
                            decoder.advance_valid_utf8(sp.consumed);
                            tail_bytes = body.get(sp.consumed..).unwrap_or(&[]);
                        }
                        Err(ex) => {
                            if let Some(failure) = decoder.check_utf8_error(body) {
                                fast_enc_err = Some(failure);
                            } else {
                                sink_err = Some(ex);
                            }
                            tail_bytes = &[];
                        }
                    }
                } else {
                    tail_bytes = body;
                }
            } else {
                tail_bytes = body;
            }
        }

        let dec_res = if let Some(failure) = fast_enc_err {
            Err(DecodeError::Encoding(failure))
        } else if sink_err.is_none() && !tail_bytes.is_empty() {
            decoder.try_feed_with_sig(tail_bytes, |chunk, sig_len| {
                let engine = match engine_opt.as_mut() {
                    Some(e) => e,
                    None => {
                        init_stream_engine(policy, options, encoding, sig_len, engine_opt, cb_opt)?
                    }
                };
                if let Some(window) = &mut engine.tail.sink.ingress {
                    window.record(chunk)?;
                }
                let mut acct = Accounting::new(Some(storage));
                engine.feed_str(chunk, &mut acct)
            })
        } else {
            Ok(())
        };

        if let Err(err) = dec_res {
            match err {
                DecodeError::Encoding(enc) => {
                    if let Some(fail) = enc.to_encoding_failure() {
                        let sig = self
                            .decoder
                            .consumed_signature()
                            .and_then(|r| Span::new(ORIGINAL_SOURCE, r.start, r.end))
                            .filter(|s| fail.span().start() >= s.end());
                        self.latched_enc_err = Some((fail, sig));
                    } else {
                        let op = OperationError::InputTooLarge {
                            limit: self.options.input_bytes,
                            size: Some(self.input_bytes),
                        };
                        self.latched_op_err = Some(op);
                        return Err(op);
                    }
                }
                DecodeError::Sink(ex) => {
                    sink_err = Some(ex);
                }
            }
        }
        if let Some(ex) = sink_err {
            if let Some(engine) = &mut self.engine
                && let Some(cb_err) = engine.tail.sink.callback_err.take()
            {
                self.latched_op_err = Some(cb_err);
                return Err(cb_err);
            }
            let op = self.map_error(ex);
            self.latched_op_err = Some(op);
            return Err(op);
        }
        Ok(())
    }

    /// Finish streaming admission and return [`StreamAdmission`].
    ///
    /// # Errors
    ///
    /// Returns [`OperationError`] when output/storage caps are exceeded or an allocation or
    /// output callback fails.
    pub fn finish(mut self) -> Result<StreamAdmission, OperationError> {
        if let Some(err) = self.latched_op_err {
            return Err(err);
        }
        let Self {
            policy,
            options,
            encoding,
            decoder,
            storage,
            engine: engine_opt,
            callback_slot: cb_opt,
            latched_enc_err,
            input_bytes,
            ..
        } = &mut self;
        let policy = *policy;
        let options = *options;
        let encoding = *encoding;

        if let Some((fail, sig)) = latched_enc_err.take() {
            let ingress =
                IngressInfo::from_parts(encoding.source_encoding(), OffsetUnit::Bytes, sig);
            let mut counts = [0u64; SUBJECTS];
            if let Some(c) = counts.get_mut(Subject::Encoding.position()) {
                *c = 1;
            }
            let violation = StreamViolation {
                at: CheckPoint::Ingress,
                reason: Reason::InvalidEncoding(fail.kind()),
                location: StreamLocation::Exact(fail.span().start()..fail.span().end()),
            };
            return Ok(StreamAdmission::Refuse(StreamRefused {
                at: CheckPoint::Ingress,
                violations: Detail::new(vec![violation], 1),
                counts,
                ingress,
            }));
        }

        let sig_res = decoder.try_finish_ref_with_sig(|chunk, sig_len| {
            let engine = match engine_opt.as_mut() {
                Some(e) => e,
                None => init_stream_engine(policy, options, encoding, sig_len, engine_opt, cb_opt)?,
            };
            if let Some(window) = &mut engine.tail.sink.ingress {
                window.record(chunk)?;
            }
            let mut acct = Accounting::new(Some(storage));
            engine.feed_str(chunk, &mut acct)
        });
        let _ = input_bytes;

        let sig = match sig_res {
            Ok(sig) => sig,
            Err(DecodeError::Encoding(enc)) => {
                let Some(fail) = enc.to_encoding_failure() else {
                    return Err(OperationError::InputTooLarge {
                        limit: self.options.input_bytes,
                        size: Some(self.input_bytes),
                    });
                };
                let sig = self
                    .decoder
                    .consumed_signature()
                    .and_then(|r| Span::new(ORIGINAL_SOURCE, r.start, r.end))
                    .filter(|s| fail.span().start() >= s.end());
                let ingress =
                    IngressInfo::from_parts(encoding.source_encoding(), OffsetUnit::Bytes, sig);
                let mut counts = [0u64; SUBJECTS];
                if let Some(c) = counts.get_mut(Subject::Encoding.position()) {
                    *c = 1;
                }
                let violation = StreamViolation {
                    at: CheckPoint::Ingress,
                    reason: Reason::InvalidEncoding(fail.kind()),
                    location: StreamLocation::Exact(fail.span().start()..fail.span().end()),
                };
                return Ok(StreamAdmission::Refuse(StreamRefused {
                    at: CheckPoint::Ingress,
                    violations: Detail::new(vec![violation], 1),
                    counts,
                    ingress,
                }));
            }
            Err(DecodeError::Sink(ex)) => {
                if let Some(engine) = &mut self.engine
                    && let Some(cb_err) = engine.tail.sink.callback_err.take()
                {
                    return Err(cb_err);
                }
                return Err(self.map_error(ex));
            }
        };

        let sig_span = sig
            .as_ref()
            .and_then(|r| Span::new(ORIGINAL_SOURCE, r.start, r.end));
        let ingress =
            IngressInfo::from_parts(encoding.source_encoding(), OffsetUnit::Bytes, sig_span);
        let sig_len = sig.as_ref().map_or(0, |r| r.end);
        let _ = self.ensure_engine(sig_len)?;
        let Some(engine) = self.engine.take() else {
            return Err(OperationError::Internal);
        };
        let mut acct = Accounting::new(Some(&mut self.storage));
        match engine.finish(&mut acct) {
            Ok((sink, mut counts)) => {
                counts.consumed_signature = sig;
                Ok(sink.finish(counts, ingress, &mut acct))
            }
            Err(ex) => Err(self.map_error(ex)),
        }
    }
}
