use std::{
    ops::Range,
    str::{CharIndices, Chars},
};

use bounded_unicode::{Edition, grapheme};

use crate::accounting::{Accounting, WorkMeter, require_output_bytes};
use crate::execution::{StorageAccount, TrackedString, grow_tracked_string};
use crate::{
    EditBlock, EditPass, Exhaustion, Offset, RepairConflictCause, RepairRecord, RuleId, checks,
    scan,
};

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

impl PassReplacements {
    pub(crate) fn slice_for_len(&self, cursor: &mut usize, len: usize) -> Option<&str> {
        match self {
            Self::Empty => (len == 0).then_some(""),
            Self::RepeatedByte { byte, buf } => {
                if len <= INLINE_REPEAT_CAP {
                    let static_buf = match *byte {
                        b'\n' => NEWLINES_64,
                        b' ' => SPACES_64,
                        b'-' => HYPHENS_64,
                        _ => return None,
                    };
                    static_buf.get(..len)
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

pub(crate) enum PassOutcome {
    Unchanged,
    Changed {
        pass: EditPass,
        replacements: PassReplacements,
    },
    Conflict {
        cause: RepairConflictCause,
        sources: ConflictSources,
    },
}

enum Failure {
    Exhaustion(Exhaustion),
    Conflict(ConflictSources),
}

impl From<Exhaustion> for Failure {
    fn from(ex: Exhaustion) -> Self {
        Self::Exhaustion(ex)
    }
}

impl From<bounded_unicode::normalization::NormalizationError> for Failure {
    fn from(_: bounded_unicode::normalization::NormalizationError) -> Self {
        Self::Exhaustion(Exhaustion::Internal)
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
}

impl Rewrite<'_> {
    fn write_prefix(
        &mut self,
        before: &Range<usize>,
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<usize, Exhaustion> {
        acct.work.charge_u64(1)?;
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
        acct.work.read(prefix.len())?;
        acct.push_str_tracked(self.output, self.output_cap, prefix)?;
        let out_start = self.output.len();
        acct.work.read(bytes)?;
        acct.reserve_str_tracked(self.output, self.output_cap, bytes)?;
        Ok(out_start)
    }

    fn finish_replacement(
        &mut self,
        before: Range<usize>,
        out_start: usize,
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(Range<Offset>, Range<Offset>), Exhaustion> {
        acct.work.record_scratch_bytes(self.output.len());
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
        self.finish_replacement(before, out_start, bytes, acct)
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
        self.finish_replacement(before, out_start, bytes, acct)
    }

    fn replace(
        &mut self,
        before: Range<usize>,
        replacement: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let (in_range, out_range) = self.write_replacement_str(before, replacement, acct)?;
        let block = EditBlock::new(in_range, out_range).ok_or(Exhaustion::Internal)?;
        acct.push_tracked_sublinear(&mut self.blocks, &mut self.blocks_cap, block)
    }

    fn normalize(
        &mut self,
        start: usize,
        original: &str,
        scalars: &[char],
        bytes: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let (rec_in, rec_out) = self.write_replacement(
            start..start + original.len(),
            scalars.iter().copied(),
            bytes,
            acct,
        )?;
        let out_start = usize::try_from(rec_out.start).map_err(|_| Exhaustion::Internal)?;
        let nfc = self.output.get(out_start..).ok_or(Exhaustion::Internal)?;
        let prefix = common_edge(
            original.chars(),
            nfc.chars(),
            |chars| chars.next(),
            &mut acct.work,
        )?;
        let suffix = common_edge(
            original.get(prefix..).ok_or(Exhaustion::Internal)?.chars(),
            nfc.get(prefix..).ok_or(Exhaustion::Internal)?.chars(),
            |chars| chars.next_back(),
            &mut acct.work,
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
    work: &mut WorkMeter<'_>,
) -> Result<usize, Exhaustion> {
    let mut bytes = 0;
    while !before.as_str().is_empty() && !after.as_str().is_empty() {
        work.charge_u64(1)?;
        let from = next(&mut before).ok_or(Exhaustion::Internal)?;
        let to = next(&mut after).ok_or(Exhaustion::Internal)?;
        work.record_reads(from.len_utf8() + to.len_utf8());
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
) -> Result<PassOutcome, Exhaustion> {
    let mut rewrite = Rewrite {
        input,
        output,
        output_cap,
        blocks: Vec::new(),
        blocks_cap: 0,
        cursor: 0,
        limit,
    };

    let res = run_rewrite(edition, rule, &mut rewrite, acct);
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
            let replacements = match extract_coalesced_replacements(&pass, rewrite.output, acct) {
                Ok(replacements) => replacements,
                Err(ex) => {
                    let (mut blocks, mut cap) = pass.into_parts();
                    acct.release_tracked_vec(&mut blocks, &mut cap);
                    return Err(ex);
                }
            };
            Ok(PassOutcome::Changed { pass, replacements })
        }
        Err(Failure::Conflict(sources)) => {
            rewrite.release_blocks(acct);
            Ok(PassOutcome::Conflict {
                cause: RepairConflictCause::ChangesGraphemeSegmentation,
                sources,
            })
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
) -> Result<(), Failure> {
    let input = rewrite.input;
    match rule {
        RuleId::CR_V1 => {
            let mut chars = input.char_indices();
            while let Some((at, c)) = acct.work.next_char_index(&mut chars)? {
                let span = match c {
                    '\r' => {
                        let next = chars.as_str().as_bytes().first();
                        acct.work.record_reads(usize::from(next.is_some()));
                        if next == Some(&b'\n') {
                            acct.work.next_char_index(&mut chars)?;
                            at..at + 2
                        } else {
                            at..at + 1
                        }
                    }
                    _ => continue,
                };
                rewrite.replace(span, "\n", acct)?;
            }
        }
        RuleId::PASTE_DEBRIS_V1 | RuleId::SPACE_VARIANTS_V1 | RuleId::HYPHEN_VARIANTS_V1 => {
            let mut prev = None;
            let mut non_joiners = checks::NonJoinerScan::new();
            let mut chars = input.char_indices();
            while let Some((at, scalar)) = acct.work.next_char_index(&mut chars)? {
                let previous = prev;
                if !checks::is_unconditional_paste_debris(scalar) {
                    prev = Some(scalar);
                }
                let non_joiner = if rule == RuleId::PASTE_DEBRIS_V1 && scalar == '\u{200C}' {
                    non_joiners.classify(
                        edition,
                        input,
                        at + scalar.len_utf8(),
                        true,
                        &mut acct.work,
                    )?
                } else {
                    None
                };
                if rule == RuleId::PASTE_DEBRIS_V1 {
                    non_joiners.advance(edition, scalar);
                }
                let replacement = match (rule, scalar) {
                    (RuleId::PASTE_DEBRIS_V1, '\u{00AD}' | '\u{2060}' | '\u{FEFF}') => "",
                    (RuleId::PASTE_DEBRIS_V1, '\u{200B}') => {
                        if checks::se_asian_zwsp_context(
                            edition,
                            previous,
                            chars.as_str(),
                            true,
                            &mut acct.work,
                        )? == Some(true)
                        {
                            continue;
                        }
                        ""
                    }
                    (RuleId::PASTE_DEBRIS_V1, '\u{200C}') => {
                        if non_joiner != Some(checks::NonJoinerContext::Debris) {
                            continue;
                        }
                        ""
                    }
                    (
                        RuleId::SPACE_VARIANTS_V1,
                        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}',
                    ) => " ",
                    (RuleId::HYPHEN_VARIANTS_V1, '\u{2010}' | '\u{2011}') => "-",
                    _ => continue,
                };
                rewrite.replace(at..at + scalar.len_utf8(), replacement, acct)?;
            }
        }
        RuleId::LINE_END_WHITESPACE_V1 => {
            check_line_end_marks(edition, input, acct)?;
            let mut run = None;
            let mut chars = input.char_indices();
            while let Some((at, scalar)) = acct.work.next_char_index(&mut chars)? {
                if scan::is_horizontal_whitespace(edition, scalar) {
                    run.get_or_insert(at);
                } else if let Some(start) = run.take()
                    && scan::is_line_break(scalar)
                {
                    rewrite.replace(start..at, "", acct)?;
                }
            }
            if let Some(start) = run {
                rewrite.replace(start..input.len(), "", acct)?;
            }
        }
        RuleId::OUTER_WHITESPACE_V1 => {
            let mut run = None;
            let mut chars = input.char_indices();
            while let Some((at, scalar)) = acct.work.next_char_index(&mut chars)? {
                if crate::Classes::for_edition(edition, scalar).contains(crate::Class::WhiteSpace) {
                    run.get_or_insert(at);
                } else if run.take() == Some(0) {
                    rewrite.replace(0..at, "", acct)?;
                }
            }
            if let Some(start) = run {
                rewrite.replace(start..input.len(), "", acct)?;
            }
        }
        RuleId::NON_NFC_V1 => {
            edition.normalization_changes(input, true, acct, |change, acct| {
                rewrite.normalize(
                    change.start(),
                    change.source(),
                    change.normalized_scalars(),
                    change.normalized_utf8_len(),
                    acct,
                )
            })?;
        }
        _ => return Err(Exhaustion::Internal.into()),
    }
    rewrite.finish(acct)?;
    // CR and CRLF are already whole line-break clusters. NFC preserves
    // grapheme boundaries under canonical equivalence.
    if !rewrite.blocks.is_empty() && !matches!(rule, RuleId::CR_V1 | RuleId::NON_NFC_V1) {
        check_segmentation(edition, input, rewrite.output, &rewrite.blocks, acct)?;
    }
    Ok(())
}

fn uniform_replacement_byte(rule: RuleId) -> Option<u8> {
    match rule {
        RuleId::CR_V1 => Some(b'\n'),
        RuleId::SPACE_VARIANTS_V1 => Some(b' '),
        RuleId::HYPHEN_VARIANTS_V1 => Some(b'-'),
        _ => None,
    }
}

fn extract_coalesced_replacements(
    pass: &EditPass,
    pass_output: &str,
    acct: &mut Accounting<'_>,
) -> Result<PassReplacements, Exhaustion> {
    let edits = pass.edits();
    let mut cursor = 0usize;
    let mut max_run_len = 0usize;
    let mut total_bytes = 0usize;
    while let Some(first) = edits.get(cursor) {
        acct.work.charge_u64(1)?;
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
            acct.work.charge_u64(1)?;
            in_end = next.record_before().end;
            out_end = usize::try_from(next.record_after().end).map_err(|_| Exhaustion::Internal)?;
            cursor += 1;
        }

        let repl_len = out_end.checked_sub(out_start).ok_or(Exhaustion::Internal)?;
        if out_end > pass_output.len() {
            return Err(Exhaustion::Internal);
        }
        acct.work.read(repl_len)?;
        max_run_len = max_run_len.max(repl_len);
        total_bytes = total_bytes
            .checked_add(repl_len)
            .ok_or(Exhaustion::WorkingStorage)?;
    }

    if total_bytes == 0 {
        return Ok(PassReplacements::Empty);
    }

    if let Some(byte) = uniform_replacement_byte(pass.rule()) {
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
) -> Result<(), Failure> {
    // A final cluster can contain whitespace followed by attached marks.
    // Check whether trimming its whitespace would move a boundary.
    let mut boundaries = edition.grapheme_boundaries();
    let mut cluster_start = 0;
    let mut whitespace = None;
    let mut conflict = None;
    let mut end = input.len();
    let mut chars = input.char_indices();
    while let Some((at, scalar)) = acct.work.next_char_index(&mut chars)? {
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

    fn has_boundary(
        &mut self,
        offset: usize,
        work: &mut WorkMeter<'_>,
    ) -> Result<bool, Exhaustion> {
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

    fn cluster(&mut self, work: &mut WorkMeter<'_>) -> Result<Range<Offset>, Exhaustion> {
        let start = self.cluster_start;
        while let Some((at, scalar)) = work.next_char_index(&mut self.chars)? {
            if self.boundaries.starts_cluster(scalar) {
                let s = Offset::try_from(start).map_err(|_| Exhaustion::Internal)?;
                let e = Offset::try_from(at).map_err(|_| Exhaustion::Internal)?;
                return Ok(s..e);
            }
        }
        let s = Offset::try_from(start).map_err(|_| Exhaustion::Internal)?;
        let e = Offset::try_from(self.chars.offset()).map_err(|_| Exhaustion::Internal)?;
        Ok(s..e)
    }
}

fn check_segmentation(
    edition: Edition,
    input: &str,
    output: &str,
    blocks: &[EditBlock],
    acct: &mut Accounting<'_>,
) -> Result<(), Failure> {
    let mut before = BoundaryCursor::new(edition, input);
    let mut after = BoundaryCursor::new(edition, output);
    let mut edits = blocks.iter();
    let (mut start, mut mapped_start) = (0usize, 0usize);
    loop {
        let block = acct.work.next_entry(&mut edits)?;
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
                let old = before.has_boundary(offset, &mut acct.work)?;
                let new = after.has_boundary(mapped_start + (offset - start), &mut acct.work)?;
                if old != new && !(offset == end && new && shortens_cluster) {
                    let mut sources = ConflictSources::new();
                    let res = if old {
                        match after.cluster(&mut acct.work) {
                            Ok(cluster) => visit_sources(cluster, blocks, &mut sources, acct),
                            Err(ex) => Err(ex),
                        }
                    } else {
                        match before.cluster(&mut acct.work) {
                            Ok(cluster) => sources.push(cluster, acct),
                            Err(ex) => Err(ex),
                        }
                    };
                    if let Err(ex) = res {
                        sources.release(acct);
                        return Err(ex.into());
                    }
                    return Err(Failure::Conflict(sources));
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
    Ok(())
}

// Endpoints inside a replacement point to the whole replaced span. A deletion
// has two edges at the same offset, so a start takes the right edge and an end
// takes the left edge.
fn source_edge(
    offset: Offset,
    start: bool,
    blocks: &[EditBlock],
    work: &mut WorkMeter<'_>,
) -> Result<(usize, Offset), Exhaustion> {
    let (index, previous, next) = adjacent_blocks(blocks, work, |block| {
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
fn adjacent_blocks<'a>(
    blocks: &'a [EditBlock],
    work: &mut WorkMeter<'_>,
    mut before: impl FnMut(&EditBlock) -> bool,
) -> Result<(usize, Option<&'a EditBlock>, Option<&'a EditBlock>), Exhaustion> {
    let (mut lo, mut hi) = (0, blocks.len());
    let (mut previous, mut next) = (None, None);
    while lo < hi {
        let middle = lo + (hi - lo) / 2;
        work.read(1)?;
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
    let (index, mut source) = source_edge(start, true, blocks, &mut acct.work)?;
    let mut remaining = blocks.get(index..).ok_or(Exhaustion::Internal)?;
    while !remaining.is_empty() {
        acct.work.read(1)?;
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
