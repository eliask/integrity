//! Canonical coalesced repair ledger.
//!
//! The engine streams each repair pass's records into the ledger as it writes the pass, and the
//! records are also the pass's correspondence until the ledger is finished. A record is stored in
//! 36 bytes; its replacement lives in its pass's text and the spans of a disjoint source in the
//! ledger's span list, and [`RepairRecord`] reads them back.

use std::fmt;
use std::ops::Range;

use crate::admission::{ORIGINAL_SOURCE, OUTPUT_SOURCE};
use crate::{Affinity, Anchor, Attribution, RepairImpact, RuleId, Span, SpanSet};

/// What a record's source is, in the low bits of [`Entry::kind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Unavailable = 0,
    Exact = 1,
    Covering = 2,
    Disjoint = 3,
    InsertedLeft = 4,
    InsertedRight = 5,
}

const SOURCE_KIND: u8 = 0b111;

impl SourceKind {
    const fn of(kind: u8) -> Self {
        match kind & SOURCE_KIND {
            1 => Self::Exact,
            2 => Self::Covering,
            3 => Self::Disjoint,
            4 => Self::InsertedLeft,
            5 => Self::InsertedRight,
            _ => Self::Unavailable,
        }
    }
}
/// Set in [`Entry::kind`] when the record's replacement survives as one span.
const SURVIVES: u8 = 0b1000;

/// One coalesced repair record as the ledger stores it. Offsets are bytes of the pass input and
/// output, and the original's units for the source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Pass input range.
    pub(crate) before: u32,
    pub(crate) before_end: u32,
    /// Pass output start; the replacement's length gives the end.
    pub(crate) after: u32,
    /// Start of the replacement in the pass's text; the next record's start ends it.
    pub(crate) text: u32,
    /// The source span, the offset of an insertion point, or the first of a disjoint source's
    /// spans and their number.
    source: [u32; 2],
    /// The surviving span in the accepted text, when [`SURVIVES`] is set.
    surviving: [u32; 2],
    kind: u8,
}

const _: () = assert!(size_of::<Entry>() == 36);

impl Entry {
    /// A record of the pass input range `before..before_end` whose replacement starts at
    /// `after` in the pass output and at `text` in the pass's text.
    pub(crate) const fn new(before: u32, before_end: u32, after: u32, text: u32) -> Self {
        Self {
            before,
            before_end,
            after,
            text,
            source: [0, 0],
            surviving: [0, 0],
            kind: 0,
        }
    }

    pub(crate) fn set_source(&mut self, kind: SourceKind, a: u32, b: u32) {
        self.kind = (self.kind & !SOURCE_KIND) | kind as u8;
        self.source = [a, b];
    }

    pub(crate) fn set_surviving(&mut self, start: u32, end: u32) {
        self.kind |= SURVIVES;
        self.surviving = [start, end];
    }
}

/// The records of one repair pass and their replacements, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LedgerPass {
    rule: RuleId,
    impact: RepairImpact,
    records: Vec<Entry>,
    text: String,
}

impl LedgerPass {
    /// The pass of `rule`, which must have a repair.
    pub(crate) fn new(rule: RuleId, records: Vec<Entry>, text: String) -> Option<Self> {
        Some(Self {
            rule,
            impact: rule.repair_impact()?,
            records,
            text,
        })
    }

    fn record<'a>(&'a self, index: usize, spans: &'a [(u32, u32)]) -> Option<RepairRecord<'a>> {
        let entry = self.records.get(index)?;
        let end = self
            .records
            .get(index + 1)
            .map_or(self.text.len(), |next| next.text as usize);
        Some(RepairRecord {
            rule: self.rule,
            impact: self.impact,
            entry,
            replacement: self.text.get(entry.text as usize..end)?,
            spans,
        })
    }
}

/// Ordered log of coalesced repair records over decoded UTF-8 text: replaying them on the
/// decoded input gives the accepted text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RepairLedger {
    passes: Vec<LedgerPass>,
    /// The spans of every disjoint source, in record order.
    spans: Vec<(u32, u32)>,
    len: usize,
}

impl RepairLedger {
    pub(crate) fn new(passes: Vec<LedgerPass>, spans: Vec<(u32, u32)>) -> Self {
        let len = passes.iter().map(|pass| pass.records.len()).sum();
        Self { passes, spans, len }
    }

    /// The record at `index`, in repair order.
    pub fn get(&self, index: usize) -> Option<RepairRecord<'_>> {
        let mut index = index;
        for pass in &self.passes {
            if index < pass.records.len() {
                return pass.record(index, &self.spans);
            }
            index -= pass.records.len();
        }
        None
    }

    /// The records in repair order.
    pub fn iter(&self) -> Records<'_> {
        Records {
            ledger: self,
            pass: 0,
            record: 0,
            left: self.len,
        }
    }

    /// Whether the ledger contains zero repair records.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of coalesced repair records in this ledger.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Bytes the ledger holds on the heap: its passes, their records and replacement text, and
    /// the spans of disjoint sources.
    pub(crate) fn heap_bytes(&self) -> usize {
        let passes = self.passes.iter().fold(
            self.passes
                .capacity()
                .saturating_mul(size_of::<LedgerPass>()),
            |sum, pass| {
                sum.saturating_add(pass.records.capacity().saturating_mul(size_of::<Entry>()))
                    .saturating_add(pass.text.capacity())
            },
        );
        passes.saturating_add(
            self.spans
                .capacity()
                .saturating_mul(size_of::<(u32, u32)>()),
        )
    }
}

impl fmt::Debug for RepairLedger {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_list().entries(self.iter()).finish()
    }
}

impl<'a> IntoIterator for &'a RepairLedger {
    type Item = RepairRecord<'a>;
    type IntoIter = Records<'a>;

    fn into_iter(self) -> Records<'a> {
        self.iter()
    }
}

/// The records of a [`RepairLedger`] in repair order.
#[derive(Clone, Debug)]
pub struct Records<'a> {
    ledger: &'a RepairLedger,
    pass: usize,
    record: usize,
    left: usize,
}

impl<'a> Iterator for Records<'a> {
    type Item = RepairRecord<'a>;

    fn next(&mut self) -> Option<RepairRecord<'a>> {
        loop {
            let pass = self.ledger.passes.get(self.pass)?;
            if let Some(record) = pass.record(self.record, &self.ledger.spans) {
                self.record += 1;
                self.left = self.left.saturating_sub(1);
                return Some(record);
            }
            self.pass += 1;
            self.record = 0;
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }

    /// Skips whole passes, so paging through a ledger costs no more per page.
    fn nth(&mut self, n: usize) -> Option<RepairRecord<'a>> {
        let mut n = n;
        while let Some(pass) = self.ledger.passes.get(self.pass) {
            let rest = pass.records.len().saturating_sub(self.record);
            if n < rest {
                self.record += n;
                self.left = self.left.saturating_sub(n);
                return self.next();
            }
            n -= rest;
            self.left = self.left.saturating_sub(rest);
            self.pass += 1;
            self.record = 0;
        }
        None
    }
}

impl ExactSizeIterator for Records<'_> {}

/// A single coalesced repair record in a `core@1` repair ledger.
#[derive(Clone, Copy)]
pub struct RepairRecord<'a> {
    rule: RuleId,
    impact: RepairImpact,
    entry: &'a Entry,
    replacement: &'a str,
    spans: &'a [(u32, u32)],
}

impl PartialEq for RepairRecord<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.rule == other.rule
            && self.pass_input_range() == other.pass_input_range()
            && self.replacement == other.replacement
            && self.attribution() == other.attribution()
            && self.final_span() == other.final_span()
    }
}

impl Eq for RepairRecord<'_> {}

impl fmt::Debug for RepairRecord<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("RepairRecord")
            .field("rule", &self.rule())
            .field("impact", &self.impact())
            .field("pass_input_range", &self.pass_input_range())
            .field("replacement", &self.replacement())
            .field("attribution", &self.attribution())
            .field("final_span", &self.final_span())
            .finish()
    }
}

impl<'a> RepairRecord<'a> {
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
        self.entry.before as usize..self.entry.before_end as usize
    }

    /// Exact UTF-8 replacement text emitted by this coalesced record.
    pub const fn replacement(&self) -> &'a str {
        self.replacement
    }

    /// Backward attribution to the original source. The spans of a disjoint source are copied
    /// out of the ledger.
    pub fn attribution(&self) -> Attribution {
        let [a, b] = self.entry.source;
        let span =
            |start: u32, end: u32| Span::new(ORIGINAL_SOURCE, u64::from(start), u64::from(end));
        let inserted =
            |affinity| Attribution::Inserted(Anchor::new(ORIGINAL_SOURCE, u64::from(a), affinity));
        match SourceKind::of(self.entry.kind) {
            SourceKind::Exact => span(a, b).map_or(Attribution::Unavailable, Attribution::Exact),
            SourceKind::Covering => {
                span(a, b).map_or(Attribution::Unavailable, Attribution::Covering)
            }
            SourceKind::Disjoint => {
                let first = a as usize;
                let spans = self
                    .spans
                    .get(first..first.saturating_add(b as usize))
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|&(start, end)| span(start, end))
                    .collect();
                SpanSet::new(spans).map_or(Attribution::Unavailable, Attribution::Disjoint)
            }
            SourceKind::InsertedLeft => inserted(Affinity::Left),
            SourceKind::InsertedRight => inserted(Affinity::Right),
            SourceKind::Unavailable => Attribution::Unavailable,
        }
    }

    /// Surviving UTF-8 byte span in final output `y`, if one nonempty contiguous interval
    /// survives.
    pub fn final_span(&self) -> Option<Span> {
        if self.entry.kind & SURVIVES == 0 {
            return None;
        }
        let [start, end] = self.entry.surviving;
        Span::new(OUTPUT_SOURCE, u64::from(start), u64::from(end))
    }
}
