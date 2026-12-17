use std::{
    ops::Range,
    str::{CharIndices, Chars},
};

use crate::Edition;
use bounded_unicode::grapheme;

use crate::accounting::{Accounting, MatchControl, require_output_bytes};
use crate::execution::{StorageAccount, TrackedString, grow_tracked_string};
use crate::location::{EditBlock, EditPass};
use crate::matchers::context::{is_horizontal_whitespace, is_line_break};
use crate::matchers::{self, Event, Matcher, Replacement};
use crate::{Exhaustion, Offset, RepairRecord, RuleId};

const INLINE_REPEAT_CAP: usize = 64;
const NEWLINES_64: &str = "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n";
const SPACES_64: &str = "                                                                ";
const HYPHENS_64: &str = "----------------------------------------------------------------";

const _: () = assert!(
    NEWLINES_64.len() == INLINE_REPEAT_CAP
        && SPACES_64.len() == INLINE_REPEAT_CAP
        && HYPHENS_64.len() == INLINE_REPEAT_CAP
);

pub(crate) enum PassReplacements {
    Empty,
    RepeatedByte { byte: u8, buf: TrackedString },
    Arena { buf: TrackedString },
}

/// A run of up to [`INLINE_REPEAT_CAP`] copies of `byte` that needs no storage, for the bytes
/// that repairs repeat.
const fn inline_run(byte: u8) -> Option<&'static str> {
    match byte {
        b'\n' => Some(NEWLINES_64),
        b' ' => Some(SPACES_64),
        b'-' => Some(HYPHENS_64),
        _ => None,
    }
}

impl PassReplacements {
    pub(crate) fn slice_for_len(&self, cursor: &mut usize, len: usize) -> Option<&str> {
        match self {
            Self::Empty => (len == 0).then_some(""),
            Self::RepeatedByte { byte, buf } => {
                if len <= INLINE_REPEAT_CAP {
                    inline_run(*byte)?.get(..len)
                } else {
                    buf.as_str().get(..len)
                }
            }
            Self::Arena { buf } => {
                let start = *cursor;
                let end = start.checked_add(len)?;
                let slice = buf.as_str().get(start..end)?;
                *cursor = end;
                Some(slice)
            }
        }
    }

    pub(crate) fn release(&mut self, storage: Option<&mut StorageAccount>) {
        match self {
            Self::Empty => {}
            Self::RepeatedByte { buf, .. } | Self::Arena { buf } => buf.release(storage),
        }
    }
}

pub(crate) struct ConflictSources {
    pub(crate) vec: Vec<Range<Offset>>,
    pub(crate) cap: usize,
}

impl ConflictSources {
    const fn new() -> Self {
        Self {
            vec: Vec::new(),
            cap: 0,
        }
    }

    fn push(&mut self, range: Range<Offset>, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        acct.push_tracked(&mut self.vec, &mut self.cap, range)
    }

    pub(crate) fn release(&mut self, acct: &mut Accounting<'_>) {
        acct.release_tracked_vec(&mut self.vec, &mut self.cap);
    }
}

/// Where a repair pass reports each structural conflict it finds: the source ranges of one
/// conflict, in the pass input. The sink owns and releases them, and returns whether to look for
/// more.
pub(crate) type ConflictSink<'s> =
    dyn FnMut(ConflictSources, &mut Accounting<'_>) -> Result<bool, Exhaustion> + 's;

pub(crate) enum PassOutcome {
    Unchanged,
    Changed {
        pass: EditPass,
        replacements: PassReplacements,
    },
    /// The pass would change grapheme segmentation. Its conflicts went to the sink.
    Conflict,
}

enum Failure {
    Exhaustion(Exhaustion),
    Conflict,
}

impl From<Exhaustion> for Failure {
    fn from(ex: Exhaustion) -> Self {
        Self::Exhaustion(ex)
    }
}

struct Rewrite<'a> {
    input: &'a str,
    output: &'a mut String,
    output_cap: &'a mut usize,
    blocks: Vec<EditBlock>,
    blocks_cap: usize,
    cursor: usize,
    limit: u64,
    /// `Some(Some(byte))` while every replacement so far is that one byte, `Some(None)` once one
    /// is not, and `None` before the first.
    repeated: Option<Option<u8>>,
}

impl Rewrite<'_> {
    fn write_prefix(
        &mut self,
        before: &Range<usize>,
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<usize, Exhaustion> {
        if self.blocks.is_empty() {
            self.output.clear();
        }
        let prefix = self
            .input
            .get(self.cursor..before.start)
            .ok_or(Exhaustion::Internal)?;
        let needed = u64::try_from(self.output.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(prefix.len()).unwrap_or(u64::MAX))
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        require_output_bytes(needed, self.limit)?;
        acct.push_str_tracked(self.output, self.output_cap, prefix)?;
        let out_start = self.output.len();
        acct.reserve_str_tracked(self.output, self.output_cap, bytes)?;
        Ok(out_start)
    }

    fn finish_replacement(
        &mut self,
        before: Range<usize>,
        out_start: usize,
        bytes: usize,
    ) -> Result<(Range<Offset>, Range<Offset>), Exhaustion> {
        debug_assert_eq!(self.output.len() - out_start, bytes);
        self.cursor = before.end;

        let rec_in_start = Offset::try_from(before.start).map_err(|_| Exhaustion::Internal)?;
        let rec_in_end = Offset::try_from(before.end).map_err(|_| Exhaustion::Internal)?;
        let rec_out_start = Offset::try_from(out_start).map_err(|_| Exhaustion::Internal)?;
        let rec_out_end = Offset::try_from(self.output.len()).map_err(|_| Exhaustion::Internal)?;
        Ok((rec_in_start..rec_in_end, rec_out_start..rec_out_end))
    }

    fn write_replacement(
        &mut self,
        before: Range<usize>,
        replacement: impl IntoIterator<Item = char>,
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(Range<Offset>, Range<Offset>), Exhaustion> {
        let out_start = self.write_prefix(&before, bytes, acct)?;
        self.output.extend(replacement);
        self.finish_replacement(before, out_start, bytes)
    }

    fn write_replacement_str(
        &mut self,
        before: Range<usize>,
        replacement: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(Range<Offset>, Range<Offset>), Exhaustion> {
        let bytes = replacement.len();
        let out_start = self.write_prefix(&before, bytes, acct)?;
        self.output.push_str(replacement);
        self.finish_replacement(before, out_start, bytes)
    }

    fn replace(
        &mut self,
        before: Range<usize>,
        replacement: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.repeated = match (self.repeated, replacement.as_bytes()) {
            (None, &[byte]) => Some(Some(byte)),
            (Some(Some(previous)), &[byte]) if previous == byte => Some(Some(byte)),
            _ => Some(None),
        };
        let (in_range, out_range) = self.write_replacement_str(before, replacement, acct)?;
        let block = EditBlock::new(in_range, out_range).ok_or(Exhaustion::Internal)?;
        acct.push_tracked_sublinear(&mut self.blocks, &mut self.blocks_cap, block)
    }

    fn normalize(
        &mut self,
        span: Range<usize>,
        scalars: &[char],
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.repeated = Some(None);
        let original = self.input.get(span.clone()).ok_or(Exhaustion::Internal)?;
        let (rec_in, rec_out) =
            self.write_replacement(span, scalars.iter().copied(), bytes, acct)?;
        let out_start = usize::try_from(rec_out.start).map_err(|_| Exhaustion::Internal)?;
        let nfc = self.output.get(out_start..).ok_or(Exhaustion::Internal)?;
        let prefix = common_edge(original.chars(), nfc.chars(), |chars| chars.next())?;
        let suffix = common_edge(
            original.get(prefix..).ok_or(Exhaustion::Internal)?.chars(),
            nfc.get(prefix..).ok_or(Exhaustion::Internal)?.chars(),
            |chars| chars.next_back(),
        )?;
        let prefix_off = Offset::try_from(prefix).map_err(|_| Exhaustion::Internal)?;
        let suffix_off = Offset::try_from(suffix).map_err(|_| Exhaustion::Internal)?;
        let block = EditBlock::nfc_with_edges(rec_in, rec_out, prefix_off, suffix_off)
            .ok_or(Exhaustion::Internal)?;
        acct.push_tracked_sublinear(&mut self.blocks, &mut self.blocks_cap, block)
    }

    fn finish(&mut self, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        if !self.blocks.is_empty() {
            let suffix = self.input.get(self.cursor..).ok_or(Exhaustion::Internal)?;
            acct.append_str_tracked(self.output, self.output_cap, suffix, self.limit)?;
        }
        Ok(())
    }

    fn release_blocks(&mut self, acct: &mut Accounting<'_>) {
        acct.release_tracked_vec(&mut self.blocks, &mut self.blocks_cap);
    }
}

fn common_edge(
    mut before: Chars<'_>,
    mut after: Chars<'_>,
    next: impl Fn(&mut Chars<'_>) -> Option<char>,
) -> Result<usize, Exhaustion> {
    let mut bytes = 0;
    while !before.as_str().is_empty() && !after.as_str().is_empty() {
        let from = next(&mut before).ok_or(Exhaustion::Internal)?;
        let to = next(&mut after).ok_or(Exhaustion::Internal)?;
        if from != to {
            break;
        }
        bytes += from.len_utf8();
    }
    Ok(bytes)
}

pub(crate) fn apply_repair(
    edition: Edition,
    rule: RuleId,
    input: &str,
    output: &mut String,
    output_cap: &mut usize,
    limit: u64,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<PassOutcome, Exhaustion> {
    let mut rewrite = Rewrite {
        input,
        output,
        output_cap,
        blocks: Vec::new(),
        blocks_cap: 0,
        cursor: 0,
        limit,
        repeated: None,
    };

    let res = run_rewrite(edition, rule, &mut rewrite, acct, conflicts);
    match res {
        Ok(()) => {
            if rewrite.blocks.is_empty() {
                return Ok(PassOutcome::Unchanged);
            }
            let input_len = Offset::try_from(input.len()).map_err(|_| Exhaustion::Internal)?;
            let output_len =
                Offset::try_from(rewrite.output.len()).map_err(|_| Exhaustion::Internal)?;
            let coalesced_count = crate::location::count_coalesced_runs(&rewrite.blocks);
            if rewrite.blocks.len() < rewrite.blocks_cap
                && rewrite
                    .blocks
                    .len()
                    .saturating_mul(std::mem::size_of::<EditBlock>())
                    < coalesced_count.saturating_mul(std::mem::size_of::<RepairRecord>())
            {
                acct.shrink_vec_exact(&mut rewrite.blocks, &mut rewrite.blocks_cap);
            }
            let blocks = std::mem::take(&mut rewrite.blocks);
            let blocks_cap = std::mem::take(&mut rewrite.blocks_cap);
            let pass =
                match EditPass::try_new_with_cap(rule, input_len, output_len, blocks, blocks_cap) {
                    Ok(pass) => pass,
                    Err((mut blocks, mut cap)) => {
                        acct.release_tracked_vec(&mut blocks, &mut cap);
                        return Err(Exhaustion::Internal);
                    }
                };
            let repeated = rewrite
                .repeated
                .flatten()
                .filter(|&byte| inline_run(byte).is_some());
            let replacements =
                match extract_coalesced_replacements(&pass, rewrite.output, repeated, acct) {
                    Ok(replacements) => replacements,
                    Err(ex) => {
                        let (mut blocks, mut cap) = pass.into_parts();
                        acct.release_tracked_vec(&mut blocks, &mut cap);
                        return Err(ex);
                    }
                };
            Ok(PassOutcome::Changed { pass, replacements })
        }
        Err(Failure::Conflict) => {
            rewrite.release_blocks(acct);
            Ok(PassOutcome::Conflict)
        }
        Err(Failure::Exhaustion(ex)) => {
            rewrite.release_blocks(acct);
            Err(ex)
        }
    }
}

fn run_rewrite(
    edition: Edition,
    rule: RuleId,
    rewrite: &mut Rewrite<'_>,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<(), Failure> {
    let input = rewrite.input;
    if rule == RuleId::LINE_END_WHITESPACE_V1 {
        check_line_end_marks(edition, input, acct, conflicts)?;
    }
    matchers::run(edition, input, Matcher::Rule(rule), acct, |event, acct| {
        if let Event::Complete {
            span, replacement, ..
        } = event
        {
            match replacement.ok_or(Exhaustion::Internal)? {
                Replacement::Text(text) => rewrite.replace(span, text, acct)?,
                Replacement::Normalized { scalars, utf8_len } => {
                    rewrite.normalize(span, scalars, utf8_len, acct)?;
                }
            }
        }
        Ok(MatchControl::Continue)
    })?;
    rewrite.finish(acct)?;
    // CR and CRLF are already whole line-break clusters. NFC preserves
    // grapheme boundaries under canonical equivalence.
    if !rewrite.blocks.is_empty() && !matches!(rule, RuleId::CR_V1 | RuleId::NON_NFC_V1) {
        check_segmentation(
            edition,
            input,
            rewrite.output,
            &rewrite.blocks,
            acct,
            conflicts,
        )?;
    }
    Ok(())
}

/// The replacement text of each coalesced run of `pass`. When every replacement was the same
/// byte with an inline run, `repeated` is that byte and the runs share one buffer.
fn extract_coalesced_replacements(
    pass: &EditPass,
    pass_output: &str,
    repeated: Option<u8>,
    acct: &mut Accounting<'_>,
) -> Result<PassReplacements, Exhaustion> {
    let edits = pass.edits();
    let mut cursor = 0usize;
    let mut max_run_len = 0usize;
    let mut total_bytes = 0usize;
    while let Some(first) = edits.get(cursor) {
        let out_start =
            usize::try_from(first.record_after().start).map_err(|_| Exhaustion::Internal)?;
        let mut in_end = first.record_before().end;
        let mut out_end =
            usize::try_from(first.record_after().end).map_err(|_| Exhaustion::Internal)?;
        cursor += 1;

        while let Some(next) = edits.get(cursor) {
            if next.record_before().start != in_end {
                break;
            }
            in_end = next.record_before().end;
            out_end = usize::try_from(next.record_after().end).map_err(|_| Exhaustion::Internal)?;
            cursor += 1;
        }

        let repl_len = out_end.checked_sub(out_start).ok_or(Exhaustion::Internal)?;
        if out_end > pass_output.len() {
            return Err(Exhaustion::Internal);
        }
        max_run_len = max_run_len.max(repl_len);
        total_bytes = total_bytes
            .checked_add(repl_len)
            .ok_or(Exhaustion::WorkingStorage)?;
    }

    if total_bytes == 0 {
        return Ok(PassReplacements::Empty);
    }

    if let Some(byte) = repeated {
        if max_run_len <= INLINE_REPEAT_CAP {
            return Ok(PassReplacements::RepeatedByte {
                byte,
                buf: TrackedString::new(),
            });
        }
        let mut buf = TrackedString::new();
        grow_tracked_string(
            &mut buf.inner,
            &mut buf.requested_cap,
            max_run_len,
            false,
            acct.storage.as_deref_mut(),
        )
        .map_err(Accounting::map_storage_fail)?;
        let ch = char::from(byte);
        buf.inner.extend(std::iter::repeat_n(ch, max_run_len));
        return Ok(PassReplacements::RepeatedByte { byte, buf });
    }

    let mut buf = TrackedString::new();
    grow_tracked_string(
        &mut buf.inner,
        &mut buf.requested_cap,
        total_bytes,
        false,
        acct.storage.as_deref_mut(),
    )
    .map_err(Accounting::map_storage_fail)?;
    let mut fill_cursor = 0usize;
    while let Some(first) = edits.get(fill_cursor) {
        let out_start =
            usize::try_from(first.record_after().start).map_err(|_| Exhaustion::Internal)?;
        let mut in_end = first.record_before().end;
        let mut out_end =
            usize::try_from(first.record_after().end).map_err(|_| Exhaustion::Internal)?;
        fill_cursor += 1;

        while let Some(next) = edits.get(fill_cursor) {
            if next.record_before().start != in_end {
                break;
            }
            in_end = next.record_before().end;
            out_end = usize::try_from(next.record_after().end).map_err(|_| Exhaustion::Internal)?;
            fill_cursor += 1;
        }

        let repl_slice = pass_output
            .get(out_start..out_end)
            .ok_or(Exhaustion::Internal)?;
        buf.inner.push_str(repl_slice);
    }
    Ok(PassReplacements::Arena { buf })
}

fn check_line_end_marks(
    edition: Edition,
    input: &str,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<(), Failure> {
    // A final cluster can contain whitespace followed by attached marks.
    // Check whether trimming its whitespace would move a boundary.
    let mut boundaries = edition.grapheme_boundaries();
    let mut cluster_start = 0;
    let mut whitespace = None;
    let mut conflict = None;
    let mut found = false;
    for (at, scalar) in input.char_indices() {
        if is_line_break(scalar)
            && let Some((preceding, start)) = conflict.take()
        {
            found = true;
            if !report_line_end_conflict(preceding, start, at, acct, conflicts)? {
                return Err(Failure::Conflict);
            }
        }
        let before = boundaries;
        let boundary = boundaries.starts_cluster(scalar);
        if boundary {
            conflict = None;
        }
        if is_horizontal_whitespace(edition, scalar) {
            whitespace.get_or_insert((at, cluster_start, boundary, before));
        } else if let Some((start, preceding, true, mut before_run)) = whitespace.take()
            && !boundary
        {
            // If the run began inside a cluster, a prepend character still
            // holds the marks in that cluster. Otherwise the marks either
            // join the preceding cluster or start a cluster of their own.
            conflict = Some(if before_run.starts_cluster(scalar) {
                (None, cluster_start)
            } else {
                (Some(preceding..start), at)
            });
        }
        if boundary {
            cluster_start = at;
        }
    }
    if let Some((preceding, start)) = conflict {
        found = true;
        report_line_end_conflict(preceding, start, input.len(), acct, conflicts)?;
    }
    if found {
        return Err(Failure::Conflict);
    }
    Ok(())
}

/// Report the line-end conflict of the final cluster `start..end`, with the cluster before its
/// whitespace when the marks join that one.
fn report_line_end_conflict(
    preceding: Option<Range<usize>>,
    start: usize,
    end: usize,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<bool, Failure> {
    let mut sources = ConflictSources::new();
    if let Some(preceding) = preceding {
        let p_start = Offset::try_from(preceding.start).map_err(|_| Exhaustion::Internal)?;
        let p_end = Offset::try_from(preceding.end).map_err(|_| Exhaustion::Internal)?;
        if let Err(ex) = sources.push(p_start..p_end, acct) {
            sources.release(acct);
            return Err(ex.into());
        }
    }
    let c_start = Offset::try_from(start).map_err(|_| Exhaustion::Internal)?;
    let c_end = Offset::try_from(end).map_err(|_| Exhaustion::Internal)?;
    if let Err(ex) = sources.push(c_start..c_end, acct) {
        sources.release(acct);
        return Err(ex.into());
    }
    Ok(conflicts(sources, acct)?)
}

#[derive(Clone)]
struct BoundaryCursor<'a> {
    chars: CharIndices<'a>,
    boundaries: grapheme::Boundaries,
    cluster_start: usize,
}

impl<'a> BoundaryCursor<'a> {
    fn new(edition: Edition, text: &'a str) -> Self {
        Self {
            chars: text.char_indices(),
            boundaries: edition.grapheme_boundaries(),
            cluster_start: 0,
        }
    }

    fn has_boundary(&mut self, offset: usize) -> bool {
        while self.chars.offset() <= offset {
            let Some((at, scalar)) = self.chars.next() else {
                return true;
            };
            if self.boundaries.starts_cluster(scalar) {
                self.cluster_start = at;
            }
        }
        self.cluster_start == offset
    }

    /// The cluster the cursor is in, leaving the cursor where it is.
    fn cluster(&self) -> Result<Range<Offset>, Exhaustion> {
        let mut cursor = self.clone();
        let start = cursor.cluster_start;
        for (at, scalar) in cursor.chars.by_ref() {
            if cursor.boundaries.starts_cluster(scalar) {
                let s = Offset::try_from(start).map_err(|_| Exhaustion::Internal)?;
                let e = Offset::try_from(at).map_err(|_| Exhaustion::Internal)?;
                return Ok(s..e);
            }
        }
        let s = Offset::try_from(start).map_err(|_| Exhaustion::Internal)?;
        let e = Offset::try_from(cursor.chars.offset()).map_err(|_| Exhaustion::Internal)?;
        Ok(s..e)
    }
}

/// Compare grapheme boundaries in every unchanged run and report each conflict: the cluster
/// whose boundaries the pass changes, once per cluster.
fn check_segmentation(
    edition: Edition,
    input: &str,
    output: &str,
    blocks: &[EditBlock],
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<(), Failure> {
    let mut before = BoundaryCursor::new(edition, input);
    let mut after = BoundaryCursor::new(edition, output);
    let mut edits = blocks.iter();
    let (mut start, mut mapped_start) = (0usize, 0usize);
    // Input offsets before this belong to a conflict already reported.
    let mut reported_until = 0usize;
    let mut found = false;
    loop {
        let block = edits.next();
        let end = match block {
            Some(b) => usize::try_from(b.before().start).map_err(|_| Exhaustion::Internal)?,
            None => input.len(),
        };
        // Deleting characters that extend a cluster, such as U+200C before a space, ends that
        // cluster at the deletion. The run after the deletion still has to start a cluster.
        let shortens_cluster = match block {
            Some(b) if b.after().is_empty() => input
                .get(end..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|first| edition.is_grapheme_extender(first)),
            _ => false,
        };
        if start < end {
            // Compare each unchanged run, including both edges. At a deletion
            // the two source edges map to the same output position.
            let mut offset = start;
            loop {
                let old = before.has_boundary(offset);
                let new = after.has_boundary(mapped_start + (offset - start));
                if old != new
                    && !(offset == end && new && shortens_cluster)
                    && offset >= reported_until
                {
                    let mut sources = ConflictSources::new();
                    let res = if old {
                        match after.cluster() {
                            Ok(cluster) => visit_sources(cluster, blocks, &mut sources, acct),
                            Err(ex) => Err(ex),
                        }
                    } else {
                        match before.cluster() {
                            Ok(cluster) => sources.push(cluster, acct),
                            Err(ex) => Err(ex),
                        }
                    };
                    if let Err(ex) = res {
                        sources.release(acct);
                        return Err(ex.into());
                    }
                    let covered = sources.vec.iter().map(|range| range.end).max();
                    reported_until = covered
                        .and_then(|end| usize::try_from(end).ok())
                        .unwrap_or(offset)
                        .max(offset + 1);
                    found = true;
                    if !conflicts(sources, acct)? {
                        return Err(Failure::Conflict);
                    }
                }
                if offset == end {
                    break;
                }
                offset = before.chars.offset();
            }
        }
        let Some(block) = block else { break };
        start = usize::try_from(block.before().end).map_err(|_| Exhaustion::Internal)?;
        mapped_start = usize::try_from(block.after().end).map_err(|_| Exhaustion::Internal)?;
    }
    if found {
        return Err(Failure::Conflict);
    }
    Ok(())
}

// Endpoints inside a replacement point to the whole replaced span. A deletion
// has two edges at the same offset, so a start takes the right edge and an end
// takes the left edge.
fn source_edge(
    offset: Offset,
    start: bool,
    blocks: &[EditBlock],
) -> Result<(usize, Offset), Exhaustion> {
    let (index, previous, next) = adjacent_blocks(blocks, |block| {
        let after = block.after();
        after.end < offset || (start && after.end == offset)
    })?;
    let mapped = if let Some(block) = next.filter(|b| b.after().start <= offset) {
        let before = block.before();
        if start || offset == block.after().start {
            before.start
        } else {
            before.end
        }
    } else {
        previous.map_or(offset, |b| b.before().end + (offset - b.after().end))
    };
    Ok((index, mapped))
}

// Keep the neighbours from the search so mapping needs no second lookup.
fn adjacent_blocks(
    blocks: &[EditBlock],
    mut before: impl FnMut(&EditBlock) -> bool,
) -> Result<(usize, Option<&EditBlock>, Option<&EditBlock>), Exhaustion> {
    let (mut lo, mut hi) = (0, blocks.len());
    let (mut previous, mut next) = (None, None);
    while lo < hi {
        let middle = lo + (hi - lo) / 2;
        let block = blocks.get(middle).ok_or(Exhaustion::Internal)?;
        if before(block) {
            previous = Some(block);
            lo = middle + 1;
        } else {
            next = Some(block);
            hi = middle;
        }
    }
    Ok((lo, previous, next))
}

fn visit_sources(
    span: Range<Offset>,
    blocks: &[EditBlock],
    out: &mut ConflictSources,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let mut start = span.start;
    let (index, mut source) = source_edge(start, true, blocks)?;
    let mut remaining = blocks.get(index..).ok_or(Exhaustion::Internal)?;
    while !remaining.is_empty() {
        let (block, rest) = remaining.split_first().ok_or(Exhaustion::Internal)?;
        let after = block.after();
        let before = block.before();
        if after.start >= span.end {
            break;
        }
        remaining = rest;
        if start < after.start {
            out.push(source..before.start, acct)?;
        }
        if !after.is_empty() {
            out.push(before.clone(), acct)?;
        }
        start = after.end;
        source = before.end;
    }
    if start < span.end {
        out.push(source..source + (span.end - start), acct)?;
    }
    Ok(())
}
