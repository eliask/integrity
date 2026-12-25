//! `emoji@1`, and the emoji sequences that `invisibles@1` passes.

use std::ops::Range;

use bounded_unicode::emoji::{EmojiCursor, SequenceFacts};

use super::Event;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind};

const SINGLE: SequenceFacts = SequenceFacts::RGI.union(SequenceFacts::EMOJI_VARIATION);
const MULTI: SequenceFacts = SINGLE
    .union(SequenceFacts::MINIMALLY_QUALIFIED)
    .union(SequenceFacts::UNQUALIFIED);

pub(super) fn advance(
    cursor: EmojiCursor,
    is_root: bool,
    scalar: char,
) -> Option<(EmojiCursor, bool)> {
    let next = cursor.step(scalar)?;
    let accepted = next
        .facts()
        .intersects(if is_root { SINGLE } else { MULTI });
    // Stop reading at prefixes that cannot reach a spelling accepted by emoji@1.
    (accepted || next.continuation_facts().intersects(MULTI)).then_some((next, accepted))
}

/// Trigger predicate for `emoji@1` (can start at position 0 or mid-cluster inside `longest`).
#[inline]
pub(crate) fn emoji_trigger(edition: Edition, scalar: char, _facts: ScalarFacts) -> bool {
    edition.unicode().is_emoji_starter(scalar)
}

/// O(1) streaming tracker for `emoji::listed_cluster(edition, cluster)`.
#[derive(Clone, Copy)]
pub(super) struct ListedClusterTracker {
    edition: Edition,
    len: u64,
    first_is_tp_base: bool,
    second_is_fe0e: bool,
    cursor: EmojiCursor,
    is_root: bool,
    element_ok: bool,
    element_accepted: bool,
}

impl ListedClusterTracker {
    pub(super) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            len: 0,
            first_is_tp_base: false,
            second_is_fe0e: false,
            cursor: edition.unicode().emoji_cursor(),
            is_root: true,
            element_ok: true,
            element_accepted: false,
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::new(self.edition);
    }

    pub(super) fn push(&mut self, scalar: char) {
        self.len += 1;
        if self.len == 1 {
            self.first_is_tp_base = self.edition.unicode().text_presentation_base(scalar);
        } else if self.len == 2 {
            self.second_is_fe0e = scalar == '\u{FE0E}';
        }
        if self.element_ok {
            if let Some((next, accepted)) = advance(self.cursor, self.is_root, scalar) {
                self.cursor = next;
                self.is_root = false;
                self.element_accepted = accepted;
            } else {
                self.element_ok = false;
            }
        }
    }

    /// Whether the cluster can no longer possibly be a listed cluster regardless of more scalars.
    pub(super) const fn is_definitely_not_listed(&self) -> bool {
        !(self.element_ok || self.len == 1 && self.first_is_tp_base)
    }

    pub(super) const fn is_listed(&self) -> bool {
        (self.len == 2 && self.first_is_tp_base && self.second_is_fe0e)
            || (self.element_ok && self.element_accepted)
    }
}

/// Resumable `RuleMachine` for `emoji@1`.
///
/// Requires `facts.is_cluster_start` to be populated by the driver.
pub(crate) struct EmojiMachine {
    edition: Edition,
    in_cluster: bool,
    cluster_start: usize,
    cluster_end: usize,
    // `joined` state machine (splits cluster on U+200D)
    joined_linked: bool,
    joined_ok: bool,
    joined_cursor: EmojiCursor,
    joined_root: bool,
    joined_accepted: bool,
    // `longest` fallback window (bounded stack buffer + metered overflow)
    fb_inline: [(char, usize, usize); 16],
    fb_inline_len: usize,
    fb_overflow: Vec<(char, usize, usize)>,
    fb_overflow_head: usize,
    fb_overflow_cap: usize,
    // Buffered fallback matches held only while `joined_ok` is still true.
    out_inline: [Range<usize>; 4],
    out_inline_len: usize,
    out_overflow: Vec<Range<usize>>,
    out_overflow_cap: usize,
}

impl EmojiMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            in_cluster: false,
            cluster_start: 0,
            cluster_end: 0,
            joined_linked: false,
            joined_ok: true,
            joined_cursor: edition.unicode().emoji_cursor(),
            joined_root: true,
            joined_accepted: false,
            fb_inline: [('\0', 0, 0); 16],
            fb_inline_len: 0,
            fb_overflow: Vec::new(),
            fb_overflow_head: 0,
            fb_overflow_cap: 0,
            out_inline: [0..0, 0..0, 0..0, 0..0],
            out_inline_len: 0,
            out_overflow: Vec::new(),
            out_overflow_cap: 0,
        }
    }

    #[inline]
    pub(crate) const fn cluster_start(&self) -> Option<usize> {
        if self.in_cluster {
            Some(self.cluster_start)
        } else {
            None
        }
    }

    #[inline]
    pub(crate) fn delayed_snap_start(&self) -> Option<usize> {
        if self.in_cluster && self.joined_ok {
            Some(self.cluster_start)
        } else if self.fb_len() > 8 {
            self.fb_get(0).map(|(_, s, _)| s)
        } else {
            None
        }
    }

    fn reset_cluster(&mut self, start: usize, acct: &mut Accounting<'_>) {
        if self.fb_overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.fb_overflow, &mut self.fb_overflow_cap);
        }
        if self.out_overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.out_overflow, &mut self.out_overflow_cap);
        }
        self.in_cluster = true;
        self.cluster_start = start;
        self.cluster_end = start;
        self.joined_linked = false;
        self.joined_ok = true;
        self.joined_cursor = self.edition.unicode().emoji_cursor();
        self.joined_root = true;
        self.joined_accepted = false;
        self.fb_inline_len = 0;
        self.fb_overflow_head = 0;
        self.out_inline_len = 0;
    }

    fn fb_len(&self) -> usize {
        self.fb_inline_len + self.fb_overflow.len().saturating_sub(self.fb_overflow_head)
    }

    fn fb_get(&self, idx: usize) -> Option<(char, usize, usize)> {
        if idx < self.fb_inline_len {
            self.fb_inline.get(idx).copied()
        } else {
            self.fb_overflow
                .get(self.fb_overflow_head + (idx - self.fb_inline_len))
                .copied()
        }
    }

    fn fb_pop_front(&mut self, count: usize) {
        let mut rem = count;
        if rem >= self.fb_inline_len {
            rem -= self.fb_inline_len;
            self.fb_inline_len = 0;
            self.fb_overflow_head = (self.fb_overflow_head + rem).min(self.fb_overflow.len());
        } else {
            for i in rem..self.fb_inline_len {
                if let Some(&v) = self.fb_inline.get(i)
                    && let Some(dst) = self.fb_inline.get_mut(i - rem)
                {
                    *dst = v;
                }
            }
            self.fb_inline_len -= rem;
        }
        // Refill inline from overflow head if inline is empty.
        while self.fb_inline_len < self.fb_inline.len()
            && self.fb_overflow_head < self.fb_overflow.len()
        {
            if let Some(&v) = self.fb_overflow.get(self.fb_overflow_head)
                && let Some(dst) = self.fb_inline.get_mut(self.fb_inline_len)
            {
                *dst = v;
                self.fb_inline_len += 1;
            }
            self.fb_overflow_head += 1;
        }
        if self.fb_overflow_head >= self.fb_overflow.len() && !self.fb_overflow.is_empty() {
            self.fb_overflow.clear();
            self.fb_overflow_head = 0;
        }
    }

    fn fb_push(
        &mut self,
        item: (char, usize, usize),
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if self.fb_inline_len < self.fb_inline.len()
            && self.fb_overflow_head >= self.fb_overflow.len()
        {
            if let Some(dst) = self.fb_inline.get_mut(self.fb_inline_len) {
                *dst = item;
                self.fb_inline_len += 1;
            }
            Ok(())
        } else {
            acct.push_tracked(&mut self.fb_overflow, &mut self.fb_overflow_cap, item)
        }
    }

    fn flush_buffered_out(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        for i in 0..self.out_inline_len {
            if let Some(span) = self.out_inline.get(i).cloned() {
                emit(Event::complete(span, MatchKind::Emoji), acct)?;
            }
        }
        self.out_inline_len = 0;
        for span in self.out_overflow.drain(..) {
            emit(Event::complete(span, MatchKind::Emoji), acct)?;
        }
        if self.out_overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.out_overflow, &mut self.out_overflow_cap);
        }
        Ok(())
    }

    fn record_fallback_match(
        &mut self,
        span: Range<usize>,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.joined_ok {
            return emit(Event::complete(span, MatchKind::Emoji), acct);
        }
        if self.out_inline_len < self.out_inline.len() && self.out_overflow.is_empty() {
            if let Some(dst) = self.out_inline.get_mut(self.out_inline_len) {
                *dst = span;
                self.out_inline_len += 1;
            }
            Ok(())
        } else {
            acct.push_tracked(&mut self.out_overflow, &mut self.out_overflow_cap, span)
        }
    }

    fn drain_fb(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let unicode = self.edition.unicode();
        while self.fb_len() > 0 {
            let Some((first, s0, _)) = self.fb_get(0) else {
                break;
            };
            if self.fb_len() == 1 && !eof {
                break;
            }
            if let Some((second, _, _)) = self.fb_get(1)
                && second == '\u{FE0E}'
                && unicode.text_presentation_base(first)
            {
                self.fb_pop_front(2);
                continue;
            }
            let mut cursor = unicode.emoji_cursor();
            let mut best_end = 0usize;
            let mut best_count = 0usize;
            let mut need_more = false;
            let len = self.fb_len();
            for idx in 0..len {
                let Some((c, _, e)) = self.fb_get(idx) else {
                    break;
                };
                if unicode.text_presentation_base(c) {
                    if let Some((next_c, _, _)) = self.fb_get(idx + 1) {
                        if next_c == '\u{FE0E}' {
                            break;
                        }
                    } else if !eof {
                        need_more = true;
                        break;
                    }
                }
                let Some((next, accepted)) = advance(cursor, idx == 0, c) else {
                    break;
                };
                cursor = next;
                if accepted {
                    best_end = e;
                    best_count = idx + 1;
                }
                if idx + 1 == len && !eof {
                    need_more = true;
                    break;
                }
            }
            if need_more {
                break;
            }
            if best_count > 0 {
                self.record_fallback_match(s0..best_end, acct, emit)?;
                self.fb_pop_front(best_count);
            } else {
                self.fb_pop_front(1);
            }
        }
        Ok(())
    }

    fn flush_cluster(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.in_cluster {
            return Ok(());
        }
        self.in_cluster = false;
        let res = if self.joined_ok && self.joined_linked && self.joined_accepted {
            emit(
                Event::complete(self.cluster_start..self.cluster_end, MatchKind::Emoji),
                acct,
            )
        } else {
            self.joined_ok = false;
            self.flush_buffered_out(acct, emit)
                .and_then(|()| self.drain_fb(true, acct, emit))
        };
        if self.fb_overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.fb_overflow, &mut self.fb_overflow_cap);
        }
        if self.out_overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.out_overflow, &mut self.out_overflow_cap);
        }
        self.fb_inline_len = 0;
        self.fb_overflow_head = 0;
        self.out_inline_len = 0;
        res
    }
}

impl RuleMachine for EmojiMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        _ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.edition.unicode().has_emoji_data() {
            return Err(Exhaustion::Internal);
        }
        if facts.is_cluster_start {
            self.flush_cluster(acct, emit)?;
            if !self.edition.unicode().is_emoji_starter(scalar) {
                return Ok(());
            }
            self.reset_cluster(start, acct);
        } else if !self.in_cluster {
            if !self.edition.unicode().is_emoji_starter(scalar) {
                return Ok(());
            }
            // Waking mid-cluster: `joined` can never match since the cluster's base scalar was
            // not an emoji starter, so stream `longest` directly.
            self.reset_cluster(start, acct);
            self.joined_ok = false;
        }
        self.cluster_end = end;

        // 1. Update `joined` state machine.
        if self.joined_ok {
            if scalar == '\u{200D}' {
                if !self.joined_accepted {
                    self.joined_ok = false;
                    self.flush_buffered_out(acct, emit)?;
                } else {
                    self.joined_linked = true;
                    self.joined_cursor = self.edition.unicode().emoji_cursor();
                    self.joined_root = true;
                    self.joined_accepted = false;
                }
            } else if let Some((next, accepted)) =
                advance(self.joined_cursor, self.joined_root, scalar)
            {
                self.joined_cursor = next;
                self.joined_root = false;
                self.joined_accepted = accepted;
            } else {
                self.joined_ok = false;
                self.flush_buffered_out(acct, emit)?;
            }
        }

        // 2. Update `longest` fallback matcher.
        self.fb_push((scalar, start, end), acct)?;
        self.drain_fb(false, acct, emit)
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.edition.unicode().has_emoji_data() {
            return Err(Exhaustion::Internal);
        }
        self.flush_cluster(acct, emit)
    }

    #[inline]
    fn is_idle(&self) -> bool {
        !self.in_cluster
    }
}
