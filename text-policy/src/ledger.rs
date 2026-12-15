//! Canonical coalesced repair ledger and `core@1` replay verification.

use std::fmt;
use std::ops::Range;

use crate::accounting::Accounting;
use crate::execution::{StorageAccount, TrackedString, grow_tracked_string};
use crate::{
    Attribution, Exhaustion, RepairImpact, ResolvedPolicy, RuleAction, RuleId, SourceId, Span,
};

const INLINE_REPL_CAP: usize = 20;

#[derive(Clone)]
enum CompactReplacement {
    Static {
        rule: RuleId,
        impact: RepairImpact,
        text: &'static str,
    },
    Inline {
        rule: RuleId,
        impact: RepairImpact,
        len: u8,
        bytes: [u8; INLINE_REPL_CAP],
    },
    Owned {
        rule: RuleId,
        impact: RepairImpact,
        text: Box<str>,
    },
}

fn static_replacement(text: &str) -> Option<&'static str> {
    match text {
        "" => Some(""),
        "\n" => Some("\n"),
        " " => Some(" "),
        "-" => Some("-"),
        _ => None,
    }
}

impl CompactReplacement {
    fn from_str_tracked(
        rule: RuleId,
        impact: RepairImpact,
        text: &str,
        storage: Option<&mut StorageAccount>,
    ) -> Result<Self, Exhaustion> {
        if let Some(static_text) = static_replacement(text) {
            return Ok(Self::Static {
                rule,
                impact,
                text: static_text,
            });
        }
        if let Ok(len) = u8::try_from(text.len())
            && text.len() <= INLINE_REPL_CAP
        {
            let mut bytes = [0u8; INLINE_REPL_CAP];
            if let Some(dst) = bytes.get_mut(..text.len()) {
                dst.copy_from_slice(text.as_bytes());
                return Ok(Self::Inline {
                    rule,
                    impact,
                    len,
                    bytes,
                });
            }
        }
        let mut buf = String::new();
        let mut cap = 0usize;
        grow_tracked_string(&mut buf, &mut cap, text.len(), false, storage)
            .map_err(Accounting::map_storage_fail)?;
        buf.push_str(text);
        Ok(Self::Owned {
            rule,
            impact,
            text: buf.into_boxed_str(),
        })
    }

    fn from_string_fallible(rule: RuleId, impact: RepairImpact, text: String) -> Option<Self> {
        if let Some(static_text) = static_replacement(&text) {
            return Some(Self::Static {
                rule,
                impact,
                text: static_text,
            });
        }
        if let Ok(len) = u8::try_from(text.len())
            && text.len() <= INLINE_REPL_CAP
        {
            let mut bytes = [0u8; INLINE_REPL_CAP];
            if let Some(dst) = bytes.get_mut(..text.len()) {
                dst.copy_from_slice(text.as_bytes());
                return Some(Self::Inline {
                    rule,
                    impact,
                    len,
                    bytes,
                });
            }
        }
        let mut buf = String::new();
        buf.try_reserve_exact(text.len()).ok()?;
        buf.push_str(&text);
        Some(Self::Owned {
            rule,
            impact,
            text: buf.into_boxed_str(),
        })
    }

    fn release_tracked(self, storage: Option<&mut StorageAccount>) {
        if let Self::Owned { text, .. } = self
            && let Some(acc) = storage
        {
            acc.release(u64::try_from(text.len()).unwrap_or(u64::MAX));
        }
    }

    const fn rule(&self) -> RuleId {
        match self {
            Self::Static { rule, .. } | Self::Inline { rule, .. } | Self::Owned { rule, .. } => {
                *rule
            }
        }
    }

    const fn impact(&self) -> RepairImpact {
        match self {
            Self::Static { impact, .. }
            | Self::Inline { impact, .. }
            | Self::Owned { impact, .. } => *impact,
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Static { text, .. } => text,
            Self::Inline { len, bytes, .. } => bytes
                .get(..usize::from(*len))
                .and_then(|slice| std::str::from_utf8(slice).ok())
                .unwrap_or(""),
            Self::Owned { text, .. } => text,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RepairRangeOverflow {
    pass_input_range: Range<usize>,
    final_span: Option<Span>,
}

#[derive(Clone)]
enum RepairRangeState {
    Inline {
        pass_start: u32,
        pass_end: u32,
        final_source: u32,
        final_start: u32,
        final_end: u32,
    },
    Overflow(Box<[RepairRangeOverflow]>),
}

impl RepairRangeState {
    fn try_inline(pass_input_range: &Range<usize>, final_span: Option<Span>) -> Option<Self> {
        let (Ok(pass_start), Ok(pass_end)) = (
            u32::try_from(pass_input_range.start),
            u32::try_from(pass_input_range.end),
        ) else {
            return None;
        };
        match final_span {
            None => Some(Self::Inline {
                pass_start,
                pass_end,
                final_source: 0,
                final_start: 0,
                final_end: 0,
            }),
            Some(span)
                if span.source().raw() > 0
                    && let (Ok(final_source), Ok(final_start), Ok(final_end)) = (
                        u32::try_from(span.source().raw()),
                        u32::try_from(span.start()),
                        u32::try_from(span.end()),
                    ) =>
            {
                Some(Self::Inline {
                    pass_start,
                    pass_end,
                    final_source,
                    final_start,
                    final_end,
                })
            }
            Some(_) => None,
        }
    }

    fn try_new_tracked(
        pass_input_range: Range<usize>,
        final_span: Option<Span>,
        storage: Option<&mut StorageAccount>,
    ) -> Result<Self, Exhaustion> {
        if let Some(inline) = Self::try_inline(&pass_input_range, final_span) {
            return Ok(inline);
        }
        let overflow_bytes = u64::try_from(std::mem::size_of::<RepairRangeOverflow>())
            .map_err(|_| Exhaustion::WorkingStorage)?;
        let mut vec = Vec::new();
        if let Some(acc) = storage {
            acc.reserve(overflow_bytes)
                .map_err(|()| Exhaustion::WorkingStorage)?;
            if vec.try_reserve_exact(1).is_err() {
                acc.release(overflow_bytes);
                return Err(Exhaustion::AllocationFailed);
            }
        } else if vec.try_reserve_exact(1).is_err() {
            return Err(Exhaustion::AllocationFailed);
        }
        vec.push(RepairRangeOverflow {
            pass_input_range,
            final_span,
        });
        Ok(Self::Overflow(vec.into_boxed_slice()))
    }

    fn try_new(pass_input_range: Range<usize>, final_span: Option<Span>) -> Option<Self> {
        Self::try_new_tracked(pass_input_range, final_span, None).ok()
    }

    fn pass_input_range(&self) -> Range<usize> {
        match self {
            Self::Inline {
                pass_start,
                pass_end,
                ..
            } => {
                usize::try_from(*pass_start).unwrap_or(usize::MAX)
                    ..usize::try_from(*pass_end).unwrap_or(usize::MAX)
            }
            Self::Overflow(ov) => ov
                .first()
                .map_or(0..0, |entry| entry.pass_input_range.clone()),
        }
    }

    fn final_span(&self) -> Option<Span> {
        match self {
            Self::Inline {
                final_source,
                final_start,
                final_end,
                ..
            } => {
                if *final_source == 0 {
                    None
                } else {
                    Span::new(
                        SourceId::new(u64::from(*final_source)),
                        u64::from(*final_start),
                        u64::from(*final_end),
                    )
                }
            }
            Self::Overflow(ov) => ov.first().and_then(|entry| entry.final_span),
        }
    }
}

/// A single coalesced repair record in a `core@1` repair ledger.
#[derive(Clone)]
pub struct RepairRecord {
    attribution: Attribution,
    replacement: CompactReplacement,
    ranges: RepairRangeState,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<RepairRecord>() <= 80);

impl PartialEq for RepairRecord {
    fn eq(&self, other: &Self) -> bool {
        self.rule() == other.rule()
            && self.impact() == other.impact()
            && self.pass_input_range() == other.pass_input_range()
            && self.replacement() == other.replacement()
            && self.attribution == other.attribution
            && self.final_span() == other.final_span()
    }
}

impl Eq for RepairRecord {}

impl fmt::Debug for RepairRecord {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("RepairRecord")
            .field("rule", &self.rule())
            .field("impact", &self.impact())
            .field("pass_input_range", &self.pass_input_range())
            .field("replacement", &self.replacement())
            .field("attribution", &self.attribution)
            .field("final_span", &self.final_span())
            .finish()
    }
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
        let replacement =
            CompactReplacement::from_string_fallible(rule, impact, replacement.into())?;
        let ranges = RepairRangeState::try_new(pass_input_range, final_span)?;
        Some(Self {
            attribution,
            replacement,
            ranges,
        })
    }

    pub(crate) fn try_new_tracked(
        rule: RuleId,
        pass_input_range: Range<usize>,
        replacement: &str,
        attribution: Attribution,
        final_span: Option<Span>,
        mut storage: Option<&mut StorageAccount>,
    ) -> Result<Self, Exhaustion> {
        let impact = rule.repair_impact().ok_or(Exhaustion::Internal)?;
        let replacement = CompactReplacement::from_str_tracked(
            rule,
            impact,
            replacement,
            storage.as_deref_mut(),
        )?;
        let ranges = match RepairRangeState::try_new_tracked(
            pass_input_range,
            final_span,
            storage.as_deref_mut(),
        ) {
            Ok(ranges) => ranges,
            Err(ex) => {
                replacement.release_tracked(storage);
                return Err(ex);
            }
        };
        Ok(Self {
            attribution,
            replacement,
            ranges,
        })
    }

    /// Rule identifying this repair pass.
    pub const fn rule(&self) -> RuleId {
        self.replacement.rule()
    }

    /// Classification of what this repair changes.
    pub const fn impact(&self) -> RepairImpact {
        self.replacement.impact()
    }

    /// Half-open UTF-8 byte range in this pass's input.
    pub fn pass_input_range(&self) -> Range<usize> {
        self.ranges.pass_input_range()
    }

    /// Exact UTF-8 replacement text emitted by this coalesced record.
    pub fn replacement(&self) -> &str {
        self.replacement.as_str()
    }

    /// Backward attribution to the original source.
    pub const fn attribution(&self) -> &Attribution {
        &self.attribution
    }

    /// Surviving UTF-8 byte span in final output `y`, if one nonempty contiguous interval survives.
    pub fn final_span(&self) -> Option<Span> {
        self.ranges.final_span()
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
            rule: record.rule().as_str().to_owned(),
            pass_input_range: record.pass_input_range(),
            replacement: record.replacement().to_owned(),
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
    pub const fn new(records: Vec<RepairRecord>) -> Self {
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
                    Ok(record.rule()),
                    record.pass_input_range(),
                    record.replacement(),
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

    pub(crate) fn replay_records_tracked<'a>(
        records: impl IntoIterator<Item = &'a RepairRecord>,
        decoded_x: &str,
        policy: &ResolvedPolicy,
        acct: &mut Accounting<'_>,
    ) -> Result<TrackedString, Exhaustion> {
        replay_entries_tracked(
            records.into_iter().map(|record| {
                Ok((
                    record.rule(),
                    record.pass_input_range(),
                    record.replacement(),
                ))
            }),
            decoded_x,
            policy,
            acct,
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

pub(crate) fn replay_entries_tracked<'a>(
    entries: impl IntoIterator<Item = Result<(RuleId, Range<usize>, &'a str), Exhaustion>>,
    decoded_x: &str,
    policy: &ResolvedPolicy,
    acct: &mut Accounting<'_>,
) -> Result<TrackedString, Exhaustion> {
    let mut cur = TrackedString::new();
    let mut next_text = TrackedString::new();

    macro_rules! fail {
        ($ex:expr) => {{
            let ex = $ex;
            cur.release(acct.storage.as_deref_mut());
            next_text.release(acct.storage.as_deref_mut());
            return Err(ex);
        }};
    }

    if !decoded_x.is_empty() {
        if let Err(sf) = grow_tracked_string(
            &mut cur.inner,
            &mut cur.requested_cap,
            decoded_x.len(),
            false,
            acct.storage.as_deref_mut(),
        ) {
            fail!(Accounting::map_storage_fail(sf));
        }
        if let Err(ex) = acct.work.read(decoded_x.len()) {
            fail!(ex);
        }
        cur.inner.push_str(decoded_x);
    }

    let mut current_group: Option<(RuleId, u16)> = None;
    let mut cursor = 0usize;
    let mut has_prev_in_group = false;

    for entry in entries {
        if let Err(ex) = acct.work.charge_u64(1) {
            fail!(ex);
        }
        let (rule, range, replacement) = match entry {
            Ok(item) => item,
            Err(ex) => fail!(ex),
        };
        if !is_selected_for_repair(policy, rule) {
            fail!(Exhaustion::Internal);
        }
        let Some(prio) = rule.repair_priority() else {
            fail!(Exhaustion::Internal);
        };

        match current_group {
            Some((prev_rule, _)) if prev_rule == rule => {}
            Some((_, prev_prio)) => {
                if prio <= prev_prio {
                    fail!(Exhaustion::Internal);
                }
                let Some(tail) = cur.inner.get(cursor..) else {
                    fail!(Exhaustion::Internal);
                };
                if let Err(ex) = acct.work.read(tail.len()) {
                    fail!(ex);
                }
                if let Err(ex) =
                    acct.push_str_tracked(&mut next_text.inner, &mut next_text.requested_cap, tail)
                {
                    fail!(ex);
                }
                std::mem::swap(&mut cur, &mut next_text);
                next_text.inner.clear();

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

        if range.start >= range.end || range.end > cur.inner.len() {
            fail!(Exhaustion::Internal);
        }
        if has_prev_in_group && range.start <= cursor {
            fail!(Exhaustion::Internal);
        }
        if !cur.inner.is_char_boundary(range.start) || !cur.inner.is_char_boundary(range.end) {
            fail!(Exhaustion::Internal);
        }

        let Some(gap) = cur.inner.get(cursor..range.start) else {
            fail!(Exhaustion::Internal);
        };
        let Some(needed) = next_text
            .inner
            .len()
            .checked_add(gap.len())
            .and_then(|n| n.checked_add(replacement.len()))
        else {
            fail!(Exhaustion::WorkingStorage);
        };
        if needed > next_text.requested_cap
            && let Err(sf) = grow_tracked_string(
                &mut next_text.inner,
                &mut next_text.requested_cap,
                needed,
                true,
                acct.storage.as_deref_mut(),
            )
        {
            fail!(Accounting::map_storage_fail(sf));
        }
        if let Err(ex) = acct.work.read(gap.len()) {
            fail!(ex);
        }
        if let Err(ex) = acct.work.read(replacement.len()) {
            fail!(ex);
        }
        next_text.inner.push_str(gap);
        next_text.inner.push_str(replacement);
        cursor = range.end;
        has_prev_in_group = true;
    }

    if current_group.is_some() {
        let Some(tail) = cur.inner.get(cursor..) else {
            fail!(Exhaustion::Internal);
        };
        let Some(needed) = next_text.inner.len().checked_add(tail.len()) else {
            fail!(Exhaustion::WorkingStorage);
        };
        if needed > next_text.requested_cap
            && let Err(sf) = grow_tracked_string(
                &mut next_text.inner,
                &mut next_text.requested_cap,
                needed,
                false,
                acct.storage.as_deref_mut(),
            )
        {
            fail!(Accounting::map_storage_fail(sf));
        }
        if let Err(ex) = acct.work.read(tail.len()) {
            fail!(ex);
        }
        next_text.inner.push_str(tail);
        cur.release(acct.storage.as_deref_mut());
        Ok(next_text)
    } else {
        next_text.release(acct.storage.as_deref_mut());
        Ok(cur)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn overflow_repair_range_state_reserves_and_rolls_back_storage() {
        let ov_size = u64::try_from(std::mem::size_of::<RepairRangeOverflow>()).unwrap();
        let zero_span = Span::new(SourceId::new(0), 0, 1);

        // Insufficient working storage for Overflow fails closed with WorkingStorage and 0 live bytes.
        let mut tight = StorageAccount::new(ov_size - 1);
        let err = RepairRecord::try_new_tracked(
            RuleId::CR_V1,
            0..1,
            "\n",
            Attribution::Unavailable,
            zero_span,
            Some(&mut tight),
        )
        .unwrap_err();
        assert_eq!(err, Exhaustion::WorkingStorage);
        assert_eq!(tight.live_bytes(), 0);
        assert_eq!(tight.peak_bytes(), 0);

        // Exact working storage for Overflow succeeds and charges ov_size.
        let mut exact = StorageAccount::new(ov_size);
        let rec = RepairRecord::try_new_tracked(
            RuleId::CR_V1,
            0..1,
            "\n",
            Attribution::Unavailable,
            zero_span,
            Some(&mut exact),
        )
        .unwrap();
        assert_eq!(rec.final_span(), zero_span);
        assert_eq!(exact.live_bytes(), ov_size);
        assert_eq!(exact.peak_bytes(), ov_size);

        // Owned (>20B) + Overflow: if Overflow fails WorkingStorage, Owned's reservation is rolled back.
        let owned_repl = "x".repeat(25);
        let mut partial = StorageAccount::new(25 + ov_size - 1);
        let err_partial = RepairRecord::try_new_tracked(
            RuleId::NON_NFC_V1,
            0..25,
            &owned_repl,
            Attribution::Unavailable,
            zero_span,
            Some(&mut partial),
        )
        .unwrap_err();
        assert_eq!(err_partial, Exhaustion::WorkingStorage);
        assert_eq!(partial.live_bytes(), 0);
        assert_eq!(partial.peak_bytes(), 25);

        // With 25 + ov_size, both Owned and Overflow succeed and charge exact total.
        let mut both = StorageAccount::new(25 + ov_size);
        let rec_both = RepairRecord::try_new_tracked(
            RuleId::NON_NFC_V1,
            0..25,
            &owned_repl,
            Attribution::Unavailable,
            zero_span,
            Some(&mut both),
        )
        .unwrap();
        assert_eq!(rec_both.replacement(), owned_repl);
        assert_eq!(rec_both.final_span(), zero_span);
        assert_eq!(both.live_bytes(), 25 + ov_size);
    }
}
