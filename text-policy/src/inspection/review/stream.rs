//! Streaming single-pass `review` implementation on [`FusedDispatcher`] and [`StreamDecoder`].
//!
//! [`ReviewStream`] classifies, groups, ranks, and counts every location of a text in one pass
//! with a 32-byte clean-ASCII skim, lazy tally allocation, RLE-compressed sweep-line queues, and
//! bounded working storage metered against [`Options::storage_bytes`].

#![allow(clippy::cast_possible_truncation, clippy::indexing_slicing)]

use std::collections::{BinaryHeap, VecDeque};

use bounded_unicode::{GeneralCategory, MajorCategory};

use super::{
    BYTES_KEPT, LAYOUT_CONVENTION_MIN_LINES, LAYOUT_DEPARTURES_KEPT, LayoutConvention,
    LayoutConventionKind, LayoutDeparture, LayoutDepartures, Medium, PossibleBytes, RULES, Reason,
    Reasons, Review, ReviewClass, ReviewLocation, ReviewOutcome, ReviewRequest, Rules,
    SCALARS_KEPT, SCAN, TAG_TEXT_KEPT, WORD_PROBE_BYTES, WordLetters, invisible_reason, wide_rule,
    word_letters,
};
use crate::accounting::Accounting;
use crate::admission::{Detail, IngressInfo, ORIGINAL_SOURCE};
use crate::compiled_skim::{BoringTailCtx, BoringWord, CompiledSkim};
use crate::execution::StorageAccount;
use crate::matchers::core::{ScalarFacts, rule_bit};
use crate::matchers::dispatcher::{FusedDispatcher, OpenWideStarts};
use crate::matchers::{
    self, Event, Start, is_direction_mark_pub as is_direction_mark, tag_payload_ascii,
};
use crate::stream::{StreamDecoder, StreamEncoding};
use crate::{
    BomMode, Class, Counts, DecompositionTag, Edition, EncodingErrorKind, EncodingFailure,
    Exhaustion, Input, MatchKind, OffsetUnit, OperationError, Options, PolicyMatcher, Resource,
    RuleId, SourceEncoding, Span,
};

/// Rule bitmask covering all 27 rules in [`RULES`].
const REVIEW_RULE_MASK: u64 = {
    let mut mask = 0u64;
    let mut i = 0usize;
    while i < RULES.len() {
        #[allow(clippy::indexing_slicing)]
        {
            mask |= rule_bit(RULES[i]);
        }
        i += 1;
    }
    mask
};

/// Map from `RuleId::index()` to its index in [`RULES`] (or [`SCAN`] if absent).
const RULE_SOURCE: [u8; RuleId::ALL.len()] = {
    let mut table = [SCAN; RuleId::ALL.len()];
    let mut i = 0usize;
    while i < RULES.len() {
        #[allow(clippy::indexing_slicing)]
        {
            table[RULES[i].index()] = i as u8;
        }
        i += 1;
    }
    table
};

/// Maximum number of intervening scalars inspected on each side of a non-joiner (U+200C).
const NON_JOINER_REACH: usize = super::NON_JOINER_REACH;
/// Size of the stack ring buffer of recent decoded scalar snapshots.
const RECENT_SNAPS: usize = 32;
/// Minimum buffered scalars in `recent` before backfilling `DelayedWindow`.
const DELAYED_BACKFILL_MIN: usize = 16;
/// Maximum scalars packed into one `DelayedSeg::Block`.
const BLOCK_MAX_SCALARS: u16 = 64;
/// Sentinel `extra_idx` for a [`StreamFinding`] with no [`FindingExtra`].
const NO_EXTRA: u32 = u32::MAX;
#[cfg(test)]
static REVIEW_WIDE_FLUSH_REENTER_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
static REVIEW_MID_WORD_CONT_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
static REVIEW_SATURATED_BULK_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
static REVIEW_SATURATED_SKIP_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Minimum remaining bytes to re-enter the boring-run skim from Tier-2.
const SKIM_REENTER_MIN: usize = 4;
/// O(1) prefix cache limit for `first_scalars`.
const SCALARS_CAP: usize = SCALARS_KEPT;
/// O(1) prefix cache limit for decoded tag payload ASCII bytes.
const TAG_CAP: usize = TAG_TEXT_KEPT;
/// O(1) prefix cache limit for variation selector byte readings.
const VS_CAP: usize = BYTES_KEPT;
/// Warning-class reason bitmask (classes 1 to 4).
const WARNING_MASK: u64 = {
    let mut mask = 0u64;
    let mut i = 0usize;
    while i < Reason::ALL.len() {
        #[allow(clippy::indexing_slicing)]
        let r = Reason::ALL[i];
        if r.class().is_warning() {
            mask |= r.bit();
        }
        i += 1;
    }
    mask
};

#[inline]
const fn source_of(rule: RuleId) -> u8 {
    let idx = rule.index();
    if idx < RULE_SOURCE.len() {
        RULE_SOURCE[idx]
    } else {
        SCAN
    }
}

#[inline]
const fn source_bit(source: u8) -> u32 {
    if source < SCAN { 1u32 << source } else { 0 }
}

#[inline]
const fn vs_byte(c: char) -> Option<u8> {
    let code = c as u32;
    if code >= 0xFE00 && code <= 0xFE0F {
        Some((code - 0xFE00) as u8)
    } else if code >= 0xE0100 && code <= 0xE01EF {
        Some((code - 0xE0100 + 16) as u8)
    } else {
        None
    }
}

/// Snapshot of one decoded scalar's coordinates.
#[derive(Clone, Copy, Debug)]
struct ScalarSnap {
    scalar: char,
    dec_start: usize,
    dec_end: usize,
    orig_start: u64,
    orig_end: u64,
    scalar_idx: u64,
    line: u64,
    column: u64,
    tag_idx: u64,
    vs_idx: u64,
}

impl ScalarSnap {
    const EMPTY: Self = Self {
        scalar: '\0',
        dec_start: 0,
        dec_end: 0,
        orig_start: 0,
        orig_end: 0,
        scalar_idx: 0,
        line: 1,
        column: 1,
        tag_idx: 0,
        vs_idx: 0,
    };
}

/// One segment of [`DelayedWindow`]: either an O(1) run of identical non-LF scalars or a packed
/// UTF-8 block of up to [`BLOCK_MAX_SCALARS`] scalars.
#[derive(Clone, Copy)]
enum DelayedSeg {
    Repeat {
        start: ScalarSnap,
        count: u32,
        len_utf8: u8,
        len_orig: u8,
        tag_step: u8,
        vs_step: u8,
    },
    Block {
        start: ScalarSnap,
        dec_end: usize,
        byte_start: usize,
        byte_end: usize,
        scalar_count: u16,
    },
}

impl DelayedSeg {
    #[inline]
    const fn dec_start(&self) -> usize {
        match *self {
            Self::Repeat { start, .. } | Self::Block { start, .. } => start.dec_start,
        }
    }

    #[inline]
    const fn dec_end(&self) -> usize {
        match *self {
            Self::Repeat {
                start,
                count,
                len_utf8,
                ..
            } => start
                .dec_start
                .saturating_add((count as usize).saturating_mul(len_utf8 as usize)),
            Self::Block { dec_end, .. } => dec_end,
        }
    }
}

/// Compact, exact, metered snapshot window covering all active delayed matcher spans.
struct DelayedWindow {
    segs: VecDeque<DelayedSeg>,
    segs_cap: usize,
    text: String,
    text_cap: usize,
    text_base: usize,
    /// The scalar a block lookup last found. A scalar's coordinates belong to its place in the
    /// text, not to the block holding it, so a later lookup in any block holding this place
    /// walks on from it instead of from the block's start.
    cursor: Option<ScalarSnap>,
}

impl DelayedWindow {
    const fn new() -> Self {
        Self {
            segs: VecDeque::new(),
            segs_cap: 0,
            text: String::new(),
            text_cap: 0,
            text_base: 0,
            cursor: None,
        }
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    #[inline]
    fn end_dec(&self) -> Option<usize> {
        self.segs.back().map(DelayedSeg::dec_end)
    }

    fn clear_or_release(&mut self, acct: &mut Accounting<'_>) {
        self.segs.clear();
        self.text.clear();
        self.text_base = 0;
        if self.segs_cap > 16 {
            acct.release_tracked_deque(&mut self.segs, &mut self.segs_cap);
        }
        if self.text_cap > 4096 {
            acct.release_tracked_string(&mut self.text, &mut self.text_cap);
        }
    }

    fn release_all(&mut self, acct: &mut Accounting<'_>) {
        acct.release_tracked_deque(&mut self.segs, &mut self.segs_cap);
        acct.release_tracked_string(&mut self.text, &mut self.text_cap);
        self.text_base = 0;
    }

    fn push(&mut self, snap: ScalarSnap, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        let len_utf8 = snap.scalar.len_utf8();
        let len_orig = snap.orig_end.saturating_sub(snap.orig_start);
        let tag_step = u8::from(tag_payload_ascii(snap.scalar).is_some());
        let vs_step = u8::from(vs_byte(snap.scalar).is_some());

        if let Some(back) = self.segs.back_mut() {
            let back_dec_end = back.dec_end();
            match back {
                DelayedSeg::Repeat {
                    start,
                    count,
                    len_utf8: r_utf8,
                    len_orig: r_orig,
                    ..
                } if start.scalar == snap.scalar
                    && snap.scalar != '\n'
                    && back_dec_end == snap.dec_start
                    && *count < u32::MAX
                    && usize::from(*r_utf8) == len_utf8
                    && u64::from(*r_orig) == len_orig =>
                {
                    *count += 1;
                    return Ok(());
                }
                DelayedSeg::Repeat {
                    start, count: 1, ..
                } if back_dec_end == snap.dec_start => {
                    let prev = *start;
                    let mut buf0 = [0u8; 4];
                    let mut buf1 = [0u8; 4];
                    let s0 = prev.scalar.encode_utf8(&mut buf0);
                    let s1 = snap.scalar.encode_utf8(&mut buf1);
                    let byte_start = self.text_base + self.text.len();
                    acct.reserve_str_tracked(
                        &mut self.text,
                        &mut self.text_cap,
                        s0.len() + s1.len(),
                    )?;
                    self.text.push_str(s0);
                    self.text.push_str(s1);
                    let byte_end = self.text_base + self.text.len();
                    *back = DelayedSeg::Block {
                        start: prev,
                        dec_end: snap.dec_end,
                        byte_start,
                        byte_end,
                        scalar_count: 2,
                    };
                    return Ok(());
                }
                DelayedSeg::Block {
                    dec_end,
                    byte_end,
                    scalar_count,
                    ..
                } if *dec_end == snap.dec_start && *scalar_count < BLOCK_MAX_SCALARS => {
                    let mut buf = [0u8; 4];
                    let s = snap.scalar.encode_utf8(&mut buf);
                    acct.push_str_tracked(&mut self.text, &mut self.text_cap, s)?;
                    *dec_end = snap.dec_end;
                    *byte_end = self.text_base + self.text.len();
                    *scalar_count += 1;
                    return Ok(());
                }
                _ => {}
            }
        }

        if len_utf8 <= u8::MAX as usize && len_orig <= u8::MAX as u64 {
            acct.push_tracked_deque(
                &mut self.segs,
                &mut self.segs_cap,
                DelayedSeg::Repeat {
                    start: snap,
                    count: 1,
                    len_utf8: len_utf8 as u8,
                    len_orig: len_orig as u8,
                    tag_step,
                    vs_step,
                },
            )
        } else {
            let mut buf = [0u8; 4];
            let s = snap.scalar.encode_utf8(&mut buf);
            let byte_start = self.text_base + self.text.len();
            acct.push_str_tracked(&mut self.text, &mut self.text_cap, s)?;
            let byte_end = self.text_base + self.text.len();
            acct.push_tracked_deque(
                &mut self.segs,
                &mut self.segs_cap,
                DelayedSeg::Block {
                    start: snap,
                    dec_end: snap.dec_end,
                    byte_start,
                    byte_end,
                    scalar_count: 1,
                },
            )
        }
    }

    fn sync_after_scalar(
        &mut self,
        need_start: Option<usize>,
        recent: &[ScalarSnap; RECENT_SNAPS],
        recent_head: usize,
        recent_len: usize,
        snap: ScalarSnap,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(need) = need_start else {
            if !self.segs.is_empty() || self.segs_cap > 16 || self.text_cap > 4096 {
                self.clear_or_release(acct);
            }
            return Ok(());
        };
        if self.segs.is_empty() {
            let mut count = 0usize;
            for off in 0..recent_len {
                let s = recent[(recent_head + off) % RECENT_SNAPS];
                if s.dec_start >= need {
                    count += 1;
                }
            }
            let oldest_past_need = recent_len > 0 && recent[recent_head].dec_start > need;
            if count >= DELAYED_BACKFILL_MIN || oldest_past_need {
                for off in 0..recent_len {
                    let s = recent[(recent_head + off) % RECENT_SNAPS];
                    if s.dec_start >= need {
                        self.push(s, acct)?;
                    }
                }
            }
            return Ok(());
        }
        if self.end_dec().is_none_or(|e| snap.dec_start >= e) {
            self.push(snap, acct)?;
        }
        let mut popped_block = false;
        while let Some(front) = self.segs.front() {
            if front.dec_end() <= need {
                if let Some(DelayedSeg::Block { .. }) = self.segs.pop_front() {
                    popped_block = true;
                }
            } else {
                break;
            }
        }
        if self.segs.is_empty() {
            self.text.clear();
            self.text_base = 0;
        } else if popped_block {
            if let Some(first_block_start) = self.segs.iter().find_map(|seg| match *seg {
                DelayedSeg::Block { byte_start, .. } => Some(byte_start),
                DelayedSeg::Repeat { .. } => None,
            }) {
                let dead = first_block_start.saturating_sub(self.text_base);
                if dead >= 4096 && dead >= self.text.len() / 2 {
                    self.text.drain(..dead);
                    self.text_base = first_block_start;
                }
            } else {
                self.text.clear();
                self.text_base = 0;
            }
        }
        Ok(())
    }

    fn find_start(
        &mut self,
        dec_start: usize,
        is_utf8: bool,
        orig_unit_scale: u64,
    ) -> Option<ScalarSnap> {
        if self.segs.is_empty() {
            return None;
        }
        let idx = self.segs.partition_point(|seg| seg.dec_end() <= dec_start);
        let seg = self.segs.get(idx)?;
        if dec_start < seg.dec_start() || dec_start >= seg.dec_end() {
            return None;
        }
        match *seg {
            DelayedSeg::Repeat {
                start,
                len_utf8,
                len_orig,
                tag_step,
                vs_step,
                ..
            } => {
                let step = usize::from(len_utf8);
                if step == 0 || !(dec_start - start.dec_start).is_multiple_of(step) {
                    return None;
                }
                let k = ((dec_start - start.dec_start) / step) as u64;
                let lo = u64::from(len_orig);
                Some(ScalarSnap {
                    scalar: start.scalar,
                    dec_start,
                    dec_end: dec_start + step,
                    orig_start: start.orig_start.saturating_add(k.saturating_mul(lo)),
                    orig_end: start.orig_start.saturating_add((k + 1).saturating_mul(lo)),
                    scalar_idx: start.scalar_idx.saturating_add(k),
                    line: start.line,
                    column: start.column.saturating_add(k),
                    tag_idx: start
                        .tag_idx
                        .saturating_add(k.saturating_mul(u64::from(tag_step))),
                    vs_idx: start
                        .vs_idx
                        .saturating_add(k.saturating_mul(u64::from(vs_step))),
                })
            }
            DelayedSeg::Block {
                start,
                byte_start,
                byte_end,
                ..
            } => self.walk_block(
                start,
                byte_start,
                byte_end,
                dec_start,
                |s| s.dec_start,
                is_utf8,
                orig_unit_scale,
            ),
        }
    }

    /// The scalar of the block that starts at `start` and holds `byte_start..byte_end` of the
    /// window's text whose `key` is `target`, walking from the block's start or, when it lies
    /// in the block before `target`, from the scalar the last walk found. The block's text is the
    /// decoded text from `start` on, so a place maps to a byte by its distance from `start`.
    #[allow(clippy::too_many_arguments)]
    fn walk_block(
        &mut self,
        start: ScalarSnap,
        byte_start: usize,
        byte_end: usize,
        target: usize,
        key: fn(&ScalarSnap) -> usize,
        is_utf8: bool,
        orig_unit_scale: u64,
    ) -> Option<ScalarSnap> {
        let block_end = start.dec_start + (byte_end - byte_start);
        let from = match self.cursor {
            Some(c)
                if c.dec_start >= start.dec_start
                    && c.dec_start < block_end
                    && key(&c) <= target =>
            {
                c
            }
            _ => start,
        };
        let lo = (byte_start + (from.dec_start - start.dec_start)).checked_sub(self.text_base)?;
        let hi = byte_end.checked_sub(self.text_base)?;
        let slice = self.text.get(lo..hi)?;
        let mut dec = from.dec_start;
        let mut orig = from.orig_start;
        let mut scalar_idx = from.scalar_idx;
        let mut line = from.line;
        let mut column = from.column;
        let mut tag_idx = from.tag_idx;
        let mut vs_idx = from.vs_idx;
        for ch in slice.chars() {
            let len_utf8 = ch.len_utf8();
            let dec_e = dec + len_utf8;
            let len_orig = if is_utf8 {
                len_utf8 as u64
            } else {
                (ch.len_utf16() as u64).saturating_mul(orig_unit_scale)
            };
            let orig_e = orig.saturating_add(len_orig);
            let snap = ScalarSnap {
                scalar: ch,
                dec_start: dec,
                dec_end: dec_e,
                orig_start: orig,
                orig_end: orig_e,
                scalar_idx,
                line,
                column,
                tag_idx,
                vs_idx,
            };
            let k = key(&snap);
            if k == target {
                self.cursor = Some(snap);
                return Some(snap);
            }
            if k > target {
                break;
            }
            dec = dec_e;
            orig = orig_e;
            scalar_idx = scalar_idx.saturating_add(1);
            if ch == '\n' {
                line = line.saturating_add(1);
                column = 1;
            } else {
                column = column.saturating_add(1);
            }
            if tag_payload_ascii(ch).is_some() {
                tag_idx = tag_idx.saturating_add(1);
            }
            if vs_byte(ch).is_some() {
                vs_idx = vs_idx.saturating_add(1);
            }
        }
        None
    }

    fn find_end(
        &mut self,
        dec_end: usize,
        is_utf8: bool,
        orig_unit_scale: u64,
    ) -> Option<ScalarSnap> {
        if self.segs.is_empty() {
            return None;
        }
        let idx = self.segs.partition_point(|seg| seg.dec_end() < dec_end);
        let seg = self.segs.get(idx)?;
        if dec_end <= seg.dec_start() || dec_end > seg.dec_end() {
            return None;
        }
        match *seg {
            DelayedSeg::Repeat {
                start,
                len_utf8,
                len_orig,
                tag_step,
                vs_step,
                ..
            } => {
                let step = usize::from(len_utf8);
                if step == 0 || !(dec_end - start.dec_start).is_multiple_of(step) {
                    return None;
                }
                let k = ((dec_end - start.dec_start) / step) as u64;
                let lo = u64::from(len_orig);
                Some(ScalarSnap {
                    scalar: start.scalar,
                    dec_start: dec_end - step,
                    dec_end,
                    orig_start: start.orig_start.saturating_add((k - 1).saturating_mul(lo)),
                    orig_end: start.orig_start.saturating_add(k.saturating_mul(lo)),
                    scalar_idx: start.scalar_idx.saturating_add(k - 1),
                    line: start.line,
                    column: start.column.saturating_add(k - 1),
                    tag_idx: start
                        .tag_idx
                        .saturating_add((k - 1).saturating_mul(u64::from(tag_step))),
                    vs_idx: start
                        .vs_idx
                        .saturating_add((k - 1).saturating_mul(u64::from(vs_step))),
                })
            }
            DelayedSeg::Block {
                start,
                byte_start,
                byte_end,
                ..
            } => self.walk_block(
                start,
                byte_start,
                byte_end,
                dec_end,
                |s| s.dec_end,
                is_utf8,
                orig_unit_scale,
            ),
        }
    }
}

/// Captured start metadata for a wide rule or long multi-scalar run.
#[derive(Clone, Copy)]
struct StartInfo {
    dec_start: usize,
    orig_start: u64,
    scalar_idx: u64,
    line: u64,
    column: u64,
    first_scalars: [char; SCALARS_CAP],
    first_scalars_len: u8,
}

impl StartInfo {
    const EMPTY: Self = Self {
        dec_start: 0,
        orig_start: 0,
        scalar_idx: 0,
        line: 1,
        column: 1,
        first_scalars: ['\0'; SCALARS_CAP],
        first_scalars_len: 0,
    };

    fn from_snap(snap: ScalarSnap) -> Self {
        let mut first_scalars = ['\0'; SCALARS_CAP];
        first_scalars[0] = snap.scalar;
        Self {
            dec_start: snap.dec_start,
            orig_start: snap.orig_start,
            scalar_idx: snap.scalar_idx,
            line: snap.line,
            column: snap.column,
            first_scalars,
            first_scalars_len: 1,
        }
    }

    #[inline]
    fn push_scalar(&mut self, ch: char) {
        let len = usize::from(self.first_scalars_len);
        if len < SCALARS_CAP
            && let Some(slot) = self.first_scalars.get_mut(len)
        {
            *slot = ch;
            self.first_scalars_len += 1;
        }
    }
}

/// Overlap-safe prefix capture for the first `SCALARS_CAP` scalars of a finding or group.
#[derive(Clone, Copy)]
struct ScalarPrefix {
    start_idx: u64,
    end_idx: u64,
    items: [char; SCALARS_CAP],
    len: u8,
}

impl ScalarPrefix {
    fn from_start_info(info: &StartInfo, end_idx: u64) -> Self {
        let span_scalars = end_idx
            .saturating_sub(info.scalar_idx)
            .min(SCALARS_CAP as u64) as u8;
        Self {
            start_idx: info.scalar_idx,
            end_idx,
            items: info.first_scalars,
            len: info.first_scalars_len.min(span_scalars),
        }
    }

    fn single(idx: u64, ch: char) -> Self {
        let mut items = ['\0'; SCALARS_CAP];
        items[0] = ch;
        Self {
            start_idx: idx,
            end_idx: idx.saturating_add(1),
            items,
            len: 1,
        }
    }

    fn merge(&mut self, other: &ScalarPrefix) {
        let mut a = *self;
        let mut b = *other;
        if b.start_idx < a.start_idx {
            std::mem::swap(&mut a, &mut b);
        }
        let new_end = a.end_idx.max(b.end_idx);
        let a_len = usize::from(a.len);
        if a_len < SCALARS_CAP && b.start_idx <= a.start_idx.saturating_add(a_len as u64) {
            let overlap = a
                .start_idx
                .saturating_add(a_len as u64)
                .saturating_sub(b.start_idx) as usize;
            let b_len = usize::from(b.len);
            let mut dst_len = a_len;
            let mut src = overlap;
            while src < b_len && dst_len < SCALARS_CAP {
                if let (Some(&ch), Some(dst)) = (b.items.get(src), a.items.get_mut(dst_len)) {
                    *dst = ch;
                    dst_len += 1;
                }
                src += 1;
            }
            a.len = dst_len as u8;
        }
        a.end_idx = new_end;
        *self = a;
    }

    fn total(&self) -> u64 {
        self.end_idx.saturating_sub(self.start_idx)
    }

    fn fill_from(&mut self, covering: &ScalarPrefix) {
        if usize::from(self.len) >= SCALARS_CAP || covering.start_idx > self.start_idx {
            return;
        }
        let off = self.start_idx.saturating_sub(covering.start_idx) as usize;
        let cov_len = usize::from(covering.len);
        while usize::from(self.len) < SCALARS_CAP {
            let cur = usize::from(self.len);
            let Some(&ch) = (off + cur < cov_len)
                .then(|| covering.items.get(off + cur))
                .flatten()
            else {
                break;
            };
            if let Some(dst) = self.items.get_mut(cur) {
                *dst = ch;
                self.len += 1;
            } else {
                break;
            }
        }
    }
}

/// Overlap-safe prefix capture for decoded tag payload ASCII characters (`U+E0020..=U+E007E`).
#[derive(Clone, Copy)]
struct TagPrefix {
    start_idx: u64,
    end_idx: u64,
    text: [u8; TAG_CAP],
    len: u16,
}

impl TagPrefix {
    fn new(start_idx: u64) -> Self {
        Self {
            start_idx,
            end_idx: start_idx,
            text: [0; TAG_CAP],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, ascii: u8) {
        let len = usize::from(self.len);
        if len < TAG_CAP
            && let Some(slot) = self.text.get_mut(len)
        {
            *slot = ascii;
            self.len += 1;
        }
        self.end_idx = self.end_idx.saturating_add(1);
    }

    fn merge(&mut self, other: &TagPrefix) {
        if self.end_idx <= self.start_idx {
            *self = *other;
            return;
        }
        if other.end_idx <= other.start_idx {
            return;
        }
        let mut a = *self;
        let mut b = *other;
        if b.start_idx < a.start_idx {
            std::mem::swap(&mut a, &mut b);
        }
        let new_end = a.end_idx.max(b.end_idx);
        let a_len = usize::from(a.len);
        if a_len < TAG_CAP && b.start_idx <= a.start_idx.saturating_add(a_len as u64) {
            let overlap = a
                .start_idx
                .saturating_add(a_len as u64)
                .saturating_sub(b.start_idx) as usize;
            let b_len = usize::from(b.len);
            let mut dst_len = a_len;
            let mut src = overlap;
            while src < b_len && dst_len < TAG_CAP {
                if let (Some(&byte), Some(dst)) = (b.text.get(src), a.text.get_mut(dst_len)) {
                    *dst = byte;
                    dst_len += 1;
                }
                src += 1;
            }
            a.len = dst_len as u16;
        }
        a.end_idx = new_end;
        *self = a;
    }

    fn to_tag_text(self) -> Result<super::TagText, Exhaustion> {
        let slice = self
            .text
            .get(..usize::from(self.len))
            .ok_or(Exhaustion::Internal)?;
        let s = std::str::from_utf8(slice).map_err(|_| Exhaustion::Internal)?;
        let mut text = String::new();
        text.try_reserve_exact(s.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        text.push_str(s);
        Ok(super::TagText {
            text,
            length: self.end_idx.saturating_sub(self.start_idx),
        })
    }
}

/// Overlap-safe prefix capture for variation selector bytes (`U+FE00..=U+FE0F`, `U+E0100..=U+E01EF`).
#[derive(Clone, Copy)]
struct VsBytesPrefix {
    start_idx: u64,
    end_idx: u64,
    bytes: [u8; VS_CAP],
    len: u8,
}

impl VsBytesPrefix {
    fn new(start_idx: u64) -> Self {
        Self {
            start_idx,
            end_idx: start_idx,
            bytes: [0; VS_CAP],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, byte: u8) {
        let len = usize::from(self.len);
        if len < VS_CAP
            && let Some(slot) = self.bytes.get_mut(len)
        {
            *slot = byte;
            self.len += 1;
        }
        self.end_idx = self.end_idx.saturating_add(1);
    }

    fn merge(&mut self, other: &VsBytesPrefix) {
        if self.end_idx <= self.start_idx {
            *self = *other;
            return;
        }
        if other.end_idx <= other.start_idx {
            return;
        }
        let mut a = *self;
        let mut b = *other;
        if b.start_idx < a.start_idx {
            std::mem::swap(&mut a, &mut b);
        }
        let new_end = a.end_idx.max(b.end_idx);
        let a_len = usize::from(a.len);
        if a_len < VS_CAP && b.start_idx <= a.start_idx.saturating_add(a_len as u64) {
            let overlap = a
                .start_idx
                .saturating_add(a_len as u64)
                .saturating_sub(b.start_idx) as usize;
            let b_len = usize::from(b.len);
            let mut dst_len = a_len;
            let mut src = overlap;
            while src < b_len && dst_len < VS_CAP {
                if let (Some(&byte), Some(dst)) = (b.bytes.get(src), a.bytes.get_mut(dst_len)) {
                    *dst = byte;
                    dst_len += 1;
                }
                src += 1;
            }
            a.len = dst_len as u8;
        }
        a.end_idx = new_end;
        *self = a;
    }

    fn to_possible_bytes(self) -> Result<Option<PossibleBytes>, Exhaustion> {
        let length = self.end_idx.saturating_sub(self.start_idx);
        if length == 0 {
            return Ok(None);
        }
        let slice = self
            .bytes
            .get(..usize::from(self.len))
            .ok_or(Exhaustion::Internal)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(slice.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        bytes.extend_from_slice(slice);
        let whole = u64::try_from(bytes.len()).is_ok_and(|kept| kept == length);
        let text = whole
            .then(|| std::str::from_utf8(&bytes).ok())
            .flatten()
            .filter(|t| {
                !t.chars()
                    .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
            })
            .and_then(|t| {
                let mut s = String::new();
                if s.try_reserve_exact(t.len()).is_ok() {
                    s.push_str(t);
                    Some(s)
                } else {
                    None
                }
            });
        Ok(Some(PossibleBytes {
            bytes,
            length,
            text,
        }))
    }
}

/// Optional lazy extra metadata kept only for locations that carry tag text, VS bytes, or a
/// mixed-script word capture.
#[derive(Clone)]
struct LocExtra {
    tags: Option<TagPrefix>,
    vs_bytes: Option<VsBytesPrefix>,
    word: Option<WordCapture>,
}

#[derive(Clone)]
struct WordCapture {
    bytes: Vec<u8>,
    orig_start: u64,
    too_long: bool,
}

impl WordCapture {
    fn from_buf(buf: &[u8], orig_start: u64, too_long: bool) -> Result<Self, Exhaustion> {
        let mut bytes = Vec::new();
        if !too_long && !buf.is_empty() {
            bytes
                .try_reserve_exact(buf.len())
                .map_err(|_| Exhaustion::AllocationFailed)?;
            bytes.extend_from_slice(buf);
        }
        Ok(Self {
            bytes,
            orig_start,
            too_long,
        })
    }

    fn materialize(
        &self,
        edition: Edition,
        encoding: SourceEncoding,
        orig_unit_scale: u64,
    ) -> Result<WordLetters, Exhaustion> {
        if self.too_long {
            return Ok(WordLetters {
                majority: None,
                odd: Detail::new(Vec::new(), 0),
            });
        }
        let word = std::str::from_utf8(&self.bytes).map_err(|_| Exhaustion::Internal)?;
        let is_utf8 = encoding == SourceEncoding::Utf8;
        word_letters(edition, word, |letter| {
            let (s, e) = if is_utf8 {
                (
                    self.orig_start.saturating_add(letter.start as u64),
                    self.orig_start.saturating_add(letter.end as u64),
                )
            } else {
                let prefix_units = word
                    .get(..letter.start)
                    .map_or(0, |p| p.encode_utf16().count() as u64);
                let letter_units = word
                    .get(letter.start..letter.end)
                    .map_or(0, |p| p.encode_utf16().count() as u64);
                let s = self
                    .orig_start
                    .saturating_add(prefix_units.saturating_mul(orig_unit_scale));
                let e = s.saturating_add(letter_units.saturating_mul(orig_unit_scale));
                (s, e)
            };
            Span::new(ORIGINAL_SOURCE, s, e).ok_or(Exhaustion::Internal)
        })
    }
}

/// Optional OOM-safe 1-element box backed by `Vec<T>`.
#[derive(Clone)]
struct OptBox<T>(Vec<T>);

impl<T> OptBox<T> {
    const fn none() -> Self {
        Self(Vec::new())
    }

    fn as_ref(&self) -> Option<&T> {
        self.0.first()
    }

    fn as_mut(&mut self) -> Option<&mut T> {
        self.0.first_mut()
    }

    fn set(&mut self, value: T) -> Result<(), Exhaustion> {
        if let Some(slot) = self.0.first_mut() {
            *slot = value;
            return Ok(());
        }
        self.0
            .try_reserve_exact(1)
            .map_err(|_| Exhaustion::AllocationFailed)?;
        self.0.push(value);
        Ok(())
    }

    fn get_or_insert_with(&mut self, make: impl FnOnce() -> T) -> Result<&mut T, Exhaustion> {
        if self.0.is_empty() {
            self.0
                .try_reserve_exact(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            self.0.push(make());
        }
        self.0.first_mut().ok_or(Exhaustion::Internal)
    }
}

impl LocExtra {
    const fn empty() -> Self {
        Self {
            tags: None,
            vs_bytes: None,
            word: None,
        }
    }

    fn merge(&mut self, other: &LocExtra) {
        if let Some(ot) = &other.tags {
            match &mut self.tags {
                Some(st) => st.merge(ot),
                None => self.tags = Some(*ot),
            }
        }
        if let Some(ov) = &other.vs_bytes {
            match &mut self.vs_bytes {
                Some(sv) => sv.merge(ov),
                None => self.vs_bytes = Some(*ov),
            }
        }
        if self.word.is_none()
            && let Some(ow) = &other.word
        {
            self.word = Some(ow.clone());
        }
    }
}

/// Optional overflow metadata for a [`StreamFinding`] carrying extra reasons/rules,
/// multi-scalar tail items, RLE state, large extents, or [`LocExtra`].
#[derive(Clone)]
struct FindingExtra {
    dec_end: u32,
    orig_end: u32,
    scalar_count: u32,
    repeat_count: u32,
    rle_dec_step: u8,
    rle_orig_step: u8,
    /// Scalars from one wide run element to the next; narrow runs advance one scalar.
    rle_scalar_step: u8,
    tail_len: u8,
    extra_reasons: u64,
    extra_rules: u32,
    tail_scalars: [char; SCALARS_CAP - 1],
    loc: OptBox<LocExtra>,
}

/// One queued narrow or wide finding (possibly RLE-compressed for homogeneous bursts).
/// Kept at 32 bytes so large deferred queues stay well within WASM and storage caps.
#[derive(Clone, Copy)]
struct StreamFinding {
    dec_start: u32,
    orig_start: u32,
    line: u32,
    column: u32,
    scalar_idx: u32,
    first_scalar: char,
    extra_idx: u32,
    source: u8,
    reason: Reason,
    dec_len: u8,
    orig_len: u8,
}

const _: () = assert!(std::mem::size_of::<StreamFinding>() <= 32);

impl StreamFinding {
    #[inline]
    fn from_single(
        dec_start: usize,
        dec_end: usize,
        orig_start: u64,
        orig_end: u64,
        line: u64,
        column: u64,
        source: u8,
        reason: Reason,
        scalar_idx: u64,
        scalar: char,
    ) -> Result<Self, Exhaustion> {
        let dec_len =
            u8::try_from(dec_end.saturating_sub(dec_start)).map_err(|_| Exhaustion::Internal)?;
        let orig_len =
            u8::try_from(orig_end.saturating_sub(orig_start)).map_err(|_| Exhaustion::Internal)?;
        Ok(Self {
            dec_start: u32::try_from(dec_start).map_err(|_| Exhaustion::Internal)?,
            orig_start: u32::try_from(orig_start).map_err(|_| Exhaustion::Internal)?,
            line: u32::try_from(line).map_err(|_| Exhaustion::Internal)?,
            column: u32::try_from(column).map_err(|_| Exhaustion::Internal)?,
            scalar_idx: u32::try_from(scalar_idx).map_err(|_| Exhaustion::Internal)?,
            first_scalar: scalar,
            extra_idx: NO_EXTRA,
            source,
            reason,
            dec_len,
            orig_len,
        })
    }

    #[inline]
    fn dec_start_usize(&self) -> usize {
        self.dec_start as usize
    }

    #[inline]
    fn dec_end_u32(&self, extras: &[FindingExtra]) -> u32 {
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
        {
            ex.dec_end
        } else {
            self.dec_start.saturating_add(u32::from(self.dec_len))
        }
    }

    #[inline]
    fn dec_end_usize(&self, extras: &[FindingExtra]) -> usize {
        self.dec_end_u32(extras) as usize
    }

    #[inline]
    fn orig_end_u32(&self, extras: &[FindingExtra]) -> u32 {
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
        {
            ex.orig_end
        } else {
            self.orig_start.saturating_add(u32::from(self.orig_len))
        }
    }

    #[inline]
    fn scalar_count(&self, extras: &[FindingExtra]) -> u32 {
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
        {
            ex.scalar_count
        } else {
            1
        }
    }

    #[inline]
    fn repeat_count(&self, extras: &[FindingExtra]) -> u32 {
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
        {
            ex.repeat_count
        } else {
            1
        }
    }

    #[inline]
    fn rle_dec_step(&self, extras: &[FindingExtra]) -> usize {
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
            && ex.repeat_count > 1
        {
            usize::from(ex.rle_dec_step)
        } else {
            usize::from(self.dec_len)
        }
    }

    #[inline]
    fn rle_dec_end(&self, extras: &[FindingExtra]) -> usize {
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
        {
            if ex.repeat_count <= 1 {
                ex.dec_end as usize
            } else {
                (self.dec_start as usize).saturating_add(
                    (ex.repeat_count as usize).saturating_mul(ex.rle_dec_step as usize),
                )
            }
        } else {
            (self.dec_start as usize).saturating_add(usize::from(self.dec_len))
        }
    }

    #[inline]
    fn step_dec(&self, extras: &[FindingExtra]) -> usize {
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
        {
            if ex.repeat_count > 1 {
                usize::from(ex.rle_dec_step)
            } else {
                ex.dec_end.saturating_sub(self.dec_start) as usize
            }
        } else {
            usize::from(self.dec_len)
        }
    }

    #[inline]
    fn is_pure_rle(&self, extras: &[FindingExtra]) -> bool {
        if self.extra_idx == NO_EXTRA {
            return true;
        }
        extras.get(self.extra_idx as usize).is_some_and(|ex| {
            ex.extra_reasons == 0
                && ex.extra_rules == 0
                && ex.tail_len == 0
                && ex.loc.0.is_empty()
                && ex.scalar_count == 1
        })
    }

    fn unpack_scalars(&self, extras: &[FindingExtra]) -> ScalarPrefix {
        let count = self.scalar_count(extras);
        let mut items = ['\0'; SCALARS_CAP];
        let mut len = if count > 0 { 1u8 } else { 0u8 };
        if len > 0 {
            items[0] = self.first_scalar;
        }
        if self.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get(self.extra_idx as usize)
        {
            let tail = usize::from(ex.tail_len).min(SCALARS_CAP - 1);
            for (i, &ch) in ex.tail_scalars.iter().take(tail).enumerate() {
                items[1 + i] = ch;
            }
            if tail > 0 {
                len = (1 + tail) as u8;
            }
        }
        let start_idx = u64::from(self.scalar_idx);
        ScalarPrefix {
            start_idx,
            end_idx: start_idx.saturating_add(u64::from(count)),
            items,
            len,
        }
    }

    fn take_first(&mut self, extras: &mut [FindingExtra]) -> StreamFinding {
        if self.extra_idx == NO_EXTRA {
            return *self;
        }
        let Some(ex) = extras.get_mut(self.extra_idx as usize) else {
            return *self;
        };
        if ex.repeat_count <= 1 {
            return *self;
        }
        let ds = ex.rle_dec_step;
        let os = ex.rle_orig_step;
        let mut first = *self;
        first.extra_idx = NO_EXTRA;
        first.dec_len = ds;
        first.orig_len = os;

        self.dec_start = self.dec_start.saturating_add(u32::from(ds));
        self.orig_start = self.orig_start.saturating_add(u32::from(os));
        self.column = self.column.saturating_add(1);
        self.scalar_idx = self.scalar_idx.saturating_add(1);
        ex.repeat_count -= 1;
        if ex.repeat_count == 1 {
            ex.dec_end = self.dec_start.saturating_add(u32::from(ds));
            ex.orig_end = self.orig_start.saturating_add(u32::from(os));
            ex.scalar_count = 1;
            self.extra_idx = NO_EXTRA;
            self.dec_len = ds;
            self.orig_len = os;
        }
        first
    }

    fn advance_by(&mut self, k: u32, extras: &mut [FindingExtra]) {
        if k == 0 || self.extra_idx == NO_EXTRA {
            return;
        }
        let Some(ex) = extras.get_mut(self.extra_idx as usize) else {
            return;
        };
        let ds = u32::from(ex.rle_dec_step);
        let os = u32::from(ex.rle_orig_step);
        self.dec_start = self.dec_start.saturating_add(k.saturating_mul(ds));
        self.orig_start = self.orig_start.saturating_add(k.saturating_mul(os));
        self.column = self.column.saturating_add(k);
        self.scalar_idx = self.scalar_idx.saturating_add(k);
        ex.repeat_count = ex.repeat_count.saturating_sub(k);
        if ex.repeat_count == 1 {
            ex.dec_end = self.dec_start.saturating_add(ds);
            ex.orig_end = self.orig_start.saturating_add(os);
            ex.scalar_count = 1;
            self.dec_len = ex.rle_dec_step;
            self.orig_len = ex.rle_orig_step;
            self.extra_idx = NO_EXTRA;
        }
    }

    fn can_rle_with(&self, next: &StreamFinding, extras: &[FindingExtra]) -> bool {
        if self.source != next.source
            || self.reason != next.reason
            || !self.is_pure_rle(extras)
            || next.extra_idx != NO_EXTRA
            || self.reason.joins_adjacent()
            || self.first_scalar != next.first_scalar
            || self.first_scalar == '\n'
        {
            return false;
        }
        let step = next.dec_len;
        let ostep = next.orig_len;
        if step == 0 {
            return false;
        }
        if self.extra_idx == NO_EXTRA {
            if self.dec_len != step || self.orig_len != ostep {
                return false;
            }
        } else {
            let Some(ex) = extras.get(self.extra_idx as usize) else {
                return false;
            };
            if ex.repeat_count == u32::MAX || ex.rle_dec_step != step || ex.rle_orig_step != ostep {
                return false;
            }
        }
        self.rle_dec_end(extras) == next.dec_start_usize()
    }

    fn is_aligned_single(
        &self,
        dec_start: usize,
        step: usize,
        scalar: char,
        extras: &[FindingExtra],
    ) -> bool {
        self.dec_start_usize() == dec_start
            && self.step_dec(extras) == step
            && self.is_pure_rle(extras)
            && self.first_scalar == scalar
            && !self.reason.joins_adjacent()
    }
}

/// One active group being assembled from narrow or wide findings.
#[derive(Clone)]
struct StreamGroup {
    start: usize,
    end: usize,
    orig_start: u64,
    orig_end: u64,
    line: u64,
    column: u64,
    best_class: ReviewClass,
    best_start: usize,
    best_end: usize,
    best_orig_start: u64,
    best_orig_end: u64,
    best_line: u64,
    best_column: u64,
    best_scalars: ScalarPrefix,
    union_scalars: ScalarPrefix,
    reasons: u64,
    rules: u32,
    run_end: Option<(Reason, usize)>,
    extra: OptBox<LocExtra>,
}

impl StreamGroup {
    fn new(f: &StreamFinding, extras: &[FindingExtra]) -> Self {
        let ex = (f.extra_idx != NO_EXTRA)
            .then(|| extras.get(f.extra_idx as usize))
            .flatten();
        let scalars = f.unpack_scalars(extras);
        let extra_reasons = ex.map_or(0, |e| e.extra_reasons);
        let extra_rules = ex.map_or(0, |e| e.extra_rules);
        let extra = ex.map_or_else(OptBox::none, |e| e.loc.clone());
        let start = f.dec_start_usize();
        let end = f.dec_end_usize(extras);
        let orig_start = u64::from(f.orig_start);
        let orig_end = u64::from(f.orig_end_u32(extras));
        let line = u64::from(f.line);
        let column = u64::from(f.column);
        Self {
            start,
            end,
            orig_start,
            orig_end,
            line,
            column,
            best_class: f.reason.class(),
            best_start: start,
            best_end: end,
            best_orig_start: orig_start,
            best_orig_end: orig_end,
            best_line: line,
            best_column: column,
            best_scalars: scalars,
            union_scalars: scalars,
            reasons: f.reason.bit() | extra_reasons,
            rules: source_bit(f.source) | extra_rules,
            run_end: f.reason.joins_adjacent().then_some((f.reason, end)),
            extra,
        }
    }

    #[inline]
    fn takes(&self, f: &StreamFinding, extras: &[FindingExtra]) -> bool {
        let fs = f.dec_start_usize();
        let fe = f.dec_end_usize(extras);
        (fs < self.end && self.start < fe)
            || (fs == self.start && fe == self.end)
            || self.run_end == Some((f.reason, fs))
    }

    fn add(&mut self, f: &StreamFinding, extras: &[FindingExtra]) -> Result<(), Exhaustion> {
        let ex = (f.extra_idx != NO_EXTRA)
            .then(|| extras.get(f.extra_idx as usize))
            .flatten();
        let scalars = f.unpack_scalars(extras);
        let extra_reasons = ex.map_or(0, |e| e.extra_reasons);
        let extra_rules = ex.map_or(0, |e| e.extra_rules);
        let fs = f.dec_start_usize();
        let fe = f.dec_end_usize(extras);
        let fos = u64::from(f.orig_start);
        let foe = u64::from(f.orig_end_u32(extras));
        let fl = u64::from(f.line);
        let fc = u64::from(f.column);

        if fe > self.end {
            self.end = fe;
            self.orig_end = foe;
        }
        if fs < self.start {
            self.start = fs;
            self.orig_start = fos;
            self.line = fl;
            self.column = fc;
        }
        self.union_scalars.merge(&scalars);
        let class = f.reason.class();
        if class < self.best_class {
            self.best_class = class;
            self.best_start = fs;
            self.best_end = fe;
            self.best_orig_start = fos;
            self.best_orig_end = foe;
            self.best_line = fl;
            self.best_column = fc;
            self.best_scalars = scalars;
        } else if class == self.best_class {
            if fs < self.best_start {
                self.best_start = fs;
                self.best_orig_start = fos;
                self.best_line = fl;
                self.best_column = fc;
            }
            if fe > self.best_end {
                self.best_end = fe;
                self.best_orig_end = foe;
            }
            if usize::from(self.best_scalars.len) < SCALARS_CAP
                && scalars.start_idx
                    > self
                        .best_scalars
                        .start_idx
                        .saturating_add(u64::from(self.best_scalars.len))
            {
                self.best_scalars.fill_from(&self.union_scalars);
            }
            self.best_scalars.merge(&scalars);
            if usize::from(self.best_scalars.len) < SCALARS_CAP {
                self.best_scalars.fill_from(&self.union_scalars);
            }
        } else if usize::from(self.best_scalars.len) < SCALARS_CAP {
            self.best_scalars.fill_from(&self.union_scalars);
        }
        self.reasons |= f.reason.bit() | extra_reasons;
        self.rules |= source_bit(f.source) | extra_rules;
        if f.reason.joins_adjacent() {
            self.run_end = Some((f.reason, fe));
        }
        if let Some(oe) = ex.and_then(|e| e.loc.as_ref()) {
            self.extra.get_or_insert_with(LocExtra::empty)?.merge(oe);
        }
        Ok(())
    }

    fn finish(self) -> Result<StreamLoc, Exhaustion> {
        let mut reasons = Reasons(self.reasons);
        if reasons.contains(Reason::BoundaryNonJoiner) {
            reasons = Reasons(reasons.0 & !WARNING_MASK);
        }
        let reason = reasons.iter().next().unwrap_or(Reason::Invisible);
        let (start, end, orig_start, orig_end, line, column, mut scalars) =
            if self.best_class == reason.class() {
                let mut best_scalars = self.best_scalars;
                best_scalars.fill_from(&self.union_scalars);
                (
                    self.best_start,
                    self.best_end,
                    self.best_orig_start,
                    self.best_orig_end,
                    self.best_line,
                    self.best_column,
                    best_scalars,
                )
            } else {
                (
                    self.start,
                    self.end,
                    self.orig_start,
                    self.orig_end,
                    self.line,
                    self.column,
                    self.union_scalars,
                )
            };
        let cap = scalars.total().min(SCALARS_CAP as u64) as u8;
        if scalars.len > cap {
            scalars.len = cap;
        }
        let extra = if reason == Reason::MixedScriptWord
            || reason == Reason::VariationSelectors
            || reasons.contains(Reason::TagPayload)
        {
            self.extra
        } else {
            OptBox::none()
        };
        Ok(StreamLoc {
            start,
            end,
            orig_start,
            orig_end,
            line,
            column,
            reason,
            secondary: reasons.0 & !reason.bit(),
            rules: self.rules,
            scalars,
            extra,
            is_narrow: !reason.is_wide(),
        })
    }
}

/// One finished location held in [`StreamTally`].
#[derive(Clone)]
struct StreamLoc {
    start: usize,
    end: usize,
    orig_start: u64,
    orig_end: u64,
    line: u64,
    column: u64,
    reason: Reason,
    secondary: u64,
    rules: u32,
    scalars: ScalarPrefix,
    extra: OptBox<LocExtra>,
    is_narrow: bool,
}

impl StreamLoc {
    #[inline]
    const fn key(&self) -> (Reason, usize, usize) {
        (self.reason, self.start, self.end)
    }

    fn patch_wide(&mut self, w_start: usize, w_end: usize, reason: Reason, source: u8) -> bool {
        let quiet_non_joiner =
            self.reason == Reason::BoundaryNonJoiner && self.start == w_start && self.end == w_end;
        if self.start < w_end
            && w_start < self.end
            && (reason.class() >= self.reason.class() || quiet_non_joiner)
        {
            self.secondary |= reason.bit();
            self.secondary &= !self.reason.bit();
            self.rules |= source_bit(source);
            true
        } else {
            false
        }
    }
}

impl PartialEq for StreamLoc {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for StreamLoc {}

impl PartialOrd for StreamLoc {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for StreamLoc {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

type StreamLocKey = (Reason, usize, usize);

/// Kept locations a review's tally sizes its storage for at the first one, so the default
/// `shown` (64) never reallocates.
const PRESIZED_LOCATIONS: usize = 256;

/// Streaming tally keeping exact counts plus class/reason representatives and top `shown`
/// locations. Allocated lazily inside `OptBox<StreamTally>` so clean text allocates 0 bytes.
///
/// Kept locations live in `best_pool` indexed by `u32` slots held in `best_heap` (max-heap by
/// [`StreamLocKey`]) and `narrow_kept` (lazily sorted by `(start, end, slot)` for O(log K)
/// wide-patch lookup).
struct StreamTally {
    classes: [u64; 6],
    reasons: [u64; Reason::COUNT],
    total: u64,
    rs_lines: u64,
    first_rs_line: u64,
    last_rs_line: u64,
    best_pool: Vec<StreamLoc>,
    best_heap: BinaryHeap<(StreamLocKey, u32)>,
    narrow_kept: Vec<(usize, usize, u32)>,
    narrow_kept_unsorted: bool,
    shown: usize,
    first: [Option<StreamLoc>; Reason::COUNT],
    max_narrow_end_kept: usize,
    max_narrow_span_kept: usize,
}

impl StreamTally {
    fn new(shown: usize) -> Self {
        Self {
            classes: [0; 6],
            reasons: [0; Reason::COUNT],
            total: 0,
            rs_lines: 0,
            first_rs_line: 0,
            last_rs_line: 0,
            best_pool: Vec::new(),
            best_heap: BinaryHeap::new(),
            narrow_kept: Vec::new(),
            narrow_kept_unsorted: false,
            shown,
            first: [const { None }; Reason::COUNT],
            max_narrow_end_kept: 0,
            max_narrow_span_kept: 0,
        }
    }

    #[inline]
    fn record_rs_line(&mut self, line: u64) {
        if line == 0 {
            return;
        }
        if self.first_rs_line == 0 {
            self.first_rs_line = line;
        }
        if line != self.last_rs_line {
            self.rs_lines = self.rs_lines.saturating_add(1);
            self.last_rs_line = line;
        }
    }

    #[inline]
    fn record_bulk_rs_lines(&mut self, add_lines: u64, first_line: u64, last_line: u64) {
        if add_lines == 0 {
            return;
        }
        let overlap = u64::from(
            (self.last_rs_line != 0 && self.last_rs_line == first_line)
                || (self.first_rs_line != 0 && self.first_rs_line == last_line),
        );
        self.rs_lines = self
            .rs_lines
            .saturating_add(add_lines.saturating_sub(overlap));
        if self.first_rs_line == 0 || first_line < self.first_rs_line {
            self.first_rs_line = first_line;
        }
        if last_line > self.last_rs_line {
            self.last_rs_line = last_line;
        }
    }

    fn record_bulk(&mut self, reason: Reason, count: u64) -> Result<(), Exhaustion> {
        if count == 0 {
            return Ok(());
        }
        let class = self
            .classes
            .get_mut(reason.class().index())
            .ok_or(Exhaustion::Internal)?;
        *class = class.saturating_add(count);
        let rc = self
            .reasons
            .get_mut(reason.index())
            .ok_or(Exhaustion::Internal)?;
        *rc = rc.saturating_add(count);
        self.total = self.total.saturating_add(count);
        Ok(())
    }

    /// True iff a settled location with `(reason, next_start)` can never enter `first` or `best`,
    /// regardless of its end offset.
    #[inline]
    fn is_saturated_for(&self, reason: Reason, next_start: usize) -> bool {
        if self.shown == 0 {
            return true;
        }
        if self.best_heap.len() < self.shown {
            return false;
        }
        let Some(Some(first)) = self.first.get(reason.index()) else {
            return false;
        };
        if first.start >= next_start {
            return false;
        }
        self.best_heap
            .peek()
            .is_some_and(|&((w_reason, w_start, _), _)| (w_reason, w_start) < (reason, next_start))
    }

    fn compact_narrow_kept(&mut self) {
        let pool = &self.best_pool;
        self.narrow_kept.retain(|&(s, e, slot)| {
            pool.get(slot as usize)
                .is_some_and(|loc| loc.is_narrow && loc.start == s && loc.end == e)
        });
        let mut max_end = 0usize;
        let mut max_span = 0usize;
        for slot in self.first.iter().flatten() {
            if slot.is_narrow {
                max_end = max_end.max(slot.end);
                max_span = max_span.max(slot.end.saturating_sub(slot.start));
            }
        }
        for &(s, e, _) in &self.narrow_kept {
            max_end = max_end.max(e);
            max_span = max_span.max(e.saturating_sub(s));
        }
        self.max_narrow_end_kept = max_end;
        self.max_narrow_span_kept = max_span;
    }

    fn insert_best(&mut self, loc: StreamLoc) -> Result<(), Exhaustion> {
        let key = loc.key();
        let is_narrow = loc.is_narrow;
        let start = loc.start;
        let end = loc.end;
        let slot = if self.best_heap.len() >= self.shown {
            let Some((_, slot)) = self.best_heap.pop() else {
                return Err(Exhaustion::Internal);
            };
            let dst = self
                .best_pool
                .get_mut(slot as usize)
                .ok_or(Exhaustion::Internal)?;
            *dst = loc;
            self.best_heap.push((key, slot));
            slot
        } else {
            let slot = u32::try_from(self.best_pool.len()).map_err(|_| Exhaustion::Internal)?;
            // The first kept location sizes the pool and heap for `shown` locations, up to
            // `PRESIZED_LOCATIONS`, so they do not reallocate on the way.
            let want = if self.best_pool.capacity() == 0 {
                self.shown.min(PRESIZED_LOCATIONS)
            } else {
                1
            };
            self.best_pool
                .try_reserve(want)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            self.best_heap
                .try_reserve(want)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            self.best_pool.push(loc);
            self.best_heap.push((key, slot));
            slot
        };
        if is_narrow {
            let limit = self.shown.saturating_mul(2).max(64);
            if self.narrow_kept.len() >= limit {
                self.compact_narrow_kept();
            }
            if let Some(&(prev_s, _, _)) = self.narrow_kept.last()
                && start < prev_s
            {
                self.narrow_kept_unsorted = true;
            }
            let want = if self.narrow_kept.capacity() == 0 {
                limit.min(2 * PRESIZED_LOCATIONS)
            } else {
                1
            };
            self.narrow_kept
                .try_reserve(want)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            self.narrow_kept.push((start, end, slot));
            let span = end.saturating_sub(start);
            if span > self.max_narrow_span_kept {
                self.max_narrow_span_kept = span;
            }
            if end > self.max_narrow_end_kept {
                self.max_narrow_end_kept = end;
            }
        }
        Ok(())
    }

    fn record(&mut self, loc: StreamLoc) -> Result<(), Exhaustion> {
        let class = self
            .classes
            .get_mut(loc.reason.class().index())
            .ok_or(Exhaustion::Internal)?;
        *class = class.saturating_add(1);
        let count = self
            .reasons
            .get_mut(loc.reason.index())
            .ok_or(Exhaustion::Internal)?;
        *count = count.saturating_add(1);
        self.total = self.total.saturating_add(1);
        if loc.reason == Reason::RepeatedSpaces {
            self.record_rs_line(loc.line);
        }
        let first = self
            .first
            .get_mut(loc.reason.index())
            .ok_or(Exhaustion::Internal)?;
        let update_first = first
            .as_ref()
            .is_none_or(|kept| (loc.start, loc.end) < (kept.start, kept.end));
        let keep_in_best = if self.shown == 0 {
            false
        } else if self.best_heap.len() >= self.shown {
            self.best_heap
                .peek()
                .is_some_and(|&(worst_key, _)| loc.key() < worst_key)
        } else {
            true
        };
        if loc.is_narrow && (keep_in_best || update_first) {
            if loc.end > self.max_narrow_end_kept {
                self.max_narrow_end_kept = loc.end;
            }
            let span = loc.end.saturating_sub(loc.start);
            if span > self.max_narrow_span_kept {
                self.max_narrow_span_kept = span;
            }
        }
        if !keep_in_best {
            if update_first {
                *first = Some(loc);
            }
            return Ok(());
        }
        if update_first {
            *first = Some(loc.clone());
        }
        self.insert_best(loc)
    }

    fn patch_narrow_with_wide(
        &mut self,
        w_start: usize,
        w_end: usize,
        reason: Reason,
        source: u8,
    ) -> bool {
        if w_start >= self.max_narrow_end_kept {
            return false;
        }
        let mut patched = false;
        for slot in self.first.iter_mut().flatten() {
            if slot.is_narrow {
                patched |= slot.patch_wide(w_start, w_end, reason, source);
            }
        }
        if !self.narrow_kept.is_empty() {
            if self.narrow_kept_unsorted {
                self.compact_narrow_kept();
                // Entries with equal spans differ only in their slot, and each slot is patched
                // on its own, so the order of ties changes nothing.
                bounded_unicode::sort::sort_unstable_by_key(&mut self.narrow_kept, |&(s, e, _)| {
                    (s, e)
                });
                self.narrow_kept_unsorted = false;
            }
            let min_s = w_start.saturating_sub(self.max_narrow_span_kept);
            let mut idx = self.narrow_kept.partition_point(|&(s, _, _)| s < min_s);
            while let Some(&(s, e, slot)) = self.narrow_kept.get(idx) {
                if s >= w_end {
                    break;
                }
                if e > w_start
                    && let Some(loc) = self.best_pool.get_mut(slot as usize)
                    && loc.is_narrow
                    && loc.start == s
                    && loc.end == e
                {
                    patched |= loc.patch_wide(w_start, w_end, reason, source);
                }
                idx += 1;
            }
        }
        patched
    }

    fn reset(&mut self) {
        self.classes = [0; 6];
        self.reasons = [0; Reason::COUNT];
        self.total = 0;
        self.rs_lines = 0;
        self.first_rs_line = 0;
        self.last_rs_line = 0;
        self.best_pool.clear();
        self.best_heap.clear();
        self.narrow_kept.clear();
        self.narrow_kept_unsorted = false;
        for slot in &mut self.first {
            *slot = None;
        }
        self.max_narrow_end_kept = 0;
        self.max_narrow_span_kept = 0;
    }

    fn merge_from(&mut self, other: &mut StreamTally) -> Result<(), Exhaustion> {
        for (dst, &src) in self.classes.iter_mut().zip(other.classes.iter()) {
            *dst = dst.saturating_add(src);
        }
        for (dst, &src) in self.reasons.iter_mut().zip(other.reasons.iter()) {
            *dst = dst.saturating_add(src);
        }
        self.total = self.total.saturating_add(other.total);
        self.record_bulk_rs_lines(other.rs_lines, other.first_rs_line, other.last_rs_line);
        self.max_narrow_end_kept = self.max_narrow_end_kept.max(other.max_narrow_end_kept);
        self.max_narrow_span_kept = self.max_narrow_span_kept.max(other.max_narrow_span_kept);
        for (dst, src_opt) in self.first.iter_mut().zip(other.first.iter_mut()) {
            if let Some(src) = src_opt.take()
                && dst
                    .as_ref()
                    .is_none_or(|kept| (src.start, src.end) < (kept.start, kept.end))
            {
                *dst = Some(src);
            }
        }
        for loc in other.best_pool.drain(..) {
            if self.shown == 0 {
                break;
            }
            if self.best_heap.len() >= self.shown
                && self
                    .best_heap
                    .peek()
                    .is_none_or(|&(worst_key, _)| loc.key() >= worst_key)
            {
                continue;
            }
            self.insert_best(loc)?;
        }
        other.reset();
        Ok(())
    }

    fn into_shown(mut self, summarized_reasons: u64) -> Result<Vec<StreamLoc>, Exhaustion> {
        if self.shown == 0 {
            return Ok(Vec::new());
        }
        let is_suppressed = |loc: &StreamLoc| {
            (summarized_reasons & loc.reason.bit()) != 0
                && (loc.secondary & !summarized_reasons) == 0
        };
        let mut chosen: Vec<StreamLoc> = Vec::new();
        chosen
            .try_reserve_exact(self.shown.min(Reason::COUNT + self.best_heap.len()))
            .map_err(|_| Exhaustion::AllocationFailed)?;
        let mut picked_first: [Option<(usize, usize)>; Reason::COUNT] = [None; Reason::COUNT];
        // Pick the earliest representative per class first, moving it without cloning.
        for class in ReviewClass::ALL {
            if chosen.len() >= self.shown {
                break;
            }
            let idx = Reason::ALL
                .iter()
                .filter(|reason| reason.class() == class)
                .find_map(|reason| {
                    let i = reason.index();
                    self.first
                        .get(i)
                        .and_then(Option::as_ref)
                        .filter(|loc| !is_suppressed(loc))
                        .map(|_| i)
                });
            if let Some(i) = idx
                && let Some(loc) = self.first.get_mut(i).and_then(Option::take)
            {
                if let Some(pf) = picked_first.get_mut(i) {
                    *pf = Some((loc.start, loc.end));
                }
                chosen.push(loc);
            }
        }
        // Then earliest representative per reason, moving without cloning.
        for (i, slot) in self.first.iter_mut().enumerate() {
            if chosen.len() >= self.shown {
                break;
            }
            if let Some(loc) = slot.take()
                && !is_suppressed(&loc)
            {
                if let Some(pf) = picked_first.get_mut(i) {
                    *pf = Some((loc.start, loc.end));
                }
                chosen.push(loc);
            }
        }
        let mut best = self.best_pool;
        best.sort_unstable();
        let mut prev_key: Option<StreamLocKey> = None;
        for loc in best {
            if chosen.len() >= self.shown {
                break;
            }
            if is_suppressed(&loc) {
                continue;
            }
            let key = loc.key();
            if picked_first.get(key.0.index()).copied().flatten() == Some((key.1, key.2)) {
                continue;
            }
            if prev_key == Some(key) {
                continue;
            }
            prev_key = Some(key);
            chosen.push(loc);
        }
        chosen.sort_unstable();
        Ok(chosen)
    }
}

/// Pending leading U+FEFF at byte 0 awaiting up to 2 scalars to distinguish `#!`.
#[derive(Clone, Copy)]
struct PendingLeadingBom {
    orig_end: u64,
    rules: u32,
    seen: [char; 2],
    seen_len: u8,
}

/// Pending styled character needing the first non-mark scalar after it to decide
/// `Reason::Typography` vs `Reason::StyledLetter`.
#[derive(Clone)]
struct PendingStyled {
    finding: StreamFinding,
    non_cjk_or_digit: bool,
}

/// Maximal run of letters with Unicode `<super>` or `<sub>` decomposition awaiting the first
/// non-mark, non-super/sub-letter scalar after the run. Entries live in the reusable
/// `ReviewState::super_sub_head` buffer capped at `self.shown.max(1)`.
struct SuperSubRun {
    before_is_index_base: bool,
    before_is_letter: bool,
    run_start_dec: usize,
    run_end_dec: usize,
    total_count: u64,
    tail_first_dec: usize,
    tail_count: u64,
}

/// A run of consecutive tabs inside a line-leading `[ \t]+` prefix awaiting the first scalar
/// after the prefix to decide whether the prefix is layout indentation (discarded) or reported.
#[derive(Clone, Copy)]
struct LeadTabRun {
    dec_start: usize,
    dec_end: usize,
    orig_start: u64,
    orig_end: u64,
    scalar_idx: u64,
    line: u64,
    column: u64,
    count: u64,
}

/// Line-leading `[ \t]+` prefix awaiting its terminating scalar.
struct PendingLeadIndent {
    run_start_dec: usize,
    run_end_dec: usize,
    open_tab: Option<LeadTabRun>,
    tail_first_dec: usize,
    tail_last_end_dec: usize,
    tail_count: u64,
}

/// Run of direction marks (`U+200E`, `U+200F`, `U+061C`) awaiting the first scalar after the run
/// to decide `DirectionMarkInWord` vs `DirectionMark`. Entries live in the reusable
/// `ReviewState::dir_mark_head` buffer to avoid per-run allocations.
struct DirMarkRun {
    before_letter_or_digit: bool,
    run_start_dec: usize,
    run_end_dec: usize,
    total_count: u64,
    tail_first_dec: usize,
    tail_count: u64,
}

#[derive(Clone, Copy)]
struct DirMarkEntry {
    scalar: char,
    dec_start: usize,
    dec_end: usize,
    orig_start: u64,
    orig_end: u64,
    scalar_idx: u64,
    line: u64,
    column: u64,
    extra_rules: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ZwnjSideKind {
    ArabicLetter,
    OtherLetter,
    Passed,
    Blocker,
}

/// RLE-compressed contiguous run of `U+200C` scalars tracking `non_joiner_after_virama` and
/// `non_joiner_in_arabic` context chunk-invariantly in O(1) memory.
#[derive(Clone, Copy)]
struct ZwnjBoundaryRun {
    dec_start: usize,
    dec_end: usize,
    after_virama: bool,
    left_arabic: Option<bool>,
    left_dist: u8,
    right_arabic: Option<Option<bool>>,
    right_dist: u8,
}

impl ZwnjBoundaryRun {
    fn is_arabic_at(&self, dec_start: usize) -> Option<bool> {
        let after_zwnjs = self.dec_end.saturating_sub(dec_start.saturating_add(3)) / 3;
        let eff_right = if after_zwnjs > NON_JOINER_REACH {
            None
        } else {
            let right = self.right_arabic?;
            if after_zwnjs.saturating_add(usize::from(self.right_dist)) <= NON_JOINER_REACH {
                right
            } else {
                None
            }
        };
        let before_zwnjs = dec_start.saturating_sub(self.dec_start) / 3;
        let eff_left =
            if before_zwnjs.saturating_add(usize::from(self.left_dist)) <= NON_JOINER_REACH {
                self.left_arabic
            } else {
                None
            };
        Some(match (eff_left, eff_right) {
            (Some(a), Some(b)) => a && b,
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => false,
        })
    }
}

/// Pending ASCII word observed in Tier-1 clean-ASCII fast path, seeded into `MixedScriptWordsMachine`
/// Metadata for an active word tracked in `ReviewState::word_bufs`.
#[derive(Clone, Copy)]
struct WordInfo {
    start: StartInfo,
    end: ScalarSnap,
    slot: u8,
    len: usize,
    too_long: bool,
}

/// Compact state of a trailing single-script boring word built by the skim (bytes stored in
/// `ReviewState::word_bufs[PENDING_WORD_SLOT]`) and materialized into `word_a_info` without
/// copying the probe buffer.
#[derive(Clone, Copy)]
struct PendingBoringWord {
    word: BoringWord,
    start_info: StartInfo,
    last_letter_snap: ScalarSnap,
    len: usize,
    too_long: bool,
}

const PENDING_WORD_SLOT: u8 = 3;

/// State held while `OuterWhitespaceMachine` is open so wide-only runs inside outer whitespace
/// collapse correctly with `OuterWhitespace` (e.g., `" \u{0301}\u{0316}"`) and wide findings in
/// mid-text whitespace runs group together (e.g., `"abc  \ndef"`).
///
/// Closed wide locations accumulate in the single reusable `ReviewState::pow_tally` (allocated
/// lazily only when one whitespace run holds 2+ separate wide groups, keeping memory O(shown)
/// and eliminating per-run ~9 KiB allocations).
struct PendingOuterWs {
    start_dec: usize,
    narrow_seen: bool,
    wide_group: Option<StreamGroup>,
    collapsed_reasons: u64,
    collapsed_rules: u32,
}

impl PendingOuterWs {
    fn take_wide_group_and_flush_tally(
        &mut self,
        pow_tally: &mut OptBox<StreamTally>,
        pow_has_items: &mut bool,
        main_tally: &mut OptBox<StreamTally>,
        shown: usize,
    ) -> Result<Option<StreamGroup>, Exhaustion> {
        let pending_group = self.wide_group.take();
        if *pow_has_items {
            if let Some(pt) = pow_tally.as_mut() {
                let mt = main_tally.get_or_insert_with(|| StreamTally::new(shown))?;
                mt.merge_from(pt)?;
            }
            *pow_has_items = false;
        }
        Ok(pending_group)
    }
}

/// The finding the latest standard narrow event of one rule on one scalar made, so the next event
/// of that rule on the next copy of the scalar makes its finding from it: a scalar's coordinates
/// after an identical scalar other than LF follow from the earlier one's.
#[derive(Clone, Copy)]
struct EventRunTail {
    rule: RuleId,
    kind: MatchKind,
    finding: StreamFinding,
}

impl EventRunTail {
    /// The finding the event of `rule` and `kind` at `dec_start..dec_end` makes, if it is the next
    /// of this run.
    fn next(
        &self,
        rule: RuleId,
        kind: MatchKind,
        dec_start: usize,
        dec_end: usize,
    ) -> Option<StreamFinding> {
        let f = self.finding;
        let step = usize::from(f.dec_len);
        (rule == self.rule
            && kind == self.kind
            && dec_start == f.dec_start_usize() + step
            && dec_end == dec_start + step)
            .then(|| {
                let mut next = f;
                next.dec_start = f.dec_start.saturating_add(u32::from(f.dec_len));
                next.orig_start = f.orig_start.saturating_add(u32::from(f.orig_len));
                next.column = f.column.saturating_add(1);
                next.scalar_idx = f.scalar_idx.saturating_add(1);
                next
            })
    }
}

/// The start and end of the last finding of `f`, a finding or a run of them.
fn wide_last_key(f: &StreamFinding, extras: &[FindingExtra]) -> (u32, u32) {
    match (f.extra_idx != NO_EXTRA)
        .then(|| extras.get(f.extra_idx as usize))
        .flatten()
    {
        Some(ex) if ex.repeat_count > 1 => {
            let back = (ex.repeat_count - 1).saturating_mul(u32::from(ex.rle_dec_step));
            (
                f.dec_start.saturating_add(back),
                ex.dec_end.saturating_add(back),
            )
        }
        _ => (f.dec_start, f.dec_end_u32(extras)),
    }
}

/// Extend `back`, a queued wide finding or run, by `next` if `next` repeats its last finding at
/// the run's stride: the same rule, reason, length, scalars and extra detail, on the same line,
/// later by at most 255 bytes, original units and scalars. A lone finding becomes a run of two.
fn extend_wide_run(
    back: &mut StreamFinding,
    next: &StreamFinding,
    extras: &mut Vec<FindingExtra>,
    extras_cap: &mut usize,
    acct: &mut Accounting<'_>,
) -> Result<bool, Exhaustion> {
    if back.source != next.source
        || back.reason != next.reason
        || back.first_scalar != next.first_scalar
        || back.line != next.line
    {
        return Ok(false);
    }
    let back_ex = (back.extra_idx != NO_EXTRA)
        .then(|| extras.get(back.extra_idx as usize))
        .flatten();
    let next_ex = (next.extra_idx != NO_EXTRA)
        .then(|| extras.get(next.extra_idx as usize))
        .flatten();
    let repeat = back_ex.map_or(1, |ex| ex.repeat_count);
    // The shape of an element: its lengths, scalar count, later scalars and extra detail.
    let shape = |f: &StreamFinding, ex: Option<&FindingExtra>| {
        let dec_end = ex.map_or(f.dec_start.saturating_add(u32::from(f.dec_len)), |e| {
            e.dec_end
        });
        let orig_end = ex.map_or(f.orig_start.saturating_add(u32::from(f.orig_len)), |e| {
            e.orig_end
        });
        let (scalar_count, tail_len, tail, reasons, rules, loc_empty) =
            ex.map_or((1, 0, ['\0'; SCALARS_CAP - 1], 0, 0, true), |e| {
                (
                    e.scalar_count,
                    e.tail_len,
                    e.tail_scalars,
                    e.extra_reasons,
                    e.extra_rules,
                    e.loc.0.is_empty(),
                )
            });
        (
            dec_end.wrapping_sub(f.dec_start),
            orig_end.wrapping_sub(f.orig_start),
            scalar_count,
            tail_len,
            tail,
            reasons,
            rules,
            loc_empty,
        )
    };
    let back_shape = shape(back, back_ex);
    let next_shape = shape(next, next_ex);
    if back_shape != next_shape || !back_shape.7 {
        return Ok(false);
    }
    // Where the last element of `back` starts.
    let (steps, last) = match back_ex {
        Some(ex) if repeat > 1 => {
            let k = repeat - 1;
            let (ds, os, ss) = (
                u32::from(ex.rle_dec_step),
                u32::from(ex.rle_orig_step),
                u32::from(ex.rle_scalar_step),
            );
            (
                Some((ds, os, ss)),
                (
                    back.dec_start.saturating_add(k.saturating_mul(ds)),
                    back.orig_start.saturating_add(k.saturating_mul(os)),
                    back.scalar_idx.saturating_add(k.saturating_mul(ss)),
                    back.column.saturating_add(k.saturating_mul(ss)),
                ),
            )
        }
        _ => (
            None,
            (
                back.dec_start,
                back.orig_start,
                back.scalar_idx,
                back.column,
            ),
        ),
    };
    if next.dec_start <= last.0
        || next.orig_start < last.1
        || next.scalar_idx <= last.2
        || next.column < last.3
    {
        return Ok(false);
    }
    let ds = next.dec_start - last.0;
    let os = next.orig_start - last.1;
    let ss = next.scalar_idx - last.2;
    if next.column - last.3 != ss {
        return Ok(false);
    }
    match steps {
        Some(run_steps) => {
            if run_steps != (ds, os, ss) || repeat == u32::MAX {
                return Ok(false);
            }
            if let Some(ex) = extras.get_mut(back.extra_idx as usize) {
                ex.repeat_count += 1;
            }
        }
        None => {
            let (Ok(ds8), Ok(os8), Ok(ss8)) =
                (u8::try_from(ds), u8::try_from(os), u8::try_from(ss))
            else {
                return Ok(false);
            };
            if back.extra_idx == NO_EXTRA {
                let idx = u32::try_from(extras.len()).map_err(|_| Exhaustion::Internal)?;
                if idx == NO_EXTRA {
                    return Err(Exhaustion::Internal);
                }
                acct.push_tracked(
                    extras,
                    extras_cap,
                    FindingExtra {
                        dec_end: back.dec_start.saturating_add(u32::from(back.dec_len)),
                        orig_end: back.orig_start.saturating_add(u32::from(back.orig_len)),
                        scalar_count: 1,
                        repeat_count: 1,
                        rle_dec_step: 0,
                        rle_orig_step: 0,
                        rle_scalar_step: 0,
                        tail_len: 0,
                        extra_reasons: 0,
                        extra_rules: 0,
                        tail_scalars: ['\0'; SCALARS_CAP - 1],
                        loc: OptBox::none(),
                    },
                )?;
                back.extra_idx = idx;
            }
            let Some(ex) = extras.get_mut(back.extra_idx as usize) else {
                return Err(Exhaustion::Internal);
            };
            ex.repeat_count = 2;
            ex.rle_dec_step = ds8;
            ex.rle_orig_step = os8;
            ex.rle_scalar_step = ss8;
        }
    }
    Ok(true)
}

/// Split the first finding off the wide run `run`, returning it with its own copy of the
/// run's extra; `run` moves on to its next finding.
fn take_first_wide(
    run: &mut StreamFinding,
    extras: &mut [FindingExtra],
) -> Result<(StreamFinding, FindingExtra), Exhaustion> {
    let ex = extras
        .get_mut(run.extra_idx as usize)
        .ok_or(Exhaustion::Internal)?;
    let mut own = ex.clone();
    own.repeat_count = 1;
    own.rle_dec_step = 0;
    own.rle_orig_step = 0;
    own.rle_scalar_step = 0;
    let first = *run;
    let (ds, os, ss) = (
        u32::from(ex.rle_dec_step),
        u32::from(ex.rle_orig_step),
        u32::from(ex.rle_scalar_step),
    );
    run.dec_start = run.dec_start.saturating_add(ds);
    run.orig_start = run.orig_start.saturating_add(os);
    run.scalar_idx = run.scalar_idx.saturating_add(ss);
    run.column = run.column.saturating_add(ss);
    ex.dec_end = ex.dec_end.saturating_add(ds);
    ex.orig_end = ex.orig_end.saturating_add(os);
    ex.repeat_count -= 1;
    if ex.repeat_count == 1 {
        ex.rle_dec_step = 0;
        ex.rle_orig_step = 0;
        ex.rle_scalar_step = 0;
    }
    Ok((first, own))
}

/// Wide-rule open-interval attachment tracker.
#[derive(Clone, Copy)]
struct OpenWideTrack {
    start: usize,
    reason: Reason,
    min_qualifying_start: usize,
    quiet_nj_end: Option<usize>,
}

impl OpenWideTrack {
    fn note_narrow(&mut self, loc: &StreamLoc) {
        self.note_narrow_raw(loc.start, loc.end, loc.reason.class(), loc.reason);
    }

    fn note_narrow_raw(&mut self, ns: usize, ne: usize, nclass: ReviewClass, nreason: Reason) {
        if ne > self.start && self.reason.class() >= nclass {
            self.min_qualifying_start = self.min_qualifying_start.min(ns);
        }
        if nreason == Reason::BoundaryNonJoiner && ns == self.start {
            self.quiet_nj_end = Some(ne);
        }
    }

    const fn is_attached(&self, dec_end: usize) -> bool {
        self.min_qualifying_start < dec_end || matches!(self.quiet_nj_end, Some(e) if e == dec_end)
    }
}

/// One contiguous 1-based inclusive departing line range on the stack.
#[derive(Clone, Copy)]
struct RawLineRange {
    start: u64,
    end: u64,
}

impl RawLineRange {
    const EMPTY: Self = Self { start: 0, end: 0 };
}

/// Stack-only buffer of the first [`LAYOUT_DEPARTURES_KEPT`] contiguous departing line ranges.
#[derive(Clone, Copy)]
struct LineRangeBuf {
    ranges: [RawLineRange; LAYOUT_DEPARTURES_KEPT],
    len: u8,
}

impl LineRangeBuf {
    const EMPTY: Self = Self {
        ranges: [RawLineRange::EMPTY; LAYOUT_DEPARTURES_KEPT],
        len: 0,
    };

    #[inline]
    fn is_closed(&self, cur_line: u64) -> bool {
        usize::from(self.len) >= LAYOUT_DEPARTURES_KEPT
            && self
                .ranges
                .last()
                .is_some_and(|last| cur_line > last.end.saturating_add(1))
    }

    #[inline]
    fn checkpoint(&self) -> (u8, u64) {
        let last_end = if self.len > 0 {
            self.ranges
                .get(usize::from(self.len - 1))
                .map_or(0, |r| r.end)
        } else {
            0
        };
        (self.len, last_end)
    }

    #[inline]
    fn rollback(&mut self, ck: (u8, u64)) {
        self.len = ck.0;
        if ck.0 > 0
            && let Some(last) = self.ranges.get_mut(usize::from(ck.0 - 1))
        {
            last.end = ck.1;
        }
    }

    #[inline]
    fn push_line(&mut self, line: u64) {
        self.push_range(line, line);
    }

    #[inline]
    fn push_range(&mut self, start: u64, end: u64) {
        if start > end {
            return;
        }
        if self.len > 0
            && let Some(last) = self.ranges.get_mut(usize::from(self.len - 1))
            && start == last.end.saturating_add(1)
        {
            last.end = end;
            return;
        }
        let idx = usize::from(self.len);
        if let Some(slot) = self.ranges.get_mut(idx) {
            *slot = RawLineRange { start, end };
            self.len += 1;
        }
    }

    fn into_public(self, total: u64) -> Result<LayoutDepartures, Exhaustion> {
        let mut items = Vec::new();
        let kept = usize::from(self.len);
        if kept > 0 {
            items
                .try_reserve_exact(kept)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            for range in self.ranges.iter().take(kept) {
                items.push(LayoutDeparture {
                    start_line: range.start,
                    end_line: range.end,
                });
            }
        }
        Ok(LayoutDepartures::new(items, total))
    }
}

/// Stack-only tracker for repetitive layout conventions (CRLF line endings and structural tabs)
/// with bounded coalesced line-range buffers. Zero heap allocation.
struct LayoutTracker {
    crlf_lines: u64,
    lf_lines: u64,
    tab_lines: u64,
    cur_line_has_tab: bool,
    lf_ranges: LineRangeBuf,
    no_tab_ranges: LineRangeBuf,
}

impl LayoutTracker {
    const fn new() -> Self {
        Self {
            crlf_lines: 0,
            lf_lines: 0,
            tab_lines: 0,
            cur_line_has_tab: false,
            lf_ranges: LineRangeBuf::EMPTY,
            no_tab_ranges: LineRangeBuf::EMPTY,
        }
    }

    #[inline]
    fn close_line(&mut self, line: u64) {
        if self.cur_line_has_tab {
            self.tab_lines = self.tab_lines.saturating_add(1);
        } else {
            self.no_tab_ranges.push_line(line);
        }
        self.cur_line_has_tab = false;
    }

    fn build_conventions(
        &self,
        total_lines: u64,
        rs_lines: u64,
        reasons: &[u64; Reason::COUNT],
    ) -> Result<(Vec<LayoutConvention>, u64), Exhaustion> {
        let line_breaks = self.crlf_lines.saturating_add(self.lf_lines);
        let mut out = Vec::new();
        let mut mask = 0u64;

        // 1. CRLF line endings: >= 5 CRLF breaks and >= 80% of all CRLF+LF breaks.
        if self.crlf_lines >= LAYOUT_CONVENTION_MIN_LINES
            && self.crlf_lines.saturating_mul(5) >= line_breaks.saturating_mul(4)
        {
            let departures = self.lf_ranges.into_public(self.lf_lines)?;
            out.try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            out.push(LayoutConvention {
                kind: LayoutConventionKind::CrlfLineEndings,
                matching_lines: self.crlf_lines,
                total_lines: line_breaks,
                locations: reasons[Reason::LineEnding.index()],
                departures,
            });
            mask |= Reason::LineEnding.bit();
        }

        // 2. Structural tabs: >= 5 lines and strictly > 50% of all lines.
        if self.tab_lines >= LAYOUT_CONVENTION_MIN_LINES
            && self.tab_lines.saturating_mul(2) > total_lines
        {
            let total_dep = total_lines.saturating_sub(self.tab_lines);
            let departures = self.no_tab_ranges.into_public(total_dep)?;
            out.try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            out.push(LayoutConvention {
                kind: LayoutConventionKind::StructuralTabs,
                matching_lines: self.tab_lines,
                total_lines,
                locations: reasons[Reason::Tab.index()],
                departures,
            });
            mask |= Reason::Tab.bit();
        }

        // 3. Repeated spaces: >= 5 lines and strictly > 50% of all lines. No departures list.
        if rs_lines >= LAYOUT_CONVENTION_MIN_LINES && rs_lines.saturating_mul(2) > total_lines {
            out.try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            out.push(LayoutConvention {
                kind: LayoutConventionKind::RepeatedSpaces,
                matching_lines: rs_lines,
                total_lines,
                locations: reasons[Reason::RepeatedSpaces.index()],
                departures: LayoutDepartures::new(Vec::new(), 0),
            });
            mask |= Reason::RepeatedSpaces.bit();
        }

        Ok((out, mask))
    }
}

/// All review classification and grouping state, separated from `FusedDispatcher` and
/// `StorageAccount` so rule events can be processed directly inside the dispatcher callback with
/// zero intermediate event buffer.
struct ReviewState {
    edition: Edition,
    medium: Medium,
    shown: usize,
    source_encoding: SourceEncoding,
    orig_unit_scale: u64,
    is_utf8: bool,

    // Running coordinates and counts.
    dec_offset: usize,
    orig_offset: u64,
    scalars: u64,
    utf16_units: u64,
    graphemes: u64,
    line: u64,
    column: u64,
    cum_tag_payloads: u64,
    cum_vs_bytes: u64,
    last_char: Option<char>,
    last_tail: [Option<char>; 3],
    prev_non_mark: Option<char>,
    cjk_scripts: bounded_unicode::ScriptSet,
    /// The edition's raw `Arab` script value, which a letter's `Script_Extensions` may name.
    arabic_raw: Option<usize>,
    file_start_info: StartInfo,

    // Rule counts.
    rule_counts: [u64; RULES.len()],
    has_any_narrow: bool,
    leading_bom_is_shebang: bool,

    // Context trackers.
    pending_bom: Option<PendingLeadingBom>,
    pending_styled: Option<PendingStyled>,
    super_sub_run: Option<SuperSubRun>,
    super_sub_head: Vec<StreamFinding>,
    super_sub_head_cap: usize,
    dir_mark_run: Option<DirMarkRun>,
    dir_mark_head: Vec<DirMarkEntry>,
    dir_mark_head_cap: usize,
    last_dir_run: Option<(usize, usize, Reason)>,
    pending_boring_word: Option<PendingBoringWord>,

    // ZWNJ boundary tracker.
    /// The latest scalar other than U+200C, whose being a virama a U+200C after it reads.
    prev_non_zwnj: Option<char>,
    zwnj_runs: VecDeque<ZwnjBoundaryRun>,
    zwnj_runs_cap: usize,
    pending_zwnj_debris: VecDeque<StreamFinding>,
    pending_zwnj_debris_cap: usize,

    // Recent scalar snapshots + compact delayed window.
    recent: [ScalarSnap; RECENT_SNAPS],
    recent_head: usize,
    recent_len: usize,
    delayed: DelayedWindow,

    // Wide rule start metadata.
    outer_ws_start: Option<StartInfo>,
    line_end_ws_start: Option<StartInfo>,
    repeated_spaces_start: Option<StartInfo>,
    repeated_spaces_all_ascii_indent: bool,
    pending_lead_indent: Option<PendingLeadIndent>,
    lead_tab_runs: Vec<LeadTabRun>,
    lead_tab_runs_cap: usize,
    detached_marks_start: Option<StartInfo>,
    excessive_marks_start: Option<StartInfo>,
    non_nfc_start: Option<StartInfo>,
    tag_payload_start: Option<(StartInfo, TagPrefix)>,
    emoji_cluster_start: Option<StartInfo>,
    inv_tag_cache: Option<(StartInfo, TagPrefix, usize)>,
    word_bufs: [[u8; WORD_PROBE_BYTES]; 4],
    word_a_info: Option<WordInfo>,
    word_b_info: Option<WordInfo>,
    word_b_prev_info: Option<WordInfo>,

    // Outer-whitespace line-ending detection (for final_line_ending suppression).
    outer_ws_only_lf: bool,
    outer_ws_only_crlf: bool,
    outer_ws_len: usize,
    pending_blank: Option<(u8, usize, usize)>,

    // Open-wide attachment tracking for in-flight narrow flushes.
    open_wide_tracks: [Option<OpenWideTrack>; 8],
    word_b_prev_track: Option<OpenWideTrack>,
    open_wide_any: bool,
    wide_starts_full: bool,
    recent_narrow_locs: [(usize, usize, ReviewClass, Reason); 16],
    recent_narrow_head: usize,
    recent_narrow_len: usize,
    /// The largest start and the largest end of any narrow location ever recorded there, so a
    /// track that opens after them skips the scan.
    recent_narrow_max: (usize, usize),
    last_narrow_push_end: usize,
    event_run_tail: Option<EventRunTail>,
    pending_wide_patches: VecDeque<(StreamFinding, bool)>,
    pending_wide_patches_cap: usize,
    pending_eof_wide: VecDeque<(RuleId, StreamFinding)>,
    pending_eof_wide_cap: usize,
    /// When non-zero, at least one queued short wide finding still needs lookahead scalars
    /// strictly before this scalar index so bridged groups always keep all 8 display scalars.
    scalar_lookahead_until: u64,

    // Sweep-line queues, split overflow finding extras, and tallies.
    narrow_extras: Vec<FindingExtra>,
    narrow_extras_cap: usize,
    wide_extras: Vec<FindingExtra>,
    wide_extras_cap: usize,
    narrow_queue: VecDeque<StreamFinding>,
    narrow_queue_cap: usize,
    narrow_queue_unsorted: bool,
    narrow_queue_min_start: usize,
    narrow_group: Option<StreamGroup>,
    /// Wide findings in queue order. A run of findings alike but for their place, at a fixed
    /// stride, is one entry (see [`ReviewState::push_wide_queue`]).
    wide_queue: VecDeque<StreamFinding>,
    wide_queue_cap: usize,
    /// The findings `wide_queue` holds, counting each of a run.
    wide_queue_items: usize,
    wide_queue_unsorted: bool,
    wide_group: Option<StreamGroup>,
    pending_outer_ws: Option<PendingOuterWs>,
    pow_tally: OptBox<StreamTally>,
    pow_has_items: bool,
    main_tally: OptBox<StreamTally>,
    layout: LayoutTracker,
}

/// Chunk-invariant single-pass streaming reviewer for `review`.
pub struct ReviewStream {
    options: Options,
    source_encoding: SourceEncoding,
    offset_unit: OffsetUnit,
    input_bytes_fed: u64,
    decoded_bytes: u64,
    utf16_pending_high: Option<(u16, u64)>,
    utf16_unit_offset: u64,
    decoder: Option<StreamDecoder>,
    encoding_failure: Option<EncodingFailure>,
    storage: StorageAccount,
    dispatcher: FusedDispatcher<'static>,
    skim: CompiledSkim,
    at_eof_chunk: bool,
    #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
    skim_enabled: bool,
    state: ReviewState,
}

impl ReviewStream {
    /// Construct a streaming reviewer for `encoding` under `request` and `options`.
    pub fn new(request: ReviewRequest, encoding: StreamEncoding, options: Options) -> Self {
        let source_encoding = encoding.source_encoding();
        let orig_unit_scale = match encoding {
            StreamEncoding::Utf8 => 1,
            StreamEncoding::Utf16Le | StreamEncoding::Utf16Be => 2,
        };
        Self::inner(
            request,
            source_encoding,
            OffsetUnit::Bytes,
            orig_unit_scale,
            Some(StreamDecoder::new(encoding, BomMode::Text)),
            options,
        )
    }

    /// Construct a UTF-8 streaming reviewer under `request` and `options`.
    pub fn utf8(request: ReviewRequest, options: Options) -> Self {
        Self::new(request, StreamEncoding::Utf8, options)
    }

    /// Disable the boring-run skim for differential fuzzing against the unskimmed path.
    #[doc(hidden)]
    #[cfg(feature = "unstable-fuzz-oracle")]
    pub fn without_skim(mut self) -> Self {
        self.skim_enabled = false;
        self
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-latin-text",
        feature = "pack-cyrillic-text",
        feature = "pack-arabic-script",
        feature = "pack-greek-text",
        feature = "pack-east-asian-text"
    ))]
    pub(crate) fn disable_skim_for_test(&mut self) {
        self.skim_enabled = false;
    }

    /// Construct a streaming reviewer tailored to any [`Input`] variant.
    pub(super) fn for_input(request: ReviewRequest, input: Input<'_>, options: Options) -> Self {
        match input {
            Input::Str(_) | Input::Utf8Bytes(_) => Self::inner(
                request,
                SourceEncoding::Utf8,
                OffsetUnit::Bytes,
                1,
                Some(StreamDecoder::new(StreamEncoding::Utf8, BomMode::Text)),
                options,
            ),
            Input::Utf16LeBytes(_) => Self::inner(
                request,
                SourceEncoding::Utf16Le,
                OffsetUnit::Bytes,
                2,
                Some(StreamDecoder::new(StreamEncoding::Utf16Le, BomMode::Text)),
                options,
            ),
            Input::Utf16BeBytes(_) => Self::inner(
                request,
                SourceEncoding::Utf16Be,
                OffsetUnit::Bytes,
                2,
                Some(StreamDecoder::new(StreamEncoding::Utf16Be, BomMode::Text)),
                options,
            ),
            Input::Utf16Units(_) => Self::inner(
                request,
                SourceEncoding::Utf16Native,
                OffsetUnit::Utf16Units,
                1,
                None,
                options,
            ),
        }
    }

    #[inline(never)]
    fn inner(
        request: ReviewRequest,
        source_encoding: SourceEncoding,
        offset_unit: OffsetUnit,
        orig_unit_scale: u64,
        decoder: Option<StreamDecoder>,
        options: Options,
    ) -> Self {
        let edition = request.edition;
        let is_utf8 = source_encoding == SourceEncoding::Utf8;
        Self {
            options,
            source_encoding,
            offset_unit,
            input_bytes_fed: 0,
            decoded_bytes: 0,
            utf16_pending_high: None,
            utf16_unit_offset: 0,
            decoder,
            encoding_failure: None,
            storage: StorageAccount::new(options.storage_bytes()),
            dispatcher: FusedDispatcher::with_repertoire(
                edition,
                Start::Input,
                REVIEW_RULE_MASK,
                None,
            ),
            skim: CompiledSkim::for_review(edition),
            at_eof_chunk: false,
            #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
            skim_enabled: true,
            state: ReviewState {
                edition,
                medium: request.medium,
                shown: request.shown,
                source_encoding,
                orig_unit_scale,
                is_utf8,
                dec_offset: 0,
                orig_offset: 0,
                scalars: 0,
                utf16_units: 0,
                graphemes: 0,
                line: 1,
                column: 1,
                cum_tag_payloads: 0,
                cum_vs_bytes: 0,
                last_char: None,
                last_tail: [None; 3],
                prev_non_mark: None,
                cjk_scripts: edition.tables().scripts.cjk,
                arabic_raw: edition
                    .unicode()
                    .raw_script_from_code("Arab")
                    .map(bounded_unicode::RawScript::index),
                file_start_info: StartInfo::EMPTY,
                rule_counts: [0; RULES.len()],
                has_any_narrow: false,
                leading_bom_is_shebang: false,
                pending_bom: None,
                pending_styled: None,
                super_sub_run: None,
                super_sub_head: Vec::new(),
                super_sub_head_cap: 0,
                dir_mark_run: None,
                dir_mark_head: Vec::new(),
                dir_mark_head_cap: 0,
                last_dir_run: None,
                pending_boring_word: None,
                prev_non_zwnj: None,
                zwnj_runs: VecDeque::new(),
                zwnj_runs_cap: 0,
                pending_zwnj_debris: VecDeque::new(),
                pending_zwnj_debris_cap: 0,
                recent: [ScalarSnap::EMPTY; RECENT_SNAPS],
                recent_head: 0,
                recent_len: 0,
                delayed: DelayedWindow::new(),
                outer_ws_start: None,
                line_end_ws_start: None,
                repeated_spaces_start: None,
                repeated_spaces_all_ascii_indent: false,
                pending_lead_indent: None,
                lead_tab_runs: Vec::new(),
                lead_tab_runs_cap: 0,
                detached_marks_start: None,
                excessive_marks_start: None,
                non_nfc_start: None,
                tag_payload_start: None,
                emoji_cluster_start: None,
                inv_tag_cache: None,
                word_bufs: [[0u8; WORD_PROBE_BYTES]; 4],
                word_a_info: None,
                word_b_info: None,
                word_b_prev_info: None,
                outer_ws_only_lf: false,
                outer_ws_only_crlf: false,
                outer_ws_len: 0,
                pending_blank: None,
                open_wide_tracks: [None; 8],
                word_b_prev_track: None,
                open_wide_any: false,
                wide_starts_full: false,
                recent_narrow_locs: [(0, 0, ReviewClass::Layout, Reason::Tab); 16],
                recent_narrow_head: 0,
                recent_narrow_len: 0,
                recent_narrow_max: (0, 0),
                last_narrow_push_end: 0,
                event_run_tail: None,
                pending_wide_patches: VecDeque::new(),
                pending_wide_patches_cap: 0,
                pending_eof_wide: VecDeque::new(),
                pending_eof_wide_cap: 0,
                scalar_lookahead_until: 0,
                narrow_extras: Vec::new(),
                narrow_extras_cap: 0,
                wide_extras: Vec::new(),
                wide_extras_cap: 0,
                narrow_queue: VecDeque::new(),
                narrow_queue_cap: 0,
                narrow_queue_unsorted: false,
                narrow_queue_min_start: usize::MAX,
                narrow_group: None,
                wide_queue: VecDeque::new(),
                wide_queue_cap: 0,
                wide_queue_items: 0,
                wide_queue_unsorted: false,
                wide_group: None,
                pending_outer_ws: None,
                pow_tally: OptBox::none(),
                pow_has_items: false,
                main_tally: OptBox::none(),
                layout: LayoutTracker::new(),
            },
        }
    }

    /// Feed the complete input as bytes (enables EOF-safe skim exit without trailing backup).
    pub(super) fn feed_eof(&mut self, bytes: &[u8]) -> Result<(), OperationError> {
        self.at_eof_chunk = true;
        let res = self.feed(bytes);
        self.at_eof_chunk = false;
        res
    }

    /// Feed the complete input as `&str` (enables EOF-safe skim exit without trailing backup).
    pub(super) fn feed_str_eof(&mut self, text: &str) -> Result<(), OperationError> {
        self.at_eof_chunk = true;
        let res = self.feed_str(text);
        self.at_eof_chunk = false;
        res
    }

    /// Feed raw input bytes in the configured encoding.
    ///
    /// # Errors
    ///
    /// Returns [`OperationError`] when input, output, or storage caps are exceeded or an
    /// allocation fails. Strict encoding failures are latched and returned by [`Self::finish`] as
    /// [`ReviewOutcome::InvalidEncoding`].
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), OperationError> {
        if self.encoding_failure.is_some() {
            return Ok(());
        }
        let next_input = self
            .input_bytes_fed
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if next_input > self.options.input_bytes() {
            return Err(OperationError::InputTooLarge {
                limit: self.options.input_bytes(),
                size: None,
            });
        }
        self.input_bytes_fed = next_input;
        let Self {
            decoder,
            encoding_failure,
            decoded_bytes,
            options,
            storage,
            dispatcher,
            skim,
            at_eof_chunk,
            state,
            ..
        } = self;
        let Some(decoder) = decoder.as_mut() else {
            return Err(OperationError::Internal);
        };
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
        let skim_ok = state.is_utf8 && self.skim_enabled;
        #[cfg(not(any(test, feature = "unstable-fuzz-oracle")))]
        let skim_ok = state.is_utf8;
        if skim_ok && let Some(mut rem) = decoder.resolve_bom_slice_utf8(bytes) {
            let total = rem.len();
            let mut skim_from = 0usize;
            let mut acct_err: Option<OperationError> = None;
            // The validated rest of the last cold probe, a prefix of `rem`: the cold path hands
            // back after a scalar wherever a skim could resume, and validating a new probe each
            // time read the same bytes up to 64 times.
            let mut validated: &str = "";
            while !rem.is_empty() {
                let pos = total - rem.len();
                if let Some(bulk) = Self::try_bulk_saturated_parts_bytes(
                    rem,
                    state,
                    dispatcher,
                    #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                    self.skim_enabled,
                ) {
                    decoder.advance_valid_utf8(bulk);
                    rem = rem.get(bulk..).unwrap_or(&[]);
                    skim_from = pos + bulk;
                    validated = "";
                    continue;
                }
                if pos >= skim_from
                    && let Some(prior_word) = Self::skim_entry_word_parts(
                        state,
                        dispatcher,
                        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                        self.skim_enabled,
                    )
                {
                    let mut acct = Accounting::new(Some(storage));
                    let (consumed, scanned) = state.skim_boring_run_bytes(
                        rem,
                        skim,
                        dispatcher,
                        prior_word,
                        *at_eof_chunk,
                        &mut acct,
                    );
                    skim_from = pos
                        + if consumed == 0 {
                            scanned.max(1)
                        } else {
                            scanned
                        };
                    if consumed > 0 {
                        decoder.advance_valid_utf8(consumed);
                        rem = rem.get(consumed..).unwrap_or(&[]);
                        validated = "";
                        continue;
                    }
                }
                // Cold fallback: validate one small slice (<= 64 bytes) or pass directly to
                // `StreamDecoder` so incomplete cross-chunk sequences and encoding errors match
                // `StreamDecoder` byte-for-byte.
                let rem_len_before = rem.len();
                let probe_len = rem_len_before.min(64);
                let probe = rem.get(..probe_len).unwrap_or(&[]);
                let checked = if validated.is_empty() {
                    crate::scan_meter::examined!(probe_len);
                    std::str::from_utf8(probe)
                } else {
                    Ok(validated)
                };
                validated = "";
                match checked {
                    Ok(chunk) => {
                        let (adv, bulk_hit) = match Self::process_str_cold_until_reenter(
                            chunk,
                            rem,
                            pos,
                            skim_from,
                            state,
                            dispatcher,
                            storage,
                            #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                            self.skim_enabled,
                        ) {
                            Ok(v) => v,
                            Err(ex) => {
                                if let Some(failure) = decoder.check_utf8_error(rem) {
                                    *encoding_failure = failure.to_encoding_failure();
                                    if encoding_failure.is_none() {
                                        acct_err = Some(OperationError::Internal);
                                    }
                                } else {
                                    acct_err = Some(options.error(ex));
                                }
                                break;
                            }
                        };
                        decoder.advance_valid_utf8(adv);
                        rem = rem.get(adv..).unwrap_or(&[]);
                        if bulk_hit {
                            skim_from = pos + adv;
                        } else {
                            validated = chunk.get(adv..).unwrap_or("");
                        }
                    }
                    Err(err) => {
                        let valid = err.valid_up_to();
                        let mut early_reenter = false;
                        crate::scan_meter::examined!(valid);
                        if err.error_len().is_none()
                            && valid > 0
                            && let Some(ok_bytes) = rem.get(..valid)
                            && let Ok(chunk) = std::str::from_utf8(ok_bytes)
                        {
                            let (adv, bulk_hit) = match Self::process_str_cold_until_reenter(
                                chunk,
                                rem,
                                pos,
                                skim_from,
                                state,
                                dispatcher,
                                storage,
                                #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                                self.skim_enabled,
                            ) {
                                Ok(v) => v,
                                Err(ex) => {
                                    if let Some(failure) = decoder.check_utf8_error(rem) {
                                        *encoding_failure = failure.to_encoding_failure();
                                        if encoding_failure.is_none() {
                                            acct_err = Some(OperationError::Internal);
                                        }
                                    } else {
                                        acct_err = Some(options.error(ex));
                                    }
                                    break;
                                }
                            };
                            decoder.advance_valid_utf8(adv);
                            rem = rem.get(adv..).unwrap_or(&[]);
                            if bulk_hit {
                                skim_from = pos + adv;
                            }
                            early_reenter = adv != valid;
                        }
                        if early_reenter
                            || (err.error_len().is_none()
                                && probe_len < rem_len_before
                                && valid > 0)
                        {
                            continue;
                        }
                        // Delegate invalid or incomplete trailing bytes directly to `StreamDecoder`.
                        let mut feed_err: Option<OperationError> = None;
                        let dec_res = decoder.feed(rem, |chunk| {
                            if feed_err.is_none()
                                && !chunk.is_empty()
                                && let Err(ex) = Self::process_str_parts(
                                    chunk,
                                    state,
                                    dispatcher,
                                    skim,
                                    storage,
                                    false,
                                    #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                                    self.skim_enabled,
                                )
                            {
                                feed_err = Some(options.error(ex));
                            }
                        });
                        if let Some(e) = feed_err {
                            acct_err = Some(e);
                        } else if let Err(failure) = dec_res {
                            *encoding_failure = failure.to_encoding_failure();
                            if encoding_failure.is_none() {
                                acct_err = Some(OperationError::Internal);
                            }
                        }
                        break;
                    }
                }
            }
            return match acct_err {
                Some(e) => Err(e),
                None => Ok(()),
            };
        }
        let mut feed_err: Option<OperationError> = None;
        let dec_res = decoder.feed(bytes, |chunk| {
            if feed_err.is_none() && !chunk.is_empty() {
                if !state.is_utf8 {
                    let next_dec = decoded_bytes
                        .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
                    if next_dec > options.output_bytes() {
                        feed_err = Some(OperationError::Capacity {
                            resource: Resource::Output,
                            limit: options.output_bytes(),
                        });
                        return;
                    }
                    *decoded_bytes = next_dec;
                }
                if let Err(ex) = Self::process_str_parts(
                    chunk,
                    state,
                    dispatcher,
                    skim,
                    storage,
                    false,
                    #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                    self.skim_enabled,
                ) {
                    feed_err = Some(options.error(ex));
                }
            }
        });
        if let Some(err) = feed_err {
            return Err(err);
        }
        if let Err(failure) = dec_res {
            *encoding_failure = failure.to_encoding_failure();
            if encoding_failure.is_none() {
                return Err(OperationError::Internal);
            }
        }
        Ok(())
    }

    /// Feed already-validated UTF-8 text directly, bypassing byte decoding.
    ///
    /// # Errors
    ///
    /// Returns [`OperationError`] when input or storage caps are exceeded or an allocation fails.
    pub fn feed_str(&mut self, text: &str) -> Result<(), OperationError> {
        if self.encoding_failure.is_some() {
            return Ok(());
        }
        let next_input = self
            .input_bytes_fed
            .saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
        if next_input > self.options.input_bytes() {
            return Err(OperationError::InputTooLarge {
                limit: self.options.input_bytes(),
                size: None,
            });
        }
        self.input_bytes_fed = next_input;
        self.feed_decoded_chunk(text)
    }

    /// Feed native-endian UTF-16 code units.
    pub(super) fn feed_utf16_units(&mut self, units: &[u16]) -> Result<(), OperationError> {
        if self.encoding_failure.is_some() {
            return Ok(());
        }
        let added_bytes = u64::try_from(units.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(2);
        let next_input = self.input_bytes_fed.saturating_add(added_bytes);
        if next_input > self.options.input_bytes() {
            return Err(OperationError::InputTooLarge {
                limit: self.options.input_bytes(),
                size: None,
            });
        }
        self.input_bytes_fed = next_input;

        let mut batch = [0u8; 512];
        let mut batch_len = 0usize;
        for &unit in units {
            crate::scan_meter::examined!(2);
            let unit_off = self.utf16_unit_offset;
            self.utf16_unit_offset = self.utf16_unit_offset.saturating_add(1);
            let ch = if let Some((hi, hi_off)) = self.utf16_pending_high.take() {
                if !(0xDC00..=0xDFFF).contains(&unit) {
                    self.encoding_failure = Span::new(ORIGINAL_SOURCE, hi_off, hi_off + 1)
                        .map(|s| EncodingFailure::new(s, EncodingErrorKind::UnpairedHighSurrogate));
                    return Ok(());
                }
                let hi_bits = u32::from(hi - 0xD800);
                let lo_bits = u32::from(unit - 0xDC00);
                let Some(c) = char::from_u32(0x10000 + ((hi_bits << 10) | lo_bits)) else {
                    self.encoding_failure = Span::new(ORIGINAL_SOURCE, hi_off, hi_off + 1)
                        .map(|s| EncodingFailure::new(s, EncodingErrorKind::UnpairedHighSurrogate));
                    return Ok(());
                };
                c
            } else if (0xD800..=0xDBFF).contains(&unit) {
                self.utf16_pending_high = Some((unit, unit_off));
                continue;
            } else if (0xDC00..=0xDFFF).contains(&unit) {
                self.encoding_failure = Span::new(ORIGINAL_SOURCE, unit_off, unit_off + 1)
                    .map(|s| EncodingFailure::new(s, EncodingErrorKind::UnpairedLowSurrogate));
                return Ok(());
            } else {
                let Some(c) = char::from_u32(u32::from(unit)) else {
                    self.encoding_failure = Span::new(ORIGINAL_SOURCE, unit_off, unit_off + 1)
                        .map(|s| EncodingFailure::new(s, EncodingErrorKind::UnpairedHighSurrogate));
                    return Ok(());
                };
                c
            };

            if batch_len + 4 > batch.len() {
                if let Some(s) = batch
                    .get(..batch_len)
                    .and_then(|sl| std::str::from_utf8(sl).ok())
                {
                    self.feed_decoded_chunk(s)?;
                }
                batch_len = 0;
            }
            if let Some(dst) = batch.get_mut(batch_len..) {
                batch_len += ch.encode_utf8(dst).len();
            }
        }
        if batch_len > 0
            && let Some(s) = batch
                .get(..batch_len)
                .and_then(|sl| std::str::from_utf8(sl).ok())
        {
            self.feed_decoded_chunk(s)?;
        }
        Ok(())
    }

    /// Finish decoding, flush all pending rules and sweep-line queues, and produce the final
    /// [`ReviewOutcome`].
    ///
    /// # Errors
    ///
    /// Returns [`OperationError`] if storage limits are exceeded or an allocation fails.
    pub fn finish(mut self) -> Result<ReviewOutcome, OperationError> {
        let ingress = IngressInfo::from_parts(self.source_encoding, self.offset_unit, None);
        if let Some(failure) = self.encoding_failure {
            return Ok(ReviewOutcome::InvalidEncoding(failure, ingress));
        }
        if let Some(decoder) = self.decoder.take() {
            let mut feed_err: Option<OperationError> = None;
            let dec_res = decoder.finish(|chunk| {
                if feed_err.is_none()
                    && let Err(err) = self.feed_decoded_chunk(chunk)
                {
                    feed_err = Some(err);
                }
            });
            if let Some(err) = feed_err {
                return Err(err);
            }
            if let Err(failure) = dec_res {
                let failure = failure
                    .to_encoding_failure()
                    .ok_or(OperationError::Internal)?;
                return Ok(ReviewOutcome::InvalidEncoding(failure, ingress));
            }
        } else if let Some((_, hi_off)) = self.utf16_pending_high.take() {
            let failure = Span::new(ORIGINAL_SOURCE, hi_off, hi_off + 1)
                .map(|s| EncodingFailure::new(s, EncodingErrorKind::UnpairedHighSurrogate))
                .ok_or(OperationError::Internal)?;
            return Ok(ReviewOutcome::InvalidEncoding(failure, ingress));
        }

        // Release any pending skimmed single-script word (can never fail alone).
        self.state.pending_boring_word = None;

        self.finish_inner(ingress)
            .map(ReviewOutcome::Complete)
            .map_err(|ex| self.options.error(ex))
    }

    fn feed_decoded_chunk(&mut self, chunk: &str) -> Result<(), OperationError> {
        if chunk.is_empty() {
            return Ok(());
        }
        if !self.state.is_utf8 {
            let next_dec = self
                .decoded_bytes
                .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
            if next_dec > self.options.output_bytes() {
                return Err(OperationError::Capacity {
                    resource: Resource::Output,
                    limit: self.options.output_bytes(),
                });
            }
            self.decoded_bytes = next_dec;
        }
        self.process_str(chunk).map_err(|ex| self.options.error(ex))
    }

    #[inline]
    fn skim_entry_word_parts(
        state: &ReviewState,
        dispatcher: &FusedDispatcher<'static>,
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))] skim_enabled: bool,
    ) -> Option<Option<BoringWord>> {
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
        if !skim_enabled {
            return None;
        }
        if dispatcher.is_idle_for_review_skim() && state.can_enter_skim() {
            return Some(None);
        }
        if let Some(Some(pw)) = dispatcher.boring_skim_word_state()
            && state.can_enter_skim_mid_word()
        {
            return Some(Some(pw));
        }
        None
    }

    fn process_str(&mut self, text: &str) -> Result<(), Exhaustion> {
        Self::process_str_parts(
            text,
            &mut self.state,
            &mut self.dispatcher,
            &self.skim,
            &mut self.storage,
            self.at_eof_chunk,
            #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
            self.skim_enabled,
        )
    }

    fn process_str_parts(
        text: &str,
        state: &mut ReviewState,
        dispatcher: &mut FusedDispatcher<'static>,
        skim: &CompiledSkim,
        storage: &mut StorageAccount,
        at_eof: bool,
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))] skim_enabled: bool,
    ) -> Result<(), Exhaustion> {
        let mut rest = text;
        // The skim waits until the scalars a skim gave back are fed (`BoringRunResult::scanned`).
        let mut skim_from = 0usize;
        while !rest.is_empty() {
            let pos = text.len() - rest.len();
            if let Some(bulk) = Self::try_bulk_saturated_parts(
                rest,
                state,
                dispatcher,
                #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                skim_enabled,
            ) {
                rest = rest.get(bulk..).unwrap_or("");
                skim_from = pos + bulk;
                if rest.is_empty() {
                    return Ok(());
                }
                continue;
            }
            if pos >= skim_from
                && let Some(prior_word) = Self::skim_entry_word_parts(
                    state,
                    dispatcher,
                    #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                    skim_enabled,
                )
            {
                let mut acct = Accounting::new(Some(storage));
                let (consumed, scanned) =
                    state.skim_boring_run(rest, skim, dispatcher, prior_word, at_eof, &mut acct);
                skim_from = pos
                    + if consumed == 0 {
                        scanned.max(1)
                    } else {
                        scanned
                    };
                if consumed > 0 {
                    rest = rest.get(consumed..).unwrap_or("");
                    if rest.is_empty() {
                        return Ok(());
                    }
                    if let Some(bulk) = Self::try_bulk_saturated_parts(
                        rest,
                        state,
                        dispatcher,
                        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                        skim_enabled,
                    ) {
                        let new_pos = text.len() - rest.len() + bulk;
                        rest = rest.get(bulk..).unwrap_or("");
                        skim_from = skim_from.max(new_pos);
                        if rest.is_empty() {
                            return Ok(());
                        }
                        continue;
                    }
                }
            }
            if state.pending_boring_word.is_some() {
                state.flush_pending_boring_word_for_tier2(dispatcher);
            }

            let mut chars = rest.chars();
            let mut reenter: Option<&str> = None;
            // Only a step changes the dispatcher here, so each step's closing starts open the next.
            let mut open = dispatcher.open_wide_starts();
            while let Some(scalar) = chars.next() {
                crate::scan_meter::examined!(scalar.len_utf8());
                Self::step_scalar_tier2_parts(scalar, &mut open, state, dispatcher, storage)?;
                let rem = chars.as_str();
                if scalar == '\n'
                    && dispatcher.is_only_outer_ws_and_blank()
                    && matches!(rem.as_bytes().first(), Some(b' ' | b'\t'))
                {
                    let bulk = state.try_bulk_blank_ws_lines(rem.as_bytes(), dispatcher);
                    if bulk > 0 {
                        #[cfg(test)]
                        REVIEW_SATURATED_BULK_HITS
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        reenter = rem.get(bulk..);
                        break;
                    }
                }
                if dispatcher.can_maybe_reenter_review_skim()
                    && rem.len() >= SKIM_REENTER_MIN
                    && text.len() - rem.len() >= skim_from
                {
                    if !state.wide_queue.is_empty() || state.wide_group.is_some() {
                        let mut acct = Accounting::new(Some(storage));
                        state.flush_safe_wide(false, true, &mut acct)?;
                        #[cfg(test)]
                        if state.wide_queue.is_empty() && state.wide_group.is_none() {
                            REVIEW_WIDE_FLUSH_REENTER_HITS
                                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    if Self::skim_entry_word_parts(
                        state,
                        dispatcher,
                        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                        skim_enabled,
                    )
                    .is_some()
                    {
                        reenter = Some(rem);
                        break;
                    }
                }
            }
            match reenter {
                Some(rem) => rest = rem,
                None => return Ok(()),
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn process_str_cold_until_reenter(
        chunk: &str,
        rem: &[u8],
        pos: usize,
        skim_from: usize,
        state: &mut ReviewState,
        dispatcher: &mut FusedDispatcher<'static>,
        storage: &mut StorageAccount,
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))] skim_enabled: bool,
    ) -> Result<(usize, bool), Exhaustion> {
        if state.pending_boring_word.is_some() {
            state.flush_pending_boring_word_for_tier2(dispatcher);
        }
        let mut chars = chunk.chars();
        let mut open = dispatcher.open_wide_starts();
        while let Some(scalar) = chars.next() {
            crate::scan_meter::examined!(scalar.len_utf8());
            Self::step_scalar_tier2_parts(scalar, &mut open, state, dispatcher, storage)?;
            let stepped = chunk.len() - chars.as_str().len();
            let tail_len = rem.len().saturating_sub(stepped);
            if tail_len >= SKIM_REENTER_MIN {
                if pos + stepped >= skim_from
                    && dispatcher.can_maybe_reenter_review_skim()
                    && (!state.wide_queue.is_empty() || state.wide_group.is_some())
                {
                    let mut acct = Accounting::new(Some(storage));
                    state.flush_safe_wide(false, true, &mut acct)?;
                    #[cfg(test)]
                    if state.wide_queue.is_empty() && state.wide_group.is_none() {
                        REVIEW_WIDE_FLUSH_REENTER_HITS
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                if let Some(full_tail) = rem.get(stepped..)
                    && let Some(bulk) = Self::try_bulk_saturated_parts_bytes(
                        full_tail,
                        state,
                        dispatcher,
                        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                        skim_enabled,
                    )
                {
                    return Ok((stepped + bulk, true));
                }
                if pos + stepped >= skim_from
                    && dispatcher.can_maybe_reenter_review_skim()
                    && Self::skim_entry_word_parts(
                        state,
                        dispatcher,
                        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
                        skim_enabled,
                    )
                    .is_some()
                {
                    return Ok((stepped, false));
                }
            }
        }
        Ok((chunk.len(), false))
    }

    #[inline]
    fn try_bulk_saturated_parts(
        rest: &str,
        state: &mut ReviewState,
        dispatcher: &mut FusedDispatcher<'static>,
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))] skim_enabled: bool,
    ) -> Option<usize> {
        Self::try_bulk_saturated_parts_bytes(
            rest.as_bytes(),
            state,
            dispatcher,
            #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
            skim_enabled,
        )
    }

    #[inline]
    fn try_bulk_saturated_parts_bytes(
        rest: &[u8],
        state: &mut ReviewState,
        dispatcher: &mut FusedDispatcher<'static>,
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))] skim_enabled: bool,
    ) -> Option<usize> {
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
        if !skim_enabled {
            return None;
        }
        if state.dec_offset == 0 || state.pending_boring_word.is_some() {
            return None;
        }
        if state.last_char == Some('\n')
            && dispatcher.is_only_outer_ws_and_blank()
            && matches!(rest.first(), Some(b' ' | b'\t'))
        {
            let bulk = state.try_bulk_blank_ws_lines(rest, dispatcher);
            if bulk > 0 {
                #[cfg(test)]
                REVIEW_SATURATED_BULK_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Some(bulk);
            }
        }
        if state.pending_outer_ws.is_some() {
            return None;
        }
        if state.shown > 0
            && state
                .main_tally
                .as_ref()
                .is_none_or(|t| t.best_heap.len() < t.shown)
        {
            return None;
        }
        let open_word = if state.can_enter_skim()
            && state.word_a_info.is_none()
            && dispatcher.active_state_mask_is_zero()
        {
            None
        } else if state.can_enter_skim_mid_word()
            && let Some(Some(bw)) = dispatcher.boring_skim_word_state()
            && !bw.failed
        {
            Some(bw)
        } else {
            return None;
        };
        let bulk = state.try_bulk_saturated_run(rest, dispatcher, open_word);
        if bulk > 0 {
            #[cfg(test)]
            REVIEW_SATURATED_BULK_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(bulk)
        } else {
            None
        }
    }

    /// Review one scalar. `open` holds the dispatcher's open wide starts before the scalar and
    /// is updated in place to the starts after it.
    fn step_scalar_tier2_parts(
        scalar: char,
        open: &mut OpenWideStarts,
        state: &mut ReviewState,
        dispatcher: &mut FusedDispatcher<'static>,
        storage: &mut StorageAccount,
    ) -> Result<(), Exhaustion> {
        let is_ascii = scalar.is_ascii();
        let at = state.dec_offset;
        let len_utf8 = if is_ascii { 1 } else { scalar.len_utf8() };
        let end = at + len_utf8;
        let len_utf16 = if is_ascii {
            1u64
        } else {
            scalar.len_utf16() as u64
        };
        let len_orig = if state.is_utf8 {
            len_utf8 as u64
        } else {
            len_utf16.saturating_mul(state.orig_unit_scale)
        };
        let orig_start = state.orig_offset;
        let orig_end = orig_start.saturating_add(len_orig);
        let scalar_idx = state.scalars;
        let line = state.line;
        let column = state.column;
        let tag_idx_before = state.cum_tag_payloads;
        let vs_idx_before = state.cum_vs_bytes;

        let snap = ScalarSnap {
            scalar,
            dec_start: at,
            dec_end: end,
            orig_start,
            orig_end,
            scalar_idx,
            line,
            column,
            tag_idx: tag_idx_before,
            vs_idx: vs_idx_before,
        };
        if usize::from(state.file_start_info.first_scalars_len) < SCALARS_CAP {
            state.file_start_info.push_scalar(scalar);
        }
        state.push_recent(snap);
        if state.scalar_lookahead_until > snap.scalar_idx {
            state.feed_lookahead_scalar_cold(snap, storage)?;
        }

        // Update cumulative tag payload and VS byte counts, plus inv_tag_cache, before dispatch.
        // Only TagPayload scalars (U+E0020..=U+E007E) belong in inv_tag_cache; U+E0001 and
        // U+E007F are separate scalars and must not extend a TagPayload span.
        let (tag_ascii, vs_b) = if is_ascii || scalar < '\u{FE00}' {
            (None, None)
        } else {
            let ta = tag_payload_ascii(scalar);
            if let Some(a) = ta {
                state.cum_tag_payloads = state.cum_tag_payloads.saturating_add(1);
                match &mut state.inv_tag_cache {
                    Some((info, tp, last_end)) if *last_end == snap.dec_start => {
                        info.push_scalar(scalar);
                        tp.push(a);
                        *last_end = snap.dec_end;
                    }
                    slot => {
                        let mut tp = TagPrefix::new(snap.tag_idx);
                        tp.push(a);
                        *slot = Some((StartInfo::from_snap(snap), tp, snap.dec_end));
                    }
                }
            }
            let vb = vs_byte(scalar);
            if vb.is_some() {
                state.cum_vs_bytes = state.cum_vs_bytes.saturating_add(1);
            }
            (ta, vb)
        };

        // Save pre-step state.
        let prev_outer_ws_open = open.outer_ws.is_some();
        let prev_non_mark = state.prev_non_mark;

        // Update outer_ws line-ending tracker.
        if !prev_outer_ws_open && matches!(scalar, '\n' | '\r') {
            state.outer_ws_only_lf = scalar == '\n';
            state.outer_ws_only_crlf = scalar == '\r';
            state.outer_ws_len = 1;
        } else if prev_outer_ws_open {
            if state.outer_ws_len == 1 && state.outer_ws_only_crlf && scalar == '\n' {
                state.outer_ws_only_crlf = true;
                state.outer_ws_len = 2;
            } else {
                state.outer_ws_only_lf = false;
                state.outer_ws_only_crlf = false;
                state.outer_ws_len = state.outer_ws_len.saturating_add(1);
            }
        }

        let mut acct = Accounting::new(Some(storage));

        // Update PendingLeadingBom before dispatch so leading 0..3 events merge into it or read
        // the resolved `leading_bom_is_shebang`.
        if !is_ascii && at == 0 && scalar == '\u{FEFF}' {
            state.pending_bom = Some(PendingLeadingBom {
                orig_end,
                rules: 0,
                seen: ['\0'; 2],
                seen_len: 0,
            });
        } else if let Some(mut bom) = state.pending_bom {
            let idx = usize::from(bom.seen_len);
            if idx < 2 {
                bom.seen[idx] = scalar;
                bom.seen_len += 1;
            }
            if bom.seen_len >= 2 || (bom.seen_len == 1 && bom.seen[0] != '#') {
                state.pending_bom = None;
                let is_shebang = bom.seen_len == 2 && bom.seen[0] == '#' && bom.seen[1] == '!';
                state.leading_bom_is_shebang = is_shebang;
                let reason = state.leading_bom_reason(is_shebang);
                let f = StreamFinding::from_single(
                    0,
                    3,
                    0,
                    bom.orig_end,
                    1,
                    1,
                    SCAN,
                    reason,
                    0,
                    '\u{FEFF}',
                )?;
                state.push_narrow_finding_with_rules(f, bom.rules, &mut acct)?;
            } else {
                state.pending_bom = Some(bom);
            }
        }

        // Resolve PendingStyled against the first non-mark scalar after it BEFORE dispatch so a
        // second consecutive styled scalar cannot overwrite an unresolved prior one.
        if let Some(ps) = state.pending_styled.take() {
            let cur_facts = ScalarFacts::of(state.edition, scalar);
            if !cur_facts.is_mark() {
                let bad_after = if ps.non_cjk_or_digit {
                    state.is_non_cjk_letter_or_decimal_digit(scalar, cur_facts)
                } else {
                    cur_facts.major_category() == MajorCategory::Letter
                };
                let mut f = ps.finding;
                f.reason = if bad_after {
                    Reason::StyledLetter
                } else {
                    Reason::Typography
                };
                state.push_narrow_finding(f, &mut acct)?;
            } else {
                state.pending_styled = Some(ps);
            }
        }

        // Flush any open SuperSubRun on the first non-mark scalar that is not itself a
        // `<super>`/`<sub>` letter.
        if state.super_sub_run.is_some() {
            let cur_facts = ScalarFacts::of(state.edition, scalar);
            if !cur_facts.is_mark() && !state.is_super_sub_letter(scalar, cur_facts) {
                state.flush_super_sub_run(Some((scalar, cur_facts)), &mut acct)?;
            }
        }

        // Update DirMarkRun before dispatch so DIRECTION_MARKS / PASTE_DEBRIS events
        // emitted during this scalar attach directly to the open or just-closed run.
        if !is_ascii && is_direction_mark(scalar) {
            state.push_dir_mark(scalar, snap, &mut acct)?;
        } else if state.dir_mark_run.is_some() {
            let after_ld = matches!(
                state.edition.unicode().major_category(scalar),
                MajorCategory::Letter | MajorCategory::Number
            );
            state.flush_dir_mark_run(after_ld, &mut acct)?;
        }

        // Buffer line-leading ASCII space/tab prefixes until the first scalar after them decides
        // whether they are layout indentation (discarded) or reported (blank line, trailing
        // whitespace, EOF, or followed by another horizontal whitespace scalar).
        if state.pending_lead_indent.is_some() {
            if matches!(scalar, ' ' | '\t') {
                state.push_lead_indent_scalar(scalar, snap, &mut acct)?;
            } else {
                let cur_facts = ScalarFacts::of(state.edition, scalar);
                let is_layout_indent = !cur_facts.is_horizontal_whitespace(scalar)
                    && !crate::matchers::context::is_line_break(scalar);
                state.resolve_pending_lead_indent(is_layout_indent, &mut acct)?;
            }
        } else if column == 1 && matches!(scalar, ' ' | '\t') {
            state.push_lead_indent_scalar(scalar, snap, &mut acct)?;
        }

        // Advance dispatcher and handle rule events DIRECTLY (zero intermediate event Vec!).
        let facts = dispatcher.step_scalar_with_facts(
            scalar,
            at,
            end,
            &mut acct,
            &mut |matcher, event, a| {
                let (PolicyMatcher::Rule(rule), Event::Complete { span, kind, .. }) =
                    (matcher, event)
                else {
                    return Ok(());
                };
                state.handle_rule_event(
                    rule,
                    span.start,
                    span.end,
                    kind,
                    prev_non_mark,
                    Some(scalar),
                    false,
                    a,
                )
            },
        )?;
        // Update counts.
        state.dec_offset = end;
        state.orig_offset = orig_end;
        state.scalars = scalar_idx.saturating_add(1);
        state.utf16_units = state.utf16_units.saturating_add(len_utf16);
        if facts.is_cluster_start {
            state.graphemes = state.graphemes.saturating_add(1);
        }
        if scalar == '\n' {
            if state.last_char == Some('\r') {
                state.layout.crlf_lines = state.layout.crlf_lines.saturating_add(1);
            } else {
                state.layout.lf_lines = state.layout.lf_lines.saturating_add(1);
                state.layout.lf_ranges.push_line(line);
            }
            state.layout.close_line(line);
            state.line = line.saturating_add(1);
            state.column = 1;
        } else {
            state.column = column.saturating_add(1);
        }
        state.last_char = Some(scalar);
        state.last_tail = [state.last_tail[1], state.last_tail[2], Some(scalar)];

        let fast_unchanged = state.wide_starts_full && dispatcher.open_wide_starts_unchanged(open);
        let post_open = if fast_unchanged {
            if open.delayed_snap_start.is_some()
                || !state.delayed.is_empty()
                || state.delayed.segs_cap > 16
                || state.delayed.text_cap > 4096
            {
                state.delayed.sync_after_scalar(
                    open.delayed_snap_start,
                    &state.recent,
                    state.recent_head,
                    state.recent_len,
                    snap,
                    &mut acct,
                )?;
            }
            if let Some((_, we)) = open.mixed_script_word
                && we == snap.dec_end
                && (facts.major_category() == MajorCategory::Letter
                    || facts.is_mark()
                    || crate::matchers::joins_word(state.edition, scalar))
                && let Some(wa) = &mut state.word_a_info
            {
                wa.end = snap;
            }
            None
        } else {
            let post_open = dispatcher.open_wide_starts();
            // Update DelayedWindow after dispatch so every deferred matcher's window is covered
            // without missing its opening scalar or dropping intermediate runs.
            if post_open.delayed_snap_start.is_some()
                || !state.delayed.is_empty()
                || state.delayed.segs_cap > 16
                || state.delayed.text_cap > 4096
            {
                state.delayed.sync_after_scalar(
                    post_open.delayed_snap_start,
                    &state.recent,
                    state.recent_head,
                    state.recent_len,
                    snap,
                    &mut acct,
                )?;
            }
            // Update active wide start infos and word buffers.
            state.update_wide_starts_after_scalar(scalar, facts, snap, tag_ascii, open, &post_open);
            Some(post_open)
        };

        // Update ZWNJ boundary tracker.
        if !is_ascii && scalar == '\u{200C}' {
            if let Some(last) = state.zwnj_runs.back_mut()
                && last.dec_end == at
            {
                last.dec_end = end;
            } else {
                let (left_arabic, left_dist) = state.current_zwnj_left();
                let run = ZwnjBoundaryRun {
                    dec_start: at,
                    dec_end: end,
                    after_virama: state.prev_non_zwnj_is_virama(),
                    left_arabic,
                    left_dist,
                    right_arabic: None,
                    right_dist: 0,
                };
                acct.push_tracked_deque(&mut state.zwnj_runs, &mut state.zwnj_runs_cap, run)?;
            }
        } else {
            if !state.zwnj_runs.is_empty() {
                let side_kind = state
                    .zwnj_runs
                    .iter()
                    .any(|run| run.right_arabic.is_none())
                    .then(|| state.zwnj_side_kind(scalar, facts));
                for run in &mut state.zwnj_runs {
                    if run.right_arabic.is_some() {
                        continue;
                    }
                    let Some(side_kind) = side_kind else {
                        break;
                    };
                    match side_kind {
                        ZwnjSideKind::ArabicLetter => {
                            run.right_arabic = Some(Some(true));
                        }
                        ZwnjSideKind::OtherLetter => {
                            run.right_arabic = Some(Some(false));
                        }
                        ZwnjSideKind::Blocker => {
                            run.right_arabic = Some(None);
                        }
                        ZwnjSideKind::Passed => {
                            run.right_dist = run.right_dist.saturating_add(1);
                            if usize::from(run.right_dist) > NON_JOINER_REACH {
                                run.right_arabic = Some(None);
                            }
                        }
                    }
                }
            }
            state.prev_non_zwnj = Some(scalar);
        }
        if !state.pending_zwnj_debris.is_empty() || state.pending_zwnj_debris_cap > 16 {
            state.drain_pending_zwnj_debris(false, &mut acct)?;
        }

        // Update prev_non_mark.
        if !facts.is_mark() {
            state.prev_non_mark = Some(scalar);
        }

        // Run SCAN on this scalar (printable ASCII never triggers SCAN).
        if !(' '..='~').contains(&scalar) {
            let compatibility_note = if is_ascii {
                false
            } else {
                dispatcher.is_compatibility_note(scalar)
            };
            state.handle_scan_scalar(scalar, facts, snap, vs_b, compatibility_note, &mut acct)?;
        }

        // Drain wide findings emitted during this scalar AFTER all same-scalar narrow events
        // (including delayed rule events, dir marks, styled chars, ZWNJ debris, and SCAN) have
        // entered `narrow_queue` and flipped `pending_outer_ws.narrow_seen` if needed.
        if !state.pending_eof_wide.is_empty() || state.pending_eof_wide_cap > 16 {
            let wm_before_wide = state.narrow_watermark(dispatcher);
            while let Some((rule, wf)) = state.pending_eof_wide.pop_front() {
                state.finish_wide_finding(rule, wf, false, wm_before_wide, &mut acct)?;
            }
            if state.pending_eof_wide_cap > 16 {
                acct.release_tracked_deque(
                    &mut state.pending_eof_wide,
                    &mut state.pending_eof_wide_cap,
                );
            }
        }

        if let Some(post_open) = post_open {
            // Record PendingOuterWs start when OuterWhitespaceMachine opens, and resolve it
            // immediately if OuterWhitespaceMachine closed without firing (non-zero start offset).
            if !prev_outer_ws_open && let Some(ws_start) = post_open.outer_ws {
                state.pending_outer_ws = Some(PendingOuterWs {
                    start_dec: ws_start,
                    narrow_seen: state.last_narrow_push_end > ws_start,
                    wide_group: None,
                    collapsed_reasons: 0,
                    collapsed_rules: 0,
                });
            } else if prev_outer_ws_open
                && post_open.outer_ws.is_none()
                && !state
                    .pending_wide_patches
                    .iter()
                    .any(|(pw, _)| pw.reason == Reason::OuterWhitespace)
            {
                state.resolve_pending_outer_ws(&mut acct)?;
            }

            // Refresh open_wide_tracks when open wide starts changed.
            if *open != post_open {
                state.refresh_open_wide_tracks(open, &post_open);
            }
            *open = post_open;
        }
        // Drain safe sweep-line items.
        if !state.sweep_is_idle() {
            let wm = state.narrow_watermark(dispatcher);
            state.flush_safe_narrow_wm(false, wm, &mut acct)?;
            state.drain_pending_wide_patches(false, wm, &mut acct)?;
            state.flush_safe_wide(false, false, &mut acct)?;
        }
        if !state.zwnj_runs.is_empty()
            || state.zwnj_runs_cap > 16
            || !state.narrow_extras.is_empty()
            || state.narrow_extras_cap > 16
            || !state.wide_extras.is_empty()
            || state.wide_extras_cap > 16
        {
            state.prune_zwnj_and_extras(&mut acct);
        }
        Ok(())
    }

    fn finish_inner(&mut self, ingress: IngressInfo) -> Result<Review, Exhaustion> {
        let state = &mut self.state;
        let mut acct = Accounting::new(Some(&mut self.storage));

        // Flush leading BOM if text ended in < 2 scalars after U+FEFF.
        if let Some(bom) = state.pending_bom.take() {
            let is_shebang = bom.seen_len == 2 && bom.seen[0] == '#' && bom.seen[1] == '!';
            state.leading_bom_is_shebang = is_shebang;
            let f = StreamFinding::from_single(
                0,
                3,
                0,
                bom.orig_end,
                1,
                1,
                SCAN,
                state.leading_bom_reason(is_shebang),
                0,
                '\u{FEFF}',
            )?;
            state.push_narrow_finding_with_rules(f, bom.rules, &mut acct)?;
        }

        // Resolve any pending styled scalar at EOF -> Typography.
        if let Some(ps) = state.pending_styled.take() {
            let mut f = ps.finding;
            f.reason = Reason::Typography;
            state.push_narrow_finding(f, &mut acct)?;
        }

        // Flush any open SuperSubRun at EOF (`after = None`).
        state.flush_super_sub_run(None, &mut acct)?;

        // Flush any open DirMarkRun at EOF (`after = None` -> DirectionMark).
        state.flush_dir_mark_run(false, &mut acct)?;

        // Flush any open line-leading indentation prefix at EOF (not followed by content).
        state.resolve_pending_lead_indent(false, &mut acct)?;
        if state.column > 1 {
            state.layout.close_line(state.line);
        }

        // Finalize any unresolved ZWNJ boundary runs at EOF.
        for run in &mut state.zwnj_runs {
            if run.right_arabic.is_none() {
                run.right_arabic = Some(None);
            }
        }

        // Finish all FusedDispatcher rule machines directly into ReviewState (zero intermediate Vec!).
        let prev_non_mark = state.prev_non_mark;
        self.dispatcher
            .finish(&mut acct, &mut |matcher, event, a| {
                let (PolicyMatcher::Rule(rule), Event::Complete { span, kind, .. }) =
                    (matcher, event)
                else {
                    return Ok(());
                };
                state.handle_rule_event(
                    rule,
                    span.start,
                    span.end,
                    kind,
                    prev_non_mark,
                    None,
                    true,
                    a,
                )
            })?;

        // Drain all remaining pending ZWNJ debris, narrow queue, EOF wide findings, wide patches,
        // blank text, outer_ws, and wide queue.
        state.drain_pending_zwnj_debris(true, &mut acct)?;
        state.flush_safe_narrow(true, &mut acct)?;
        while let Some((rule, wf)) = state.pending_eof_wide.pop_front() {
            state.finish_wide_finding(rule, wf, true, usize::MAX, &mut acct)?;
        }
        acct.release_tracked_deque(&mut state.pending_eof_wide, &mut state.pending_eof_wide_cap);
        state.drain_pending_wide_patches(true, usize::MAX, &mut acct)?;
        if let Some((source, bs, be)) = state.pending_blank.take() {
            state.handle_blank_text(source, bs, be, &mut acct)?;
        }
        state.resolve_pending_outer_ws(&mut acct)?;
        state.flush_safe_wide(true, true, &mut acct)?;

        acct.release_tracked_vec(&mut state.super_sub_head, &mut state.super_sub_head_cap);
        acct.release_tracked_vec(&mut state.dir_mark_head, &mut state.dir_mark_head_cap);
        state.pow_tally.0.clear();

        // Build final counts and materialize ReviewLocation only for the <= shown locations.
        let counts = Counts {
            bytes: state.dec_offset,
            scalars: usize::try_from(state.scalars).map_err(|_| Exhaustion::Internal)?,
            utf16_units: usize::try_from(state.utf16_units).map_err(|_| Exhaustion::Internal)?,
            graphemes: usize::try_from(state.graphemes).map_err(|_| Exhaustion::Internal)?,
            unicode_version: state.edition.unicode_version(),
        };
        let total_lines = state
            .layout
            .crlf_lines
            .saturating_add(state.layout.lf_lines)
            .saturating_add(u64::from(state.column > 1));
        let (classes, reasons, total, layout_conventions, shown_locs) =
            match state.main_tally.0.pop() {
                Some(tally) => {
                    let classes = tally.classes;
                    let reasons = tally.reasons;
                    let total = tally.total;
                    let (layout_conventions, summarized_reasons) =
                        state
                            .layout
                            .build_conventions(total_lines, tally.rs_lines, &reasons)?;
                    let shown_locs = tally.into_shown(summarized_reasons)?;
                    (classes, reasons, total, layout_conventions, shown_locs)
                }
                None => ([0; 6], [0; Reason::COUNT], 0, Vec::new(), Vec::new()),
            };

        let mut locations = Vec::new();
        locations
            .try_reserve_exact(shown_locs.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        for loc in shown_locs {
            let span = Span::new(ORIGINAL_SOURCE, loc.orig_start, loc.orig_end)
                .ok_or(Exhaustion::Internal)?;
            let mut kept_items = Vec::new();
            let klen = usize::from(loc.scalars.len)
                .min(usize::try_from(loc.scalars.total()).unwrap_or(usize::MAX));
            kept_items
                .try_reserve_exact(klen)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            for &ch in loc.scalars.items.iter().take(klen) {
                kept_items.push(ch);
            }
            let scalars = Detail::new(kept_items, loc.scalars.total());
            let all_reasons = Reasons(loc.secondary | loc.reason.bit());
            let tags = if all_reasons.contains(Reason::TagPayload) {
                Some(match loc.extra.as_ref().and_then(|e| e.tags) {
                    Some(tp) => tp.to_tag_text()?,
                    None => super::TagText {
                        text: String::new(),
                        length: 0,
                    },
                })
            } else {
                None
            };
            let bytes = if loc.reason == Reason::VariationSelectors {
                loc.extra
                    .as_ref()
                    .and_then(|e| e.vs_bytes)
                    .map(VsBytesPrefix::to_possible_bytes)
                    .transpose()?
                    .flatten()
            } else {
                None
            };
            let word = if loc.reason == Reason::MixedScriptWord {
                loc.extra
                    .as_ref()
                    .and_then(|e| e.word.as_ref())
                    .map(|w| {
                        w.materialize(state.edition, state.source_encoding, state.orig_unit_scale)
                    })
                    .transpose()?
            } else {
                None
            };
            let code_page_readings = (loc.reason == Reason::C1Control)
                .then(|| {
                    scalars
                        .items()
                        .first()
                        .copied()
                        .and_then(crate::c1::readings)
                })
                .flatten();
            locations.push(ReviewLocation {
                reason: loc.reason,
                secondary: Reasons(loc.secondary),
                rules: Rules(loc.rules),
                location: span,
                line: loc.line,
                column: loc.column,
                scalars,
                tags,
                bytes,
                word,
                code_page_readings,
            });
        }

        // Release any remaining tracked buffers cleanly.
        state.delayed.release_all(&mut acct);
        acct.release_tracked_vec(&mut state.lead_tab_runs, &mut state.lead_tab_runs_cap);
        acct.release_tracked_vec(&mut state.narrow_extras, &mut state.narrow_extras_cap);
        acct.release_tracked_vec(&mut state.wide_extras, &mut state.wide_extras_cap);
        acct.release_tracked_deque(&mut state.zwnj_runs, &mut state.zwnj_runs_cap);
        acct.release_tracked_deque(
            &mut state.pending_zwnj_debris,
            &mut state.pending_zwnj_debris_cap,
        );
        acct.release_tracked_deque(&mut state.narrow_queue, &mut state.narrow_queue_cap);
        acct.release_tracked_deque(&mut state.wide_queue, &mut state.wide_queue_cap);
        state.wide_queue_items = 0;
        acct.release_tracked_deque(
            &mut state.pending_wide_patches,
            &mut state.pending_wide_patches_cap,
        );

        Ok(Review {
            edition: state.edition,
            medium: state.medium,
            ingress,
            counts,
            classes,
            reasons,
            rules: state.rule_counts,
            layout_conventions,
            locations: Detail::new(locations, total),
        })
    }
}

impl ReviewState {
    #[inline]
    fn can_enter_skim(&self) -> bool {
        self.pending_bom.is_none()
            && self.pending_styled.is_none()
            && self.super_sub_run.is_none()
            && self.dir_mark_run.is_none()
            && self.pending_lead_indent.is_none()
            && self.pending_zwnj_debris.is_empty()
            && self.pending_outer_ws.is_none()
            && self.narrow_queue.is_empty()
            && self.narrow_group.is_none()
            && self.wide_queue.is_empty()
            && self.wide_group.is_none()
            && self.pending_wide_patches.is_empty()
            && !self.open_wide_any
            && self.word_b_prev_track.is_none()
            && self.zwnj_runs.is_empty()
            && self.delayed.is_empty()
    }

    #[inline]
    fn can_enter_skim_mid_word(&self) -> bool {
        self.pending_bom.is_none()
            && self.pending_styled.is_none()
            && self.super_sub_run.is_none()
            && self.dir_mark_run.is_none()
            && self.pending_lead_indent.is_none()
            && self.pending_zwnj_debris.is_empty()
            && self.pending_outer_ws.is_none()
            && self.narrow_queue.is_empty()
            && self.narrow_group.is_none()
            && self.wide_queue.is_empty()
            && self.wide_group.is_none()
            && self.pending_wide_patches.is_empty()
            && self.open_wide_tracks[..6].iter().all(Option::is_none)
            && self.open_wide_tracks[7].is_none()
            && self.word_b_prev_track.is_none()
            && self.zwnj_runs.is_empty()
            && self.pending_boring_word.is_none()
    }

    /// Resumable boring-run skim for `review` driven by `CompiledSkim`.
    fn skim_boring_run(
        &mut self,
        rest: &str,
        skim: &CompiledSkim,
        dispatcher: &mut FusedDispatcher<'static>,
        prior_word: Option<BoringWord>,
        at_eof: bool,
        acct: &mut Accounting<'_>,
    ) -> (usize, usize) {
        self.skim_boring_run_bytes(rest.as_bytes(), skim, dispatcher, prior_word, at_eof, acct)
    }

    fn skim_boring_run_bytes(
        &mut self,
        rest: &[u8],
        skim: &CompiledSkim,
        dispatcher: &mut FusedDispatcher<'static>,
        prior_word: Option<BoringWord>,
        at_eof: bool,
        acct: &mut Accounting<'_>,
    ) -> (usize, usize) {
        if rest.is_empty() {
            return (0, 0);
        }
        let base_dec = self.dec_offset;
        let safe_eof = at_eof && !matches!(rest.last(), Some(b' ' | b'\n' | b'\t'));
        let res = skim.skim_boring_run(
            self.edition,
            rest,
            base_dec == 0,
            base_dec,
            self.last_char,
            prior_word,
            safe_eof,
        );
        if res.consumed == 0 {
            if prior_word.is_some_and(|w| w.failed) {
                dispatcher.note_failed_word_skim();
            }
            return (0, res.scanned);
        }
        let Some(tail_ctx) = res.tail else {
            return (0, res.scanned);
        };
        let mut same_word_cont: Option<BoringWord> = None;
        self.wide_starts_full = false;
        if let Some(pw) = prior_word {
            if let Some(bw) = res.word
                && bw.start == pw.start
            {
                // Same-word mid-word bulk continuation: extend `word_a_info` in place when it is
                // self-contained and matches `pw.start`.
                if self
                    .word_a_info
                    .as_ref()
                    .is_some_and(|wa| wa.start.dec_start == pw.start)
                {
                    same_word_cont = Some(bw);
                    #[cfg(test)]
                    REVIEW_MID_WORD_CONT_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                } else {
                    return (0, res.scanned);
                }
            } else {
                // Crossed a word boundary so `pw` closed cleanly with zero mixed-script violation.
                self.open_wide_tracks[6] = None;
                self.open_wide_any = false;
                self.word_a_info = None;
                self.delayed.clear_or_release(acct);
            }
        }
        let consumed = res.consumed;
        let Some(slice) = rest.get(..consumed) else {
            return (0, res.scanned);
        };

        if usize::from(self.file_start_info.first_scalars_len) < SCALARS_CAP {
            let mut p = 0usize;
            while let Some((ch, clen)) = crate::compiled_skim::decode_utf8_bmp(slice, p) {
                crate::scan_meter::examined!(clen);
                if usize::from(self.file_start_info.first_scalars_len) >= SCALARS_CAP {
                    break;
                }
                self.file_start_info.push_scalar(ch);
                p += clen;
            }
        }

        let base_orig = self.orig_offset;
        let base_scalar = self.scalars;
        let scale = self.orig_unit_scale;
        let count_u64 = res.scalars;
        let lf_total = res.lf_count;
        if res.leading_indent_runs > 0 {
            let src = source_of(RuleId::REPEATED_SPACES) as usize;
            if let Some(slot) = self.rule_counts.get_mut(src) {
                *slot = slot.saturating_add(res.leading_indent_runs);
            }
        }
        let prev_line = self.line;
        let prev_col = self.column;
        // Track layout conventions across the skimmed BMP slice in O(1) (CompiledSkim never
        // consumes CR or interior TAB, so every LF here is bare and no new line has a reported
        // Reason::Tab).
        if lf_total > 0 {
            let last_lf_line = prev_line.saturating_add(lf_total - 1);
            self.layout.lf_lines = self.layout.lf_lines.saturating_add(lf_total);
            self.layout.lf_ranges.push_range(prev_line, last_lf_line);
            if self.layout.cur_line_has_tab {
                self.layout.tab_lines = self.layout.tab_lines.saturating_add(1);
                self.layout.cur_line_has_tab = false;
                if lf_total > 1 {
                    self.layout
                        .no_tab_ranges
                        .push_range(prev_line.saturating_add(1), last_lf_line);
                }
            } else {
                self.layout
                    .no_tab_ranges
                    .push_range(prev_line, last_lf_line);
            }
        }
        let (new_line, new_col) = if lf_total > 0 {
            let last_lf = slice.iter().rposition(|&b| b == b'\n').unwrap_or(0);
            let cols_after = slice[last_lf + 1..]
                .iter()
                .filter(|&&b| (b & 0xC0) != 0x80)
                .count();
            // Back to the last LF, then forward over the last line again.
            crate::scan_meter::examined!(2 * (slice.len() - last_lf));
            (
                prev_line.saturating_add(lf_total),
                1 + u64::try_from(cols_after).unwrap_or(0),
            )
        } else {
            (prev_line, prev_col.saturating_add(count_u64))
        };

        let last_letter_snap_at = |end_rel: usize, min_rel: usize| -> Option<ScalarSnap> {
            if end_rel <= min_rel {
                return None;
            }
            let mut s = end_rel - 1;
            while s > min_rel && (slice[s] & 0xC0) == 0x80 {
                s -= 1;
            }
            crate::scan_meter::examined!(end_rel - s);
            let (ch, _) = crate::compiled_skim::decode_utf8_bmp(slice.get(..end_rel)?, s)?;
            let clen = ch.len_utf8();
            let after_scalars = slice[s..consumed]
                .iter()
                .filter(|&&b| (b & 0xC0) != 0x80)
                .count() as u64;
            let lo = if self.is_utf8 { clen as u64 } else { scale };
            let s_idx = base_scalar
                .saturating_add(count_u64)
                .saturating_sub(after_scalars);
            let col = new_col.saturating_sub(after_scalars);
            let orig_s = if self.is_utf8 {
                base_orig.saturating_add(s as u64)
            } else {
                base_orig.saturating_add(
                    count_u64
                        .saturating_sub(after_scalars)
                        .saturating_mul(scale),
                )
            };
            Some(ScalarSnap {
                scalar: ch,
                dec_start: base_dec + s,
                dec_end: base_dec + s + clen,
                orig_start: orig_s,
                orig_end: orig_s.saturating_add(lo),
                scalar_idx: s_idx,
                line: new_line,
                column: col,
                tag_idx: self.cum_tag_payloads,
                vs_idx: self.cum_vs_bytes,
            })
        };

        // Reconstruct trailing PendingBoringWord or extend `word_a_info` in O(word_len).
        if let Some(bw) = same_word_cont {
            if let Some(wa) = self.word_a_info.as_mut() {
                let sbytes = slice;
                debug_assert!(!sbytes.contains(&b'\n'));
                if !wa.too_long && wa.len.saturating_add(sbytes.len()) <= WORD_PROBE_BYTES {
                    let dst = &mut self.word_bufs[usize::from(wa.slot)];
                    dst[wa.len..wa.len + sbytes.len()].copy_from_slice(sbytes);
                    wa.len += sbytes.len();
                } else {
                    wa.too_long = true;
                }
                if usize::from(wa.start.first_scalars_len) < SCALARS_CAP {
                    let mut p = 0usize;
                    while let Some((ch, clen)) = crate::compiled_skim::decode_utf8_bmp(slice, p) {
                        crate::scan_meter::examined!(clen);
                        if usize::from(wa.start.first_scalars_len) >= SCALARS_CAP {
                            break;
                        }
                        wa.start.push_scalar(ch);
                        p += clen;
                    }
                }
                if bw.last_end > base_dec {
                    let w_last_end_rel = bw.last_end.saturating_sub(base_dec).min(consumed);
                    if let Some(snap) = last_letter_snap_at(w_last_end_rel, 0) {
                        wa.end = snap;
                    }
                }
            }
            self.pending_boring_word = None;
        } else if let Some(bw) = res.word {
            let w_rel = bw.start.saturating_sub(base_dec).min(consumed);
            let w_end_rel = consumed;
            let w_last_end_rel = bw.last_end.saturating_sub(base_dec).min(w_end_rel);
            if let Some(wbytes) = slice.get(w_rel..w_end_rel)
                && !wbytes.is_empty()
            {
                debug_assert!(!wbytes.contains(&b'\n'));
                // CompiledSkim only skims BMP scalars, so UTF-16 code units equal scalar count.
                let word_scalars = if w_rel == 0 && w_end_rel == consumed {
                    count_u64
                } else {
                    wbytes.iter().filter(|&&b| (b & 0xC0) != 0x80).count() as u64
                };
                let word_utf16 = word_scalars;
                let w_line = new_line;
                let w_col = new_col.saturating_sub(word_scalars);
                let w_scalar_idx = base_scalar
                    .saturating_add(count_u64)
                    .saturating_sub(word_scalars);
                let w_orig = if self.is_utf8 {
                    base_orig.saturating_add(w_rel as u64)
                } else {
                    base_orig
                        .saturating_add(count_u64.saturating_sub(word_utf16).saturating_mul(scale))
                };

                let (buf_len, too_long) = if wbytes.len() <= WORD_PROBE_BYTES {
                    let dst = &mut self.word_bufs[usize::from(PENDING_WORD_SLOT)];
                    dst[..wbytes.len()].copy_from_slice(wbytes);
                    (wbytes.len(), false)
                } else {
                    (0, true)
                };

                let mut start_info = StartInfo::EMPTY;
                let mut first_ch_opt = None;
                let mut wp = 0usize;
                while let Some((ch, clen)) = crate::compiled_skim::decode_utf8_bmp(wbytes, wp) {
                    crate::scan_meter::examined!(clen);
                    wp += clen;
                    if first_ch_opt.is_none() {
                        let clen = ch.len_utf8();
                        let lo = if self.is_utf8 { clen as u64 } else { scale };
                        start_info = StartInfo::from_snap(ScalarSnap {
                            scalar: ch,
                            dec_start: base_dec + w_rel,
                            dec_end: base_dec + w_rel + clen,
                            orig_start: w_orig,
                            orig_end: w_orig.saturating_add(lo),
                            scalar_idx: w_scalar_idx,
                            line: w_line,
                            column: w_col,
                            tag_idx: self.cum_tag_payloads,
                            vs_idx: self.cum_vs_bytes,
                        });
                        first_ch_opt = Some(ch);
                    } else if usize::from(start_info.first_scalars_len) < SCALARS_CAP {
                        start_info.push_scalar(ch);
                    } else {
                        break;
                    }
                }
                let last_letter_snap =
                    last_letter_snap_at(w_last_end_rel, w_rel).unwrap_or(ScalarSnap::EMPTY);
                if first_ch_opt.is_some() {
                    self.pending_boring_word = Some(PendingBoringWord {
                        word: bw,
                        start_info,
                        last_letter_snap,
                        len: buf_len,
                        too_long,
                    });
                } else {
                    self.pending_boring_word = None;
                }
            } else {
                self.pending_boring_word = None;
            }
        } else {
            self.pending_boring_word = None;
        }

        // Push exact tail scalars (up to NON_JOINER_REACH + 1) into `recent` and `zwnj_left_win`.
        let tail_target =
            (NON_JOINER_REACH + 1).min(usize::try_from(count_u64).unwrap_or(usize::MAX));
        let mut tail_start = consumed;
        let mut tail_scalars = 0u64;
        while tail_start > 0 && (tail_scalars as usize) < tail_target {
            let mut s = tail_start - 1;
            while s > 0 && (slice[s] & 0xC0) == 0x80 {
                s -= 1;
            }
            crate::scan_meter::examined!(tail_start - s);
            tail_start = s;
            tail_scalars += 1;
        }
        let (mut t_line, mut t_col) = if lf_total > 0 && slice[tail_start..].contains(&b'\n') {
            let lfs_in_tail = slice[tail_start..].iter().filter(|&&b| b == b'\n').count() as u64;
            let tl = new_line.saturating_sub(lfs_in_tail);
            let tc = if let Some(last_lf) = slice[..tail_start].iter().rposition(|&b| b == b'\n') {
                1 + slice[last_lf + 1..tail_start]
                    .iter()
                    .filter(|&&b| (b & 0xC0) != 0x80)
                    .count() as u64
            } else {
                prev_col.saturating_add(count_u64.saturating_sub(tail_scalars))
            };
            (tl, tc)
        } else {
            (new_line, new_col.saturating_sub(tail_scalars))
        };
        let mut cur_dec = base_dec + tail_start;
        let skipped_scalars = count_u64.saturating_sub(tail_scalars);
        let mut cur_orig = if self.is_utf8 {
            base_orig.saturating_add(tail_start as u64)
        } else {
            base_orig.saturating_add(skipped_scalars.saturating_mul(scale))
        };
        let mut cur_sidx = base_scalar.saturating_add(skipped_scalars);
        if let Some(tail_bytes) = slice.get(tail_start..consumed) {
            let mut p = 0usize;
            while let Some((ch, clen)) = crate::compiled_skim::decode_utf8_bmp(tail_bytes, p) {
                crate::scan_meter::examined!(clen);
                p += clen;
                let lo = if self.is_utf8 { clen as u64 } else { scale };
                let snap = ScalarSnap {
                    scalar: ch,
                    dec_start: cur_dec,
                    dec_end: cur_dec + clen,
                    orig_start: cur_orig,
                    orig_end: cur_orig.saturating_add(lo),
                    scalar_idx: cur_sidx,
                    line: t_line,
                    column: t_col,
                    tag_idx: self.cum_tag_payloads,
                    vs_idx: self.cum_vs_bytes,
                };
                self.push_recent(snap);
                cur_dec += clen;
                cur_orig = cur_orig.saturating_add(lo);
                cur_sidx = cur_sidx.saturating_add(1);
                if ch == '\n' {
                    t_line = t_line.saturating_add(1);
                    t_col = 1;
                } else {
                    t_col = t_col.saturating_add(1);
                }
            }
        }

        let first_char =
            crate::compiled_skim::decode_utf8_bmp(slice, 0).map_or(tail_ctx.last_char, |(c, _)| c);
        let trailing_word = same_word_cont.or_else(|| self.materialize_pending_boring_word());
        let first_starts = dispatcher.sync_after_boring_run(
            base_dec + consumed,
            &tail_ctx,
            first_char,
            count_u64,
            trailing_word,
        );
        if same_word_cont.is_none()
            && let Some(bw) = trailing_word
        {
            self.open_wide_tracks[6] = Some(OpenWideTrack {
                start: bw.start,
                reason: Reason::MixedScriptWord,
                min_qualifying_start: usize::MAX,
                quiet_nj_end: None,
            });
            self.open_wide_any = true;
        }
        let last_ch = tail_ctx.last_char;
        self.dec_offset = base_dec + consumed;
        self.orig_offset = if self.is_utf8 {
            base_orig.saturating_add(consumed as u64)
        } else {
            base_orig.saturating_add(count_u64.saturating_mul(scale))
        };
        self.scalars = base_scalar.saturating_add(count_u64);
        self.utf16_units = self.utf16_units.saturating_add(count_u64);
        self.graphemes = self.graphemes.saturating_add(if first_starts {
            res.graphemes
        } else {
            res.graphemes.saturating_sub(1)
        });
        self.line = new_line;
        self.column = new_col;
        self.last_char = Some(last_ch);
        self.last_tail = tail_ctx.last3;
        self.prev_non_mark = Some(last_ch);
        self.prev_non_zwnj = Some(last_ch);
        (consumed, res.scanned)
    }

    /// Fast bulk advance for saturated common findings (`"  +"`, `" +\n"`, `"\t+"`, `"\r\n"`,
    /// `U+00A0`, and `U+200B` + ASCII graphic + `'\n'`) sandwiched between safe ASCII context.
    /// Returns total bytes consumed (0 if none apply). Caller guarantees `dec_offset > 0`,
    /// `pending_boring_word.is_none()`, `pending_outer_ws.is_none()`, and either idle state
    /// (`open_word = None`) or a single-script boring word (`open_word = Some(bw)` with
    /// `can_enter_skim_mid_word()`).
    fn try_bulk_saturated_run(
        &mut self,
        rest: &[u8],
        dispatcher: &mut FusedDispatcher<'static>,
        open_word: Option<crate::compiled_skim::BoringWord>,
    ) -> usize {
        let Some(mt) = self.main_tally.as_mut() else {
            if self.shown != 0 {
                return 0;
            }
            let Ok(created) = self
                .main_tally
                .get_or_insert_with(|| StreamTally::new(self.shown))
            else {
                return 0;
            };
            let _ = created;
            return self.try_bulk_saturated_run(rest, dispatcher, open_word);
        };
        if usize::from(self.file_start_info.first_scalars_len) < SCALARS_CAP {
            return 0;
        }
        let mut last_ch = match self.last_char {
            Some(c) if c.is_ascii_graphic() || c == '\n' => c,
            _ => return 0,
        };
        let base_dec = self.dec_offset;
        let sat_rs = mt.is_saturated_for(Reason::RepeatedSpaces, base_dec);
        let sat_lew = mt.is_saturated_for(Reason::LineEndWhitespace, base_dec);
        let sat_tab = mt.is_saturated_for(Reason::Tab, base_dec);
        let sat_crlf = mt.is_saturated_for(Reason::LineEnding, base_dec);
        let sat_nbsp = mt.is_saturated_for(Reason::SpaceVariant, base_dec);
        let sat_zwsp = mt.is_saturated_for(Reason::ZeroWidthSpace, base_dec);
        if !(sat_rs || sat_lew || sat_tab || sat_crlf || sat_nbsp || sat_zwsp) {
            return 0;
        }

        let bytes = rest;
        let len = bytes.len();
        let open_word_is_latin = open_word.is_none_or(|bw| bw.sg == crate::compiled_skim::SG_LATIN);
        let mut i = 0usize;
        let mut total_bytes = 0usize;
        let mut total_lines = 0u64;
        let mut last_line_start = 0usize;
        let mut last_line_extra_bytes = 0u64;
        let prev_col = self.column;
        let mut last_b: u8 = if last_ch == '\n' {
            b'\n'
        } else {
            last_ch as u8
        };
        let mut add_rs = 0u64;
        let mut add_lew = 0u64;
        let mut add_tab = 0u64;
        let mut add_crlf = 0u64;
        let mut add_nbsp = 0u64;
        let mut add_zwsp = 0u64;
        let mut add_rule_rs = 0u64;
        let mut add_rule_lew = 0u64;
        let mut add_lf_lines = 0u64;
        let mut add_crlf_lines = 0u64;
        let mut add_tab_lines = 0u64;
        let mut add_rs_lines = 0u64;
        let mut first_rs_line = 0u64;
        let mut last_rs_line = 0u64;
        let mut line_has_tab = self.layout.cur_line_has_tab;
        let mut line_has_rs = false;
        let mut lf_dep = self.layout.lf_ranges;
        let mut no_tab_dep = self.layout.no_tab_ranges;
        let mut fired_any = false;
        // (start_rel, end_rel, line_extra_before_start, total_extra_before_start)
        let mut trailing_latin_word: Option<(usize, usize, u64, u64)> = None;

        while i < len {
            let ck_i = i;
            let ck_lines = total_lines;
            let ck_lls = last_line_start;
            let ck_lleb = last_line_extra_bytes;
            let ck_last = last_b;
            let ck_rs = add_rs;
            let ck_lew = add_lew;
            let ck_tab = add_tab;
            let ck_crlf = add_crlf;
            let ck_nbsp = add_nbsp;
            let ck_zwsp = add_zwsp;
            let ck_rule_rs = add_rule_rs;
            let ck_rule_lew = add_rule_lew;
            let ck_lf_lines = add_lf_lines;
            let ck_crlf_lines = add_crlf_lines;
            let ck_tab_lines = add_tab_lines;
            let ck_rs_lines = add_rs_lines;
            let ck_first_rs_line = first_rs_line;
            let ck_last_rs_line = last_rs_line;
            let ck_line_has_tab = line_has_tab;
            let ck_line_has_rs = line_has_rs;
            let ck_lf_dep = lf_dep.checkpoint();
            let ck_no_tab_dep = no_tab_dep.checkpoint();
            let mut pat_lf_mask = 0u16;
            let mut pat_no_tab_mask = 0u16;
            let ck_word = trailing_latin_word;
            let mut next_word: Option<(usize, usize, u64, u64)> = None;

            if fired_any {
                let mut g = i;
                while g < len && bytes[g].is_ascii_graphic() {
                    g += 1;
                }
                if g > i {
                    last_b = bytes[g - 1];
                    i = g;
                }
                while i < len && bytes[i] == b'\n' {
                    let cur_l = self.line.saturating_add(total_lines);
                    let k = total_lines - ck_lines;
                    lf_dep.push_line(cur_l);
                    if k < 16 {
                        pat_lf_mask |= 1u16 << k;
                    }
                    i += 1;
                    add_lf_lines += 1;
                    if line_has_tab {
                        add_tab_lines += 1;
                        line_has_tab = false;
                    } else {
                        no_tab_dep.push_line(cur_l);
                        if k < 16 {
                            pat_no_tab_mask |= 1u16 << k;
                        }
                    }
                    line_has_rs = false;
                    total_lines += 1;
                    last_line_start = i;
                    last_line_extra_bytes = 0;
                    last_b = b'\n';
                    let mut g2 = i;
                    while g2 < len && bytes[g2].is_ascii_graphic() {
                        g2 += 1;
                    }
                    if g2 > i {
                        last_b = bytes[g2 - 1];
                        i = g2;
                    }
                }
            } else if open_word_is_latin && bytes[i].is_ascii_graphic() && i + 1 < len {
                let next_b = bytes[i + 1];
                if matches!(next_b, b' ' | b'\t' | b'\r' | 0xC2 | 0xE2) {
                    last_b = bytes[i];
                    i += 1;
                }
            }

            if i >= len {
                if !fired_any {
                    crate::scan_meter::examined!(i);
                    return 0;
                }
                total_bytes = ck_i;
                total_lines = ck_lines;
                last_line_start = ck_lls;
                last_line_extra_bytes = ck_lleb;
                last_b = ck_last;
                add_rule_rs = ck_rule_rs;
                add_lf_lines = ck_lf_lines;
                add_crlf_lines = ck_crlf_lines;
                add_tab_lines = ck_tab_lines;
                add_rs_lines = ck_rs_lines;
                first_rs_line = ck_first_rs_line;
                last_rs_line = ck_last_rs_line;
                line_has_tab = ck_line_has_tab;
                lf_dep.rollback(ck_lf_dep);
                no_tab_dep.rollback(ck_no_tab_dep);
                trailing_latin_word = ck_word;
                break;
            }

            let b = bytes[i];
            let matched = if b == b' ' {
                if last_b.is_ascii_graphic() {
                    if fired_any && i + 1 < len && bytes[i + 1].is_ascii_graphic() {
                        i += 1;
                        last_b = b' ';
                        total_bytes = i;
                        continue;
                    } else if sat_rs
                        && i + 2 < len
                        && bytes[i + 1] == b' '
                        && bytes[i + 2].is_ascii_graphic()
                    {
                        add_rule_rs += 1;
                        add_rs += 1;
                        if !line_has_rs {
                            line_has_rs = true;
                            add_rs_lines += 1;
                            let cur_l = self.line.saturating_add(total_lines);
                            if first_rs_line == 0 {
                                first_rs_line = cur_l;
                            }
                            last_rs_line = cur_l;
                        }
                        i += 2;
                        last_b = b' ';
                        true
                    } else if sat_lew
                        && i + 2 < len
                        && bytes[i + 1] == b'\n'
                        && bytes[i + 2].is_ascii_graphic()
                    {
                        let cur_l = self.line.saturating_add(total_lines);
                        let k = total_lines - ck_lines;
                        lf_dep.push_line(cur_l);
                        if k < 16 {
                            pat_lf_mask |= 1u16 << k;
                        }
                        add_rule_lew += 1;
                        add_lew += 1;
                        add_lf_lines += 1;
                        if line_has_tab {
                            add_tab_lines += 1;
                            line_has_tab = false;
                        } else {
                            no_tab_dep.push_line(cur_l);
                            if k < 16 {
                                pat_no_tab_mask |= 1u16 << k;
                            }
                        }
                        line_has_rs = false;
                        i += 2;
                        total_lines += 1;
                        last_line_start = i;
                        last_line_extra_bytes = 0;
                        last_b = b'\n';
                        true
                    } else {
                        let mut k = 1usize;
                        while i + k < len && bytes[i + k] == b' ' {
                            k += 1;
                        }
                        if i + k < len {
                            let after = bytes[i + k];
                            if k >= 2 && sat_rs && after.is_ascii_graphic() {
                                add_rule_rs += 1;
                                add_rs += 1;
                                if !line_has_rs {
                                    line_has_rs = true;
                                    add_rs_lines += 1;
                                    let cur_l = self.line.saturating_add(total_lines);
                                    if first_rs_line == 0 {
                                        first_rs_line = cur_l;
                                    }
                                    last_rs_line = cur_l;
                                }
                                i += k;
                                last_b = b' ';
                                true
                            } else if k >= 2
                                && after == b'\n'
                                && sat_rs
                                && i + k + 1 < len
                                && bytes[i + k + 1].is_ascii_graphic()
                            {
                                let cur_l = self.line.saturating_add(total_lines);
                                let rel_k = total_lines - ck_lines;
                                lf_dep.push_line(cur_l);
                                if rel_k < 16 {
                                    pat_lf_mask |= 1u16 << rel_k;
                                }
                                add_rule_rs += 1;
                                add_rule_lew += 1;
                                add_rs += 1;
                                if !line_has_rs {
                                    add_rs_lines += 1;
                                    if first_rs_line == 0 {
                                        first_rs_line = cur_l;
                                    }
                                    last_rs_line = cur_l;
                                }
                                add_lf_lines += 1;
                                if line_has_tab {
                                    add_tab_lines += 1;
                                    line_has_tab = false;
                                } else {
                                    no_tab_dep.push_line(cur_l);
                                    if rel_k < 16 {
                                        pat_no_tab_mask |= 1u16 << rel_k;
                                    }
                                }
                                line_has_rs = false;
                                i += k + 1;
                                total_lines += 1;
                                last_line_start = i;
                                last_line_extra_bytes = 0;
                                last_b = b'\n';
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                } else if fired_any && last_b == b'\n' {
                    let mut k = 1usize;
                    while i + k < len && matches!(bytes[i + k], b' ' | b'\t') {
                        k += 1;
                    }
                    if i + k < len && bytes[i + k].is_ascii_graphic() {
                        if k >= 2 {
                            add_rule_rs += 1;
                        }
                        last_b = bytes[i + k - 1];
                        i += k;
                        total_bytes = i;
                        continue;
                    }
                    false
                } else {
                    false
                }
            } else if b == b'\t' && fired_any && last_b == b'\n' {
                let mut k = 1usize;
                while i + k < len && matches!(bytes[i + k], b' ' | b'\t') {
                    k += 1;
                }
                if i + k < len && bytes[i + k].is_ascii_graphic() {
                    if k >= 2 {
                        add_rule_rs += 1;
                    }
                    last_b = bytes[i + k - 1];
                    i += k;
                    total_bytes = i;
                    continue;
                }
                false
            } else if b == b'\t' && sat_tab && last_b.is_ascii_graphic() {
                if i + 1 < len && bytes[i + 1].is_ascii_graphic() {
                    add_tab += 1;
                    line_has_tab = true;
                    i += 1;
                    last_b = b'\t';
                    true
                } else {
                    let mut k = 1usize;
                    while i + k < len && bytes[i + k] == b'\t' {
                        k += 1;
                    }
                    if i + k < len && bytes[i + k].is_ascii_graphic() {
                        if k >= 2 {
                            add_rule_rs += 1;
                        }
                        add_tab += 1;
                        line_has_tab = true;
                        i += k;
                        last_b = b'\t';
                        true
                    } else {
                        false
                    }
                }
            } else if b == b'\r'
                && sat_crlf
                && (last_b.is_ascii_graphic() || last_b == b'\n')
                && i + 2 < len
                && bytes[i + 1] == b'\n'
                && bytes[i + 2].is_ascii_graphic()
            {
                let cur_l = self.line.saturating_add(total_lines);
                let rel_k = total_lines - ck_lines;
                add_crlf += 1;
                add_crlf_lines += 1;
                if line_has_tab {
                    add_tab_lines += 1;
                    line_has_tab = false;
                } else {
                    no_tab_dep.push_line(cur_l);
                    if rel_k < 16 {
                        pat_no_tab_mask |= 1u16 << rel_k;
                    }
                }
                line_has_rs = false;
                i += 2;
                total_lines += 1;
                last_line_start = i;
                last_line_extra_bytes = 0;
                last_b = b'\n';
                true
            } else if b == 0xC2
                && sat_nbsp
                && last_b.is_ascii_graphic()
                && i + 2 < len
                && bytes[i + 1] == 0xA0
            {
                if bytes[i + 2].is_ascii_graphic() {
                    add_nbsp += 1;
                    i += 2;
                    last_line_extra_bytes += 1;
                    last_b = 0xFF;
                    true
                } else if sat_crlf
                    && i + 4 < len
                    && bytes[i + 2] == b'\r'
                    && bytes[i + 3] == b'\n'
                    && bytes[i + 4].is_ascii_graphic()
                {
                    let cur_l = self.line.saturating_add(total_lines);
                    let rel_k = total_lines - ck_lines;
                    add_nbsp += 1;
                    add_rule_lew += 1;
                    add_crlf += 1;
                    add_crlf_lines += 1;
                    if line_has_tab {
                        add_tab_lines += 1;
                        line_has_tab = false;
                    } else {
                        no_tab_dep.push_line(cur_l);
                        if rel_k < 16 {
                            pat_no_tab_mask |= 1u16 << rel_k;
                        }
                    }
                    line_has_rs = false;
                    i += 4;
                    total_lines += 1;
                    last_line_start = i;
                    last_line_extra_bytes = 0;
                    last_b = b'\n';
                    true
                } else {
                    false
                }
            } else if b == 0xE2
                && sat_zwsp
                && (fired_any || open_word_is_latin)
                && last_b.is_ascii_graphic()
                && i + 3 < len
                && bytes[i + 1] == 0x80
                && bytes[i + 2] == 0x8B
            {
                if sat_nbsp
                    && sat_crlf
                    && i + 7 < len
                    && bytes[i + 3] == 0xC2
                    && bytes[i + 4] == 0xA0
                    && bytes[i + 5] == b'\r'
                    && bytes[i + 6] == b'\n'
                    && bytes[i + 7].is_ascii_graphic()
                {
                    let cur_l = self.line.saturating_add(total_lines);
                    let rel_k = total_lines - ck_lines;
                    add_zwsp += 1;
                    add_nbsp += 1;
                    add_rule_lew += 1;
                    add_crlf += 1;
                    add_crlf_lines += 1;
                    if line_has_tab {
                        add_tab_lines += 1;
                        line_has_tab = false;
                    } else {
                        no_tab_dep.push_line(cur_l);
                        if rel_k < 16 {
                            pat_no_tab_mask |= 1u16 << rel_k;
                        }
                    }
                    line_has_rs = false;
                    i += 7;
                    total_lines += 1;
                    last_line_start = i;
                    last_line_extra_bytes = 0;
                    last_b = b'\n';
                    true
                } else {
                    let mut g = i + 3;
                    while g < len && bytes[g].is_ascii_graphic() {
                        g += 1;
                    }
                    if g > i + 3
                        && g + 1 < len
                        && bytes[g] == b'\n'
                        && bytes[g + 1].is_ascii_graphic()
                    {
                        let cur_l = self.line.saturating_add(total_lines);
                        let rel_k = total_lines - ck_lines;
                        lf_dep.push_line(cur_l);
                        if rel_k < 16 {
                            pat_lf_mask |= 1u16 << rel_k;
                        }
                        add_zwsp += 1;
                        add_lf_lines += 1;
                        if line_has_tab {
                            add_tab_lines += 1;
                            line_has_tab = false;
                        } else {
                            no_tab_dep.push_line(cur_l);
                            if rel_k < 16 {
                                pat_no_tab_mask |= 1u16 << rel_k;
                            }
                        }
                        line_has_rs = false;
                        i = g + 1;
                        total_lines += 1;
                        last_line_start = i;
                        last_line_extra_bytes = 0;
                        last_b = b'\n';
                        true
                    } else {
                        let mut ga = i + 3;
                        while ga < len && bytes[ga].is_ascii_alphabetic() {
                            ga += 1;
                        }
                        if ga > i + 3
                            && ga + 3 < len
                            && bytes[ga] == 0xE2
                            && bytes[ga + 1] == 0x80
                            && bytes[ga + 2] == 0x8B
                            && bytes[ga + 3].is_ascii_graphic()
                        {
                            add_zwsp += 1;
                            last_line_extra_bytes += 2;
                            let w_total_extra = add_nbsp.saturating_add(add_zwsp.saturating_mul(2));
                            next_word = Some((i + 3, ga, last_line_extra_bytes, w_total_extra));
                            last_b = bytes[ga - 1];
                            i = ga;
                            true
                        } else {
                            false
                        }
                    }
                }
            } else {
                false
            };

            if matched {
                let seg_end = i;
                let plen = seg_end - ck_i;
                if fired_any
                    && plen > 0
                    && plen <= 16
                    && ck_last == last_b
                    && ck_line_has_tab == line_has_tab
                    && ck_line_has_rs == line_has_rs
                    && bytes[ck_i].is_ascii_graphic()
                {
                    let pat = &bytes[ck_i..seg_end];
                    let first_b = pat[0];
                    let mut reps = 0u64;
                    while i + plen < len
                        && bytes[i] == first_b
                        && bytes[i + plen].is_ascii_graphic()
                    {
                        if &bytes[i..i + plen] != pat {
                            break;
                        }
                        i += plen;
                        reps += 1;
                    }
                    if reps > 0 {
                        let d_lines = total_lines - ck_lines;
                        if d_lines > 0 {
                            let rep1_start = self.line.saturating_add(total_lines);
                            let rep_end = rep1_start
                                .saturating_add(reps.saturating_mul(d_lines))
                                .saturating_sub(1);
                            let d_lf = add_lf_lines - ck_lf_lines;
                            let d_tab = add_tab_lines - ck_tab_lines;
                            if d_lf == d_lines {
                                lf_dep.push_range(rep1_start, rep_end);
                            } else if d_lf > 0 {
                                let mut r = 0u64;
                                while r < reps {
                                    let r_base =
                                        rep1_start.saturating_add(r.saturating_mul(d_lines));
                                    if lf_dep.is_closed(r_base) {
                                        break;
                                    }
                                    let mut m = pat_lf_mask;
                                    while m != 0 {
                                        let bit = u64::from(m.trailing_zeros());
                                        lf_dep.push_line(r_base.saturating_add(bit));
                                        m &= m - 1;
                                    }
                                    r += 1;
                                }
                            }
                            if d_tab == 0 {
                                no_tab_dep.push_range(rep1_start, rep_end);
                            } else if d_tab < d_lines {
                                let mut r = 0u64;
                                while r < reps {
                                    let r_base =
                                        rep1_start.saturating_add(r.saturating_mul(d_lines));
                                    if no_tab_dep.is_closed(r_base) {
                                        break;
                                    }
                                    let mut m = pat_no_tab_mask;
                                    while m != 0 {
                                        let bit = u64::from(m.trailing_zeros());
                                        no_tab_dep.push_line(r_base.saturating_add(bit));
                                        m &= m - 1;
                                    }
                                    r += 1;
                                }
                            }
                            let tail_after_nl = seg_end - last_line_start;
                            total_lines += reps * d_lines;
                            last_line_start = i - tail_after_nl;
                            add_lf_lines += reps * d_lf;
                            add_crlf_lines += reps * (add_crlf_lines - ck_crlf_lines);
                            add_tab_lines += reps * d_tab;
                            let d_rs_lines = add_rs_lines - ck_rs_lines;
                            if d_rs_lines > 0 {
                                add_rs_lines += reps * d_rs_lines;
                                last_rs_line = last_rs_line.saturating_add(reps * d_lines);
                            }
                        } else {
                            last_line_extra_bytes += reps * (last_line_extra_bytes - ck_lleb);
                        }
                        add_rs += reps * (add_rs - ck_rs);
                        add_lew += reps * (add_lew - ck_lew);
                        add_tab += reps * (add_tab - ck_tab);
                        add_crlf += reps * (add_crlf - ck_crlf);
                        add_nbsp += reps * (add_nbsp - ck_nbsp);
                        add_zwsp += reps * (add_zwsp - ck_zwsp);
                        add_rule_rs += reps * (add_rule_rs - ck_rule_rs);
                        add_rule_lew += reps * (add_rule_lew - ck_rule_lew);
                    }
                }
                fired_any = true;
                total_bytes = i;
                trailing_latin_word = next_word;
                continue;
            }
            if !fired_any {
                crate::scan_meter::examined!(i + 1);
                return 0;
            }
            total_bytes = ck_i;
            total_lines = ck_lines;
            last_line_start = ck_lls;
            last_line_extra_bytes = ck_lleb;
            last_b = ck_last;
            add_rule_rs = ck_rule_rs;
            add_lf_lines = ck_lf_lines;
            add_crlf_lines = ck_crlf_lines;
            add_tab_lines = ck_tab_lines;
            add_rs_lines = ck_rs_lines;
            first_rs_line = ck_first_rs_line;
            last_rs_line = ck_last_rs_line;
            line_has_tab = ck_line_has_tab;
            lf_dep.rollback(ck_lf_dep);
            no_tab_dep.rollback(ck_no_tab_dep);
            trailing_latin_word = ck_word;
            break;
        }
        crate::scan_meter::examined!((i + 1).min(len));

        if !fired_any || total_bytes == 0 {
            return 0;
        }

        last_ch = if last_b == 0xFF {
            '\u{00A0}'
        } else {
            char::from(last_b)
        };
        let total_scalars = (total_bytes as u64)
            .saturating_sub(add_nbsp)
            .saturating_sub(add_zwsp.saturating_mul(2));
        let total_graphemes = total_scalars.saturating_sub(add_crlf);
        let line = self.line.saturating_add(total_lines);
        let col = if total_lines > 0 {
            1 + ((total_bytes - last_line_start) as u64).saturating_sub(last_line_extra_bytes)
        } else {
            prev_col.saturating_add(total_scalars)
        };

        let src_rs = source_of(RuleId::REPEATED_SPACES) as usize;
        let src_lew = source_of(RuleId::LINE_END_WHITESPACE) as usize;
        let src_cr = source_of(RuleId::CR) as usize;
        let src_spv = source_of(RuleId::SPACE_VARIANTS) as usize;
        let src_inv = source_of(RuleId::INVISIBLES) as usize;
        let src_pd = source_of(RuleId::PASTE_DEBRIS) as usize;
        if add_rule_rs > 0 {
            self.rule_counts[src_rs] = self.rule_counts[src_rs].saturating_add(add_rule_rs);
        }
        if add_rule_lew > 0 {
            self.rule_counts[src_lew] = self.rule_counts[src_lew].saturating_add(add_rule_lew);
        }
        if add_crlf > 0 {
            self.rule_counts[src_cr] = self.rule_counts[src_cr].saturating_add(add_crlf);
        }
        if add_nbsp > 0 {
            self.rule_counts[src_spv] = self.rule_counts[src_spv].saturating_add(add_nbsp);
        }
        if add_zwsp > 0 {
            self.rule_counts[src_inv] = self.rule_counts[src_inv].saturating_add(add_zwsp);
            self.rule_counts[src_pd] = self.rule_counts[src_pd].saturating_add(add_zwsp);
        }
        let _ = mt.record_bulk(Reason::RepeatedSpaces, add_rs);
        mt.record_bulk_rs_lines(add_rs_lines, first_rs_line, last_rs_line);
        let _ = mt.record_bulk(Reason::LineEndWhitespace, add_lew);
        let _ = mt.record_bulk(Reason::Tab, add_tab);
        let _ = mt.record_bulk(Reason::LineEnding, add_crlf);
        let _ = mt.record_bulk(Reason::SpaceVariant, add_nbsp);
        let _ = mt.record_bulk(Reason::ZeroWidthSpace, add_zwsp);
        self.layout.lf_lines = self.layout.lf_lines.saturating_add(add_lf_lines);
        self.layout.crlf_lines = self.layout.crlf_lines.saturating_add(add_crlf_lines);
        self.layout.tab_lines = self.layout.tab_lines.saturating_add(add_tab_lines);
        self.layout.cur_line_has_tab = line_has_tab;
        self.layout.lf_ranges = lf_dep;
        self.layout.no_tab_ranges = no_tab_dep;

        let trailing_bw = trailing_latin_word.and_then(|(ws, we, w_le, w_te)| {
            (we == total_bytes && we > ws).then_some((
                BoringWord {
                    start: base_dec + ws,
                    last_end: base_dec + we,
                    sg: crate::compiled_skim::SG_LATIN,
                    cjk_ps: 0,
                    cjk_groups_jpn_only: false,
                    cjk_last: 0,
                    failed: false,
                },
                ws,
                we,
                w_le,
                w_te,
            ))
        });
        if trailing_bw.is_none() && open_word.is_some() {
            self.word_a_info = None;
            self.open_wide_tracks[6] = None;
            self.open_wide_any = false;
        }
        self.wide_starts_full = false;

        let slice = &bytes[..total_bytes];
        let tail_target =
            (NON_JOINER_REACH + 1).min(usize::try_from(total_scalars).unwrap_or(usize::MAX));
        let mut tail_start = total_bytes;
        let mut tail_scalars = 0u64;
        while tail_start > 0 && (tail_scalars as usize) < tail_target {
            let mut s = tail_start - 1;
            while s > 0 && (slice[s] & 0xC0) == 0x80 {
                s -= 1;
            }
            crate::scan_meter::examined!(tail_start - s);
            tail_start = s;
            tail_scalars += 1;
        }
        let (mut t_line, mut t_col) = if total_lines > 0 && slice[tail_start..].contains(&b'\n') {
            let lfs_in_tail = slice[tail_start..].iter().filter(|&&b| b == b'\n').count() as u64;
            let tl = line.saturating_sub(lfs_in_tail);
            let tc = if let Some(last_lf) = slice[..tail_start].iter().rposition(|&b| b == b'\n') {
                1 + slice[last_lf + 1..tail_start]
                    .iter()
                    .filter(|&&b| (b & 0xC0) != 0x80)
                    .count() as u64
            } else {
                prev_col.saturating_add(total_scalars.saturating_sub(tail_scalars))
            };
            (tl, tc)
        } else {
            (line, col.saturating_sub(tail_scalars))
        };
        let is_utf8 = self.is_utf8;
        let scale = self.orig_unit_scale;
        let base_orig = self.orig_offset;
        let base_scalar = self.scalars;
        let skipped_scalars = total_scalars.saturating_sub(tail_scalars);
        let mut cur_dec = base_dec + tail_start;
        let mut cur_orig = if is_utf8 {
            base_orig.saturating_add(tail_start as u64)
        } else {
            base_orig.saturating_add(skipped_scalars.saturating_mul(scale))
        };
        let mut cur_sidx = base_scalar.saturating_add(skipped_scalars);
        let mut l3 = [None, None, None];
        let mut l3_len = 0usize;
        if let Some(tail_bytes) = rest.get(tail_start..total_bytes) {
            let mut p = 0usize;
            while let Some((ch, clen)) = crate::compiled_skim::decode_utf8_bmp(tail_bytes, p) {
                crate::scan_meter::examined!(clen);
                p += clen;
                let lo = if is_utf8 { clen as u64 } else { scale };
                self.push_recent(ScalarSnap {
                    scalar: ch,
                    dec_start: cur_dec,
                    dec_end: cur_dec + clen,
                    orig_start: cur_orig,
                    orig_end: cur_orig.saturating_add(lo),
                    scalar_idx: cur_sidx,
                    line: t_line,
                    column: t_col,
                    tag_idx: self.cum_tag_payloads,
                    vs_idx: self.cum_vs_bytes,
                });
                if l3_len < 3 {
                    l3[l3_len] = Some(ch);
                    l3_len += 1;
                } else {
                    l3 = [l3[1], l3[2], Some(ch)];
                }
                cur_dec += clen;
                cur_orig = cur_orig.saturating_add(lo);
                cur_sidx = cur_sidx.saturating_add(1);
                if ch == '\n' {
                    t_line += 1;
                    t_col = 1;
                } else {
                    t_col += 1;
                }
            }
        }
        let ordered_l3 = match l3_len {
            1 => [None, None, l3[0]],
            2 => [None, l3[0], l3[1]],
            _ => l3,
        };
        let tctx = BoringTailCtx {
            last3: ordered_l3,
            prev_before_non_mark: ordered_l3[1],
            last_char: last_ch,
        };
        let new_dec = base_dec + total_bytes;
        let first_ch = crate::compiled_skim::decode_utf8_bmp(rest, 0).map_or(last_ch, |(c, _)| c);
        let first_starts = dispatcher.sync_after_boring_run(
            new_dec,
            &tctx,
            first_ch,
            total_scalars,
            trailing_bw.map(|(bw, ..)| bw),
        );
        debug_assert!(first_starts);
        let new_orig = if is_utf8 {
            base_orig.saturating_add(total_bytes as u64)
        } else {
            base_orig.saturating_add(total_scalars.saturating_mul(scale))
        };
        let new_scalars = base_scalar.saturating_add(total_scalars);
        if let Some((bw, ws, we, w_le, w_te)) = trailing_bw {
            let wbytes = &slice[ws..we];
            let w_sidx_off = (ws as u64).saturating_sub(w_te);
            let w_orig = if is_utf8 {
                base_orig.saturating_add(ws as u64)
            } else {
                base_orig.saturating_add(w_sidx_off.saturating_mul(scale))
            };
            let w_col = 1 + ((ws - last_line_start) as u64).saturating_sub(w_le);
            let (buf_len, too_long) = if wbytes.len() <= WORD_PROBE_BYTES {
                let dst = &mut self.word_bufs[usize::from(PENDING_WORD_SLOT)];
                dst[..wbytes.len()].copy_from_slice(wbytes);
                (wbytes.len(), false)
            } else {
                (0, true)
            };
            let mut start_info = StartInfo::from_snap(ScalarSnap {
                scalar: char::from(wbytes[0]),
                dec_start: base_dec + ws,
                dec_end: base_dec + ws + 1,
                orig_start: w_orig,
                orig_end: w_orig.saturating_add(if is_utf8 { 1 } else { scale }),
                scalar_idx: base_scalar.saturating_add(w_sidx_off),
                line,
                column: w_col,
                tag_idx: self.cum_tag_payloads,
                vs_idx: self.cum_vs_bytes,
            });
            for &wb in wbytes.iter().skip(1).take(SCALARS_CAP - 1) {
                start_info.push_scalar(char::from(wb));
            }
            let end_snap = ScalarSnap {
                scalar: char::from(wbytes[wbytes.len() - 1]),
                dec_start: new_dec - 1,
                dec_end: new_dec,
                orig_start: new_orig.saturating_sub(if is_utf8 { 1 } else { scale }),
                orig_end: new_orig,
                scalar_idx: new_scalars.saturating_sub(1),
                line,
                column: col.saturating_sub(1),
                tag_idx: self.cum_tag_payloads,
                vs_idx: self.cum_vs_bytes,
            };
            self.word_a_info = Some(WordInfo {
                start: start_info,
                end: end_snap,
                slot: PENDING_WORD_SLOT,
                len: buf_len,
                too_long,
            });
            self.open_wide_tracks[6] = Some(OpenWideTrack {
                start: bw.start,
                reason: Reason::MixedScriptWord,
                min_qualifying_start: usize::MAX,
                quiet_nj_end: None,
            });
            self.open_wide_any = true;
        }

        self.dec_offset = new_dec;
        self.orig_offset = new_orig;
        self.scalars = new_scalars;
        self.utf16_units = self.utf16_units.saturating_add(total_scalars);
        self.graphemes = self.graphemes.saturating_add(total_graphemes);
        self.line = line;
        self.column = col;
        self.last_char = Some(last_ch);
        self.last_tail = match l3_len {
            1 => [self.last_tail[1], self.last_tail[2], l3[0]],
            2 => [self.last_tail[2], l3[0], l3[1]],
            3 => l3,
            _ => self.last_tail,
        };
        self.prev_non_mark = Some(last_ch);
        self.prev_non_zwnj = Some(last_ch);
        total_bytes
    }

    /// Fast bulk advance for saturated all-whitespace lines (`"  +\n"` while `pending_outer_ws`
    /// is open and `pow_tally` is saturated for `RepeatedSpaces`, or `"\t\t+\n"` while
    /// `outer-whitespace` is already attached and `main_tally` is saturated for `Tab`).
    /// Always stops with at least one byte left after the final consumed `'\n'`.
    fn try_bulk_blank_ws_lines(
        &mut self,
        rest: &[u8],
        dispatcher: &mut FusedDispatcher<'static>,
    ) -> usize {
        if !dispatcher.is_only_outer_ws_and_blank()
            || self.pending_bom.is_some()
            || self.pending_styled.is_some()
            || self.super_sub_run.is_some()
            || self.dir_mark_run.is_some()
            || self.pending_lead_indent.is_some()
            || !self.pending_zwnj_debris.is_empty()
            || !self.narrow_queue.is_empty()
            || self.narrow_group.is_some()
            || !self.wide_queue.is_empty()
            || self.wide_group.is_some()
            || !self.pending_wide_patches.is_empty()
            || !self.pending_eof_wide.is_empty()
            || !self.zwnj_runs.is_empty()
            || !self.delayed.is_empty()
            || self.word_a_info.is_some()
            || usize::from(self.file_start_info.first_scalars_len) < SCALARS_CAP
        {
            return 0;
        }
        let Some(&b0 @ (b' ' | b'\t')) = rest.first() else {
            return 0;
        };
        let is_tab = b0 == b'\t';
        if is_tab {
            if self.pending_outer_ws.is_some()
                || !self.open_wide_tracks[1].is_some_and(|t| t.is_attached(self.dec_offset))
                || !self
                    .main_tally
                    .as_ref()
                    .is_some_and(|mt| mt.is_saturated_for(Reason::Tab, self.dec_offset))
            {
                return 0;
            }
        } else {
            let Some(pow) = self.pending_outer_ws.as_ref() else {
                return 0;
            };
            if pow.narrow_seen
                || pow.start_dec != 0
                || pow.wide_group.is_none()
                || (pow.collapsed_reasons & Reason::RepeatedSpaces.bit()) == 0
                || (pow.collapsed_reasons & Reason::LineEndWhitespace.bit()) == 0
                || !self.pow_has_items
                || !self
                    .pow_tally
                    .as_ref()
                    .is_some_and(|pt| pt.is_saturated_for(Reason::RepeatedSpaces, self.dec_offset))
            {
                return 0;
            }
        }

        let len = rest.len();
        let mut i = 0usize;
        let mut n_lines = 0u64;
        while i < len {
            let start = i;
            while i < len && rest[i] == b0 {
                i += 1;
            }
            // Require >= 2 identical space/tab bytes, followed by '\n', with at least 1 byte left
            // after '\n' so EOF is always finished by Tier-2.
            if i - start < 2 || i + 1 >= len || rest[i] != b'\n' {
                i = start;
                break;
            }
            i += 1;
            n_lines += 1;
        }
        crate::scan_meter::examined!(i.saturating_add(1).min(len));
        if n_lines == 0 || i == 0 {
            return 0;
        }

        let total_bytes = i;
        let total_u64 = total_bytes as u64;
        let new_dec = self.dec_offset + total_bytes;
        let scale = self.orig_unit_scale;
        let base_orig = self.orig_offset;
        let base_scalar = self.scalars;
        let src_rs = source_of(RuleId::REPEATED_SPACES) as usize;
        let src_lew = source_of(RuleId::LINE_END_WHITESPACE) as usize;
        self.rule_counts[src_rs] = self.rule_counts[src_rs].saturating_add(n_lines);
        self.rule_counts[src_lew] = self.rule_counts[src_lew].saturating_add(n_lines);
        let last_line = self.line.saturating_add(n_lines.saturating_sub(1));
        self.layout.lf_lines = self.layout.lf_lines.saturating_add(n_lines);
        self.layout.lf_ranges.push_range(self.line, last_line);
        if is_tab {
            self.layout.tab_lines = self.layout.tab_lines.saturating_add(n_lines);
            self.layout.cur_line_has_tab = false;
            self.has_any_narrow = true;
            self.last_narrow_push_end = self.last_narrow_push_end.max(new_dec - 1);
            self.record_recent_narrow(
                self.dec_offset,
                new_dec - 1,
                ReviewClass::Layout,
                Reason::Tab,
            );
            if let Some(mt) = self.main_tally.as_mut() {
                let _ = mt.record_bulk(Reason::Tab, n_lines);
            }
        } else {
            if self.layout.cur_line_has_tab {
                self.layout.tab_lines = self.layout.tab_lines.saturating_add(1);
                if n_lines > 1 {
                    self.layout
                        .no_tab_ranges
                        .push_range(self.line.saturating_add(1), last_line);
                }
            } else {
                self.layout.no_tab_ranges.push_range(self.line, last_line);
            }
            self.layout.cur_line_has_tab = false;
            if let Some(pt) = self.pow_tally.as_mut() {
                let _ = pt.record_bulk(Reason::RepeatedSpaces, n_lines);
                pt.record_bulk_rs_lines(n_lines, self.line, last_line);
            }
        }

        // Push up to NON_JOINER_REACH + 1 tail scalars into `recent`.
        let tail_count = (NON_JOINER_REACH + 1).min(total_bytes);
        let tail_start = total_bytes - tail_count;
        let tail_bytes = &rest[tail_start..total_bytes];
        let new_line = self.line.saturating_add(n_lines);
        let lfs_in_tail = tail_bytes.iter().filter(|&&b| b == b'\n').count() as u64;
        let mut t_line = new_line.saturating_sub(lfs_in_tail);
        let mut t_col = if let Some(last_lf) = rest[..tail_start].iter().rposition(|&b| b == b'\n')
        {
            1 + (tail_start - (last_lf + 1)) as u64
        } else {
            self.column.saturating_add(tail_start as u64)
        };
        let mut cur_orig = base_orig.saturating_add((tail_start as u64).saturating_mul(scale));
        let mut cur_sidx = base_scalar.saturating_add(tail_start as u64);
        let mut l3 = [None, None, None];
        let mut l3_len = 0usize;
        for (cur_dec, &b) in (self.dec_offset + tail_start..).zip(tail_bytes.iter()) {
            let ch = char::from(b);
            self.push_recent(ScalarSnap {
                scalar: ch,
                dec_start: cur_dec,
                dec_end: cur_dec + 1,
                orig_start: cur_orig,
                orig_end: cur_orig.saturating_add(scale),
                scalar_idx: cur_sidx,
                line: t_line,
                column: t_col,
                tag_idx: self.cum_tag_payloads,
                vs_idx: self.cum_vs_bytes,
            });
            if l3_len < 3 {
                l3[l3_len] = Some(ch);
                l3_len += 1;
            } else {
                l3 = [l3[1], l3[2], Some(ch)];
            }
            cur_orig = cur_orig.saturating_add(scale);
            cur_sidx = cur_sidx.saturating_add(1);
            if b == b'\n' {
                t_line += 1;
                t_col = 1;
            } else {
                t_col += 1;
            }
        }
        let ordered_l3 = match l3_len {
            1 => [None, None, l3[0]],
            2 => [None, l3[0], l3[1]],
            _ => l3,
        };
        let tctx = BoringTailCtx {
            last3: ordered_l3,
            prev_before_non_mark: ordered_l3[1],
            last_char: '\n',
        };
        dispatcher.sync_offset_and_ctx(new_dec, &tctx);

        self.dec_offset = new_dec;
        self.orig_offset = base_orig.saturating_add(total_u64.saturating_mul(scale));
        self.scalars = base_scalar.saturating_add(total_u64);
        self.utf16_units = self.utf16_units.saturating_add(total_u64);
        self.graphemes = self.graphemes.saturating_add(total_u64);
        self.line = new_line;
        self.column = 1;
        self.outer_ws_only_lf = false;
        self.outer_ws_only_crlf = false;
        self.outer_ws_len = self.outer_ws_len.saturating_add(total_bytes);
        self.last_char = Some('\n');
        self.last_tail = match l3_len {
            1 => [self.last_tail[1], self.last_tail[2], l3[0]],
            2 => [self.last_tail[2], l3[0], l3[1]],
            3 => l3,
            _ => self.last_tail,
        };
        self.prev_non_mark = Some('\n');
        self.prev_non_zwnj = Some('\n');
        self.wide_starts_full = false;
        total_bytes
    }

    fn materialize_pending_boring_word(&mut self) -> Option<BoringWord> {
        let pending = self.pending_boring_word.take()?;
        self.word_a_info = Some(WordInfo {
            start: pending.start_info,
            end: pending.last_letter_snap,
            slot: PENDING_WORD_SLOT,
            len: pending.len,
            too_long: pending.too_long,
        });
        Some(pending.word)
    }

    fn flush_pending_boring_word_for_tier2(&mut self, dispatcher: &mut FusedDispatcher<'static>) {
        if let Some(bw) = self.materialize_pending_boring_word()
            && let Some(last_char) = self.last_char
        {
            let tail_ctx = BoringTailCtx {
                last3: self.last_tail,
                prev_before_non_mark: None,
                last_char,
            };
            let _ = dispatcher.sync_after_boring_run(
                self.dec_offset,
                &tail_ctx,
                last_char,
                1,
                Some(bw),
            );
            self.open_wide_tracks[6] = Some(OpenWideTrack {
                start: bw.start,
                reason: Reason::MixedScriptWord,
                min_qualifying_start: usize::MAX,
                quiet_nj_end: None,
            });
            self.open_wide_any = true;
            self.wide_starts_full = false;
        }
    }

    #[inline]
    fn push_recent(&mut self, snap: ScalarSnap) {
        let idx = (self.recent_head + self.recent_len) % RECENT_SNAPS;
        if self.recent_len < RECENT_SNAPS {
            self.recent[idx] = snap;
            self.recent_len += 1;
        } else {
            self.recent[self.recent_head] = snap;
            self.recent_head = (self.recent_head + 1) % RECENT_SNAPS;
        }
    }

    fn prev_non_zwnj_is_virama(&self) -> bool {
        self.prev_non_zwnj
            .is_some_and(|scalar| matchers::context::is_virama(self.edition, scalar))
    }

    fn current_zwnj_left(&self) -> (Option<bool>, u8) {
        let mut dist = 0u8;
        // The newest slot in `self.recent` holds the U+200C just pushed in this step; walk up to
        // `NON_JOINER_REACH + 1` earlier entries strictly before it.
        let max_back = self.recent_len.min(NON_JOINER_REACH + 2);
        for back in 2..=max_back {
            let scalar =
                self.recent[(self.recent_head + self.recent_len - back) % RECENT_SNAPS].scalar;
            let kind = self.zwnj_side_kind(scalar, ScalarFacts::of(self.edition, scalar));
            match kind {
                ZwnjSideKind::ArabicLetter => return (Some(true), dist),
                ZwnjSideKind::OtherLetter => return (Some(false), dist),
                ZwnjSideKind::Passed => dist = dist.saturating_add(1),
                ZwnjSideKind::Blocker => return (None, dist),
            }
        }
        (None, dist)
    }

    /// The recent snapshot whose `key` is `target`, by binary search: the ring holds consecutive
    /// scalars in order, so `key` increases from its oldest entry to its newest.
    #[inline]
    fn find_recent(&self, target: usize, key: impl Fn(&ScalarSnap) -> usize) -> Option<ScalarSnap> {
        let at = |off: usize| &self.recent[(self.recent_head + off) % RECENT_SNAPS];
        let newest = at(self.recent_len.checked_sub(1)?);
        if key(newest) == target {
            return Some(*newest);
        }
        if key(newest) < target || target < key(at(0)) {
            return None;
        }
        let (mut lo, mut hi) = (0, self.recent_len - 1);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if key(at(mid)) < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let found = at(lo);
        (key(found) == target).then_some(*found)
    }

    fn find_snap_start(&mut self, dec_start: usize) -> Option<ScalarSnap> {
        self.find_recent(dec_start, |s| s.dec_start).or_else(|| {
            self.delayed
                .find_start(dec_start, self.is_utf8, self.orig_unit_scale)
        })
    }

    fn find_snap_end(&mut self, dec_end: usize) -> Option<ScalarSnap> {
        self.find_recent(dec_end, |s| s.dec_end).or_else(|| {
            self.delayed
                .find_end(dec_end, self.is_utf8, self.orig_unit_scale)
        })
    }

    fn zwnj_side_kind(&self, scalar: char, facts: ScalarFacts) -> ZwnjSideKind {
        let unicode = self.edition.unicode();
        if facts.major_category() == MajorCategory::Letter {
            let is_arabic = self.arabic_raw.is_some_and(|arabic| {
                unicode
                    .script_extensions(scalar)
                    .is_some_and(|scripts| scripts.iter().any(|sc| sc.index() == arabic))
            });
            if is_arabic {
                ZwnjSideKind::ArabicLetter
            } else {
                ZwnjSideKind::OtherLetter
            }
        } else if facts.is_mark()
            || facts.classes.contains(Class::Format)
            || facts.classes.contains(Class::WhiteSpace)
            || facts.major_category() == MajorCategory::Punctuation
        {
            ZwnjSideKind::Passed
        } else {
            ZwnjSideKind::Blocker
        }
    }

    fn update_wide_starts_after_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        snap: ScalarSnap,
        tag_ascii: Option<u8>,
        prev: &OpenWideStarts,
        post: &OpenWideStarts,
    ) {
        if self.wide_starts_full && prev == post {
            if self.repeated_spaces_all_ascii_indent && !matches!(scalar, ' ' | '\t') {
                self.repeated_spaces_all_ascii_indent = false;
            }
            return;
        }
        let mut all_full = true;
        if prev.outer_ws != post.outer_ws {
            self.outer_ws_start = post.outer_ws.map(|s| {
                if s == snap.dec_start {
                    StartInfo::from_snap(snap)
                } else {
                    self.find_snap_start(s)
                        .map_or(StartInfo::EMPTY, StartInfo::from_snap)
                }
            });
            all_full &= self.outer_ws_start.is_none();
        } else if let Some(info) = &mut self.outer_ws_start
            && usize::from(info.first_scalars_len) < SCALARS_CAP
        {
            info.push_scalar(scalar);
            all_full = false;
        }

        if prev.line_end_ws != post.line_end_ws {
            self.line_end_ws_start = post.line_end_ws.map(|_| StartInfo::from_snap(snap));
            all_full &= self.line_end_ws_start.is_none();
        } else if let Some(info) = &mut self.line_end_ws_start
            && usize::from(info.first_scalars_len) < SCALARS_CAP
        {
            info.push_scalar(scalar);
            all_full = false;
        }

        if prev.repeated_spaces.map(|(s, _)| s) != post.repeated_spaces.map(|(s, _)| s) {
            self.repeated_spaces_start = post.repeated_spaces.map(|_| StartInfo::from_snap(snap));
            self.repeated_spaces_all_ascii_indent =
                post.repeated_spaces.is_some() && matches!(scalar, ' ' | '\t');
            all_full &= self.repeated_spaces_start.is_none();
        } else if let Some(info) = &mut self.repeated_spaces_start {
            if usize::from(info.first_scalars_len) < SCALARS_CAP {
                info.push_scalar(scalar);
                all_full = false;
            }
            if !matches!(scalar, ' ' | '\t') {
                self.repeated_spaces_all_ascii_indent = false;
            }
        }

        if prev.detached_marks != post.detached_marks {
            self.detached_marks_start = post.detached_marks.map(|_| StartInfo::from_snap(snap));
            all_full &= self.detached_marks_start.is_none();
        } else if let Some(info) = &mut self.detached_marks_start
            && usize::from(info.first_scalars_len) < SCALARS_CAP
        {
            info.push_scalar(scalar);
            all_full = false;
        }

        if prev.excessive_marks.map(|(s, _)| s) != post.excessive_marks.map(|(s, _)| s) {
            self.excessive_marks_start = post.excessive_marks.map(|_| StartInfo::from_snap(snap));
            all_full &= self.excessive_marks_start.is_none();
        } else if let Some(info) = &mut self.excessive_marks_start
            && usize::from(info.first_scalars_len) < SCALARS_CAP
        {
            info.push_scalar(scalar);
            all_full = false;
        }

        if prev.non_nfc != post.non_nfc {
            self.non_nfc_start = post.non_nfc.map(|s| {
                if s == snap.dec_start {
                    StartInfo::from_snap(snap)
                } else if let Some(prev_snap) = self.find_snap_start(s) {
                    let mut info = StartInfo::from_snap(prev_snap);
                    info.push_scalar(scalar);
                    info
                } else {
                    StartInfo::from_snap(snap)
                }
            });
            all_full &= self.non_nfc_start.is_none();
        } else if let Some(info) = &mut self.non_nfc_start
            && usize::from(info.first_scalars_len) < SCALARS_CAP
        {
            info.push_scalar(scalar);
            all_full = false;
        }

        if prev.tag_payload_start != post.tag_payload_start {
            self.tag_payload_start = post.tag_payload_start.map(|_| {
                let mut tp = TagPrefix::new(snap.tag_idx);
                if let Some(a) = tag_ascii {
                    tp.push(a);
                }
                (StartInfo::from_snap(snap), tp)
            });
            if self.tag_payload_start.is_some() {
                all_full = false;
            }
        } else if let Some((info, tp)) = &mut self.tag_payload_start {
            info.push_scalar(scalar);
            if let Some(a) = tag_ascii {
                tp.push(a);
            }
            all_full = false;
        }

        if prev.emoji_cluster_start != post.emoji_cluster_start {
            self.emoji_cluster_start = post.emoji_cluster_start.map(|_| StartInfo::from_snap(snap));
            all_full &= self.emoji_cluster_start.is_none();
        } else if let Some(info) = &mut self.emoji_cluster_start
            && usize::from(info.first_scalars_len) < SCALARS_CAP
        {
            info.push_scalar(scalar);
            all_full = false;
        }

        if !prev.mixed_script_has_fork
            && !post.mixed_script_has_fork
            && prev.mixed_script_word.is_none()
            && post.mixed_script_word.is_none()
        {
            self.wide_starts_full = all_full;
            return;
        }

        let mut buf_tmp = [0u8; 4];
        let mut enc_len = 0usize;
        let word_bufs = &mut self.word_bufs;
        let ensure_enc = |enc_len: &mut usize, buf_tmp: &mut [u8; 4]| -> usize {
            if *enc_len == 0 {
                *enc_len = scalar.encode_utf8(buf_tmp).len();
            }
            *enc_len
        };
        let update_word_buf = |bufs: &mut [[u8; WORD_PROBE_BYTES]; 4],
                               info: &mut WordInfo,
                               is_end_snap: bool,
                               enc_len: &mut usize,
                               buf_tmp: &mut [u8; 4]| {
            if usize::from(info.start.first_scalars_len) < SCALARS_CAP {
                info.start.push_scalar(scalar);
            }
            if is_end_snap {
                info.end = snap;
            }
            if !info.too_long {
                let n = ensure_enc(enc_len, buf_tmp);
                if info.len + n <= WORD_PROBE_BYTES {
                    let b = &mut bufs[usize::from(info.slot)];
                    if let Some(dst) = b.get_mut(info.len..info.len + n) {
                        dst.copy_from_slice(&buf_tmp[..n]);
                    }
                    info.len += n;
                } else {
                    info.too_long = true;
                }
            }
        };
        let free_slot = |excl1: Option<u8>, excl2: Option<u8>| -> u8 {
            for cand in 0u8..4 {
                if excl1 != Some(cand) && excl2 != Some(cand) {
                    return cand;
                }
            }
            0
        };
        let new_word_info = |slot: u8,
                             bufs: &mut [[u8; WORD_PROBE_BYTES]; 4],
                             enc_len: &mut usize,
                             buf_tmp: &mut [u8; 4]|
         -> WordInfo {
            let n = ensure_enc(enc_len, buf_tmp);
            let too_long = n > WORD_PROBE_BYTES;
            if !too_long {
                bufs[usize::from(slot)][..n].copy_from_slice(&buf_tmp[..n]);
            }
            WordInfo {
                start: StartInfo::from_snap(snap),
                end: snap,
                slot,
                len: n,
                too_long,
            }
        };

        if !prev.mixed_script_has_fork && post.mixed_script_has_fork {
            all_full = false;
            self.word_b_prev_info = self.word_a_info.map(|wa| {
                let dst_slot = free_slot(Some(wa.slot), self.word_b_info.map(|w| w.slot));
                let copy_len = wa.len.min(WORD_PROBE_BYTES);
                if copy_len > 0 && dst_slot != wa.slot {
                    let (src_s, dst_s) = (usize::from(wa.slot), usize::from(dst_slot));
                    let mut tmp = [0u8; WORD_PROBE_BYTES];
                    tmp[..copy_len].copy_from_slice(&word_bufs[src_s][..copy_len]);
                    word_bufs[dst_s][..copy_len].copy_from_slice(&tmp[..copy_len]);
                }
                WordInfo {
                    slot: dst_slot,
                    ..wa
                }
            });
            if let Some(wa) = &mut self.word_a_info {
                let is_end = post
                    .mixed_script_fork
                    .is_some_and(|[a, _]| a.1 == snap.dec_end);
                update_word_buf(word_bufs, wa, is_end, &mut enc_len, &mut buf_tmp);
            }
            let b_slot = free_slot(
                self.word_a_info.map(|w| w.slot),
                self.word_b_prev_info.map(|w| w.slot),
            );
            self.word_b_info = Some(new_word_info(b_slot, word_bufs, &mut enc_len, &mut buf_tmp));
        } else if prev.mixed_script_has_fork && post.mixed_script_has_fork {
            all_full = false;
            if let Some(wa) = &mut self.word_a_info {
                let is_end = post
                    .mixed_script_fork
                    .is_some_and(|[a, _]| a.1 == snap.dec_end);
                update_word_buf(word_bufs, wa, is_end, &mut enc_len, &mut buf_tmp);
            }
            if let (Some([_, pb]), Some([_, nb])) = (prev.mixed_script_fork, post.mixed_script_fork)
            {
                if nb.0 != pb.0 {
                    let b_slot = free_slot(
                        self.word_a_info.map(|w| w.slot),
                        self.word_b_prev_info.map(|w| w.slot),
                    );
                    self.word_b_info =
                        Some(new_word_info(b_slot, word_bufs, &mut enc_len, &mut buf_tmp));
                } else if let Some(wb) = &mut self.word_b_info {
                    update_word_buf(
                        word_bufs,
                        wb,
                        nb.1 == snap.dec_end,
                        &mut enc_len,
                        &mut buf_tmp,
                    );
                }
            }
        } else if prev.mixed_script_has_fork && !post.mixed_script_has_fork {
            all_full = false;
            self.word_b_prev_info = None;
            if let Some((ws, we)) = post.mixed_script_word {
                let match_a = self
                    .word_a_info
                    .as_ref()
                    .is_some_and(|w| w.start.dec_start == ws);
                if match_a {
                    self.word_b_info = None;
                    if let Some(wa) = &mut self.word_a_info {
                        update_word_buf(
                            word_bufs,
                            wa,
                            we == snap.dec_end,
                            &mut enc_len,
                            &mut buf_tmp,
                        );
                    }
                } else {
                    self.word_a_info = self.word_b_info.take();
                    if let Some(wa) = &mut self.word_a_info {
                        update_word_buf(
                            word_bufs,
                            wa,
                            we == snap.dec_end,
                            &mut enc_len,
                            &mut buf_tmp,
                        );
                    }
                }
            } else {
                self.word_a_info = None;
                self.word_b_info = None;
            }
        } else if let Some((ws, we)) = post.mixed_script_word {
            self.word_b_prev_info = None;
            if prev.mixed_script_word.map(|w| w.0) != Some(ws) {
                self.word_a_info = Some(new_word_info(0, word_bufs, &mut enc_len, &mut buf_tmp));
                all_full = false;
            } else if let Some(wa) = &mut self.word_a_info {
                let is_end = we == snap.dec_end
                    && (facts.major_category() == MajorCategory::Letter
                        || facts.is_mark()
                        || crate::matchers::joins_word(self.edition, scalar));
                update_word_buf(word_bufs, wa, is_end, &mut enc_len, &mut buf_tmp);
                if !wa.too_long || usize::from(wa.start.first_scalars_len) < SCALARS_CAP {
                    all_full = false;
                }
            }
        } else {
            self.word_a_info = None;
            self.word_b_info = None;
            self.word_b_prev_info = None;
        }
        self.wide_starts_full = all_full;
    }

    fn record_recent_narrow(
        &mut self,
        start: usize,
        end: usize,
        class: ReviewClass,
        reason: Reason,
    ) {
        let cap = self.recent_narrow_locs.len();
        self.recent_narrow_max = (
            self.recent_narrow_max.0.max(start),
            self.recent_narrow_max.1.max(end),
        );
        let idx = (self.recent_narrow_head + self.recent_narrow_len) % cap;
        if self.recent_narrow_len < cap {
            self.recent_narrow_locs[idx] = (start, end, class, reason);
            self.recent_narrow_len += 1;
        } else {
            self.recent_narrow_locs[self.recent_narrow_head] = (start, end, class, reason);
            self.recent_narrow_head = (self.recent_narrow_head + 1) % cap;
        }
    }

    fn note_narrow_on_open_tracks(&mut self, loc: &StreamLoc) {
        if self.open_wide_any {
            for tr in self.open_wide_tracks.iter_mut().flatten() {
                tr.note_narrow(loc);
            }
        }
        if let Some(tr) = &mut self.word_b_prev_track {
            tr.note_narrow(loc);
        }
    }

    fn refresh_open_wide_tracks(&mut self, prev: &OpenWideStarts, post: &OpenWideStarts) {
        let post_word_a_start = post
            .mixed_script_word
            .map(|(s, _)| s)
            .or_else(|| post.mixed_script_fork.map(|[a, _]| a.0));
        if prev.line_end_ws == post.line_end_ws
            && prev.outer_ws == post.outer_ws
            && prev.repeated_spaces.map(|(s, _)| s) == post.repeated_spaces.map(|(s, _)| s)
            && prev.detached_marks == post.detached_marks
            && prev.excessive_marks.map(|(s, _)| s) == post.excessive_marks.map(|(s, _)| s)
            && prev.non_nfc == post.non_nfc
            && prev.mixed_script_word.map(|(s, _)| s) == post.mixed_script_word.map(|(s, _)| s)
            && prev.mixed_script_fork == post.mixed_script_fork
            && prev.mixed_script_has_fork == post.mixed_script_has_fork
            && self.open_wide_tracks[6].map(|tr| tr.start) == post_word_a_start
        {
            return;
        }
        let cap = self.recent_narrow_locs.len();
        let recent_head = self.recent_narrow_head;
        let recent_len = self.recent_narrow_len;
        let recent = &self.recent_narrow_locs;
        let (recent_max_start, recent_max_end) = self.recent_narrow_max;
        let seed_track = |s: usize, reason: Reason| -> OpenWideTrack {
            let mut tr = OpenWideTrack {
                start: s,
                reason,
                min_qualifying_start: usize::MAX,
                quiet_nj_end: None,
            };
            // A location that starts before `s` and ends by it changes nothing in the track.
            if recent_max_start < s && recent_max_end <= s {
                return tr;
            }
            for off in 0..recent_len {
                let (ns, ne, nclass, nreason) = recent[(recent_head + off) % cap];
                tr.note_narrow_raw(ns, ne, nclass, nreason);
            }
            tr
        };
        if !prev.mixed_script_has_fork && post.mixed_script_has_fork {
            self.word_b_prev_track = self.open_wide_tracks[6];
        } else if !post.mixed_script_has_fork {
            self.word_b_prev_track = None;
        }
        let mut set_slot = |idx: usize, start: Option<usize>, reason: Reason| {
            let Some(slot) = self.open_wide_tracks.get_mut(idx) else {
                return;
            };
            match (slot.as_ref().map(|tr| tr.start), start) {
                (Some(open), Some(s)) if open == s => {}
                (_, Some(s)) => *slot = Some(seed_track(s, reason)),
                (Some(_), None) => *slot = None,
                (None, None) => {}
            }
        };
        set_slot(0, post.line_end_ws, Reason::LineEndWhitespace);
        set_slot(1, post.outer_ws, Reason::OuterWhitespace);
        set_slot(
            2,
            post.repeated_spaces.map(|(s, _)| s),
            Reason::RepeatedSpaces,
        );
        set_slot(3, post.detached_marks, Reason::DetachedMark);
        set_slot(
            4,
            post.excessive_marks.map(|(s, _)| s),
            Reason::ExcessiveMarks,
        );
        set_slot(5, post.non_nfc, Reason::NotNfc);
        let word_a_start = post
            .mixed_script_word
            .map(|(s, _)| s)
            .or_else(|| post.mixed_script_fork.map(|[a, _]| a.0));
        let word_b_start = post.mixed_script_fork.map(|[_, b]| b.0);
        set_slot(6, word_a_start, Reason::MixedScriptWord);
        set_slot(7, word_b_start, Reason::MixedScriptWord);
        self.open_wide_any =
            self.open_wide_tracks.iter().any(Option::is_some) || self.word_b_prev_track.is_some();
    }

    #[inline]
    fn leading_bom_reason(&self, is_shebang: bool) -> Reason {
        if is_shebang {
            Reason::BomBeforeShebang
        } else {
            match self.medium {
                Medium::File => Reason::FileSignature,
                Medium::String => Reason::Invisible,
            }
        }
    }

    fn is_non_cjk_letter_or_decimal_digit(&self, scalar: char, facts: ScalarFacts) -> bool {
        let unicode = self.edition.unicode();
        if facts.major_category() == MajorCategory::Letter {
            let is_cjk = unicode.letter_scripts(scalar).is_some_and(|scripts| {
                !scripts.is_empty() && scripts.is_subset_of(self.cjk_scripts)
            });
            !is_cjk
        } else {
            // Nd is a Number category, so only a number needs the full category.
            facts.major_category() == MajorCategory::Number
                && unicode.general_category(scalar) == Some(GeneralCategory::Nd)
        }
    }

    fn scalar_reason_immediate(
        &self,
        scalar: char,
        facts: ScalarFacts,
        dec_start: usize,
    ) -> Option<Reason> {
        Some(match scalar {
            '\u{202D}' | '\u{202E}' => Reason::DirectionOverride,
            '\u{202A}' | '\u{202B}' => Reason::DirectionEmbedding,
            '\u{2066}'..='\u{2068}' => Reason::DirectionIsolate,
            '\u{202C}' | '\u{2069}' => Reason::DirectionTerminator,
            '\t' => Reason::Tab,
            '\r' => Reason::LoneCarriageReturn,
            '\u{1B}' => Reason::Escape,
            '\u{2800}' => Reason::BlankSubstitute,
            '\u{FFFC}' => Reason::ObjectPlaceholder,
            '\u{FFFD}' => Reason::ReplacementCharacter,
            '\u{FEFF}' if dec_start == 0 => self.leading_bom_reason(self.leading_bom_is_shebang),
            '\u{FEFF}' => Reason::ByteOrderMarkInText,
            '\u{0080}'..='\u{009F}' => Reason::C1Control,
            _ if scalar != '\n' && facts.classes.contains(Class::Control) => Reason::Control,
            _ => return None,
        })
    }

    fn handle_scan_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        snap: ScalarSnap,
        vs_b: Option<u8>,
        compatibility_note: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if scalar == '\r'
            || scalar == '\u{2800}'
            || is_direction_mark(scalar)
            || (snap.dec_start == 0 && scalar == '\u{FEFF}')
            || (scalar == '\t' && self.pending_lead_indent.is_some())
        {
            return Ok(());
        }
        let reason = if let Some(r) = self.scalar_reason_immediate(scalar, facts, snap.dec_start) {
            r
        } else if compatibility_note {
            Reason::Typography
        } else {
            return Ok(());
        };
        if reason == Reason::Tab {
            self.layout.cur_line_has_tab = true;
        }
        let mut loc_extra: Option<LocExtra> = None;
        if let Some(b) = vs_b {
            let mut vp = VsBytesPrefix::new(snap.vs_idx);
            vp.push(b);
            loc_extra = Some(LocExtra {
                tags: None,
                vs_bytes: Some(vp),
                word: None,
            });
        }
        let f = self.make_narrow_finding(
            snap.dec_start,
            snap.dec_end,
            snap.orig_start,
            snap.orig_end,
            snap.line,
            snap.column,
            SCAN,
            reason,
            ScalarPrefix::single(snap.scalar_idx, scalar),
            loc_extra,
            acct,
        )?;
        self.push_narrow_finding(f, acct)
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_rule_event(
        &mut self,
        rule: RuleId,
        dec_start: usize,
        dec_end: usize,
        kind: MatchKind,
        prev_non_mark: Option<char>,
        trigger_scalar: Option<char>,
        eof: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let source = source_of(rule);
        if (source as usize) < RULES.len() {
            self.rule_counts[source as usize] = self.rule_counts[source as usize].saturating_add(1);
        }

        // Line-leading pure ASCII indentation (2+ U+0020/U+0009 starting at column 1, followed by
        // non-whitespace, non-line-break content) is layout, not a `repeated-spaces` review
        // location. The raw `repeated-spaces` rule match count above is unchanged.
        if rule == RuleId::REPEATED_SPACES
            && !eof
            && let Some(next_ch) = trigger_scalar
            && !crate::matchers::context::is_line_break(next_ch)
            && self.repeated_spaces_all_ascii_indent
            && self
                .repeated_spaces_start
                .as_ref()
                .is_some_and(|si| si.column == 1)
        {
            self.repeated_spaces_start = None;
            self.repeated_spaces_all_ascii_indent = false;
            self.open_wide_tracks[2] = None;
            return Ok(());
        }

        // The next event of a run of one rule on copies of one scalar makes its finding from the
        // previous one's, as the standard classification below would.
        if let Some(f) = self
            .event_run_tail
            .and_then(|tail| tail.next(rule, kind, dec_start, dec_end))
        {
            self.event_run_tail = Some(EventRunTail {
                rule,
                kind,
                finding: f,
            });
            return self.push_narrow_finding(f, acct);
        }

        // Suppress final LF / CRLF from OUTER_WHITESPACE (after counting raw rule match!).
        if rule == RuleId::OUTER_WHITESPACE && eof && dec_end == self.dec_offset {
            let is_final_eol = (self.outer_ws_len == 1 && self.outer_ws_only_lf)
                || (self.outer_ws_len == 2 && self.outer_ws_only_crlf);
            if is_final_eol {
                return Ok(());
            }
        }

        // Wide rules (plus detached-marks, excessive-marks, non-nfc whose Reason::is_wide() is true).
        if wide_rule(rule)
            || matches!(
                rule,
                RuleId::DETACHED_MARKS | RuleId::EXCESSIVE_MARKS | RuleId::NON_NFC
            )
        {
            return self.handle_wide_event(rule, source, dec_start, dec_end, eof, acct);
        }

        // Leading U+FEFF matched by INVISIBLES or PASTE_DEBRIS at 0..3.
        if dec_start == 0
            && dec_end == 3
            && let Some(bom) = &mut self.pending_bom
        {
            bom.rules |= source_bit(source);
            return Ok(());
        }

        // Direction marks matched by DIRECTION_MARKS or PASTE_DEBRIS.
        if matches!(kind, MatchKind::Scalar { scalar, .. } if is_direction_mark(scalar)) {
            if let Some(run) = &self.dir_mark_run
                && dec_start >= run.run_start_dec
                && dec_start < run.run_end_dec
            {
                if let Some(entry) = self
                    .dir_mark_head
                    .iter_mut()
                    .find(|e| e.dec_start == dec_start)
                {
                    entry.extra_rules |= source_bit(source);
                }
                return Ok(());
            }
            let reason = match self.last_dir_run {
                Some((s, e, r)) if dec_start >= s && dec_start < e => r,
                _ => Reason::DirectionMark,
            };
            let Some(s_snap) = self.find_snap_start(dec_start) else {
                return Err(Exhaustion::Internal);
            };
            let f = StreamFinding::from_single(
                dec_start,
                dec_end,
                s_snap.orig_start,
                s_snap.orig_end,
                s_snap.line,
                s_snap.column,
                source,
                reason,
                s_snap.scalar_idx,
                s_snap.scalar,
            )?;
            return self.push_narrow_finding(f, acct);
        }

        // PASTE_DEBRIS on U+200C needs `non_joiner_in_arabic` / `non_joiner_after_virama`.
        if rule == RuleId::PASTE_DEBRIS
            && matches!(
                kind,
                MatchKind::Scalar {
                    scalar: '\u{200C}',
                    ..
                }
            )
        {
            let Some(s_snap) = self.find_snap_start(dec_start) else {
                return Err(Exhaustion::Internal);
            };
            let resolved = if self.pending_zwnj_debris.is_empty() {
                self.resolve_zwnj_debris_at(dec_start, eof)
            } else {
                None
            };
            let f = StreamFinding::from_single(
                dec_start,
                dec_end,
                s_snap.orig_start,
                s_snap.orig_end,
                s_snap.line,
                s_snap.column,
                source,
                match resolved {
                    Some(true) => Reason::BoundaryNonJoiner,
                    _ => Reason::Joiner,
                },
                s_snap.scalar_idx,
                '\u{200C}',
            )?;
            if resolved.is_some() {
                return self.push_narrow_finding(f, acct);
            }
            acct.push_tracked_deque(
                &mut self.pending_zwnj_debris,
                &mut self.pending_zwnj_debris_cap,
                f,
            )?;
            return self.drain_pending_zwnj_debris(eof, acct);
        }

        // STYLED_ALPHANUMERICS ordinary typography vs lookalike warning.
        if rule == RuleId::STYLED_ALPHANUMERICS
            && let MatchKind::StyledCompatibility { scalar, tag } = kind
        {
            let Some(s_snap) = self.find_snap_start(dec_start) else {
                return Err(Exhaustion::Internal);
            };
            let unicode = self.edition.unicode();
            let base_f = StreamFinding::from_single(
                dec_start,
                dec_end,
                s_snap.orig_start,
                s_snap.orig_end,
                s_snap.line,
                s_snap.column,
                source,
                Reason::StyledLetter,
                s_snap.scalar_idx,
                scalar,
            )?;
            match unicode.major_category(scalar) {
                MajorCategory::Number => match tag {
                    DecompositionTag::Super | DecompositionTag::Sub => {
                        let mut f = base_f;
                        f.reason = Reason::Typography;
                        return self.push_narrow_finding(f, acct);
                    }
                    DecompositionTag::Compat => match unicode.general_category(scalar) {
                        Some(GeneralCategory::Nl) => {
                            let mut f = base_f;
                            f.reason = Reason::Typography;
                            return self.push_narrow_finding(f, acct);
                        }
                        Some(GeneralCategory::No) => {
                            let is_nc_ld = prev_non_mark.is_some_and(|p| {
                                self.is_non_cjk_letter_or_decimal_digit(
                                    p,
                                    ScalarFacts::of(self.edition, p),
                                )
                            });
                            if is_nc_ld {
                                return self.push_narrow_finding(base_f, acct);
                            }
                            if eof {
                                let mut f = base_f;
                                f.reason = Reason::Typography;
                                return self.push_narrow_finding(f, acct);
                            }
                            self.pending_styled = Some(PendingStyled {
                                finding: base_f,
                                non_cjk_or_digit: true,
                            });
                            return Ok(());
                        }
                        _ => return self.push_narrow_finding(base_f, acct),
                    },
                    DecompositionTag::Circle => {
                        let is_nc_ld = prev_non_mark.is_some_and(|p| {
                            self.is_non_cjk_letter_or_decimal_digit(
                                p,
                                ScalarFacts::of(self.edition, p),
                            )
                        });
                        if is_nc_ld {
                            return self.push_narrow_finding(base_f, acct);
                        }
                        if eof {
                            let mut f = base_f;
                            f.reason = Reason::Typography;
                            return self.push_narrow_finding(f, acct);
                        }
                        self.pending_styled = Some(PendingStyled {
                            finding: base_f,
                            non_cjk_or_digit: true,
                        });
                        return Ok(());
                    }
                    _ => return self.push_narrow_finding(base_f, acct),
                },
                MajorCategory::Letter | MajorCategory::Symbol => {
                    if unicode.major_category(scalar) == MajorCategory::Letter
                        && matches!(tag, DecompositionTag::Super | DecompositionTag::Sub)
                    {
                        self.push_super_sub_letter(base_f, prev_non_mark, acct)?;
                        if eof {
                            self.flush_super_sub_run(None, acct)?;
                        }
                        return Ok(());
                    }
                    let is_letter = prev_non_mark.is_some_and(|p| {
                        self.edition.unicode().major_category(p) == MajorCategory::Letter
                    });
                    if is_letter {
                        return self.push_narrow_finding(base_f, acct);
                    }
                    if eof {
                        let mut f = base_f;
                        f.reason = Reason::Typography;
                        return self.push_narrow_finding(f, acct);
                    }
                    self.pending_styled = Some(PendingStyled {
                        finding: base_f,
                        non_cjk_or_digit: false,
                    });
                    return Ok(());
                }
                _ => return self.push_narrow_finding(base_f, acct),
            }
        }

        // Standard narrow event classification: single-scalar matches take their scalar_reason
        // first (matching `Classifier::rule_reason`'s coupling contract so e.g. `invisibles`
        // matching U+202E classifies as `DirectionOverride`, never adding `Invisible` secondary).
        let reason = if let MatchKind::Scalar { scalar, .. } = kind
            && dec_end - dec_start == scalar.len_utf8()
            && let Some(r) = self.scalar_reason_immediate(
                scalar,
                ScalarFacts::of(self.edition, scalar),
                dec_start,
            ) {
            r
        } else {
            match rule {
                RuleId::TAG_PAYLOADS => Reason::TagPayload,
                RuleId::EMOJI => Reason::Emoji,
                RuleId::BIDI_CONTROLS => Reason::DirectionOverride,
                RuleId::DIRECTION_MARKS => Reason::DirectionMark,
                RuleId::OBJECT_REPLACEMENTS => Reason::ObjectPlaceholder,
                RuleId::REPLACEMENT_CHARACTERS => Reason::ReplacementCharacter,
                RuleId::BLANK_SUBSTITUTES => Reason::BlankSubstitute,
                RuleId::INVISIBLES | RuleId::PASTE_DEBRIS => match kind {
                    MatchKind::Scalar {
                        scalar: '\u{00AD}', ..
                    } => Reason::SoftHyphen,
                    MatchKind::Scalar { scalar, classes } => invisible_reason(scalar, classes),
                    MatchKind::RepeatedWordBreak { .. } => Reason::ZeroWidthSpace,
                    MatchKind::MarkAfterJoiner { .. } => Reason::Joiner,
                    k if k.is_unresolved_spelling() => Reason::UnresolvedSpelling,
                    _ => Reason::TagPayload,
                },
                RuleId::PRIVATE_USE => Reason::PrivateUse,
                RuleId::UNASSIGNED => Reason::Unassigned,
                RuleId::CR => match kind {
                    MatchKind::CrLf => Reason::LineEnding,
                    _ => Reason::LoneCarriageReturn,
                },
                RuleId::SPACE_VARIANTS => Reason::SpaceVariant,
                RuleId::HYPHEN_VARIANTS => Reason::HyphenVariant,
                RuleId::SOFT_HYPHENS => Reason::SoftHyphen,
                RuleId::WORD_JOINERS => Reason::WordJoiner,
                RuleId::NONSTANDARD_SEPARATORS | RuleId::IDEOGRAPHIC_SPACE => Reason::Separator,
                _ => Reason::Invisible,
            }
        };

        let f = self.build_narrow_finding(rule, source, reason, dec_start, dec_end, kind, acct)?;
        if let MatchKind::Scalar { scalar, .. } = kind
            && dec_start != 0
            && dec_end - dec_start == scalar.len_utf8()
            && scalar != '\n'
            && f.extra_idx == NO_EXTRA
            && f.first_scalar == scalar
            && !matches!(
                rule,
                RuleId::TAG_PAYLOADS | RuleId::EMOJI | RuleId::STYLED_ALPHANUMERICS
            )
            && !matches!(reason, Reason::VariationSelectors | Reason::TagPayload)
        {
            self.event_run_tail = Some(EventRunTail {
                rule,
                kind,
                finding: f,
            });
        }
        self.push_narrow_finding(f, acct)
    }

    fn build_narrow_finding(
        &mut self,
        rule: RuleId,
        source: u8,
        reason: Reason,
        dec_start: usize,
        dec_end: usize,
        kind: MatchKind,
        acct: &mut Accounting<'_>,
    ) -> Result<StreamFinding, Exhaustion> {
        if rule == RuleId::TAG_PAYLOADS
            && let Some((info, tp)) = self.tag_payload_start.take()
            && info.dec_start == dec_start
        {
            let e_snap = self.find_snap_end(dec_end);
            let orig_end = e_snap.map_or(info.orig_start, |s| s.orig_end);
            let end_idx = e_snap.map_or(info.scalar_idx + 1, |s| s.scalar_idx + 1);
            return self.make_narrow_finding(
                dec_start,
                dec_end,
                info.orig_start,
                orig_end,
                info.line,
                info.column,
                source,
                reason,
                ScalarPrefix::from_start_info(&info, end_idx),
                Some(LocExtra {
                    tags: Some(tp),
                    vs_bytes: None,
                    word: None,
                }),
                acct,
            );
        }
        if rule == RuleId::INVISIBLES
            && reason == Reason::TagPayload
            && matches!(kind, MatchKind::TagPayload)
            && let Some((info, tp, last_end)) = &self.inv_tag_cache
            && info.dec_start == dec_start
            && *last_end == dec_end
        {
            let info = *info;
            let tp = *tp;
            let e_snap = self.find_snap_end(dec_end);
            let orig_end = e_snap.map_or(info.orig_start, |s| s.orig_end);
            let end_idx = e_snap.map_or(info.scalar_idx + 1, |s| s.scalar_idx + 1);
            self.inv_tag_cache = None;
            return self.make_narrow_finding(
                dec_start,
                dec_end,
                info.orig_start,
                orig_end,
                info.line,
                info.column,
                source,
                reason,
                ScalarPrefix::from_start_info(&info, end_idx),
                Some(LocExtra {
                    tags: Some(tp),
                    vs_bytes: None,
                    word: None,
                }),
                acct,
            );
        }
        if rule == RuleId::EMOJI
            && let Some(info) = self.emoji_cluster_start
            && info.dec_start == dec_start
            && let Some(e_snap) = self.find_snap_end(dec_end)
        {
            return self.make_narrow_finding(
                dec_start,
                dec_end,
                info.orig_start,
                e_snap.orig_end,
                info.line,
                info.column,
                source,
                reason,
                ScalarPrefix::from_start_info(&info, e_snap.scalar_idx + 1),
                None,
                acct,
            );
        }

        let Some(s_snap) = self.find_snap_start(dec_start) else {
            return Err(Exhaustion::Internal);
        };
        let e_snap = if s_snap.dec_end == dec_end {
            s_snap
        } else {
            self.find_snap_end(dec_end).unwrap_or(s_snap)
        };
        let mut scalars = ScalarPrefix::single(s_snap.scalar_idx, s_snap.scalar);
        scalars.end_idx = e_snap.scalar_idx.saturating_add(1);
        if s_snap.dec_end != dec_end {
            scalars.len = 0;
            let mut cur = dec_start;
            while cur < dec_end && usize::from(scalars.len) < SCALARS_CAP {
                let Some(sn) = self.find_snap_start(cur) else {
                    break;
                };
                if let Some(dst) = scalars.items.get_mut(usize::from(scalars.len)) {
                    *dst = sn.scalar;
                    scalars.len += 1;
                }
                cur = sn.dec_end;
            }
        }
        let mut loc_extra: Option<LocExtra> = None;
        if reason == Reason::VariationSelectors {
            let mut vp_opt: Option<VsBytesPrefix> = None;
            let mut cur = dec_start;
            while cur < dec_end {
                let Some(sn) = self.find_snap_start(cur) else {
                    break;
                };
                if let Some(b) = vs_byte(sn.scalar) {
                    vp_opt
                        .get_or_insert_with(|| VsBytesPrefix::new(sn.vs_idx))
                        .push(b);
                }
                cur = sn.dec_end;
            }
            if let Some(vp) = vp_opt {
                loc_extra = Some(LocExtra {
                    tags: None,
                    vs_bytes: Some(vp),
                    word: None,
                });
            }
        } else if reason == Reason::TagPayload {
            let mut tp_opt: Option<TagPrefix> = None;
            let mut cur = dec_start;
            while cur < dec_end {
                let Some(sn) = self.find_snap_start(cur) else {
                    break;
                };
                if let Some(a) = tag_payload_ascii(sn.scalar) {
                    tp_opt
                        .get_or_insert_with(|| TagPrefix::new(sn.tag_idx))
                        .push(a);
                }
                cur = sn.dec_end;
            }
            if let Some(tp) = tp_opt {
                loc_extra = Some(LocExtra {
                    tags: Some(tp),
                    vs_bytes: None,
                    word: None,
                });
            }
        }
        self.make_narrow_finding(
            dec_start,
            dec_end,
            s_snap.orig_start,
            e_snap.orig_end,
            s_snap.line,
            s_snap.column,
            source,
            reason,
            scalars,
            loc_extra,
            acct,
        )
    }

    fn handle_wide_event(
        &mut self,
        rule: RuleId,
        source: u8,
        dec_start: usize,
        dec_end: usize,
        _eof: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let (reason, start_info, word_capture, e_snap_opt) = match rule {
            RuleId::OUTER_WHITESPACE => (
                Reason::OuterWhitespace,
                self.outer_ws_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::LINE_END_WHITESPACE => (
                Reason::LineEndWhitespace,
                self.line_end_ws_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::REPEATED_SPACES => (
                Reason::RepeatedSpaces,
                self.repeated_spaces_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::DETACHED_MARKS => (
                Reason::DetachedMark,
                self.detached_marks_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::EXCESSIVE_MARKS => (
                Reason::ExcessiveMarks,
                self.excessive_marks_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::NON_NFC => (
                Reason::NotNfc,
                self.non_nfc_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::MIXED_SCRIPT_WORDS => {
                let info_opt = if self
                    .word_b_prev_info
                    .as_ref()
                    .is_some_and(|w| w.start.dec_start == dec_start && w.end.dec_end == dec_end)
                {
                    self.word_b_prev_info.take()
                } else if self
                    .word_a_info
                    .as_ref()
                    .is_some_and(|w| w.start.dec_start == dec_start)
                {
                    self.word_a_info.take()
                } else if self
                    .word_b_info
                    .as_ref()
                    .is_some_and(|w| w.start.dec_start == dec_start)
                {
                    self.word_b_info.take()
                } else {
                    None
                };
                if let Some(wi) = info_opt {
                    let span_len = dec_end - dec_start;
                    let cap = if span_len <= WORD_PROBE_BYTES && wi.len >= span_len {
                        WordCapture::from_buf(
                            &self.word_bufs[usize::from(wi.slot)][..span_len],
                            wi.start.orig_start,
                            false,
                        )?
                    } else {
                        WordCapture::from_buf(&[], wi.start.orig_start, true)?
                    };
                    let e_snap = self.find_snap_end(dec_end).or(Some(wi.end));
                    (Reason::MixedScriptWord, Some(wi.start), Some(cap), e_snap)
                } else if let Some(first) = self.find_snap_start(dec_start) {
                    let mut si = StartInfo::from_snap(first);
                    let mut last = first;
                    let span_len = dec_end - dec_start;
                    let mut word_buf = [0u8; WORD_PROBE_BYTES];
                    let mut word_len = 0usize;
                    let too_long = span_len > WORD_PROBE_BYTES;
                    let mut cur = dec_start;
                    let mut first_iter = true;
                    while cur < dec_end {
                        let Some(sn) = self.find_snap_start(cur) else {
                            break;
                        };
                        if !first_iter {
                            si.push_scalar(sn.scalar);
                        }
                        first_iter = false;
                        last = sn;
                        if !too_long {
                            let mut tmp = [0u8; 4];
                            let enc = sn.scalar.encode_utf8(&mut tmp).as_bytes();
                            if word_len + enc.len() <= WORD_PROBE_BYTES {
                                word_buf[word_len..word_len + enc.len()].copy_from_slice(enc);
                                word_len += enc.len();
                            }
                        }
                        cur = sn.dec_end;
                    }
                    let cap = if !too_long && word_len == span_len {
                        WordCapture::from_buf(&word_buf[..word_len], si.orig_start, false)?
                    } else {
                        WordCapture::from_buf(&[], si.orig_start, true)?
                    };
                    (Reason::MixedScriptWord, Some(si), Some(cap), Some(last))
                } else {
                    (
                        Reason::MixedScriptWord,
                        None,
                        None,
                        self.find_snap_end(dec_end),
                    )
                }
            }
            RuleId::BLANK => {
                self.pending_blank = Some((source, dec_start, dec_end));
                return Ok(());
            }
            _ => return Ok(()),
        };

        let si = start_info.unwrap_or(StartInfo::EMPTY);
        let e_snap = e_snap_opt.unwrap_or(ScalarSnap {
            dec_end,
            orig_end: self.orig_offset,
            scalar_idx: self.scalars.saturating_sub(1),
            ..ScalarSnap::EMPTY
        });
        let loc_extra = word_capture.map(|wc| LocExtra {
            tags: None,
            vs_bytes: None,
            word: Some(wc),
        });
        let wf = self.make_wide_finding(
            dec_start,
            dec_end,
            si.orig_start,
            e_snap.orig_end,
            si.line,
            si.column,
            source,
            reason,
            ScalarPrefix::from_start_info(&si, e_snap.scalar_idx.saturating_add(1)),
            loc_extra,
            acct,
        )?;

        acct.push_tracked_deque(
            &mut self.pending_eof_wide,
            &mut self.pending_eof_wide_cap,
            (rule, wf),
        )
    }

    fn finish_wide_finding(
        &mut self,
        rule: RuleId,
        mut wf: StreamFinding,
        eof: bool,
        wm: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let dec_start = wf.dec_start_usize();
        let dec_end = wf.dec_end_usize(&self.wide_extras);
        let reason = wf.reason;
        let source = wf.source;
        let mut attached = false;
        if rule == RuleId::MIXED_SCRIPT_WORDS {
            if let Some(tr) = self.word_b_prev_track
                && tr.start == dec_start
            {
                attached = tr.is_attached(dec_end);
            } else if let Some(tr) = self.open_wide_tracks[6]
                && tr.start == dec_start
            {
                attached = tr.is_attached(dec_end);
            } else if let Some(tr) = self.open_wide_tracks[7]
                && tr.start == dec_start
            {
                attached = tr.is_attached(dec_end);
            }
        } else {
            let track_idx = match rule {
                RuleId::LINE_END_WHITESPACE => Some(0),
                RuleId::OUTER_WHITESPACE => Some(1),
                RuleId::REPEATED_SPACES => Some(2),
                RuleId::DETACHED_MARKS => Some(3),
                RuleId::EXCESSIVE_MARKS => Some(4),
                RuleId::NON_NFC => Some(5),
                _ => None,
            };
            if let Some(idx) = track_idx
                && let Some(tr) = self.open_wide_tracks[idx].take()
                && tr.start == dec_start
            {
                attached = tr.is_attached(dec_end);
            }
        }

        if let Some(t) = self.main_tally.as_mut() {
            attached |= t.patch_narrow_with_wide(dec_start, dec_end, reason, source);
        }
        if self.pending_outer_ws.is_some()
            && self.pow_has_items
            && let Some(pt) = self.pow_tally.as_mut()
        {
            attached |= pt.patch_narrow_with_wide(dec_start, dec_end, reason, source);
        }

        let has_pending_narrow = !eof
            && (wm < dec_end
                || (self.narrow_queue_unsorted && self.narrow_queue_min_start < dec_end)
                || self
                    .narrow_queue
                    .front()
                    .is_some_and(|f| f.dec_start_usize() < dec_end)
                || self
                    .narrow_group
                    .as_ref()
                    .is_some_and(|g| g.start < dec_end && dec_start < g.end));

        if rule == RuleId::OUTER_WHITESPACE {
            if has_pending_narrow {
                if let Some(pow) = self.pending_outer_ws.as_mut()
                    && (pow.narrow_seen || attached)
                    && let Some(pow) = self.pending_outer_ws.take()
                {
                    self.flush_pending_outer_ws(pow, acct)?;
                }
                if !attached {
                    self.maybe_arm_scalar_lookahead(&mut wf, dec_end, acct)?;
                }
                return acct.push_tracked_deque(
                    &mut self.pending_wide_patches,
                    &mut self.pending_wide_patches_cap,
                    (wf, attached),
                );
            }
            return self.resolve_pending_outer_ws_with_finding(wf, attached, acct);
        }

        if has_pending_narrow {
            // Retain even when `attached == true` so any delayed narrow finding still pending
            // inside `[dec_start, dec_end)` gets patched with this wide finding's secondary
            // reason and rule in `close_narrow_group`.
            if !attached {
                self.maybe_arm_scalar_lookahead(&mut wf, dec_end, acct)?;
            }
            return acct.push_tracked_deque(
                &mut self.pending_wide_patches,
                &mut self.pending_wide_patches_cap,
                (wf, attached),
            );
        }

        if !attached {
            if rule != RuleId::OUTER_WHITESPACE
                && rule != RuleId::MIXED_SCRIPT_WORDS
                && self.pending_outer_ws.is_none()
                && self.wide_queue.is_empty()
                && self.wide_group.is_none()
                && self.pending_wide_patches.is_empty()
                && self.pending_eof_wide.is_empty()
                && self
                    .open_wide_tracks
                    .iter()
                    .all(|tr| tr.is_none_or(|t| t.start >= dec_end))
                && self.word_b_prev_track.is_none_or(|t| t.start >= dec_end)
                && let Some(t) = self.main_tally.as_mut()
                && t.is_saturated_for(reason, dec_start)
            {
                #[cfg(test)]
                REVIEW_SATURATED_SKIP_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if reason == Reason::RepeatedSpaces {
                    t.record_rs_line(u64::from(wf.line));
                }
                return t.record_bulk(reason, 1);
            }
            self.maybe_arm_scalar_lookahead(&mut wf, dec_end, acct)?;
            self.collapse_or_queue_wide(wf, acct)?;
        }
        Ok(())
    }

    fn collapse_or_queue_wide(
        &mut self,
        wf: StreamFinding,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let dec_start = wf.dec_start_usize();
        if let Some(pow) = &mut self.pending_outer_ws
            && !pow.narrow_seen
            && dec_start >= pow.start_dec
        {
            let (er, eru) = if wf.extra_idx != NO_EXTRA
                && let Some(ex) = self.wide_extras.get(wf.extra_idx as usize)
            {
                (ex.extra_reasons, ex.extra_rules)
            } else {
                (0, 0)
            };
            pow.collapsed_reasons |= wf.reason.bit() | er;
            pow.collapsed_rules |= source_bit(wf.source) | eru;
            if let Some(current) = pow.wide_group.as_mut()
                && current.takes(&wf, &self.wide_extras)
            {
                current.add(&wf, &self.wide_extras)?;
            } else if let Some(done) = pow
                .wide_group
                .replace(StreamGroup::new(&wf, &self.wide_extras))
            {
                let loc = done.finish()?;
                let pt = self
                    .pow_tally
                    .get_or_insert_with(|| StreamTally::new(self.shown))?;
                pt.record(loc)?;
                self.pow_has_items = true;
            }
            return Ok(());
        }
        if wf.extra_idx != NO_EXTRA
            && let Some(ex) = self.wide_extras.get_mut(wf.extra_idx as usize)
        {
            ex.extra_reasons &= !wf.reason.bit();
        }
        self.push_wide_queue(wf, acct)
    }

    /// Queue a wide finding. While the queue is in order, a finding that repeats the last one,
    /// or the last of a run, at the run's stride joins it as one more element, so a long run held
    /// behind an open wide rule takes one entry. A finding out of order expands every run first,
    /// so the sort sees each finding as queued.
    fn push_wide_queue(
        &mut self,
        wf: StreamFinding,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.wide_queue_unsorted
            && let Some(back) = self.wide_queue.back_mut()
            && extend_wide_run(
                back,
                &wf,
                &mut self.wide_extras,
                &mut self.wide_extras_cap,
                acct,
            )?
        {
            // The joined finding's own extra, made for it last, is no longer referenced.
            if wf.extra_idx != NO_EXTRA && wf.extra_idx as usize + 1 == self.wide_extras.len() {
                self.wide_extras.pop();
            }
            self.wide_queue_items += 1;
            return Ok(());
        }
        if let Some(back) = self.wide_queue.back() {
            let f_end = wf.dec_end_u32(&self.wide_extras);
            if (wf.dec_start, f_end) < wide_last_key(back, &self.wide_extras) {
                self.wide_queue_unsorted = true;
                self.expand_wide_runs(acct)?;
            }
        }
        acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, wf)?;
        self.wide_queue_items += 1;
        Ok(())
    }

    /// Replace each run in the wide queue by its findings, each with its own extra.
    fn expand_wide_runs(&mut self, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        let has_run = self
            .wide_queue
            .iter()
            .any(|f| f.repeat_count(&self.wide_extras) > 1);
        if !has_run {
            return Ok(());
        }
        let entries = self.wide_queue.len();
        for _ in 0..entries {
            let Some(mut entry) = self.wide_queue.pop_front() else {
                return Err(Exhaustion::Internal);
            };
            while entry.repeat_count(&self.wide_extras) > 1 {
                let (mut elem, ex) = take_first_wide(&mut entry, &mut self.wide_extras)?;
                elem.extra_idx =
                    u32::try_from(self.wide_extras.len()).map_err(|_| Exhaustion::Internal)?;
                if elem.extra_idx == NO_EXTRA {
                    return Err(Exhaustion::Internal);
                }
                acct.push_tracked(&mut self.wide_extras, &mut self.wide_extras_cap, ex)?;
                acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, elem)?;
            }
            acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, entry)?;
        }
        Ok(())
    }

    fn drain_pending_wide_patches(
        &mut self,
        eof: bool,
        wm: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let mut idx = 0usize;
        while idx < self.pending_wide_patches.len() {
            let can_drain = {
                let (wf, _) = &self.pending_wide_patches[idx];
                let ws = wf.dec_start_usize();
                let we = wf.dec_end_usize(&self.wide_extras);
                eof || (wm >= we
                    && (!self.narrow_queue_unsorted || self.narrow_queue_min_start >= we)
                    && self
                        .narrow_queue
                        .front()
                        .is_none_or(|f| f.dec_start_usize() >= we)
                    && self
                        .narrow_group
                        .as_ref()
                        .is_none_or(|g| g.end <= ws || g.start >= we))
            };
            if can_drain {
                if let Some((wf, attached)) = self.pending_wide_patches.remove(idx) {
                    if wf.reason == Reason::OuterWhitespace {
                        self.resolve_pending_outer_ws_with_finding(wf, attached, acct)?;
                    } else if !attached {
                        self.collapse_or_queue_wide(wf, acct)?;
                    }
                }
            } else {
                idx += 1;
            }
        }
        if self.pending_wide_patches.is_empty() && self.pending_wide_patches_cap > 16 {
            acct.release_tracked_deque(
                &mut self.pending_wide_patches,
                &mut self.pending_wide_patches_cap,
            );
        }
        Ok(())
    }

    fn flush_pending_outer_ws(
        &mut self,
        mut pow: PendingOuterWs,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(done) = pow.take_wide_group_and_flush_tally(
            &mut self.pow_tally,
            &mut self.pow_has_items,
            &mut self.main_tally,
            self.shown,
        )? {
            let loc = done.finish()?;
            let source = if loc.rules != 0 {
                loc.rules.trailing_zeros() as u8
            } else {
                SCAN
            };
            let loc_extra = loc.extra.0.into_iter().next();
            let mut wf = self.make_wide_finding(
                loc.start,
                loc.end,
                loc.orig_start,
                loc.orig_end,
                loc.line,
                loc.column,
                source,
                loc.reason,
                loc.scalars,
                loc_extra,
                acct,
            )?;
            let extra_reasons = loc.secondary & !loc.reason.bit();
            Self::or_finding_extra_bits_in(
                &mut wf,
                extra_reasons,
                loc.rules,
                &mut self.wide_extras,
                &mut self.wide_extras_cap,
                acct,
            )?;
            self.push_wide_queue(wf, acct)?;
        }
        Ok(())
    }

    fn flush_pow_in_place(&mut self, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        if let Some(pow) = self.pending_outer_ws.take() {
            self.flush_pending_outer_ws(pow, acct)?;
        }
        Ok(())
    }

    fn resolve_pending_outer_ws(&mut self, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        self.flush_pow_in_place(acct)
    }

    fn resolve_pending_outer_ws_with_finding(
        &mut self,
        mut wf: StreamFinding,
        attached: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let clear_self_reason = |wf: &StreamFinding, extras: &mut [FindingExtra]| {
            if wf.extra_idx != NO_EXTRA
                && let Some(ex) = extras.get_mut(wf.extra_idx as usize)
            {
                ex.extra_reasons &= !wf.reason.bit();
            }
        };
        let Some(mut pow) = self.pending_outer_ws.take() else {
            if !attached {
                clear_self_reason(&wf, &mut self.wide_extras);
                self.push_wide_queue(wf, acct)?;
            }
            return Ok(());
        };
        if !pow.narrow_seen && !attached {
            Self::or_finding_extra_bits_in(
                &mut wf,
                pow.collapsed_reasons,
                pow.collapsed_rules,
                &mut self.wide_extras,
                &mut self.wide_extras_cap,
                acct,
            )?;
            clear_self_reason(&wf, &mut self.wide_extras);
            pow.wide_group = None;
            if self.pow_has_items {
                if let Some(pt) = self.pow_tally.as_mut() {
                    pt.reset();
                }
                self.pow_has_items = false;
            }
            self.push_wide_queue(wf, acct)
        } else {
            self.flush_pending_outer_ws(pow, acct)?;
            if !attached {
                clear_self_reason(&wf, &mut self.wide_extras);
                self.push_wide_queue(wf, acct)?;
            }
            Ok(())
        }
    }

    fn handle_blank_text(
        &mut self,
        source: u8,
        dec_start: usize,
        dec_end: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let reason = Reason::BlankText;
        if self.has_any_narrow {
            if let Some(t) = self.main_tally.as_mut() {
                t.patch_narrow_with_wide(dec_start, dec_end, reason, source);
            }
            return Ok(());
        }
        let wf = self.make_wide_finding(
            dec_start,
            dec_end,
            0,
            self.orig_offset,
            1,
            1,
            source,
            reason,
            ScalarPrefix::from_start_info(&self.file_start_info, self.scalars),
            None,
            acct,
        )?;
        self.push_wide_queue(wf, acct)
    }

    fn finish_open_lead_tab(
        pli: &mut PendingLeadIndent,
        head: &mut Vec<LeadTabRun>,
        head_cap: &mut usize,
        cap_keep: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(run) = pli.open_tab.take() else {
            return Ok(());
        };
        if head.len() < cap_keep {
            acct.push_tracked(head, head_cap, run)?;
        } else {
            if pli.tail_count == 0 {
                pli.tail_first_dec = run.dec_start;
            }
            pli.tail_last_end_dec = run.dec_end;
            pli.tail_count = pli.tail_count.saturating_add(1);
        }
        Ok(())
    }

    fn push_lead_indent_scalar(
        &mut self,
        scalar: char,
        snap: ScalarSnap,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let cap_keep = self.shown.max(1);
        let pli = match &mut self.pending_lead_indent {
            Some(p) => p,
            None => {
                self.lead_tab_runs.clear();
                self.pending_lead_indent = Some(PendingLeadIndent {
                    run_start_dec: snap.dec_start,
                    run_end_dec: snap.dec_end,
                    open_tab: None,
                    tail_first_dec: 0,
                    tail_last_end_dec: 0,
                    tail_count: 0,
                });
                match &mut self.pending_lead_indent {
                    Some(p) => p,
                    None => return Err(Exhaustion::Internal),
                }
            }
        };
        pli.run_end_dec = snap.dec_end;
        if scalar == '\t' {
            if let Some(open) = &mut pli.open_tab {
                open.dec_end = snap.dec_end;
                open.orig_end = snap.orig_end;
                open.count = open.count.saturating_add(1);
            } else {
                pli.open_tab = Some(LeadTabRun {
                    dec_start: snap.dec_start,
                    dec_end: snap.dec_end,
                    orig_start: snap.orig_start,
                    orig_end: snap.orig_end,
                    scalar_idx: snap.scalar_idx,
                    line: snap.line,
                    column: snap.column,
                    count: 1,
                });
            }
        } else {
            Self::finish_open_lead_tab(
                pli,
                &mut self.lead_tab_runs,
                &mut self.lead_tab_runs_cap,
                cap_keep,
                acct,
            )?;
        }
        Ok(())
    }

    fn resolve_pending_lead_indent(
        &mut self,
        is_layout_indent: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(mut pli) = self.pending_lead_indent.take() else {
            return Ok(());
        };
        if is_layout_indent {
            self.lead_tab_runs.clear();
            if self.lead_tab_runs_cap > 16 {
                acct.release_tracked_vec(&mut self.lead_tab_runs, &mut self.lead_tab_runs_cap);
            }
            return Ok(());
        }
        let cap_keep = self.shown.max(1);
        Self::finish_open_lead_tab(
            &mut pli,
            &mut self.lead_tab_runs,
            &mut self.lead_tab_runs_cap,
            cap_keep,
            acct,
        )?;
        let mut head = std::mem::take(&mut self.lead_tab_runs);
        if !head.is_empty() || pli.tail_count > 0 {
            self.layout.cur_line_has_tab = true;
        }
        for run in head.drain(..) {
            let mut prefix = ScalarPrefix::single(run.scalar_idx, '\t');
            let kept = run.count.min(SCALARS_CAP as u64) as usize;
            for item in prefix.items.iter_mut().take(kept) {
                *item = '\t';
            }
            prefix.len = kept as u8;
            prefix.end_idx = run.scalar_idx.saturating_add(run.count);
            let f = self.make_narrow_finding(
                run.dec_start,
                run.dec_end,
                run.orig_start,
                run.orig_end,
                run.line,
                run.column,
                SCAN,
                Reason::Tab,
                prefix,
                None,
                acct,
            )?;
            self.push_narrow_finding(f, acct)?;
        }
        self.lead_tab_runs = head;
        if self.lead_tab_runs_cap > 16 {
            acct.release_tracked_vec(&mut self.lead_tab_runs, &mut self.lead_tab_runs_cap);
        }
        if pli.tail_count > 0 {
            let reason = Reason::Tab;
            self.has_any_narrow = true;
            self.last_narrow_push_end = self.last_narrow_push_end.max(pli.tail_last_end_dec);
            self.record_recent_narrow(
                pli.tail_first_dec,
                pli.tail_last_end_dec,
                reason.class(),
                reason,
            );
            if self.open_wide_any {
                for tr in self.open_wide_tracks.iter_mut().flatten() {
                    tr.note_narrow_raw(
                        pli.tail_first_dec,
                        pli.tail_last_end_dec,
                        reason.class(),
                        reason,
                    );
                }
                if let Some(tr) = &mut self.word_b_prev_track {
                    tr.note_narrow_raw(
                        pli.tail_first_dec,
                        pli.tail_last_end_dec,
                        reason.class(),
                        reason,
                    );
                }
            }
            if let Some(pow) = &mut self.pending_outer_ws
                && !pow.narrow_seen
                && pli.tail_first_dec >= pow.start_dec
            {
                pow.narrow_seen = true;
                pow.collapsed_reasons = 0;
                pow.collapsed_rules = 0;
                self.flush_pow_in_place(acct)?;
            }
            let mt = self
                .main_tally
                .get_or_insert_with(|| StreamTally::new(self.shown))?;
            mt.record_bulk(reason, pli.tail_count)?;
        }
        Ok(())
    }

    fn is_super_sub_letter(&self, scalar: char, facts: ScalarFacts) -> bool {
        facts.major_category() == MajorCategory::Letter
            && matches!(
                crate::range_value(self.edition.tables().styled_compatibility, scalar),
                Some(DecompositionTag::Super | DecompositionTag::Sub)
            )
    }

    fn is_index_base(&self, scalar: char) -> bool {
        let unicode = self.edition.unicode();
        matches!(
            unicode.major_category(scalar),
            MajorCategory::Letter | MajorCategory::Number
        ) || unicode.general_category(scalar) == Some(GeneralCategory::Pe)
    }

    fn is_index_follower(&self, scalar: Option<char>, facts: Option<ScalarFacts>) -> bool {
        let (Some(c), Some(f)) = (scalar, facts) else {
            return true;
        };
        if f.classes.contains(Class::WhiteSpace) {
            return true;
        }
        matches!(
            self.edition.unicode().general_category(c),
            Some(
                GeneralCategory::Cc
                    | GeneralCategory::Zs
                    | GeneralCategory::Zl
                    | GeneralCategory::Zp
                    | GeneralCategory::Pd
                    | GeneralCategory::Ps
                    | GeneralCategory::Pe
                    | GeneralCategory::Pi
                    | GeneralCategory::Pf
                    | GeneralCategory::Po
                    | GeneralCategory::Sm
            )
        )
    }

    fn push_super_sub_letter(
        &mut self,
        finding: StreamFinding,
        prev_non_mark: Option<char>,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let cap_keep = self.shown.max(1);
        let dec_start = finding.dec_start_usize();
        let dec_end = finding.dec_end_usize(&self.narrow_extras);
        let run = match &mut self.super_sub_run {
            Some(r) => r,
            None => {
                self.super_sub_head.clear();
                let before_is_index_base = prev_non_mark.is_some_and(|p| self.is_index_base(p));
                let before_is_letter = prev_non_mark.is_some_and(|p| {
                    self.edition.unicode().major_category(p) == MajorCategory::Letter
                });
                self.super_sub_run = Some(SuperSubRun {
                    before_is_index_base,
                    before_is_letter,
                    run_start_dec: dec_start,
                    run_end_dec: dec_end,
                    total_count: 0,
                    tail_first_dec: 0,
                    tail_count: 0,
                });
                match &mut self.super_sub_run {
                    Some(r) => r,
                    None => return Err(Exhaustion::Internal),
                }
            }
        };
        run.run_end_dec = dec_end;
        run.total_count = run.total_count.saturating_add(1);
        if self.super_sub_head.len() < cap_keep {
            acct.push_tracked(
                &mut self.super_sub_head,
                &mut self.super_sub_head_cap,
                finding,
            )?;
        } else {
            if run.tail_count == 0 {
                run.tail_first_dec = dec_start;
            }
            run.tail_count = run.tail_count.saturating_add(1);
        }
        Ok(())
    }

    fn flush_super_sub_run(
        &mut self,
        after: Option<(char, ScalarFacts)>,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(run) = self.super_sub_run.take() else {
            return Ok(());
        };
        let after_is_letter =
            after.is_some_and(|(_, f)| f.major_category() == MajorCategory::Letter);
        let is_index = run.before_is_index_base
            && self.is_index_follower(after.map(|(c, _)| c), after.map(|(_, f)| f));
        let is_standalone_single =
            run.total_count == 1 && !run.before_is_letter && !after_is_letter;
        let reason = if is_index || is_standalone_single {
            Reason::Typography
        } else {
            Reason::StyledLetter
        };
        let mut head = std::mem::take(&mut self.super_sub_head);
        for mut f in head.drain(..) {
            f.reason = reason;
            self.push_narrow_finding(f, acct)?;
        }
        self.super_sub_head = head;
        if self.super_sub_head_cap > 16 {
            acct.release_tracked_vec(&mut self.super_sub_head, &mut self.super_sub_head_cap);
        }
        if run.tail_count > 0 {
            self.has_any_narrow = true;
            self.last_narrow_push_end = self.last_narrow_push_end.max(run.run_end_dec);
            self.record_recent_narrow(run.tail_first_dec, run.run_end_dec, reason.class(), reason);
            if self.open_wide_any {
                for tr in self.open_wide_tracks.iter_mut().flatten() {
                    tr.note_narrow_raw(run.tail_first_dec, run.run_end_dec, reason.class(), reason);
                }
                if let Some(tr) = &mut self.word_b_prev_track {
                    tr.note_narrow_raw(run.tail_first_dec, run.run_end_dec, reason.class(), reason);
                }
            }
            if let Some(pow) = &mut self.pending_outer_ws
                && !pow.narrow_seen
                && run.tail_first_dec >= pow.start_dec
            {
                pow.narrow_seen = true;
                pow.collapsed_reasons = 0;
                pow.collapsed_rules = 0;
                self.flush_pow_in_place(acct)?;
            }
            let mt = self
                .main_tally
                .get_or_insert_with(|| StreamTally::new(self.shown))?;
            mt.record_bulk(reason, run.tail_count)?;
        }
        Ok(())
    }

    fn push_dir_mark(
        &mut self,
        scalar: char,
        snap: ScalarSnap,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let cap_keep = self.shown.max(1);
        let run = match &mut self.dir_mark_run {
            Some(r) => r,
            None => {
                let prev_ld = self.prev_non_mark.is_some_and(|p| {
                    matches!(
                        self.edition.unicode().major_category(p),
                        MajorCategory::Letter | MajorCategory::Number
                    )
                });
                self.dir_mark_head.clear();
                self.dir_mark_run = Some(DirMarkRun {
                    before_letter_or_digit: prev_ld,
                    run_start_dec: snap.dec_start,
                    run_end_dec: snap.dec_end,
                    total_count: 0,
                    tail_first_dec: 0,
                    tail_count: 0,
                });
                match &mut self.dir_mark_run {
                    Some(r) => r,
                    None => return Err(Exhaustion::Internal),
                }
            }
        };
        run.run_end_dec = snap.dec_end;
        run.total_count = run.total_count.saturating_add(1);
        if self.dir_mark_head.len() < cap_keep {
            acct.push_tracked(
                &mut self.dir_mark_head,
                &mut self.dir_mark_head_cap,
                DirMarkEntry {
                    scalar,
                    dec_start: snap.dec_start,
                    dec_end: snap.dec_end,
                    orig_start: snap.orig_start,
                    orig_end: snap.orig_end,
                    scalar_idx: snap.scalar_idx,
                    line: snap.line,
                    column: snap.column,
                    extra_rules: 0,
                },
            )?;
        } else {
            if run.tail_count == 0 {
                run.tail_first_dec = snap.dec_start;
            }
            run.tail_count = run.tail_count.saturating_add(1);
        }
        Ok(())
    }

    fn flush_dir_mark_run(
        &mut self,
        after_ld: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(run) = self.dir_mark_run.take() else {
            return Ok(());
        };
        let reason = if run.before_letter_or_digit && after_ld {
            Reason::DirectionMarkInWord
        } else {
            Reason::DirectionMark
        };
        self.last_dir_run = Some((run.run_start_dec, run.run_end_dec, reason));
        let mut head = std::mem::take(&mut self.dir_mark_head);
        for entry in head.drain(..) {
            let f = StreamFinding::from_single(
                entry.dec_start,
                entry.dec_end,
                entry.orig_start,
                entry.orig_end,
                entry.line,
                entry.column,
                SCAN,
                reason,
                entry.scalar_idx,
                entry.scalar,
            )?;
            self.push_narrow_finding_with_rules(f, entry.extra_rules, acct)?;
        }
        self.dir_mark_head = head;
        if self.dir_mark_head_cap > 16 {
            acct.release_tracked_vec(&mut self.dir_mark_head, &mut self.dir_mark_head_cap);
        }
        if run.tail_count > 0 {
            self.has_any_narrow = true;
            self.last_narrow_push_end = self.last_narrow_push_end.max(run.run_end_dec);
            self.record_recent_narrow(run.tail_first_dec, run.run_end_dec, reason.class(), reason);
            if self.open_wide_any {
                for tr in self.open_wide_tracks.iter_mut().flatten() {
                    tr.note_narrow_raw(run.tail_first_dec, run.run_end_dec, reason.class(), reason);
                }
                if let Some(tr) = &mut self.word_b_prev_track {
                    tr.note_narrow_raw(run.tail_first_dec, run.run_end_dec, reason.class(), reason);
                }
            }
            if let Some(pow) = &mut self.pending_outer_ws
                && !pow.narrow_seen
                && run.tail_first_dec >= pow.start_dec
            {
                pow.narrow_seen = true;
                pow.collapsed_reasons = 0;
                pow.collapsed_rules = 0;
                self.flush_pow_in_place(acct)?;
            }
            let mt = self
                .main_tally
                .get_or_insert_with(|| StreamTally::new(self.shown))?;
            mt.record_bulk(reason, run.tail_count)?;
        }
        Ok(())
    }

    fn resolve_zwnj_debris_at(&self, dec_start: usize, eof: bool) -> Option<bool> {
        if let Some(run) = self
            .zwnj_runs
            .iter()
            .find(|r| dec_start >= r.dec_start && dec_start < r.dec_end)
        {
            if run.after_virama {
                Some(true)
            } else {
                match run.is_arabic_at(dec_start) {
                    Some(b) => Some(b),
                    None if eof => Some(matches!(run.left_arabic, Some(true))),
                    None => None,
                }
            }
        } else {
            Some(self.prev_non_zwnj_is_virama())
        }
    }

    fn drain_pending_zwnj_debris(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        while let Some(front) = self.pending_zwnj_debris.front() {
            let Some(is_boundary) = self.resolve_zwnj_debris_at(front.dec_start_usize(), eof)
            else {
                break;
            };
            let Some(mut item) = self.pending_zwnj_debris.pop_front() else {
                break;
            };
            item.reason = if is_boundary {
                Reason::BoundaryNonJoiner
            } else {
                Reason::Joiner
            };
            self.push_narrow_finding(item, acct)?;
        }
        if self.pending_zwnj_debris.is_empty() && self.pending_zwnj_debris_cap > 16 {
            acct.release_tracked_deque(
                &mut self.pending_zwnj_debris,
                &mut self.pending_zwnj_debris_cap,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn make_narrow_finding(
        &mut self,
        dec_start: usize,
        dec_end: usize,
        orig_start: u64,
        orig_end: u64,
        line: u64,
        column: u64,
        source: u8,
        reason: Reason,
        scalars: ScalarPrefix,
        loc_extra: Option<LocExtra>,
        acct: &mut Accounting<'_>,
    ) -> Result<StreamFinding, Exhaustion> {
        Self::make_finding_in(
            dec_start,
            dec_end,
            orig_start,
            orig_end,
            line,
            column,
            source,
            reason,
            scalars,
            loc_extra,
            &mut self.narrow_extras,
            &mut self.narrow_extras_cap,
            acct,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn make_wide_finding(
        &mut self,
        dec_start: usize,
        dec_end: usize,
        orig_start: u64,
        orig_end: u64,
        line: u64,
        column: u64,
        source: u8,
        reason: Reason,
        scalars: ScalarPrefix,
        loc_extra: Option<LocExtra>,
        acct: &mut Accounting<'_>,
    ) -> Result<StreamFinding, Exhaustion> {
        Self::make_finding_in(
            dec_start,
            dec_end,
            orig_start,
            orig_end,
            line,
            column,
            source,
            reason,
            scalars,
            loc_extra,
            &mut self.wide_extras,
            &mut self.wide_extras_cap,
            acct,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn make_finding_in(
        dec_start: usize,
        dec_end: usize,
        orig_start: u64,
        orig_end: u64,
        line: u64,
        column: u64,
        source: u8,
        reason: Reason,
        scalars: ScalarPrefix,
        loc_extra: Option<LocExtra>,
        extras: &mut Vec<FindingExtra>,
        extras_cap: &mut usize,
        acct: &mut Accounting<'_>,
    ) -> Result<StreamFinding, Exhaustion> {
        let dec_len_full = dec_end.saturating_sub(dec_start);
        let orig_len_full = orig_end.saturating_sub(orig_start);
        let scalar_count = scalars.total();
        let first_scalar = if scalars.len > 0 {
            scalars.items[0]
        } else {
            '\0'
        };
        let needs_extra = scalar_count > 1
            || scalars.len > 1
            || loc_extra.is_some()
            || dec_len_full > u8::MAX as usize
            || orig_len_full > u8::MAX as u64;
        let (extra_idx, dec_len, orig_len) = if !needs_extra {
            (NO_EXTRA, dec_len_full as u8, orig_len_full as u8)
        } else {
            let mut tail_scalars = ['\0'; SCALARS_CAP - 1];
            let slen = usize::from(scalars.len).min(SCALARS_CAP);
            let tail_len = slen.saturating_sub(1);
            for (i, &ch) in scalars.items.iter().skip(1).take(tail_len).enumerate() {
                tail_scalars[i] = ch;
            }
            let mut loc = OptBox::none();
            if let Some(le) = loc_extra {
                loc.set(le)?;
            }
            let idx = u32::try_from(extras.len()).map_err(|_| Exhaustion::Internal)?;
            if idx == NO_EXTRA {
                return Err(Exhaustion::Internal);
            }
            acct.push_tracked(
                extras,
                extras_cap,
                FindingExtra {
                    dec_end: u32::try_from(dec_end).map_err(|_| Exhaustion::Internal)?,
                    orig_end: u32::try_from(orig_end).map_err(|_| Exhaustion::Internal)?,
                    scalar_count: u32::try_from(scalar_count).map_err(|_| Exhaustion::Internal)?,
                    repeat_count: 1,
                    rle_dec_step: 0,
                    rle_orig_step: 0,
                    rle_scalar_step: 0,
                    tail_len: tail_len as u8,
                    extra_reasons: 0,
                    extra_rules: 0,
                    tail_scalars,
                    loc,
                },
            )?;
            (idx, 0, 0)
        };
        Ok(StreamFinding {
            dec_start: u32::try_from(dec_start).map_err(|_| Exhaustion::Internal)?,
            orig_start: u32::try_from(orig_start).map_err(|_| Exhaustion::Internal)?,
            line: u32::try_from(line).map_err(|_| Exhaustion::Internal)?,
            column: u32::try_from(column).map_err(|_| Exhaustion::Internal)?,
            scalar_idx: u32::try_from(scalars.start_idx).map_err(|_| Exhaustion::Internal)?,
            first_scalar,
            extra_idx,
            source,
            reason,
            dec_len,
            orig_len,
        })
    }

    fn or_finding_extra_bits_in(
        f: &mut StreamFinding,
        extra_reasons: u64,
        extra_rules: u32,
        extras: &mut Vec<FindingExtra>,
        extras_cap: &mut usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if extra_reasons == 0 && extra_rules == 0 {
            return Ok(());
        }
        if f.extra_idx != NO_EXTRA
            && let Some(ex) = extras.get_mut(f.extra_idx as usize)
        {
            ex.extra_reasons |= extra_reasons;
            ex.extra_rules |= extra_rules;
            return Ok(());
        }
        let idx = u32::try_from(extras.len()).map_err(|_| Exhaustion::Internal)?;
        if idx == NO_EXTRA {
            return Err(Exhaustion::Internal);
        }
        acct.push_tracked(
            extras,
            extras_cap,
            FindingExtra {
                dec_end: f.dec_start.saturating_add(u32::from(f.dec_len)),
                orig_end: f.orig_start.saturating_add(u32::from(f.orig_len)),
                scalar_count: 1,
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
                rle_scalar_step: 0,
                tail_len: 0,
                extra_reasons,
                extra_rules,
                tail_scalars: ['\0'; SCALARS_CAP - 1],
                loc: OptBox::none(),
            },
        )?;
        f.extra_idx = idx;
        Ok(())
    }

    fn push_narrow_finding_with_rules(
        &mut self,
        mut f: StreamFinding,
        extra_rules: u32,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if extra_rules != 0 {
            Self::or_finding_extra_bits_in(
                &mut f,
                0,
                extra_rules,
                &mut self.narrow_extras,
                &mut self.narrow_extras_cap,
                acct,
            )?;
        }
        self.push_narrow_finding(f, acct)
    }

    fn push_narrow_finding(
        &mut self,
        f: StreamFinding,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.has_any_narrow = true;
        let f_start = f.dec_start_usize();
        let f_end = f.dec_end_usize(&self.narrow_extras);
        self.last_narrow_push_end = self.last_narrow_push_end.max(f_end);
        if let Some(pow) = &mut self.pending_outer_ws
            && !pow.narrow_seen
            && f_start >= pow.start_dec
        {
            pow.narrow_seen = true;
            pow.collapsed_reasons = 0;
            pow.collapsed_rules = 0;
            self.flush_pow_in_place(acct)?;
        }

        // Join consecutive `Reason::Tab` findings in place so a long interior tab run takes one
        // queue entry even when a watermark is pinned ahead of it.
        if !self.narrow_queue_unsorted
            && f.reason == Reason::Tab
            && f.source == SCAN
            && self.narrow_queue.back().is_some_and(|back| {
                back.reason == Reason::Tab
                    && back.source == SCAN
                    && back.dec_end_usize(&self.narrow_extras) == f_start
                    && back.repeat_count(&self.narrow_extras) == 1
            })
        {
            let (f_orig_end, f_count) = if f.extra_idx != NO_EXTRA
                && let Some(ex) = self.narrow_extras.get(f.extra_idx as usize)
            {
                (ex.orig_end, ex.scalar_count)
            } else {
                (f.orig_start.saturating_add(u32::from(f.orig_len)), 1)
            };
            if let Some(mut back) = self.narrow_queue.pop_back() {
                let eidx = Self::ensure_wide_extra(
                    &mut back,
                    &mut self.narrow_extras,
                    &mut self.narrow_extras_cap,
                    acct,
                )?;
                if let Some(ex) = self.narrow_extras.get_mut(eidx) {
                    ex.dec_end = u32::try_from(f_end).map_err(|_| Exhaustion::Internal)?;
                    ex.orig_end = f_orig_end;
                    ex.scalar_count = ex.scalar_count.saturating_add(f_count);
                    let want_tail = (ex.scalar_count as usize)
                        .saturating_sub(1)
                        .min(SCALARS_CAP - 1);
                    while usize::from(ex.tail_len) < want_tail {
                        ex.tail_scalars[usize::from(ex.tail_len)] = '\t';
                        ex.tail_len += 1;
                    }
                }
                self.narrow_queue.push_back(back);
                return Ok(());
            }
        }

        // Scan up to 4 entries from the back for an RLE match so multi-rule homogeneous bursts
        // (e.g., PASTE_DEBRIS + INVISIBLES on U+200B / U+200C) stay O(1) as 2 entries!
        let back_scan = self.narrow_queue.len().min(4);
        let mut matched_idx = None;
        for offset in 1..=back_scan {
            let idx = self.narrow_queue.len() - offset;
            if let Some(entry) = self.narrow_queue.get(idx)
                && entry.can_rle_with(&f, &self.narrow_extras)
            {
                matched_idx = Some(idx);
                break;
            }
        }
        if let Some(idx) = matched_idx {
            let entry_extra = self.narrow_queue[idx].extra_idx;
            if entry_extra == NO_EXTRA {
                let new_idx =
                    u32::try_from(self.narrow_extras.len()).map_err(|_| Exhaustion::Internal)?;
                if new_idx == NO_EXTRA {
                    return Err(Exhaustion::Internal);
                }
                let entry = &self.narrow_queue[idx];
                let step = f.dec_len;
                let ostep = f.orig_len;
                acct.push_tracked(
                    &mut self.narrow_extras,
                    &mut self.narrow_extras_cap,
                    FindingExtra {
                        dec_end: entry.dec_start.saturating_add(u32::from(step)),
                        orig_end: entry.orig_start.saturating_add(u32::from(ostep)),
                        scalar_count: 1,
                        repeat_count: 2,
                        rle_dec_step: step,
                        rle_orig_step: ostep,
                        rle_scalar_step: 1,
                        tail_len: 0,
                        extra_reasons: 0,
                        extra_rules: 0,
                        tail_scalars: ['\0'; SCALARS_CAP - 1],
                        loc: OptBox::none(),
                    },
                )?;
                self.narrow_queue[idx].extra_idx = new_idx;
            } else if let Some(ex) = self.narrow_extras.get_mut(entry_extra as usize) {
                ex.repeat_count = ex.repeat_count.saturating_add(1);
            }
            return Ok(());
        }

        // Append in O(1) without VecDeque::insert shifts; mark unsorted if out-of-order so
        // flush_safe_narrow_wm sorts in O(N log N).
        if let Some(back) = self.narrow_queue.back() {
            let b_end = back.dec_end_u32(&self.narrow_extras);
            if (f.dec_start, f_end as u32) < (back.dec_start, b_end) {
                self.narrow_queue_unsorted = true;
                self.narrow_queue_min_start = self.narrow_queue_min_start.min(f_start);
            }
        }
        acct.push_tracked_deque(&mut self.narrow_queue, &mut self.narrow_queue_cap, f)
    }

    /// Whether a mid-input flush of the narrow queue, the pending wide patches and the wide queue
    /// would change nothing: all three are empty, with no group open and no storage to release.
    fn sweep_is_idle(&self) -> bool {
        !self.narrow_queue_unsorted
            && self.narrow_queue.is_empty()
            && self.narrow_queue_cap <= 16
            && self.narrow_group.is_none()
            && self.pending_wide_patches.is_empty()
            && self.pending_wide_patches_cap <= 16
            && self.wide_queue.is_empty()
    }

    fn narrow_watermark(&self, dispatcher: &FusedDispatcher<'static>) -> usize {
        let mut wm = self.dec_offset;
        if let Some(m) = dispatcher.min_narrow_pending_start() {
            wm = wm.min(m);
        }
        if self.pending_bom.is_some() {
            wm = 0;
        }
        if let Some(ps) = &self.pending_styled {
            wm = wm.min(ps.finding.dec_start_usize());
        }
        if let Some(ss) = &self.super_sub_run {
            wm = wm.min(ss.run_start_dec);
        }
        if let Some(dm) = &self.dir_mark_run {
            wm = wm.min(dm.run_start_dec);
        }
        if let Some(pli) = &self.pending_lead_indent {
            wm = wm.min(pli.run_start_dec);
        }
        if let Some(pz) = self.pending_zwnj_debris.front() {
            wm = wm.min(pz.dec_start_usize());
        }
        wm
    }

    fn has_bridging_wide_for(&self, dec_end: usize) -> bool {
        let starts_before = |s: Option<StartInfo>| s.is_some_and(|i| i.dec_start < dec_end);
        starts_before(self.outer_ws_start)
            || starts_before(self.line_end_ws_start)
            || starts_before(self.repeated_spaces_start)
            || starts_before(self.detached_marks_start)
            || starts_before(self.excessive_marks_start)
            || starts_before(self.non_nfc_start)
            || self
                .word_a_info
                .is_some_and(|w| w.start.dec_start < dec_end)
            || self
                .word_b_info
                .is_some_and(|w| w.start.dec_start < dec_end)
            || self
                .word_b_prev_info
                .is_some_and(|w| w.start.dec_start < dec_end)
            || self.open_wide_any
                && self
                    .open_wide_tracks
                    .iter()
                    .flatten()
                    .any(|t| t.start < dec_end)
            || self.word_b_prev_track.is_some_and(|t| t.start < dec_end)
            || self
                .pending_outer_ws
                .as_ref()
                .is_some_and(|p| p.start_dec < dec_end)
            || self
                .wide_group
                .as_ref()
                .is_some_and(|g| g.start < dec_end && g.end > dec_end)
            || self.pending_wide_patches.iter().any(|(w, _)| {
                w.dec_start_usize() < dec_end && w.dec_end_usize(&self.wide_extras) > dec_end
            })
            || self.pending_eof_wide.iter().any(|(_, w)| {
                w.dec_start_usize() < dec_end && w.dec_end_usize(&self.wide_extras) > dec_end
            })
            || self.wide_queue.iter().rev().take(8).any(|w| {
                w.dec_start_usize() < dec_end && w.dec_end_usize(&self.wide_extras) > dec_end
            })
    }

    fn ensure_wide_extra(
        f: &mut StreamFinding,
        extras: &mut Vec<FindingExtra>,
        extras_cap: &mut usize,
        acct: &mut Accounting<'_>,
    ) -> Result<usize, Exhaustion> {
        if f.extra_idx != NO_EXTRA {
            return Ok(f.extra_idx as usize);
        }
        let idx = u32::try_from(extras.len()).map_err(|_| Exhaustion::Internal)?;
        if idx == NO_EXTRA {
            return Err(Exhaustion::Internal);
        }
        acct.push_tracked(
            extras,
            extras_cap,
            FindingExtra {
                dec_end: f.dec_start.saturating_add(u32::from(f.dec_len)),
                orig_end: f.orig_start.saturating_add(u32::from(f.orig_len)),
                scalar_count: 1,
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
                rle_scalar_step: 0,
                tail_len: 0,
                extra_reasons: 0,
                extra_rules: 0,
                tail_scalars: ['\0'; SCALARS_CAP - 1],
                loc: OptBox::none(),
            },
        )?;
        f.extra_idx = idx;
        Ok(idx as usize)
    }

    #[inline(never)]
    fn feed_lookahead_scalar_cold(
        &mut self,
        snap: ScalarSnap,
        storage: &mut StorageAccount,
    ) -> Result<(), Exhaustion> {
        let mut la_acct = Accounting::new(Some(storage));
        self.feed_lookahead_scalar(snap, &mut la_acct)
    }

    #[inline(never)]
    fn maybe_arm_scalar_lookahead(
        &mut self,
        wf: &mut StreamFinding,
        dec_end: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let avail = if wf.extra_idx != NO_EXTRA
            && let Some(ex) = self.wide_extras.get(wf.extra_idx as usize)
        {
            if ex.repeat_count > 1 {
                return Ok(());
            }
            1usize + usize::from(ex.tail_len)
        } else {
            1usize
        };
        if avail >= SCALARS_CAP || !self.has_bridging_wide_for(dec_end) {
            return Ok(());
        }
        let start_idx = u64::from(wf.scalar_idx);
        let target_end = start_idx.saturating_add(SCALARS_CAP as u64);
        let mut cur_len = avail;
        // First backfill any lookahead scalars already decoded and present in `recent` / `delayed`.
        let mut cur_dec = wf.dec_end_usize(&self.wide_extras);
        if cur_len > 1
            && let Some(last_sn) = self.find_snap_start(wf.dec_start_usize())
        {
            // Walk past already-captured scalars to reach the exact byte offset of `start_idx + cur_len`.
            let mut walked = last_sn.dec_end;
            let mut idx_pos = start_idx.saturating_add(1);
            while idx_pos < start_idx.saturating_add(cur_len as u64) {
                let Some(sn) = self.find_snap_start(walked) else {
                    break;
                };
                walked = sn.dec_end;
                idx_pos = idx_pos.saturating_add(1);
            }
            if idx_pos == start_idx.saturating_add(cur_len as u64) {
                cur_dec = walked;
            }
        }
        while cur_len < SCALARS_CAP {
            let Some(sn) = self.find_snap_start(cur_dec) else {
                break;
            };
            if sn.scalar_idx != start_idx.saturating_add(cur_len as u64) {
                break;
            }
            let eidx = Self::ensure_wide_extra(
                wf,
                &mut self.wide_extras,
                &mut self.wide_extras_cap,
                acct,
            )?;
            if let Some(ex) = self.wide_extras.get_mut(eidx) {
                let t = usize::from(ex.tail_len);
                if t < SCALARS_CAP - 1 {
                    ex.tail_scalars[t] = sn.scalar;
                    ex.tail_len += 1;
                }
            }
            cur_len += 1;
            cur_dec = sn.dec_end;
        }
        if cur_len < SCALARS_CAP && self.scalars < target_end {
            self.scalar_lookahead_until = self.scalar_lookahead_until.max(target_end);
        }
        Ok(())
    }

    fn feed_lookahead_scalar(
        &mut self,
        snap: ScalarSnap,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let mut max_needed = 0u64;
        let append_finding = |f: &mut StreamFinding,
                              extras: &mut Vec<FindingExtra>,
                              extras_cap: &mut usize,
                              max_needed: &mut u64,
                              acct: &mut Accounting<'_>|
         -> Result<(), Exhaustion> {
            let start_idx = u64::from(f.scalar_idx);
            let want_end = start_idx.saturating_add(SCALARS_CAP as u64);
            if want_end <= snap.scalar_idx || start_idx >= snap.scalar_idx {
                return Ok(());
            }
            let avail = if f.extra_idx != NO_EXTRA
                && let Some(ex) = extras.get(f.extra_idx as usize)
            {
                if ex.repeat_count > 1 {
                    return Ok(());
                }
                1usize + usize::from(ex.tail_len)
            } else {
                1usize
            };
            if avail >= SCALARS_CAP {
                return Ok(());
            }
            if start_idx.saturating_add(avail as u64) == snap.scalar_idx {
                let eidx = Self::ensure_wide_extra(f, extras, extras_cap, acct)?;
                if let Some(ex) = extras.get_mut(eidx) {
                    let t = usize::from(ex.tail_len);
                    if t < SCALARS_CAP - 1 {
                        ex.tail_scalars[t] = snap.scalar;
                        ex.tail_len += 1;
                    }
                    if 1 + usize::from(ex.tail_len) < SCALARS_CAP {
                        *max_needed = (*max_needed).max(want_end);
                    }
                }
            }
            Ok(())
        };

        let append_prefix = |p: &mut ScalarPrefix, max_needed: &mut u64| {
            let cur = usize::from(p.len);
            if cur > 0
                && cur < SCALARS_CAP
                && p.start_idx.saturating_add(cur as u64) == snap.scalar_idx
            {
                p.items[cur] = snap.scalar;
                p.len += 1;
                if usize::from(p.len) < SCALARS_CAP {
                    *max_needed = (*max_needed).max(p.start_idx.saturating_add(SCALARS_CAP as u64));
                }
            }
        };

        for (_, f) in &mut self.pending_eof_wide {
            append_finding(
                f,
                &mut self.wide_extras,
                &mut self.wide_extras_cap,
                &mut max_needed,
                acct,
            )?;
        }
        for (f, _) in &mut self.pending_wide_patches {
            append_finding(
                f,
                &mut self.wide_extras,
                &mut self.wide_extras_cap,
                &mut max_needed,
                acct,
            )?;
        }
        if self.wide_queue_unsorted {
            for f in &mut self.wide_queue {
                append_finding(
                    f,
                    &mut self.wide_extras,
                    &mut self.wide_extras_cap,
                    &mut max_needed,
                    acct,
                )?;
            }
        } else {
            for f in self.wide_queue.iter_mut().rev() {
                if u64::from(f.scalar_idx).saturating_add(SCALARS_CAP as u64) <= snap.scalar_idx {
                    break;
                }
                append_finding(
                    f,
                    &mut self.wide_extras,
                    &mut self.wide_extras_cap,
                    &mut max_needed,
                    acct,
                )?;
            }
        }
        if let Some(g) = &mut self.wide_group {
            append_prefix(&mut g.best_scalars, &mut max_needed);
            append_prefix(&mut g.union_scalars, &mut max_needed);
        }
        if let Some(pow) = &mut self.pending_outer_ws
            && let Some(g) = &mut pow.wide_group
        {
            append_prefix(&mut g.best_scalars, &mut max_needed);
            append_prefix(&mut g.union_scalars, &mut max_needed);
        }
        self.scalar_lookahead_until = max_needed;
        Ok(())
    }

    fn repair_incomplete_scalars(&mut self, loc: &mut StreamLoc) {
        let target = usize::try_from(loc.scalars.total())
            .unwrap_or(usize::MAX)
            .min(SCALARS_CAP);
        if usize::from(loc.scalars.len) >= target {
            return;
        }
        let mut items = ['\0'; SCALARS_CAP];
        let mut count = 0usize;
        let mut cur = loc.start;
        while cur < loc.end && count < target {
            let Some(sn) = self.find_snap_start(cur) else {
                break;
            };
            if let Some(dst) = items.get_mut(count) {
                *dst = sn.scalar;
                count += 1;
            }
            cur = sn.dec_end;
        }
        if count > usize::from(loc.scalars.len) {
            loc.scalars.items = items;
            loc.scalars.len = count as u8;
        }
    }

    fn close_narrow_group(&mut self, group: StreamGroup) -> Result<(), Exhaustion> {
        let group_start = group.start;
        let group_end = group.end;
        let mut reasons_mask = group.reasons;
        if (reasons_mask & Reason::BoundaryNonJoiner.bit()) != 0 {
            reasons_mask &= !WARNING_MASK;
        }
        let primary_reason = Reason::ALL
            .get(reasons_mask.trailing_zeros() as usize)
            .copied()
            .unwrap_or(Reason::Invisible);
        if self.pending_wide_patches.is_empty()
            && self.pending_outer_ws.is_none()
            && !self.open_wide_any
            && self.word_b_prev_track.is_none()
            && self
                .main_tally
                .as_ref()
                .is_some_and(|mt| mt.is_saturated_for(primary_reason, group_start))
        {
            #[cfg(test)]
            REVIEW_SATURATED_SKIP_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.record_recent_narrow(
                group_start,
                group_end,
                primary_reason.class(),
                primary_reason,
            );
            if let Some(mt) = self.main_tally.as_mut() {
                return mt.record_bulk(primary_reason, 1);
            }
        }
        let mut loc = group.finish()?;
        self.repair_incomplete_scalars(&mut loc);
        self.record_recent_narrow(loc.start, loc.end, loc.reason.class(), loc.reason);
        self.note_narrow_on_open_tracks(&loc);
        for (pw, p_att) in &mut self.pending_wide_patches {
            let pws = pw.dec_start_usize();
            let pwe = pw.dec_end_usize(&self.wide_extras);
            let quiet_non_joiner =
                loc.reason == Reason::BoundaryNonJoiner && loc.start == pws && loc.end == pwe;
            if loc.start < pwe
                && pws < loc.end
                && (pw.reason.class() >= loc.reason.class() || quiet_non_joiner)
            {
                *p_att = true;
                loc.secondary |= pw.reason.bit();
                loc.secondary &= !loc.reason.bit();
                loc.rules |= source_bit(pw.source);
            }
        }
        let mt = self
            .main_tally
            .get_or_insert_with(|| StreamTally::new(self.shown))?;
        mt.record(loc)
    }

    fn flush_safe_narrow(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        // Compute watermark without borrowing dispatcher here; callers that know dispatcher pass it
        // via `flush_safe_narrow_wm`.
        let wm = if eof { usize::MAX } else { return Ok(()) };
        self.flush_safe_narrow_wm(true, wm, acct)
    }

    fn flush_safe_narrow_wm(
        &mut self,
        eof: bool,
        wm: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if self.narrow_queue_unsorted {
            if !eof && self.narrow_queue_min_start >= wm {
                return Ok(());
            }
            let extras = &self.narrow_extras;
            self.narrow_queue
                .make_contiguous()
                .sort_unstable_by_key(|f| (f.dec_start, f.dec_end_u32(extras)));
            self.narrow_queue_unsorted = false;
            self.narrow_queue_min_start = usize::MAX;
        }
        while let Some(front) = self.narrow_queue.front() {
            let f_start = front.dec_start_usize();
            if !eof && f_start >= wm {
                break;
            }
            let front_repeat = front.repeat_count(&self.narrow_extras);
            // Fast-flush aligned RLE burst(s) together in O(1) memory and O(shown) time!
            if front_repeat > 1 {
                let step = front.rle_dec_step(&self.narrow_extras);
                let scalar = front.first_scalar;
                let mut aligned_count = 0usize;
                let mut shared_k = front_repeat;
                let mut clamp_end = usize::MAX;
                for item in &self.narrow_queue {
                    let is_start = item.dec_start_usize();
                    if item.is_aligned_single(f_start, step, scalar, &self.narrow_extras) {
                        aligned_count += 1;
                        shared_k = shared_k.min(item.repeat_count(&self.narrow_extras));
                    } else if is_start > f_start {
                        clamp_end = clamp_end.min(is_start);
                        if is_start > f_start.saturating_add(step) {
                            break;
                        }
                    } else if is_start == f_start {
                        // Non-aligned item at the exact same start offset: fall back to single.
                        shared_k = 0;
                        break;
                    }
                }
                if !eof {
                    let wm_k = (wm.saturating_sub(f_start) / step) as u32;
                    if wm_k == 0 {
                        break;
                    }
                    shared_k = shared_k.min(wm_k);
                }
                if clamp_end != usize::MAX {
                    let clamp_k = ((clamp_end - f_start) / step) as u32;
                    shared_k = shared_k.min(clamp_k);
                }

                if shared_k >= 2 {
                    // Close any prior non-overlapping group.
                    if let Some(group) = self.narrow_group.as_ref()
                        && group.end <= f_start
                        && let Some(done) = self.narrow_group.take()
                    {
                        self.close_narrow_group(done)?;
                    }
                    // Build combined StreamFinding for element 0 of the aligned burst.
                    let mut first_opt: Option<StreamFinding> = None;
                    let mut extra_reasons = 0u64;
                    let mut extra_rules = 0u32;
                    let mut remaining = aligned_count;
                    let mut idx = 0usize;
                    while remaining > 0 && idx < self.narrow_queue.len() {
                        if self.narrow_queue[idx].is_aligned_single(
                            f_start,
                            step,
                            scalar,
                            &self.narrow_extras,
                        ) {
                            remaining -= 1;
                            let consumed_all = self.narrow_queue[idx]
                                .repeat_count(&self.narrow_extras)
                                == shared_k;
                            if first_opt.is_none() {
                                let first =
                                    self.narrow_queue[idx].take_first(&mut self.narrow_extras);
                                first_opt = Some(first);
                            } else {
                                let other =
                                    self.narrow_queue[idx].take_first(&mut self.narrow_extras);
                                extra_reasons |= other.reason.bit();
                                extra_rules |= source_bit(other.source);
                            }
                            if consumed_all {
                                self.narrow_queue.remove(idx);
                                continue;
                            }
                            self.narrow_queue[idx]
                                .advance_by(shared_k - 1, &mut self.narrow_extras);
                        }
                        idx += 1;
                    }
                    if let Some(first) = first_opt {
                        let ostep = u32::from(first.orig_len);
                        let mut first_group = StreamGroup::new(&first, &self.narrow_extras);
                        first_group.reasons |= extra_reasons;
                        first_group.rules |= extra_rules;
                        // Check overlap with existing narrow_group for the first element.
                        if let Some(current) = self.narrow_group.as_mut()
                            && current.takes(&first, &self.narrow_extras)
                        {
                            current.add(&first, &self.narrow_extras)?;
                            current.reasons |= extra_reasons;
                            current.rules |= extra_rules;
                        } else if let Some(done) = self.narrow_group.replace(first_group) {
                            self.close_narrow_group(done)?;
                        }
                        if let Some(done) = self.narrow_group.take() {
                            self.close_narrow_group(done)?;
                        }
                        let rest_k = shared_k - 1;
                        let emit_n = rest_k.min(self.shown.max(1) as u32);
                        for i in 1..=emit_n {
                            let mut single = first;
                            single.dec_start = (f_start + (i as usize) * step) as u32;
                            single.orig_start = first.orig_start + i * ostep;
                            single.column = first.column.saturating_add(i);
                            single.scalar_idx = first.scalar_idx + i;
                            let mut g = StreamGroup::new(&single, &self.narrow_extras);
                            g.reasons |= extra_reasons;
                            g.rules |= extra_rules;
                            self.close_narrow_group(g)?;
                        }
                        let bulk = u64::from(rest_k - emit_n);
                        if bulk > 0 {
                            let mut template_g = StreamGroup::new(&first, &self.narrow_extras);
                            template_g.reasons |= extra_reasons;
                            template_g.rules |= extra_rules;
                            let template_loc = template_g.finish()?;
                            let bulk_start = f_start + ((1 + emit_n) as usize) * step;
                            let bulk_end = f_start + (shared_k as usize) * step;
                            self.record_recent_narrow(
                                bulk_start,
                                bulk_end,
                                template_loc.reason.class(),
                                template_loc.reason,
                            );
                            if self.open_wide_any {
                                let dummy = StreamLoc {
                                    start: bulk_start,
                                    end: bulk_end,
                                    orig_start: u64::from(first.orig_start + (1 + emit_n) * ostep),
                                    orig_end: u64::from(first.orig_start + shared_k * ostep),
                                    line: u64::from(first.line),
                                    column: u64::from(first.column.saturating_add(1 + emit_n)),
                                    reason: template_loc.reason,
                                    secondary: template_loc.secondary,
                                    rules: template_loc.rules,
                                    scalars: first.unpack_scalars(&self.narrow_extras),
                                    extra: OptBox::none(),
                                    is_narrow: true,
                                };
                                self.note_narrow_on_open_tracks(&dummy);
                            }
                            let mt = self
                                .main_tally
                                .get_or_insert_with(|| StreamTally::new(self.shown))?;
                            mt.record_bulk(template_loc.reason, bulk)?;
                        }
                    }
                    continue;
                }
            }

            let item = if front_repeat > 1 {
                let f = self.narrow_queue[0].take_first(&mut self.narrow_extras);
                let mut pos = 0usize;
                while pos + 1 < self.narrow_queue.len()
                    && (
                        self.narrow_queue[pos].dec_start,
                        self.narrow_queue[pos].dec_end_u32(&self.narrow_extras),
                    ) > (
                        self.narrow_queue[pos + 1].dec_start,
                        self.narrow_queue[pos + 1].dec_end_u32(&self.narrow_extras),
                    )
                {
                    self.narrow_queue.swap(pos, pos + 1);
                    pos += 1;
                }
                f
            } else {
                self.narrow_queue.pop_front().ok_or(Exhaustion::Internal)?
            };

            if let Some(current) = self.narrow_group.as_mut()
                && current.takes(&item, &self.narrow_extras)
            {
                current.add(&item, &self.narrow_extras)?;
            } else if let Some(done) = self
                .narrow_group
                .replace(StreamGroup::new(&item, &self.narrow_extras))
            {
                self.close_narrow_group(done)?;
            }
        }
        if let Some(group) = &self.narrow_group {
            let can_close = eof
                || if group.run_end.is_some() {
                    group.end < wm
                } else {
                    group.end <= wm
                };
            if can_close && let Some(done) = self.narrow_group.take() {
                self.close_narrow_group(done)?;
            }
        }
        if self.narrow_queue.is_empty() && self.narrow_queue_cap > 16 {
            acct.release_tracked_deque(&mut self.narrow_queue, &mut self.narrow_queue_cap);
        }
        Ok(())
    }

    fn flush_safe_wide(
        &mut self,
        eof: bool,
        force: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if self.wide_queue.is_empty() && (!(eof || force) || self.wide_group.is_none()) {
            return Ok(());
        }
        let mut wm = if eof { usize::MAX } else { self.dec_offset };
        if !eof {
            for tr in self.open_wide_tracks.iter().flatten() {
                wm = wm.min(tr.start);
            }
            if let Some(tr) = self.word_b_prev_track {
                wm = wm.min(tr.start);
            }
            if let Some(pow) = &self.pending_outer_ws {
                wm = wm.min(pow.start_dec);
            }
            for (pw, att) in &self.pending_wide_patches {
                if !*att {
                    wm = wm.min(pw.dec_start_usize());
                }
            }
            for (_, wf) in &self.pending_eof_wide {
                wm = wm.min(wf.dec_start_usize());
            }
        }
        if !eof && !force && self.wide_queue_items < 32 {
            return Ok(());
        }
        if self.wide_queue_unsorted && !self.wide_queue.is_empty() {
            let extras = &self.wide_extras;
            self.wide_queue
                .make_contiguous()
                .sort_unstable_by_key(|f| (f.dec_start, f.dec_end_u32(extras)));
            self.wide_queue_unsorted = false;
        }
        while let Some(front) = self.wide_queue.front_mut() {
            if !eof && front.dec_start_usize() >= wm {
                break;
            }
            // The first finding of a run comes with its extra on its own.
            let run_first = if front.repeat_count(&self.wide_extras) > 1 {
                Some(take_first_wide(front, &mut self.wide_extras)?)
            } else {
                None
            };
            let (item, own_extra) = match run_first {
                Some((mut elem, ex)) => {
                    elem.extra_idx = 0;
                    (elem, Some(ex))
                }
                None => (
                    self.wide_queue.pop_front().ok_or(Exhaustion::Internal)?,
                    None,
                ),
            };
            self.wide_queue_items = self.wide_queue_items.saturating_sub(1);
            let extras: &[FindingExtra] = match &own_extra {
                Some(ex) => std::slice::from_ref(ex),
                None => &self.wide_extras,
            };
            if let Some(current) = self.wide_group.as_mut()
                && current.takes(&item, extras)
            {
                current.add(&item, extras)?;
            } else if let Some(done) = self.wide_group.replace(StreamGroup::new(&item, extras)) {
                let mut loc = done.finish()?;
                self.repair_incomplete_scalars(&mut loc);
                let mt = self
                    .main_tally
                    .get_or_insert_with(|| StreamTally::new(self.shown))?;
                mt.record(loc)?;
            }
        }
        if let Some(group) = &self.wide_group
            && (eof || group.end < wm || (group.end == wm && group.run_end.is_none()))
            && let Some(done) = self.wide_group.take()
        {
            let mut loc = done.finish()?;
            self.repair_incomplete_scalars(&mut loc);
            let mt = self
                .main_tally
                .get_or_insert_with(|| StreamTally::new(self.shown))?;
            mt.record(loc)?;
        }
        if self.wide_queue.is_empty() && self.wide_queue_cap > 16 {
            acct.release_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap);
        }
        if self.wide_queue.is_empty() {
            self.wide_queue_items = 0;
        }
        Ok(())
    }

    fn prune_zwnj_and_extras(&mut self, acct: &mut Accounting<'_>) {
        let zwnj_wm = self
            .pending_zwnj_debris
            .front()
            .map_or(self.dec_offset, StreamFinding::dec_start_usize);
        while let Some(front) = self.zwnj_runs.front() {
            if front.right_arabic.is_some() && front.dec_end <= zwnj_wm {
                self.zwnj_runs.pop_front();
            } else {
                break;
            }
        }
        if self.zwnj_runs.is_empty() && self.zwnj_runs_cap > 16 {
            acct.release_tracked_deque(&mut self.zwnj_runs, &mut self.zwnj_runs_cap);
        }
        if !self.narrow_extras.is_empty()
            && self.narrow_queue.is_empty()
            && self.pending_zwnj_debris.is_empty()
            && self.pending_styled.is_none()
            && self.super_sub_run.is_none()
        {
            self.narrow_extras.clear();
            if self.narrow_extras_cap > 16 {
                acct.release_tracked_vec(&mut self.narrow_extras, &mut self.narrow_extras_cap);
            }
        }
        if !self.wide_extras.is_empty()
            && self.wide_queue.is_empty()
            && self.pending_wide_patches.is_empty()
            && self.pending_eof_wide.is_empty()
        {
            self.wide_extras.clear();
            if self.wide_extras_cap > 16 {
                acct.release_tracked_vec(&mut self.wide_extras, &mut self.wide_extras_cap);
            }
        }
    }
}

// review needs the anatomy tables as well as the data features.
#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "anatomy",
    feature = "emoji-data",
    feature = "ivd-data"
))]
mod review_surface_parity {
    #![allow(clippy::panic, clippy::unwrap_used)]

    use super::*;

    fn run_review_stream(
        text: &str,
        encoding: StreamEncoding,
        chunks: &[usize],
        skim: bool,
    ) -> Review {
        let req = ReviewRequest::new(Edition::U18, Medium::File).unwrap();
        let opts = Options::for_max_input(256 * 1024);
        let mut s = ReviewStream::new(req, encoding, opts);
        s.skim_enabled = skim;
        let encoded: Vec<u8> = match encoding {
            StreamEncoding::Utf8 => text.as_bytes().to_vec(),
            StreamEncoding::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            StreamEncoding::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        };
        if chunks.is_empty() {
            s.feed(&encoded).unwrap();
        } else {
            let mut pos = 0usize;
            for &len in chunks {
                if pos >= encoded.len() {
                    break;
                }
                let end = pos.saturating_add(len).min(encoded.len());
                s.feed(&encoded[pos..end]).unwrap();
                pos = end;
            }
            if pos < encoded.len() {
                s.feed(&encoded[pos..]).unwrap();
            }
        }
        match s.finish().unwrap() {
            ReviewOutcome::Complete(r) => r,
            ReviewOutcome::InvalidEncoding(e, _) => panic!("unexpected encoding failure: {e:?}"),
        }
    }

    #[test]
    fn review_skim_matches_unskimmed_multilingual_and_chunked() {
        let long_ascii_with_rlo = format!(
            "{}\u{202E}{}",
            "hello world ".repeat(400),
            "after finding ".repeat(400)
        );
        let long_cyr_with_zwsp = format!(
            "{}\u{200B}{}",
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442} \u{043C}\u{0438}\u{0440} "
                .repeat(100),
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442} ".repeat(100)
        );
        let cases: &[&str] = &[
            "",
            "hello world",
            "hello  world",
            "hello\nworld\n",
            "0\u{FE0F}1\u{20E3}#\u{FE0F}*\u{20E3}9",
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442} \u{043C}\u{0438}\u{0440}. \u{0419}\u{0451}\u{0401}",
            "\u{0633}\u{0644}\u{0627}\u{0645} \u{067E}\u{0698}\u{06AF}\u{06CC}\u{200C}\u{0627}\u{06CC}\u{0631}\u{0627}\u{0646}",
            "\u{0633}\u{0644}\u{0627}\u{0645}\u{200C}world",
            "\u{4E2D}\u{6587}\u{3042}\u{3044}\u{30A2}\u{30FC}\u{4E00} \u{65E5}\u{672C}\u{8A9E}",
            "\u{4E2D}\u{6587}\u{AC00}\u{AC01}",
            "\u{AC00}\u{AC01}\u{D7A3} \u{AC00}\u{11A8} \u{AC00}\u{1161}",
            "\u{0915}\u{093E}\u{0916}\u{093F}\u{0917} \u{0915}\u{094D}\u{0915}",
            "\u{0915}\u{093C}\u{093E} \u{0915}\u{094D}\u{0937}\u{0947}\u{0924}\u{094D}\u{0930} \u{092D}\u{093E}\u{0930}\u{0924} a\u{0915}",
            "\u{0643}\u{064E}\u{062A}\u{064E}\u{0628}\u{064E} \u{0627}\u{0644}\u{0639}\u{064E}\u{0631}\u{064E}\u{0628}\u{0650}\u{064A}\u{0651}\u{064E}\u{0629}\u{064F} \u{0645}\u{064F}\u{062D}\u{064E}\u{0645}\u{0651}\u{064E}\u{062F}\u{064C}",
            "\u{09AC}\u{09BE}\u{0982}\u{09B2}\u{09BE} \u{0995}\u{09CD}\u{09B7}\u{09A4}\u{09BF} \u{09AA}\u{09A5}",
            "\u{1780}\u{17B6}\u{1781}\u{17B7} \u{1780}\u{17D2}\u{1780}",
            "\u{1780}\u{17D2}\u{1798}\u{17C2}\u{179A} \u{1797}\u{17B6}\u{179F}\u{17B6} \u{200B}\u{1780}\u{1798}\u{17D2}\u{1796}\u{17BB}\u{1787}\u{17B6}",
            "\u{0985}\u{09CD}\u{09AF}\u{09BE}\u{09B2}\u{09C7}\u{0995}\u{09CD}\u{09B8}",
            "\u{0926}\u{0941}\u{0938}\u{0931}\u{094D}\u{092F}\u{093E}",
            "\u{0D21}\u{0D4D}, 48 \u{0D35}",
            "word\u{0430}b \u{0915}\u{0916}hello \u{0643}\u{062A}\u{0628}abc",
            "caf\u{00E9} na\u{00EF}ve \u{00E9}\u{0301}",
            "\u{0600}abcdef",
            "a\r\nb\r\nc",
            "\u{FEFF}\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}",
            "a\u{0430}b",
            &long_ascii_with_rlo,
            &long_cyr_with_zwsp,
        ];
        let chunk_patterns: &[&[usize]] = &[&[], &[1; 64], &[3, 5, 7, 13, 17, 64]];
        for &enc in &[
            StreamEncoding::Utf8,
            StreamEncoding::Utf16Le,
            StreamEncoding::Utf16Be,
        ] {
            for &text in cases {
                let expected = run_review_stream(text, enc, &[], false);
                for &pat in chunk_patterns {
                    let got = run_review_stream(text, enc, pat, true);
                    assert_eq!(
                        got,
                        expected,
                        "review skim mismatch enc={enc:?} pat={pat:?} len={}",
                        text.len()
                    );
                }
            }
        }
    }

    /// Each scalar the review's skim table marks boring gives the review it gives unskimmed in
    /// every text of `boring_texts`, whole and cut, as `admission::surface_parity` checks for
    /// admission.
    #[test]
    fn review_skim_passes_every_boring_scalar_unchanged() {
        use crate::admission::surface_parity::{boring_texts, script_base};
        use crate::compiled_skim::SKIM_COLD;

        let skim = CompiledSkim::for_review(Edition::U18);
        let mut differ: Vec<String> = Vec::new();
        for scalar in '\0'..='\u{FFFF}' {
            let class = skim.lookup_bmp(u32::from(scalar));
            if class == SKIM_COLD {
                continue;
            }
            for (text, cut) in boring_texts(scalar, script_base(class)) {
                let expected = run_review_stream(&text, StreamEncoding::Utf8, &[], false);
                for chunks in std::iter::once(None).chain(cut.map(Some)) {
                    let chunks: &[usize] = chunks.as_slice();
                    let got = run_review_stream(&text, StreamEncoding::Utf8, chunks, true);
                    if got != expected {
                        let shown: Vec<String> = text
                            .chars()
                            .map(|c| format!("U+{:04X}", u32::from(c)))
                            .collect();
                        differ.push(format!("[{}] chunks {chunks:?}", shown.join(" ")));
                        break;
                    }
                }
            }
        }
        let shown = differ
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(differ.is_empty(), "{} texts differ:\n{shown}", differ.len());
    }

    #[test]
    fn review_wide_flush_reenter_and_mid_word_cont_parity_and_coverage() {
        use std::sync::atomic::Ordering::Relaxed;

        REVIEW_WIDE_FLUSH_REENTER_HITS.store(0, Relaxed);
        REVIEW_MID_WORD_CONT_HITS.store(0, Relaxed);

        let single_line = format!(
            "{}finalword",
            "The quick brown fox jumps over the lazy dog 0123456789. ".repeat(40)
        );
        let mark_line = format!(
            "{}\u{0301}{}",
            "abcdefg ".repeat(120),
            "abcdefg ".repeat(240)
        );
        let cr_line = format!("{}\r{}", "abcdefg ".repeat(120), "abcdefg ".repeat(240));
        let cyr_line = format!(
            "{}\u{0430}{}",
            "abcdefg ".repeat(120),
            "abcdefg ".repeat(240)
        );
        let dbl_sp_line = format!("{}  {}", "abcdefg ".repeat(120), "abcdefg ".repeat(240));
        // Long Latin word split across chunks + adversarial continuations.
        let long_word = "supercalifragilisticexpialidocious".repeat(4);
        let mw_cyr = format!("{long_word}\u{0430}x");
        let mw_mark = format!("{long_word}\u{0301}x");
        let mw_digit = format!("{long_word}1234567890{long_word}");
        let mw_sep = format!("{long_word} after");
        let trailing_u16 = format!("{}trailingword", "abcdefg ".repeat(100));

        let cases: &[(&str, &[usize])] = &[
            (&single_line, &[]),
            (&single_line, &[13, 37, 256]),
            (&mark_line, &[]),
            (&cr_line, &[]),
            (&cyr_line, &[]),
            (&dbl_sp_line, &[]),
            (&mw_cyr, &[1, 3, 20, 40, 60]),
            (&mw_mark, &[1, 3, 20, 40, 60]),
            (&mw_digit, &[1, 3, 20, 40, 60]),
            (&mw_sep, &[1, 3, 20, 40, 60]),
            (&long_word, &[1, 20, 30, 40]),
            (&trailing_u16, &[]),
        ];

        for &(text, pat) in cases {
            for &enc in &[
                StreamEncoding::Utf8,
                StreamEncoding::Utf16Le,
                StreamEncoding::Utf16Be,
            ] {
                let expected = run_review_stream(text, enc, &[], false);
                let got = run_review_stream(text, enc, pat, true);
                assert_eq!(
                    got,
                    expected,
                    "3A parity mismatch enc={enc:?} pat={pat:?} len={}",
                    text.len()
                );
            }
        }
        assert!(
            REVIEW_WIDE_FLUSH_REENTER_HITS.load(Relaxed) > 0,
            "expected REVIEW_WIDE_FLUSH_REENTER_HITS > 0"
        );
        assert!(
            REVIEW_MID_WORD_CONT_HITS.load(Relaxed) > 0,
            "expected REVIEW_MID_WORD_CONT_HITS > 0"
        );
    }

    #[test]
    fn leading_indentation_parity_across_splits_and_encodings() {
        let cases: &[&str] = &[
            "a\n  b",
            "a\r\n    b",
            "  hello",
            "   ",
            "a\n  \nb",
            "a\n\t  b",
            "a\n  \tb",
            "a\n\tb",
            "a\n\t\tb",
            "\thello",
            "\t\t  hello",
            "\n\thello",
            "a\n\t\nb",
            "a\n\t\r\nb",
            "a\n\t\u{00A0}b",
            "a\n\t\u{200B}b",
            "a\n\t",
            "a\n\t\t\t",
            "a\n\tb\tc\n",
            "a\r\n\t\tb\n",
            "a\n  \u{00A0}b",
            "a\n  b  c",
            "a\n  \u{200B}b",
            "a\n  \u{00E4}b",
            "a\n  \u{0430}b",
            "a\n  \u{4E2D}b",
            "a\n  \u{0E1E}b",
            "a\n  \u{2014}b",
            "a\n  \u{0E1E}\n  \u{2014}\n  \u{0430}\n  \u{0628}\n  \u{4E2D}\n  \u{AC00}\n",
            "{\n  \"k\": \"v\",\n    \"n\": [\n      1,\n      2\n    ]\n}\n",
        ];
        let long_json = format!(
            "{{\n  \"a\": \"{}\",\n    \"b\": \"{}\",\n      \"c\": \"{}\"\n}}\n",
            "x".repeat(40),
            "y".repeat(50),
            "z".repeat(40)
        );
        let mut all: Vec<&str> = cases.to_vec();
        all.push(&long_json);
        let long_sp = format!("a\n{}x\n{}y  z\n", " ".repeat(40), " ".repeat(70));
        all.push(&long_sp);
        let all_ws_eof = format!("a\n{}", " ".repeat(40));
        all.push(&all_ws_eof);
        let blank_long = format!("a\n{}\nb", " ".repeat(40));
        all.push(&blank_long);

        for &text in &all {
            for &enc in &[
                StreamEncoding::Utf8,
                StreamEncoding::Utf16Le,
                StreamEncoding::Utf16Be,
            ] {
                let expected = run_review_stream(text, enc, &[], false);
                let got = run_review_stream(text, enc, &[], true);
                assert_eq!(
                    got, expected,
                    "indent whole parity enc={enc:?} text={text:?}"
                );
                for &pat in &[
                    &[1usize][..],
                    &[2][..],
                    &[3][..],
                    &[4][..],
                    &[13][..],
                    &[32][..],
                ] {
                    let got_c = run_review_stream(text, enc, pat, true);
                    assert_eq!(
                        got_c, expected,
                        "indent chunk parity enc={enc:?} pat={pat:?} text={text:?}"
                    );
                }
            }
        }
        // Raw rule match counts MUST equal the unskimmed path and still count leading spaces.
        let r = run_review_stream("a\n  b\n    c\n", StreamEncoding::Utf8, &[], true);
        assert_eq!(r.reason_count(Reason::RepeatedSpaces), 0);
        let raw_rs = r
            .rule_counts()
            .find(|&(rule, _)| rule == RuleId::REPEATED_SPACES)
            .map(|(_, c)| c)
            .unwrap_or(0);
        assert_eq!(raw_rs, 2);
    }

    #[test]
    fn layout_conventions_parity_across_splits_encodings_and_shown() {
        let crlf_uniform = "line = value\r\n".repeat(12);
        let crlf_mixed = format!(
            "{}bare_lf\n{}bare_lf2\n{}",
            "k = v\r\n".repeat(6),
            "k = v\r\n".repeat(6),
            "k = v\r\n".repeat(4)
        );
        let tsv_uniform = "a\tb\tc\n".repeat(12);
        let tsv_depart = format!("# hdr\n# cmt\n{}", "a\tb\tc\n".repeat(12));
        let aligned_py = format!("MAP = {{\n{}}}\n", "    'a':  1,  # ok\n".repeat(12));
        let dense_tabs_and_crlf = "a\tb\tc\r\n".repeat(100);
        let dense_spaces = "a  b  c\n".repeat(100);
        let blank_tabs = "\t\t\n".repeat(80);
        let blank_spaces = "    \n".repeat(80);
        let lf_lines_ranged = [3u64, 7, 8, 9];
        let crlf_ranged = (1..=25u64)
            .map(|i| {
                if lf_lines_ranged.contains(&i) {
                    format!("line {i:02}\n")
                } else {
                    format!("line {i:02}\r\n")
                }
            })
            .collect::<String>();
        let crlf_long_range = format!("{}{}", "plain\n".repeat(20), "k = v\r\n".repeat(100));
        let eighth_range_lines = [1u64, 3, 5, 7, 9, 11, 13, 15, 16, 17, 18, 20];
        let crlf_eighth_range = (1..=100u64)
            .map(|i| {
                if eighth_range_lines.contains(&i) {
                    format!("k{i:02}=v\n")
                } else {
                    format!("k{i:02}=v\r\n")
                }
            })
            .collect::<String>();
        let tsv_eighth_range = (1..=100u64)
            .map(|i| {
                if eighth_range_lines.contains(&i) {
                    format!("# note {i:02}\n")
                } else {
                    format!("a\tb{i:02}\tc\n")
                }
            })
            .collect::<String>();
        let tab_then_boring_lfs = format!(
            "{}lead\ttab{}\n{}",
            "a\tb\n".repeat(8),
            "plain text line\n".repeat(6),
            "a\tb\n".repeat(8)
        );
        let sat_zwsp_mixed = "a\u{200B}b\nc\u{200B}d\r\n".repeat(40);
        let sat_lf_crlf_lf = "a\nb\r\nc\n".repeat(40);
        let sat_tab_lf = "a\tb\nc\n".repeat(40);
        let sat_lf_tab_eof = format!("{}footer without tab", "a\tb\nc\n".repeat(40));
        let sat_tab_eof = format!("{}a\tfooter", "a\tb\nc\n".repeat(40));

        for (label, text) in [
            ("crlf_uniform", crlf_uniform.as_str()),
            ("crlf_mixed", crlf_mixed.as_str()),
            ("crlf_ranged", crlf_ranged.as_str()),
            ("crlf_long_range", crlf_long_range.as_str()),
            ("crlf_eighth_range", crlf_eighth_range.as_str()),
            ("tsv_uniform", tsv_uniform.as_str()),
            ("tsv_depart", tsv_depart.as_str()),
            ("tsv_eighth_range", tsv_eighth_range.as_str()),
            ("tab_then_boring_lfs", tab_then_boring_lfs.as_str()),
            ("aligned_py", aligned_py.as_str()),
            ("dense_tabs_and_crlf", dense_tabs_and_crlf.as_str()),
            ("dense_spaces", dense_spaces.as_str()),
            ("blank_tabs", blank_tabs.as_str()),
            ("blank_spaces", blank_spaces.as_str()),
            ("sat_zwsp_mixed", sat_zwsp_mixed.as_str()),
            ("sat_lf_crlf_lf", sat_lf_crlf_lf.as_str()),
            ("sat_tab_lf", sat_tab_lf.as_str()),
            ("sat_lf_tab_eof", sat_lf_tab_eof.as_str()),
            ("sat_tab_eof", sat_tab_eof.as_str()),
        ] {
            for &enc in &[
                StreamEncoding::Utf8,
                StreamEncoding::Utf16Le,
                StreamEncoding::Utf16Be,
            ] {
                for shown in [0usize, 64] {
                    let req = ReviewRequest::new(Edition::U18, Medium::File)
                        .unwrap()
                        .shown(shown);
                    let opts = Options::for_max_input(256 * 1024);
                    let encoded: Vec<u8> = match enc {
                        StreamEncoding::Utf8 => text.as_bytes().to_vec(),
                        StreamEncoding::Utf16Le => {
                            text.encode_utf16().flat_map(u16::to_le_bytes).collect()
                        }
                        StreamEncoding::Utf16Be => {
                            text.encode_utf16().flat_map(u16::to_be_bytes).collect()
                        }
                    };
                    let mut base = ReviewStream::new(req, enc, opts);
                    base.skim_enabled = false;
                    base.feed(&encoded).unwrap();
                    let ReviewOutcome::Complete(expected) = base.finish().unwrap() else {
                        panic!("{label}: unexpected invalid encoding");
                    };
                    for &pat in &[&[][..], &[1][..], &[7][..], &[13, 37][..]] {
                        let mut got_s = ReviewStream::new(req, enc, opts);
                        got_s.skim_enabled = true;
                        if pat.is_empty() {
                            got_s.feed(&encoded).unwrap();
                        } else {
                            let mut pos = 0usize;
                            for &step in pat {
                                if pos >= encoded.len() {
                                    break;
                                }
                                let end = pos.saturating_add(step).min(encoded.len());
                                got_s.feed(&encoded[pos..end]).unwrap();
                                pos = end;
                            }
                            if pos < encoded.len() {
                                got_s.feed(&encoded[pos..]).unwrap();
                            }
                        }
                        let ReviewOutcome::Complete(got) = got_s.finish().unwrap() else {
                            panic!("{label}: unexpected invalid encoding");
                        };
                        assert_eq!(
                            got, expected,
                            "layout parity mismatch label={label} enc={enc:?} shown={shown} pat={pat:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn super_sub_letter_index_parity_across_splits_and_encodings() {
        let cases: &[&str] = &[
            "A\u{1D40}",
            "x\u{209A}",
            "(A+B)\u{1D40}",
            "2\u{207F}",
            "x\u{1D62}\u{2C7C}",
            "1\u{02E2}\u{1D57}",
            "e\u{0301}\u{1D40}\u{0301} ",
            "A\u{1D40}+B x\u{209A}=0",
            "p\u{1D43}ypal",
            "p\u{1D43}\u{02B8}pal",
            "payp\u{1D43}_l",
            "A\u{1D40}\u{200B}B",
            " \u{1D43}\u{1D48}\u{1D50}\u{2071}\u{207F} ",
            "A\u{1D40}\u{0301}p",
        ];
        let long_index = format!("x{}", "\u{1D40}".repeat(100));
        let long_spoof = format!("x{}y", "\u{1D40}".repeat(100));
        let mut all: Vec<&str> = cases.to_vec();
        all.push(&long_index);
        all.push(&long_spoof);
        for &text in &all {
            for &enc in &[
                StreamEncoding::Utf8,
                StreamEncoding::Utf16Le,
                StreamEncoding::Utf16Be,
            ] {
                let expected = run_review_stream(text, enc, &[], false);
                for &pat in &[&[][..], &[1][..], &[2][..], &[3][..], &[7][..]] {
                    let got = run_review_stream(text, enc, pat, true);
                    assert_eq!(
                        got, expected,
                        "super/sub parity mismatch enc={enc:?} pat={pat:?} text={text:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn saturated_bulk_events_match_unskimmed_across_shown_and_splits() {
        use std::sync::atomic::Ordering::Relaxed;
        REVIEW_SATURATED_BULK_HITS.store(0, Relaxed);
        REVIEW_SATURATED_SKIP_HITS.store(0, Relaxed);
        let mut cases: Vec<String> = vec![
            "a  b\n".repeat(40),
            "a   b  c\n".repeat(30),
            "a \nb".repeat(40),
            "a  \nb".repeat(40),
            "a\tb\n".repeat(40),
            "a\t\tb\n".repeat(40),
            "a\r\nb".repeat(40),
            "a\r\n  b\r\n".repeat(30),
            "a\u{00A0}b\n".repeat(40),
            "a\u{200B}b\n".repeat(40),
            // Mixed + adversarial continuations after bulk events.
            format!(
                "{}a\u{200B}b\u{200C}c\u{200D}d\u{0301}e\u{00AD}f\u{2060}g\u{FEFF}h",
                "a\u{200B}b\n".repeat(25)
            ),
            format!("{}a\u{200B}\u{0430}", "a\u{200B}b\n".repeat(25)),
            format!("{}a  \n   ", "a  b\n".repeat(25)),
            format!("{}a \n   ", "a \nb".repeat(25)),
            format!("{}a\r\n   ", "a\r\nb".repeat(25)),
            format!("{}a  \nb", "a  b\na \nb".repeat(20)),
            format!("{}a\tb\r\nc \nd  e\u{00A0}f", "x  y\tz\r\nw \n".repeat(20)),
        ];
        // Every ASCII graphic byte 0x21..=0x7E before/after each bulk event.
        for ev in ["  ", " \n", "\t", "\t\t", "\r\n", "\u{00A0}", "\u{200B}"] {
            let mut s = String::new();
            for b in 0x21u8..=0x7Eu8 {
                let ch = char::from(b);
                s.push(ch);
                s.push_str(ev);
                s.push(ch);
                s.push('\n');
            }
            cases.push(s);
        }
        // Trigger `REVIEW_SATURATED_SKIP_HITS` via non-bulk narrow & wide findings.
        cases.push("a\u{200C}b\n".repeat(40));
        cases.push("a \u{0301}b\n".repeat(40));
        // Tab-indented code-like lines with single spaces, leading spaces, blank lines, and
        // mixed-script word guards.
        cases.push("foo\n\tlet x = 1;\n  let y = 2;\n\n\t\tlet z = x + y;\n".repeat(30));
        cases.push(format!(
            "{}foo\u{0430}\n\tbar",
            "foo\n\tlet x = 1;\n".repeat(30)
        ));
        cases.push(format!("{}a\tb\n\tfoo\u{0430}\n", "a\tb\n".repeat(30)));
        // Non-Latin open word ending in ASCII digit before bulk events / U+200B.
        cases.push(format!(
            "{}\u{0434}0\u{200B}b\n\u{0434}0\u{200B}\u{0430}\n",
            "a\u{200B}b\n".repeat(25)
        ));
        cases.push(format!("{}a  \u{0430}", "a  b\n".repeat(30)));
        cases.push(format!("{}a   b\n", "a  b\n".repeat(30)));
        cases.push(format!("{}\u{0434}0  b\n", "a  b\n".repeat(25)));
        // Finding-dense U+200B U+00A0 CRLF and U+00A0 CRLF saturated bulk paths.
        cases.push("a\u{200B}\u{00A0}\r\n".repeat(40));
        cases.push(format!("{}x", "a\u{200B}\u{00A0}\r\n".repeat(40)));
        cases.push(format!("{}\u{0430}", "a\u{200B}\u{00A0}\r\n".repeat(40)));
        cases.push(format!("{}  \n", "a\u{200B}\u{00A0}\r\n".repeat(40)));
        cases.push(format!("{}\t\n", "a\u{200B}\u{00A0}\r\n".repeat(40)));
        cases.push("a\u{00A0}\r\n".repeat(40));
        // Saturated blank all-space and all-tab lines.
        cases.push("        \n".repeat(40));
        cases.push("  \n".repeat(40));
        cases.push(format!("{}\t", "  \n".repeat(40)));
        cases.push(format!("{}a", "  \n".repeat(40)));
        cases.push(format!("{}\u{200B}", "  \n".repeat(40)));
        cases.push(format!("{}  \r\n", "  \n".repeat(40)));
        // Intra-line repeated U+200B runs (including turning mixed-script on exit).
        cases.push("dddddddd\u{200B}".repeat(80));
        cases.push(format!("{}\u{0430}", "dddddddd\u{200B}".repeat(80)));
        cases.push("\t\t\t\n".repeat(40));
        cases.push("\t\t\n".repeat(40));
        cases.push(format!("{}\t\ta\n", "\t\t\n".repeat(40)));
        cases.push(format!("{}a", "\t\t\n".repeat(40)));
        cases.push(format!("{}\u{200B}", "\t\t\n".repeat(40)));
        for (ci, text) in cases.iter().enumerate() {
            let is_new_case = ci >= cases.len() - 19;
            let shown_list: &[usize] = if is_new_case {
                &[0, 1, 2, 8, 64, 1000]
            } else {
                &[0, 1, 2, 10, 64]
            };
            let split_list: &[usize] = if is_new_case {
                &[1, 2, 3, 5, 7, 13, 64, 256, 4096]
            } else {
                &[13, 64]
            };
            for &shown in shown_list {
                let req = ReviewRequest::new(Edition::U18, Medium::File)
                    .unwrap()
                    .shown(shown);
                let opts_whole = Options::for_max_input(1 << 20);
                for &enc in &[
                    StreamEncoding::Utf8,
                    StreamEncoding::Utf16Le,
                    StreamEncoding::Utf16Be,
                ] {
                    let run = |pat: &[usize], skim: bool| {
                        let opts = Options::for_max_input(1 << 20);
                        let mut s = ReviewStream::new(req, enc, opts);
                        if !skim {
                            s.skim_enabled = false;
                        }
                        let raw: Vec<u8> = match enc {
                            StreamEncoding::Utf8 => text.as_bytes().to_vec(),
                            StreamEncoding::Utf16Le => {
                                text.encode_utf16().flat_map(u16::to_le_bytes).collect()
                            }
                            StreamEncoding::Utf16Be => {
                                text.encode_utf16().flat_map(u16::to_be_bytes).collect()
                            }
                        };
                        if pat.is_empty() {
                            s.feed(&raw).unwrap();
                        } else {
                            let mut off = 0;
                            let mut pi = 0;
                            while off < raw.len() {
                                let step = pat[pi % pat.len()];
                                pi += 1;
                                let end = (off + step).min(raw.len());
                                s.feed(&raw[off..end]).unwrap();
                                off = end;
                            }
                        }
                        match s.finish().unwrap() {
                            ReviewOutcome::Complete(r) => r,
                            ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid"),
                        }
                    };
                    let expected = run(&[], false);
                    assert_eq!(
                        run(&[], true),
                        expected,
                        "bulk whole mismatch shown={shown} enc={enc:?} head={:?}",
                        &text[..text.len().min(20)]
                    );
                    if enc == StreamEncoding::Utf8 {
                        let via_str = match crate::inspection::review::review(
                            crate::Input::Str(text),
                            &req,
                            &opts_whole,
                        )
                        .unwrap()
                        {
                            ReviewOutcome::Complete(r) => r,
                            ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid"),
                        };
                        let via_bytes = match crate::inspection::review::review(
                            crate::Input::Utf8Bytes(text.as_bytes()),
                            &req,
                            &opts_whole,
                        )
                        .unwrap()
                        {
                            ReviewOutcome::Complete(r) => r,
                            ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid"),
                        };
                        assert_eq!(via_str, expected, "bulk review(Str) mismatch shown={shown}");
                        assert_eq!(
                            via_bytes, expected,
                            "bulk review(Utf8Bytes) mismatch shown={shown}"
                        );
                    }
                    for &chunk in split_list {
                        assert_eq!(
                            run(&[chunk], true),
                            expected,
                            "bulk chunk mismatch shown={shown} enc={enc:?} chunk={chunk}"
                        );
                    }
                }
            }
        }
        assert!(
            REVIEW_SATURATED_BULK_HITS.load(Relaxed) > 0,
            "expected REVIEW_SATURATED_BULK_HITS > 0"
        );
        assert!(
            REVIEW_SATURATED_SKIP_HITS.load(Relaxed) > 0,
            "expected REVIEW_SATURATED_SKIP_HITS > 0"
        );
    }

    #[test]
    fn failed_word_and_zwsp_mid_word_skim_parity() {
        let cases = [
            format!("{}\u{200B}{}", "a".repeat(200), "b".repeat(200)),
            format!("{}\u{0430}{}", "a".repeat(200), "b".repeat(200)),
            format!("{}a{}", "\u{0430}".repeat(100), "\u{0431}".repeat(100)),
            // BoundaryNonJoiner must suppress Joiner even when shown == 0.
            "\u{062E}\u{0627}\u{0646}\u{0647}\u{200C}".to_string(),
            // Overlapping MixedScriptWord findings from unspaced forks must still merge when shown == 0.
            format!(
                "abc\u{2060}\u{00AD}{}",
                "\u{4E2D}\u{3042}\u{30A2}\u{3105}\u{0430}".repeat(20)
            ),
            // Leading digits before a mixed-script word must not be included in the word span.
            "Kundo au let\u{04D9} nomadic-be ad\u{04D9} alama kawu 17yed\u{04D9}gairo d\u{04D9}gain."
                .to_string(),
            // Trailing unspaced Han after a failed mixed-script word must still match unskimmed.
            "a\u{0430}bbbbbbbb\u{4E2D}c".to_string(),
            format!("a\u{0430}{}0_{}b\u{0301} ", "b".repeat(64), "c".repeat(64)),
            "abcd\u{200B}efgh\n".repeat(40),
            // Alternating mixed-script runs and non-boring same-script continuations after failure.
            "a\u{0430}".repeat(128),
            "aa\u{0430}\u{0430}".repeat(64),
            "a\u{0430}11111".repeat(64),
            format!(
                "a\u{0430}{}{}",
                "\u{0430}\u{0301}".repeat(64),
                "\u{0431}".repeat(64)
            ),
            format!("{}\u{0430}{}", "a".repeat(256), "b".repeat(256)),
            // Spaced multi-script failed words with Greek, Cyrillic, digits, and trailing ws/EOF.
            "a\u{03B1}".repeat(64),
            "a\u{0430}9".repeat(64),
            "a\u{0430}b\u{03B1}".repeat(64),
            format!("{} ", "a\u{0430}b\u{03B1}".repeat(32)),
            format!("{}\n", "a\u{0430}9".repeat(32)),
            // Regression: mid-word skim followed by an ASCII/Latin-1 bulk span crossing LF to EOF.
            "\u{200B}abc\ndef".to_string(),
            "a\u{00E9}b\ndef".to_string(),
            "a\u{0430}b\ndef".to_string(),
            "x\u{00E9}yz\n1234567890abcdef".to_string(),
            format!("{}abc\ndef", "x".repeat(40)),
        ];
        for text in &cases {
            for &shown in &[0usize, 1, 2, 8, 64, 1000] {
                let req = ReviewRequest::new(Edition::U18, Medium::File)
                    .unwrap()
                    .shown(shown);
                let opts_whole = Options::for_max_input(1 << 20);
                for &enc in &[
                    StreamEncoding::Utf8,
                    StreamEncoding::Utf16Le,
                    StreamEncoding::Utf16Be,
                ] {
                    let run = |pat: &[usize], skim: bool| {
                        let opts = Options::for_max_input(1 << 20);
                        let mut s = ReviewStream::new(req, enc, opts);
                        if !skim {
                            s.skim_enabled = false;
                        }
                        let raw: Vec<u8> = match enc {
                            StreamEncoding::Utf8 => text.as_bytes().to_vec(),
                            StreamEncoding::Utf16Le => {
                                text.encode_utf16().flat_map(u16::to_le_bytes).collect()
                            }
                            StreamEncoding::Utf16Be => {
                                text.encode_utf16().flat_map(u16::to_be_bytes).collect()
                            }
                        };
                        if pat.is_empty() {
                            s.feed(&raw).unwrap();
                        } else {
                            let mut off = 0;
                            let mut pi = 0;
                            while off < raw.len() {
                                let step = pat[pi % pat.len()];
                                pi += 1;
                                let end = (off + step).min(raw.len());
                                s.feed(&raw[off..end]).unwrap();
                                off = end;
                            }
                        }
                        match s.finish().unwrap() {
                            ReviewOutcome::Complete(r) => r,
                            ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid"),
                        }
                    };
                    let expected = run(&[], false);
                    assert_eq!(
                        run(&[], true),
                        expected,
                        "failed/zwsp mid-word whole mismatch shown={shown} enc={enc:?} head={:?}",
                        &text[..text.len().min(20)]
                    );
                    if enc == StreamEncoding::Utf8 {
                        let via_str = match crate::inspection::review::review(
                            crate::Input::Str(text),
                            &req,
                            &opts_whole,
                        )
                        .unwrap()
                        {
                            ReviewOutcome::Complete(r) => r,
                            ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid"),
                        };
                        let via_bytes = match crate::inspection::review::review(
                            crate::Input::Utf8Bytes(text.as_bytes()),
                            &req,
                            &opts_whole,
                        )
                        .unwrap()
                        {
                            ReviewOutcome::Complete(r) => r,
                            ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid"),
                        };
                        assert_eq!(
                            via_str, expected,
                            "failed/zwsp review(Str) mismatch shown={shown}"
                        );
                        assert_eq!(
                            via_bytes, expected,
                            "failed/zwsp review(Utf8Bytes) mismatch shown={shown}"
                        );
                    }
                    for &chunk in &[1usize, 2, 3, 5, 7, 13, 64, 256, 4096] {
                        assert_eq!(
                            run(&[chunk], true),
                            expected,
                            "failed/zwsp mid-word split mismatch shown={shown} enc={enc:?} chunk={chunk}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bridged_detached_mark_scalars_chunk_invariant() {
        let orig = "\u{03FF}\u{FFFF}\u{FF03}\u{0303}\u{0303}\u{0374}\u{0303}\u{0303}\u{0303}\
            \u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\
            \u{2E03}\u{FD61}\u{00FF}\u{6061}\u{6103}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\
            \u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{00FF}\
            \u{FF10}\u{FF10}";
        let minimized = "\u{FF03}\u{0303}\u{0374}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\
            \u{0303}\u{0303}\u{0303}\u{0303}\u{2E03}\u{FD61}\u{00FF}\u{6061}\u{6103}\u{0303}\
            \u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\
            \u{0303}\u{0303}\u{0303}\u{00FF}\u{FF10}\u{FF10}";
        let bridge_2329 = format!(
            "{}\u{0303}\u{2329}{}a",
            "\u{2329}".repeat(9),
            "\u{0303}".repeat(40)
        );
        let bridge_surrogate = format!(
            "{}\u{0303}\u{2329}{}\u{1F600}{}",
            "\u{2329}".repeat(9),
            "\u{0303}".repeat(5),
            "\u{0303}".repeat(40)
        );
        let bridge_vs = format!(
            "{}\u{0303}\u{2329}\u{FE0F}{}",
            "\u{2329}".repeat(9),
            "\u{0303}".repeat(40)
        );

        let cases: &[(&str, &str, Option<&[char]>)] = &[
            (
                "crash_orig",
                orig,
                Some(&[
                    '\u{0303}', '\u{0303}', '\u{0374}', '\u{0303}', '\u{0303}', '\u{0303}',
                    '\u{0303}', '\u{0303}',
                ]),
            ),
            (
                "crash_minimized",
                minimized,
                Some(&[
                    '\u{0303}', '\u{0374}', '\u{0303}', '\u{0303}', '\u{0303}', '\u{0303}',
                    '\u{0303}', '\u{0303}',
                ]),
            ),
            (
                "bridge_2329",
                &bridge_2329,
                Some(&[
                    '\u{0303}', '\u{2329}', '\u{0303}', '\u{0303}', '\u{0303}', '\u{0303}',
                    '\u{0303}', '\u{0303}',
                ]),
            ),
            ("bridge_surrogate", &bridge_surrogate, None),
            ("bridge_vs", &bridge_vs, None),
        ];

        let req = ReviewRequest::new(Edition::U18, Medium::File)
            .unwrap()
            .shown(64);
        let patterns: &[&[usize]] = &[&[], &[1], &[2], &[3], &[5, 1, 31, 3], &[7]];
        for &(name, text, want_detached) in cases {
            for &enc in &[
                StreamEncoding::Utf8,
                StreamEncoding::Utf16Le,
                StreamEncoding::Utf16Be,
            ] {
                let raw: Vec<u8> = match enc {
                    StreamEncoding::Utf8 => text.as_bytes().to_vec(),
                    StreamEncoding::Utf16Le => {
                        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
                    }
                    StreamEncoding::Utf16Be => {
                        text.encode_utf16().flat_map(u16::to_be_bytes).collect()
                    }
                };
                let run = |pat: &[usize], skim: bool| {
                    let opts = Options::for_max_input(raw.len().max(1024) as u64);
                    let mut s = ReviewStream::new(req, enc, opts);
                    if !skim {
                        s.skim_enabled = false;
                    }
                    if pat.is_empty() {
                        s.feed(&raw).unwrap();
                    } else {
                        let mut off = 0;
                        let mut pi = 0;
                        while off < raw.len() {
                            let step = pat[pi % pat.len()];
                            pi += 1;
                            let end = (off + step).min(raw.len());
                            s.feed(&raw[off..end]).unwrap();
                            off = end;
                        }
                    }
                    match s.finish().unwrap() {
                        ReviewOutcome::Complete(r) => r,
                        ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid"),
                    }
                };
                let expected = run(&[], false);
                if let Some(want) = want_detached {
                    let dm = expected
                        .locations()
                        .items()
                        .iter()
                        .find(|l| l.reason() == Reason::DetachedMark)
                        .map(|l| l.scalars().items());
                    assert_eq!(dm, Some(want), "{name} enc={enc:?}: DetachedMark scalars");
                }
                for &skim in &[false, true] {
                    for &pat in patterns {
                        assert_eq!(
                            run(pat, skim),
                            expected,
                            "{name} enc={enc:?} skim={skim} pat={pat:?}"
                        );
                    }
                }
            }
        }
    }
}
