use std::{
    ops::Range,
    str::{CharIndices, Chars},
};

use bounded_unicode::Edition;

use crate::{
    EditBlock, EditPass, Error, Kind, Offset, Refusal, RepairConflictCause, Resource, Rule, RuleId,
    SourceText, Work, append_tracked, emoji, grapheme, require, scan,
};

pub(super) struct Change {
    pub(super) edited: Range<usize>,
    pub(super) before: Range<usize>,
    pub(super) after: Range<usize>,
}

pub(super) struct ConflictSources {
    pub(super) vec: Vec<Range<usize>>,
    pub(super) cap: usize,
}

impl ConflictSources {
    const fn new() -> Self {
        Self {
            vec: Vec::new(),
            cap: 0,
        }
    }

    fn push(&mut self, range: Range<usize>, work: &mut Work<'_>) -> Result<(), Error> {
        work.push_tracked(&mut self.vec, &mut self.cap, range)
    }

    pub(super) fn release(&mut self, work: &mut Work<'_>) {
        work.release_tracked_vec(&mut self.vec, &mut self.cap);
    }
}

pub(super) enum Failure {
    Error(Error),
    Conflict(ConflictSources),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

struct Rewrite<'a> {
    input: &'a str,
    output: &'a mut String,
    output_cap: &'a mut usize,
    changes: Vec<Change>,
    changes_cap: usize,
    cursor: usize,
    limit: usize,
}

impl Rewrite<'_> {
    fn replace(
        &mut self,
        before: Range<usize>,
        replacement: impl IntoIterator<Item = char>,
        bytes: usize,
        work: &mut Work<'_>,
    ) -> Result<usize, Error> {
        work.charge(1)?;
        if self.changes.is_empty() {
            self.output.clear();
        }
        let prefix = self
            .input
            .get(self.cursor..before.start)
            .ok_or(Error::Internal)?;
        require(
            self.output
                .len()
                .saturating_add(prefix.len())
                .saturating_add(bytes),
            self.limit,
            Resource::OutputBytes,
        )?;
        append_tracked(self.output, self.output_cap, prefix, work, self.limit)?;
        let start = self.output.len();
        work.read(bytes)?;
        work.reserve_str_tracked(self.output, self.output_cap, bytes)?;
        self.output.extend(replacement);
        work.record_scratch_bytes(self.output.len());
        debug_assert_eq!(self.output.len() - start, bytes);
        self.cursor = before.end;
        work.push_tracked(
            &mut self.changes,
            &mut self.changes_cap,
            Change {
                edited: before.clone(),
                before,
                after: start..self.output.len(),
            },
        )?;
        Ok(start)
    }

    fn normalize(
        &mut self,
        start: usize,
        original: &str,
        scalars: &[char],
        bytes: usize,
        work: &mut Work<'_>,
    ) -> Result<(), Error> {
        let at = self.replace(
            start..start + original.len(),
            scalars.iter().copied(),
            bytes,
            work,
        )?;
        let nfc = self.output.get(at..).ok_or(Error::Internal)?;
        let change = self.changes.last_mut().ok_or(Error::Internal)?;
        // Keep the edit's segment range while mapping unchanged edges
        // directly to their original bytes.
        let prefix = common_edge(original.chars(), nfc.chars(), |chars| chars.next(), work)?;
        let suffix = common_edge(
            original.get(prefix..).ok_or(Error::Internal)?.chars(),
            nfc.get(prefix..).ok_or(Error::Internal)?.chars(),
            |chars| chars.next_back(),
            work,
        )?;
        change.before.start += prefix;
        change.before.end -= suffix;
        change.after.start += prefix;
        change.after.end -= suffix;
        Ok(())
    }

    fn finish(&mut self, work: &mut Work<'_>) -> Result<(), Error> {
        if !self.changes.is_empty() {
            let suffix = self.input.get(self.cursor..).ok_or(Error::Internal)?;
            append_tracked(self.output, self.output_cap, suffix, work, self.limit)?;
        }
        Ok(())
    }
}

fn common_edge(
    mut before: Chars<'_>,
    mut after: Chars<'_>,
    next: impl Fn(&mut Chars<'_>) -> Option<char>,
    work: &mut Work<'_>,
) -> Result<usize, Error> {
    let mut bytes = 0;
    while !before.as_str().is_empty() && !after.as_str().is_empty() {
        work.charge(1)?;
        let from = next(&mut before).ok_or(Error::Internal)?;
        let to = next(&mut after).ok_or(Error::Internal)?;
        work.record_reads(from.len_utf8() + to.len_utf8());
        if from != to {
            break;
        }
        bytes += from.len_utf8();
    }
    Ok(bytes)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_for_edition(
    edition: Edition,
    rule: Rule,
    input: &str,
    output: &mut String,
    output_cap: &mut usize,
    limit: usize,
    text: SourceText,
    work: &mut Work<'_>,
) -> Result<Vec<Change>, Failure> {
    let mut rewrite = Rewrite {
        input,
        output,
        output_cap,
        changes: Vec::new(),
        changes_cap: 0,
        cursor: 0,
        limit,
    };
    let decide_conflict = |cause, work: &mut Work<'_>| {
        work.refuse(Refusal::RepairConflict { rule, cause, text });
    };
    match rule {
        Rule::Cr => scan::line_breaks(input, true, work, |span, kind, work| {
            if !matches!(kind, Kind::HardBreak { .. }) {
                rewrite.replace(span, ['\n'], 1, work)?;
            }
            Ok(())
        })?,
        Rule::PasteDebris | Rule::SpaceVariants | Rule::HyphenVariants => {
            scan::paste_scalars(rule, input, work, |span, _, replacement, work| {
                rewrite.replace(span, replacement.chars(), replacement.len(), work)?;
                Ok(())
            })?;
        }
        Rule::Emoji => {
            // Validate every original cluster before constructing the output.
            let mut deleted = Vec::new();
            let mut deleted_cap = 0usize;
            let match_res = emoji::matches(edition, input, true, work, |cluster, matched, work| {
                if cluster == matched {
                    work.charge(1)?;
                    work.push_tracked(&mut deleted, &mut deleted_cap, cluster)?;
                    Ok(())
                } else {
                    decide_conflict(RepairConflictCause::SplitsGrapheme, work);
                    let mut sources = ConflictSources::new();
                    if let Err(err) = sources.push(cluster, work) {
                        sources.release(work);
                        return Err(Failure::Error(err));
                    }
                    Err(Failure::Conflict(sources))
                }
            });
            if let Err(err) = match_res {
                work.release_tracked_vec(&mut deleted, &mut deleted_cap);
                return Err(err);
            }
            for span in &deleted {
                if let Err(err) = work.read(1) {
                    work.release_tracked_vec(&mut deleted, &mut deleted_cap);
                    return Err(err.into());
                }
                if let Err(err) = rewrite.replace(span.clone(), [], 0, work) {
                    work.release_tracked_vec(&mut deleted, &mut deleted_cap);
                    return Err(err.into());
                }
            }
            work.release_tracked_vec(&mut deleted, &mut deleted_cap);
        }
        Rule::LineEndWhitespace => {
            check_line_end_marks(edition, input, work, |work| {
                decide_conflict(RepairConflictCause::ChangesGraphemeSegmentation, work);
            })?;
            scan::line_end_whitespace(edition, input, true, work, |span, work| {
                rewrite.replace(span, [], 0, work)?;
                Ok(())
            })?
        }
        Rule::OuterWhitespace => {
            scan::outer_whitespace(edition, input, true, work, |span, work| {
                if let Some(span) = span {
                    rewrite.replace(span, [], 0, work)?;
                }
                Ok(())
            })?
        }
        Rule::NonNfc => edition.normalization_changes(input, true, work, |change, work| {
            rewrite.normalize(
                change.start(),
                change.source(),
                change.normalized_scalars(),
                change.normalized_utf8_len(),
                work,
            )
        })?,
        _ => return Err(Error::Internal.into()),
    }
    rewrite.finish(work)?;
    let changes = rewrite.changes;
    // CR and CRLF are already whole line-break clusters. NFC preserves
    // grapheme boundaries under canonical equivalence.
    if !changes.is_empty() && !matches!(rule, Rule::Cr | Rule::NonNfc) {
        check_segmentation(edition, input, output, &changes, work, |work| {
            decide_conflict(RepairConflictCause::ChangesGraphemeSegmentation, work);
        })?;
    }
    Ok(changes)
}

fn check_line_end_marks(
    edition: Edition,
    input: &str,
    work: &mut Work<'_>,
    decide: impl Fn(&mut Work<'_>),
) -> Result<(), Failure> {
    // A final cluster can contain whitespace followed by attached marks.
    // Check whether trimming its whitespace would move a boundary.
    let mut boundaries = edition.grapheme_boundaries();
    let mut cluster_start = 0;
    let mut whitespace = None;
    let mut conflict = None;
    let mut end = input.len();
    let mut chars = input.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        if scan::is_line_break(scalar) && conflict.is_some() {
            end = at;
            break;
        }
        let before = boundaries;
        let boundary = boundaries.starts_cluster(scalar);
        if boundary {
            conflict = None;
        }
        if scan::is_horizontal_whitespace(edition, scalar) {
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
        decide(work);
        let mut sources = ConflictSources::new();
        if let Some(preceding) = preceding
            && let Err(err) = sources.push(preceding, work)
        {
            sources.release(work);
            return Err(err.into());
        }
        if let Err(err) = sources.push(start..end, work) {
            sources.release(work);
            return Err(err.into());
        }
        return Err(Failure::Conflict(sources));
    }
    Ok(())
}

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

    fn has_boundary(&mut self, offset: usize, work: &mut Work<'_>) -> Result<bool, Error> {
        while self.chars.offset() <= offset {
            let Some((at, scalar)) = work.next_char_index(&mut self.chars)? else {
                return Ok(true);
            };
            if self.boundaries.starts_cluster(scalar) {
                self.cluster_start = at;
            }
        }
        Ok(self.cluster_start == offset)
    }

    fn cluster(&mut self, work: &mut Work<'_>) -> Result<Range<usize>, Error> {
        let start = self.cluster_start;
        while let Some((at, scalar)) = work.next_char_index(&mut self.chars)? {
            if self.boundaries.starts_cluster(scalar) {
                return Ok(start..at);
            }
        }
        Ok(start..self.chars.offset())
    }
}

fn check_segmentation(
    edition: Edition,
    input: &str,
    output: &str,
    changes: &[Change],
    work: &mut Work<'_>,
    decide: impl Fn(&mut Work<'_>),
) -> Result<(), Failure> {
    let mut before = BoundaryCursor::new(edition, input);
    let mut after = BoundaryCursor::new(edition, output);
    let mut edits = changes.iter();
    let (mut start, mut mapped_start) = (0, 0);
    loop {
        let change = work.next_entry(&mut edits)?;
        let end = change.map_or(input.len(), |edit| edit.before.start);
        if start < end {
            // Compare each unchanged run, including both edges. At a deletion
            // the two source edges map to the same output position.
            let mut offset = start;
            loop {
                let old = before.has_boundary(offset, work)?;
                let new = after.has_boundary(mapped_start + (offset - start), work)?;
                if old != new {
                    decide(work);
                    let mut sources = ConflictSources::new();
                    let res = if old {
                        match after.cluster(work) {
                            Ok(cluster) => visit_sources(cluster, changes, &mut sources, work),
                            Err(err) => Err(err),
                        }
                    } else {
                        match before.cluster(work) {
                            Ok(cluster) => sources.push(cluster, work),
                            Err(err) => Err(err),
                        }
                    };
                    if let Err(err) = res {
                        sources.release(work);
                        return Err(err.into());
                    }
                    return Err(Failure::Conflict(sources));
                }
                if offset == end {
                    break;
                }
                offset = before.chars.offset();
            }
        }
        let Some(change) = change else { break };
        start = change.before.end;
        mapped_start = change.after.end;
    }
    Ok(())
}

// Endpoints inside a replacement point to the whole replaced span. A deletion
// has two edges at the same offset, so a start takes the right edge and an end
// takes the left edge.
fn source_edge(
    offset: usize,
    start: bool,
    changes: &[Change],
    work: &mut Work<'_>,
) -> Result<(usize, usize), Error> {
    let (index, previous, next) = adjacent_changes(changes, work, |change| {
        change.after.end < offset || (start && change.after.end == offset)
    })?;
    let mapped = if let Some(change) = next.filter(|change| change.after.start <= offset) {
        if start || offset == change.after.start {
            change.before.start
        } else {
            change.before.end
        }
    } else {
        previous.map_or(offset, |change| {
            change.before.end + (offset - change.after.end)
        })
    };
    Ok((index, mapped))
}

// Keep the neighbours from the search so mapping needs no second lookup.
fn adjacent_changes<'a>(
    changes: &'a [Change],
    work: &mut Work<'_>,
    mut before: impl FnMut(&Change) -> bool,
) -> Result<(usize, Option<&'a Change>, Option<&'a Change>), Error> {
    let (mut lo, mut hi) = (0, changes.len());
    let (mut previous, mut next) = (None, None);
    while lo < hi {
        let middle = lo + (hi - lo) / 2;
        work.read(1)?;
        let change = changes.get(middle).ok_or(Error::Internal)?;
        if before(change) {
            previous = Some(change);
            lo = middle + 1;
        } else {
            next = Some(change);
            hi = middle;
        }
    }
    Ok((lo, previous, next))
}

// A boundary strictly inside replaced bytes has no corresponding offset.
pub(super) fn candidate_range<'a>(
    mut span: Range<usize>,
    maps: impl IntoIterator<Item = &'a [Change]>,
    work: &mut Work<'_>,
) -> Result<Option<Range<usize>>, Error> {
    fn edge(
        offset: usize,
        changes: &[Change],
        work: &mut Work<'_>,
    ) -> Result<Option<usize>, Error> {
        let (_, previous, next) =
            adjacent_changes(changes, work, |change| change.before.end <= offset)?;
        if let Some(change) = next.filter(|change| change.before.start <= offset) {
            return Ok((offset == change.before.start).then_some(change.after.start));
        }
        Ok(Some(previous.map_or(offset, |change| {
            change.after.end + (offset - change.before.end)
        })))
    }

    for changes in maps.into_iter().filter(|changes| !changes.is_empty()) {
        let (Some(start), Some(end)) = (
            edge(span.start, changes, work)?,
            edge(span.end, changes, work)?,
        ) else {
            return Ok(None);
        };
        span = start..end;
    }
    Ok(Some(span))
}

pub(super) fn original_span(
    mut span: Range<usize>,
    maps: &[Vec<Change>],
    work: &mut Work<'_>,
) -> Result<Range<usize>, Error> {
    for changes in maps.iter().rev().filter(|changes| !changes.is_empty()) {
        let (_, start) = source_edge(span.start, true, changes, work)?;
        let end = if span.is_empty() {
            start
        } else {
            source_edge(span.end, false, changes, work)?.1
        };
        span = start..end;
    }
    Ok(span)
}

pub(super) fn original_sources(
    mut sources: ConflictSources,
    maps: &[Vec<Change>],
    work: &mut Work<'_>,
) -> Result<(Vec<Range<usize>>, usize), Error> {
    for changes in maps.iter().rev().filter(|changes| !changes.is_empty()) {
        let mut previous = ConflictSources::new();
        for span in &sources.vec {
            if let Err(err) = work.read(1) {
                previous.release(work);
                sources.release(work);
                return Err(err);
            }
            if let Err(err) = visit_sources(span.clone(), changes, &mut previous, work) {
                previous.release(work);
                sources.release(work);
                return Err(err);
            }
        }
        sources.release(work);
        sources = previous;
    }
    let cap = std::mem::take(&mut sources.cap);
    let vec = std::mem::take(&mut sources.vec);
    Ok((vec, cap))
}

fn visit_sources(
    span: Range<usize>,
    changes: &[Change],
    out: &mut ConflictSources,
    work: &mut Work<'_>,
) -> Result<(), Error> {
    let mut start = span.start;
    let (index, mut source) = source_edge(start, true, changes, work)?;
    let mut remaining = changes.get(index..).ok_or(Error::Internal)?;
    while !remaining.is_empty() {
        work.read(1)?;
        let (change, rest) = remaining.split_first().ok_or(Error::Internal)?;
        if change.after.start >= span.end {
            break;
        }
        remaining = rest;
        if start < change.after.start {
            out.push(source..change.before.start, work)?;
        }
        if !change.after.is_empty() {
            out.push(change.before.clone(), work)?;
        }
        start = change.after.end;
        source = change.before.end;
    }
    if start < span.end {
        out.push(source..source + (span.end - start), work)?;
    }
    Ok(())
}

pub(super) fn build_pass_provenance(
    rule: RuleId,
    pass_input: &str,
    pass_output: &str,
    changes: &[Change],
    work: &mut Work<'_>,
) -> Result<(EditPass, Vec<String>), Error> {
    let input_len = Offset::try_from(pass_input.len()).map_err(|_| Error::Internal)?;
    let output_len = Offset::try_from(pass_output.len()).map_err(|_| Error::Internal)?;
    let mut blocks = Vec::new();
    let mut blocks_cap = 0usize;
    work.reserve_tracked_vec(&mut blocks, &mut blocks_cap, changes.len(), false)?;

    for change in changes {
        work.charge(1)?;
        let in_start = Offset::try_from(change.edited.start).map_err(|_| Error::Internal)?;
        let in_end = Offset::try_from(change.edited.end).map_err(|_| Error::Internal)?;
        let prefix = change
            .before
            .start
            .checked_sub(change.edited.start)
            .ok_or(Error::Internal)?;
        let suffix = change
            .edited
            .end
            .checked_sub(change.before.end)
            .ok_or(Error::Internal)?;
        let rec_out_start = change
            .after
            .start
            .checked_sub(prefix)
            .ok_or(Error::Internal)?;
        let rec_out_end = change
            .after
            .end
            .checked_add(suffix)
            .ok_or(Error::Internal)?;
        let out_start = Offset::try_from(rec_out_start).map_err(|_| Error::Internal)?;
        let out_end = Offset::try_from(rec_out_end).map_err(|_| Error::Internal)?;

        let block = if rule == RuleId::NON_NFC_V1 {
            let orig_seg = pass_input
                .get(change.edited.clone())
                .ok_or(Error::Internal)?;
            let nfc_seg = pass_output
                .get(rec_out_start..rec_out_end)
                .ok_or(Error::Internal)?;
            work.read(orig_seg.len().saturating_add(nfc_seg.len()))?;
            let block = EditBlock::nfc_segment(in_start, orig_seg, out_start, nfc_seg)
                .ok_or(Error::Internal)?;
            let before_start =
                Offset::try_from(change.before.start).map_err(|_| Error::Internal)?;
            let before_end = Offset::try_from(change.before.end).map_err(|_| Error::Internal)?;
            let after_start = Offset::try_from(change.after.start).map_err(|_| Error::Internal)?;
            let after_end = Offset::try_from(change.after.end).map_err(|_| Error::Internal)?;
            if block.before() != (before_start..before_end)
                || block.after() != (after_start..after_end)
            {
                return Err(Error::Internal);
            }
            block
        } else {
            if change.edited != change.before {
                return Err(Error::Internal);
            }
            EditBlock::new(in_start..in_end, out_start..out_end).ok_or(Error::Internal)?
        };
        blocks.push(block);
    }

    let pass = EditPass::new_with_cap(rule, input_len, output_len, blocks, blocks_cap)
        .ok_or(Error::Internal)?;
    let mut replacements = Vec::new();
    let mut replacements_cap = 0usize;
    let edits = pass.edits();
    let mut cursor = 0usize;
    while let Some(first) = edits.get(cursor) {
        work.charge(1)?;
        let out_start = usize::try_from(first.record_after().start).map_err(|_| Error::Internal)?;
        let mut in_end = first.record_before().end;
        let mut out_end = usize::try_from(first.record_after().end).map_err(|_| Error::Internal)?;
        cursor += 1;

        while let Some(next) = edits.get(cursor) {
            if next.record_before().start != in_end {
                break;
            }
            work.charge(1)?;
            in_end = next.record_before().end;
            out_end = usize::try_from(next.record_after().end).map_err(|_| Error::Internal)?;
            cursor += 1;
        }

        let repl_slice = pass_output.get(out_start..out_end).ok_or(Error::Internal)?;
        work.read(repl_slice.len())?;
        let mut owned = String::new();
        let mut owned_cap = 0usize;
        work.push_str_tracked(&mut owned, &mut owned_cap, repl_slice)?;
        work.push_tracked(&mut replacements, &mut replacements_cap, owned)?;
    }

    Ok((pass, replacements))
}
