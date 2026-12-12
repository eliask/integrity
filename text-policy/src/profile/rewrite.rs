use std::{ops::Range, str::Chars};

use crate::{
    Error, Kind, Refusal, RepairConflictCause, Resource, Rule, SourceText, Work, append, emoji,
    grapheme, normalization, push, require, scan,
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

pub(super) fn apply(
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
            if kind != Kind::HardBreak {
                rewrite.replace(span, ['\n'], 1, work)?;
            }
            Ok(())
        })?,
        Rule::Emoji => {
            // Validate every original cluster before constructing the output.
            let mut deleted = Vec::new();
            emoji::matches(input, true, work, |cluster, matched, work| {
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
        Rule::NonNfc => {
            normalization::changes(input, true, work, |at, original, nfc, bytes, work| {
                rewrite.normalize(at, original, nfc, bytes, work)
            })?
        }
        _ => return Err(Error::Internal.into()),
    }
    rewrite.finish(work)?;
    let changes = rewrite.changes;
    if rule == Rule::Emoji && !changes.is_empty() {
        let conflict = |span, cause, work: &mut Work| {
            decide_conflict(cause, work);
            let mut sources = Vec::new();
            visit_sources(span, &changes, work, |source| push(&mut sources, source))?;
            Err(Failure::Conflict(sources))
        };
        let mut gaps = changes.as_slice();
        grapheme::clusters(output, true, work, |base, cluster, work| {
            emoji::cluster_matches(base, cluster, work, |_, matched, work| {
                conflict(matched, RepairConflictCause::CreatesEmoji, work)
            })?;
            let end = base + cluster.len();
            // Whole source clusters were deleted. A surviving cluster that
            // spans a gap joins text that was in different source clusters.
            while !gaps.is_empty() {
                work.read(1)?;
                let (gap, rest) = gaps.split_first().ok_or(Error::Internal)?;
                if gap.after.start > base {
                    if gap.after.start < end {
                        return conflict(
                            base..end,
                            RepairConflictCause::ChangesGraphemeSegmentation,
                            work,
                        );
                    }
                    break;
                }
                gaps = rest;
            }
            Ok(())
        })?;
    }
    Ok(changes)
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
pub(super) fn candidate_range(
    mut span: Range<usize>,
    maps: &[Vec<Change>],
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

    for changes in maps.iter().filter(|changes| !changes.is_empty()) {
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
