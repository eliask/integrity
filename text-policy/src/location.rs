//! Locations, source metadata, backward attribution and surviving marks.

use std::fmt;
use std::ops::Range;

use bounded_unicode::Meter;

use crate::RuleId;
use crate::execution::{StorageAccount, StorageFail, TrackedVec, grow_tracked_vec};

/// Monotonic coordinate offset within a text value (bytes or UTF-16 code units).
pub type Offset = u64;

/// Opaque identifier for a distinct text value (original, decoded, candidate, or output).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(u64);

impl SourceId {
    /// Construct a `SourceId` from a raw numeric identifier.
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Return the underlying raw numeric identifier.
    pub const fn raw(&self) -> u64 {
        self.0
    }
}

/// Coordinate unit used by offsets and spans referencing a source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OffsetUnit {
    Bytes,
    Utf16Units,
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

/// Pipeline stage represented by a source coordinate space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SourceStage {
    Original,
    Decoded,
    Candidate,
    Output,
    RefusedCandidate,
}

/// Metadata describing the encoding, offset unit, and pipeline stage of a [`SourceId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    id: SourceId,
    encoding: SourceEncoding,
    offset_unit: OffsetUnit,
    stage: SourceStage,
}

impl SourceInfo {
    /// Construct metadata for a source coordinate space.
    pub const fn new(
        id: SourceId,
        encoding: SourceEncoding,
        offset_unit: OffsetUnit,
        stage: SourceStage,
    ) -> Self {
        Self {
            id,
            encoding,
            offset_unit,
            stage,
        }
    }

    /// The opaque identifier for this source.
    pub const fn id(&self) -> SourceId {
        self.id
    }

    /// The character encoding of this source.
    pub const fn encoding(&self) -> SourceEncoding {
        self.encoding
    }

    /// The unit counted by offsets and spans in this source.
    pub const fn offset_unit(&self) -> OffsetUnit {
        self.offset_unit
    }

    /// The pipeline stage of this source.
    pub const fn stage(&self) -> SourceStage {
        self.stage
    }
}

const EMPTY_SOURCE_INFO: SourceInfo = SourceInfo::new(
    SourceId::new(0),
    SourceEncoding::Utf8,
    OffsetUnit::Bytes,
    SourceStage::Original,
);

/// Inline fixed-capacity source metadata list (`Copy`, zero heap allocation).
#[derive(Clone, Copy)]
pub(crate) struct SourceList {
    items: [SourceInfo; 4],
    len: u8,
}

impl SourceList {
    pub(crate) const fn from_1(a: SourceInfo) -> Self {
        Self {
            items: [a, EMPTY_SOURCE_INFO, EMPTY_SOURCE_INFO, EMPTY_SOURCE_INFO],
            len: 1,
        }
    }

    pub(crate) const fn from_2(a: SourceInfo, b: SourceInfo) -> Self {
        Self {
            items: [a, b, EMPTY_SOURCE_INFO, EMPTY_SOURCE_INFO],
            len: 2,
        }
    }

    pub(crate) const fn from_3(a: SourceInfo, b: SourceInfo, c: SourceInfo) -> Self {
        Self {
            items: [a, b, c, EMPTY_SOURCE_INFO],
            len: 3,
        }
    }

    pub(crate) fn push(&mut self, info: SourceInfo) {
        if let Some(slot) = self.items.get_mut(usize::from(self.len)) {
            *slot = info;
            self.len += 1;
        }
    }

    pub(crate) fn as_slice(&self) -> &[SourceInfo] {
        let len = usize::from(self.len).min(self.items.len());
        self.items.get(..len).unwrap_or(&[])
    }
}

impl PartialEq for SourceList {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for SourceList {}

impl fmt::Debug for SourceList {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(out)
    }
}

/// Half-open coordinate interval `[start, end)` within one [`SourceId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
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

    /// Whether `start == end`.
    pub const fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Length in the source's [`OffsetUnit`].
    pub const fn len(&self) -> Offset {
        self.end - self.start
    }

    /// Convert to a `Range<usize>` if both bounds fit in `usize`.
    pub fn as_usize_range(&self) -> Option<Range<usize>> {
        let start = usize::try_from(self.start).ok()?;
        let end = usize::try_from(self.end).ok()?;
        Some(start..end)
    }
}

/// Ordered, non-empty collection of strictly disjoint and non-adjacent [`Span`]s in one source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpanSet {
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

    /// The common [`SourceId`] shared by all spans in this set.
    pub fn source(&self) -> SourceId {
        // Non-empty invariant enforced by `SpanSet::new`.
        self.spans.first().map_or(SourceId::new(0), Span::source)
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

/// Cursor affinity at an empty boundary or deletion point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Affinity {
    Left,
    Right,
}

/// Point location in a source with explicit left/right affinity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    source: SourceId,
    offset: Offset,
    affinity: Affinity,
}

impl Anchor {
    /// Construct an anchor at `offset` in `source` with `affinity`.
    pub const fn new(source: SourceId, offset: Offset, affinity: Affinity) -> Self {
        Self {
            source,
            offset,
            affinity,
        }
    }

    /// The source coordinate space containing this anchor.
    pub const fn source(&self) -> SourceId {
        self.source
    }

    /// Offset in the source's [`OffsetUnit`].
    pub const fn offset(&self) -> Offset {
        self.offset
    }

    /// Left or right boundary affinity.
    pub const fn affinity(&self) -> Affinity {
        self.affinity
    }
}

/// Backward provenance attribution from an internal or output range to an original source.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Attribution {
    /// One contiguous source span established by exact correspondence.
    Exact(Span),
    /// Two or more exact, ordered, strictly disjoint and non-adjacent source spans.
    Disjoint(SpanSet),
    /// Conservative interval covering all possible contributors when correspondence was approximate.
    Covering(Span),
    /// Source anchor for text with no original predecessor.
    Inserted(Anchor),
    /// Attribution unavailable (e.g., out-of-bounds or optional reporting resource exhaustion).
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IngressRun {
    decoded_start: Offset,
    original_start: Offset,
    count: Offset,
    decoded_step: Offset,
    original_step: Offset,
}

impl IngressRun {
    const fn decoded_end(&self) -> Offset {
        self.decoded_start + self.count * self.decoded_step
    }
}

/// Error returned when incrementally constructing an [`IngressMap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub(crate) enum IngressMapBuildError {
    InvalidStep,
    Overflow,
}

/// Incremental, fallible run builder for [`IngressMap`].
#[derive(Clone, Debug)]
pub(crate) struct IngressMapBuilder {
    original: SourceInfo,
    decoded: SourceInfo,
    original_len: Offset,
    decoded_len: Offset,
    signature_len: Offset,
    runs: Vec<IngressRun>,
    requested_runs_cap: usize,
}

impl IngressMapBuilder {
    pub(crate) fn try_push_scalar_tracked(
        &mut self,
        decoded_step: Offset,
        original_step: Offset,
        storage: Option<&mut StorageAccount>,
    ) -> Result<(), IngressTrackFail> {
        if decoded_step == 0 || original_step == 0 {
            return Err(IngressTrackFail::Build(IngressMapBuildError::InvalidStep));
        }
        if self.original.encoding() == SourceEncoding::Utf8 && decoded_step != original_step {
            return Err(IngressTrackFail::Build(IngressMapBuildError::InvalidStep));
        }
        let next_dec = self
            .decoded_len
            .checked_add(decoded_step)
            .ok_or(IngressTrackFail::Build(IngressMapBuildError::Overflow))?;
        let next_orig = self
            .original_len
            .checked_add(original_step)
            .ok_or(IngressTrackFail::Build(IngressMapBuildError::Overflow))?;

        if self.original.encoding() != SourceEncoding::Utf8 {
            if let Some(last) = self.runs.last_mut()
                && last.decoded_step == decoded_step
                && last.original_step == original_step
            {
                last.count = last
                    .count
                    .checked_add(1)
                    .ok_or(IngressTrackFail::Build(IngressMapBuildError::Overflow))?;
            } else {
                let needed = self
                    .runs
                    .len()
                    .checked_add(1)
                    .ok_or(IngressTrackFail::Build(IngressMapBuildError::Overflow))?;
                if needed > self.requested_runs_cap {
                    grow_tracked_vec(
                        &mut self.runs,
                        &mut self.requested_runs_cap,
                        needed,
                        true,
                        storage,
                    )
                    .map_err(IngressTrackFail::Storage)?;
                }
                self.runs.push(IngressRun {
                    decoded_start: self.decoded_len,
                    original_start: self.original_len,
                    count: 1,
                    decoded_step,
                    original_step,
                });
            }
        }

        self.decoded_len = next_dec;
        self.original_len = next_orig;
        Ok(())
    }

    /// Finalize the incremental correspondence into an [`IngressMap`].
    pub(crate) fn finish(self) -> IngressMap {
        IngressMap {
            original: self.original,
            decoded: self.decoded,
            original_len: self.original_len,
            decoded_len: self.decoded_len,
            signature_len: self.signature_len,
            runs: self.runs,
        }
    }
}

pub(crate) enum IngressTrackFail {
    Build(IngressMapBuildError),
    Storage(StorageFail),
}

/// Scalar-aligned correspondence between an original encoded source and decoded UTF-8 text.
#[derive(Clone, Debug)]
pub(crate) struct IngressMap {
    original: SourceInfo,
    decoded: SourceInfo,
    original_len: Offset,
    decoded_len: Offset,
    signature_len: Offset,
    runs: Vec<IngressRun>,
}

impl PartialEq for IngressMap {
    fn eq(&self, other: &Self) -> bool {
        self.original == other.original
            && self.decoded == other.decoded
            && self.original_len == other.original_len
            && self.decoded_len == other.decoded_len
            && self.signature_len == other.signature_len
            && self.runs == other.runs
    }
}

impl Eq for IngressMap {}

impl IngressMap {
    pub(crate) fn try_clone_tracked(
        &self,
        storage: Option<&mut StorageAccount>,
    ) -> Result<Self, StorageFail> {
        let mut runs = Vec::new();
        let mut requested_runs_cap = 0usize;
        if !self.runs.is_empty() {
            grow_tracked_vec(
                &mut runs,
                &mut requested_runs_cap,
                self.runs.len(),
                false,
                storage,
            )?;
            runs.extend_from_slice(&self.runs);
        }
        Ok(Self {
            original: self.original,
            decoded: self.decoded,
            original_len: self.original_len,
            decoded_len: self.decoded_len,
            signature_len: self.signature_len,
            runs,
        })
    }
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
            runs: Vec::new(),
        })
    }

    /// Start an incremental [`IngressMapBuilder`] for validated source metadata.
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
        match (original.encoding(), original.offset_unit()) {
            (SourceEncoding::Utf8, OffsetUnit::Bytes)
            | (SourceEncoding::Utf16Le, OffsetUnit::Bytes)
            | (SourceEncoding::Utf16Be, OffsetUnit::Bytes)
            | (SourceEncoding::Utf16Native, OffsetUnit::Utf16Units) => {}
            _ => return None,
        }
        Some(IngressMapBuilder {
            original,
            decoded,
            original_len: signature_len,
            decoded_len: 0,
            signature_len,
            runs: Vec::new(),
            requested_runs_cap: 0,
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
        if self.runs.is_empty() {
            return Some((offset.checked_add(self.signature_len)?, false));
        }
        if offset == 0 {
            return Some((self.signature_len, false));
        }
        if offset == self.decoded_len {
            return Some((self.original_len, false));
        }
        let idx = self.runs.partition_point(|run| run.decoded_end() <= offset);
        let run = self.runs.get(idx)?;
        let rel = offset - run.decoded_start;
        let q = rel / run.decoded_step;
        let rem = rel % run.decoded_step;
        if rem == 0 {
            Some((run.original_start + q * run.original_step, false))
        } else {
            let scalar_idx = if is_end { q + 1 } else { q };
            Some((run.original_start + scalar_idx * run.original_step, true))
        }
    }

    fn map_decoded_range_backward(&self, start: Offset, end: Offset) -> Option<(Span, bool)> {
        if start > end || end > self.decoded_len {
            return None;
        }
        let (orig_start, approx_start) = self.map_decoded_offset_backward(start, false)?;
        let (orig_end, approx_end) = self.map_decoded_offset_backward(end, true)?;
        let span = Span::new(self.original.id(), orig_start, orig_end)?;
        Some((span, approx_start || approx_end))
    }

    fn map_decoded_anchor_backward(&self, offset: Offset, affinity: Affinity) -> Option<Anchor> {
        let (orig_offset, approx) = self.map_decoded_offset_backward(offset, false)?;
        if approx {
            return None;
        }
        Some(Anchor::new(self.original.id(), orig_offset, affinity))
    }
}

/// Elementary correspondence entry within one repair pass.
///
/// For non-NFC edits, `record_before == before` and `record_after == after`.
/// For NFC segments, `record_before` / `record_after` cover the full segment
/// (retained in the coalesced record and its mark), while `before` / `after`
/// cover only the inner changed block after stripping maximal common scalar
/// prefix and suffix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditBlock {
    record_before: Range<Offset>,
    record_after: Range<Offset>,
    before: Range<Offset>,
    after: Range<Offset>,
}

impl EditBlock {
    /// Construct an elementary edit block where the entire edit range is changed.
    pub(crate) fn new(before: Range<Offset>, after: Range<Offset>) -> Option<Self> {
        if before.start > before.end || after.start > after.end {
            return None;
        }
        Some(Self {
            record_before: before.clone(),
            record_after: after.clone(),
            before,
            after,
        })
    }

    pub(crate) fn nfc_with_edges(
        record_before: Range<Offset>,
        record_after: Range<Offset>,
        prefix: Offset,
        suffix: Offset,
    ) -> Option<Self> {
        let before_start = record_before.start.checked_add(prefix)?;
        let before_end = record_before.end.checked_sub(suffix)?;
        let after_start = record_after.start.checked_add(prefix)?;
        let after_end = record_after.end.checked_sub(suffix)?;
        if before_start > before_end || after_start > after_end {
            return None;
        }
        Some(Self {
            record_before,
            record_after,
            before: before_start..before_end,
            after: after_start..after_end,
        })
    }

    /// Pass-input range included in the coalesced repair record.
    pub(crate) fn record_before(&self) -> Range<Offset> {
        self.record_before.clone()
    }

    /// Pass-output range marked by the coalesced repair record.
    pub(crate) fn record_after(&self) -> Range<Offset> {
        self.record_after.clone()
    }

    /// Inner changed block in pass-input coordinates.
    pub(crate) fn before(&self) -> Range<Offset> {
        self.before.clone()
    }

    /// Inner changed block in pass-output coordinates.
    pub(crate) fn after(&self) -> Range<Offset> {
        self.after.clone()
    }
}

/// Elementary correspondence for a single repair pass against its immutable pass input.
#[derive(Clone, Debug)]
pub(crate) struct EditPass {
    rule: RuleId,
    input_len: Offset,
    output_len: Offset,
    edits: Vec<EditBlock>,
    requested_edits_cap: usize,
}

impl PartialEq for EditPass {
    fn eq(&self, other: &Self) -> bool {
        self.rule == other.rule
            && self.input_len == other.input_len
            && self.output_len == other.output_len
            && self.edits == other.edits
    }
}

impl Eq for EditPass {}

impl EditPass {
    pub(crate) fn try_new_with_cap(
        rule: RuleId,
        input_len: Offset,
        output_len: Offset,
        edits: Vec<EditBlock>,
        requested_edits_cap: usize,
    ) -> Result<Self, (Vec<EditBlock>, usize)> {
        let mut prev_rec_in_end = 0;
        let mut prev_rec_out_end = 0;
        let mut prev_in_end = 0;
        let mut prev_out_end = 0;

        for edit in &edits {
            if edit.record_before.start > edit.before.start
                || edit.before.start > edit.before.end
                || edit.before.end > edit.record_before.end
                || edit.record_before.end > input_len
            {
                return Err((edits, requested_edits_cap));
            }
            if edit.record_after.start > edit.after.start
                || edit.after.start > edit.after.end
                || edit.after.end > edit.record_after.end
                || edit.record_after.end > output_len
            {
                return Err((edits, requested_edits_cap));
            }
            let prefix_in = edit.before.start - edit.record_before.start;
            let prefix_out = edit.after.start - edit.record_after.start;
            let suffix_in = edit.record_before.end - edit.before.end;
            let suffix_out = edit.record_after.end - edit.after.end;
            if prefix_in != prefix_out || suffix_in != suffix_out {
                return Err((edits, requested_edits_cap));
            }
            if edit.record_before.start < prev_rec_in_end
                || edit.record_after.start < prev_rec_out_end
            {
                return Err((edits, requested_edits_cap));
            }
            let Some(gap_in) = edit.before.start.checked_sub(prev_in_end) else {
                return Err((edits, requested_edits_cap));
            };
            let Some(gap_out) = edit.after.start.checked_sub(prev_out_end) else {
                return Err((edits, requested_edits_cap));
            };
            if gap_in != gap_out {
                return Err((edits, requested_edits_cap));
            }
            prev_rec_in_end = edit.record_before.end;
            prev_rec_out_end = edit.record_after.end;
            prev_in_end = edit.before.end;
            prev_out_end = edit.after.end;
        }

        let Some(tail_in) = input_len.checked_sub(prev_in_end) else {
            return Err((edits, requested_edits_cap));
        };
        let Some(tail_out) = output_len.checked_sub(prev_out_end) else {
            return Err((edits, requested_edits_cap));
        };
        if tail_in != tail_out {
            return Err((edits, requested_edits_cap));
        }

        Ok(Self {
            rule,
            input_len,
            output_len,
            edits,
            requested_edits_cap,
        })
    }

    pub(crate) fn into_parts(self) -> (Vec<EditBlock>, usize) {
        (self.edits, self.requested_edits_cap)
    }

    pub(crate) fn try_clone_tracked(
        &self,
        storage: Option<&mut StorageAccount>,
    ) -> Result<Self, StorageFail> {
        let mut edits = Vec::new();
        let mut requested_edits_cap = 0usize;
        if !self.edits.is_empty() {
            grow_tracked_vec(
                &mut edits,
                &mut requested_edits_cap,
                self.edits.len(),
                false,
                storage,
            )?;
            edits.extend_from_slice(&self.edits);
        }
        Ok(Self {
            rule: self.rule,
            input_len: self.input_len,
            output_len: self.output_len,
            edits,
            requested_edits_cap,
        })
    }

    /// The rule identifying this pass.
    pub(crate) const fn rule(&self) -> RuleId {
        self.rule
    }

    /// Pass input byte length.
    pub(crate) const fn input_len(&self) -> Offset {
        self.input_len
    }

    /// Pass output byte length.
    pub(crate) const fn output_len(&self) -> Offset {
        self.output_len
    }

    /// Elementary correspondence blocks in ascending order.
    pub(crate) fn edits(&self) -> &[EditBlock] {
        &self.edits
    }
}

/// Multi-pass elementary correspondence map, separate from coalesced repair ledgers.
#[derive(Clone, Debug)]
pub(crate) struct EditMap {
    ingress: IngressMap,
    output: SourceInfo,
    passes: Vec<EditPass>,
    requested_passes_cap: usize,
}

impl PartialEq for EditMap {
    fn eq(&self, other: &Self) -> bool {
        self.ingress == other.ingress && self.output == other.output && self.passes == other.passes
    }
}

impl Eq for EditMap {}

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
            requested_passes_cap: 0,
        })
    }

    pub(crate) fn try_push_pass_tracked(
        &mut self,
        pass: EditPass,
        storage: Option<&mut StorageAccount>,
    ) -> Result<bool, StorageFail> {
        if pass.input_len() != self.output_len() {
            return Ok(false);
        }
        let needed = self
            .passes
            .len()
            .checked_add(1)
            .ok_or(StorageFail::WorkingStorage)?;
        if needed > self.requested_passes_cap {
            grow_tracked_vec(
                &mut self.passes,
                &mut self.requested_passes_cap,
                needed,
                true,
                storage,
            )?;
        }
        self.passes.push(pass);
        Ok(true)
    }

    pub(crate) fn try_clone_tracked(
        &self,
        mut storage: Option<&mut StorageAccount>,
    ) -> Result<Self, StorageFail> {
        let ingress = self.ingress.try_clone_tracked(storage.as_deref_mut())?;
        let mut passes = Vec::new();
        let mut requested_passes_cap = 0usize;
        if !self.passes.is_empty() {
            grow_tracked_vec(
                &mut passes,
                &mut requested_passes_cap,
                self.passes.len(),
                false,
                storage.as_deref_mut(),
            )?;
            for pass in &self.passes {
                passes.push(pass.try_clone_tracked(storage.as_deref_mut())?);
            }
        }
        Ok(Self {
            ingress,
            output: self.output,
            passes,
            requested_passes_cap,
        })
    }

    /// Ingress correspondence between original and decoded sources.
    pub(crate) const fn ingress(&self) -> &IngressMap {
        &self.ingress
    }

    /// Original source metadata.
    pub(crate) const fn original_source(&self) -> &SourceInfo {
        self.ingress.original()
    }

    /// Byte length of the final output text after all appended passes.
    pub(crate) fn output_len(&self) -> Offset {
        self.passes
            .last()
            .map_or(self.ingress.decoded_len(), EditPass::output_len)
    }

    /// Passes recorded in this correspondence map.
    pub(crate) fn passes(&self) -> &[EditPass] {
        &self.passes
    }

    /// Attribute a half-open byte range `[start, end)` in decoded coordinates to the original source.
    pub(crate) fn attribute_decoded_range(&self, start: Offset, end: Offset) -> Attribution {
        self.attribute_pass_range(0, start, end)
    }

    pub(crate) fn attribute_output_range_tracked<M: Meter + ?Sized>(
        &self,
        start: Offset,
        end: Offset,
        accounting: &mut M,
        storage: Option<&mut StorageAccount>,
    ) -> Result<Attribution, SpanComputeError<M::Error>> {
        self.try_attribute_pass_range_tracked(self.passes.len(), start, end, accounting, storage)
    }

    /// Attribute a half-open UTF-8 byte range `[start, end)` in the input to `pass_index`
    /// (`0` = decoded input, `passes().len()` = final output) back to the original source.
    pub(crate) fn attribute_pass_range(
        &self,
        pass_index: usize,
        start: Offset,
        end: Offset,
    ) -> Attribution {
        self.try_attribute_pass_range(pass_index, start, end, &mut NoopMeter)
            .unwrap_or(Attribution::Unavailable)
    }

    pub(crate) fn try_attribute_pass_range<M: Meter + ?Sized>(
        &self,
        pass_index: usize,
        start: Offset,
        end: Offset,
        accounting: &mut M,
    ) -> Result<Attribution, SpanComputeError<M::Error>> {
        self.try_attribute_pass_range_tracked(pass_index, start, end, accounting, None)
    }

    pub(crate) fn try_attribute_pass_range_tracked<M: Meter + ?Sized>(
        &self,
        pass_index: usize,
        start: Offset,
        end: Offset,
        accounting: &mut M,
        mut storage: Option<&mut StorageAccount>,
    ) -> Result<Attribution, SpanComputeError<M::Error>> {
        match self.try_attribute_pass_range_raw_tracked(
            pass_index,
            start,
            end,
            accounting,
            storage.as_deref_mut(),
        )? {
            AttributedOutcome::Exact(span) => Ok(Attribution::Exact(span)),
            AttributedOutcome::Covering(span) => Ok(Attribution::Covering(span)),
            AttributedOutcome::Disjoint(mut spans) => {
                if let Some(set) = SpanSet::new(std::mem::take(&mut spans.inner)) {
                    let _ = spans.requested_cap;
                    Ok(Attribution::Disjoint(set))
                } else {
                    spans.release(storage);
                    Ok(Attribution::Unavailable)
                }
            }
            AttributedOutcome::Inserted(anchor) => Ok(Attribution::Inserted(anchor)),
            AttributedOutcome::Unavailable => Ok(Attribution::Unavailable),
        }
    }

    pub(crate) fn try_attribute_pass_range_raw_tracked<M: Meter + ?Sized>(
        &self,
        pass_index: usize,
        start: Offset,
        end: Offset,
        accounting: &mut M,
        mut storage: Option<&mut StorageAccount>,
    ) -> Result<AttributedOutcome, SpanComputeError<M::Error>> {
        let mut scratch = CoalescedScratch::new();
        let res = self.try_attribute_pass_range_raw_with_scratch(
            pass_index,
            start,
            end,
            accounting,
            storage.as_deref_mut(),
            &mut scratch,
        );
        scratch.release(storage);
        res
    }

    fn try_attribute_pass_range_raw_with_scratch<M: Meter + ?Sized>(
        &self,
        pass_index: usize,
        start: Offset,
        end: Offset,
        accounting: &mut M,
        mut storage: Option<&mut StorageAccount>,
        scratch: &mut CoalescedScratch,
    ) -> Result<AttributedOutcome, SpanComputeError<M::Error>> {
        let Some(stage_len) = self.stage_len(pass_index) else {
            return Ok(AttributedOutcome::Unavailable);
        };
        if start > end || end > stage_len {
            return Ok(AttributedOutcome::Unavailable);
        }
        let Some(earlier_passes) = self.passes.get(..pass_index) else {
            return Ok(AttributedOutcome::Unavailable);
        };

        if start == end {
            return Ok(
                match self.try_attribute_empty_range(earlier_passes, start, accounting)? {
                    Attribution::Exact(span) => AttributedOutcome::Exact(span),
                    Attribution::Covering(span) => AttributedOutcome::Covering(span),
                    Attribution::Inserted(anchor) => AttributedOutcome::Inserted(anchor),
                    Attribution::Unavailable | Attribution::Disjoint(_) => {
                        AttributedOutcome::Unavailable
                    }
                },
            );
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
        let mut inserted_anchor: Option<(usize, Offset)> = None;

        for (idx, pass) in earlier_passes.iter().enumerate().rev() {
            accounting.charge(1).map_err(SpanComputeError::Meter)?;
            scratch.next_ranges.inner.clear();
            for q in scratch.ranges.as_slice().iter().copied() {
                try_walk_range_backward_tracked(
                    pass,
                    q,
                    idx,
                    &mut scratch.next_ranges,
                    &mut approximate,
                    &mut inserted_anchor,
                    accounting,
                    storage.as_deref_mut(),
                )?;
            }
            merge_sorted_intervals(&mut scratch.next_ranges.inner);
            std::mem::swap(&mut scratch.ranges, &mut scratch.next_ranges);
        }

        if scratch.ranges.as_slice().is_empty() {
            if let Some((pass_idx, offset)) = inserted_anchor
                && let Some(anchor) = self.attribute_pass_anchor(pass_idx, offset, Affinity::Left)
            {
                Ok(AttributedOutcome::Inserted(anchor))
            } else {
                Ok(AttributedOutcome::Unavailable)
            }
        } else {
            self.try_finalize_attribution(
                scratch.ranges.as_slice(),
                approximate,
                storage,
                &mut scratch.spans,
            )
        }
    }

    /// Attribute an empty point at `offset` with `affinity` in the input to `pass_index`
    /// (`0` = decoded input, `passes().len()` = final output) back to the original source.
    ///
    /// At a deletion boundary, `Affinity::Left` maps to the start of the deleted text and
    /// `Affinity::Right` maps to its end; collapsed adjacent deletions use the outermost edges.
    /// Returns `None` if out of bounds or strictly inside a changed interior block.
    pub(crate) fn attribute_pass_anchor(
        &self,
        pass_index: usize,
        offset: Offset,
        affinity: Affinity,
    ) -> Option<Anchor> {
        let stage_len = self.stage_len(pass_index)?;
        if offset > stage_len {
            return None;
        }
        let earlier_passes = self.passes.get(..pass_index)?;
        let mut cur_offset = offset;
        for pass in earlier_passes.iter().rev() {
            cur_offset = map_anchor_backward_step(pass, cur_offset, affinity)?;
        }
        self.ingress
            .map_decoded_anchor_backward(cur_offset, affinity)
    }

    pub(crate) fn count_coalesced_records(&self) -> usize {
        let mut count = 0usize;
        for pass in &self.passes {
            count = count.saturating_add(count_coalesced_runs(pass.edits()));
        }
        count
    }

    pub(crate) fn visit_coalesced_spans_tracked<M: Meter + ?Sized>(
        &self,
        accounting: &mut M,
        mut storage: Option<&mut StorageAccount>,
        mut visitor: impl FnMut(
            usize,
            RuleId,
            Range<Offset>,
            Range<Offset>,
            Attribution,
            Option<Span>,
            &mut M,
            Option<&mut StorageAccount>,
        ) -> Result<(), SpanComputeError<M::Error>>,
    ) -> Result<(), SpanComputeError<M::Error>> {
        let mut scratch = CoalescedScratch::new();
        for (pass_index, pass) in self.passes.iter().enumerate() {
            if let Err(err) = accounting.charge(1) {
                scratch.release(storage);
                return Err(SpanComputeError::Meter(err));
            }
            let mut cursor = 0usize;
            let edits = pass.edits();
            while let Some(first) = edits.get(cursor) {
                if let Err(err) = accounting.charge(1) {
                    scratch.release(storage);
                    return Err(SpanComputeError::Meter(err));
                }
                let in_start = first.record_before.start;
                let out_start = first.record_after.start;
                let mut in_end = first.record_before.end;
                let mut out_end = first.record_after.end;
                cursor += 1;

                while let Some(next) = edits.get(cursor) {
                    if next.record_before.start != in_end {
                        break;
                    }
                    if let Err(err) = accounting.charge(1) {
                        scratch.release(storage);
                        return Err(SpanComputeError::Meter(err));
                    }
                    in_end = next.record_before.end;
                    out_end = next.record_after.end;
                    cursor += 1;
                }

                let raw_attr = match self.try_attribute_pass_range_raw_with_scratch(
                    pass_index,
                    in_start,
                    in_end,
                    accounting,
                    storage.as_deref_mut(),
                    &mut scratch,
                ) {
                    Ok(raw) => raw,
                    Err(err) => {
                        scratch.release(storage);
                        return Err(err);
                    }
                };
                let attribution = match raw_attr {
                    AttributedOutcome::Exact(span) => Attribution::Exact(span),
                    AttributedOutcome::Covering(span) => Attribution::Covering(span),
                    AttributedOutcome::Disjoint(mut spans) => {
                        if let Some(set) = SpanSet::new(std::mem::take(&mut spans.inner)) {
                            let _ = spans.requested_cap;
                            Attribution::Disjoint(set)
                        } else {
                            spans.release(storage.as_deref_mut());
                            Attribution::Unavailable
                        }
                    }
                    AttributedOutcome::Inserted(anchor) => Attribution::Inserted(anchor),
                    AttributedOutcome::Unavailable => Attribution::Unavailable,
                };
                let surviving = match self.try_surviving_span_with_scratch(
                    pass_index,
                    out_start,
                    out_end,
                    accounting,
                    storage.as_deref_mut(),
                    &mut scratch,
                ) {
                    Ok(span) => span,
                    Err(err) => {
                        scratch.release(storage);
                        return Err(err);
                    }
                };
                if let Err(err) = visitor(
                    pass_index,
                    pass.rule(),
                    in_start..in_end,
                    out_start..out_end,
                    attribution,
                    surviving,
                    accounting,
                    storage.as_deref_mut(),
                ) {
                    scratch.release(storage);
                    return Err(err);
                }
            }
        }
        scratch.release(storage);
        Ok(())
    }

    fn try_surviving_span_with_scratch<M: Meter + ?Sized>(
        &self,
        pass_index: usize,
        out_start: Offset,
        out_end: Offset,
        accounting: &mut M,
        mut storage: Option<&mut StorageAccount>,
        scratch: &mut CoalescedScratch,
    ) -> Result<Option<Span>, SpanComputeError<M::Error>> {
        let Some(pass) = self.passes.get(pass_index) else {
            return Ok(None);
        };
        if out_start >= out_end || out_end > pass.output_len() {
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
            accounting.charge(1).map_err(SpanComputeError::Meter)?;
            scratch.next_ranges.inner.clear();
            for mark in scratch.ranges.as_slice().iter().copied() {
                try_propagate_mark_forward_tracked(
                    later,
                    mark,
                    &mut scratch.next_ranges,
                    accounting,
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
                .map(EditPass::output_len)
        }
    }

    fn try_attribute_empty_range<M: Meter + ?Sized>(
        &self,
        earlier_passes: &[EditPass],
        offset: Offset,
        accounting: &mut M,
    ) -> Result<Attribution, SpanComputeError<M::Error>> {
        let mut cur_start = offset;
        let mut cur_end = offset;
        let mut approximate = false;

        for (idx, pass) in earlier_passes.iter().enumerate().rev() {
            accounting.charge(1).map_err(SpanComputeError::Meter)?;
            if cur_start != cur_end {
                let Some(next_start) = map_widened_bound(pass, cur_start, Affinity::Left) else {
                    return Ok(Attribution::Unavailable);
                };
                let Some(next_end) = map_widened_bound(pass, cur_end, Affinity::Right) else {
                    return Ok(Attribution::Unavailable);
                };
                if next_start == next_end {
                    return Ok(self
                        .attribute_pass_anchor(idx, next_start, Affinity::Left)
                        .map_or(Attribution::Unavailable, Attribution::Inserted));
                }
                cur_start = next_start;
                cur_end = next_end;
                continue;
            }

            let Some(inside) = pass
                .edits
                .iter()
                .find(|b| b.after.start < cur_start && cur_start < b.after.end)
            else {
                // Check if `cur_start` sits at one or more collapsed deletions in this pass.
                let left_idx = pass.edits.partition_point(|b| {
                    b.after.end < cur_start || (b.after.end == cur_start && !b.after.is_empty())
                });
                let right_idx = pass.edits.partition_point(|b| {
                    b.after.start < cur_start || (b.after.start == cur_start && b.after.is_empty())
                });
                if left_idx < right_idx
                    && let (Some(first), Some(last)) = (
                        pass.edits.get(left_idx),
                        pass.edits.get(right_idx.saturating_sub(1)),
                    )
                {
                    cur_start = first.before.start;
                    cur_end = last.before.end;
                    approximate = true;
                    continue;
                }
                let prev = left_idx.checked_sub(1).and_then(|i| pass.edits.get(i));
                let mapped = prev.map_or(cur_start, |b| b.before.end + (cur_start - b.after.end));
                cur_start = mapped;
                cur_end = mapped;
                continue;
            };

            if inside.before.is_empty() {
                return Ok(self
                    .attribute_pass_anchor(idx, inside.before.start, Affinity::Left)
                    .map_or(Attribution::Unavailable, Attribution::Inserted));
            }
            cur_start = inside.before.start;
            cur_end = inside.before.end;
            approximate = true;
        }

        let Some((span, ingress_approx)) =
            self.ingress.map_decoded_range_backward(cur_start, cur_end)
        else {
            return Ok(Attribution::Unavailable);
        };
        Ok(if approximate || ingress_approx {
            Attribution::Covering(span)
        } else {
            Attribution::Exact(span)
        })
    }

    fn try_finalize_attribution<E>(
        &self,
        ranges: &[Interval],
        approximate: bool,
        storage: Option<&mut StorageAccount>,
        scratch_spans: &mut TrackedVec<Span>,
    ) -> Result<AttributedOutcome, SpanComputeError<E>> {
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
                StorageFail::WorkingStorage => SpanComputeError::WorkingStorage,
                StorageFail::AllocationFailed => SpanComputeError::AllocationFailed,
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
    Inserted(Anchor),
    Unavailable,
}

pub(crate) enum SpanComputeError<E> {
    Meter(E),
    AllocationFailed,
    WorkingStorage,
}

pub(crate) fn count_coalesced_runs(edits: &[EditBlock]) -> usize {
    let mut count = 0usize;
    let mut cursor = 0usize;
    while let Some(first) = edits.get(cursor) {
        count = count.saturating_add(1);
        let mut in_end = first.record_before.end;
        cursor += 1;
        while let Some(next) = edits.get(cursor) {
            if next.record_before.start != in_end {
                break;
            }
            in_end = next.record_before.end;
            cursor += 1;
        }
    }
    count
}

struct NoopMeter;

impl Meter for NoopMeter {
    type Error = std::convert::Infallible;

    fn charge(&mut self, _units: u64) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn tracked_push<T, E>(
    values: &mut TrackedVec<T>,
    value: T,
    storage: Option<&mut StorageAccount>,
) -> Result<(), SpanComputeError<E>> {
    values.try_push(value, storage).map_err(|sf| match sf {
        StorageFail::WorkingStorage => SpanComputeError::WorkingStorage,
        StorageFail::AllocationFailed => SpanComputeError::AllocationFailed,
    })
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
fn try_walk_range_backward_tracked<M: Meter + ?Sized>(
    pass: &EditPass,
    q: Interval,
    pass_idx: usize,
    out: &mut TrackedVec<Interval>,
    approximate: &mut bool,
    inserted_anchor: &mut Option<(usize, Offset)>,
    accounting: &mut M,
    mut storage: Option<&mut StorageAccount>,
) -> Result<(), SpanComputeError<M::Error>> {
    let mut i = pass.edits.partition_point(|b| b.after.end <= q.start);
    let prev = i.checked_sub(1).and_then(|idx| pass.edits.get(idx));
    let mut prev_before_end = prev.map_or(0, |b| b.before.end);
    let mut prev_after_end = prev.map_or(0, |b| b.after.end);
    let mut cursor_out = q.start;

    while let Some(b) = pass.edits.get(i) {
        if b.after.start >= q.end {
            break;
        }
        accounting.charge(1).map_err(SpanComputeError::Meter)?;
        if cursor_out < b.after.start {
            let in_start = prev_before_end + (cursor_out - prev_after_end);
            let in_end = in_start + (b.after.start - cursor_out);
            tracked_push(out, Interval::new(in_start, in_end), storage.as_deref_mut())?;
            cursor_out = b.after.start;
        }
        if !b.after.is_empty() {
            let full_block = q.start <= b.after.start && b.after.end <= q.end;
            if !full_block {
                *approximate = true;
            }
            if b.before.is_empty() {
                if inserted_anchor.is_none() {
                    *inserted_anchor = Some((pass_idx, b.before.start));
                }
            } else {
                tracked_push(
                    out,
                    Interval::new(b.before.start, b.before.end),
                    storage.as_deref_mut(),
                )?;
            }
            cursor_out = b.after.end.min(q.end);
        }
        prev_before_end = b.before.end;
        prev_after_end = b.after.end;
        i += 1;
    }

    if cursor_out < q.end {
        let in_start = prev_before_end + (cursor_out - prev_after_end);
        let in_end = in_start + (q.end - cursor_out);
        tracked_push(out, Interval::new(in_start, in_end), storage)?;
    }
    Ok(())
}

fn map_anchor_backward_step(pass: &EditPass, offset: Offset, affinity: Affinity) -> Option<Offset> {
    match affinity {
        Affinity::Left => {
            let idx = pass.edits.partition_point(|b| {
                b.after.end < offset || (b.after.end == offset && !b.after.is_empty())
            });
            if let Some(next) = pass.edits.get(idx) {
                if next.after.start < offset {
                    return None;
                }
                if next.after.start == offset {
                    return Some(next.before.start);
                }
            }
            let prev = idx.checked_sub(1).and_then(|i| pass.edits.get(i));
            Some(prev.map_or(offset, |b| b.before.end + (offset - b.after.end)))
        }
        Affinity::Right => {
            let idx = pass.edits.partition_point(|b| {
                b.after.start < offset || (b.after.start == offset && b.after.is_empty())
            });
            let prev = idx.checked_sub(1).and_then(|i| pass.edits.get(i));
            if let Some(prev) = prev {
                if prev.after.end > offset {
                    return None;
                }
                return Some(prev.before.end + (offset - prev.after.end));
            }
            Some(offset)
        }
    }
}

fn map_widened_bound(pass: &EditPass, offset: Offset, affinity: Affinity) -> Option<Offset> {
    if let Some(mapped) = map_anchor_backward_step(pass, offset, affinity) {
        return Some(mapped);
    }
    let block = pass
        .edits
        .iter()
        .find(|b| b.after.start < offset && offset < b.after.end)?;
    Some(match affinity {
        Affinity::Left => block.before.start,
        Affinity::Right => block.before.end,
    })
}

fn try_propagate_mark_forward_tracked<M: Meter + ?Sized>(
    pass: &EditPass,
    mark: Interval,
    out: &mut TrackedVec<Interval>,
    accounting: &mut M,
    mut storage: Option<&mut StorageAccount>,
) -> Result<(), SpanComputeError<M::Error>> {
    let mut i = pass.edits.partition_point(|b| b.before.end <= mark.start);
    let prev = i.checked_sub(1).and_then(|idx| pass.edits.get(idx));
    let mut prev_before_end = prev.map_or(0, |b| b.before.end);
    let mut prev_after_end = prev.map_or(0, |b| b.after.end);
    let mut cursor = mark.start;

    while let Some(b) = pass.edits.get(i) {
        if b.before.start >= mark.end {
            break;
        }
        accounting.charge(1).map_err(SpanComputeError::Meter)?;
        if cursor < b.before.start {
            let out_start = prev_after_end + (cursor - prev_before_end);
            let out_end = out_start + (b.before.start - cursor);
            tracked_push(
                out,
                Interval::new(out_start, out_end),
                storage.as_deref_mut(),
            )?;
        }
        cursor = cursor.max(b.before.end).min(mark.end);
        prev_before_end = b.before.end;
        prev_after_end = b.after.end;
        i += 1;
    }

    if cursor < mark.end {
        let out_start = prev_after_end + (cursor - prev_before_end);
        let out_end = out_start + (mark.end - cursor);
        tracked_push(out, Interval::new(out_start, out_end), storage)?;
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
