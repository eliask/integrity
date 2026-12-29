//! Independent replay of a repair ledger, as `core-1.md` "Repair replay" specifies: rebuild the
//! accepted text from decoded input, the policy and the ledger, and reject every malformed
//! ledger. The engine builds ledgers with its own tracked code; this copy checks them.
#![allow(dead_code)]

use std::fmt;
use std::ops::Range;

use text_policy::{Action, Policy, Repair, RepairLedger, RuleId};

/// The repair passes in `core-1.md` "Repair priority" order.
const REPAIR_ORDER: [RuleId; 15] = [
    RuleId::CR,
    RuleId::CONTROLS_EXCEPT_LF,
    RuleId::SOFT_HYPHENS,
    RuleId::DIRECTION_MARKS,
    RuleId::PASTE_DEBRIS,
    RuleId::WORD_JOINERS,
    RuleId::SPACE_VARIANTS,
    RuleId::IDEOGRAPHIC_SPACE,
    RuleId::HYPHEN_VARIANTS,
    RuleId::LINE_END_WHITESPACE,
    RuleId::OUTER_WHITESPACE,
    RuleId::REPEATED_SPACES,
    RuleId::LATIN_LIGATURES,
    RuleId::APOSTROPHE_VARIANTS,
    RuleId::NON_NFC,
];

fn repair_position(rule: RuleId) -> Option<usize> {
    REPAIR_ORDER.iter().position(|&candidate| candidate == rule)
}

/// String-keyed repair entry for validating unparsed or external repair ledgers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawReplayRecord {
    rule: String,
    pass_input_range: Range<usize>,
    replacement: String,
}

impl RawReplayRecord {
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

impl From<Repair<'_>> for RawReplayRecord {
    fn from(record: Repair<'_>) -> Self {
        Self {
            rule: record.rule().as_str().to_owned(),
            pass_input_range: record.before(),
            replacement: record.replacement().to_owned(),
        }
    }
}

/// Why a ledger fails replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayError {
    /// A raw ledger entry named an unknown rule ID.
    UnknownRule(String),
    /// A record named a rule the policy does not repair.
    UnselectedRule(RuleId),
    /// Rule groups were out of `core` repair priority order or split across non-consecutive records.
    MisorderedOrSplitGroup(RuleId),
    /// A record's pass-input range was empty, reversed, or out of bounds for that pass's input.
    OutOfBoundsOrEmptyRange,
    /// Adjacent edits in the same pass were not coalesced into a single record.
    UncoalescedAdjacentRecords(RuleId),
    /// Records within a rule group overlapped or were not strictly ascending.
    OutOfOrderOrOverlappingRange(RuleId),
    /// A record's pass-input range divided a UTF-8 scalar value.
    SplitsUtf8Scalar,
    /// A record replaced bytes with the same bytes.
    UnchangedReplacement(RuleId),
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
            Self::UnchangedReplacement(rule) => {
                write!(
                    out,
                    "a record for {rule} replaces bytes with the same bytes"
                )
            }
            Self::AllocationFailed => out.write_str("memory allocation failed during replay"),
        }
    }
}

impl std::error::Error for ReplayError {}

/// Replay a ledger the engine produced.
pub trait Replay {
    /// Reconstruct output `y` from decoded UTF-8 `decoded_x`, `policy`, and this ledger.
    fn replay(&self, decoded_x: &str, policy: &Policy) -> Result<String, ReplayError>;
}

impl Replay for RepairLedger {
    fn replay(&self, decoded_x: &str, policy: &Policy) -> Result<String, ReplayError> {
        replay_entries(
            self.iter()
                .map(|record| (Ok(record.rule()), record.before(), record.replacement())),
            decoded_x,
            policy,
        )
    }
}

/// Reconstruct output `y` from raw string-keyed records, rejecting unrecognized rule IDs.
pub fn replay_raw(
    records: &[RawReplayRecord],
    decoded_x: &str,
    policy: &Policy,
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

fn is_selected_for_repair(policy: &Policy, rule: RuleId) -> bool {
    repair_position(rule).is_some() && policy.action(rule) == Action::Repair
}

fn replay_entries<'a>(
    entries: impl IntoIterator<Item = (Result<RuleId, ReplayError>, Range<usize>, &'a str)>,
    decoded_x: &str,
    policy: &Policy,
) -> Result<String, ReplayError> {
    let mut cur = String::new();
    cur.try_reserve(decoded_x.len())
        .map_err(|_| ReplayError::AllocationFailed)?;
    cur.push_str(decoded_x);

    let mut current_group: Option<(RuleId, usize)> = None;
    let mut next_text = String::new();
    let mut cursor = 0usize;
    let mut has_prev_in_group = false;

    for (rule_res, range, replacement) in entries {
        let rule = rule_res?;
        if !is_selected_for_repair(policy, rule) {
            return Err(ReplayError::UnselectedRule(rule));
        }
        let prio = repair_position(rule).ok_or(ReplayError::UnselectedRule(rule))?;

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
        if cur.get(range.clone()) == Some(replacement) {
            return Err(ReplayError::UnchangedReplacement(rule));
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
