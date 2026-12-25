//! Locations, source metadata, backward attribution and surviving marks.

use std::ops::Range;

use crate::accounting::Accounting;
use crate::execution::{StorageAccount, StorageFail, TrackedVec, grow_tracked_vec};
use crate::ledger::{Entry, LedgerPass, RepairLedger, SourceKind};
use crate::{Exhaustion, RuleId};

/// Monotonic coordinate offset within a text value (bytes or UTF-16 code units).
pub(crate) type Offset = u64;

/// Opaque identifier for a distinct text value (original, decoded, candidate, or output).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SourceId(u64);

impl SourceId {
    /// Construct a `SourceId` from a raw numeric identifier.
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }
}

/// Coordinate unit used by offsets and spans referencing a source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OffsetUnit {
    Bytes,
    Utf16Units,
}

impl OffsetUnit {
    /// `bytes` or `utf16_units`, as records name the unit.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Utf16Units => "utf16_units",
        }
    }
}

/// Character encoding of a source buffer or internal text value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SourceEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Utf16Native,
}

impl SourceEncoding {
    /// `utf-8`, `utf-16le`, `utf-16be` or `utf-16`, as records name the encoding.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
            Self::Utf16Native => "utf-16",
        }
    }
}

/// The encoding and offset unit of a [`SourceId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SourceInfo {
    id: SourceId,
    encoding: SourceEncoding,
    offset_unit: OffsetUnit,
}

impl SourceInfo {
    pub(crate) const fn new(
        id: SourceId,
        encoding: SourceEncoding,
        offset_unit: OffsetUnit,
    ) -> Self {
        Self {
            id,
            encoding,
            offset_unit,
        }
    }

    pub(crate) const fn id(&self) -> SourceId {
        self.id
    }

    pub(crate) const fn encoding(&self) -> SourceEncoding {
        self.encoding
    }

    pub(crate) const fn offset_unit(&self) -> OffsetUnit {
        self.offset_unit
    }
}

/// Half-open coordinate interval `[start, end)` within one [`SourceId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Span {
    source: SourceId,
    start: Offset,
    end: Offset,
}

impl Span {
    /// Construct a half-open span `[start, end)` if `start <= end`.
    pub const fn new(source: SourceId, start: Offset, end: Offset) -> Option<Self> {
        if start <= end {
            Some(Self { source, start, end })
        } else {
            None
        }
    }

    /// The source coordinate space containing this span.
    pub const fn source(&self) -> SourceId {
        self.source
    }

    /// Inclusive start offset.
    pub const fn start(&self) -> Offset {
        self.start
    }

    /// Exclusive end offset.
    pub const fn end(&self) -> Offset {
        self.end
    }
}

/// Ordered, non-empty collection of strictly disjoint and non-adjacent [`Span`]s in one source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpanSet {
    spans: Vec<Span>,
}

impl SpanSet {
    /// Validate and construct a `SpanSet`.
    ///
    /// Returns `None` if `spans` is empty, spans refer to different sources,
    /// or any adjacent pair violates `prev.end() < next.start()`.
    pub fn new(spans: Vec<Span>) -> Option<Self> {
        let first = spans.first()?;
        let source = first.source();
        let mut prev_end = first.end();
        for span in spans.iter().skip(1) {
            if span.source() != source || prev_end >= span.start() {
                return None;
            }
            prev_end = span.end();
        }
        Some(Self { spans })
    }

    /// The ordered spans in this set.
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    /// Bytes the set holds on the heap.
    #[cfg(feature = "unstable-retained-heap")]
    pub(crate) fn heap_bytes(&self) -> usize {
        self.spans.capacity().saturating_mul(size_of::<Span>())
    }

    /// The smallest single [`Span`] covering all spans in this set.
    pub fn covering_span(&self) -> Span {
        let first = self.spans.first().copied();
        let last = self.spans.last().copied();
        match (first, last) {
            (Some(first), Some(last)) => Span {
                source: first.source(),
                start: first.start(),
                end: last.end(),
            },
            _ => Span {
                source: SourceId::new(0),
                start: 0,
                end: 0,
            },
        }
    }
}

/// Where in the original input a violation comes from, in the input's units: bytes, or UTF-16
/// code units for native UTF-16 input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Loc {
    /// One contiguous span established by exact correspondence.
    Exact(Span),
    /// Two or more exact, ordered, strictly disjoint and non-adjacent spans.
    Disjoint(SpanSet),
    /// A conservative span covering everything that may have contributed.
    Covering(Span),
    /// The whole field, as for a length limit.
    WholeField,
}

/// Backward provenance attribution from an internal or output range to an original source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Attr {
    /// One contiguous source span established by exact correspondence.
    Exact(Span),
    /// Two or more exact, ordered, strictly disjoint and non-adjacent source spans.
    Disjoint(SpanSet),
    /// Conservative interval covering all possible contributors when correspondence was approximate.
    Covering(Span),
    /// Attribution unavailable (e.g., out-of-bounds or optional reporting resource exhaustion).
    Unavailable,
}

/// Decoded scalars a [`Group`] describes.
const GROUP_SCALARS: u32 = 32;

/// Where up to [`GROUP_SCALARS`] decoded scalars start, in the decoded text and in the original,
/// and the UTF-8 length less one of each, two bits apiece from the low end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Group {
    decoded: u32,
    original: u32,
    lengths: u64,
}

/// Error returned when incrementally constructing an [`IngressMap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub(crate) enum IngressMapBuildError {
    InvalidStep,
    Overflow,
}

/// Incremental, fallible builder for the [`IngressMap`] of a UTF-16 original.
#[derive(Clone, Debug)]
pub(crate) struct IngressMapBuilder {
    map: IngressMap,
    groups_cap: usize,
    /// Scalars in the last group.
    in_group: u32,
}

impl IngressMapBuilder {
    /// Add the next scalar: `decoded_step` UTF-8 bytes from `original_step` original units.
    pub(crate) fn try_push_scalar_tracked(
        &mut self,
        decoded_step: Offset,
        original_step: Offset,
        storage: Option<&mut StorageAccount>,
    ) -> Result<(), IngressTrackFail> {
        let map = &mut self.map;
        // A scalar is one UTF-16 unit unless it takes four UTF-8 bytes.
        let units = if decoded_step == 4 { 2 } else { 1 };
        if !(1..=4).contains(&decoded_step) || original_step != units * map.unit {
            return Err(IngressTrackFail::Build(IngressMapBuildError::InvalidStep));
        }
        let (Ok(decoded), Ok(original)) = (
            u32::try_from(map.decoded_len),
            u32::try_from(map.original_len),
        ) else {
            return Err(IngressTrackFail::Build(IngressMapBuildError::Overflow));
        };
        if self.in_group == 0 || self.in_group == GROUP_SCALARS {
            let needed = map
                .groups
                .len()
                .checked_add(1)
                .ok_or(IngressTrackFail::Build(IngressMapBuildError::Overflow))?;
            grow_tracked_vec(&mut map.groups, &mut self.groups_cap, needed, true, storage)
                .map_err(IngressTrackFail::Storage)?;
            map.groups.push(Group {
                decoded,
                original,
                lengths: 0,
            });
            self.in_group = 0;
        }
        if let Some(group) = map.groups.last_mut() {
            group.lengths |= (decoded_step - 1) << (2 * self.in_group);
        }
        self.in_group += 1;
        map.decoded_len += decoded_step;
        map.original_len += original_step;
        Ok(())
    }

    /// Finalize the incremental correspondence into an [`IngressMap`].
    pub(crate) fn finish(self) -> IngressMap {
        self.map
    }
}

pub(crate) enum IngressTrackFail {
    Build(IngressMapBuildError),
    Storage(StorageFail),
}

/// Scalar-aligned correspondence between an original encoded source and decoded UTF-8 text.
///
/// A UTF-8 original differs from the decoded text by at most a leading signature. A UTF-16
/// original follows from the decoded text, a scalar being two units when it takes four UTF-8
/// bytes and one otherwise, so the map keeps only each scalar's UTF-8 length, in two bits, and
/// where every group of [`GROUP_SCALARS`] scalars starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IngressMap {
    original: SourceInfo,
    decoded: SourceInfo,
    original_len: Offset,
    decoded_len: Offset,
    signature_len: Offset,
    /// Original units in one UTF-16 code unit: 2 bytes, 1 native unit, or 0 for UTF-8.
    unit: Offset,
    groups: Vec<Group>,
}

impl IngressMap {
    /// Construct a UTF-8 identity ingress map with zero consumed signature.
    pub(crate) fn utf8_identity(
        original: SourceInfo,
        decoded: SourceInfo,
        len: Offset,
    ) -> Option<Self> {
        Self::utf8_with_signature(original, decoded, len, 0)
    }

    /// Construct a UTF-8 ingress map with a leading consumed signature length.
    pub(crate) fn utf8_with_signature(
        original: SourceInfo,
        decoded: SourceInfo,
        decoded_len: Offset,
        signature_len: Offset,
    ) -> Option<Self> {
        if original.id() == decoded.id()
            || original.encoding() != SourceEncoding::Utf8
            || original.offset_unit() != OffsetUnit::Bytes
            || decoded.encoding() != SourceEncoding::Utf8
            || decoded.offset_unit() != OffsetUnit::Bytes
        {
            return None;
        }
        let original_len = decoded_len.checked_add(signature_len)?;
        Some(Self {
            original,
            decoded,
            original_len,
            decoded_len,
            signature_len,
            unit: 0,
            groups: Vec::new(),
        })
    }

    /// Start an incremental [`IngressMapBuilder`] for a UTF-16 original.
    pub(crate) fn builder(
        original: SourceInfo,
        decoded: SourceInfo,
        signature_len: Offset,
    ) -> Option<IngressMapBuilder> {
        if original.id() == decoded.id()
            || decoded.encoding() != SourceEncoding::Utf8
            || decoded.offset_unit() != OffsetUnit::Bytes
        {
            return None;
        }
        let unit = match (original.encoding(), original.offset_unit()) {
            (SourceEncoding::Utf16Le | SourceEncoding::Utf16Be, OffsetUnit::Bytes) => 2,
            (SourceEncoding::Utf16Native, OffsetUnit::Utf16Units) => 1,
            _ => return None,
        };
        Some(IngressMapBuilder {
            map: Self {
                original,
                decoded,
                original_len: signature_len,
                decoded_len: 0,
                signature_len,
                unit,
                groups: Vec::new(),
            },
            groups_cap: 0,
            in_group: 0,
        })
    }

    /// Original source metadata.
    pub(crate) const fn original(&self) -> &SourceInfo {
        &self.original
    }

    /// Decoded UTF-8 source metadata.
    pub(crate) const fn decoded(&self) -> &SourceInfo {
        &self.decoded
    }

    /// Length of the original source in its [`OffsetUnit`].
    pub(crate) const fn original_len(&self) -> Offset {
        self.original_len
    }

    /// Length of the decoded UTF-8 text in bytes.
    pub(crate) const fn decoded_len(&self) -> Offset {
        self.decoded_len
    }

    fn map_decoded_offset_backward(&self, offset: Offset, is_end: bool) -> Option<(Offset, bool)> {
        if offset > self.decoded_len {
            return None;
        }
        if self.groups.is_empty() {
            return Some((offset.checked_add(self.signature_len)?, false));
        }
        if offset == 0 {
            return Some((self.signature_len, false));
        }
        if offset == self.decoded_len {
            return Some((self.original_len, false));
        }
        let index = self
            .groups
            .partition_point(|group| Offset::from(group.decoded) <= offset);
        let group = self.groups.get(index.checked_sub(1)?)?;
        let mut decoded = Offset::from(group.decoded);
        let mut original = Offset::from(group.original);
        for scalar in 0..GROUP_SCALARS {
            let step = ((group.lengths >> (2 * scalar)) & 3) + 1;
            let units = if step == 4 { 2 } else { 1 } * self.unit;
            if offset < decoded + step {
                return Some(if offset == decoded {
                    (original, false)
                } else if is_end {
                    (original + units, true)
                } else {
                    (original, true)
                });
            }
            decoded += step;
            original += units;
        }
        Some((original, false))
    }

    pub(crate) fn map_decoded_range_backward(
        &self,
        start: Offset,
        end: Offset,
    ) -> Option<(Span, bool)> {
        if start > end || end > self.decoded_len {
            return None;
        }
        let (orig_start, approx_start) = self.map_decoded_offset_backward(start, false)?;
        let (orig_end, approx_end) = self.map_decoded_offset_backward(end, true)?;
        let span = Span::new(self.original.id(), orig_start, orig_end)?;
        Some((span, approx_start || approx_end))
    }
}

/// One elementary edit of a repair pass, decoded from the records and runs that store it: the
/// changed bytes in the pass input and output. An NFC edit leaves out the unchanged scalars at the
/// edges of its segment, which its record keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditBlock {
    before: Range<Offset>,
    after: Range<Offset>,
}

/// `count` adjacent elementary edits of one shape inside one record, the first starting at
/// `before` in the pass input and `after` in its output, each with `prefix` and `suffix`
/// unchanged bytes at its edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    before: u32,
    after: u32,
    count: u32,
    before_len: u32,
    after_len: u32,
    prefix: u32,
    suffix: u32,
}

impl Run {
    fn block(&self, rep: u32) -> EditBlock {
        let before = Offset::from(self.before) + Offset::from(rep) * Offset::from(self.before_len);
        let after = Offset::from(self.after) + Offset::from(rep) * Offset::from(self.after_len);
        let (prefix, suffix) = (Offset::from(self.prefix), Offset::from(self.suffix));
        let before_end = before + Offset::from(self.before_len);
        let after_end = after + Offset::from(self.after_len);
        EditBlock {
            before: before + prefix..before_end - suffix,
            after: after + prefix..after_end - suffix,
        }
    }
}

/// One repair pass that changed the text. Its coalesced records are also its correspondence: a
/// record that is one plain elementary edit is its own, and a record that joins several edits, or
/// an NFC edit with unchanged edges, keeps them as [`Run`]s.
#[derive(Debug)]
pub(crate) struct Pass {
    rule: RuleId,
    input_len: u32,
    output_len: u32,
    records: Vec<Entry>,
    records_cap: usize,
    /// The replacements of the records, in order.
    text: String,
    text_cap: usize,
    runs: Vec<Run>,
    runs_cap: usize,
    /// For each record with runs, ascending: its index and its first run.
    detailed: Vec<(u32, u32)>,
    detailed_cap: usize,
}

fn offset32(value: usize) -> Result<u32, Exhaustion> {
    u32::try_from(value).map_err(|_| Exhaustion::Internal)
}

impl Pass {
    pub(crate) const fn new(rule: RuleId) -> Self {
        Self {
            rule,
            input_len: 0,
            output_len: 0,
            records: Vec::new(),
            records_cap: 0,
            text: String::new(),
            text_cap: 0,
            runs: Vec::new(),
            runs_cap: 0,
            detailed: Vec::new(),
            detailed_cap: 0,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Append the next elementary edit, ascending: `before` in the pass input became
    /// `replacement` at `after` in the pass output, its first `prefix` and last `suffix` bytes
    /// unchanged. An edit that starts where the last record ends joins it.
    pub(crate) fn push(
        &mut self,
        before: Range<usize>,
        after: usize,
        replacement: &str,
        prefix: usize,
        suffix: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let run = Run {
            before: offset32(before.start)?,
            after: offset32(after)?,
            count: 1,
            before_len: offset32(before.len())?,
            after_len: offset32(replacement.len())?,
            prefix: offset32(prefix)?,
            suffix: offset32(suffix)?,
        };
        let text = offset32(self.text.len())?;
        let joins = self
            .records
            .last()
            .is_some_and(|last| last.before_end == run.before);
        if joins {
            let index = offset32(self.records.len() - 1)?;
            let last = *self.records.last().ok_or(Exhaustion::Internal)?;
            if self.detailed.last().map(|&(record, _)| record) != Some(index) {
                // The record so far is one plain edit: give it its run.
                let first = Run {
                    before: last.before,
                    after: last.after,
                    count: 1,
                    before_len: last.before_end - last.before,
                    after_len: text - last.text,
                    prefix: 0,
                    suffix: 0,
                };
                self.push_detail(index, first, acct)?;
            }
            match self.runs.last_mut() {
                Some(previous)
                    if (
                        previous.before_len,
                        previous.after_len,
                        previous.prefix,
                        previous.suffix,
                    ) == (run.before_len, run.after_len, run.prefix, run.suffix) =>
                {
                    previous.count += 1;
                }
                _ => acct.push_tracked_sublinear(&mut self.runs, &mut self.runs_cap, run)?,
            }
            if let Some(last) = self.records.last_mut() {
                last.before_end = run.before + run.before_len;
            }
        } else {
            let index = offset32(self.records.len())?;
            acct.push_tracked_sublinear(
                &mut self.records,
                &mut self.records_cap,
                Entry::new(run.before, run.before + run.before_len, run.after, text),
            )?;
            if prefix != 0 || suffix != 0 {
                self.push_detail(index, run, acct)?;
            }
        }
        acct.push_str_tracked(&mut self.text, &mut self.text_cap, replacement)
    }

    /// Append a homogeneous deletion run of `count` copies of `scalar` (`len` UTF-8 bytes each)
    /// starting at `before_start`, keeping `Entry`/`Run` coalescing exact in O(1).
    pub(crate) fn push_delete_repeat(
        &mut self,
        before_start: usize,
        scalar_len: usize,
        count: u64,
        after: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if count == 0 {
            return Ok(());
        }
        let before_len = offset32(scalar_len)?;
        let count32 = u32::try_from(count).map_err(|_| Exhaustion::Internal)?;
        let total_before = before_len
            .checked_mul(count32)
            .ok_or(Exhaustion::Internal)?;
        let start32 = offset32(before_start)?;
        let after32 = offset32(after)?;
        let text = offset32(self.text.len())?;
        let run = Run {
            before: start32,
            after: after32,
            count: count32,
            before_len,
            after_len: 0,
            prefix: 0,
            suffix: 0,
        };
        let joins = self
            .records
            .last()
            .is_some_and(|last| last.before_end == run.before);
        if joins {
            let index = offset32(self.records.len() - 1)?;
            let last = *self.records.last().ok_or(Exhaustion::Internal)?;
            if self.detailed.last().map(|&(record, _)| record) != Some(index) {
                let first = Run {
                    before: last.before,
                    after: last.after,
                    count: 1,
                    before_len: last.before_end - last.before,
                    after_len: text - last.text,
                    prefix: 0,
                    suffix: 0,
                };
                self.push_detail(index, first, acct)?;
            }
            match self.runs.last_mut() {
                Some(previous)
                    if (
                        previous.before_len,
                        previous.after_len,
                        previous.prefix,
                        previous.suffix,
                    ) == (run.before_len, 0, 0, 0) =>
                {
                    previous.count = previous
                        .count
                        .checked_add(count32)
                        .ok_or(Exhaustion::Internal)?;
                }
                _ => acct.push_tracked_sublinear(&mut self.runs, &mut self.runs_cap, run)?,
            }
            if let Some(last) = self.records.last_mut() {
                last.before_end = run
                    .before
                    .checked_add(total_before)
                    .ok_or(Exhaustion::Internal)?;
            }
        } else {
            let index = offset32(self.records.len())?;
            let before_end = run
                .before
                .checked_add(total_before)
                .ok_or(Exhaustion::Internal)?;
            acct.push_tracked_sublinear(
                &mut self.records,
                &mut self.records_cap,
                Entry::new(run.before, before_end, run.after, text),
            )?;
            if count32 > 1 {
                self.push_detail(index, run, acct)?;
            }
        }
        Ok(())
    }

    fn push_detail(
        &mut self,
        record: u32,
        run: Run,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let first = offset32(self.runs.len())?;
        acct.push_tracked_sublinear(&mut self.detailed, &mut self.detailed_cap, (record, first))?;
        acct.push_tracked_sublinear(&mut self.runs, &mut self.runs_cap, run)
    }

    /// The finished pass, from a pass input of `input_len` bytes to an output of `output_len`,
    /// after checking that its records are ascending and leave equal unchanged text around them.
    pub(crate) fn finish(
        mut self,
        input_len: usize,
        output_len: usize,
    ) -> Result<Self, Exhaustion> {
        self.input_len = offset32(input_len)?;
        self.output_len = offset32(output_len)?;
        let edits = self.edits();
        let (mut before_end, mut after_end) = (0u32, 0u32);
        for (index, entry) in self.records.iter().enumerate() {
            let entry_after_end = edits.after_end(index);
            if entry.before < before_end
                || entry.before_end < entry.before
                || entry.after < after_end
                || entry.before - before_end != entry.after - after_end
            {
                return Err(Exhaustion::Internal);
            }
            before_end = entry.before_end;
            after_end = entry_after_end;
        }
        if self.input_len.checked_sub(before_end) != self.output_len.checked_sub(after_end) {
            return Err(Exhaustion::Internal);
        }
        Ok(self)
    }

    /// Release the storage this pass holds.
    pub(crate) fn release(&mut self, acct: &mut Accounting<'_>) {
        acct.release_tracked_vec(&mut self.records, &mut self.records_cap);
        acct.release_tracked_string(&mut self.text, &mut self.text_cap);
        self.release_runs(acct);
    }

    fn release_runs(&mut self, acct: &mut Accounting<'_>) {
        acct.release_tracked_vec(&mut self.runs, &mut self.runs_cap);
        acct.release_tracked_vec(&mut self.detailed, &mut self.detailed_cap);
    }

    /// The elementary edits of this pass.
    pub(crate) fn edits(&self) -> Edits<'_> {
        Edits {
            records: &self.records,
            text_len: u32::try_from(self.text.len()).unwrap_or(u32::MAX),
            runs: &self.runs,
            detailed: &self.detailed,
        }
    }
}

/// A position among the elementary edits of one pass: a record, and for a record kept as runs,
/// the run and the repetition within it. Ordered as the edits are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct At {
    record: u32,
    /// The run, or `u32::MAX` for a record that is one plain edit.
    run: u32,
    rep: u32,
}

const PLAIN: u32 = u32::MAX;

/// The elementary edits of one pass, in ascending order, read from its records and runs.
#[derive(Clone, Copy)]
pub(crate) struct Edits<'a> {
    records: &'a [Entry],
    text_len: u32,
    runs: &'a [Run],
    detailed: &'a [(u32, u32)],
}

impl Edits<'_> {
    /// The runs of `record`, if it is kept as runs.
    fn runs_of(&self, record: u32) -> Option<Range<usize>> {
        let index = self
            .detailed
            .binary_search_by_key(&record, |&(r, _)| r)
            .ok()?;
        let start = usize::try_from(self.detailed.get(index)?.1).ok()?;
        let end = match self.detailed.get(index + 1) {
            Some(&(_, next)) => usize::try_from(next).ok()?,
            None => self.runs.len(),
        };
        Some(start..end)
    }

    /// End of `record` in the pass output.
    fn after_end(&self, record: usize) -> u32 {
        let Some(entry) = self.records.get(record) else {
            return 0;
        };
        let next = self
            .records
            .get(record + 1)
            .map_or(self.text_len, |next| next.text);
        entry.after + (next - entry.text)
    }

    /// The position past the last edit.
    fn end(&self) -> At {
        At {
            record: u32::try_from(self.records.len()).unwrap_or(u32::MAX),
            run: PLAIN,
            rep: 0,
        }
    }

    /// The position of the first edit, or past the end when there is none.
    #[cfg(test)]
    pub(crate) fn first(&self) -> At {
        if self.records.is_empty() {
            self.end()
        } else {
            self.first_of(0)
        }
    }

    fn first_of(&self, record: u32) -> At {
        match self.runs_of(record) {
            Some(runs) => At {
                record,
                run: u32::try_from(runs.start).unwrap_or(PLAIN),
                rep: 0,
            },
            None => At {
                record,
                run: PLAIN,
                rep: 0,
            },
        }
    }

    fn last_of(&self, record: u32) -> At {
        match self.runs_of(record) {
            Some(runs) => {
                let run = runs.end.saturating_sub(1);
                At {
                    record,
                    run: u32::try_from(run).unwrap_or(PLAIN),
                    rep: self.runs.get(run).map_or(0, |r| r.count.saturating_sub(1)),
                }
            }
            None => At {
                record,
                run: PLAIN,
                rep: 0,
            },
        }
    }

    /// The edit at `at`, or `None` past the last.
    pub(crate) fn get(&self, at: At) -> Option<EditBlock> {
        let entry = self.records.get(usize::try_from(at.record).ok()?)?;
        if at.run == PLAIN {
            let record = usize::try_from(at.record).ok()?;
            return Some(EditBlock {
                before: Offset::from(entry.before)..Offset::from(entry.before_end),
                after: Offset::from(entry.after)..Offset::from(self.after_end(record)),
            });
        }
        Some(self.runs.get(usize::try_from(at.run).ok()?)?.block(at.rep))
    }

    /// The position after `at`.
    pub(crate) fn next(&self, at: At) -> At {
        if at.run != PLAIN {
            if let Some(run) = self.runs.get(usize::try_from(at.run).unwrap_or(usize::MAX))
                && at.rep + 1 < run.count
            {
                return At {
                    rep: at.rep + 1,
                    ..at
                };
            }
            if let Some(runs) = self.runs_of(at.record)
                && usize::try_from(at.run + 1).is_ok_and(|next| next < runs.end)
            {
                return At {
                    run: at.run + 1,
                    rep: 0,
                    ..at
                };
            }
        }
        if usize::try_from(at.record + 1).is_ok_and(|next| next < self.records.len()) {
            self.first_of(at.record + 1)
        } else {
            self.end()
        }
    }

    /// The position before `at`, if there is an edit before it.
    pub(crate) fn prev(&self, at: At) -> Option<At> {
        if at.run != PLAIN && usize::try_from(at.record).is_ok_and(|r| r < self.records.len()) {
            if at.rep > 0 {
                return Some(At {
                    rep: at.rep - 1,
                    ..at
                });
            }
            if let Some(runs) = self.runs_of(at.record)
                && usize::try_from(at.run).is_ok_and(|run| run > runs.start)
            {
                let run = at.run - 1;
                let count = self.runs.get(usize::try_from(run).ok()?)?.count;
                return Some(At {
                    run,
                    rep: count.saturating_sub(1),
                    ..at
                });
            }
        }
        Some(self.last_of(at.record.checked_sub(1)?))
    }

    /// The first position whose edit fails `pred`, which holds for a prefix of the edits.
    pub(crate) fn partition_point(&self, mut pred: impl FnMut(&EditBlock) -> bool) -> At {
        let (mut lo, mut hi) = (0usize, self.records.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let last = u32::try_from(mid).unwrap_or(PLAIN);
            if self.get(self.last_of(last)).is_some_and(|b| pred(&b)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let Ok(record) = u32::try_from(lo) else {
            return self.end();
        };
        if lo >= self.records.len() {
            return self.end();
        }
        let Some(runs) = self.runs_of(record) else {
            return At {
                record,
                run: PLAIN,
                rep: 0,
            };
        };
        let Some(slice) = self.runs.get(runs.clone()) else {
            return self.end();
        };
        let k = slice.partition_point(|run| pred(&run.block(run.count.saturating_sub(1))));
        let Some(run) = slice.get(k) else {
            return self.end();
        };
        let (mut a, mut b) = (0u32, run.count);
        while a < b {
            let mid = a + (b - a) / 2;
            if pred(&run.block(mid)) {
                a = mid + 1;
            } else {
                b = mid;
            }
        }
        At {
            record,
            run: u32::try_from(runs.start + k).unwrap_or(PLAIN),
            rep: a,
        }
    }
}

/// The repair passes that changed the text, with the ingress correspondence before them.
#[derive(Debug)]
pub(crate) struct EditMap {
    ingress: IngressMap,
    output: SourceInfo,
    passes: Vec<Pass>,
    passes_cap: usize,
}

impl EditMap {
    /// Construct an `EditMap` with an explicit [`IngressMap`].
    pub(crate) fn with_ingress(ingress: IngressMap, output: SourceInfo) -> Option<Self> {
        let orig_id = ingress.original().id();
        let dec_id = ingress.decoded().id();
        let out_id = output.id();
        if orig_id == dec_id
            || out_id == orig_id
            || out_id == dec_id
            || output.encoding() != SourceEncoding::Utf8
            || output.offset_unit() != OffsetUnit::Bytes
        {
            return None;
        }
        Some(Self {
            ingress,
            output,
            passes: Vec::new(),
            passes_cap: 0,
        })
    }

    /// Append a finished pass whose input is the current text.
    pub(crate) fn push_pass(
        &mut self,
        mut pass: Pass,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if Some(Offset::from(pass.input_len)) != self.stage_len(self.passes.len()) {
            pass.release(acct);
            return Err(Exhaustion::Internal);
        }
        if let Err(ex) = acct.reserve_tracked_vec(&mut self.passes, &mut self.passes_cap, 1, true) {
            pass.release(acct);
            return Err(ex);
        }
        self.passes.push(pass);
        Ok(())
    }

    /// Original source metadata.
    pub(crate) const fn original_source(&self) -> &SourceInfo {
        self.ingress.original()
    }

    fn try_attribute_pass_range_raw_with_scratch(
        &self,
        pass_index: usize,
        start: Offset,
        end: Offset,
        mut storage: Option<&mut StorageAccount>,
        scratch: &mut CoalescedScratch,
    ) -> Result<AttributedOutcome, Exhaustion> {
        let Some(stage_len) = self.stage_len(pass_index) else {
            return Ok(AttributedOutcome::Unavailable);
        };
        if start > end || end > stage_len {
            return Ok(AttributedOutcome::Unavailable);
        }
        let Some(earlier_passes) = self.passes.get(..pass_index) else {
            return Ok(AttributedOutcome::Unavailable);
        };

        // Every repair replaces a nonempty range and every match has an extent, so nothing asks
        // where an empty range came from.
        if start == end {
            return Err(Exhaustion::Internal);
        }

        if earlier_passes.is_empty() {
            return Ok(match self.ingress.map_decoded_range_backward(start, end) {
                Some((span, true)) => AttributedOutcome::Covering(span),
                Some((span, false)) => AttributedOutcome::Exact(span),
                None => AttributedOutcome::Unavailable,
            });
        }

        scratch.ranges.inner.clear();
        tracked_push(
            &mut scratch.ranges,
            Interval::new(start, end),
            storage.as_deref_mut(),
        )?;
        let mut approximate = false;

        for pass in earlier_passes.iter().rev() {
            scratch.next_ranges.inner.clear();
            for q in scratch.ranges.as_slice().iter().copied() {
                try_walk_range_backward_tracked(
                    pass.edits(),
                    q,
                    &mut scratch.next_ranges,
                    &mut approximate,
                    storage.as_deref_mut(),
                )?;
            }
            merge_sorted_intervals(&mut scratch.next_ranges.inner);
            std::mem::swap(&mut scratch.ranges, &mut scratch.next_ranges);
        }

        if scratch.ranges.as_slice().is_empty() {
            // Every byte of a pass's input comes from the original: no repair inserts text from
            // nothing.
            Err(Exhaustion::Internal)
        } else {
            self.try_finalize_attribution(
                scratch.ranges.as_slice(),
                approximate,
                storage,
                &mut scratch.spans,
            )
        }
    }

    /// Attribute a range `[start, end)` in stage `earlier_passes.len()` backwards through
    /// live (possibly still in-progress) passes and `ingress` into original coordinates.
    pub(crate) fn try_attribute_live_passes(
        ingress: &IngressMap,
        earlier_passes: &[&Pass],
        start: Offset,
        end: Offset,
        mut storage: Option<&mut StorageAccount>,
    ) -> Result<Attr, Exhaustion> {
        if start == end {
            return Err(Exhaustion::Internal);
        }
        if earlier_passes.is_empty() {
            return Ok(match ingress.map_decoded_range_backward(start, end) {
                Some((span, true)) => Attr::Covering(span),
                Some((span, false)) => Attr::Exact(span),
                None => Attr::Unavailable,
            });
        }
        let mut scratch = CoalescedScratch::new();
        let res = (|| -> Result<Attr, Exhaustion> {
            scratch.ranges.inner.clear();
            tracked_push(
                &mut scratch.ranges,
                Interval::new(start, end),
                storage.as_deref_mut(),
            )?;
            let mut approximate = false;
            for pass in earlier_passes.iter().rev() {
                scratch.next_ranges.inner.clear();
                for q in scratch.ranges.as_slice().iter().copied() {
                    try_walk_range_backward_tracked(
                        pass.edits(),
                        q,
                        &mut scratch.next_ranges,
                        &mut approximate,
                        storage.as_deref_mut(),
                    )?;
                }
                merge_sorted_intervals(&mut scratch.next_ranges.inner);
                std::mem::swap(&mut scratch.ranges, &mut scratch.next_ranges);
            }
            if scratch.ranges.as_slice().is_empty() {
                return Err(Exhaustion::Internal);
            }
            if approximate {
                let (Some(first), Some(last)) = (
                    scratch.ranges.as_slice().first(),
                    scratch.ranges.as_slice().last(),
                ) else {
                    return Ok(Attr::Unavailable);
                };
                return Ok(
                    match ingress.map_decoded_range_backward(first.start, last.end) {
                        Some((span, _)) => Attr::Covering(span),
                        None => Attr::Unavailable,
                    },
                );
            }
            if let [only] = scratch.ranges.as_slice() {
                return Ok(
                    match ingress.map_decoded_range_backward(only.start, only.end) {
                        Some((span, true)) => Attr::Covering(span),
                        Some((span, false)) => Attr::Exact(span),
                        None => Attr::Unavailable,
                    },
                );
            }
            scratch
                .spans
                .try_reserve_exact(scratch.ranges.as_slice().len(), storage.as_deref_mut())
                .map_err(|sf| match sf {
                    StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
                    StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
                })?;
            let mut ingress_approx = false;
            for range in scratch.ranges.as_slice() {
                let Some((span, approx)) =
                    ingress.map_decoded_range_backward(range.start, range.end)
                else {
                    return Ok(Attr::Unavailable);
                };
                if approx {
                    ingress_approx = true;
                }
                scratch.spans.inner.push(span);
            }
            if ingress_approx {
                let first = scratch.spans.as_slice().first().copied();
                let last = scratch.spans.as_slice().last().copied();
                let (Some(first), Some(last)) = (first, last) else {
                    return Ok(Attr::Unavailable);
                };
                return Ok(
                    match Span::new(ingress.original().id(), first.start(), last.end()) {
                        Some(span) => Attr::Covering(span),
                        None => Attr::Unavailable,
                    },
                );
            }
            if let Some(set) = SpanSet::new(std::mem::take(&mut scratch.spans.inner)) {
                Ok(Attr::Disjoint(set))
            } else {
                Ok(Attr::Unavailable)
            }
        })();
        scratch.release(storage);
        res
    }

    /// Fill in the source and surviving span of every record and hand the records over as the
    /// ledger, dropping the runs, which only the correspondence needed.
    pub(crate) fn finish(&mut self, acct: &mut Accounting<'_>) -> Result<RepairLedger, Exhaustion> {
        let mut spans = Vec::new();
        let mut spans_cap = 0usize;
        let mut scratch = CoalescedScratch::new();
        let res = self.fill_records(&mut spans, &mut spans_cap, acct, &mut scratch);
        scratch.release(acct.storage.as_deref_mut());
        if let Err(ex) = res {
            acct.release_tracked_vec(&mut spans, &mut spans_cap);
            return Err(ex);
        }
        let mut passes = Vec::new();
        let mut passes_cap = 0usize;
        if let Err(ex) =
            acct.reserve_tracked_vec(&mut passes, &mut passes_cap, self.passes.len(), false)
        {
            acct.release_tracked_vec(&mut spans, &mut spans_cap);
            return Err(ex);
        }
        for mut pass in std::mem::take(&mut self.passes) {
            pass.release_runs(acct);
            passes.push(
                LedgerPass::new(pass.rule, pass.records, pass.text).ok_or(Exhaustion::Internal)?,
            );
        }
        acct.release_tracked_vec(&mut self.passes, &mut self.passes_cap);
        Ok(RepairLedger::new(passes, spans))
    }

    fn fill_records(
        &mut self,
        spans: &mut Vec<(u32, u32)>,
        spans_cap: &mut usize,
        acct: &mut Accounting<'_>,
        scratch: &mut CoalescedScratch,
    ) -> Result<(), Exhaustion> {
        for pass_index in 0..self.passes.len() {
            let records = self.passes.get(pass_index).map_or(0, |p| p.records.len());
            for record in 0..records {
                let pass = self.passes.get(pass_index).ok_or(Exhaustion::Internal)?;
                let edits = pass.edits();
                let entry = *pass.records.get(record).ok_or(Exhaustion::Internal)?;
                let after_end = edits.after_end(record);
                let source = self.try_attribute_pass_range_raw_with_scratch(
                    pass_index,
                    Offset::from(entry.before),
                    Offset::from(entry.before_end),
                    acct.storage.as_deref_mut(),
                    scratch,
                )?;
                let surviving = self.try_surviving_span_with_scratch(
                    pass_index,
                    Offset::from(entry.after),
                    Offset::from(after_end),
                    acct.storage.as_deref_mut(),
                    scratch,
                )?;
                let mut filled = entry;
                match source {
                    AttributedOutcome::Disjoint(mut found) => {
                        if is_span_set(found.as_slice()) {
                            let first = offset32(spans.len())?;
                            let count = offset32(found.as_slice().len())?;
                            for span in found.as_slice() {
                                let pair = (
                                    u32::try_from(span.start())
                                        .map_err(|_| Exhaustion::Internal)?,
                                    u32::try_from(span.end()).map_err(|_| Exhaustion::Internal)?,
                                );
                                if let Err(ex) = acct.push_tracked(spans, spans_cap, pair) {
                                    found.release(acct.storage.as_deref_mut());
                                    return Err(ex);
                                }
                            }
                            filled.set_source(SourceKind::Disjoint, first, count);
                        } else {
                            found.release(acct.storage.as_deref_mut());
                            return Err(Exhaustion::Internal);
                        }
                        // Keep the buffer for the next disjoint source.
                        found.inner.clear();
                        scratch.spans.release(acct.storage.as_deref_mut());
                        scratch.spans = found;
                    }
                    AttributedOutcome::Exact(span) => {
                        let (a, b) = span32(span)?;
                        filled.set_source(SourceKind::Exact, a, b);
                    }
                    AttributedOutcome::Covering(span) => {
                        let (a, b) = span32(span)?;
                        filled.set_source(SourceKind::Covering, a, b);
                    }
                    // Every repair replaces a nonempty range of its pass's input, and every byte
                    // of a pass's input comes from the original, so a repair's source is always
                    // one of the three kinds above.
                    AttributedOutcome::Unavailable => {
                        return Err(Exhaustion::Internal);
                    }
                }
                if let Some(span) = surviving {
                    let (a, b) = span32(span)?;
                    filled.set_surviving(a, b);
                }
                let slot = self
                    .passes
                    .get_mut(pass_index)
                    .and_then(|p| p.records.get_mut(record))
                    .ok_or(Exhaustion::Internal)?;
                *slot = filled;
            }
        }
        Ok(())
    }

    fn try_surviving_span_with_scratch(
        &self,
        pass_index: usize,
        out_start: Offset,
        out_end: Offset,
        mut storage: Option<&mut StorageAccount>,
        scratch: &mut CoalescedScratch,
    ) -> Result<Option<Span>, Exhaustion> {
        let Some(pass) = self.passes.get(pass_index) else {
            return Ok(None);
        };
        if out_start >= out_end || out_end > Offset::from(pass.output_len) {
            return Ok(None);
        }
        let Some(later_passes) = self.passes.get(pass_index + 1..) else {
            return Ok(None);
        };
        if later_passes.is_empty() {
            return Ok(Span::new(self.output.id(), out_start, out_end));
        }
        scratch.ranges.inner.clear();
        tracked_push(
            &mut scratch.ranges,
            Interval::new(out_start, out_end),
            storage.as_deref_mut(),
        )?;
        for later in later_passes {
            scratch.next_ranges.inner.clear();
            for mark in scratch.ranges.as_slice().iter().copied() {
                try_propagate_mark_forward_tracked(
                    later.edits(),
                    mark,
                    &mut scratch.next_ranges,
                    storage.as_deref_mut(),
                )?;
            }
            merge_sorted_intervals(&mut scratch.next_ranges.inner);
            std::mem::swap(&mut scratch.ranges, &mut scratch.next_ranges);
            if scratch.ranges.as_slice().is_empty() {
                return Ok(None);
            }
        }
        if scratch.ranges.as_slice().len() == 1
            && let Some(only) = scratch.ranges.as_slice().first()
            && only.start < only.end
        {
            Ok(Span::new(self.output.id(), only.start, only.end))
        } else {
            Ok(None)
        }
    }

    fn stage_len(&self, pass_index: usize) -> Option<Offset> {
        if pass_index == 0 {
            Some(self.ingress.decoded_len())
        } else {
            self.passes
                .get(pass_index.checked_sub(1)?)
                .map(|pass| Offset::from(pass.output_len))
        }
    }

    fn try_finalize_attribution(
        &self,
        ranges: &[Interval],
        approximate: bool,
        storage: Option<&mut StorageAccount>,
        scratch_spans: &mut TrackedVec<Span>,
    ) -> Result<AttributedOutcome, Exhaustion> {
        if approximate {
            let (Some(first), Some(last)) = (ranges.first(), ranges.last()) else {
                return Ok(AttributedOutcome::Unavailable);
            };
            return Ok(
                match self
                    .ingress
                    .map_decoded_range_backward(first.start, last.end)
                {
                    Some((span, _)) => AttributedOutcome::Covering(span),
                    None => AttributedOutcome::Unavailable,
                },
            );
        }

        if let [only] = ranges {
            return Ok(
                match self
                    .ingress
                    .map_decoded_range_backward(only.start, only.end)
                {
                    Some((span, true)) => AttributedOutcome::Covering(span),
                    Some((span, false)) => AttributedOutcome::Exact(span),
                    None => AttributedOutcome::Unavailable,
                },
            );
        }

        scratch_spans.inner.clear();
        scratch_spans
            .try_reserve_exact(ranges.len(), storage)
            .map_err(|sf| match sf {
                StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
                StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
            })?;
        let mut ingress_approx = false;
        for range in ranges {
            let Some((span, approx)) = self
                .ingress
                .map_decoded_range_backward(range.start, range.end)
            else {
                return Ok(AttributedOutcome::Unavailable);
            };
            if approx {
                ingress_approx = true;
            }
            scratch_spans.inner.push(span);
        }

        if ingress_approx {
            let first = scratch_spans.as_slice().first().copied();
            let last = scratch_spans.as_slice().last().copied();
            let (Some(first), Some(last)) = (first, last) else {
                return Ok(AttributedOutcome::Unavailable);
            };
            return Ok(
                match Span::new(self.original_source().id(), first.start(), last.end()) {
                    Some(span) => AttributedOutcome::Covering(span),
                    None => AttributedOutcome::Unavailable,
                },
            );
        }

        if scratch_spans.as_slice().len() == 1 {
            let first = scratch_spans.as_slice().first().copied();
            return Ok(match first {
                Some(span) => AttributedOutcome::Exact(span),
                None => AttributedOutcome::Unavailable,
            });
        }

        Ok(AttributedOutcome::Disjoint(std::mem::take(scratch_spans)))
    }
}

/// Whether `spans` make a valid [`SpanSet`]: nonempty, one source, strictly apart.
fn is_span_set(spans: &[Span]) -> bool {
    let Some((first, rest)) = spans.split_first() else {
        return false;
    };
    let mut prev_end = first.end();
    for span in rest {
        if span.source() != first.source() || prev_end >= span.start() {
            return false;
        }
        prev_end = span.end();
    }
    true
}

fn span32(span: Span) -> Result<(u32, u32), Exhaustion> {
    Ok((
        u32::try_from(span.start()).map_err(|_| Exhaustion::Internal)?,
        u32::try_from(span.end()).map_err(|_| Exhaustion::Internal)?,
    ))
}

struct CoalescedScratch {
    ranges: TrackedVec<Interval>,
    next_ranges: TrackedVec<Interval>,
    spans: TrackedVec<Span>,
}

impl CoalescedScratch {
    const fn new() -> Self {
        Self {
            ranges: TrackedVec::new(),
            next_ranges: TrackedVec::new(),
            spans: TrackedVec::new(),
        }
    }

    fn release(&mut self, mut storage: Option<&mut StorageAccount>) {
        self.ranges.release(storage.as_deref_mut());
        self.next_ranges.release(storage.as_deref_mut());
        self.spans.release(storage);
    }
}

pub(crate) enum AttributedOutcome {
    Exact(Span),
    Covering(Span),
    Disjoint(TrackedVec<Span>),
    Unavailable,
}

fn tracked_push<T>(
    values: &mut TrackedVec<T>,
    value: T,
    storage: Option<&mut StorageAccount>,
) -> Result<(), Exhaustion> {
    values.try_push(value, storage).map_err(|sf| match sf {
        StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
        StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
    })
}

/// Append `value` to ascending intervals, joining it to the last one when they touch: the union
/// [`merge_sorted_intervals`] would give, without holding one interval per elementary edit.
fn push_interval(
    values: &mut TrackedVec<Interval>,
    value: Interval,
    storage: Option<&mut StorageAccount>,
) -> Result<(), Exhaustion> {
    if let Some(last) = values.inner.last_mut()
        && last.start <= value.start
        && value.start <= last.end
    {
        last.end = last.end.max(value.end);
        return Ok(());
    }
    tracked_push(values, value, storage)
}

#[derive(Clone, Copy)]
struct Interval {
    start: Offset,
    end: Offset,
}

impl Interval {
    const fn new(start: Offset, end: Offset) -> Self {
        Self { start, end }
    }
}

#[allow(clippy::too_many_arguments)]
fn try_walk_range_backward_tracked(
    edits: Edits<'_>,
    q: Interval,
    out: &mut TrackedVec<Interval>,
    approximate: &mut bool,
    mut storage: Option<&mut StorageAccount>,
) -> Result<(), Exhaustion> {
    let mut i = edits.partition_point(|b| b.after.end <= q.start);
    let prev = edits.prev(i).and_then(|at| edits.get(at));
    let mut prev_before_end = prev.as_ref().map_or(0, |b| b.before.end);
    let mut prev_after_end = prev.as_ref().map_or(0, |b| b.after.end);
    let mut cursor_out = q.start;

    while let Some(b) = edits.get(i) {
        if b.after.start >= q.end {
            break;
        }
        if cursor_out < b.after.start {
            let in_start = prev_before_end + (cursor_out - prev_after_end);
            let in_end = in_start + (b.after.start - cursor_out);
            push_interval(out, Interval::new(in_start, in_end), storage.as_deref_mut())?;
            cursor_out = b.after.start;
        }
        if !b.after.is_empty() {
            let full_block = q.start <= b.after.start && b.after.end <= q.end;
            if !full_block {
                *approximate = true;
            }
            // No repair inserts text from nothing: every edit replaces a nonempty range.
            if b.before.is_empty() {
                return Err(Exhaustion::Internal);
            }
            push_interval(
                out,
                Interval::new(b.before.start, b.before.end),
                storage.as_deref_mut(),
            )?;
            cursor_out = b.after.end.min(q.end);
        }
        prev_before_end = b.before.end;
        prev_after_end = b.after.end;
        i = edits.next(i);
    }

    if cursor_out < q.end {
        let in_start = prev_before_end + (cursor_out - prev_after_end);
        let in_end = in_start + (q.end - cursor_out);
        push_interval(out, Interval::new(in_start, in_end), storage)?;
    }
    Ok(())
}

fn try_propagate_mark_forward_tracked(
    edits: Edits<'_>,
    mark: Interval,
    out: &mut TrackedVec<Interval>,
    mut storage: Option<&mut StorageAccount>,
) -> Result<(), Exhaustion> {
    let mut i = edits.partition_point(|b| b.before.end <= mark.start);
    let prev = edits.prev(i).and_then(|at| edits.get(at));
    let mut prev_before_end = prev.as_ref().map_or(0, |b| b.before.end);
    let mut prev_after_end = prev.as_ref().map_or(0, |b| b.after.end);
    let mut cursor = mark.start;

    while let Some(b) = edits.get(i) {
        if b.before.start >= mark.end {
            break;
        }
        if cursor < b.before.start {
            let out_start = prev_after_end + (cursor - prev_before_end);
            let out_end = out_start + (b.before.start - cursor);
            push_interval(
                out,
                Interval::new(out_start, out_end),
                storage.as_deref_mut(),
            )?;
        }
        cursor = cursor.max(b.before.end).min(mark.end);
        prev_before_end = b.before.end;
        prev_after_end = b.after.end;
        i = edits.next(i);
    }

    if cursor < mark.end {
        let out_start = prev_after_end + (cursor - prev_before_end);
        let out_end = out_start + (mark.end - cursor);
        push_interval(out, Interval::new(out_start, out_end), storage)?;
    }
    Ok(())
}

fn merge_sorted_intervals(intervals: &mut Vec<Interval>) {
    if intervals.len() <= 1 {
        return;
    }
    if !intervals.is_sorted_by_key(|r| (r.start, r.end)) {
        intervals.sort_unstable_by_key(|r| (r.start, r.end));
    }
    let mut write = 0usize;
    for read in 1..intervals.len() {
        let Some(next) = intervals.get(read).copied() else {
            break;
        };
        if let Some(cur) = intervals.get_mut(write) {
            if next.start <= cur.end {
                cur.end = cur.end.max(next.end);
            } else {
                write += 1;
                if let Some(slot) = intervals.get_mut(write) {
                    *slot = next;
                }
            }
        }
    }
    intervals.truncate(write + 1);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::unwrap_used)]

    use super::*;

    fn span(source: SourceId, start: Offset, end: Offset) -> Span {
        Span::new(source, start, end).unwrap()
    }

    #[test]
    fn location_type_invariants() {
        let s0 = SourceId::new(10);
        let s1 = SourceId::new(20);
        assert_eq!(s0.0, 10);
        assert!(s0 < s1);
        let ids: std::collections::HashSet<SourceId> = [s0, s1, s0].into_iter().collect();
        assert_eq!(ids.len(), 2);

        let info = SourceInfo::new(s0, SourceEncoding::Utf16Le, OffsetUnit::Bytes);
        assert_eq!(info.id(), s0);
        assert_eq!(info.encoding(), SourceEncoding::Utf16Le);
        assert_eq!(info.offset_unit(), OffsetUnit::Bytes);

        assert!(Span::new(s0, 5, 4).is_none());
        let empty = Span::new(s0, 3, 3).unwrap();
        assert_eq!(empty.start(), empty.end());
        assert_eq!(crate::coordinates::range_of(empty), 3..3);

        let sp = Span::new(s0, 2, 7).unwrap();
        assert_eq!(sp.source(), s0);
        assert_eq!(sp.end() - sp.start(), 5);
        assert_eq!(crate::coordinates::range_of(sp), 2..7);

        // SpanSet invariants: non-empty, uniform source, sorted, strictly disjoint & non-adjacent.
        assert!(SpanSet::new(vec![]).is_none());
        assert!(SpanSet::new(vec![span(s0, 0, 2), span(s1, 3, 5)]).is_none());
        assert!(SpanSet::new(vec![span(s0, 3, 5), span(s0, 0, 2)]).is_none());
        assert!(SpanSet::new(vec![span(s0, 0, 3), span(s0, 2, 5)]).is_none());
        assert!(SpanSet::new(vec![span(s0, 0, 2), span(s0, 2, 5)]).is_none());

        let set = SpanSet::new(vec![span(s0, 0, 2), span(s0, 4, 7)]).unwrap();
        assert!(set.spans().iter().all(|span| span.source() == s0));
        assert_eq!(set.spans().len(), 2);
        assert_eq!(set.covering_span(), span(s0, 0, 7));
        let view = crate::Spans::from_spans(set.spans());
        assert_eq!(view.iter().collect::<Vec<_>>(), [0..2, 4..7]);
        assert_eq!(view.covering(), 0..7);
    }

    /// Push pseudo-random edits into a pass, some joining the record before them and some with
    /// NFC edges, and check that every way of reading the edits back gives what was pushed.
    #[test]
    fn edits_read_back_as_pushed_forward_backward_and_by_search() {
        let mut state = 0x2545_F491u32;
        let mut next = |n: u32| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state % n
        };
        for round in 0..300 {
            let mut acct = Accounting::new(None);
            let mut pass = Pass::new(RuleId::NON_NFC_V1);
            let mut pushed: Vec<EditBlock> = Vec::new();
            let (mut input, mut output) = (0usize, 0usize);
            let replacements = ["", "\n", "ab", "\u{E9}"];
            for _ in 0..next(40) {
                // A gap of zero joins the previous record.
                let gap = if next(3) == 0 {
                    0
                } else {
                    next(3) as usize + 1
                };
                let before_len = next(4) as usize + 1;
                let replacement = replacements[next(4) as usize];
                let edges = if round % 2 == 1 && next(4) == 0 && replacement.len() > 1 {
                    (1, 0)
                } else {
                    (0, 0)
                };
                let edges = if edges.0 >= before_len { (0, 0) } else { edges };
                input += gap;
                output += gap;
                let before = input..input + before_len;
                pass.push(
                    before.clone(),
                    output,
                    replacement,
                    edges.0,
                    edges.1,
                    &mut acct,
                )
                .unwrap();
                pushed.push(EditBlock {
                    before: (before.start + edges.0) as Offset..(before.end - edges.1) as Offset,
                    after: (output + edges.0) as Offset
                        ..(output + replacement.len() - edges.1) as Offset,
                });
                input = before.end;
                output += replacement.len();
            }
            let tail = next(3) as usize;
            let pass = pass.finish(input + tail, output + tail).unwrap();
            let edits = pass.edits();

            let mut forward = Vec::new();
            let mut at = edits.first();
            while let Some(block) = edits.get(at) {
                forward.push(block);
                at = edits.next(at);
            }
            assert_eq!(forward, pushed, "round {round}: forward");
            assert_eq!(at, edits.end());

            let mut backward = Vec::new();
            let mut at = edits.end();
            while let Some(prev) = edits.prev(at) {
                backward.push(edits.get(prev).unwrap());
                at = prev;
            }
            backward.reverse();
            assert_eq!(backward, pushed, "round {round}: backward");

            for k in 0..=pushed.len() {
                let found = edits.partition_point(|b| pushed[..k].contains(b));
                assert_eq!(
                    edits.get(found),
                    pushed.get(k).cloned(),
                    "round {round}: search {k}"
                );
            }
        }
    }
}
