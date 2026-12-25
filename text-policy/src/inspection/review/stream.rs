//! Streaming single-pass `review@1` implementation on [`FusedDispatcher`] and [`StreamDecoder`].
//!
//! [`ReviewStream`] classifies, groups, ranks, and counts every location of a text in one pass
//! with a 32-byte clean-ASCII skim, lazy tally allocation, RLE-compressed sweep-line queues, and
//! bounded working storage metered against [`Options::storage_bytes`].

#![allow(clippy::cast_possible_truncation, clippy::indexing_slicing)]

use std::collections::{BinaryHeap, VecDeque};

use bounded_unicode::MajorCategory;

use super::{
    BYTES_KEPT, Medium, PossibleBytes, RULES, Reason, Reasons, Review, ReviewClass, ReviewLocation,
    ReviewOutcome, ReviewRequest, Rules, SCALARS_KEPT, SCAN, TAG_TEXT_KEPT, WORD_PROBE_BYTES,
    WordLetters, invisible_reason, wide_rule, word_letters,
};
use crate::accounting::Accounting;
use crate::admission::{Detail, IngressInfo, ORIGINAL_SOURCE};
use crate::execution::StorageAccount;
use crate::matchers::core::{ScalarFacts, rule_bit};
use crate::matchers::dispatcher::{FusedDispatcher, OpenWideStarts};
use crate::matchers::{self, Event, Start};
use crate::stream::{StreamDecoder, StreamEncoding};
use crate::{
    BomMode, Class, Counts, DecompositionTag, Edition, EncodingErrorKind, EncodingFailure,
    Exhaustion, Input, MatchKind, OffsetUnit, OperationError, Options, PolicyMatcher, Resource,
    RuleId, SourceEncoding, Span, range_value,
};

/// Rule bitmask covering all 26 rules in [`RULES`].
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
/// Minimum remaining bytes to re-enter the Tier-1 clean-ASCII fast path from Tier-2.
const TIER1_REENTER_MIN: usize = 32;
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
const fn is_review_clean_ascii(b: u8) -> bool {
    b.wrapping_sub(32) <= 94 || b == b'\n'
}

#[inline]
const fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}')
}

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
const fn tag_payload_ascii(c: char) -> Option<u8> {
    let code = c as u32;
    if code >= 0xE0020 && code <= 0xE007E {
        Some((code - 0xE0000) as u8)
    } else {
        None
    }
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

#[inline]
const fn is_rle_char(c: char) -> Option<usize> {
    match c {
        '\u{200B}' => Some(0),
        '\u{200C}' => Some(1),
        '\u{3000}' => Some(2),
        '\u{2800}' => Some(3),
        '\u{13441}' => Some(4),
        '\u{13442}' => Some(5),
        _ => None,
    }
}

#[inline]
const fn is_rle_by_char(c: char) -> bool {
    is_rle_char(c).is_some()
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

/// O(1) run header for homogeneous RLE bursts (U+200B, U+200C, U+3000, U+2800, U+13441, U+13442).
#[derive(Clone, Copy)]
struct HomogRun {
    dec_start: usize,
    dec_end: usize,
    orig_start: u64,
    scalar_idx: u64,
    line: u64,
    column: u64,
    scalar: char,
    len_utf8: usize,
    len_orig: u64,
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
        Self {
            start_idx: info.scalar_idx,
            end_idx,
            items: info.first_scalars,
            len: info.first_scalars_len,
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

    fn is_some(&self) -> bool {
        !self.0.is_empty()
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

    fn clear(&mut self) {
        self.0.clear();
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

/// One queued narrow or wide finding (possibly RLE-compressed for homogeneous bursts).
#[derive(Clone)]
struct StreamFinding {
    dec_start: usize,
    dec_end: usize,
    orig_start: u64,
    orig_end: u64,
    line: u64,
    column: u64,
    source: u8,
    reason: Reason,
    extra_reasons: u64,
    extra_rules: u32,
    scalars: ScalarPrefix,
    extra: OptBox<LocExtra>,
    repeat_count: u64,
    rle_dec_step: u8,
    rle_orig_step: u8,
}

impl StreamFinding {
    #[inline]
    const fn rle_dec_end(&self) -> usize {
        if self.repeat_count <= 1 {
            self.dec_end
        } else {
            self.dec_start.saturating_add(
                (self.repeat_count as usize).saturating_mul(self.rle_dec_step as usize),
            )
        }
    }

    #[inline]
    fn step_dec(&self) -> usize {
        if self.repeat_count > 1 {
            usize::from(self.rle_dec_step)
        } else {
            self.dec_end.saturating_sub(self.dec_start)
        }
    }

    fn take_first(&mut self) -> StreamFinding {
        if self.repeat_count <= 1 {
            return self.clone();
        }
        let mut first = self.clone();
        first.repeat_count = 1;
        first.dec_end = first.dec_start + usize::from(first.rle_dec_step);
        first.orig_end = first.orig_start + u64::from(first.rle_orig_step);
        first.scalars.end_idx = first.scalars.start_idx + 1;
        first.scalars.len = 1;

        self.dec_start += usize::from(self.rle_dec_step);
        self.orig_start += u64::from(self.rle_orig_step);
        self.column = self.column.saturating_add(1);
        self.scalars.start_idx += 1;
        self.repeat_count -= 1;
        if self.repeat_count == 1 {
            self.dec_end = self.dec_start + usize::from(self.rle_dec_step);
            self.orig_end = self.orig_start + u64::from(self.rle_orig_step);
            self.scalars.end_idx = self.scalars.start_idx + 1;
        }
        first
    }

    fn advance_by(&mut self, k: u64) {
        if k == 0 {
            return;
        }
        let ds = usize::from(self.rle_dec_step);
        let os = u64::from(self.rle_orig_step);
        self.dec_start = self
            .dec_start
            .saturating_add((k as usize).saturating_mul(ds));
        self.orig_start = self.orig_start.saturating_add(k.saturating_mul(os));
        self.column = self.column.saturating_add(k);
        self.scalars.start_idx = self.scalars.start_idx.saturating_add(k);
        self.repeat_count = self.repeat_count.saturating_sub(k);
        if self.repeat_count == 1 {
            self.dec_end = self.dec_start + ds;
            self.orig_end = self.orig_start + os;
            self.scalars.end_idx = self.scalars.start_idx + 1;
        }
    }

    fn can_rle_with(&self, next: &StreamFinding) -> bool {
        if self.source != next.source
            || self.reason != next.reason
            || self.extra_reasons != 0
            || self.extra_rules != 0
            || next.extra_reasons != 0
            || next.extra_rules != 0
            || self.reason.joins_adjacent()
            || self.extra.is_some()
            || next.extra.is_some()
            || next.repeat_count != 1
            || self.scalars.len != 1
            || next.scalars.len != 1
            || self.scalars.items[0] != next.scalars.items[0]
            || self.scalars.items[0] == '\n'
        {
            return false;
        }
        let step = next.dec_end.saturating_sub(next.dec_start);
        let ostep = next.orig_end.saturating_sub(next.orig_start);
        if step == 0 || step > u8::MAX as usize || ostep > u8::MAX as u64 {
            return false;
        }
        if self.repeat_count == 1
            && (self.dec_end - self.dec_start != step || self.orig_end - self.orig_start != ostep)
        {
            return false;
        }
        if self.repeat_count > 1
            && (usize::from(self.rle_dec_step) != step || u64::from(self.rle_orig_step) != ostep)
        {
            return false;
        }
        self.rle_dec_end() == next.dec_start
    }

    fn is_aligned_single(&self, dec_start: usize, step: usize, scalar: char) -> bool {
        self.dec_start == dec_start
            && self.step_dec() == step
            && self.extra.is_none_like()
            && self.scalars.len == 1
            && self.scalars.items[0] == scalar
            && !self.reason.joins_adjacent()
    }
}

impl<T> OptBox<T> {
    fn is_none_like(&self) -> bool {
        self.0.is_empty()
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
    fn new(f: &StreamFinding) -> Self {
        Self {
            start: f.dec_start,
            end: f.dec_end,
            orig_start: f.orig_start,
            orig_end: f.orig_end,
            line: f.line,
            column: f.column,
            best_class: f.reason.class(),
            best_start: f.dec_start,
            best_end: f.dec_end,
            best_orig_start: f.orig_start,
            best_orig_end: f.orig_end,
            best_line: f.line,
            best_column: f.column,
            best_scalars: f.scalars,
            union_scalars: f.scalars,
            reasons: f.reason.bit() | f.extra_reasons,
            rules: source_bit(f.source) | f.extra_rules,
            run_end: f.reason.joins_adjacent().then_some((f.reason, f.dec_end)),
            extra: f.extra.clone(),
        }
    }

    #[inline]
    fn takes(&self, f: &StreamFinding) -> bool {
        f.dec_start < self.end
            || (f.dec_start == self.start && f.dec_end == self.end)
            || self.run_end == Some((f.reason, f.dec_start))
    }

    fn add(&mut self, f: &StreamFinding) -> Result<(), Exhaustion> {
        if f.dec_end > self.end {
            self.end = f.dec_end;
            self.orig_end = f.orig_end;
        }
        self.union_scalars.merge(&f.scalars);
        let class = f.reason.class();
        if class < self.best_class {
            self.best_class = class;
            self.best_start = f.dec_start;
            self.best_end = f.dec_end;
            self.best_orig_start = f.orig_start;
            self.best_orig_end = f.orig_end;
            self.best_line = f.line;
            self.best_column = f.column;
            self.best_scalars = f.scalars;
        } else if class == self.best_class {
            if f.dec_start < self.best_start {
                self.best_start = f.dec_start;
                self.best_orig_start = f.orig_start;
                self.best_line = f.line;
                self.best_column = f.column;
            }
            if f.dec_end > self.best_end {
                self.best_end = f.dec_end;
                self.best_orig_end = f.orig_end;
            }
            self.best_scalars.merge(&f.scalars);
        }
        self.reasons |= f.reason.bit() | f.extra_reasons;
        self.rules |= source_bit(f.source) | f.extra_rules;
        if f.reason.joins_adjacent() {
            self.run_end = Some((f.reason, f.dec_end));
        }
        if let Some(oe) = f.extra.as_ref() {
            self.extra.get_or_insert_with(LocExtra::empty)?.merge(oe);
        }
        Ok(())
    }

    fn finish(&self) -> Result<StreamLoc, Exhaustion> {
        let mut reasons = Reasons(self.reasons);
        if reasons.contains(Reason::BoundaryNonJoiner) {
            reasons = Reasons(reasons.0 & !WARNING_MASK);
        }
        let reason = reasons.iter().next().unwrap_or(Reason::Invisible);
        let (start, end, orig_start, orig_end, line, column, scalars) =
            if self.best_class == reason.class() {
                (
                    self.best_start,
                    self.best_end,
                    self.best_orig_start,
                    self.best_orig_end,
                    self.best_line,
                    self.best_column,
                    self.best_scalars,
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
        let extra = if reason == Reason::MixedScriptWord
            || reason == Reason::VariationSelectors
            || reasons.contains(Reason::TagPayload)
        {
            self.extra.clone()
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

    fn patch_wide(&mut self, w_start: usize, w_end: usize, reason: Reason, source: u8) {
        let quiet_non_joiner =
            self.reason == Reason::BoundaryNonJoiner && self.start == w_start && self.end == w_end;
        if self.start < w_end
            && w_start < self.end
            && (reason.class() >= self.reason.class() || quiet_non_joiner)
        {
            self.secondary |= reason.bit();
            self.secondary &= !self.reason.bit();
            self.rules |= source_bit(source);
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

/// Streaming tally keeping exact counts plus class/reason representatives and top `shown`
/// locations. Allocated lazily inside `OptBox<StreamTally>` so clean text allocates 0 bytes.
struct StreamTally {
    classes: [u64; 6],
    reasons: [u64; Reason::COUNT],
    total: u64,
    best: BinaryHeap<StreamLoc>,
    shown: usize,
    first: [Option<StreamLoc>; Reason::COUNT],
    max_narrow_end_kept: usize,
}

impl StreamTally {
    fn new(shown: usize) -> Self {
        Self {
            classes: [0; 6],
            reasons: [0; Reason::COUNT],
            total: 0,
            best: BinaryHeap::new(),
            shown,
            first: [const { None }; Reason::COUNT],
            max_narrow_end_kept: 0,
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
        if loc.is_narrow && loc.end > self.max_narrow_end_kept {
            self.max_narrow_end_kept = loc.end;
        }
        let first = self
            .first
            .get_mut(loc.reason.index())
            .ok_or(Exhaustion::Internal)?;
        if first
            .as_ref()
            .is_none_or(|kept| (loc.start, loc.end) < (kept.start, kept.end))
        {
            *first = Some(loc.clone());
        }
        if self.shown == 0 {
            return Ok(());
        }
        if self.best.len() >= self.shown {
            match self.best.peek() {
                Some(worst) if loc < *worst => {
                    self.best.pop();
                }
                _ => return Ok(()),
            }
        } else {
            self.best
                .try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
        }
        self.best.push(loc);
        Ok(())
    }

    fn patch_narrow_with_wide(&mut self, w_start: usize, w_end: usize, reason: Reason, source: u8) {
        if w_start >= self.max_narrow_end_kept {
            return;
        }
        for slot in self.first.iter_mut().flatten() {
            if slot.is_narrow {
                slot.patch_wide(w_start, w_end, reason, source);
            }
        }
        if !self.best.is_empty() {
            let mut items = std::mem::take(&mut self.best).into_vec();
            for item in &mut items {
                if item.is_narrow {
                    item.patch_wide(w_start, w_end, reason, source);
                }
            }
            self.best = BinaryHeap::from(items);
        }
    }

    fn merge_from(&mut self, other: &mut StreamTally) -> Result<(), Exhaustion> {
        for (dst, &src) in self.classes.iter_mut().zip(other.classes.iter()) {
            *dst = dst.saturating_add(src);
        }
        for (dst, &src) in self.reasons.iter_mut().zip(other.reasons.iter()) {
            *dst = dst.saturating_add(src);
        }
        self.total = self.total.saturating_add(other.total);
        self.max_narrow_end_kept = self.max_narrow_end_kept.max(other.max_narrow_end_kept);
        for (dst, src_opt) in self.first.iter_mut().zip(other.first.iter_mut()) {
            if let Some(src) = src_opt.take()
                && dst
                    .as_ref()
                    .is_none_or(|kept| (src.start, src.end) < (kept.start, kept.end))
            {
                *dst = Some(src);
            }
        }
        for loc in other.best.drain() {
            if self.shown == 0 {
                break;
            }
            if self.best.len() >= self.shown {
                match self.best.peek() {
                    Some(worst) if loc < *worst => {
                        self.best.pop();
                    }
                    _ => continue,
                }
            } else {
                self.best
                    .try_reserve(1)
                    .map_err(|_| Exhaustion::AllocationFailed)?;
            }
            self.best.push(loc);
        }
        Ok(())
    }

    fn into_shown(self) -> Result<Vec<StreamLoc>, Exhaustion> {
        let mut chosen: Vec<StreamLoc> = Vec::new();
        chosen
            .try_reserve_exact(self.shown.min(Reason::COUNT + self.best.len()))
            .map_err(|_| Exhaustion::AllocationFailed)?;
        let class_representatives = ReviewClass::ALL.iter().filter_map(|&class| {
            Reason::ALL
                .iter()
                .filter(|reason| reason.class() == class)
                .find_map(|reason| self.first.get(reason.index()).and_then(Option::as_ref))
                .cloned()
        });
        let reason_representatives = self.first.iter().flatten().cloned();
        let mut best = self.best.into_vec();
        best.sort_unstable();
        for loc in class_representatives
            .chain(reason_representatives)
            .chain(best)
        {
            if chosen.len() >= self.shown {
                break;
            }
            if !chosen.contains(&loc) {
                chosen.push(loc);
            }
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

/// Run of direction marks (`U+200E`, `U+200F`, `U+061C`) awaiting the first scalar after the run
/// to decide `DirectionMarkInWord` vs `DirectionMark`.
struct DirMarkRun {
    before_letter_or_digit: bool,
    run_start_dec: usize,
    run_end_dec: usize,
    head: Vec<DirMarkEntry>,
    head_cap: usize,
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
/// only if Tier-1 exits into Tier-2 mid-word.
#[derive(Clone, Copy)]
struct PendingAsciiWord {
    start_info: StartInfo,
    last_letter_end: usize,
    last_letter_snap: ScalarSnap,
    buf: [u8; WORD_PROBE_BYTES],
    len: usize,
    too_long: bool,
}

impl PendingAsciiWord {
    fn start(snap: ScalarSnap, b: u8) -> Self {
        let mut buf = [0u8; WORD_PROBE_BYTES];
        buf[0] = b;
        Self {
            start_info: StartInfo::from_snap(snap),
            last_letter_end: snap.dec_end,
            last_letter_snap: snap,
            buf,
            len: 1,
            too_long: false,
        }
    }

    fn push(&mut self, b: u8, snap: ScalarSnap, is_letter: bool) {
        if self.len < WORD_PROBE_BYTES && !self.too_long {
            if let Some(slot) = self.buf.get_mut(self.len) {
                *slot = b;
                self.len += 1;
            }
        } else {
            self.too_long = true;
        }
        if let Ok(ch) = char::try_from(u32::from(b)) {
            self.start_info.push_scalar(ch);
        }
        if is_letter {
            self.last_letter_end = snap.dec_end;
            self.last_letter_snap = snap;
        }
    }
}

/// State held while `OuterWhitespaceMachine` is open so wide-only runs inside outer whitespace
/// collapse correctly with `OuterWhitespace` (e.g., `" \u{0301}\u{0316}"`) and wide findings in
/// mid-text whitespace runs group together (e.g., `"abc  \ndef"`).
struct PendingOuterWs {
    start_dec: usize,
    narrow_seen: bool,
    tally: OptBox<StreamTally>,
    wide_group: Option<StreamGroup>,
    collapsed_reasons: u64,
    collapsed_rules: u32,
}

impl PendingOuterWs {
    fn flush_to_main(
        &mut self,
        main_tally: &mut OptBox<StreamTally>,
        shown: usize,
    ) -> Result<(), Exhaustion> {
        if let Some(done) = self.wide_group.take() {
            let loc = done.finish()?;
            let t = self.tally.get_or_insert_with(|| StreamTally::new(shown))?;
            t.record(loc)?;
        }
        if let Some(mut pt) = self.tally.0.pop() {
            let mt = main_tally.get_or_insert_with(|| StreamTally::new(shown))?;
            mt.merge_from(&mut pt)?;
        }
        Ok(())
    }
}

/// Wide-rule open-interval attachment tracker.
#[derive(Clone, Copy)]
struct OpenWideTrack {
    start: usize,
    last_end: usize,
    reason: Reason,
    attached: bool,
}

impl OpenWideTrack {
    fn note_narrow(&mut self, loc: &StreamLoc) {
        if self.attached {
            return;
        }
        let quiet_non_joiner = loc.reason == Reason::BoundaryNonJoiner
            && loc.start == self.start
            && loc.end == self.last_end;
        if loc.start < self.last_end
            && self.start < loc.end
            && (self.reason.class() >= loc.reason.class() || quiet_non_joiner)
        {
            self.attached = true;
        }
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
    last_byte: Option<u8>,
    last3_ascii: [Option<char>; 3],
    prev_non_mark: Option<char>,
    prev_non_mark_is_ld: bool,
    prev_non_mark_is_letter: bool,
    prev_non_mark_is_non_cjk_ld: bool,
    cjk_scripts: bounded_unicode::ScriptSet,
    file_start_info: StartInfo,

    // Rule counts.
    rule_counts: [u64; RULES.len()],
    has_any_narrow: bool,
    leading_bom_is_shebang: bool,

    // Context trackers.
    pending_bom: Option<PendingLeadingBom>,
    pending_styled: Option<PendingStyled>,
    dir_mark_run: Option<DirMarkRun>,
    last_dir_run: Option<(usize, usize, Reason)>,
    pending_ascii_word: Option<PendingAsciiWord>,

    // ZWNJ boundary tracker.
    prev_non_zwnj_is_virama: bool,
    zwnj_left_win: [ZwnjSideKind; NON_JOINER_REACH + 1],
    zwnj_left_len: usize,
    zwnj_runs: VecDeque<ZwnjBoundaryRun>,
    zwnj_runs_cap: usize,
    pending_zwnj_debris: VecDeque<StreamFinding>,
    pending_zwnj_debris_cap: usize,

    // Recent scalar snapshots + homogeneous RLE run caches + delayed snapshots.
    recent: [ScalarSnap; RECENT_SNAPS],
    recent_head: usize,
    recent_len: usize,
    homog_runs: [Option<HomogRun>; 6],
    delayed_snaps: VecDeque<ScalarSnap>,
    delayed_snaps_cap: usize,

    // Wide rule start metadata.
    outer_ws_start: Option<StartInfo>,
    line_end_ws_start: Option<StartInfo>,
    repeated_spaces_start: Option<StartInfo>,
    detached_marks_start: Option<StartInfo>,
    excessive_marks_start: Option<StartInfo>,
    non_nfc_start: Option<StartInfo>,
    tag_payload_start: Option<(StartInfo, TagPrefix)>,
    emoji_cluster_start: Option<StartInfo>,
    inv_tag_cache: Option<(StartInfo, TagPrefix, usize)>,
    word_a_info: Option<(StartInfo, ScalarSnap, [u8; WORD_PROBE_BYTES], usize, bool)>,
    word_b_info: Option<(StartInfo, ScalarSnap, [u8; WORD_PROBE_BYTES], usize, bool)>,

    // Outer-whitespace line-ending detection (for final_line_ending suppression).
    outer_ws_only_lf: bool,
    outer_ws_only_crlf: bool,
    outer_ws_len: usize,
    pending_blank: Option<(u8, usize, usize)>,

    // Open-wide attachment tracking for in-flight narrow flushes.
    open_wide_tracks: [Option<OpenWideTrack>; 7],
    open_wide_any: bool,
    pending_wide_patches: VecDeque<(StreamFinding, bool)>,
    pending_wide_patches_cap: usize,
    pending_eof_wide: VecDeque<(RuleId, StreamFinding)>,
    pending_eof_wide_cap: usize,

    // Sweep-line queues and tallies.
    narrow_queue: VecDeque<StreamFinding>,
    narrow_queue_cap: usize,
    narrow_group: Option<StreamGroup>,
    wide_queue: VecDeque<StreamFinding>,
    wide_queue_cap: usize,
    wide_group: Option<StreamGroup>,
    pending_outer_ws: Option<PendingOuterWs>,
    main_tally: OptBox<StreamTally>,
}

/// Chunk-invariant single-pass streaming reviewer for `review@1`.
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
                last_byte: None,
                last3_ascii: [None; 3],
                prev_non_mark: None,
                prev_non_mark_is_ld: false,
                prev_non_mark_is_letter: false,
                prev_non_mark_is_non_cjk_ld: false,
                cjk_scripts: matchers::context::cjk_scripts(edition),
                file_start_info: StartInfo::EMPTY,
                rule_counts: [0; RULES.len()],
                has_any_narrow: false,
                leading_bom_is_shebang: false,
                pending_bom: None,
                pending_styled: None,
                dir_mark_run: None,
                last_dir_run: None,
                pending_ascii_word: None,
                prev_non_zwnj_is_virama: false,
                zwnj_left_win: [ZwnjSideKind::Blocker; NON_JOINER_REACH + 1],
                zwnj_left_len: 0,
                zwnj_runs: VecDeque::new(),
                zwnj_runs_cap: 0,
                pending_zwnj_debris: VecDeque::new(),
                pending_zwnj_debris_cap: 0,
                recent: [ScalarSnap::EMPTY; RECENT_SNAPS],
                recent_head: 0,
                recent_len: 0,
                homog_runs: [None; 6],
                delayed_snaps: VecDeque::new(),
                delayed_snaps_cap: 0,
                outer_ws_start: None,
                line_end_ws_start: None,
                repeated_spaces_start: None,
                detached_marks_start: None,
                excessive_marks_start: None,
                non_nfc_start: None,
                tag_payload_start: None,
                emoji_cluster_start: None,
                inv_tag_cache: None,
                word_a_info: None,
                word_b_info: None,
                outer_ws_only_lf: false,
                outer_ws_only_crlf: false,
                outer_ws_len: 0,
                pending_blank: None,
                open_wide_tracks: [None; 7],
                open_wide_any: false,
                pending_wide_patches: VecDeque::new(),
                pending_wide_patches_cap: 0,
                pending_eof_wide: VecDeque::new(),
                pending_eof_wide_cap: 0,
                narrow_queue: VecDeque::new(),
                narrow_queue_cap: 0,
                narrow_group: None,
                wide_queue: VecDeque::new(),
                wide_queue_cap: 0,
                wide_group: None,
                pending_outer_ws: None,
                main_tally: OptBox::none(),
            },
        }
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
        let Some(mut decoder) = self.decoder.take() else {
            return Err(OperationError::Internal);
        };
        let mut feed_err: Option<OperationError> = None;
        let dec_res = decoder.feed(bytes, |chunk| {
            if feed_err.is_none()
                && let Err(err) = self.feed_decoded_chunk(chunk)
            {
                feed_err = Some(err);
            }
        });
        self.decoder = Some(decoder);
        if let Some(err) = feed_err {
            return Err(err);
        }
        if let Err(failure) = dec_res {
            self.encoding_failure = failure.to_encoding_failure();
            if self.encoding_failure.is_none() {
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

        // Release any pending Tier-1 ASCII word (pure ASCII single-script word can never fail).
        self.state.pending_ascii_word = None;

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
    fn can_enter_tier1(&self) -> bool {
        self.dispatcher.is_idle_for_review_tier1() && self.state.can_enter_tier1()
    }

    fn process_str(&mut self, text: &str) -> Result<(), Exhaustion> {
        let mut rest = text;
        while !rest.is_empty() {
            if self.can_enter_tier1() {
                let consumed = self.state.skim_clean_ascii(rest, &mut self.dispatcher);
                if consumed > 0 {
                    rest = rest.get(consumed..).unwrap_or("");
                    if rest.is_empty() {
                        return Ok(());
                    }
                }
            }
            if self.state.pending_ascii_word.is_some() {
                self.state
                    .flush_pending_ascii_word_for_tier2(&mut self.dispatcher);
            }

            let mut chars = rest.chars();
            let mut reenter: Option<&str> = None;
            while let Some(scalar) = chars.next() {
                self.step_scalar_tier2(scalar)?;
                let rem = chars.as_str();
                if rem.len() >= TIER1_REENTER_MIN
                    && self.can_enter_tier1()
                    && rem
                        .as_bytes()
                        .first()
                        .is_some_and(|&b| is_review_clean_ascii(b))
                {
                    reenter = Some(rem);
                    break;
                }
            }
            match reenter {
                Some(rem) => rest = rem,
                None => return Ok(()),
            }
        }
        Ok(())
    }

    fn step_scalar_tier2(&mut self, scalar: char) -> Result<(), Exhaustion> {
        let state = &mut self.state;
        let at = state.dec_offset;
        let len_utf8 = scalar.len_utf8();
        let end = at + len_utf8;
        let len_utf16 = scalar.len_utf16() as u64;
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
        if let Some(slot_idx) = is_rle_char(scalar) {
            match &mut state.homog_runs[slot_idx] {
                Some(run) if run.dec_end == at => {
                    run.dec_end = end;
                }
                slot => {
                    *slot = Some(HomogRun {
                        dec_start: at,
                        dec_end: end,
                        orig_start,
                        scalar_idx,
                        line,
                        column,
                        scalar,
                        len_utf8,
                        len_orig,
                    });
                }
            }
        }

        // Update cumulative tag payload and VS byte counts, plus inv_tag_cache, before dispatch.
        let tag_ascii = tag_payload_ascii(scalar);
        if tag_ascii.is_some() {
            state.cum_tag_payloads = state.cum_tag_payloads.saturating_add(1);
        }
        let is_tag_scalar = matches!(scalar, '\u{E0001}' | '\u{E0020}'..='\u{E007F}');
        if is_tag_scalar {
            match &mut state.inv_tag_cache {
                Some((info, tp, last_end)) if *last_end == snap.dec_start => {
                    info.push_scalar(scalar);
                    if let Some(a) = tag_ascii {
                        tp.push(a);
                    }
                    *last_end = snap.dec_end;
                }
                slot => {
                    let mut tp = TagPrefix::new(snap.tag_idx);
                    if let Some(a) = tag_ascii {
                        tp.push(a);
                    }
                    *slot = Some((StartInfo::from_snap(snap), tp, snap.dec_end));
                }
            }
        }
        let vs_b = vs_byte(scalar);
        if vs_b.is_some() {
            state.cum_vs_bytes = state.cum_vs_bytes.saturating_add(1);
        }

        // Save pre-step state.
        let prev_open = self.dispatcher.open_wide_starts();
        let prev_outer_ws_open = prev_open.outer_ws.is_some();
        let prev_non_mark = state.prev_non_mark;
        let prev_non_mark_is_ld = state.prev_non_mark_is_ld;
        let prev_non_mark_is_letter = state.prev_non_mark_is_letter;
        let prev_non_mark_is_non_cjk_ld = state.prev_non_mark_is_non_cjk_ld;
        let prev_non_zwnj_is_virama = state.prev_non_zwnj_is_virama;
        let (zwnj_left_arabic, zwnj_left_dist) = state.current_zwnj_left();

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

        let mut acct = Accounting::new(Some(&mut self.storage));

        // Update PendingLeadingBom before dispatch so leading 0..3 events merge into it or read
        // the resolved `leading_bom_is_shebang`.
        if at == 0 && scalar == '\u{FEFF}' {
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
                let f = StreamFinding {
                    dec_start: 0,
                    dec_end: 3,
                    orig_start: 0,
                    orig_end: bom.orig_end,
                    line: 1,
                    column: 1,
                    source: SCAN,
                    reason,
                    extra_reasons: 0,
                    extra_rules: 0,
                    scalars: ScalarPrefix::single(0, '\u{FEFF}'),
                    extra: OptBox::none(),
                    repeat_count: 1,
                    rle_dec_step: 0,
                    rle_orig_step: 0,
                };
                state.push_narrow_finding_with_rules(f, bom.rules, &mut acct)?;
            } else {
                state.pending_bom = Some(bom);
            }
        }

        // Update DirMarkRun before dispatch so DIRECTION_MARKS_V1 / PASTE_DEBRIS_V1 events
        // emitted during this scalar attach directly to the open or just-closed run.
        if is_direction_mark(scalar) {
            state.push_dir_mark(scalar, snap, prev_non_mark_is_ld, &mut acct)?;
        } else if state.dir_mark_run.is_some() {
            let after_ld = matches!(
                state.edition.unicode().major_category(scalar),
                MajorCategory::Letter | MajorCategory::Number
            );
            state.flush_dir_mark_run(after_ld, &mut acct)?;
        }

        // Advance dispatcher and handle rule events DIRECTLY (zero intermediate event Vec!).
        let facts = self.dispatcher.step_scalar_with_facts(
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
                    prev_non_mark_is_letter,
                    prev_non_mark_is_non_cjk_ld,
                    false,
                    a,
                )
            },
        )?;
        let post_open = self.dispatcher.open_wide_starts();

        // Update counts.
        state.dec_offset = end;
        state.orig_offset = orig_end;
        state.scalars = scalar_idx.saturating_add(1);
        state.utf16_units = state.utf16_units.saturating_add(len_utf16);
        if facts.is_cluster_start {
            state.graphemes = state.graphemes.saturating_add(1);
        }
        if scalar == '\n' {
            state.line = line.saturating_add(1);
            state.column = 1;
        } else {
            state.column = column.saturating_add(1);
        }
        state.last_byte = if len_utf8 == 1 {
            Some(scalar as u8)
        } else {
            None
        };
        if len_utf8 == 1 && is_review_clean_ascii(scalar as u8) {
            state.last3_ascii = [state.last3_ascii[1], state.last3_ascii[2], Some(scalar)];
        } else {
            state.last3_ascii = [None; 3];
        }

        // Push to delayed_snaps only when an active narrow machine might delay non-RLE emissions.
        // Tag scalars are tracked in O(1) by `tag_payload_start` and `inv_tag_cache`.
        if (prev_open.needs_delayed_snaps || post_open.needs_delayed_snaps)
            && !is_rle_by_char(scalar)
            && !is_tag_scalar
        {
            acct.push_tracked_deque(&mut state.delayed_snaps, &mut state.delayed_snaps_cap, snap)?;
        }

        // Update active wide start infos and word buffers.
        state.update_wide_starts_after_scalar(scalar, facts, snap, tag_ascii, prev_open, post_open);

        // Resolve PendingStyled against the first non-mark scalar after it.
        // Note: if `scalar` itself was a styled char, handle_rule_event pushed it into
        // `pending_styled` ONLY after checking `prev_non_mark`, so we only resolve a styled char
        // whose `dec_start < at`!
        if let Some(ps) = state.pending_styled.take() {
            if ps.finding.dec_start < at && !facts.is_mark() {
                let bad_after = if ps.non_cjk_or_digit {
                    state.is_non_cjk_letter_or_decimal_digit(scalar, facts)
                } else {
                    facts.major_category() == MajorCategory::Letter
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

        // Update ZWNJ boundary tracker.
        let side_kind = state.zwnj_side_kind(scalar, facts);
        if scalar == '\u{200C}' {
            if let Some(last) = state.zwnj_runs.back_mut()
                && last.dec_end == at
            {
                last.dec_end = end;
            } else {
                let run = ZwnjBoundaryRun {
                    dec_start: at,
                    dec_end: end,
                    after_virama: prev_non_zwnj_is_virama,
                    left_arabic: zwnj_left_arabic,
                    left_dist: zwnj_left_dist,
                    right_arabic: None,
                    right_dist: 0,
                };
                acct.push_tracked_deque(&mut state.zwnj_runs, &mut state.zwnj_runs_cap, run)?;
            }
        } else {
            for run in &mut state.zwnj_runs {
                if run.right_arabic.is_some() {
                    continue;
                }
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
            state.prev_non_zwnj_is_virama = matchers::context::is_virama(state.edition, scalar);
        }
        state.push_zwnj_left(side_kind);
        state.drain_pending_zwnj_debris(false, &mut acct)?;

        // Update prev_non_mark.
        if !facts.is_mark() {
            state.prev_non_mark = Some(scalar);
            state.prev_non_mark_is_ld = matches!(
                facts.major_category(),
                MajorCategory::Letter | MajorCategory::Number
            );
            state.prev_non_mark_is_letter = facts.major_category() == MajorCategory::Letter;
            state.prev_non_mark_is_non_cjk_ld =
                state.is_non_cjk_letter_or_decimal_digit(scalar, facts);
        }

        // Run SCAN on this scalar.
        state.handle_scan_scalar(scalar, facts, snap, vs_b, &mut acct)?;

        // Drain wide findings emitted during this scalar AFTER all same-scalar narrow events
        // (including delayed rule events, dir marks, styled chars, ZWNJ debris, and SCAN) have
        // entered `narrow_queue` and flipped `pending_outer_ws.narrow_seen` if needed.
        let wm_before_wide = state.narrow_watermark(&self.dispatcher);
        while let Some((rule, wf)) = state.pending_eof_wide.pop_front() {
            state.finish_wide_finding(rule, wf, false, wm_before_wide, &mut acct)?;
        }
        if state.pending_eof_wide_cap > 16 {
            acct.release_tracked_deque(
                &mut state.pending_eof_wide,
                &mut state.pending_eof_wide_cap,
            );
        }

        // Record PendingOuterWs start when OuterWhitespaceMachine opens, and resolve it
        // immediately if OuterWhitespaceMachine closed without firing (non-zero start offset).
        if !prev_outer_ws_open && let Some(ws_start) = post_open.outer_ws {
            state.pending_outer_ws = Some(PendingOuterWs {
                start_dec: ws_start,
                narrow_seen: false,
                tally: OptBox::none(),
                wide_group: None,
                collapsed_reasons: 0,
                collapsed_rules: 0,
            });
        } else if prev_outer_ws_open && post_open.outer_ws.is_none() {
            state.resolve_pending_outer_ws(&mut acct)?;
        }

        // Refresh open_wide_tracks and drain safe sweep-line items.
        state.refresh_open_wide_tracks(post_open, end);
        let wm = state.narrow_watermark(&self.dispatcher);
        state.flush_safe_narrow_wm(false, wm, &mut acct)?;
        state.drain_pending_wide_patches(false, wm, &mut acct)?;
        state.flush_safe_wide(false, &mut acct)?;
        state.prune_delayed_and_zwnj(post_open, &mut acct);
        Ok(())
    }

    fn finish_inner(&mut self, ingress: IngressInfo) -> Result<Review, Exhaustion> {
        let state = &mut self.state;
        let mut acct = Accounting::new(Some(&mut self.storage));

        // Flush leading BOM if text ended in < 2 scalars after U+FEFF.
        if let Some(bom) = state.pending_bom.take() {
            let is_shebang = bom.seen_len == 2 && bom.seen[0] == '#' && bom.seen[1] == '!';
            state.leading_bom_is_shebang = is_shebang;
            let f = StreamFinding {
                dec_start: 0,
                dec_end: 3,
                orig_start: 0,
                orig_end: bom.orig_end,
                line: 1,
                column: 1,
                source: SCAN,
                reason: state.leading_bom_reason(is_shebang),
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::single(0, '\u{FEFF}'),
                extra: OptBox::none(),
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            };
            state.push_narrow_finding_with_rules(f, bom.rules, &mut acct)?;
        }

        // Resolve any pending styled scalar at EOF -> Typography.
        if let Some(ps) = state.pending_styled.take() {
            let mut f = ps.finding;
            f.reason = Reason::Typography;
            state.push_narrow_finding(f, &mut acct)?;
        }

        // Flush any open DirMarkRun at EOF (`after = None` -> DirectionMark).
        state.flush_dir_mark_run(false, &mut acct)?;

        // Finalize any unresolved ZWNJ boundary runs at EOF.
        for run in &mut state.zwnj_runs {
            if run.right_arabic.is_none() {
                run.right_arabic = Some(None);
            }
        }

        // Finish all FusedDispatcher rule machines directly into ReviewState (zero intermediate Vec!).
        let prev_non_mark = state.prev_non_mark;
        let prev_non_mark_is_letter = state.prev_non_mark_is_letter;
        let prev_non_mark_is_non_cjk_ld = state.prev_non_mark_is_non_cjk_ld;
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
                    prev_non_mark_is_letter,
                    prev_non_mark_is_non_cjk_ld,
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
        state.flush_safe_wide(true, &mut acct)?;

        // Build final counts and materialize ReviewLocation only for the <= shown locations.
        let counts = Counts {
            bytes: state.dec_offset,
            scalars: usize::try_from(state.scalars).map_err(|_| Exhaustion::Internal)?,
            utf16_units: usize::try_from(state.utf16_units).map_err(|_| Exhaustion::Internal)?,
            graphemes: usize::try_from(state.graphemes).map_err(|_| Exhaustion::Internal)?,
            unicode_version: state.edition.unicode_version(),
        };
        let (classes, reasons, total, shown_locs) = match state.main_tally.0.pop() {
            Some(tally) => {
                let classes = tally.classes;
                let reasons = tally.reasons;
                let total = tally.total;
                let shown_locs = tally.into_shown()?;
                (classes, reasons, total, shown_locs)
            }
            None => ([0; 6], [0; Reason::COUNT], 0, Vec::new()),
        };

        let mut locations = Vec::new();
        locations
            .try_reserve_exact(shown_locs.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        for loc in shown_locs {
            let span = Span::new(ORIGINAL_SOURCE, loc.orig_start, loc.orig_end)
                .ok_or(Exhaustion::Internal)?;
            let mut kept_items = Vec::new();
            let klen = usize::from(loc.scalars.len);
            kept_items
                .try_reserve_exact(klen)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            for &ch in loc.scalars.items.iter().take(klen) {
                kept_items.push(ch);
            }
            let scalars = Detail::new(kept_items, loc.scalars.total());
            let all_reasons = Reasons(loc.secondary | loc.reason.bit());
            let tags = if all_reasons.contains(Reason::TagPayload) {
                loc.extra
                    .as_ref()
                    .and_then(|e| e.tags)
                    .map(TagPrefix::to_tag_text)
                    .transpose()?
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
        acct.release_tracked_deque(&mut state.delayed_snaps, &mut state.delayed_snaps_cap);
        acct.release_tracked_deque(&mut state.zwnj_runs, &mut state.zwnj_runs_cap);
        acct.release_tracked_deque(
            &mut state.pending_zwnj_debris,
            &mut state.pending_zwnj_debris_cap,
        );
        acct.release_tracked_deque(&mut state.narrow_queue, &mut state.narrow_queue_cap);
        acct.release_tracked_deque(&mut state.wide_queue, &mut state.wide_queue_cap);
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
            locations: Detail::new(locations, total),
        })
    }
}

impl ReviewState {
    #[inline]
    fn can_enter_tier1(&self) -> bool {
        self.pending_bom.is_none()
            && self.pending_styled.is_none()
            && self.dir_mark_run.is_none()
            && self.pending_zwnj_debris.is_empty()
            && self.pending_outer_ws.is_none()
            && self.narrow_queue.is_empty()
            && self.narrow_group.is_none()
            && self.wide_queue.is_empty()
            && self.wide_group.is_none()
            && self.pending_wide_patches.is_empty()
            && !self.open_wide_any
            && self.zwnj_runs.is_empty()
    }

    /// Tier-1 32-byte clean-ASCII skim (printable ASCII `0x20..=0x7E` and `U+000A`, stopping
    /// before double space, space before LF, or any other byte, and backing up over trailing
    /// spaces/LFs so outer/line-end/repeated whitespace machines stay idle).
    fn skim_clean_ascii(&mut self, rest: &str, dispatcher: &mut FusedDispatcher<'static>) -> usize {
        let bytes = rest.as_bytes();
        if bytes.is_empty() {
            return 0;
        }
        let first = bytes[0];
        if !is_review_clean_ascii(first) {
            return 0;
        }
        if self.dec_offset == 0 && (first == b' ' || first == b'\n') {
            return 0;
        }
        let prev0 = self.last_byte.unwrap_or(b'a');
        if prev0 == b' ' && (first == b' ' || first == b'\n') {
            return 0;
        }

        let len = bytes.len();
        let (chunks, _) = bytes.as_chunks::<32>();
        let mut clean_chunks = 0usize;
        let mut lf_total = 0u64;

        // 256-byte blocks (8 x 32 B) with lane-wise wrapping_add so release overflow-checks
        // never inject per-byte branches inside the SIMD loop.
        let mut block_start = 0usize;
        while block_start < chunks.len() {
            let block_end = (block_start + 8).min(chunks.len());
            let mut bad_acc = [0u8; 32];
            let mut lf_acc = [0u8; 32];
            let Some(block) = chunks.get(block_start..block_end) else {
                break;
            };
            let mut chunk_prev = if block_start == 0 {
                prev0
            } else {
                bytes.get(block_start * 32 - 1).copied().unwrap_or(b'a')
            };
            for (ci, chunk) in block.iter().enumerate() {
                let mut prev_b = chunk_prev;
                for ((b_dst, l_dst), &b) in
                    bad_acc.iter_mut().zip(lf_acc.iter_mut()).zip(chunk.iter())
                {
                    let outside = u8::from(b.wrapping_sub(32) > 94) & u8::from(b != b'\n');
                    let bad_pair = u8::from(prev_b == b' ') & u8::from(b == b' ' || b == b'\n');
                    *b_dst |= outside | bad_pair;
                    *l_dst = l_dst.wrapping_add(u8::from(b == b'\n'));
                    prev_b = b;
                }
                chunk_prev = bytes
                    .get((block_start + ci + 1) * 32 - 1)
                    .copied()
                    .unwrap_or(b'a');
            }
            let mut block_bad = 0u8;
            for &v in &bad_acc {
                block_bad |= v;
            }
            if block_bad == 0 {
                for &v in &lf_acc {
                    lf_total = lf_total.wrapping_add(u64::from(v));
                }
                clean_chunks = block_end;
                block_start = block_end;
            } else {
                let mut p = if block_start == 0 {
                    prev0
                } else {
                    bytes.get(block_start * 32 - 1).copied().unwrap_or(b'a')
                };
                for chunk in block {
                    let mut chunk_bad = 0u8;
                    let mut chunk_lf = 0u8;
                    for &b in chunk {
                        let outside = u8::from(b.wrapping_sub(32) > 94) & u8::from(b != b'\n');
                        let bad_pair = u8::from(p == b' ') & u8::from(b == b' ' || b == b'\n');
                        chunk_bad |= outside | bad_pair;
                        chunk_lf = chunk_lf.wrapping_add(u8::from(b == b'\n'));
                        p = b;
                    }
                    if chunk_bad != 0 {
                        break;
                    }
                    lf_total = lf_total.wrapping_add(u64::from(chunk_lf));
                    clean_chunks += 1;
                }
                break;
            }
        }

        let mut consumed = clean_chunks * 32;
        let mut p = if consumed == 0 {
            prev0
        } else {
            bytes.get(consumed - 1).copied().unwrap_or(b'a')
        };
        if let Some(tail) = bytes.get(consumed..len) {
            for &b in tail {
                if !is_review_clean_ascii(b) || (p == b' ' && (b == b' ' || b == b'\n')) {
                    break;
                }
                consumed += 1;
                lf_total = lf_total.wrapping_add(u64::from(b == b'\n'));
                p = b;
            }
        }

        // Back up over any trailing spaces or LFs so OuterWhitespace (and final_line_ending),
        // LineEndWhitespace, and RepeatedSpaces stay idle.
        while consumed > 0 {
            let last = bytes.get(consumed - 1).copied().unwrap_or(0);
            if last == b' ' || last == b'\n' {
                if last == b'\n' {
                    lf_total = lf_total.saturating_sub(1);
                }
                consumed -= 1;
            } else {
                break;
            }
        }
        if consumed == 0 {
            return 0;
        }

        let Some(slice) = bytes.get(..consumed) else {
            return 0;
        };
        if usize::from(self.file_start_info.first_scalars_len) < SCALARS_CAP {
            for &b in slice {
                if usize::from(self.file_start_info.first_scalars_len) >= SCALARS_CAP {
                    break;
                }
                self.file_start_info.push_scalar(char::from(b));
            }
        }
        let base_dec = self.dec_offset;
        let base_orig = self.orig_offset;
        let base_scalar = self.scalars;
        let scale = self.orig_unit_scale;
        let count_u64 = u64::try_from(consumed).unwrap_or(u64::MAX);

        let prev_line = self.line;
        let prev_col = self.column;
        let (new_line, new_col) = if lf_total > 0 {
            let last_lf = slice.iter().rposition(|&b| b == b'\n').unwrap_or(0);
            (
                prev_line.saturating_add(lf_total),
                1 + u64::try_from(consumed - 1 - last_lf).unwrap_or(0),
            )
        } else {
            (prev_line, prev_col.saturating_add(count_u64))
        };

        let is_word_join = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let mut run_len = 0usize;
        while run_len < consumed {
            let b = slice[consumed - 1 - run_len];
            if !is_word_join(b) {
                break;
            }
            run_len += 1;
        }
        if run_len == 0 {
            self.pending_ascii_word = None;
        } else if run_len < consumed {
            let w_start = consumed - run_len;
            let mut found_letter: Option<PendingAsciiWord> = None;
            let w_line = new_line;
            let w_col = new_col.saturating_sub(run_len as u64).max(1);
            for (k, &b) in slice[w_start..].iter().enumerate() {
                if b.is_ascii_alphabetic() {
                    let dec_s = base_dec + w_start + k;
                    let orig_s =
                        base_orig.saturating_add(((w_start + k) as u64).saturating_mul(scale));
                    let snap = ScalarSnap {
                        scalar: char::from(b),
                        dec_start: dec_s,
                        dec_end: dec_s + 1,
                        orig_start: orig_s,
                        orig_end: orig_s.saturating_add(scale),
                        scalar_idx: base_scalar.saturating_add((w_start + k) as u64),
                        line: w_line,
                        column: w_col.saturating_add(k as u64),
                        tag_idx: self.cum_tag_payloads,
                        vs_idx: self.cum_vs_bytes,
                    };
                    if let Some(word) = &mut found_letter {
                        word.push(b, snap, true);
                    } else {
                        found_letter = Some(PendingAsciiWord::start(snap, b));
                    }
                } else if let Some(word) = &mut found_letter {
                    let dec_s = base_dec + w_start + k;
                    let orig_s =
                        base_orig.saturating_add(((w_start + k) as u64).saturating_mul(scale));
                    let snap = ScalarSnap {
                        scalar: char::from(b),
                        dec_start: dec_s,
                        dec_end: dec_s + 1,
                        orig_start: orig_s,
                        orig_end: orig_s.saturating_add(scale),
                        scalar_idx: base_scalar.saturating_add((w_start + k) as u64),
                        line: w_line,
                        column: w_col.saturating_add(k as u64),
                        tag_idx: self.cum_tag_payloads,
                        vs_idx: self.cum_vs_bytes,
                    };
                    word.push(b, snap, false);
                }
            }
            self.pending_ascii_word = found_letter;
        } else {
            for (k, &b) in slice.iter().enumerate() {
                let dec_s = base_dec + k;
                let orig_s = base_orig.saturating_add((k as u64).saturating_mul(scale));
                let snap = ScalarSnap {
                    scalar: char::from(b),
                    dec_start: dec_s,
                    dec_end: dec_s + 1,
                    orig_start: orig_s,
                    orig_end: orig_s.saturating_add(scale),
                    scalar_idx: base_scalar.saturating_add(k as u64),
                    line: prev_line,
                    column: prev_col.saturating_add(k as u64),
                    tag_idx: self.cum_tag_payloads,
                    vs_idx: self.cum_vs_bytes,
                };
                if b.is_ascii_alphabetic() {
                    if let Some(word) = &mut self.pending_ascii_word {
                        word.push(b, snap, true);
                    } else {
                        self.pending_ascii_word = Some(PendingAsciiWord::start(snap, b));
                    }
                } else if let Some(word) = &mut self.pending_ascii_word {
                    word.push(b, snap, false);
                }
            }
        }

        let tail_keep = consumed.min(8);
        let tail_start = consumed - tail_keep;
        let (mut t_line, mut t_col) = if slice[tail_start..].contains(&b'\n') {
            let mut l = prev_line;
            let mut c = prev_col;
            for &b in &slice[..tail_start] {
                if b == b'\n' {
                    l += 1;
                    c = 1;
                } else {
                    c += 1;
                }
            }
            (l, c)
        } else {
            (new_line, new_col.saturating_sub(tail_keep as u64))
        };
        for (i, &b) in slice[tail_start..].iter().enumerate() {
            let pos = tail_start + i;
            let dec_s = base_dec + pos;
            let orig_s = base_orig.saturating_add((pos as u64).saturating_mul(scale));
            let snap = ScalarSnap {
                scalar: char::from(b),
                dec_start: dec_s,
                dec_end: dec_s + 1,
                orig_start: orig_s,
                orig_end: orig_s.saturating_add(scale),
                scalar_idx: base_scalar.saturating_add(pos as u64),
                line: t_line,
                column: t_col,
                tag_idx: self.cum_tag_payloads,
                vs_idx: self.cum_vs_bytes,
            };
            self.push_recent(snap);
            let ch = char::from(b);
            let kind = if b.is_ascii_alphabetic() {
                ZwnjSideKind::OtherLetter
            } else if b == b' ' || b == b'\n' || b.is_ascii_punctuation() {
                ZwnjSideKind::Passed
            } else {
                ZwnjSideKind::Blocker
            };
            self.push_zwnj_left(kind);
            self.last3_ascii = [self.last3_ascii[1], self.last3_ascii[2], Some(ch)];
            if b == b'\n' {
                t_line += 1;
                t_col = 1;
            } else {
                t_col += 1;
            }
        }

        let last_ch = char::from(slice[consumed - 1]);
        self.dec_offset = base_dec + consumed;
        self.orig_offset = base_orig.saturating_add(count_u64.saturating_mul(scale));
        self.scalars = base_scalar.saturating_add(count_u64);
        self.utf16_units = self.utf16_units.saturating_add(count_u64);
        self.graphemes = self.graphemes.saturating_add(count_u64);
        self.line = new_line;
        self.column = new_col;
        self.last_byte = Some(slice[consumed - 1]);
        self.prev_non_mark = Some(last_ch);
        self.prev_non_mark_is_ld = last_ch.is_ascii_alphanumeric();
        self.prev_non_mark_is_letter = last_ch.is_ascii_alphabetic();
        self.prev_non_mark_is_non_cjk_ld = last_ch.is_ascii_alphanumeric();
        self.prev_non_zwnj_is_virama = false;

        let trailing_word = if consumed < len {
            self.materialize_pending_ascii_word()
        } else {
            None
        };
        dispatcher.sync_after_clean_ascii(self.dec_offset, self.last3_ascii, trailing_word);
        consumed
    }

    fn materialize_pending_ascii_word(&mut self) -> Option<(usize, usize)> {
        let word = self.pending_ascii_word.take()?;
        self.word_a_info = Some((
            word.start_info,
            word.last_letter_snap,
            word.buf,
            word.len,
            word.too_long,
        ));
        Some((word.start_info.dec_start, word.last_letter_end))
    }

    fn flush_pending_ascii_word_for_tier2(&mut self, dispatcher: &mut FusedDispatcher<'static>) {
        if let Some((ws, wle)) = self.materialize_pending_ascii_word() {
            dispatcher.sync_after_clean_ascii(self.dec_offset, self.last3_ascii, Some((ws, wle)));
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

    fn push_zwnj_left(&mut self, kind: ZwnjSideKind) {
        if self.zwnj_left_len < self.zwnj_left_win.len() {
            self.zwnj_left_win[self.zwnj_left_len] = kind;
            self.zwnj_left_len += 1;
        } else {
            self.zwnj_left_win.rotate_left(1);
            self.zwnj_left_win[self.zwnj_left_win.len() - 1] = kind;
        }
    }

    fn current_zwnj_left(&self) -> (Option<bool>, u8) {
        let mut dist = 0u8;
        for i in (0..self.zwnj_left_len).rev() {
            match self.zwnj_left_win[i] {
                ZwnjSideKind::ArabicLetter => return (Some(true), dist),
                ZwnjSideKind::OtherLetter => return (Some(false), dist),
                ZwnjSideKind::Passed => dist = dist.saturating_add(1),
                ZwnjSideKind::Blocker => return (None, dist),
            }
        }
        (None, dist)
    }

    fn find_snap_start(&self, dec_start: usize) -> Option<ScalarSnap> {
        for off in (0..self.recent_len).rev() {
            let idx = (self.recent_head + off) % RECENT_SNAPS;
            let s = self.recent[idx];
            if s.dec_start == dec_start {
                return Some(s);
            }
            if s.dec_start < dec_start {
                break;
            }
        }
        if let Some(s) = self
            .delayed_snaps
            .iter()
            .rev()
            .find(|s| s.dec_start == dec_start)
        {
            return Some(*s);
        }
        for run in self.homog_runs.iter().flatten() {
            if dec_start >= run.dec_start
                && dec_start < run.dec_end
                && (dec_start - run.dec_start).is_multiple_of(run.len_utf8)
            {
                let k = ((dec_start - run.dec_start) / run.len_utf8) as u64;
                return Some(ScalarSnap {
                    scalar: run.scalar,
                    dec_start,
                    dec_end: dec_start + run.len_utf8,
                    orig_start: run
                        .orig_start
                        .saturating_add(k.saturating_mul(run.len_orig)),
                    orig_end: run
                        .orig_start
                        .saturating_add((k + 1).saturating_mul(run.len_orig)),
                    scalar_idx: run.scalar_idx.saturating_add(k),
                    line: run.line,
                    column: run.column.saturating_add(k),
                    tag_idx: 0,
                    vs_idx: 0,
                });
            }
        }
        None
    }

    fn find_snap_end(&self, dec_end: usize) -> Option<ScalarSnap> {
        for off in (0..self.recent_len).rev() {
            let idx = (self.recent_head + off) % RECENT_SNAPS;
            let s = self.recent[idx];
            if s.dec_end == dec_end {
                return Some(s);
            }
            if s.dec_end < dec_end {
                break;
            }
        }
        if let Some(s) = self
            .delayed_snaps
            .iter()
            .rev()
            .find(|s| s.dec_end == dec_end)
        {
            return Some(*s);
        }
        for run in self.homog_runs.iter().flatten() {
            if dec_end > run.dec_start
                && dec_end <= run.dec_end
                && (dec_end - run.dec_start).is_multiple_of(run.len_utf8)
            {
                let k = ((dec_end - run.dec_start) / run.len_utf8) as u64;
                return Some(ScalarSnap {
                    scalar: run.scalar,
                    dec_start: dec_end - run.len_utf8,
                    dec_end,
                    orig_start: run
                        .orig_start
                        .saturating_add((k - 1).saturating_mul(run.len_orig)),
                    orig_end: run
                        .orig_start
                        .saturating_add(k.saturating_mul(run.len_orig)),
                    scalar_idx: run.scalar_idx.saturating_add(k - 1),
                    line: run.line,
                    column: run.column.saturating_add(k - 1),
                    tag_idx: 0,
                    vs_idx: 0,
                });
            }
        }
        None
    }

    fn zwnj_side_kind(&self, scalar: char, facts: ScalarFacts) -> ZwnjSideKind {
        let unicode = self.edition.unicode();
        if facts.major_category() == MajorCategory::Letter {
            let is_arabic = unicode
                .script_extensions(scalar)
                .is_some_and(|scripts| scripts.iter().any(|sc| sc.code() == "Arab"));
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
        prev: OpenWideStarts,
        post: OpenWideStarts,
    ) {
        if prev.outer_ws != post.outer_ws {
            self.outer_ws_start = post.outer_ws.map(|s| {
                if s == snap.dec_start {
                    StartInfo::from_snap(snap)
                } else {
                    self.find_snap_start(s)
                        .map_or(StartInfo::EMPTY, StartInfo::from_snap)
                }
            });
        } else if let Some(info) = &mut self.outer_ws_start {
            info.push_scalar(scalar);
        }

        if prev.line_end_ws != post.line_end_ws {
            self.line_end_ws_start = post.line_end_ws.map(|_| StartInfo::from_snap(snap));
        } else if let Some(info) = &mut self.line_end_ws_start {
            info.push_scalar(scalar);
        }

        if prev.repeated_spaces.map(|(s, _)| s) != post.repeated_spaces.map(|(s, _)| s) {
            self.repeated_spaces_start = post.repeated_spaces.map(|_| StartInfo::from_snap(snap));
        } else if let Some(info) = &mut self.repeated_spaces_start {
            info.push_scalar(scalar);
        }

        if prev.detached_marks != post.detached_marks {
            self.detached_marks_start = post.detached_marks.map(|_| StartInfo::from_snap(snap));
        } else if let Some(info) = &mut self.detached_marks_start {
            info.push_scalar(scalar);
        }

        if prev.excessive_marks.map(|(s, _)| s) != post.excessive_marks.map(|(s, _)| s) {
            self.excessive_marks_start = post.excessive_marks.map(|_| StartInfo::from_snap(snap));
        } else if let Some(info) = &mut self.excessive_marks_start {
            info.push_scalar(scalar);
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
        } else if let Some(info) = &mut self.non_nfc_start {
            info.push_scalar(scalar);
        }

        if prev.tag_payload_start != post.tag_payload_start {
            self.tag_payload_start = post.tag_payload_start.map(|_| {
                let mut tp = TagPrefix::new(snap.tag_idx);
                if let Some(a) = tag_ascii {
                    tp.push(a);
                }
                (StartInfo::from_snap(snap), tp)
            });
        } else if let Some((info, tp)) = &mut self.tag_payload_start {
            info.push_scalar(scalar);
            if let Some(a) = tag_ascii {
                tp.push(a);
            }
        }

        if prev.emoji_cluster_start != post.emoji_cluster_start {
            self.emoji_cluster_start = post.emoji_cluster_start.map(|_| StartInfo::from_snap(snap));
        } else if let Some(info) = &mut self.emoji_cluster_start {
            info.push_scalar(scalar);
        }

        let mut buf_tmp = [0u8; 4];
        let enc = scalar.encode_utf8(&mut buf_tmp).as_bytes();
        let update_word_buf =
            |info: &mut (StartInfo, ScalarSnap, [u8; WORD_PROBE_BYTES], usize, bool),
             is_end_snap: bool| {
                info.0.push_scalar(scalar);
                if is_end_snap {
                    info.1 = snap;
                }
                if !info.4 && info.3 + enc.len() <= WORD_PROBE_BYTES {
                    if let Some(dst) = info.2.get_mut(info.3..info.3 + enc.len()) {
                        dst.copy_from_slice(enc);
                    }
                    info.3 += enc.len();
                } else {
                    info.4 = true;
                }
            };
        let new_word_info = || {
            let mut buf = [0u8; WORD_PROBE_BYTES];
            let too_long = enc.len() > WORD_PROBE_BYTES;
            if !too_long {
                buf[..enc.len()].copy_from_slice(enc);
            }
            (StartInfo::from_snap(snap), snap, buf, enc.len(), too_long)
        };

        if !prev.mixed_script_has_fork && post.mixed_script_has_fork {
            if let Some(wa) = &mut self.word_a_info {
                let is_end = post
                    .mixed_script_fork
                    .is_some_and(|[a, _]| a.1 == snap.dec_end);
                update_word_buf(wa, is_end);
            }
            self.word_b_info = Some(new_word_info());
        } else if prev.mixed_script_has_fork && post.mixed_script_has_fork {
            if let Some(wa) = &mut self.word_a_info {
                let is_end = post
                    .mixed_script_fork
                    .is_some_and(|[a, _]| a.1 == snap.dec_end);
                update_word_buf(wa, is_end);
            }
            if let (Some([_, pb]), Some([_, nb])) = (prev.mixed_script_fork, post.mixed_script_fork)
            {
                if nb.0 != pb.0 {
                    self.word_b_info = Some(new_word_info());
                } else if let Some(wb) = &mut self.word_b_info {
                    update_word_buf(wb, nb.1 == snap.dec_end);
                }
            }
        } else if prev.mixed_script_has_fork && !post.mixed_script_has_fork {
            if let Some((ws, we)) = post.mixed_script_word {
                let match_a = self
                    .word_a_info
                    .as_ref()
                    .is_some_and(|w| w.0.dec_start == ws);
                if match_a {
                    self.word_b_info = None;
                    if let Some(wa) = &mut self.word_a_info {
                        update_word_buf(wa, we == snap.dec_end);
                    }
                } else {
                    self.word_a_info = self.word_b_info.take();
                    if let Some(wa) = &mut self.word_a_info {
                        update_word_buf(wa, we == snap.dec_end);
                    }
                }
            } else {
                self.word_a_info = None;
                self.word_b_info = None;
            }
        } else if let Some((ws, we)) = post.mixed_script_word {
            if prev.mixed_script_word.map(|w| w.0) != Some(ws) {
                self.word_a_info = Some(new_word_info());
            } else if let Some(wa) = &mut self.word_a_info {
                let is_end = we == snap.dec_end
                    && (facts.major_category() == MajorCategory::Letter
                        || facts.is_mark()
                        || crate::matchers::joins_word(self.edition, scalar));
                update_word_buf(wa, is_end);
            }
        } else {
            self.word_a_info = None;
            self.word_b_info = None;
        }
    }

    fn refresh_open_wide_tracks(&mut self, post: OpenWideStarts, end: usize) {
        let mut set_slot = |idx: usize, start: Option<usize>, reason: Reason, cur_end: usize| {
            self.open_wide_tracks[idx] = match (self.open_wide_tracks[idx], start) {
                (Some(mut tr), Some(s)) if tr.start == s => {
                    tr.last_end = cur_end;
                    Some(tr)
                }
                (_, Some(s)) => Some(OpenWideTrack {
                    start: s,
                    last_end: cur_end,
                    reason,
                    attached: false,
                }),
                _ => None,
            };
        };
        set_slot(0, post.line_end_ws, Reason::LineEndWhitespace, end);
        set_slot(1, post.outer_ws, Reason::OuterWhitespace, end);
        set_slot(
            2,
            post.repeated_spaces.map(|(s, _)| s),
            Reason::RepeatedSpaces,
            end,
        );
        set_slot(3, post.detached_marks, Reason::DetachedMark, end);
        set_slot(
            4,
            post.excessive_marks.map(|(s, _)| s),
            Reason::ExcessiveMarks,
            end,
        );
        set_slot(5, post.non_nfc, Reason::NotNfc, end);
        let word_start = post
            .mixed_script_word
            .map(|(s, _)| s)
            .or_else(|| post.mixed_script_fork.map(|[a, _]| a.0));
        let word_end = if post.mixed_script_has_fork {
            end
        } else {
            post.mixed_script_word.map_or(end, |(_, e)| e)
        };
        set_slot(6, word_start, Reason::MixedScriptWord, word_end);
        self.open_wide_any = self.open_wide_tracks.iter().any(Option::is_some);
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
            unicode
                .general_category(scalar)
                .is_some_and(|cat| cat.code() == "Nd")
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
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if scalar == '\r'
            || scalar == '\u{2800}'
            || is_direction_mark(scalar)
            || (snap.dec_start == 0 && scalar == '\u{FEFF}')
        {
            return Ok(());
        }
        let reason = if let Some(r) = self.scalar_reason_immediate(scalar, facts, snap.dec_start) {
            r
        } else if !scalar.is_ascii()
            && (range_value(self.edition.tables().compatibility_notes, scalar)
                || matches!(scalar, '\u{00B2}' | '\u{00B3}'))
        {
            Reason::Typography
        } else {
            return Ok(());
        };
        let mut extra = OptBox::none();
        if let Some(b) = vs_b {
            let mut vp = VsBytesPrefix::new(snap.vs_idx);
            vp.push(b);
            extra.set(LocExtra {
                tags: None,
                vs_bytes: Some(vp),
                word: None,
            })?;
        }
        let f = StreamFinding {
            dec_start: snap.dec_start,
            dec_end: snap.dec_end,
            orig_start: snap.orig_start,
            orig_end: snap.orig_end,
            line: snap.line,
            column: snap.column,
            source: SCAN,
            reason,
            extra_reasons: 0,
            extra_rules: 0,
            scalars: ScalarPrefix::single(snap.scalar_idx, scalar),
            extra,
            repeat_count: 1,
            rle_dec_step: 0,
            rle_orig_step: 0,
        };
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
        prev_non_mark_is_letter: bool,
        prev_non_mark_is_non_cjk_ld: bool,
        eof: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let source = source_of(rule);
        if (source as usize) < RULES.len() {
            self.rule_counts[source as usize] = self.rule_counts[source as usize].saturating_add(1);
        }

        // Suppress final LF / CRLF from OUTER_WHITESPACE_V1 (after counting raw rule match!).
        if rule == RuleId::OUTER_WHITESPACE_V1 && eof && dec_end == self.dec_offset {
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
                RuleId::DETACHED_MARKS_V1 | RuleId::EXCESSIVE_MARKS_V1 | RuleId::NON_NFC_V1
            )
        {
            return self.handle_wide_event(rule, source, dec_start, dec_end, eof, acct);
        }

        // Leading U+FEFF matched by INVISIBLES_V1 or PASTE_DEBRIS_V1 at 0..3.
        if dec_start == 0
            && dec_end == 3
            && let Some(bom) = &mut self.pending_bom
        {
            bom.rules |= source_bit(source);
            return Ok(());
        }

        // Direction marks matched by DIRECTION_MARKS_V1 or PASTE_DEBRIS_V1.
        if matches!(kind, MatchKind::Scalar { scalar, .. } if is_direction_mark(scalar)) {
            if let Some(run) = &mut self.dir_mark_run
                && dec_start >= run.run_start_dec
                && dec_start < run.run_end_dec
            {
                if let Some(entry) = run.head.iter_mut().find(|e| e.dec_start == dec_start) {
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
            let f = StreamFinding {
                dec_start,
                dec_end,
                orig_start: s_snap.orig_start,
                orig_end: s_snap.orig_end,
                line: s_snap.line,
                column: s_snap.column,
                source,
                reason,
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::single(s_snap.scalar_idx, s_snap.scalar),
                extra: OptBox::none(),
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            };
            return self.push_narrow_finding(f, acct);
        }

        // PASTE_DEBRIS_V1 on U+200C needs `non_joiner_in_arabic` / `non_joiner_after_virama`.
        if rule == RuleId::PASTE_DEBRIS_V1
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
            let f = StreamFinding {
                dec_start,
                dec_end,
                orig_start: s_snap.orig_start,
                orig_end: s_snap.orig_end,
                line: s_snap.line,
                column: s_snap.column,
                source,
                reason: match resolved {
                    Some(true) => Reason::BoundaryNonJoiner,
                    _ => Reason::Joiner,
                },
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::single(s_snap.scalar_idx, '\u{200C}'),
                extra: OptBox::none(),
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            };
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

        // STYLED_ALPHANUMERICS_V1 ordinary typography vs lookalike warning.
        if rule == RuleId::STYLED_ALPHANUMERICS_V1
            && let MatchKind::StyledCompatibility { scalar, tag } = kind
        {
            let Some(s_snap) = self.find_snap_start(dec_start) else {
                return Err(Exhaustion::Internal);
            };
            let unicode = self.edition.unicode();
            let base_f = StreamFinding {
                dec_start,
                dec_end,
                orig_start: s_snap.orig_start,
                orig_end: s_snap.orig_end,
                line: s_snap.line,
                column: s_snap.column,
                source,
                reason: Reason::StyledLetter,
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::single(s_snap.scalar_idx, scalar),
                extra: OptBox::none(),
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            };
            match unicode.major_category(scalar) {
                MajorCategory::Number => match tag {
                    DecompositionTag::Super | DecompositionTag::Sub => {
                        let mut f = base_f;
                        f.reason = Reason::Typography;
                        return self.push_narrow_finding(f, acct);
                    }
                    DecompositionTag::Compat => {
                        match unicode.general_category(scalar).map(|c| c.code()) {
                            Some("Nl") => {
                                let mut f = base_f;
                                f.reason = Reason::Typography;
                                return self.push_narrow_finding(f, acct);
                            }
                            Some("No") => {
                                if prev_non_mark.is_some() && prev_non_mark_is_non_cjk_ld {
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
                        }
                    }
                    DecompositionTag::Circle => {
                        if prev_non_mark.is_some() && prev_non_mark_is_non_cjk_ld {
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
                    if prev_non_mark.is_some() && prev_non_mark_is_letter {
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
        // first (matching `Classifier::rule_reason`'s coupling contract so e.g. `invisibles@1`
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
                RuleId::TAG_PAYLOADS_V1 => Reason::TagPayload,
                RuleId::EMOJI_V1 => Reason::Emoji,
                RuleId::BIDI_CONTROLS_V1 => Reason::DirectionOverride,
                RuleId::DIRECTION_MARKS_V1 => Reason::DirectionMark,
                RuleId::OBJECT_REPLACEMENTS_V1 => Reason::ObjectPlaceholder,
                RuleId::REPLACEMENT_CHARACTERS_V1 => Reason::ReplacementCharacter,
                RuleId::BLANK_SUBSTITUTES_V1 => Reason::BlankSubstitute,
                RuleId::INVISIBLES_V1 | RuleId::PASTE_DEBRIS_V1 => match kind {
                    MatchKind::Scalar {
                        scalar: '\u{00AD}', ..
                    } => Reason::SoftHyphen,
                    MatchKind::Scalar { scalar, classes } => invisible_reason(scalar, classes),
                    MatchKind::RepeatedWordBreak { .. } => Reason::ZeroWidthSpace,
                    MatchKind::MarkAfterJoiner { .. } => Reason::Joiner,
                    k if k.is_unresolved_spelling() => Reason::UnresolvedSpelling,
                    _ => Reason::TagPayload,
                },
                RuleId::PRIVATE_USE_V1 => Reason::PrivateUse,
                RuleId::UNASSIGNED_V1 => Reason::Unassigned,
                RuleId::CR_V1 => match kind {
                    MatchKind::CrLf => Reason::LineEnding,
                    _ => Reason::LoneCarriageReturn,
                },
                RuleId::SPACE_VARIANTS_V1 => Reason::SpaceVariant,
                RuleId::HYPHEN_VARIANTS_V1 => Reason::HyphenVariant,
                RuleId::SOFT_HYPHENS_V1 => Reason::SoftHyphen,
                RuleId::WORD_JOINERS_V1 => Reason::WordJoiner,
                RuleId::NONSTANDARD_SEPARATORS_V1 => Reason::Separator,
                _ => Reason::Invisible,
            }
        };

        let f = self.build_narrow_finding(rule, source, reason, dec_start, dec_end, kind)?;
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
    ) -> Result<StreamFinding, Exhaustion> {
        let mut extra = OptBox::none();
        if rule == RuleId::TAG_PAYLOADS_V1
            && let Some((info, tp)) = self.tag_payload_start.take()
            && info.dec_start == dec_start
        {
            let e_snap = self.find_snap_end(dec_end);
            let orig_end = e_snap.map_or(info.orig_start, |s| s.orig_end);
            let end_idx = e_snap.map_or(info.scalar_idx + 1, |s| s.scalar_idx + 1);
            extra.set(LocExtra {
                tags: Some(tp),
                vs_bytes: None,
                word: None,
            })?;
            return Ok(StreamFinding {
                dec_start,
                dec_end,
                orig_start: info.orig_start,
                orig_end,
                line: info.line,
                column: info.column,
                source,
                reason,
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::from_start_info(&info, end_idx),
                extra,
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            });
        }
        if rule == RuleId::INVISIBLES_V1
            && reason == Reason::TagPayload
            && matches!(kind, MatchKind::TagPayload)
            && let Some((info, tp, last_end)) = &self.inv_tag_cache
            && info.dec_start == dec_start
            && *last_end == dec_end
        {
            let e_snap = self.find_snap_end(dec_end);
            let orig_end = e_snap.map_or(info.orig_start, |s| s.orig_end);
            let end_idx = e_snap.map_or(info.scalar_idx + 1, |s| s.scalar_idx + 1);
            extra.set(LocExtra {
                tags: Some(*tp),
                vs_bytes: None,
                word: None,
            })?;
            let f = StreamFinding {
                dec_start,
                dec_end,
                orig_start: info.orig_start,
                orig_end,
                line: info.line,
                column: info.column,
                source,
                reason,
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::from_start_info(info, end_idx),
                extra,
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            };
            self.inv_tag_cache = None;
            return Ok(f);
        }
        if rule == RuleId::EMOJI_V1
            && let Some(info) = &self.emoji_cluster_start
            && info.dec_start == dec_start
            && let Some(e_snap) = self.find_snap_end(dec_end)
        {
            return Ok(StreamFinding {
                dec_start,
                dec_end,
                orig_start: info.orig_start,
                orig_end: e_snap.orig_end,
                line: info.line,
                column: info.column,
                source,
                reason,
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::from_start_info(info, e_snap.scalar_idx + 1),
                extra,
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            });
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
                extra.set(LocExtra {
                    tags: None,
                    vs_bytes: Some(vp),
                    word: None,
                })?;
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
                extra.set(LocExtra {
                    tags: Some(tp),
                    vs_bytes: None,
                    word: None,
                })?;
            }
        }
        Ok(StreamFinding {
            dec_start,
            dec_end,
            orig_start: s_snap.orig_start,
            orig_end: e_snap.orig_end,
            line: s_snap.line,
            column: s_snap.column,
            source,
            reason,
            extra_reasons: 0,
            extra_rules: 0,
            scalars,
            extra,
            repeat_count: 1,
            rle_dec_step: 0,
            rle_orig_step: 0,
        })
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
            RuleId::OUTER_WHITESPACE_V1 => (
                Reason::OuterWhitespace,
                self.outer_ws_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::LINE_END_WHITESPACE_V1 => (
                Reason::LineEndWhitespace,
                self.line_end_ws_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::REPEATED_SPACES_V1 => (
                Reason::RepeatedSpaces,
                self.repeated_spaces_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::DETACHED_MARKS_V1 => (
                Reason::DetachedMark,
                self.detached_marks_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::EXCESSIVE_MARKS_V1 => (
                Reason::ExcessiveMarks,
                self.excessive_marks_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::NON_NFC_V1 => (
                Reason::NotNfc,
                self.non_nfc_start.take(),
                None,
                self.find_snap_end(dec_end),
            ),
            RuleId::MIXED_SCRIPT_WORDS_V1 => {
                let info_opt = if self
                    .word_a_info
                    .as_ref()
                    .is_some_and(|w| w.0.dec_start == dec_start)
                {
                    self.word_a_info.take()
                } else if self
                    .word_b_info
                    .as_ref()
                    .is_some_and(|w| w.0.dec_start == dec_start)
                {
                    self.word_b_info.take()
                } else {
                    None
                };
                if let Some((si, end_snap, buf, len, too_long)) = info_opt {
                    let cap = if dec_end - dec_start <= WORD_PROBE_BYTES && !too_long {
                        let used = (dec_end - dec_start).min(len);
                        WordCapture::from_buf(&buf[..used], si.orig_start, false)?
                    } else {
                        WordCapture::from_buf(&[], si.orig_start, true)?
                    };
                    let e_snap = self.find_snap_end(dec_end).or(Some(end_snap));
                    (Reason::MixedScriptWord, Some(si), Some(cap), e_snap)
                } else {
                    let si = self.find_snap_start(dec_start).map(StartInfo::from_snap);
                    (
                        Reason::MixedScriptWord,
                        si,
                        None,
                        self.find_snap_end(dec_end),
                    )
                }
            }
            RuleId::BLANK_V1 => {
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
        let mut extra = OptBox::none();
        if let Some(wc) = word_capture {
            extra.set(LocExtra {
                tags: None,
                vs_bytes: None,
                word: Some(wc),
            })?;
        }
        let wf = StreamFinding {
            dec_start,
            dec_end,
            orig_start: si.orig_start,
            orig_end: e_snap.orig_end,
            line: si.line,
            column: si.column,
            source,
            reason,
            extra_reasons: 0,
            extra_rules: 0,
            scalars: ScalarPrefix::from_start_info(&si, e_snap.scalar_idx.saturating_add(1)),
            extra,
            repeat_count: 1,
            rle_dec_step: 0,
            rle_orig_step: 0,
        };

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
        let dec_start = wf.dec_start;
        let dec_end = wf.dec_end;
        let reason = wf.reason;
        let source = wf.source;
        let mut attached = false;
        let track_idx = match rule {
            RuleId::LINE_END_WHITESPACE_V1 => Some(0),
            RuleId::OUTER_WHITESPACE_V1 => Some(1),
            RuleId::REPEATED_SPACES_V1 => Some(2),
            RuleId::DETACHED_MARKS_V1 => Some(3),
            RuleId::EXCESSIVE_MARKS_V1 => Some(4),
            RuleId::NON_NFC_V1 => Some(5),
            RuleId::MIXED_SCRIPT_WORDS_V1 => Some(6),
            _ => None,
        };
        if let Some(idx) = track_idx
            && let Some(tr) = self.open_wide_tracks[idx].take()
            && tr.start == dec_start
        {
            attached = tr.attached;
        }

        if let Some(t) = self.main_tally.as_mut() {
            t.patch_narrow_with_wide(dec_start, dec_end, reason, source);
        }
        if let Some(pow) = &mut self.pending_outer_ws
            && let Some(t) = pow.tally.as_mut()
        {
            t.patch_narrow_with_wide(dec_start, dec_end, reason, source);
        }

        if rule == RuleId::OUTER_WHITESPACE_V1 {
            return self.resolve_pending_outer_ws_with_finding(wf, attached, acct);
        }

        if !attached {
            if let Some(pow) = &mut self.pending_outer_ws
                && !pow.narrow_seen
                && dec_start >= pow.start_dec
            {
                pow.collapsed_reasons |= wf.reason.bit() | wf.extra_reasons;
                pow.collapsed_rules |= source_bit(wf.source) | wf.extra_rules;
                if let Some(current) = pow.wide_group.as_mut()
                    && current.takes(&wf)
                {
                    current.add(&wf)?;
                } else if let Some(done) = pow.wide_group.replace(StreamGroup::new(&wf)) {
                    let loc = done.finish()?;
                    let t = pow
                        .tally
                        .get_or_insert_with(|| StreamTally::new(self.shown))?;
                    t.record(loc)?;
                }
                return Ok(());
            }
            if !eof
                && (wm < dec_end
                    || self
                        .narrow_queue
                        .front()
                        .is_some_and(|f| f.dec_start < dec_end)
                    || self
                        .narrow_group
                        .as_ref()
                        .is_some_and(|g| g.start < dec_end && dec_start < g.end))
            {
                return acct.push_tracked_deque(
                    &mut self.pending_wide_patches,
                    &mut self.pending_wide_patches_cap,
                    (wf, false),
                );
            }
            wf.extra_reasons &= !wf.reason.bit();
            acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, wf)?;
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
                eof || (wm >= wf.dec_end
                    && self
                        .narrow_queue
                        .front()
                        .is_none_or(|f| f.dec_start >= wf.dec_end)
                    && self
                        .narrow_group
                        .as_ref()
                        .is_none_or(|g| g.end <= wf.dec_start || g.start >= wf.dec_end))
            };
            if can_drain {
                if let Some((wf, attached)) = self.pending_wide_patches.remove(idx)
                    && !attached
                {
                    acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, wf)?;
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

    fn resolve_pending_outer_ws(&mut self, _acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        let Some(mut pow) = self.pending_outer_ws.take() else {
            return Ok(());
        };
        pow.flush_to_main(&mut self.main_tally, self.shown)
    }

    fn resolve_pending_outer_ws_with_finding(
        &mut self,
        mut wf: StreamFinding,
        attached: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(mut pow) = self.pending_outer_ws.take() else {
            if !attached {
                acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, wf)?;
            }
            return Ok(());
        };
        if !pow.narrow_seen {
            wf.extra_reasons |= pow.collapsed_reasons;
            wf.extra_rules |= pow.collapsed_rules;
            pow.wide_group = None;
            pow.tally.clear();
            acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, wf)
        } else {
            pow.flush_to_main(&mut self.main_tally, self.shown)?;
            if !attached {
                acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, wf)?;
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
        let wf = StreamFinding {
            dec_start,
            dec_end,
            orig_start: 0,
            orig_end: self.orig_offset,
            line: 1,
            column: 1,
            source,
            reason,
            extra_reasons: 0,
            extra_rules: 0,
            scalars: ScalarPrefix::from_start_info(&self.file_start_info, self.scalars),
            extra: OptBox::none(),
            repeat_count: 1,
            rle_dec_step: 0,
            rle_orig_step: 0,
        };
        acct.push_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap, wf)
    }

    fn push_dir_mark(
        &mut self,
        scalar: char,
        snap: ScalarSnap,
        prev_ld: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let cap_keep = self.shown.max(1);
        let run = match &mut self.dir_mark_run {
            Some(r) => r,
            None => {
                let mut head = Vec::new();
                head.try_reserve_exact(1)
                    .map_err(|_| Exhaustion::AllocationFailed)?;
                self.dir_mark_run = Some(DirMarkRun {
                    before_letter_or_digit: prev_ld,
                    run_start_dec: snap.dec_start,
                    run_end_dec: snap.dec_end,
                    head,
                    head_cap: 1,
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
        if run.head.len() < cap_keep {
            acct.push_tracked(
                &mut run.head,
                &mut run.head_cap,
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
        let Some(mut run) = self.dir_mark_run.take() else {
            return Ok(());
        };
        let reason = if run.before_letter_or_digit && after_ld {
            Reason::DirectionMarkInWord
        } else {
            Reason::DirectionMark
        };
        self.last_dir_run = Some((run.run_start_dec, run.run_end_dec, reason));
        for entry in run.head.drain(..) {
            let f = StreamFinding {
                dec_start: entry.dec_start,
                dec_end: entry.dec_end,
                orig_start: entry.orig_start,
                orig_end: entry.orig_end,
                line: entry.line,
                column: entry.column,
                source: SCAN,
                reason,
                extra_reasons: 0,
                extra_rules: 0,
                scalars: ScalarPrefix::single(entry.scalar_idx, entry.scalar),
                extra: OptBox::none(),
                repeat_count: 1,
                rle_dec_step: 0,
                rle_orig_step: 0,
            };
            self.push_narrow_finding_with_rules(f, entry.extra_rules, acct)?;
        }
        acct.release_tracked_vec(&mut run.head, &mut run.head_cap);
        if run.tail_count > 0 {
            self.has_any_narrow = true;
            if let Some(pow) = &mut self.pending_outer_ws
                && !pow.narrow_seen
                && run.tail_first_dec >= pow.start_dec
            {
                pow.narrow_seen = true;
                pow.collapsed_reasons = 0;
                pow.collapsed_rules = 0;
                pow.flush_to_main(&mut self.main_tally, self.shown)?;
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
            Some(self.prev_non_zwnj_is_virama)
        }
    }

    fn drain_pending_zwnj_debris(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        while let Some(front) = self.pending_zwnj_debris.front() {
            let Some(is_boundary) = self.resolve_zwnj_debris_at(front.dec_start, eof) else {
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

    fn push_narrow_finding_with_rules(
        &mut self,
        f: StreamFinding,
        extra_rules: u32,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if extra_rules == 0 {
            return self.push_narrow_finding(f, acct);
        }
        let mut merged = f;
        merged.extra_rules |= extra_rules;
        self.push_narrow_finding(merged, acct)
    }

    fn push_narrow_finding(
        &mut self,
        mut f: StreamFinding,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        self.has_any_narrow = true;
        if let Some(pow) = &mut self.pending_outer_ws
            && !pow.narrow_seen
            && f.dec_start >= pow.start_dec
        {
            pow.narrow_seen = true;
            pow.collapsed_reasons = 0;
            pow.collapsed_rules = 0;
            pow.flush_to_main(&mut self.main_tally, self.shown)?;
        }

        // Scan up to 4 entries from the back for an RLE match so multi-rule homogeneous bursts
        // (e.g., PASTE_DEBRIS_V1 + INVISIBLES_V1 on U+200B / U+200C) stay O(1) as 2 entries!
        let back_scan = self.narrow_queue.len().min(4);
        for offset in 1..=back_scan {
            let idx = self.narrow_queue.len() - offset;
            if let Some(entry) = self.narrow_queue.get_mut(idx)
                && entry.can_rle_with(&f)
            {
                if entry.repeat_count == 1 {
                    entry.rle_dec_step = (f.dec_end - f.dec_start) as u8;
                    entry.rle_orig_step = (f.orig_end - f.orig_start) as u8;
                }
                entry.repeat_count = entry.repeat_count.saturating_add(1);
                return Ok(());
            }
        }

        // Insert keeping narrow_queue ordered by (dec_start, dec_end) WITHOUT splitting RLE runs.
        if self
            .narrow_queue
            .back()
            .is_none_or(|b| (b.dec_start, b.dec_end) <= (f.dec_start, f.dec_end))
        {
            acct.push_tracked_deque(&mut self.narrow_queue, &mut self.narrow_queue_cap, f)
        } else {
            f.repeat_count = 1;
            let mut pos = self.narrow_queue.len();
            while pos > 0 {
                let prev = &self.narrow_queue[pos - 1];
                if (prev.dec_start, prev.dec_end) <= (f.dec_start, f.dec_end) {
                    break;
                }
                pos -= 1;
            }
            let needed = self.narrow_queue.len() + 1;
            if needed > self.narrow_queue_cap {
                crate::execution::grow_tracked_deque(
                    &mut self.narrow_queue,
                    &mut self.narrow_queue_cap,
                    needed,
                    acct.storage.as_deref_mut(),
                )
                .map_err(Accounting::map_storage_fail)?;
            }
            self.narrow_queue.insert(pos, f);
            Ok(())
        }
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
            wm = wm.min(ps.finding.dec_start);
        }
        if let Some(dm) = &self.dir_mark_run {
            wm = wm.min(dm.run_start_dec);
        }
        if let Some(pz) = self.pending_zwnj_debris.front() {
            wm = wm.min(pz.dec_start);
        }
        wm
    }

    fn close_narrow_group(&mut self, group: StreamGroup) -> Result<(), Exhaustion> {
        let mut loc = group.finish()?;
        if self.open_wide_any {
            for tr in self.open_wide_tracks.iter_mut().flatten() {
                tr.note_narrow(&loc);
            }
        }
        for (pw, p_att) in &mut self.pending_wide_patches {
            let quiet_non_joiner = loc.reason == Reason::BoundaryNonJoiner
                && loc.start == pw.dec_start
                && loc.end == pw.dec_end;
            if loc.start < pw.dec_end
                && pw.dec_start < loc.end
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
        while let Some(front) = self.narrow_queue.front() {
            let f_start = front.dec_start;
            if !eof && f_start >= wm {
                break;
            }
            // Fast-flush aligned RLE burst(s) together in O(1) memory and O(shown) time!
            if front.repeat_count > 1 {
                let step = usize::from(front.rle_dec_step);
                let scalar = front.scalars.items[0];
                let mut aligned_count = 0usize;
                let mut shared_k = front.repeat_count;
                let mut clamp_end = usize::MAX;
                for item in &self.narrow_queue {
                    if item.is_aligned_single(f_start, step, scalar) {
                        aligned_count += 1;
                        shared_k = shared_k.min(item.repeat_count);
                    } else if item.dec_start > f_start {
                        clamp_end = clamp_end.min(item.dec_start);
                        if item.dec_start > f_start.saturating_add(step) {
                            break;
                        }
                    } else if item.dec_start == f_start {
                        // Non-aligned item at the exact same start offset: fall back to single.
                        shared_k = 0;
                        break;
                    }
                }
                if !eof {
                    let wm_k = (wm.saturating_sub(f_start) / step) as u64;
                    if wm_k == 0 {
                        break;
                    }
                    shared_k = shared_k.min(wm_k);
                }
                if clamp_end != usize::MAX {
                    let clamp_k = ((clamp_end - f_start) / step) as u64;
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
                        if self.narrow_queue[idx].is_aligned_single(f_start, step, scalar) {
                            remaining -= 1;
                            if first_opt.is_none() {
                                let first = self.narrow_queue[idx].take_first();
                                self.narrow_queue[idx].advance_by(shared_k - 1);
                                first_opt = Some(first);
                            } else {
                                let other = self.narrow_queue[idx].take_first();
                                extra_reasons |= other.reason.bit() | other.extra_reasons;
                                extra_rules |= source_bit(other.source) | other.extra_rules;
                                self.narrow_queue[idx].advance_by(shared_k - 1);
                            }
                            if self.narrow_queue[idx].repeat_count == 0 {
                                self.narrow_queue.remove(idx);
                                continue;
                            }
                        }
                        idx += 1;
                    }
                    if let Some(mut first) = first_opt {
                        first.extra_reasons |= extra_reasons;
                        first.extra_rules |= extra_rules;
                        // Check overlap with existing narrow_group for the first element.
                        let ostep = u64::from(first.rle_orig_step);
                        if let Some(current) = self.narrow_group.as_mut()
                            && current.takes(&first)
                        {
                            current.add(&first)?;
                        } else if let Some(done) =
                            self.narrow_group.replace(StreamGroup::new(&first))
                        {
                            self.close_narrow_group(done)?;
                        }
                        if let Some(done) = self.narrow_group.take() {
                            self.close_narrow_group(done)?;
                        }
                        let rest_k = shared_k - 1;
                        let emit_n = rest_k.min(self.shown.max(1) as u64);
                        for i in 1..=emit_n {
                            let mut single = first.clone();
                            single.dec_start = f_start + (i as usize) * step;
                            single.dec_end = single.dec_start + step;
                            single.orig_start = first.orig_start + i * ostep;
                            single.orig_end = single.orig_start + ostep;
                            single.column = first.column.saturating_add(i);
                            single.scalars.start_idx = first.scalars.start_idx + i;
                            single.scalars.end_idx = single.scalars.start_idx + 1;
                            let g = StreamGroup::new(&single);
                            self.close_narrow_group(g)?;
                        }
                        let bulk = rest_k - emit_n;
                        if bulk > 0 {
                            let template_loc = StreamGroup::new(&first).finish()?;
                            if self.open_wide_any {
                                let bulk_start = f_start + ((1 + emit_n) as usize) * step;
                                let bulk_end = f_start + (shared_k as usize) * step;
                                let dummy = StreamLoc {
                                    start: bulk_start,
                                    end: bulk_end,
                                    orig_start: first.orig_start + (1 + emit_n) * ostep,
                                    orig_end: first.orig_start + shared_k * ostep,
                                    line: first.line,
                                    column: first.column.saturating_add(1 + emit_n),
                                    reason: template_loc.reason,
                                    secondary: template_loc.secondary,
                                    rules: template_loc.rules,
                                    scalars: first.scalars,
                                    extra: OptBox::none(),
                                    is_narrow: true,
                                };
                                for tr in self.open_wide_tracks.iter_mut().flatten() {
                                    tr.note_narrow(&dummy);
                                }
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

            let item = if front.repeat_count > 1 {
                let mut f = self.narrow_queue[0].take_first();
                f.repeat_count = 1;
                // Re-sort the remainder if needed? Its dec_start increased by step, so bubble forward
                // past any entries with smaller (dec_start, dec_end).
                let mut pos = 0usize;
                while pos + 1 < self.narrow_queue.len()
                    && (
                        self.narrow_queue[pos].dec_start,
                        self.narrow_queue[pos].dec_end,
                    ) > (
                        self.narrow_queue[pos + 1].dec_start,
                        self.narrow_queue[pos + 1].dec_end,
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
                && current.takes(&item)
            {
                current.add(&item)?;
            } else if let Some(done) = self.narrow_group.replace(StreamGroup::new(&item)) {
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

    fn flush_safe_wide(&mut self, eof: bool, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        if self.wide_queue.is_empty() && (!eof || self.wide_group.is_none()) {
            return Ok(());
        }
        let mut wm = if eof { usize::MAX } else { self.dec_offset };
        if !eof {
            for tr in self.open_wide_tracks.iter().flatten() {
                wm = wm.min(tr.start);
            }
            if let Some(pow) = &self.pending_outer_ws {
                wm = wm.min(pow.start_dec);
            }
        }
        if !eof && self.wide_queue.len() < 32 {
            return Ok(());
        }
        let safe_end = self.wide_queue.iter().all(|w| w.dec_start < wm);
        if eof || safe_end {
            self.wide_queue
                .make_contiguous()
                .sort_unstable_by_key(|f| (f.dec_start, f.dec_end));
        }
        while let Some(front) = self.wide_queue.front() {
            if !eof && front.dec_start >= wm {
                break;
            }
            let item = self.wide_queue.pop_front().ok_or(Exhaustion::Internal)?;
            if let Some(current) = self.wide_group.as_mut()
                && current.takes(&item)
            {
                current.add(&item)?;
            } else if let Some(done) = self.wide_group.replace(StreamGroup::new(&item)) {
                let loc = done.finish()?;
                let mt = self
                    .main_tally
                    .get_or_insert_with(|| StreamTally::new(self.shown))?;
                mt.record(loc)?;
            }
        }
        if let Some(group) = &self.wide_group
            && (eof || group.end <= wm)
            && let Some(done) = self.wide_group.take()
        {
            let loc = done.finish()?;
            let mt = self
                .main_tally
                .get_or_insert_with(|| StreamTally::new(self.shown))?;
            mt.record(loc)?;
        }
        if self.wide_queue.is_empty() && self.wide_queue_cap > 16 {
            acct.release_tracked_deque(&mut self.wide_queue, &mut self.wide_queue_cap);
        }
        Ok(())
    }

    fn prune_delayed_and_zwnj(&mut self, post: OpenWideStarts, acct: &mut Accounting<'_>) {
        if !post.needs_delayed_snaps {
            if self.delayed_snaps_cap > 16 {
                acct.release_tracked_deque(&mut self.delayed_snaps, &mut self.delayed_snaps_cap);
            } else {
                self.delayed_snaps.clear();
            }
        }
        let zwnj_wm = self
            .pending_zwnj_debris
            .front()
            .map_or(self.dec_offset, |p| p.dec_start);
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
    }
}
