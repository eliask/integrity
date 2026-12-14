//! Canonical coalesced repair ledger and `core@1` replay verification.

use std::fmt;
use std::ops::Range;

use crate::{Attribution, RepairImpact, ResolvedPolicy, RuleAction, RuleId, Span};

/// A single coalesced repair record in a `core@1` repair ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepairRecord {
    rule: RuleId,
    impact: RepairImpact,
    pass_input_range: Range<usize>,
    replacement: String,
    attribution: Attribution,
    final_span: Option<Span>,
}

impl RepairRecord {
    /// Construct a repair record for a repairable `rule`.
    ///
    /// Returns `None` if `rule` has no defined repair impact. `pass_input_range` is stored
    /// verbatim so callers and tests can verify replay validation on arbitrary inputs.
    pub fn new(
        rule: RuleId,
        pass_input_range: Range<usize>,
        replacement: impl Into<String>,
        attribution: Attribution,
        final_span: Option<Span>,
    ) -> Option<Self> {
        let impact = rule.repair_impact()?;
        Some(Self {
            rule,
            impact,
            pass_input_range,
            replacement: replacement.into(),
            attribution,
            final_span,
        })
    }

    /// Rule identifying this repair pass.
    pub const fn rule(&self) -> RuleId {
        self.rule
    }

    /// Classification of what this repair changes.
    pub const fn impact(&self) -> RepairImpact {
        self.impact
    }

    /// Half-open UTF-8 byte range in this pass's input.
    pub fn pass_input_range(&self) -> Range<usize> {
        self.pass_input_range.clone()
    }

    /// Exact UTF-8 replacement text emitted by this coalesced record.
    pub fn replacement(&self) -> &str {
        &self.replacement
    }

    /// Backward attribution to the original source.
    pub const fn attribution(&self) -> &Attribution {
        &self.attribution
    }

    /// Surviving UTF-8 byte span in final output `y`, if one nonempty contiguous interval survives.
    pub const fn final_span(&self) -> Option<Span> {
        self.final_span
    }
}

/// String-keyed repair entry for validating unparsed or external repair ledgers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawReplayRecord {
    rule: String,
    pass_input_range: Range<usize>,
    replacement: String,
}

impl RawReplayRecord {
    /// Construct a raw replay record with an unparsed rule identifier string.
    pub fn new(
        rule: impl Into<String>,
        pass_input_range: Range<usize>,
        replacement: impl Into<String>,
    ) -> Self {
        Self {
            rule: rule.into(),
            pass_input_range,
            replacement: replacement.into(),
        }
    }

    /// Unparsed rule identifier string.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Half-open UTF-8 byte range in this pass's input.
    pub fn pass_input_range(&self) -> Range<usize> {
        self.pass_input_range.clone()
    }

    /// Exact UTF-8 replacement text.
    pub fn replacement(&self) -> &str {
        &self.replacement
    }
}

impl From<&RepairRecord> for RawReplayRecord {
    fn from(record: &RepairRecord) -> Self {
        Self {
            rule: record.rule.as_str().to_owned(),
            pass_input_range: record.pass_input_range.clone(),
            replacement: record.replacement.clone(),
        }
    }
}

/// Error returned when replaying a repair ledger fails `core@1` validation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplayError {
    /// A raw ledger entry named an unknown rule ID.
    UnknownRule(String),
    /// A record named a rule not selected with `RuleAction::Repair` in the policy.
    UnselectedRule(RuleId),
    /// Rule groups were out of `core@1` repair priority order or split across non-consecutive records.
    MisorderedOrSplitGroup(RuleId),
    /// A record's pass-input range was empty, reversed, or out of bounds for that pass's input.
    OutOfBoundsOrEmptyRange,
    /// Adjacent edits in the same pass were not coalesced into a single record.
    UncoalescedAdjacentRecords(RuleId),
    /// Records within a rule group overlapped or were not strictly ascending.
    OutOfOrderOrOverlappingRange(RuleId),
    /// A record's pass-input range divided a UTF-8 scalar value.
    SplitsUtf8Scalar,
    /// Memory reservation failed while reconstructing output text.
    AllocationFailed,
}

impl fmt::Display for ReplayError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRule(id) => write!(out, "unknown repair rule {id:?}"),
            Self::UnselectedRule(rule) => write!(out, "rule {rule} is not selected for repair"),
            Self::MisorderedOrSplitGroup(rule) => {
                write!(
                    out,
                    "rule {rule} appeared out of repair priority order or as a split group"
                )
            }
            Self::OutOfBoundsOrEmptyRange => {
                out.write_str("repair range is empty, reversed, or out of bounds")
            }
            Self::UncoalescedAdjacentRecords(rule) => {
                write!(
                    out,
                    "adjacent edits for {rule} were not coalesced into one record"
                )
            }
            Self::OutOfOrderOrOverlappingRange(rule) => {
                write!(out, "records for {rule} overlap or are out of order")
            }
            Self::SplitsUtf8Scalar => out.write_str("repair range splits a UTF-8 scalar"),
            Self::AllocationFailed => out.write_str("memory allocation failed during replay"),
        }
    }
}

impl std::error::Error for ReplayError {}

/// Ordered log of coalesced repair records over decoded UTF-8 text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepairLedger {
    records: Vec<RepairRecord>,
}

impl RepairLedger {
    /// Construct a ledger from coalesced repair records.
    pub fn new(records: Vec<RepairRecord>) -> Self {
        Self { records }
    }

    /// Construct a ledger from coalesced repair records.
    pub fn from_records(records: Vec<RepairRecord>) -> Self {
        Self::new(records)
    }

    /// Coalesced records in repair pass order.
    pub fn records(&self) -> &[RepairRecord] {
        &self.records
    }

    /// Whether the ledger contains zero repair records.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Number of coalesced repair records in this ledger.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Reconstruct output `y` from decoded UTF-8 `decoded_x`, `policy`, and this ledger.
    pub fn replay(&self, decoded_x: &str, policy: &ResolvedPolicy) -> Result<String, ReplayError> {
        replay_entries(
            self.records.iter().map(|record| {
                (
                    Ok(record.rule),
                    record.pass_input_range.clone(),
                    record.replacement.as_str(),
                )
            }),
            decoded_x,
            policy,
        )
    }

    /// Reconstruct output `y` from raw string-keyed records, rejecting unrecognized rule IDs.
    pub fn replay_raw(
        records: &[RawReplayRecord],
        decoded_x: &str,
        policy: &ResolvedPolicy,
    ) -> Result<String, ReplayError> {
        replay_entries(
            records.iter().map(|record| {
                let rule = RuleId::from_id(&record.rule)
                    .ok_or_else(|| ReplayError::UnknownRule(record.rule.clone()));
                (
                    rule,
                    record.pass_input_range.clone(),
                    record.replacement.as_str(),
                )
            }),
            decoded_x,
            policy,
        )
    }
}

fn is_selected_for_repair(policy: &ResolvedPolicy, rule: RuleId) -> bool {
    rule.repair_priority().is_some()
        && policy
            .rules()
            .iter()
            .any(|entry| entry.id == rule && entry.action == RuleAction::Repair)
}

fn replay_entries<'a>(
    entries: impl IntoIterator<Item = (Result<RuleId, ReplayError>, Range<usize>, &'a str)>,
    decoded_x: &str,
    policy: &ResolvedPolicy,
) -> Result<String, ReplayError> {
    let mut cur = String::new();
    cur.try_reserve(decoded_x.len())
        .map_err(|_| ReplayError::AllocationFailed)?;
    cur.push_str(decoded_x);

    let mut current_group: Option<(RuleId, u16)> = None;
    let mut next_text = String::new();
    let mut cursor = 0usize;
    let mut has_prev_in_group = false;

    for (rule_res, range, replacement) in entries {
        let rule = rule_res?;
        if !is_selected_for_repair(policy, rule) {
            return Err(ReplayError::UnselectedRule(rule));
        }
        let prio = rule
            .repair_priority()
            .ok_or(ReplayError::UnselectedRule(rule))?;

        match current_group {
            Some((prev_rule, _)) if prev_rule == rule => {}
            Some((_, prev_prio)) => {
                if prio <= prev_prio {
                    return Err(ReplayError::MisorderedOrSplitGroup(rule));
                }
                let tail = cur
                    .get(cursor..)
                    .ok_or(ReplayError::OutOfBoundsOrEmptyRange)?;
                next_text
                    .try_reserve(tail.len())
                    .map_err(|_| ReplayError::AllocationFailed)?;
                next_text.push_str(tail);
                std::mem::swap(&mut cur, &mut next_text);
                next_text.clear();

                current_group = Some((rule, prio));
                cursor = 0;
                has_prev_in_group = false;
            }
            None => {
                current_group = Some((rule, prio));
                cursor = 0;
                has_prev_in_group = false;
            }
        }

        if range.start >= range.end || range.end > cur.len() {
            return Err(ReplayError::OutOfBoundsOrEmptyRange);
        }
        if has_prev_in_group {
            if range.start == cursor {
                return Err(ReplayError::UncoalescedAdjacentRecords(rule));
            }
            if range.start < cursor {
                return Err(ReplayError::OutOfOrderOrOverlappingRange(rule));
            }
        }
        if !cur.is_char_boundary(range.start) || !cur.is_char_boundary(range.end) {
            return Err(ReplayError::SplitsUtf8Scalar);
        }

        let gap = cur
            .get(cursor..range.start)
            .ok_or(ReplayError::OutOfBoundsOrEmptyRange)?;
        let needed = gap
            .len()
            .checked_add(replacement.len())
            .ok_or(ReplayError::AllocationFailed)?;
        next_text
            .try_reserve(needed)
            .map_err(|_| ReplayError::AllocationFailed)?;
        next_text.push_str(gap);
        next_text.push_str(replacement);
        cursor = range.end;
        has_prev_in_group = true;
    }

    if current_group.is_some() {
        let tail = cur
            .get(cursor..)
            .ok_or(ReplayError::OutOfBoundsOrEmptyRange)?;
        next_text
            .try_reserve(tail.len())
            .map_err(|_| ReplayError::AllocationFailed)?;
        next_text.push_str(tail);
        cur = next_text;
    }

    Ok(cur)
}
