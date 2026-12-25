use std::{
    ops::Range,
    str::{CharIndices, Chars},
};

use crate::Edition;
use bounded_unicode::grapheme;

use crate::accounting::{Accounting, require_output_bytes};
use crate::location::{At, Edits, Pass};
use crate::matchers::context::{is_line_break, is_line_end_space};
use crate::matchers::{self, Event, Matcher, Start};
use crate::stream::repairs::{NonNfcRepair, RepairChunk};
use crate::{Exhaustion, Offset, RuleId};

pub(crate) struct ConflictSources {
    pub(crate) vec: Vec<Range<Offset>>,
    pub(crate) cap: usize,
    /// The pass's edits beside or inside the conflict, in the pass input: the change that causes
    /// it, such as a deleted U+200B between a letter and its accent.
    pub(crate) edited: Option<Range<Offset>>,
}

impl ConflictSources {
    const fn new() -> Self {
        Self {
            vec: Vec::new(),
            cap: 0,
            edited: None,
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
    Changed(Pass),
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
    /// The records of this pass so far, which are also its correspondence.
    pass: Pass,
    cursor: usize,
    limit: u64,
}

impl Rewrite<'_> {
    fn write_prefix(
        &mut self,
        before: &Range<usize>,
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<usize, Exhaustion> {
        if self.pass.is_empty() {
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

    fn replace(
        &mut self,
        before: Range<usize>,
        replacement: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let out_start = self.write_prefix(&before, replacement.len(), acct)?;
        self.output.push_str(replacement);
        self.cursor = before.end;
        self.pass.push(before, out_start, replacement, 0, 0, acct)
    }

    fn normalize(
        &mut self,
        span: Range<usize>,
        scalars: &[char],
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let original = self.input.get(span.clone()).ok_or(Exhaustion::Internal)?;
        let out_start = self.write_prefix(&span, bytes, acct)?;
        self.output.extend(scalars.iter().copied());
        self.cursor = span.end;
        let nfc = self.output.get(out_start..).ok_or(Exhaustion::Internal)?;
        debug_assert_eq!(nfc.len(), bytes);
        let prefix = common_edge(original.chars(), nfc.chars(), |chars| chars.next())?;
        let suffix = common_edge(
            original.get(prefix..).ok_or(Exhaustion::Internal)?.chars(),
            nfc.get(prefix..).ok_or(Exhaustion::Internal)?.chars(),
            |chars| chars.next_back(),
        )?;
        self.pass.push(span, out_start, nfc, prefix, suffix, acct)
    }

    fn finish(&mut self, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        if !self.pass.is_empty() {
            let suffix = self.input.get(self.cursor..).ok_or(Exhaustion::Internal)?;
            acct.append_str_tracked(self.output, self.output_cap, suffix, self.limit)?;
        }
        Ok(())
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
    start: Start,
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
        pass: Pass::new(rule),
        cursor: 0,
        limit,
    };

    match run_rewrite(edition, rule, start, &mut rewrite, acct, conflicts) {
        Ok(()) if rewrite.pass.is_empty() => Ok(PassOutcome::Unchanged),
        Ok(()) => {
            let pass = std::mem::replace(&mut rewrite.pass, Pass::new(rule));
            Ok(PassOutcome::Changed(
                pass.finish(input.len(), rewrite.output.len())?,
            ))
        }
        Err(Failure::Conflict) => {
            rewrite.pass.release(acct);
            Ok(PassOutcome::Conflict)
        }
        Err(Failure::Exhaustion(ex)) => {
            rewrite.pass.release(acct);
            Err(ex)
        }
    }
}

fn run_rewrite(
    edition: Edition,
    rule: RuleId,
    start: Start,
    rewrite: &mut Rewrite<'_>,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<(), Failure> {
    let input = rewrite.input;
    if rule == RuleId::LINE_END_WHITESPACE_V1 {
        check_line_end_marks(edition, input, acct, conflicts)?;
    }
    if rule == RuleId::NON_NFC_V1 {
        let mut repair = NonNfcRepair::new(edition);
        let mut on_chunk =
            |chunk: RepairChunk<'_>, acct: &mut Accounting<'_>| -> Result<(), Exhaustion> {
                if let RepairChunk::Edit {
                    in_start,
                    in_end,
                    replacement,
                    prefix,
                    suffix,
                } = chunk
                {
                    let start = usize::try_from(in_start).map_err(|_| Exhaustion::Internal)?;
                    let end = usize::try_from(in_end).map_err(|_| Exhaustion::Internal)?;
                    let out_start = rewrite.write_prefix(&(start..end), replacement.len(), acct)?;
                    rewrite.output.push_str(replacement);
                    rewrite.cursor = end;
                    rewrite
                        .pass
                        .push(start..end, out_start, replacement, prefix, suffix, acct)?;
                }
                Ok(())
            };
        repair.push_str(input, 0, acct, &mut on_chunk)?;
        repair.finish(acct, &mut on_chunk)?;
        rewrite.finish(acct)?;
        return Ok(());
    }
    matchers::run(
        edition,
        input,
        start,
        Matcher::Rule(rule),
        acct,
        |event, acct| {
            if let Event::Complete {
                span, replacement, ..
            } = event
            {
                let text = replacement.ok_or(Exhaustion::Internal)?;
                rewrite.replace(span, text, acct)?;
            }
            Ok(())
        },
    )?;
    rewrite.finish(acct)?;
    // CR and CRLF are already whole line-break clusters. NFC preserves
    // grapheme boundaries under canonical equivalence.
    if !rewrite.pass.is_empty() && !matches!(rule, RuleId::CR_V1 | RuleId::NON_NFC_V1) {
        check_segmentation(
            edition,
            input,
            rewrite.output,
            rewrite.pass.edits(),
            acct,
            conflicts,
        )?;
    }
    Ok(())
}

fn check_line_end_marks(
    edition: Edition,
    input: &str,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<(), Failure> {
    // A final cluster can contain whitespace followed by attached marks.
    // Check whether trimming its whitespace would move a boundary.
    let mut boundaries = edition.unicode().grapheme_boundaries();
    let mut cluster_start = 0;
    let mut whitespace = None;
    let mut conflict = None;
    let mut found = false;
    for (at, scalar) in input.char_indices() {
        if is_line_break(scalar)
            && let Some((preceding, start, attached)) = conflict.take()
        {
            found = true;
            if !report_line_end_conflict(preceding, start, at, attached, acct, conflicts)? {
                return Err(Failure::Conflict);
            }
        }
        let before = boundaries;
        let boundary = boundaries.starts_cluster(scalar);
        if boundary {
            conflict = None;
        }
        if is_line_end_space(edition, scalar) {
            whitespace.get_or_insert((at, cluster_start, boundary, before));
        } else if let Some((start, preceding, true, mut before_run)) = whitespace.take()
            && !boundary
        {
            // If the run began inside a cluster, a prepend character still
            // holds the marks in that cluster. Otherwise the marks either
            // join the preceding cluster or start a cluster of their own.
            let attached = at..at + scalar.len_utf8();
            conflict = Some(if before_run.starts_cluster(scalar) {
                (None, cluster_start, attached)
            } else {
                (Some(preceding..start), at, attached)
            });
        }
        if boundary {
            cluster_start = at;
        }
    }
    if let Some((preceding, start, attached)) = conflict {
        found = true;
        report_line_end_conflict(preceding, start, input.len(), attached, acct, conflicts)?;
    }
    if found {
        return Err(Failure::Conflict);
    }
    Ok(())
}

/// Report the line-end conflict of the final cluster `start..end`, with the cluster before its
/// whitespace when the marks join that one. `attached` is the first scalar that trimming would
/// leave attached to something else, such as a skin-tone swatch after a space: the conflict
/// names it and its place, rather than the first letter of the evidence.
fn report_line_end_conflict(
    preceding: Option<Range<usize>>,
    start: usize,
    end: usize,
    attached: Range<usize>,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<bool, Failure> {
    let mut sources = ConflictSources::new();
    let a_start = Offset::try_from(attached.start).map_err(|_| Exhaustion::Internal)?;
    let a_end = Offset::try_from(attached.end).map_err(|_| Exhaustion::Internal)?;
    sources.edited = Some(a_start..a_end);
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
            boundaries: edition.unicode().grapheme_boundaries(),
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
    edits: Edits<'_>,
    acct: &mut Accounting<'_>,
    conflicts: &mut ConflictSink<'_>,
) -> Result<(), Failure> {
    let mut before = BoundaryCursor::new(edition, input);
    let mut after = BoundaryCursor::new(edition, output);
    let mut at = edits.first();
    let (mut start, mut mapped_start) = (0usize, 0usize);
    // Input offsets before this belong to a conflict already reported.
    let mut reported_until = 0usize;
    let mut found = false;
    loop {
        let block = edits.get(at);
        let end = match &block {
            Some(b) => usize::try_from(b.before().start).map_err(|_| Exhaustion::Internal)?,
            None => input.len(),
        };
        // Deleting characters that extend a cluster, such as U+200C before a space, ends that
        // cluster at the deletion. The run after the deletion still has to start a cluster.
        let shortens_cluster = match &block {
            Some(b) if b.after().is_empty() => input
                .get(end..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|first| edition.unicode().is_grapheme_extender(first)),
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
                            Ok(cluster) => visit_sources(cluster, edits, &mut sources, acct),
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
                    let first = sources.vec.iter().map(|range| range.start).min();
                    sources.edited = first
                        .zip(covered)
                        .and_then(|(from, to)| touching_edits(edits, from..to));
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
        at = edits.next(at);
    }
    if found {
        return Err(Failure::Conflict);
    }
    Ok(())
}

// Endpoints inside a replacement point to the whole replaced span. A deletion
// has two edges at the same offset, so a start takes the right edge and an end
// takes the left edge.
fn source_edge(offset: Offset, start: bool, edits: Edits<'_>) -> (At, Offset) {
    let index = edits.partition_point(|block| {
        let after = block.after();
        after.end < offset || (start && after.end == offset)
    });
    let mapped = if let Some(block) = edits.get(index).filter(|b| b.after().start <= offset) {
        let before = block.before();
        if start || offset == block.after().start {
            before.start
        } else {
            before.end
        }
    } else {
        edits
            .prev(index)
            .and_then(|at| edits.get(at))
            .map_or(offset, |b| b.before().end + (offset - b.after().end))
    };
    (index, mapped)
}

/// The range covering the edits whose input ranges lie in or touch `extent`.
fn touching_edits(edits: Edits<'_>, extent: Range<Offset>) -> Option<Range<Offset>> {
    let mut at = edits.first();
    let mut found: Option<Range<Offset>> = None;
    while let Some(block) = edits.get(at) {
        let before = block.before();
        if before.start > extent.end {
            break;
        }
        if before.end >= extent.start {
            found = Some(found.map_or(before.clone(), |first| first.start..before.end));
        }
        at = edits.next(at);
    }
    found
}

fn visit_sources(
    span: Range<Offset>,
    edits: Edits<'_>,
    out: &mut ConflictSources,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let mut start = span.start;
    let (mut at, mut source) = source_edge(start, true, edits);
    while let Some(block) = edits.get(at) {
        let after = block.after();
        let before = block.before();
        if after.start >= span.end {
            break;
        }
        at = edits.next(at);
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
