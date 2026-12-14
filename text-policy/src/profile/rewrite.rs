use std::{
    ops::Range,
    str::{CharIndices, Chars},
};

use bounded_unicode::Edition;

use crate::{
    EditBlock, EditPass, Error, Kind, Offset, Refusal, RepairConflictCause, Resource, Rule, RuleId,
    SourceText, Work, append, emoji, grapheme, push, require, scan,
};

pub(super) struct Change {
    pub(super) edited: Range<usize>,
    pub(super) before: Range<usize>,
    pub(super) after: Range<usize>,
}

pub(super) enum Failure {
    Error(Error),
    Conflict(Vec<Range<usize>>),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

struct Rewrite<'a> {
    input: &'a str,
    output: &'a mut String,
    changes: Vec<Change>,
    cursor: usize,
    limit: usize,
}

impl Rewrite<'_> {
    fn replace(
        &mut self,
        before: Range<usize>,
        replacement: impl IntoIterator<Item = char>,
        bytes: usize,
        work: &mut Work,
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
        append(self.output, prefix, work, self.limit)?;
        let start = self.output.len();
        work.read(bytes)?;
        self.output
            .try_reserve(bytes)
            .map_err(|_| Error::Internal)?;
        self.output.extend(replacement);
        work.record_scratch_bytes(self.output.len());
        debug_assert_eq!(self.output.len() - start, bytes);
        self.cursor = before.end;
        push(
            &mut self.changes,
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
        work: &mut Work,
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

    fn finish(&mut self, work: &mut Work) -> Result<(), Error> {
        if !self.changes.is_empty() {
            let suffix = self.input.get(self.cursor..).ok_or(Error::Internal)?;
            append(self.output, suffix, work, self.limit)?;
        }
        Ok(())
    }
}

fn common_edge(
    mut before: Chars<'_>,
    mut after: Chars<'_>,
    next: impl Fn(&mut Chars<'_>) -> Option<char>,
    work: &mut Work,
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

pub(super) fn apply_for_edition(
    edition: Edition,
    rule: Rule,
    input: &str,
    output: &mut String,
    limit: usize,
    text: SourceText,
    work: &mut Work,
) -> Result<Vec<Change>, Failure> {
    let mut rewrite = Rewrite {
        input,
        output,
        changes: Vec::new(),
        cursor: 0,
        limit,
    };
    let decide_conflict = |cause, work: &mut Work| {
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
            emoji::matches(edition, input, true, work, |cluster, matched, work| {
                if cluster == matched {
                    work.charge(1)?;
                    push(&mut deleted, cluster)?;
                    Ok(())
                } else {
                    decide_conflict(RepairConflictCause::SplitsGrapheme, work);
                    let mut sources = Vec::new();
                    push(&mut sources, cluster)?;
                    Err(Failure::Conflict(sources))
                }
            })?;
            let mut deleted = deleted.into_iter();
            while !deleted.as_slice().is_empty() {
                work.read(1)?;
                let span = deleted.next().ok_or(Error::Internal)?;
                rewrite.replace(span, [], 0, work)?;
            }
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
    work: &mut Work,
    decide: impl Fn(&mut Work),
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
        let mut sources = Vec::new();
        if let Some(preceding) = preceding {
            push(&mut sources, preceding)?;
        }
        push(&mut sources, start..end)?;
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

    fn has_boundary(&mut self, offset: usize, work: &mut Work) -> Result<bool, Error> {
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

    fn cluster(&mut self, work: &mut Work) -> Result<Range<usize>, Error> {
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
    work: &mut Work,
    decide: impl Fn(&mut Work),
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
                    let mut sources = Vec::new();
                    if old {
                        visit_sources(after.cluster(work)?, changes, work, |source| {
                            push(&mut sources, source)
                        })?;
                    } else {
                        push(&mut sources, before.cluster(work)?)?;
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
    work: &mut Work,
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
    work: &mut Work,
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
    work: &mut Work,
) -> Result<Option<Range<usize>>, Error> {
    fn edge(offset: usize, changes: &[Change], work: &mut Work) -> Result<Option<usize>, Error> {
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
    work: &mut Work,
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
    mut sources: Vec<Range<usize>>,
    maps: &[Vec<Change>],
    work: &mut Work,
) -> Result<Vec<Range<usize>>, Error> {
    for changes in maps.iter().rev().filter(|changes| !changes.is_empty()) {
        let mut previous = Vec::new();
        let mut spans = sources.into_iter();
        while !spans.as_slice().is_empty() {
            work.read(1)?;
            let span = spans.next().ok_or(Error::Internal)?;
            visit_sources(span, changes, work, |source| push(&mut previous, source))?;
        }
        sources = previous;
    }
    Ok(sources)
}

fn visit_sources(
    span: Range<usize>,
    changes: &[Change],
    work: &mut Work,
    mut emit: impl FnMut(Range<usize>) -> Result<(), Error>,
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
            emit(source..change.before.start)?;
        }
        if !change.after.is_empty() {
            emit(change.before.clone())?;
        }
        start = change.after.end;
        source = change.before.end;
    }
    if start < span.end {
        emit(source..source + (span.end - start))?;
    }
    Ok(())
}

pub(super) fn build_pass_provenance(
    rule: RuleId,
    pass_input: &str,
    pass_output: &str,
    changes: &[Change],
    work: &mut Work,
) -> Result<(EditPass, Vec<String>), Error> {
    let input_len = Offset::try_from(pass_input.len()).map_err(|_| Error::Internal)?;
    let output_len = Offset::try_from(pass_output.len()).map_err(|_| Error::Internal)?;
    let mut blocks = Vec::new();
    blocks
        .try_reserve(changes.len())
        .map_err(|_| Error::Internal)?;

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

    let pass = EditPass::new(rule, input_len, output_len, blocks).ok_or(Error::Internal)?;
    let mut replacements = Vec::new();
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
        owned
            .try_reserve(repl_slice.len())
            .map_err(|_| Error::Internal)?;
        owned.push_str(repl_slice);
        push(&mut replacements, owned)?;
    }

    Ok((pass, replacements))
}
