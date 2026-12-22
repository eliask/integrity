//! Canonical coalesced repair ledger.
//!
//! The engine streams each repair pass's records into the ledger as it writes the pass, and the
//! records are also the pass's correspondence until the ledger is finished. A record is stored in
//! 36 bytes; its replacement lives in its pass's text and the spans of a disjoint source in the
//! ledger's span list, and [`Repair`] reads them back without copying.

use std::fmt;
use std::ops::Range;

use crate::{Attribution, RuleId, Spans};

/// What a record's source is, in the low bits of [`Entry::kind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Exact = 1,
    Covering = 2,
    Disjoint = 3,
}

const SOURCE_KIND: u8 = 0b11;

impl SourceKind {
    /// The source kind of a record's `kind` byte. Every record of a ledger has one: the ledger
    /// is made only after every record's source is filled in.
    const fn of(kind: u8) -> Self {
        match kind & SOURCE_KIND {
            1 => Self::Exact,
            3 => Self::Disjoint,
            _ => Self::Covering,
        }
    }
}

/// Set in [`Entry::kind`] when the record's replacement survives as one span.
const SURVIVES: u8 = 0b100;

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
    /// The source span, or the first of a disjoint source's spans and their number.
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
    records: Vec<Entry>,
    text: String,
}

impl LedgerPass {
    /// The pass of `rule`, which must have a repair.
    pub(crate) fn new(rule: RuleId, records: Vec<Entry>, text: String) -> Option<Self> {
        rule.repair_impact()?;
        Some(Self {
            rule,
            records,
            text,
        })
    }

    fn record<'a>(&'a self, index: usize, spans: &'a [(u32, u32)]) -> Option<Repair<'a>> {
        let entry = self.records.get(index)?;
        let end = self
            .records
            .get(index + 1)
            .map_or(self.text.len(), |next| next.text as usize);
        Some(Repair {
            rule: self.rule,
            entry,
            replacement: self.text.get(entry.text as usize..end)?,
            spans,
        })
    }
}

/// Every repair of an accepted text, in repair order: the passes in the order the catalogue runs
/// them, and each pass's records by position. Replaying each pass's records on that pass's input,
/// starting from the decoded input, gives the accepted text.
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

    /// The repair at `index`, in repair order.
    pub fn get(&self, index: usize) -> Option<Repair<'_>> {
        let mut index = index;
        for pass in &self.passes {
            if index < pass.records.len() {
                return pass.record(index, &self.spans);
            }
            index -= pass.records.len();
        }
        None
    }

    /// The repairs in repair order.
    pub fn iter(&self) -> Repairs<'_> {
        Repairs {
            ledger: self,
            pass: 0,
            record: 0,
            left: self.len,
        }
    }

    /// Whether no repair changed the text.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The number of repairs.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Bytes the ledger holds on the heap: its passes, their records and replacement text, and
    /// the spans of disjoint sources.
    #[cfg(feature = "unstable-retained-heap")]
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
    type Item = Repair<'a>;
    type IntoIter = Repairs<'a>;

    fn into_iter(self) -> Repairs<'a> {
        self.iter()
    }
}

/// The repairs of a [`RepairLedger`] in repair order.
#[derive(Clone, Debug)]
pub struct Repairs<'a> {
    ledger: &'a RepairLedger,
    pass: usize,
    record: usize,
    left: usize,
}

impl<'a> Iterator for Repairs<'a> {
    type Item = Repair<'a>;

    fn next(&mut self) -> Option<Repair<'a>> {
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
    fn nth(&mut self, n: usize) -> Option<Repair<'a>> {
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

impl ExactSizeIterator for Repairs<'_> {}

/// One repair: a rule's replacement of one range of its pass's input, with where that range came
/// from in the original input and where the replacement survives in the accepted text.
///
/// Adjacent edits of the same pass are one repair, so a run of CRs is one repair. The view
/// borrows the ledger; nothing is copied when it is read.
#[derive(Clone, Copy)]
pub struct Repair<'a> {
    rule: RuleId,
    entry: &'a Entry,
    replacement: &'a str,
    spans: &'a [(u32, u32)],
}

impl PartialEq for Repair<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.rule == other.rule
            && self.before() == other.before()
            && self.replacement == other.replacement
            && self.source() == other.source()
            && self.surviving() == other.surviving()
    }
}

impl Eq for Repair<'_> {}

impl fmt::Debug for Repair<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Repair")
            .field("rule", &self.rule())
            .field("before", &self.before())
            .field("replacement", &self.replacement())
            .field("source", &self.source())
            .field("surviving", &self.surviving())
            .finish()
    }
}

impl<'a> Repair<'a> {
    /// The rule whose repair pass made this repair.
    pub const fn rule(&self) -> RuleId {
        self.rule
    }

    /// The replaced range: UTF-8 bytes of this pass's input, which is the decoded input for the
    /// first pass and the previous pass's output after it.
    pub fn before(&self) -> Range<usize> {
        self.entry.before as usize..self.entry.before_end as usize
    }

    /// The exact replacement text; empty for a deletion.
    pub const fn replacement(&self) -> &'a str {
        self.replacement
    }

    /// Where the replaced range came from in the original input, in its units: bytes, or UTF-16
    /// code units for native UTF-16 input. A disjoint source borrows its ranges from the ledger.
    pub fn source(&self) -> Attribution<'a> {
        let [a, b] = self.entry.source;
        match SourceKind::of(self.entry.kind) {
            SourceKind::Exact => Attribution::Exact(a as usize..b as usize),
            SourceKind::Covering => Attribution::Covering(a as usize..b as usize),
            SourceKind::Disjoint => {
                let first = a as usize;
                let spans = self
                    .spans
                    .get(first..first.saturating_add(b as usize))
                    .unwrap_or_default();
                Attribution::Disjoint(Spans::from_pairs(spans))
            }
        }
    }

    /// Where the replacement survives in the accepted text, in UTF-8 bytes, when the bytes that
    /// survive from it form one nonempty range. A deletion never has one; a replacement that a
    /// later pass changed in part can. `None` does not by itself mean that nothing survived.
    pub fn surviving(&self) -> Option<Range<usize>> {
        if self.entry.kind & SURVIVES == 0 {
            return None;
        }
        let [start, end] = self.entry.surviving;
        Some(start as usize..end as usize)
    }
}
