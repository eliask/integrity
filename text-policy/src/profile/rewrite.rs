use std::{ops::Range, str::Chars};

use crate::{Edit, EditConflictCause, Error, Kind, Work, append, emoji, normalization, push, scan};

pub(super) struct Change {
    pub(super) edited: Range<usize>,
    before: Range<usize>,
    after: Range<usize>,
}

pub(super) enum Failure {
    Error(Error),
    Conflict {
        edit: Edit,
        cause: EditConflictCause,
        sources: Vec<Range<usize>>,
    },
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
    fn replace(&mut self, before: Range<usize>, value: &str, work: &mut Work) -> Result<(), Error> {
        work.charge(1)?;
        if self.changes.is_empty() {
            self.output.clear();
        }
        let prefix = self
            .input
            .get(self.cursor..before.start)
            .ok_or(Error::Internal)?;
        append(self.output, prefix, work, self.limit)?;
        let start = self.output.len();
        append(self.output, value, work, self.limit)?;
        self.cursor = before.end;
        push(
            &mut self.changes,
            Change {
                edited: before.clone(),
                before,
                after: start..self.output.len(),
            },
        )
    }

    fn normalize(
        &mut self,
        start: usize,
        original: &str,
        nfc: &str,
        work: &mut Work,
    ) -> Result<(), Error> {
        self.replace(start..start + original.len(), nfc, work)?;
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

    fn finish(self, work: &mut Work) -> Result<Vec<Change>, Error> {
        if !self.changes.is_empty() {
            let suffix = self.input.get(self.cursor..).ok_or(Error::Internal)?;
            append(self.output, suffix, work, self.limit)?;
        }
        Ok(self.changes)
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
        if from != to {
            break;
        }
        bytes += from.len_utf8();
    }
    Ok(bytes)
}

pub(super) fn apply(
    edit: Edit,
    input: &str,
    output: &mut String,
    limit: usize,
    work: &mut Work,
) -> Result<Vec<Change>, Failure> {
    let mut rewrite = Rewrite {
        input,
        output,
        changes: Vec::new(),
        cursor: 0,
        limit,
    };
    match edit {
        Edit::ToLf => scan::line_breaks(input, true, work, |span, kind, work| {
            if kind != Kind::HardBreak {
                rewrite.replace(span, "\n", work)?;
            }
            Ok(())
        })?,
        Edit::RemoveEmoji => {
            // Validate every original cluster before constructing the output.
            let mut deleted = Vec::new();
            emoji::matches(input, true, work, |cluster, matched, work| {
                work.charge(1)?;
                if cluster == matched {
                    push(&mut deleted, cluster)?;
                    Ok(())
                } else {
                    let mut sources = Vec::new();
                    push(&mut sources, cluster)?;
                    Err(Failure::Conflict {
                        edit,
                        cause: EditConflictCause::SplitsGrapheme,
                        sources,
                    })
                }
            })?;
            for span in deleted {
                rewrite.replace(span, "", work)?;
            }
        }
        Edit::ToNfc => normalization::segments(input, true, work, |at, original, nfc, work| {
            if nfc != original {
                rewrite.normalize(at, original, nfc, work)?;
            }
            Ok(())
        })?,
    }
    let changes = rewrite.finish(work)?;
    if edit == Edit::RemoveEmoji && !changes.is_empty() {
        emoji::matches(output, true, work, |_, matched, work| {
            let mut sources = Vec::new();
            visit_sources(matched, &changes, work, |source| push(&mut sources, source))?;
            Err(Failure::Conflict {
                edit,
                cause: EditConflictCause::CreatesEmoji,
                sources,
            })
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
) -> Result<usize, Error> {
    let index = change_index(offset, start, changes, work)?;
    if let Some(change) = changes.get(index).filter(|c| c.after.start <= offset) {
        return Ok(if start || offset == change.after.start {
            change.before.start
        } else {
            change.before.end
        });
    }
    Ok(index
        .checked_sub(1)
        .and_then(|i| changes.get(i))
        .map_or(offset, |change| {
            change.before.end + (offset - change.after.end)
        }))
}

fn change_index(
    offset: usize,
    start: bool,
    changes: &[Change],
    work: &mut Work,
) -> Result<usize, Error> {
    work.charge(usize::try_from(changes.len().ilog2() + 1).map_err(|_| Error::Internal)?)?;
    Ok(changes.partition_point(|c| c.after.end < offset || (start && c.after.end == offset)))
}

pub(super) fn original_span(
    mut span: Range<usize>,
    maps: &[Vec<Change>],
    work: &mut Work,
) -> Result<Range<usize>, Error> {
    for changes in maps.iter().rev().filter(|changes| !changes.is_empty()) {
        span = source_edge(span.start, true, changes, work)?
            ..source_edge(span.end, false, changes, work)?;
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
        for span in sources {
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
    let index = change_index(span.start, true, changes, work)?;
    let mut start = span.start;
    let mut source = source_edge(start, true, changes, work)?;
    let mut remaining = changes.get(index..).ok_or(Error::Internal)?;
    while let Some((change, rest)) = remaining.split_first() {
        if change.after.start >= span.end {
            break;
        }
        work.charge(1)?;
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
