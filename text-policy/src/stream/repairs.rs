//! Resumable, chunk-invariant streaming implementations of all 15 `core` repair rules plus
//! `LineEndMarksCheck` and lazy `StreamingSegCheck`.
//!
//! Each repair machine emits [`RepairChunk`] events (`Keep`, `KeepRepeat`, `Edit`, `DeleteRepeat`)
//! in strictly ascending input-offset order. Mandatory lookahead buffers for the non-constant
//! cases (`non-nfc`, deferred `paste-debris` non-joiners, heterogeneous `line-end-whitespace`
//! and `outer-whitespace`) are charged to [`Accounting`] before allocating and fail closed on
//! capacity exhaustion.

use std::ops::Range;
use std::str::Chars;

use bounded_unicode::{NormalizationScratch, ScriptSet, grapheme};

use crate::accounting::{Accounting, AccountingMatchMeter};
use crate::admission::MAX_LOCATION_SPANS;
use crate::matchers::context::{
    ZeroWidthSpaceContext, in_zero_width_run_pub, is_cjk_context_scalar, is_jamo_separation,
    is_line_break, is_regional_indicator, is_word_joining_window, non_joiner_unresolved,
    opens_text_pub, passed_by_debris_test_pub, zwsp_classify_with_after,
};
use crate::matchers::core::ScalarFacts;
use crate::matchers::{
    APOSTROPHE, Start, apostrophe_variants_trigger, cr_trigger, is_direction_mark_pub,
    is_hyphen_variant, is_latin_ligature, is_soft_hyphen, line_end_whitespace_trigger,
    opens_apostrophe, outer_whitespace_trigger, paste_debris_trigger, repeated_spaces_trigger,
    space_variants_trigger, word_joiners_trigger,
};
use crate::{Edition, Exhaustion, RuleId};

/// One ordered piece of a repair pass's output.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RepairChunk<'a> {
    /// Unchanged bytes covering `in_start..in_end`.
    Keep { in_start: u64, text: &'a str },
    /// Homogeneous unchanged run of `count` copies of `scalar` starting at `in_start`.
    KeepRepeat {
        in_start: u64,
        scalar: char,
        count: u64,
    },
    /// Replacement of `in_start..in_end` with `replacement`. `prefix` and `suffix` are unchanged
    /// edge byte lengths (nonzero only for `non-nfc`).
    Edit {
        in_start: u64,
        in_end: u64,
        before_char: Option<char>,
        replacement: &'a str,
        prefix: usize,
        suffix: usize,
    },
    /// Homogeneous deletion of `count` copies of `scalar` starting at `in_start`.
    DeleteRepeat {
        in_start: u64,
        scalar: char,
        count: u64,
    },
}

/// Sink receiving ordered [`RepairChunk`]s from a repair machine.
pub(crate) type RepairSink<'s> =
    dyn FnMut(RepairChunk<'_>, &mut Accounting<'_>) -> Result<(), Exhaustion> + 's;

/// Stack-bounded builder for the source ranges of one structural repair conflict.
#[derive(Clone, Debug)]
pub(crate) struct ConflictBuilder {
    ranges: [Range<u64>; MAX_LOCATION_SPANS + 1],
    len: u8,
    covering: Option<Range<u64>>,
}

impl ConflictBuilder {
    pub(crate) const fn new() -> Self {
        Self {
            ranges: [const { 0..0 }; MAX_LOCATION_SPANS + 1],
            len: 0,
            covering: None,
        }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.len == 0 && self.covering.is_none()
    }

    pub(crate) const fn is_covering(&self) -> bool {
        self.covering.is_some()
    }

    pub(crate) fn clear(&mut self) {
        self.len = 0;
        self.covering = None;
    }

    pub(crate) fn push(&mut self, range: Range<u64>) {
        if range.start >= range.end {
            return;
        }
        if let Some(cov) = &mut self.covering {
            cov.start = cov.start.min(range.start);
            cov.end = cov.end.max(range.end);
            return;
        }
        let n = usize::from(self.len);
        // Merge with overlapping/adjacent existing entry (usually the last).
        if n > 0
            && let Some(last) = self.ranges.get_mut(n - 1)
            && range.start <= last.end
            && last.start <= range.end
        {
            last.start = last.start.min(range.start);
            last.end = last.end.max(range.end);
            return;
        }
        if n < self.ranges.len() {
            if let Some(slot) = self.ranges.get_mut(n) {
                *slot = range;
                self.len += 1;
            }
            return;
        }
        // Exceeded MAX_LOCATION_SPANS + 1: collapse to covering span.
        let mut start = range.start;
        let mut end = range.end;
        for r in &self.ranges {
            start = start.min(r.start);
            end = end.max(r.end);
        }
        self.len = 0;
        self.covering = Some(start..end);
    }

    pub(crate) fn bounds(&self) -> Option<Range<u64>> {
        if let Some(cov) = &self.covering {
            return Some(cov.clone());
        }
        let n = usize::from(self.len);
        if n == 0 {
            return None;
        }
        let first = self.ranges.first()?;
        let last = self.ranges.get(n - 1)?;
        Some(first.start..last.end)
    }

    pub(crate) fn as_slice(&self) -> &[Range<u64>] {
        if let Some(cov) = &self.covering {
            return std::slice::from_ref(cov);
        }
        self.ranges.get(..usize::from(self.len)).unwrap_or(&[])
    }
}

/// One structural repair conflict reported in this pass's input coordinates.
#[derive(Clone, Debug)]
pub(crate) struct RepairConflict {
    pub(crate) sources: ConflictBuilder,
    pub(crate) edited: Option<Range<u64>>,
    pub(crate) edited_char: Option<char>,
}

/// Sink receiving structural conflicts. Returns `Ok(true)` to keep scanning or `Ok(false)` to
/// stop early.
pub(crate) type ConflictCallback<'s> =
    dyn FnMut(RepairConflict, &mut Accounting<'_>) -> Result<bool, Exhaustion> + 's;

/// Emit one unchanged scalar as `RepairChunk::Keep`.
#[inline]
fn emit_keep_char(
    in_start: u64,
    scalar: char,
    acct: &mut Accounting<'_>,
    emit: &mut RepairSink<'_>,
) -> Result<(), Exhaustion> {
    let mut buf = [0u8; 4];
    let text = scalar.encode_utf8(&mut buf);
    emit(RepairChunk::Keep { in_start, text }, acct)
}

/// Emit a single replacement edit.
#[inline]
fn emit_edit(
    in_start: u64,
    in_end: u64,
    before_char: Option<char>,
    replacement: &str,
    acct: &mut Accounting<'_>,
    emit: &mut RepairSink<'_>,
) -> Result<(), Exhaustion> {
    emit(
        RepairChunk::Edit {
            in_start,
            in_end,
            before_char,
            replacement,
            prefix: 0,
            suffix: 0,
        },
        acct,
    )
}

/// Push a scalar into a stack-encoded `RepairChunk::Keep` or `KeepRepeat`.
#[inline]
fn emit_keep_repeat(
    in_start: u64,
    scalar: char,
    count: u64,
    acct: &mut Accounting<'_>,
    emit: &mut RepairSink<'_>,
) -> Result<(), Exhaustion> {
    if count == 0 {
        return Ok(());
    }
    if count == 1 {
        emit_keep_char(in_start, scalar, acct, emit)
    } else {
        emit(
            RepairChunk::KeepRepeat {
                in_start,
                scalar,
                count,
            },
            acct,
        )
    }
}

/// Push a homogeneous deletion run.
#[inline]
fn emit_delete_repeat(
    in_start: u64,
    scalar: char,
    count: u64,
    acct: &mut Accounting<'_>,
    emit: &mut RepairSink<'_>,
) -> Result<(), Exhaustion> {
    if count == 0 {
        return Ok(());
    }
    if count == 1 {
        emit_edit(
            in_start,
            in_start.saturating_add(scalar.len_utf8() as u64),
            Some(scalar),
            "",
            acct,
            emit,
        )
    } else {
        emit(
            RepairChunk::DeleteRepeat {
                in_start,
                scalar,
                count,
            },
            acct,
        )
    }
}

/// Trigger mask for the preliminary repair rules on one scalar.
#[inline]
pub(crate) fn prelim_trigger_mask(
    edition: Edition,
    scalar: char,
    facts: ScalarFacts,
    enabled_prelim: u16,
) -> u16 {
    if enabled_prelim == 0 {
        return 0;
    }
    let mut mask = 0u16;
    if (enabled_prelim & prelim_bit(RuleId::CR)) != 0 && cr_trigger(scalar) {
        mask |= prelim_bit(RuleId::CR);
    }
    if (enabled_prelim & prelim_bit(RuleId::CONTROLS_EXCEPT_LF)) != 0 && scalar == '\t' {
        mask |= prelim_bit(RuleId::CONTROLS_EXCEPT_LF);
    }
    if (enabled_prelim & prelim_bit(RuleId::SOFT_HYPHENS)) != 0 && is_soft_hyphen(scalar) {
        mask |= prelim_bit(RuleId::SOFT_HYPHENS);
    }
    if (enabled_prelim & prelim_bit(RuleId::DIRECTION_MARKS)) != 0 && is_direction_mark_pub(scalar)
    {
        mask |= prelim_bit(RuleId::DIRECTION_MARKS);
    }
    if (enabled_prelim & prelim_bit(RuleId::PASTE_DEBRIS)) != 0 && paste_debris_trigger(scalar) {
        mask |= prelim_bit(RuleId::PASTE_DEBRIS);
    }
    if (enabled_prelim & prelim_bit(RuleId::WORD_JOINERS)) != 0 && word_joiners_trigger(scalar) {
        mask |= prelim_bit(RuleId::WORD_JOINERS);
    }
    if (enabled_prelim & prelim_bit(RuleId::SPACE_VARIANTS)) != 0 && space_variants_trigger(scalar)
    {
        mask |= prelim_bit(RuleId::SPACE_VARIANTS);
    }
    if (enabled_prelim & prelim_bit(RuleId::IDEOGRAPHIC_SPACE)) != 0 && scalar == '\u{3000}' {
        mask |= prelim_bit(RuleId::IDEOGRAPHIC_SPACE);
    }
    if (enabled_prelim & prelim_bit(RuleId::HYPHEN_VARIANTS)) != 0 && is_hyphen_variant(scalar) {
        mask |= prelim_bit(RuleId::HYPHEN_VARIANTS);
    }
    if (enabled_prelim & prelim_bit(RuleId::LINE_END_WHITESPACE)) != 0
        && line_end_whitespace_trigger(scalar, facts)
    {
        mask |= prelim_bit(RuleId::LINE_END_WHITESPACE);
    }
    if (enabled_prelim & prelim_bit(RuleId::OUTER_WHITESPACE)) != 0
        && outer_whitespace_trigger(scalar, facts)
    {
        mask |= prelim_bit(RuleId::OUTER_WHITESPACE);
    }
    if (enabled_prelim & prelim_bit(RuleId::REPEATED_SPACES)) != 0
        && repeated_spaces_trigger(scalar, facts)
    {
        mask |= prelim_bit(RuleId::REPEATED_SPACES);
    }
    if (enabled_prelim & prelim_bit(RuleId::LATIN_LIGATURES)) != 0
        && is_latin_ligature(edition, scalar)
    {
        mask |= prelim_bit(RuleId::LATIN_LIGATURES);
    }
    if (enabled_prelim & prelim_bit(RuleId::APOSTROPHE_VARIANTS)) != 0
        && apostrophe_variants_trigger(scalar)
    {
        mask |= prelim_bit(RuleId::APOSTROPHE_VARIANTS);
    }
    mask
}

/// Bit position of a preliminary repair rule in `PRELIMINARY_REPAIR_ORDER`.
#[inline]
pub(crate) const fn prelim_bit(rule: RuleId) -> u16 {
    match rule {
        RuleId::CR => 1 << 0,
        RuleId::CONTROLS_EXCEPT_LF => 1 << 1,
        RuleId::SOFT_HYPHENS => 1 << 2,
        RuleId::DIRECTION_MARKS => 1 << 3,
        RuleId::PASTE_DEBRIS => 1 << 4,
        RuleId::WORD_JOINERS => 1 << 5,
        RuleId::SPACE_VARIANTS => 1 << 6,
        RuleId::IDEOGRAPHIC_SPACE => 1 << 7,
        RuleId::HYPHEN_VARIANTS => 1 << 8,
        RuleId::LINE_END_WHITESPACE => 1 << 9,
        RuleId::OUTER_WHITESPACE => 1 << 10,
        RuleId::REPEATED_SPACES => 1 << 11,
        RuleId::LATIN_LIGATURES => 1 << 12,
        RuleId::APOSTROPHE_VARIANTS => 1 << 13,
        _ => 0,
    }
}

/// Common edge length calculation matching canonical NFC edit trimming.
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

// ---------------------------------------------------------------------------------------------
// Sliding minimal context for waking idle repair machines
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RepairContext {
    pub(crate) prev: Option<char>,
    pub(crate) prev2: Option<char>,
    pub(crate) prev3: Option<char>,
    pub(crate) prev_non_mark: Option<char>,
    pub(crate) seen_any: bool,
    pub(crate) prev_non_zwnj: Option<char>,
    pub(crate) prev2_non_zwnj: Option<char>,
    pub(crate) prev_non_zwnj_is_mark: bool,
    pub(crate) prev_non_mark_non_zwnj: Option<char>,
    pub(crate) prev_non_mark_non_sig: Option<char>,
    pub(crate) prev_debris_side: Option<char>,
    pub(crate) prev_zwsp_side: Option<char>,
    pub(crate) prev_non_zwsp_wj: Option<char>,
}

impl RepairContext {
    pub(crate) const fn new() -> Self {
        Self {
            prev: None,
            prev2: None,
            prev3: None,
            prev_non_mark: None,
            seen_any: false,
            prev_non_zwnj: None,
            prev2_non_zwnj: None,
            prev_non_zwnj_is_mark: false,
            prev_non_mark_non_zwnj: None,
            prev_non_mark_non_sig: None,
            prev_debris_side: None,
            prev_zwsp_side: None,
            prev_non_zwsp_wj: None,
        }
    }

    #[inline]
    pub(crate) fn advance(&mut self, scalar: char, is_mark: bool, start_mode: Start) {
        let signature = !self.seen_any && start_mode == Start::Input && scalar == '\u{FEFF}';
        self.prev3 = self.prev2;
        self.prev2 = self.prev;
        self.prev = Some(scalar);
        self.seen_any = true;
        if !is_mark {
            self.prev_non_mark = Some(scalar);
        }
        if !matches!(scalar, '\u{200B}' | '\u{2060}') {
            self.prev_non_zwsp_wj = Some(scalar);
        }
        if !signature {
            if scalar != '\u{200C}' {
                self.prev2_non_zwnj = self.prev_non_zwnj;
                self.prev_non_zwnj = Some(scalar);
                self.prev_non_zwnj_is_mark = is_mark;
                if !is_mark {
                    self.prev_non_mark_non_zwnj = Some(scalar);
                }
            }
            if !is_mark {
                self.prev_non_mark_non_sig = Some(scalar);
                if !matches!(scalar, '\u{200B}' | '\u{200C}' | '\u{2060}') {
                    self.prev_debris_side = Some(scalar);
                }
            }
            if !matches!(scalar, '\u{200B}' | '\u{2060}') {
                self.prev_zwsp_side = Some(scalar);
            }
        }
    }

    #[inline]
    pub(crate) fn sync_boring_run(
        &mut self,
        has_bytes: bool,
        tail: &crate::compiled_skim::BoringTailCtx,
    ) {
        match tail.last3 {
            [Some(p3), Some(p2), Some(p1)] => {
                self.prev3 = Some(p3);
                self.prev2 = Some(p2);
                self.prev = Some(p1);
                self.prev2_non_zwnj = Some(p2);
                self.prev_non_zwnj = Some(p1);
            }
            [None, Some(p2), Some(p1)] => {
                self.prev3 = self.prev;
                self.prev2 = Some(p2);
                self.prev = Some(p1);
                self.prev2_non_zwnj = Some(p2);
                self.prev_non_zwnj = Some(p1);
            }
            [None, None, Some(p1)] => {
                self.prev3 = self.prev2;
                self.prev2 = self.prev;
                self.prev = Some(p1);
                self.prev2_non_zwnj = self.prev_non_zwnj;
                self.prev_non_zwnj = Some(p1);
            }
            _ => {}
        }
        let last = tail.last_char;
        self.prev_non_mark = Some(last);
        self.seen_any = has_bytes;
        self.prev_non_zwnj_is_mark = false;
        self.prev_non_mark_non_zwnj = Some(last);
        self.prev_non_mark_non_sig = Some(last);
        self.prev_debris_side = Some(last);
        self.prev_zwsp_side = Some(last);
        self.prev_non_zwsp_wj = Some(last);
    }
}

// ---------------------------------------------------------------------------------------------
// 1. CR
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(crate) struct CrRepair {
    pending_cr: Option<u64>,
}

impl CrRepair {
    pub(crate) const fn new() -> Self {
        Self { pending_cr: None }
    }

    #[inline]
    pub(crate) fn is_idle(&self) -> bool {
        self.pending_cr.is_none()
    }

    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(cr_start) = self.pending_cr.take() {
            if scalar == '\n' {
                return emit_edit(cr_start, in_end, Some('\r'), "\n", acct, emit);
            }
            emit_edit(
                cr_start,
                cr_start.saturating_add(1),
                Some('\r'),
                "\n",
                acct,
                emit,
            )?;
        }
        if scalar == '\r' {
            self.pending_cr = Some(in_start);
            Ok(())
        } else {
            emit_keep_char(in_start, scalar, acct, emit)
        }
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(cr_start) = self.pending_cr.take() {
            emit_edit(
                cr_start,
                cr_start.saturating_add(1),
                Some('\r'),
                "\n",
                acct,
                emit,
            )?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// 5. PASTE_DEBRIS (metered FIFO queue for deferred Case 2 non-joiner runs)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum DebrisItem {
    Keep {
        start: u64,
        scalar: char,
        count: u64,
    },
    Delete {
        start: u64,
        scalar: char,
        count: u64,
    },
    Zwsp {
        start: u64,
        count: u64,
        before: Option<char>,
        seen_zwsp_before: bool,
        resolved_after: Option<Option<char>>,
    },
    Zwnj {
        start: u64,
        count: u64,
        resolved_debris: Option<bool>,
    },
}

pub(crate) struct PasteDebrisRepair {
    edition: Edition,
    start_mode: Start,
    back3: Option<char>,
    back2: Option<char>,
    back1: Option<char>,
    win: [(char, u64, u64); 4],
    win_len: usize,
    seen_any: bool,
    repeated: Option<char>,
    nj_recent: [Option<char>; 2],
    nj_base: Option<char>,
    nj_mark_base: Option<char>,
    nj_debris_side: Option<char>,
    zwsp_before: Option<char>,
    zwsp_seen: bool,
    inline: [DebrisItem; 2],
    inline_len: usize,
    overflow: Vec<DebrisItem>,
    overflow_head: usize,
    overflow_cap: usize,
    has_unresolved_zwsp: bool,
    has_unresolved_zwnj: bool,
}

impl PasteDebrisRepair {
    pub(crate) const fn new(edition: Edition, start_mode: Start) -> Self {
        Self {
            edition,
            start_mode,
            back3: None,
            back2: None,
            back1: None,
            win: [('\0', 0, 0); 4],
            win_len: 0,
            seen_any: false,
            repeated: None,
            nj_recent: [None, None],
            nj_base: None,
            nj_mark_base: None,
            nj_debris_side: None,
            zwsp_before: None,
            zwsp_seen: false,
            inline: [DebrisItem::Keep {
                start: 0,
                scalar: '\0',
                count: 0,
            }; 2],
            inline_len: 0,
            overflow: Vec::new(),
            overflow_head: 0,
            overflow_cap: 0,
            has_unresolved_zwsp: false,
            has_unresolved_zwnj: false,
        }
    }

    pub(crate) const fn set_start_mode(&mut self, start_mode: Start) {
        self.start_mode = start_mode;
    }

    #[inline]
    pub(crate) fn is_idle(&self) -> bool {
        self.win_len == 0 && self.pending_is_empty()
    }

    #[inline]
    fn pending_is_empty(&self) -> bool {
        self.inline_len == 0 && self.overflow_head >= self.overflow.len()
    }

    pub(crate) fn seed_from_ctx(&mut self, ctx: &RepairContext) {
        self.back3 = ctx.prev3;
        self.back2 = ctx.prev2;
        self.back1 = ctx.prev;
        self.seen_any = ctx.seen_any;
        self.repeated = ctx.prev_non_zwsp_wj;
        self.nj_recent = [ctx.prev_non_zwnj, ctx.prev2_non_zwnj];
        self.nj_base = ctx.prev_non_mark_non_zwnj;
        self.nj_mark_base = if ctx.prev_non_zwnj_is_mark {
            ctx.prev_non_mark_non_zwnj
        } else {
            None
        };
        self.nj_debris_side = ctx.prev_debris_side;
        self.zwsp_before = ctx.prev_zwsp_side;
        self.zwsp_seen = false;
    }

    pub(crate) fn release(&mut self, acct: &mut Accounting<'_>) {
        if self.overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.overflow, &mut self.overflow_cap);
        }
        self.overflow_head = 0;
    }

    fn flush_ready(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        let edition = self.edition;
        while self.inline_len > 0 {
            let Some(&front) = self.inline.first() else {
                break;
            };
            let ready = match front {
                DebrisItem::Keep { .. } | DebrisItem::Delete { .. } => true,
                DebrisItem::Zwsp { resolved_after, .. } => resolved_after.is_some(),
                DebrisItem::Zwnj {
                    resolved_debris, ..
                } => resolved_debris.is_some(),
            };
            if !ready {
                break;
            }
            for i in 1..self.inline_len {
                if let Some(&next) = self.inline.get(i)
                    && let Some(dst) = self.inline.get_mut(i - 1)
                {
                    *dst = next;
                }
            }
            self.inline_len -= 1;
            if self.overflow_head < self.overflow.len() {
                if let Some(&first_ov) = self.overflow.get(self.overflow_head)
                    && let Some(dst) = self.inline.get_mut(self.inline_len)
                {
                    *dst = first_ov;
                    self.inline_len += 1;
                }
                self.overflow_head += 1;
            }
            match front {
                DebrisItem::Keep {
                    start,
                    scalar,
                    count,
                } => emit_keep_repeat(start, scalar, count, acct, emit)?,
                DebrisItem::Delete {
                    start,
                    scalar,
                    count,
                } => emit_delete_repeat(start, scalar, count, acct, emit)?,
                DebrisItem::Zwsp {
                    start,
                    count,
                    before,
                    seen_zwsp_before,
                    resolved_after: Some(after),
                } => {
                    // For i == 0: check with `seen_zwsp_before`. For i >= 1: `seen_zwsp_before` is
                    // always true (repeated ZWSP after the first).
                    let first_ctx =
                        zwsp_classify_with_after(edition, before, after, seen_zwsp_before);
                    let first_del = !matches!(
                        first_ctx,
                        ZeroWidthSpaceContext::WordBreak
                            | ZeroWidthSpaceContext::JamoSeparation
                            | ZeroWidthSpaceContext::ViramaBoundary
                    );
                    if first_del {
                        emit_delete_repeat(start, '\u{200B}', 1, acct, emit)?;
                    } else {
                        emit_keep_char(start, '\u{200B}', acct, emit)?;
                    }
                    if count > 1 {
                        let rest_ctx = zwsp_classify_with_after(edition, before, after, true);
                        let rest_del = !matches!(
                            rest_ctx,
                            ZeroWidthSpaceContext::WordBreak
                                | ZeroWidthSpaceContext::JamoSeparation
                                | ZeroWidthSpaceContext::ViramaBoundary
                        );
                        let rest_start = start.saturating_add(3);
                        if rest_del {
                            emit_delete_repeat(rest_start, '\u{200B}', count - 1, acct, emit)?;
                        } else {
                            emit_keep_repeat(rest_start, '\u{200B}', count - 1, acct, emit)?;
                        }
                    }
                }
                DebrisItem::Zwnj {
                    start,
                    count,
                    resolved_debris: Some(true),
                } => {
                    emit_delete_repeat(start, '\u{200C}', count, acct, emit)?;
                }
                DebrisItem::Zwnj {
                    start,
                    count,
                    resolved_debris: Some(false),
                } => {
                    emit_keep_repeat(start, '\u{200C}', count, acct, emit)?;
                }
                _ => {}
            }
        }
        if self.pending_is_empty() {
            self.has_unresolved_zwsp = false;
            self.has_unresolved_zwnj = false;
            self.overflow_head = 0;
            if self.overflow_cap > 0 {
                acct.release_tracked_vec(&mut self.overflow, &mut self.overflow_cap);
            }
        }
        Ok(())
    }

    fn push_item(
        &mut self,
        item: DebrisItem,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.pending_is_empty() {
            match item {
                DebrisItem::Keep {
                    start,
                    scalar,
                    count,
                } => return emit_keep_repeat(start, scalar, count, acct, emit),
                DebrisItem::Delete {
                    start,
                    scalar,
                    count,
                } => return emit_delete_repeat(start, scalar, count, acct, emit),
                _ => {}
            }
        }
        let last_mut = if self.overflow_head < self.overflow.len() {
            self.overflow.last_mut()
        } else {
            self.inline_len
                .checked_sub(1)
                .and_then(|i| self.inline.get_mut(i))
        };
        if let Some(last) = last_mut {
            match (last, item) {
                (
                    DebrisItem::Keep {
                        start: ls,
                        scalar: lch,
                        count: lc,
                    },
                    DebrisItem::Keep {
                        start: ns,
                        scalar: nch,
                        count: nc,
                    },
                ) if *lch == nch && *ls + *lc * (lch.len_utf8() as u64) == ns => {
                    *lc = lc.saturating_add(nc);
                    return Ok(());
                }
                (
                    DebrisItem::Delete {
                        start: ls,
                        scalar: lch,
                        count: lc,
                    },
                    DebrisItem::Delete {
                        start: ns,
                        scalar: nch,
                        count: nc,
                    },
                ) if *lch == nch && *ls + *lc * (lch.len_utf8() as u64) == ns => {
                    *lc = lc.saturating_add(nc);
                    return Ok(());
                }
                (
                    DebrisItem::Zwsp {
                        start: ls,
                        count: lc,
                        before: lb,
                        resolved_after: None,
                        ..
                    },
                    DebrisItem::Zwsp {
                        start: ns,
                        before: nb,
                        resolved_after: None,
                        ..
                    },
                ) if *lb == nb && *ls + *lc * 3 == ns => {
                    *lc = lc.saturating_add(1);
                    return Ok(());
                }
                (
                    DebrisItem::Zwnj {
                        start: ls,
                        count: lc,
                        resolved_debris: None,
                    },
                    DebrisItem::Zwnj {
                        start: ns,
                        count: _,
                        resolved_debris: None,
                    },
                ) if *ls + *lc * 3 == ns => {
                    *lc = lc.saturating_add(1);
                    return Ok(());
                }
                _ => {}
            }
        }
        match item {
            DebrisItem::Zwsp {
                resolved_after: None,
                ..
            } => self.has_unresolved_zwsp = true,
            DebrisItem::Zwnj {
                resolved_debris: None,
                ..
            } => self.has_unresolved_zwnj = true,
            _ => {}
        }
        if self.inline_len < self.inline.len() && self.overflow_head >= self.overflow.len() {
            if let Some(slot) = self.inline.get_mut(self.inline_len) {
                *slot = item;
                self.inline_len += 1;
            }
            Ok(())
        } else {
            acct.push_tracked(&mut self.overflow, &mut self.overflow_cap, item)
        }
    }

    fn resolve_zwsp(&mut self, after: Option<char>) {
        if !self.has_unresolved_zwsp {
            return;
        }
        for item in self
            .inline
            .iter_mut()
            .take(self.inline_len)
            .chain(self.overflow.iter_mut().skip(self.overflow_head))
        {
            if let DebrisItem::Zwsp { resolved_after, .. } = item
                && resolved_after.is_none()
            {
                *resolved_after = Some(after);
            }
        }
        self.has_unresolved_zwsp = false;
    }

    fn resolve_zwnj(&mut self, after_non_debris: Option<char>) {
        if !self.has_unresolved_zwnj {
            return;
        }
        let edition = self.edition;
        let opens = after_non_debris.is_none_or(|c| opens_text_pub(edition, c));
        for item in self
            .inline
            .iter_mut()
            .take(self.inline_len)
            .chain(self.overflow.iter_mut().skip(self.overflow_head))
        {
            if let DebrisItem::Zwnj {
                resolved_debris, ..
            } = item
                && resolved_debris.is_none()
            {
                *resolved_debris = Some(opens);
            }
        }
        self.has_unresolved_zwnj = false;
    }

    #[allow(clippy::indexing_slicing)]
    fn drain_window(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        while self.win_len > 0 {
            let (ch, start, _end) = self.win[0];
            let need_ahead = match ch {
                '\u{2060}' => 3,
                '\u{200C}' => 1,
                _ => 0,
            };
            if !eof && self.win_len <= need_ahead {
                break;
            }
            let after = (self.win_len > 1).then(|| self.win[1].0);
            let ahead2 = (self.win_len > 2).then(|| self.win[2].0);
            let ahead3 = (self.win_len > 3).then(|| self.win[3].0);
            let signature =
                !self.seen_any && start == 0 && self.start_mode == Start::Input && ch == '\u{FEFF}';
            self.seen_any = true;

            if !signature {
                if self.has_unresolved_zwsp && !in_zero_width_run_pub(ch) {
                    self.resolve_zwsp(Some(ch));
                }
                if self.has_unresolved_zwnj && !passed_by_debris_test_pub(self.edition, ch) {
                    self.resolve_zwnj(Some(ch));
                }
                self.flush_ready(acct, emit)?;
            }

            match ch {
                '\u{200B}' => {
                    self.push_item(
                        DebrisItem::Zwsp {
                            start,
                            count: 1,
                            before: self.zwsp_before,
                            seen_zwsp_before: self.zwsp_seen,
                            resolved_after: None,
                        },
                        acct,
                        emit,
                    )?;
                }
                '\u{200C}' => {
                    let next_is_mark = after.is_some_and(|n| self.edition.unicode().is_mark(n));
                    let unresolved = non_joiner_unresolved(
                        self.edition,
                        self.nj_recent[0],
                        self.nj_recent[1],
                        self.nj_mark_base,
                    );
                    if !next_is_mark && unresolved.is_none() {
                        if self
                            .nj_debris_side
                            .is_none_or(|b| opens_text_pub(self.edition, b))
                        {
                            self.push_item(
                                DebrisItem::Delete {
                                    start,
                                    scalar: ch,
                                    count: 1,
                                },
                                acct,
                                emit,
                            )?;
                        } else {
                            self.push_item(
                                DebrisItem::Zwnj {
                                    start,
                                    count: 1,
                                    resolved_debris: None,
                                },
                                acct,
                                emit,
                            )?;
                        }
                    } else {
                        self.push_item(
                            DebrisItem::Keep {
                                start,
                                scalar: ch,
                                count: 1,
                            },
                            acct,
                            emit,
                        )?;
                    }
                }
                '\u{2060}' => {
                    let debris = !is_word_joining_window(
                        self.edition,
                        self.back3,
                        self.back2,
                        self.back1,
                        after,
                        ahead2,
                        ahead3,
                    ) && !is_jamo_separation(self.back1, after);
                    let item = if debris {
                        DebrisItem::Delete {
                            start,
                            scalar: ch,
                            count: 1,
                        }
                    } else {
                        DebrisItem::Keep {
                            start,
                            scalar: ch,
                            count: 1,
                        }
                    };
                    self.push_item(item, acct, emit)?;
                }
                '\u{FEFF}' if signature => {
                    self.push_item(
                        DebrisItem::Delete {
                            start,
                            scalar: ch,
                            count: 1,
                        },
                        acct,
                        emit,
                    )?;
                }
                '\u{00AD}' | '\u{200E}' | '\u{200F}' | '\u{061C}' if self.repeated == Some(ch) => {
                    self.push_item(
                        DebrisItem::Delete {
                            start,
                            scalar: ch,
                            count: 1,
                        },
                        acct,
                        emit,
                    )?;
                }
                _ => {
                    self.push_item(
                        DebrisItem::Keep {
                            start,
                            scalar: ch,
                            count: 1,
                        },
                        acct,
                        emit,
                    )?;
                }
            }

            if !matches!(ch, '\u{200B}' | '\u{2060}') {
                self.repeated = Some(ch);
            }
            if !signature {
                let is_mark = self.edition.unicode().is_mark(ch);
                if ch != '\u{200C}' {
                    self.nj_recent = [Some(ch), self.nj_recent[0]];
                    self.nj_mark_base = if is_mark { self.nj_base } else { None };
                    if !is_mark {
                        self.nj_base = Some(ch);
                    }
                }
                if !is_mark {
                    self.nj_letter_side_ignored();
                    if !passed_by_debris_test_pub(self.edition, ch) {
                        self.nj_debris_side = Some(ch);
                    }
                }
                if in_zero_width_run_pub(ch) {
                    self.zwsp_seen |= ch == '\u{200B}';
                } else {
                    self.zwsp_before = Some(ch);
                    self.zwsp_seen = false;
                }
            }
            self.back3 = self.back2;
            self.back2 = self.back1;
            self.back1 = Some(ch);
            for i in 1..self.win_len {
                self.win[i - 1] = self.win[i];
            }
            self.win_len -= 1;
        }
        Ok(())
    }

    #[inline]
    fn nj_letter_side_ignored(&self) {}

    #[allow(clippy::indexing_slicing)]
    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.win[self.win_len] = (scalar, in_start, in_end);
        self.win_len += 1;
        self.drain_window(false, acct, emit)
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.drain_window(true, acct, emit)?;
        self.resolve_zwsp(None);
        self.resolve_zwnj(None);
        let res = self.flush_ready(acct, emit);
        self.release(acct);
        res
    }
}

// ---------------------------------------------------------------------------------------------
// 6. WORD_JOINERS
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(crate) struct WordJoinersRepair {
    edition: Edition,
    back3: Option<char>,
    back2: Option<char>,
    back1: Option<char>,
    win: [(char, u64, u64); 4],
    win_len: usize,
}

impl WordJoinersRepair {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            back3: None,
            back2: None,
            back1: None,
            win: [('\0', 0, 0); 4],
            win_len: 0,
        }
    }

    #[inline]
    pub(crate) fn is_idle(&self) -> bool {
        self.win_len == 0
    }

    pub(crate) fn seed_from_ctx(&mut self, ctx: &RepairContext) {
        self.back3 = ctx.prev3;
        self.back2 = ctx.prev2;
        self.back1 = ctx.prev;
    }

    #[allow(clippy::indexing_slicing)]
    fn drain(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        while self.win_len > 0 {
            let (ch, start, end) = self.win[0];
            if ch == '\u{2060}' {
                if !eof && self.win_len < 4 {
                    break;
                }
                let after = (self.win_len > 1).then(|| self.win[1].0);
                let ahead2 = (self.win_len > 2).then(|| self.win[2].0);
                let ahead3 = (self.win_len > 3).then(|| self.win[3].0);
                if is_word_joining_window(
                    self.edition,
                    self.back3,
                    self.back2,
                    self.back1,
                    after,
                    ahead2,
                    ahead3,
                ) {
                    emit_edit(start, end, Some(ch), "", acct, emit)?;
                } else {
                    emit_keep_char(start, ch, acct, emit)?;
                }
            } else {
                emit_keep_char(start, ch, acct, emit)?;
            }
            self.back3 = self.back2;
            self.back2 = self.back1;
            self.back1 = Some(ch);
            for i in 1..self.win_len {
                self.win[i - 1] = self.win[i];
            }
            self.win_len -= 1;
        }
        Ok(())
    }

    #[allow(clippy::indexing_slicing)]
    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.win[self.win_len] = (scalar, in_start, in_end);
        self.win_len += 1;
        self.drain(false, acct, emit)
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.drain(true, acct, emit)
    }
}

// ---------------------------------------------------------------------------------------------
// 7. SPACE_VARIANTS
// ---------------------------------------------------------------------------------------------

/// Each width or no-break space becomes U+0020, except a U+00A0 directly before a combining mark,
/// which is that mark's base: the U+00A0 waits for the next scalar.
#[derive(Clone, Copy)]
pub(crate) struct SpaceVariantsRepair {
    pending_nbsp: Option<u64>,
}

impl SpaceVariantsRepair {
    pub(crate) const fn new() -> Self {
        Self { pending_nbsp: None }
    }

    #[inline]
    pub(crate) const fn is_idle(&self) -> bool {
        self.pending_nbsp.is_none()
    }

    fn flush(
        &mut self,
        next_is_mark: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(at) = self.pending_nbsp.take() else {
            return Ok(());
        };
        if next_is_mark {
            emit_keep_char(at, '\u{00A0}', acct, emit)
        } else {
            emit_edit(at, at.saturating_add(2), Some('\u{00A0}'), " ", acct, emit)
        }
    }

    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.flush(facts.is_mark(), acct, emit)?;
        if scalar == '\u{00A0}' {
            self.pending_nbsp = Some(in_start);
            Ok(())
        } else if space_variants_trigger(scalar) {
            emit_edit(in_start, in_end, Some(scalar), " ", acct, emit)
        } else {
            emit_keep_char(in_start, scalar, acct, emit)
        }
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.flush(false, acct, emit)
    }
}

// ---------------------------------------------------------------------------------------------
// 8. IDEOGRAPHIC_SPACE
// ---------------------------------------------------------------------------------------------

/// Each U+3000 of a run with no East Asian letter, listed punctuation, U+3007 or fullwidth form
/// beside it becomes U+0020.
#[derive(Clone, Copy)]
pub(crate) struct IdeographicSpaceRepair {
    edition: Edition,
    cjk_scripts: ScriptSet,
    pending: Option<(u64, u64, bool)>, // (start, count, prev_cjk)
}

impl IdeographicSpaceRepair {
    pub(crate) fn new(edition: Edition) -> Self {
        Self {
            edition,
            cjk_scripts: edition.tables().scripts.cjk,
            pending: None,
        }
    }

    #[inline]
    pub(crate) fn is_idle(&self) -> bool {
        self.pending.is_none()
    }

    fn flush(
        &mut self,
        after: Option<char>,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        let Some((start, count, prev_cjk)) = self.pending.take() else {
            return Ok(());
        };
        let has_cjk = prev_cjk
            || after
                .is_some_and(|next| is_cjk_context_scalar(self.edition, self.cjk_scripts, next));
        if has_cjk {
            emit_keep_repeat(start, '\u{3000}', count, acct, emit)
        } else {
            for i in 0..count {
                let at = start.saturating_add(i.saturating_mul(3));
                emit_edit(at, at.saturating_add(3), Some('\u{3000}'), " ", acct, emit)?;
            }
            Ok(())
        }
    }

    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        in_start: u64,
        ctx_prev_non_mark: Option<char>,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if scalar == '\u{3000}' {
            if let Some((_, count, _)) = &mut self.pending {
                *count = count.saturating_add(1);
                return Ok(());
            }
            let prev_cjk = ctx_prev_non_mark
                .is_some_and(|prev| is_cjk_context_scalar(self.edition, self.cjk_scripts, prev));
            self.pending = Some((in_start, 1, prev_cjk));
            return Ok(());
        }
        self.flush(Some(scalar), acct, emit)?;
        emit_keep_char(in_start, scalar, acct, emit)
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.flush(None, acct, emit)
    }
}

// ---------------------------------------------------------------------------------------------
// 11. REPEATED_SPACES
// ---------------------------------------------------------------------------------------------

/// A run of two or more horizontal whitespace scalars, each U+0009 or a space separator other than
/// U+1680, becomes one space, or one ideographic space when the run holds nothing else; any other
/// run stays for the rules that refuse its scalars. A U+00A0 directly before a combining mark is
/// that mark's base, not part of a run, so it waits for the next scalar. The run is held as
/// `RleWsBuffer` runs, charged to the storage cap, since a run that stays must be written back.
pub(crate) struct RepeatedSpacesRepair {
    buf: RleWsBuffer,
    last: char,
    count: u64,
    repairable: bool,
    ideographic: bool,
    pending_nbsp: Option<u64>,
}

impl RepeatedSpacesRepair {
    pub(crate) const fn new() -> Self {
        Self {
            buf: RleWsBuffer::new(),
            last: ' ',
            count: 0,
            repairable: true,
            ideographic: true,
            pending_nbsp: None,
        }
    }

    #[inline]
    pub(crate) const fn is_idle(&self) -> bool {
        self.buf.is_empty() && self.pending_nbsp.is_none()
    }

    fn flush(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.count >= 2 && self.repairable {
            let one = if self.ideographic { "\u{3000}" } else { " " };
            emit_edit(
                self.buf.start,
                self.buf.end,
                Some(self.last),
                one,
                acct,
                emit,
            )?;
            self.buf.clear(acct);
        } else {
            self.buf.flush_keep(acct, emit)?;
        }
        self.count = 0;
        self.repairable = true;
        self.ideographic = true;
        Ok(())
    }

    fn push_ws(
        &mut self,
        scalar: char,
        line_end_space: bool,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.buf.push(scalar, in_start, in_end, acct)?;
        self.last = scalar;
        self.count = self.count.saturating_add(1);
        self.repairable &= line_end_space;
        self.ideographic &= scalar == '\u{3000}';
        Ok(())
    }

    /// Settle a held U+00A0 against the scalar after it: before a combining mark it ends the run
    /// and stays, and otherwise it joins the run.
    fn settle_nbsp(
        &mut self,
        next_is_mark: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(at) = self.pending_nbsp.take() else {
            return Ok(());
        };
        if next_is_mark {
            if !self.buf.is_empty() {
                self.flush(acct, emit)?;
            }
            emit_keep_char(at, '\u{00A0}', acct, emit)
        } else {
            // U+00A0 is a space separator, so a run of it can be repaired.
            self.push_ws('\u{00A0}', true, at, at.saturating_add(2), acct)
        }
    }

    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.settle_nbsp(facts.is_mark(), acct, emit)?;
        if scalar == '\u{00A0}' {
            self.pending_nbsp = Some(in_start);
            return Ok(());
        }
        if repeated_spaces_trigger(scalar, facts) {
            return self.push_ws(
                scalar,
                facts.is_line_end_space(scalar),
                in_start,
                in_end,
                acct,
            );
        }
        if !self.buf.is_empty() {
            self.flush(acct, emit)?;
        }
        emit_keep_char(in_start, scalar, acct, emit)
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.settle_nbsp(false, acct, emit)?;
        if self.buf.is_empty() {
            return Ok(());
        }
        self.flush(acct, emit)
    }

    pub(crate) fn release(&mut self, acct: &mut Accounting<'_>) {
        self.buf.clear(acct);
        self.pending_nbsp = None;
    }
}

// ---------------------------------------------------------------------------------------------
// 13. APOSTROPHE_VARIANTS
// ---------------------------------------------------------------------------------------------

/// An accent after a letter waits for the next scalar: a letter makes it an apostrophe.
#[derive(Clone, Copy)]
pub(crate) struct ApostropheVariantsRepair {
    edition: Edition,
    pending: Option<(u64, u64, char)>,
}

impl ApostropheVariantsRepair {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            pending: None,
        }
    }

    #[inline]
    pub(crate) const fn is_idle(&self) -> bool {
        self.pending.is_none()
    }

    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        in_start: u64,
        in_end: u64,
        ctx_prev_non_mark: Option<char>,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some((start, end, accent)) = self.pending.take() {
            if facts.major_category() == bounded_unicode::MajorCategory::Letter {
                emit_edit(start, end, Some(accent), APOSTROPHE, acct, emit)?;
            } else {
                emit_keep_char(start, accent, acct, emit)?;
            }
        }
        if apostrophe_variants_trigger(scalar) && opens_apostrophe(self.edition, ctx_prev_non_mark)
        {
            self.pending = Some((in_start, in_end, scalar));
            Ok(())
        } else {
            emit_keep_char(in_start, scalar, acct, emit)
        }
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        match self.pending.take() {
            Some((start, _, accent)) => emit_keep_char(start, accent, acct, emit),
            None => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 9 & 10. RLE whitespace buffer (bounds Cases 3 & 4 fail-closed against StorageAccount)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct WsRun {
    scalar: char,
    count: u64,
}

struct RleWsBuffer {
    start: u64,
    end: u64,
    inline: [WsRun; 2],
    inline_len: usize,
    overflow: String,
    overflow_cap: usize,
}

impl RleWsBuffer {
    const fn new() -> Self {
        Self {
            start: 0,
            end: 0,
            inline: [WsRun {
                scalar: ' ',
                count: 0,
            }; 2],
            inline_len: 0,
            overflow: String::new(),
            overflow_cap: 0,
        }
    }

    #[inline]
    const fn is_empty(&self) -> bool {
        self.inline_len == 0
    }

    fn push(
        &mut self,
        scalar: char,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if self.inline_len == 0 {
            self.start = in_start;
            self.end = in_end;
            if let Some(slot) = self.inline.get_mut(0) {
                *slot = WsRun { scalar, count: 1 };
                self.inline_len = 1;
            }
            return Ok(());
        }
        self.end = in_end;
        if !self.overflow.is_empty() {
            let mut buf = [0u8; 4];
            let s = scalar.encode_utf8(&mut buf);
            return acct.push_str_tracked(&mut self.overflow, &mut self.overflow_cap, s);
        }
        if let Some(last) = self.inline.get_mut(self.inline_len - 1)
            && last.scalar == scalar
        {
            last.count = last.count.saturating_add(1);
            return Ok(());
        }
        if self.inline_len < self.inline.len() {
            if let Some(slot) = self.inline.get_mut(self.inline_len) {
                *slot = WsRun { scalar, count: 1 };
                self.inline_len += 1;
            }
            Ok(())
        } else {
            let mut buf = [0u8; 4];
            let s = scalar.encode_utf8(&mut buf);
            acct.push_str_tracked(&mut self.overflow, &mut self.overflow_cap, s)
        }
    }

    fn flush_keep(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.inline_len == 0 {
            return Ok(());
        }
        let mut cursor = self.start;
        for i in 0..self.inline_len {
            if let Some(&run) = self.inline.get(i) {
                emit_keep_repeat(cursor, run.scalar, run.count, acct, emit)?;
                cursor =
                    cursor.saturating_add(run.count.saturating_mul(run.scalar.len_utf8() as u64));
            }
        }
        if !self.overflow.is_empty() {
            emit(
                RepairChunk::Keep {
                    in_start: cursor,
                    text: &self.overflow,
                },
                acct,
            )?;
        }
        self.clear(acct);
        Ok(())
    }

    fn flush_delete(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.inline_len == 0 {
            return Ok(());
        }
        let mut cursor = self.start;
        for i in 0..self.inline_len {
            if let Some(&run) = self.inline.get(i) {
                emit_delete_repeat(cursor, run.scalar, run.count, acct, emit)?;
                cursor =
                    cursor.saturating_add(run.count.saturating_mul(run.scalar.len_utf8() as u64));
            }
        }
        let mut cur_run: Option<(char, u64)> = None;
        for ch in self.overflow.chars() {
            match cur_run {
                Some((rc, ref mut n)) if rc == ch => {
                    *n = n.saturating_add(1);
                }
                Some((rc, n)) => {
                    emit_delete_repeat(cursor, rc, n, acct, emit)?;
                    cursor = cursor.saturating_add(n.saturating_mul(rc.len_utf8() as u64));
                    cur_run = Some((ch, 1));
                }
                None => {
                    cur_run = Some((ch, 1));
                }
            }
        }
        if let Some((rc, n)) = cur_run {
            emit_delete_repeat(cursor, rc, n, acct, emit)?;
        }
        self.clear(acct);
        Ok(())
    }

    fn clear(&mut self, acct: &mut Accounting<'_>) {
        self.inline_len = 0;
        if self.overflow_cap > 0 {
            acct.release_tracked_string(&mut self.overflow, &mut self.overflow_cap);
        }
    }
}

/// `line-end-whitespace` repair with embedded O(1) `LineEndMarksCheck`.
pub(crate) struct LineEndWhitespaceRepair {
    buf: RleWsBuffer,
    marks_check: LineEndMarksCheck,
    marks_conflict: bool,
}

impl LineEndWhitespaceRepair {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            buf: RleWsBuffer::new(),
            marks_check: LineEndMarksCheck::new(edition),
            marks_conflict: false,
        }
    }

    #[inline]
    pub(crate) fn is_idle(&self) -> bool {
        self.buf.is_empty() && !self.marks_check.has_open_state()
    }

    pub(crate) fn seed_boundaries(&mut self, boundaries: grapheme::Boundaries, cluster_start: u64) {
        self.marks_check.seed(boundaries, cluster_start);
    }

    /// The grapheme state and current cluster start of the input so far, what
    /// [`Self::seed_boundaries`] takes.
    pub(crate) const fn boundaries(&self) -> (grapheme::Boundaries, u64) {
        (self.marks_check.boundaries, self.marks_check.cluster_start)
    }

    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        let stop =
            self.marks_check
                .push_scalar(scalar, facts, in_start, in_end, acct, on_conflict)?;
        if stop {
            self.marks_conflict = true;
            self.buf.clear(acct);
            return Ok(());
        }
        if facts.is_line_end_space(scalar) {
            self.buf.push(scalar, in_start, in_end, acct)
        } else {
            if is_line_break(scalar) {
                self.buf.flush_delete(acct, emit)?;
            } else {
                self.buf.flush_keep(acct, emit)?;
            }
            emit_keep_char(in_start, scalar, acct, emit)
        }
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        if self.marks_check.finish(acct, on_conflict)? {
            self.marks_conflict = true;
        }
        if self.marks_conflict {
            self.buf.clear(acct);
            return Ok(());
        }
        self.buf.flush_delete(acct, emit)
    }

    pub(crate) fn release(&mut self, acct: &mut Accounting<'_>) {
        self.buf.clear(acct);
    }
}

/// Pending mark conflict recorded by [`LineEndMarksCheck`].
struct PendingLineEndConflict {
    preceding: Option<Range<u64>>,
    start: u64,
    attached: Range<u64>,
    attached_char: char,
}

/// O(1) streaming check for grapheme-boundary changes on `line-end-whitespace`. A U+00A0
/// directly before a combining mark is that mark's base, not whitespace the mark is attached to.
pub(crate) struct LineEndMarksCheck {
    boundaries: grapheme::Boundaries,
    cluster_start: u64,
    whitespace: Option<(u64, u64, bool, grapheme::Boundaries)>,
    /// Whether the whitespace run's last scalar is U+00A0.
    last_nbsp: bool,
    conflict: Option<PendingLineEndConflict>,
    offset: u64,
}

impl LineEndMarksCheck {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            boundaries: edition.unicode().grapheme_boundaries(),
            cluster_start: 0,
            whitespace: None,
            last_nbsp: false,
            conflict: None,
            offset: 0,
        }
    }

    #[inline]
    pub(crate) const fn has_open_state(&self) -> bool {
        self.whitespace.is_some() || self.conflict.is_some()
    }

    pub(crate) fn seed(&mut self, boundaries: grapheme::Boundaries, cluster_start: u64) {
        self.boundaries = boundaries;
        self.cluster_start = cluster_start;
    }

    fn emit_conflict(
        preceding: Option<Range<u64>>,
        start: u64,
        end: u64,
        attached: Range<u64>,
        attached_char: char,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<bool, Exhaustion> {
        let mut sources = ConflictBuilder::new();
        if let Some(p) = preceding {
            sources.push(p);
        }
        sources.push(start..end);
        let cont = on_conflict(
            RepairConflict {
                sources,
                edited: Some(attached),
                edited_char: Some(attached_char),
            },
            acct,
        )?;
        Ok(!cont)
    }

    /// Returns `Ok(true)` if `on_conflict` requested early stop.
    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        at: u64,
        end: u64,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<bool, Exhaustion> {
        if is_line_break(scalar)
            && let Some(c) = self.conflict.take()
            && Self::emit_conflict(
                c.preceding,
                c.start,
                at,
                c.attached,
                c.attached_char,
                acct,
                on_conflict,
            )?
        {
            return Ok(true);
        }
        let before = self.boundaries;
        let boundary = self.boundaries.starts_cluster_props(facts.props);
        if boundary {
            self.conflict = None;
        }
        if facts.is_line_end_space(scalar) {
            self.whitespace
                .get_or_insert((at, self.cluster_start, boundary, before));
            self.last_nbsp = scalar == '\u{00A0}';
        } else if self.last_nbsp && facts.is_mark() {
            self.whitespace = None;
            self.last_nbsp = false;
        } else if let Some((ws_start, preceding, true, mut before_run)) = self.whitespace.take()
            && !boundary
        {
            let attached = at..end;
            let (prec, start) = if before_run.starts_cluster_props(facts.props) {
                (None, self.cluster_start)
            } else {
                (Some(preceding..ws_start), at)
            };
            self.conflict = Some(PendingLineEndConflict {
                preceding: prec,
                start,
                attached,
                attached_char: scalar,
            });
        }
        if boundary {
            self.cluster_start = at;
        }
        self.offset = end;
        Ok(false)
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<bool, Exhaustion> {
        if let Some(c) = self.conflict.take() {
            let _ = Self::emit_conflict(
                c.preceding,
                c.start,
                self.offset,
                c.attached,
                c.attached_char,
                acct,
                on_conflict,
            )?;
            return Ok(true);
        }
        Ok(false)
    }
}

/// `outer-whitespace` repair. Leading run is tracked in O(1); trailing run uses `RleWsBuffer`. A
/// U+00A0 directly before a combining mark is that mark's base, so it ends the leading run: the
/// leading run's last U+00A0 waits for the next scalar.
pub(crate) struct OuterWhitespaceRepair {
    seen_non_ws: bool,
    leading_end: u64,
    leading_last: Option<char>,
    /// The leading run's end and last scalar before its final U+00A0, while that U+00A0 waits.
    before_nbsp: Option<(u64, Option<char>)>,
    buf: RleWsBuffer,
}

impl OuterWhitespaceRepair {
    pub(crate) const fn new() -> Self {
        Self {
            seen_non_ws: false,
            leading_end: 0,
            leading_last: None,
            before_nbsp: None,
            buf: RleWsBuffer::new(),
        }
    }

    #[inline]
    pub(crate) fn is_idle(&self) -> bool {
        self.seen_non_ws && self.buf.is_empty()
    }

    pub(crate) fn mark_seen_non_ws(&mut self) {
        self.seen_non_ws = true;
    }

    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if facts.is_outer_whitespace(scalar) {
            if !self.seen_non_ws {
                self.before_nbsp =
                    (scalar == '\u{00A0}').then_some((self.leading_end, self.leading_last));
                self.leading_end = in_end;
                self.leading_last = Some(scalar);
                Ok(())
            } else {
                self.buf.push(scalar, in_start, in_end, acct)
            }
        } else {
            if !self.seen_non_ws {
                self.seen_non_ws = true;
                let (end, last) = match self.before_nbsp.take() {
                    Some(kept) if facts.is_mark() => kept,
                    _ => (self.leading_end, self.leading_last),
                };
                if end > 0 {
                    emit_edit(0, end, last, "", acct, emit)?;
                }
                if end < self.leading_end {
                    emit_keep_char(end, '\u{00A0}', acct, emit)?;
                }
            } else {
                self.buf.flush_keep(acct, emit)?;
            }
            emit_keep_char(in_start, scalar, acct, emit)
        }
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.seen_non_ws {
            if self.leading_end > 0 {
                emit_edit(0, self.leading_end, self.leading_last, "", acct, emit)?;
            }
            return Ok(());
        }
        self.buf.flush_delete(acct, emit)
    }

    pub(crate) fn release(&mut self, acct: &mut Accounting<'_>) {
        self.buf.clear(acct);
    }
}

// ---------------------------------------------------------------------------------------------
// 14. NON_NFC (zero-alloc single NFC_QC=Yes starter bypass + metered Case 1 buffer)
// ---------------------------------------------------------------------------------------------

pub(crate) struct NonNfcRepair {
    edition: Edition,
    pending_starter: Option<(char, ScalarFacts, u64)>,
    in_seg: bool,
    seg_start: u64,
    seg_end: u64,
    seg_buf: String,
    seg_cap: usize,
    nfc_buf: String,
    nfc_cap: usize,
    scratch: NormalizationScratch,
}

impl NonNfcRepair {
    /// Whether this repair holds at most a starter, which a following ASCII byte would release
    /// Whether `non-nfc`'s repair holds at most a starter, so a boring run passes through
    /// unchanged.
    #[inline]
    pub(crate) const fn is_ready_for_boring(&self) -> bool {
        !self.in_seg
    }

    /// Release the held starter unchanged, as the boring scalar that follows it would.
    #[inline]
    pub(crate) fn flush_starter_for_boring(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some((ch, _, start)) = self.pending_starter.take() {
            let mut buf = [0u8; 4];
            emit(
                RepairChunk::Keep {
                    in_start: start,
                    text: ch.encode_utf8(&mut buf),
                },
                acct,
            )?;
        }
        Ok(())
    }

    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            pending_starter: None,
            in_seg: false,
            seg_start: 0,
            seg_end: 0,
            seg_buf: String::new(),
            seg_cap: 0,
            nfc_buf: String::new(),
            nfc_cap: 0,
            scratch: NormalizationScratch::new(),
        }
    }

    pub(crate) fn release(&mut self, acct: &mut Accounting<'_>) {
        self.in_seg = false;
        self.pending_starter = None;
        if self.seg_cap > 0 {
            acct.release_tracked_string(&mut self.seg_buf, &mut self.seg_cap);
        } else {
            self.seg_buf.clear();
        }
        if self.nfc_cap > 0 {
            acct.release_tracked_string(&mut self.nfc_buf, &mut self.nfc_cap);
        } else {
            self.nfc_buf.clear();
        }
        let mut meter = AccountingMatchMeter(acct);
        self.scratch.release(&mut meter);
    }

    fn flush_segment(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.in_seg {
            return Ok(());
        }
        self.in_seg = false;
        let (seg_start, seg_end) = (self.seg_start, self.seg_end);
        let mut meter = AccountingMatchMeter(acct);
        self.scratch.clear();
        let composed = self.edition.unicode().nfc_into_scratch(
            &self.seg_buf,
            &mut meter,
            &mut self.scratch,
        )?;
        if self.seg_buf.chars().eq(composed.iter().copied()) {
            let res = emit(
                RepairChunk::Keep {
                    in_start: seg_start,
                    text: &self.seg_buf,
                },
                acct,
            );
            self.seg_buf.clear();
            return res;
        }
        let mut total_bytes = 0usize;
        for &c in composed {
            total_bytes = total_bytes.saturating_add(c.len_utf8());
        }
        self.nfc_buf.clear();
        acct.reserve_str_tracked(&mut self.nfc_buf, &mut self.nfc_cap, total_bytes)?;
        for &c in composed {
            self.nfc_buf.push(c);
        }
        let prefix = common_edge(self.seg_buf.chars(), self.nfc_buf.chars(), |cs| cs.next())?;
        let suffix = common_edge(
            self.seg_buf
                .get(prefix..)
                .ok_or(Exhaustion::Internal)?
                .chars(),
            self.nfc_buf
                .get(prefix..)
                .ok_or(Exhaustion::Internal)?
                .chars(),
            |cs| cs.next_back(),
        )?;
        let res = emit(
            RepairChunk::Edit {
                in_start: seg_start,
                in_end: seg_end,
                before_char: None,
                replacement: &self.nfc_buf,
                prefix,
                suffix,
            },
            acct,
        );
        self.seg_buf.clear();
        self.nfc_buf.clear();
        res
    }

    /// Push one scalar with precomputed `ScalarFacts`. If `emit_keep_fast` returns `Some` for a
    /// bypassed single `NFC_QC=Yes` starter, callers can forward `facts` directly downstream.
    pub(crate) fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        in_start: u64,
        in_end: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        let is_starter_yes = facts.props.is_nfc_starter_yes();
        if is_starter_yes {
            if let Some((prev, _, prev_start)) = self.pending_starter.take() {
                emit_keep_char(prev_start, prev, acct, emit)?;
            } else if self.in_seg {
                self.flush_segment(acct, emit)?;
            }
            self.pending_starter = Some((scalar, facts, in_start));
            return Ok(());
        }
        if !self.in_seg {
            self.in_seg = true;
            self.seg_buf.clear();
            if let Some((prev, _, prev_start)) = self.pending_starter.take() {
                self.seg_start = prev_start;
                let mut buf = [0u8; 4];
                acct.push_str_tracked(
                    &mut self.seg_buf,
                    &mut self.seg_cap,
                    prev.encode_utf8(&mut buf),
                )?;
            } else {
                self.seg_start = in_start;
            }
        }
        let mut buf = [0u8; 4];
        acct.push_str_tracked(
            &mut self.seg_buf,
            &mut self.seg_cap,
            scalar.encode_utf8(&mut buf),
        )?;
        self.seg_end = in_end;
        Ok(())
    }

    pub(crate) fn push_str(
        &mut self,
        text: &str,
        base_offset: u64,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        for (at, ch) in text.char_indices() {
            let start = base_offset.saturating_add(at as u64);
            let end = start.saturating_add(ch.len_utf8() as u64);
            let facts = ScalarFacts::of(self.edition, ch);
            self.push_scalar(ch, facts, start, end, acct, emit)?;
        }
        Ok(())
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
    ) -> Result<(), Exhaustion> {
        let res = if let Some((prev, _, prev_start)) = self.pending_starter.take() {
            emit_keep_char(prev_start, prev, acct, emit)
        } else {
            self.flush_segment(acct, emit)
        };
        self.release(acct);
        res
    }
}

// ---------------------------------------------------------------------------------------------
// Unified Preliminary Repair Stage Enum (compact for WASM size)
// ---------------------------------------------------------------------------------------------

pub(crate) enum PrelimRepair {
    Cr(CrRepair),
    Tabs,
    SoftHyphens,
    DirectionMarks,
    PasteDebris,
    WordJoiners(WordJoinersRepair),
    SpaceVariants(SpaceVariantsRepair),
    IdeographicSpace(IdeographicSpaceRepair),
    HyphenVariants,
    LineEndWhitespace(LineEndWhitespaceRepair),
    OuterWhitespace(OuterWhitespaceRepair),
    RepeatedSpaces(RepeatedSpacesRepair),
    LatinLigatures(Edition),
    ApostropheVariants(ApostropheVariantsRepair),
}

impl PrelimRepair {
    pub(crate) fn new(edition: Edition, rule: RuleId, _start_mode: Start) -> Option<Self> {
        Some(match rule {
            RuleId::CR => Self::Cr(CrRepair::new()),
            RuleId::CONTROLS_EXCEPT_LF => Self::Tabs,
            RuleId::SOFT_HYPHENS => Self::SoftHyphens,
            RuleId::DIRECTION_MARKS => Self::DirectionMarks,
            RuleId::PASTE_DEBRIS => Self::PasteDebris,
            RuleId::WORD_JOINERS => Self::WordJoiners(WordJoinersRepair::new(edition)),
            RuleId::SPACE_VARIANTS => Self::SpaceVariants(SpaceVariantsRepair::new()),
            RuleId::IDEOGRAPHIC_SPACE => {
                Self::IdeographicSpace(IdeographicSpaceRepair::new(edition))
            }
            RuleId::HYPHEN_VARIANTS => Self::HyphenVariants,
            RuleId::LINE_END_WHITESPACE => {
                Self::LineEndWhitespace(LineEndWhitespaceRepair::new(edition))
            }
            RuleId::OUTER_WHITESPACE => Self::OuterWhitespace(OuterWhitespaceRepair::new()),
            RuleId::REPEATED_SPACES => Self::RepeatedSpaces(RepeatedSpacesRepair::new()),
            RuleId::LATIN_LIGATURES => Self::LatinLigatures(edition),
            RuleId::APOSTROPHE_VARIANTS => {
                Self::ApostropheVariants(ApostropheVariantsRepair::new(edition))
            }
            _ => return None,
        })
    }

    #[inline(always)]
    pub(crate) fn is_idle(&self, paste_debris: Option<&PasteDebrisRepair>) -> bool {
        match self {
            Self::Cr(m) => m.is_idle(),
            Self::PasteDebris => paste_debris.is_none_or(PasteDebrisRepair::is_idle),
            Self::WordJoiners(m) => m.is_idle(),
            Self::SpaceVariants(m) => m.is_idle(),
            Self::IdeographicSpace(m) => m.is_idle(),
            Self::ApostropheVariants(m) => m.is_idle(),
            Self::LineEndWhitespace(m) => m.is_idle(),
            Self::OuterWhitespace(m) => m.is_idle(),
            Self::RepeatedSpaces(m) => m.is_idle(),
            Self::Tabs
            | Self::SoftHyphens
            | Self::DirectionMarks
            | Self::HyphenVariants
            | Self::LatinLigatures(_) => true,
        }
    }

    pub(crate) fn push_scalar(
        &mut self,
        paste_debris: Option<&mut PasteDebrisRepair>,
        scalar: char,
        facts: ScalarFacts,
        in_start: u64,
        in_end: u64,
        ctx_prev_non_mark: Option<char>,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        match self {
            Self::Cr(m) => m.push_scalar(scalar, in_start, in_end, acct, emit),
            Self::Tabs => {
                if scalar == '\t' {
                    emit_edit(in_start, in_end, Some(scalar), " ", acct, emit)
                } else {
                    emit_keep_char(in_start, scalar, acct, emit)
                }
            }
            Self::SoftHyphens => {
                if is_soft_hyphen(scalar) {
                    emit_edit(in_start, in_end, Some(scalar), "", acct, emit)
                } else {
                    emit_keep_char(in_start, scalar, acct, emit)
                }
            }
            Self::DirectionMarks => {
                if is_direction_mark_pub(scalar) {
                    emit_edit(in_start, in_end, Some(scalar), "", acct, emit)
                } else {
                    emit_keep_char(in_start, scalar, acct, emit)
                }
            }
            Self::PasteDebris => {
                if let Some(m) = paste_debris {
                    m.push_scalar(scalar, in_start, in_end, acct, emit)
                } else {
                    emit_keep_char(in_start, scalar, acct, emit)
                }
            }
            Self::WordJoiners(m) => m.push_scalar(scalar, in_start, in_end, acct, emit),
            Self::SpaceVariants(m) => m.push_scalar(scalar, facts, in_start, in_end, acct, emit),
            Self::IdeographicSpace(m) => {
                m.push_scalar(scalar, in_start, ctx_prev_non_mark, acct, emit)
            }
            Self::HyphenVariants => {
                if is_hyphen_variant(scalar) {
                    emit_edit(in_start, in_end, Some(scalar), "-", acct, emit)
                } else {
                    emit_keep_char(in_start, scalar, acct, emit)
                }
            }
            Self::LineEndWhitespace(m) => {
                m.push_scalar(scalar, facts, in_start, in_end, acct, emit, on_conflict)
            }
            Self::OuterWhitespace(m) => m.push_scalar(scalar, facts, in_start, in_end, acct, emit),
            Self::RepeatedSpaces(m) => m.push_scalar(scalar, facts, in_start, in_end, acct, emit),
            Self::ApostropheVariants(m) => m.push_scalar(
                scalar,
                facts,
                in_start,
                in_end,
                ctx_prev_non_mark,
                acct,
                emit,
            ),
            Self::LatinLigatures(edition) => {
                let cp = u32::from(scalar);
                let tables = edition.tables();
                let (lo, hi) = tables.latin_ligatures_bounds;
                if cp >= lo
                    && cp <= hi
                    && let Some(&(_, letters)) =
                        tables.latin_ligatures.iter().find(|&&(lig, _)| lig == cp)
                {
                    emit_edit(in_start, in_end, Some(scalar), letters, acct, emit)
                } else {
                    emit_keep_char(in_start, scalar, acct, emit)
                }
            }
        }
    }

    pub(crate) fn finish(
        &mut self,
        paste_debris: Option<&mut PasteDebrisRepair>,
        acct: &mut Accounting<'_>,
        emit: &mut RepairSink<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        match self {
            Self::Cr(m) => m.finish(acct, emit),
            Self::PasteDebris => {
                if let Some(m) = paste_debris {
                    m.finish(acct, emit)
                } else {
                    Ok(())
                }
            }
            Self::WordJoiners(m) => m.finish(acct, emit),
            Self::SpaceVariants(m) => m.finish(acct, emit),
            Self::IdeographicSpace(m) => m.finish(acct, emit),
            Self::ApostropheVariants(m) => m.finish(acct, emit),
            Self::LineEndWhitespace(m) => m.finish(acct, emit, on_conflict),
            Self::OuterWhitespace(m) => m.finish(acct, emit),
            Self::RepeatedSpaces(m) => m.finish(acct, emit),
            Self::Tabs
            | Self::SoftHyphens
            | Self::DirectionMarks
            | Self::HyphenVariants
            | Self::LatinLigatures(_) => Ok(()),
        }
    }

    pub(crate) fn release(
        &mut self,
        paste_debris: Option<&mut PasteDebrisRepair>,
        acct: &mut Accounting<'_>,
    ) {
        match self {
            Self::PasteDebris => {
                if let Some(m) = paste_debris {
                    m.release(acct);
                }
            }
            Self::LineEndWhitespace(m) => m.release(acct),
            Self::OuterWhitespace(m) => m.release(acct),
            Self::RepeatedSpaces(m) => m.release(acct),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Lazy StreamingSegCheck (exact streaming equivalent of check_segmentation)
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
struct PendingRightEdge {
    in_offset: u64,
    old_at_edge: Option<bool>,
    shortens_cluster: bool,
    before_cluster_start: u64,
    before_cluster_end: Option<u64>,
    before_cluster_edited: Option<(Range<u64>, Option<char>)>,
    after_cluster_spans: ConflictBuilder,
    after_cluster_edited: Option<(Range<u64>, Option<char>)>,
    trigger_edit: Option<(Range<u64>, Option<char>)>,
}

#[derive(Clone)]
struct PendingBeforeConflict {
    cluster_start: u64,
    edited: Option<(Range<u64>, Option<char>)>,
    trigger_offset: u64,
}

#[derive(Clone)]
struct PendingAfterConflict {
    spans: ConflictBuilder,
    edited: Option<(Range<u64>, Option<char>)>,
    trigger_offset: u64,
}

/// Exact streaming grapheme-boundary conflict checker for one preliminary repair pass (except
/// `CR` and `NON_NFC`, which never alter boundaries).
///
/// Activated lazily at the first edit of the pass, seeded from the shared `grapheme::Boundaries`
/// of the unedited prefix.
pub(crate) struct StreamingSegCheck {
    edition: Edition,
    active: bool,
    stopped: bool,
    in_unchanged_run: bool,
    before_b: grapheme::Boundaries,
    after_b: grapheme::Boundaries,
    before_cluster_start: u64,
    before_cluster_edited: Option<(Range<u64>, Option<char>)>,
    /// Source ranges of the currently open `after` cluster.
    after_cluster_spans: ConflictBuilder,
    after_cluster_edited: Option<(Range<u64>, Option<char>)>,
    /// Most recent merged edit block in input coords (for `touching_edits` when adjacent to a
    /// conflict).
    last_edit: Option<(Range<u64>, Option<char>)>,
    reported_until: u64,
    in_cursor: u64,
    pending_edge: Option<PendingRightEdge>,
    pending_before: Option<PendingBeforeConflict>,
    pending_after: Option<PendingAfterConflict>,
}

impl StreamingSegCheck {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            active: false,
            stopped: false,
            in_unchanged_run: false,
            before_b: edition.unicode().grapheme_boundaries(),
            after_b: edition.unicode().grapheme_boundaries(),
            before_cluster_start: 0,
            before_cluster_edited: None,
            after_cluster_spans: ConflictBuilder::new(),
            after_cluster_edited: None,
            last_edit: None,
            reported_until: 0,
            in_cursor: 0,
            pending_edge: None,
            pending_before: None,
            pending_after: None,
        }
    }

    #[inline]
    pub(crate) const fn is_active(&self) -> bool {
        self.active
    }

    /// Whether no conflict is pending, so a boring run only moves the open cluster
    /// ([`Self::sync_boring_run`]).
    #[inline]
    pub(crate) fn is_settled_for_boring(&self) -> bool {
        !self.stopped && self.is_quiet()
    }

    /// What [`Self::keep_quiet`] does over `add_bytes` kept boring bytes ending in `last_char`
    /// (guaranteed non-mark), which starts the open cluster.
    #[inline]
    pub(crate) fn sync_boring_run(&mut self, add_bytes: u64, last_char: char) {
        self.in_cursor = self.in_cursor.saturating_add(add_bytes);
        let _ = self.before_b.starts_cluster(last_char);
        self.after_b = self.before_b;
        let last_start = self.in_cursor.saturating_sub(last_char.len_utf8() as u64);
        self.before_cluster_start = last_start;
        self.before_cluster_edited = None;
        self.after_cluster_spans.clear();
        self.after_cluster_spans.push(last_start..self.in_cursor);
        self.after_cluster_edited = None;
        self.in_unchanged_run = true;
    }

    /// Seed the unedited prefix state so `StreamingSegCheck` stays O(0) until the first edit.
    pub(crate) fn activate_from(
        &mut self,
        boundaries: grapheme::Boundaries,
        cluster_start: u64,
        in_offset: u64,
        prev_span: Option<Range<u64>>,
    ) {
        if self.active {
            return;
        }
        self.active = true;
        self.in_unchanged_run = in_offset > 0;
        self.before_b = boundaries;
        self.after_b = boundaries;
        self.before_cluster_start = cluster_start;
        self.before_cluster_edited = None;
        self.in_cursor = in_offset;
        self.after_cluster_spans.clear();
        if let Some(span) = prev_span {
            self.after_cluster_spans.push(span);
        }
    }

    fn record_edit_in_conflict(
        slot: &mut Option<(Range<u64>, Option<char>)>,
        edit: &Range<u64>,
        ch: Option<char>,
    ) {
        match slot {
            Some((existing, existing_ch)) => {
                if edit.start < existing.start {
                    existing.start = edit.start;
                    *existing_ch = ch;
                }
                existing.end = existing.end.max(edit.end);
            }
            None => *slot = Some((edit.clone(), ch)),
        }
    }

    fn emit_before_conflict(
        &mut self,
        cluster_start: u64,
        cluster_end: u64,
        mut edited: Option<(Range<u64>, Option<char>)>,
        trigger_offset: u64,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some((last, last_ch)) = &self.last_edit
            && last.end >= cluster_start
            && last.start <= cluster_end
        {
            Self::record_edit_in_conflict(&mut edited, last, *last_ch);
        }
        let mut sources = ConflictBuilder::new();
        sources.push(cluster_start..cluster_end);
        self.reported_until = self
            .reported_until
            .max(cluster_end)
            .max(trigger_offset.saturating_add(1));
        let (edited, edited_char) = match edited {
            Some((r, c)) => (Some(r), c),
            None => (None, None),
        };
        if !on_conflict(
            RepairConflict {
                sources,
                edited,
                edited_char,
            },
            acct,
        )? {
            self.stopped = true;
        }
        Ok(())
    }

    fn flush_pending_before(
        &mut self,
        cluster_end: u64,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(pb) = self.pending_before.take() else {
            return Ok(());
        };
        self.emit_before_conflict(
            pb.cluster_start,
            cluster_end,
            pb.edited,
            pb.trigger_offset,
            acct,
            on_conflict,
        )
    }

    fn flush_pending_after(
        &mut self,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(mut pa) = self.pending_after.take() else {
            return Ok(());
        };
        if let Some(bounds) = pa.spans.bounds() {
            if let Some((last, last_ch)) = &self.last_edit
                && last.end >= bounds.start
                && last.start <= bounds.end
            {
                Self::record_edit_in_conflict(&mut pa.edited, last, *last_ch);
            }
            self.reported_until = self
                .reported_until
                .max(bounds.end)
                .max(pa.trigger_offset.saturating_add(1));
        }
        let (edited, edited_char) = match pa.edited {
            Some((r, c)) => (Some(r), c),
            None => (None, None),
        };
        if !pa.spans.is_empty()
            && !on_conflict(
                RepairConflict {
                    sources: pa.spans,
                    edited,
                    edited_char,
                },
                acct,
            )?
        {
            self.stopped = true;
        }
        Ok(())
    }

    fn resolve_right_edge(
        &mut self,
        edge: PendingRightEdge,
        new_right: bool,
        resolve_at: Option<(u64, bool)>,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        let old_right = edge.old_at_edge.unwrap_or(true);
        if old_right == new_right
            || (new_right && edge.shortens_cluster)
            || edge.in_offset < self.reported_until
        {
            return Ok(());
        }
        if old_right {
            // Merged in after: wait until current `after` cluster ends.
            let mut pa = PendingAfterConflict {
                spans: edge.after_cluster_spans,
                edited: edge.after_cluster_edited,
                trigger_offset: edge.in_offset,
            };
            if let Some((te, tc)) = edge.trigger_edit {
                Self::record_edit_in_conflict(&mut pa.edited, &te, tc);
            }
            self.pending_after = Some(pa);
        } else {
            // Split in before: close immediately if the `before` cluster already ended, otherwise
            // keep open until the next `before` boundary.
            let mut edited = edge.before_cluster_edited;
            if let Some((te, tc)) = edge.trigger_edit {
                Self::record_edit_in_conflict(&mut edited, &te, tc);
            }
            let closed_end = edge.before_cluster_end.or(match resolve_at {
                Some((at, true)) => Some(at),
                None => Some(self.in_cursor),
                Some((_, false)) => None,
            });
            if let Some(cluster_end) = closed_end {
                self.emit_before_conflict(
                    edge.before_cluster_start,
                    cluster_end,
                    edited,
                    edge.in_offset,
                    acct,
                    on_conflict,
                )?;
            } else {
                self.pending_before = Some(PendingBeforeConflict {
                    cluster_start: edge.before_cluster_start,
                    edited,
                    trigger_offset: edge.in_offset,
                });
            }
        }
        Ok(())
    }

    #[inline]
    fn step_before_scalar(
        &mut self,
        ch: char,
        at: u64,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<bool, Exhaustion> {
        let boundary = self.before_b.starts_cluster(ch);
        if boundary {
            if self.pending_before.is_some() {
                self.flush_pending_before(at, acct, on_conflict)?;
            }
            self.before_cluster_start = at;
            self.before_cluster_edited = self
                .last_edit
                .as_ref()
                .filter(|(r, _)| r.end == at)
                .cloned();
        }
        Ok(boundary)
    }

    #[inline]
    fn step_after_scalar(
        &mut self,
        ch: char,
        at: u64,
        src_span: Option<Range<u64>>,
        edit_span: Option<(&Range<u64>, Option<char>)>,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<bool, Exhaustion> {
        let boundary = self.after_b.starts_cluster(ch);
        if boundary {
            if self.pending_after.is_some() {
                self.flush_pending_after(acct, on_conflict)?;
            }
            self.after_cluster_spans.clear();
            self.after_cluster_edited = self
                .last_edit
                .as_ref()
                .filter(|(r, _)| r.end == at)
                .cloned();
        }
        if let Some(sp) = src_span {
            self.after_cluster_spans.push(sp.clone());
            if let Some(pa) = &mut self.pending_after {
                pa.spans.push(sp);
            }
        }
        if let Some((ed, ed_ch)) = edit_span {
            Self::record_edit_in_conflict(&mut self.after_cluster_edited, ed, ed_ch);
            if let Some(pa) = &mut self.pending_after {
                Self::record_edit_in_conflict(&mut pa.edited, ed, ed_ch);
            }
        }
        Ok(boundary)
    }

    /// Nothing pending and both sides in the same grapheme state: a kept scalar moves both the
    /// same way, so no conflict can start at it.
    #[inline]
    fn is_quiet(&self) -> bool {
        self.pending_edge.is_none()
            && self.pending_before.is_none()
            && self.pending_after.is_none()
            && self.before_b == self.after_b
    }

    /// What the general path of [`Self::push_keep`] does with a kept scalar in a quiet state,
    /// stepping the shared grapheme state once.
    #[inline]
    fn keep_quiet(&mut self, ch: char, at: u64, end: u64) {
        let boundary = self.before_b.starts_cluster(ch);
        self.after_b = self.before_b;
        if boundary {
            let edited = self
                .last_edit
                .as_ref()
                .filter(|(r, _)| r.end == at)
                .cloned();
            self.before_cluster_start = at;
            self.before_cluster_edited.clone_from(&edited);
            self.after_cluster_spans.clear();
            self.after_cluster_edited = edited;
        }
        self.after_cluster_spans.push(at..end);
        self.in_unchanged_run = true;
        self.in_cursor = end;
    }

    pub(crate) fn push_keep(
        &mut self,
        in_start: u64,
        text: &str,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.active || self.stopped {
            return Ok(());
        }
        let mut at = in_start;
        for ch in text.chars() {
            if self.stopped {
                return Ok(());
            }
            let end = at.saturating_add(ch.len_utf8() as u64);
            if self.is_quiet() {
                self.keep_quiet(ch, at, end);
                at = end;
                continue;
            }
            let old = self.step_before_scalar(ch, at, acct, &mut *on_conflict)?;
            if self.stopped {
                return Ok(());
            }
            // If a pending right edge existed before an edit, resolve it on this first kept
            // scalar before advancing `after_cluster_spans`.
            let new = if let Some(edge) = self.pending_edge.take() {
                let n = self.after_b.starts_cluster(ch);
                if n && self.pending_after.is_some() {
                    self.flush_pending_after(acct, &mut *on_conflict)?;
                    if self.stopped {
                        return Ok(());
                    }
                }
                // The boundary before a U+200C is not compared: the non-joiner acts on the
                // characters on either side of it, whichever cluster holds it.
                let compared = if ch == '\u{200C}' {
                    edge.old_at_edge.unwrap_or(true)
                } else {
                    n
                };
                self.resolve_right_edge(edge, compared, Some((at, old)), acct, &mut *on_conflict)?;
                if self.stopped {
                    return Ok(());
                }
                if n {
                    self.after_cluster_spans.clear();
                    self.after_cluster_edited = self
                        .last_edit
                        .as_ref()
                        .filter(|(r, _)| r.end == at)
                        .cloned();
                }
                self.after_cluster_spans.push(at..end);
                if let Some(pa) = &mut self.pending_after {
                    pa.spans.push(at..end);
                }
                n
            } else {
                self.step_after_scalar(ch, at, Some(at..end), None, acct, &mut *on_conflict)?
            };
            if self.stopped {
                return Ok(());
            }
            // Left-edge and interior check: never suppressed by `shortens_cluster`, and always
            // uses the current `before` / `after` cluster metadata. The boundary before a U+200C
            // is not compared, as above.
            if old != new
                && ch != '\u{200C}'
                && at >= self.reported_until
                && self.pending_before.is_none()
                && self.pending_after.is_none()
            {
                if old {
                    let mut spans = self.after_cluster_spans.clone();
                    if spans.as_slice().last().is_none_or(|r| r.end != end) {
                        spans.push(at..end);
                    }
                    self.pending_after = Some(PendingAfterConflict {
                        spans,
                        edited: self.after_cluster_edited.clone(),
                        trigger_offset: at,
                    });
                } else {
                    let mut edited = self.before_cluster_edited.clone();
                    if let Some((last, last_ch)) = &self.last_edit
                        && last.end >= self.before_cluster_start
                        && last.start <= at
                    {
                        Self::record_edit_in_conflict(&mut edited, last, *last_ch);
                    }
                    self.pending_before = Some(PendingBeforeConflict {
                        cluster_start: self.before_cluster_start,
                        edited,
                        trigger_offset: at,
                    });
                }
            }
            self.in_unchanged_run = true;
            at = end;
            self.in_cursor = at;
        }
        Ok(())
    }

    pub(crate) fn push_keep_repeat(
        &mut self,
        in_start: u64,
        scalar: char,
        count: u64,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.active || self.stopped || count == 0 {
            return Ok(());
        }
        let mut buf = [0u8; 4];
        let s = scalar.encode_utf8(&mut buf);
        let step = s.len() as u64;
        // For identical scalars, UAX #29 converges within 2 copies except RI pairs.
        // Only compress when count > 5 and scalar is not a Regional Indicator.
        if count <= 5 || is_regional_indicator(scalar) {
            for i in 0..count {
                self.push_keep(
                    in_start.saturating_add(i.saturating_mul(step)),
                    s,
                    acct,
                    on_conflict,
                )?;
                if self.stopped {
                    return Ok(());
                }
            }
            return Ok(());
        }
        // Peel up to 3 leading scalars so any pending edge/conflict settles and both
        // `before_b` / `after_b` converge before compressing the middle.
        let mut i = 0u64;
        while i < count.saturating_sub(1) && i < 3 {
            self.push_keep(
                in_start.saturating_add(i.saturating_mul(step)),
                s,
                acct,
                on_conflict,
            )?;
            if self.stopped {
                return Ok(());
            }
            i += 1;
        }
        if self.pending_before.is_some() || self.pending_after.is_some() || i + 1 >= count {
            for j in i..count {
                self.push_keep(
                    in_start.saturating_add(j.saturating_mul(step)),
                    s,
                    acct,
                    on_conflict,
                )?;
                if self.stopped {
                    return Ok(());
                }
            }
            return Ok(());
        }
        let mid_start = in_start.saturating_add(i.saturating_mul(step));
        let mid_end = in_start.saturating_add((count - 1).saturating_mul(step));
        let b_starts = self.before_b.starts_cluster(scalar);
        let a_starts = self.after_b.starts_cluster(scalar);
        if b_starts {
            self.before_cluster_start = mid_end.saturating_sub(step);
            self.before_cluster_edited = None;
        }
        if a_starts {
            self.after_cluster_spans.clear();
            self.after_cluster_spans.push(mid_start..mid_end);
            self.after_cluster_edited = None;
        } else {
            self.after_cluster_spans.push(mid_start..mid_end);
        }
        self.in_unchanged_run = true;
        self.in_cursor = mid_end;
        self.push_keep(mid_end, s, acct, on_conflict)
    }

    pub(crate) fn push_edit(
        &mut self,
        in_start: u64,
        in_end: u64,
        before_text: &str,
        replacement: &str,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.active || self.stopped {
            return Ok(());
        }
        let edit_range = in_start..in_end;
        let first_del = before_text.chars().next();
        let shortens_cluster = replacement.is_empty()
            && first_del.is_some_and(|ch| self.edition.unicode().is_grapheme_extender(ch));

        // Open a pending right edge ONLY at the right edge of a non-empty unchanged run.
        if self.pending_edge.is_none() && self.in_unchanged_run {
            self.pending_edge = Some(PendingRightEdge {
                in_offset: in_start,
                old_at_edge: None,
                shortens_cluster,
                before_cluster_start: self.before_cluster_start,
                before_cluster_end: None,
                before_cluster_edited: self.before_cluster_edited.clone(),
                after_cluster_spans: self.after_cluster_spans.clone(),
                after_cluster_edited: self.after_cluster_edited.clone(),
                trigger_edit: Some((edit_range.clone(), first_del)),
            });
        } else if let Some(edge) = &mut self.pending_edge {
            if !replacement.is_empty() {
                edge.shortens_cluster = false;
            }
            Self::record_edit_in_conflict(&mut edge.trigger_edit, &edit_range, first_del);
            if edge.before_cluster_end.is_none() {
                Self::record_edit_in_conflict(
                    &mut edge.before_cluster_edited,
                    &edit_range,
                    first_del,
                );
            }
        }

        // Update currently open clusters/conflicts with this touching/interior edit before
        // advancing `before_b`.
        if in_start >= self.before_cluster_start {
            Self::record_edit_in_conflict(&mut self.before_cluster_edited, &edit_range, first_del);
        }
        if let Some(pb) = &mut self.pending_before {
            Self::record_edit_in_conflict(&mut pb.edited, &edit_range, first_del);
        }
        if self
            .after_cluster_spans
            .bounds()
            .is_some_and(|b| edit_range.start <= b.end)
        {
            Self::record_edit_in_conflict(&mut self.after_cluster_edited, &edit_range, first_del);
        }
        if let Some(pa) = &mut self.pending_after
            && pa.spans.bounds().is_some_and(|b| edit_range.start <= b.end)
        {
            Self::record_edit_in_conflict(&mut pa.edited, &edit_range, first_del);
        }

        // Advance `before_b` across the deleted/replaced input text.
        let mut at = in_start;
        for ch in before_text.chars() {
            let old = self.step_before_scalar(ch, at, acct, &mut *on_conflict)?;
            if self.stopped {
                return Ok(());
            }
            if let Some(edge) = &mut self.pending_edge {
                if edge.old_at_edge.is_none() {
                    edge.old_at_edge = Some(old);
                } else if edge.old_at_edge == Some(false)
                    && old
                    && edge.before_cluster_end.is_none()
                {
                    edge.before_cluster_end = Some(at);
                }
            }
            at = at.saturating_add(ch.len_utf8() as u64);
        }

        // Advance `last_edit`, merging adjacent edit blocks so `touching_edits` matches the
        // merged `Pass` block representation.
        match &mut self.last_edit {
            Some((r, _)) if r.end == edit_range.start => r.end = edit_range.end,
            _ => self.last_edit = Some((edit_range.clone(), first_del)),
        }

        // Advance `after_b` across the replacement text (if non-empty).
        for (i, ch) in replacement.char_indices() {
            let is_first = i == 0;
            if is_first && let Some(edge) = self.pending_edge.take() {
                let n = self.after_b.starts_cluster(ch);
                if n && self.pending_after.is_some() {
                    self.flush_pending_after(acct, &mut *on_conflict)?;
                    if self.stopped {
                        return Ok(());
                    }
                }
                self.resolve_right_edge(edge, n, None, acct, &mut *on_conflict)?;
                if self.stopped {
                    return Ok(());
                }
                if n {
                    self.after_cluster_spans.clear();
                    self.after_cluster_edited = None;
                }
                self.after_cluster_spans.push(edit_range.clone());
                Self::record_edit_in_conflict(
                    &mut self.after_cluster_edited,
                    &edit_range,
                    first_del,
                );
                if let Some(pa) = &mut self.pending_after {
                    pa.spans.push(edit_range.clone());
                    Self::record_edit_in_conflict(&mut pa.edited, &edit_range, first_del);
                }
            } else {
                self.step_after_scalar(
                    ch,
                    in_start,
                    Some(edit_range.clone()),
                    Some((&edit_range, first_del)),
                    acct,
                    &mut *on_conflict,
                )?;
            }
            if self.stopped {
                return Ok(());
            }
        }

        self.in_unchanged_run = false;
        self.in_cursor = in_end;
        Ok(())
    }

    pub(crate) fn push_delete_repeat(
        &mut self,
        in_start: u64,
        scalar: char,
        count: u64,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.active || self.stopped || count == 0 {
            return Ok(());
        }
        let mut buf = [0u8; 4];
        let s = scalar.encode_utf8(&mut buf);
        let step = s.len() as u64;
        if count <= 3 || is_regional_indicator(scalar) {
            for i in 0..count {
                let st = in_start.saturating_add(i.saturating_mul(step));
                self.push_edit(st, st.saturating_add(step), s, "", acct, on_conflict)?;
                if self.stopped {
                    return Ok(());
                }
            }
            return Ok(());
        }
        // Step first copy, advance `before_b` across middle identical copies, then step last copy.
        let first_end = in_start.saturating_add(step);
        self.push_edit(in_start, first_end, s, "", acct, &mut *on_conflict)?;
        if self.stopped {
            return Ok(());
        }
        let mid_start = first_end;
        let last_start = in_start.saturating_add((count - 1).saturating_mul(step));
        let last_end = in_start.saturating_add(count.saturating_mul(step));
        if self.pending_before.is_some() {
            // Let `step_before_scalar` flush `pending_before` at the exact cluster boundary.
            for off in (mid_start..last_start).step_by(s.len()) {
                let old = self.step_before_scalar(scalar, off, acct, &mut *on_conflict)?;
                if self.stopped {
                    return Ok(());
                }
                if let Some(edge) = &mut self.pending_edge
                    && edge.old_at_edge == Some(false)
                    && old
                    && edge.before_cluster_end.is_none()
                {
                    edge.before_cluster_end = Some(off);
                }
                if self.pending_before.is_none() {
                    break;
                }
            }
        }
        let b_starts = self.before_b.starts_cluster(scalar);
        if let Some(edge) = &mut self.pending_edge
            && edge.old_at_edge == Some(false)
            && b_starts
            && edge.before_cluster_end.is_none()
        {
            edge.before_cluster_end = Some(mid_start);
        }
        if b_starts {
            self.before_cluster_start = last_start.saturating_sub(step);
        }
        if let Some((r, _)) = &mut self.last_edit {
            r.end = last_start;
        }
        self.push_edit(last_start, last_end, s, "", acct, on_conflict)
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        on_conflict: &mut ConflictCallback<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.active || self.stopped {
            return Ok(());
        }
        if let Some(edge) = self.pending_edge.take() {
            self.resolve_right_edge(edge, true, None, acct, &mut *on_conflict)?;
        }
        if !self.stopped && self.pending_before.is_some() {
            self.flush_pending_before(self.in_cursor, acct, &mut *on_conflict)?;
        }
        if !self.stopped && self.pending_after.is_some() {
            self.flush_pending_after(acct, on_conflict)?;
        }
        Ok(())
    }
}
