//! `paste-debris@1`: characters that copying leaves in text, which the repair deletes; and
//! `word-joiners@1`: a U+2060 WORD JOINER between two visible characters, an author's request
//! that no line break falls there.

use super::context::{
    ZeroWidthSpaceContext, in_zero_width_run_pub, is_jamo_separation, is_word_joining_window,
    non_joiner_is_orthographic, non_joiner_unresolved, opens_text_pub, passed_by_debris_test_pub,
    zwsp_classify_with_after,
};
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use super::{Event, Start};
use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind};

/// Trigger predicate for `word-joiners@1`.
#[inline]
pub(crate) const fn word_joiners_trigger(scalar: char) -> bool {
    scalar == '\u{2060}'
}

/// Resumable 0-allocation `RuleMachine` for `word-joiners@1`.
#[derive(Clone, Copy)]
pub(crate) struct WordJoinersMachine {
    edition: Edition,
    back3: Option<char>,
    back2: Option<char>,
    back1: Option<char>,
    buf: [(char, usize, usize); 4],
    len: usize,
}

impl WordJoinersMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            back3: None,
            back2: None,
            back1: None,
            buf: [('\0', 0, 0); 4],
            len: 0,
        }
    }

    #[inline]
    pub(crate) fn pending_start(&self) -> Option<usize> {
        (self.len > 0)
            .then(|| self.buf.first().map(|&(_, start, _)| start))
            .flatten()
    }

    #[allow(clippy::indexing_slicing)] // All accesses are bounded by `self.len <= 4`.
    fn drain(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        while self.len > 0 {
            let (ch, start, end) = self.buf[0];
            if ch == '\u{2060}' {
                if !eof && self.len < 4 {
                    break;
                }
                let after = (self.len > 1).then(|| self.buf[1].0);
                let ahead2 = (self.len > 2).then(|| self.buf[2].0);
                let ahead3 = (self.len > 3).then(|| self.buf[3].0);
                if is_word_joining_window(
                    self.edition,
                    self.back3,
                    self.back2,
                    self.back1,
                    after,
                    ahead2,
                    ahead3,
                ) {
                    let classes = self.edition.classes(ch);
                    emit(
                        Event::repair(
                            start..end,
                            MatchKind::Scalar {
                                scalar: ch,
                                classes,
                            },
                            "",
                        ),
                        acct,
                    )?;
                }
            }
            self.back3 = self.back2;
            self.back2 = self.back1;
            self.back1 = Some(ch);
            for i in 1..self.len {
                self.buf[i - 1] = self.buf[i];
            }
            self.len -= 1;
        }
        Ok(())
    }
}

impl RuleMachine for WordJoinersMachine {
    #[allow(clippy::indexing_slicing)] // `self.len < 4` is maintained by `drain`.
    fn push_scalar(
        &mut self,
        scalar: char,
        _facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.len == 0 {
            self.back3 = ctx.prev3;
            self.back2 = ctx.prev2;
            self.back1 = ctx.prev;
        }
        self.buf[self.len] = (scalar, start, end);
        self.len += 1;
        self.drain(false, acct, emit)
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.drain(true, acct, emit)
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.len == 0
    }
}

/// Trigger predicate for `paste-debris@1`.
#[inline]
pub(crate) const fn paste_debris_trigger(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{FEFF}'
            | '\u{200B}'
            | '\u{200C}'
            | '\u{2060}'
            | '\u{00AD}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
    )
}

#[derive(Clone, Copy)]
enum PendingDebris {
    Immediate {
        start: usize,
        end: usize,
        scalar: char,
    },
    Zwsp {
        start: usize,
        count: usize,
        before: Option<char>,
        seen_zwsp_before: bool,
        resolved_after: Option<Option<char>>,
    },
    Zwnj {
        start: usize,
        count: usize,
        letter_side: Option<char>,
        debris_side: Option<char>,
        resolved_debris: Option<bool>,
    },
}

impl PendingDebris {
    #[inline]
    const fn start(&self) -> usize {
        match *self {
            Self::Immediate { start, .. } | Self::Zwsp { start, .. } | Self::Zwnj { start, .. } => {
                start
            }
        }
    }
}

/// Resumable `RuleMachine` for `paste-debris@1`.
///
/// Uses a 4-slot stack window for `U+2060` and `U+200C` fixed lookaheads and an inline-8 +
/// metered-`TrackedVec` FIFO queue (with RLE folding for homogeneous `U+200B` and `U+200C` runs)
/// for deferred Case 2 runs.
pub(crate) struct PasteDebrisMachine {
    edition: Edition,
    start_mode: Start,
    // Lookahead window (on original decoded stream)
    back3: Option<char>,
    back2: Option<char>,
    back1: Option<char>,
    win: [(char, usize, usize); 4],
    win_len: usize,
    // Running scanner state synced to the front of `win`
    seen_any: bool,
    repeated: Option<char>,
    // NonJoinerScan state (signature-stripped)
    nj_letter_side: Option<char>,
    nj_recent: [Option<char>; 2],
    nj_base: Option<char>,
    nj_mark_base: Option<char>,
    nj_debris_side: Option<char>,
    // ZeroWidthSpaceScan state (signature-stripped)
    zwsp_before: Option<char>,
    zwsp_seen: bool,
    // FIFO queue of unresolved/ordered debris emissions
    inline: [PendingDebris; 8],
    inline_len: usize,
    overflow: Vec<PendingDebris>,
    overflow_head: usize,
    overflow_cap: usize,
    has_unresolved_zwsp: bool,
    has_unresolved_zwnj: bool,
}

impl PasteDebrisMachine {
    pub(crate) const fn set_start_mode(&mut self, start_mode: Start) {
        self.start_mode = start_mode;
    }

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
            nj_letter_side: None,
            nj_recent: [None, None],
            nj_base: None,
            nj_mark_base: None,
            nj_debris_side: None,
            zwsp_before: None,
            zwsp_seen: false,
            inline: [PendingDebris::Immediate {
                start: 0,
                end: 0,
                scalar: '\0',
            }; 8],
            inline_len: 0,
            overflow: Vec::new(),
            overflow_head: 0,
            overflow_cap: 0,
            has_unresolved_zwsp: false,
            has_unresolved_zwnj: false,
        }
    }

    fn seed_from_ctx(&mut self, ctx: &SharedContext) {
        self.back3 = ctx.prev3;
        self.back2 = ctx.prev2;
        self.back1 = ctx.prev;
        self.seen_any = ctx.seen_any;
        self.repeated = ctx.prev_non_zwsp_wj;
        self.nj_letter_side = ctx.prev_non_mark_non_sig;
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

    fn pending_is_empty(&self) -> bool {
        self.inline_len == 0 && self.overflow_head >= self.overflow.len()
    }

    #[inline]
    pub(crate) fn pending_start(&self) -> Option<usize> {
        let win_s = (self.win_len > 0)
            .then(|| self.win.first().map(|&(_, s, _)| s))
            .flatten();
        let q_s = if self.inline_len > 0 {
            self.inline.first().map(PendingDebris::start)
        } else {
            self.overflow
                .get(self.overflow_head)
                .map(PendingDebris::start)
        };
        match (win_s, q_s) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn emit_debris(
        edition: Edition,
        start: usize,
        end: usize,
        scalar: char,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let classes = edition.classes(scalar);
        emit(
            Event::repair(start..end, MatchKind::Scalar { scalar, classes }, ""),
            acct,
        )
    }

    fn flush_ready(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let edition = self.edition;
        // Flush resolved items strictly from the front of the FIFO queue.
        while self.inline_len > 0 {
            let Some(&front) = self.inline.first() else {
                break;
            };
            let ready = match front {
                PendingDebris::Immediate { .. } => true,
                PendingDebris::Zwsp { resolved_after, .. } => resolved_after.is_some(),
                PendingDebris::Zwnj {
                    resolved_debris, ..
                } => resolved_debris.is_some(),
            };
            if !ready {
                break;
            }
            // Shift front out of inline (refilling from overflow if non-empty is rare).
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
                PendingDebris::Immediate { start, end, scalar } => {
                    Self::emit_debris(edition, start, end, scalar, acct, emit)?;
                }
                PendingDebris::Zwsp {
                    start,
                    count,
                    before,
                    seen_zwsp_before,
                    resolved_after: Some(after),
                } => {
                    let len = '\u{200B}'.len_utf8();
                    let classes = edition.classes('\u{200B}');
                    // Only the first of the run can follow no U+200B, so one classification
                    // serves the first and one the rest.
                    let first_ctx =
                        zwsp_classify_with_after(edition, before, after, seen_zwsp_before);
                    let rest_ctx = if seen_zwsp_before {
                        first_ctx
                    } else {
                        zwsp_classify_with_after(edition, before, after, true)
                    };
                    for i in 0..count {
                        let ctx = if i == 0 { first_ctx } else { rest_ctx };
                        if !matches!(
                            ctx,
                            ZeroWidthSpaceContext::WordBreak
                                | ZeroWidthSpaceContext::JamoSeparation
                                | ZeroWidthSpaceContext::ViramaBoundary
                        ) {
                            let at = start + i * len;
                            emit(
                                Event::repair(
                                    at..at + len,
                                    MatchKind::Scalar {
                                        scalar: '\u{200B}',
                                        classes,
                                    },
                                    "",
                                ),
                                acct,
                            )?;
                        }
                    }
                }
                PendingDebris::Zwnj {
                    start,
                    count,
                    resolved_debris: Some(true),
                    ..
                } => {
                    let len = '\u{200C}'.len_utf8();
                    let classes = edition.classes('\u{200C}');
                    for i in 0..count {
                        let at = start + i * len;
                        emit(
                            Event::repair(
                                at..at + len,
                                MatchKind::Scalar {
                                    scalar: '\u{200C}',
                                    classes,
                                },
                                "",
                            ),
                            acct,
                        )?;
                    }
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

    fn push_pending(
        &mut self,
        item: PendingDebris,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.pending_is_empty()
            && let PendingDebris::Immediate { start, end, scalar } = item
        {
            return Self::emit_debris(self.edition, start, end, scalar, acct, emit);
        }
        // RLE-fold contiguous identical unresolved Zwsp or Zwnj entries.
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
                    PendingDebris::Zwsp {
                        start: ls,
                        count: lc,
                        before: lb,
                        resolved_after: None,
                        ..
                    },
                    PendingDebris::Zwsp {
                        start: ns,
                        before: nb,
                        resolved_after: None,
                        ..
                    },
                ) if *lb == nb && *ls + *lc * 3 == ns => {
                    *lc += 1;
                    return Ok(());
                }
                (
                    PendingDebris::Zwnj {
                        start: ls,
                        count: lc,
                        letter_side: ll,
                        debris_side: ld,
                        resolved_debris: None,
                        ..
                    },
                    PendingDebris::Zwnj {
                        start: ns,
                        letter_side: nl,
                        debris_side: nd,
                        resolved_debris: None,
                        ..
                    },
                ) if *ll == nl && *ld == nd && *ls + *lc * 3 == ns => {
                    *lc += 1;
                    return Ok(());
                }
                _ => {}
            }
        }
        match item {
            PendingDebris::Zwsp {
                resolved_after: None,
                ..
            } => self.has_unresolved_zwsp = true,
            PendingDebris::Zwnj {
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
            if let PendingDebris::Zwsp { resolved_after, .. } = item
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
            if let PendingDebris::Zwnj {
                resolved_debris, ..
            } = item
                && resolved_debris.is_none()
            {
                *resolved_debris = Some(opens);
            }
        }
        self.has_unresolved_zwnj = false;
    }

    #[allow(clippy::indexing_slicing)] // All accesses are bounded by `self.win_len <= 4`.
    fn drain_window(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        while self.win_len > 0 {
            let (ch, start, end) = self.win[0];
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

            // Resolve pending deferred runs BEFORE advancing scanner state on `ch` (unless `ch` is
            // the leading signature, which neighbourhood scans ignore).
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
                    self.push_pending(
                        PendingDebris::Zwsp {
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
                            self.push_pending(
                                PendingDebris::Immediate {
                                    start,
                                    end,
                                    scalar: ch,
                                },
                                acct,
                                emit,
                            )?;
                        } else {
                            // Need to look past `passed_by_debris_test` scalars for opening/EOF.
                            self.push_pending(
                                PendingDebris::Zwnj {
                                    start,
                                    count: 1,
                                    letter_side: self.nj_letter_side,
                                    debris_side: self.nj_debris_side,
                                    resolved_debris: None,
                                },
                                acct,
                                emit,
                            )?;
                        }
                    }
                    // Unused `non_joiner_is_orthographic` silence check not needed here; paste-debris
                    // only checks Debris vs non-Debris.
                    let _ = non_joiner_is_orthographic;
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
                    if debris {
                        self.push_pending(
                            PendingDebris::Immediate {
                                start,
                                end,
                                scalar: ch,
                            },
                            acct,
                            emit,
                        )?;
                    }
                }
                '\u{FEFF}' if signature => {
                    self.push_pending(
                        PendingDebris::Immediate {
                            start,
                            end,
                            scalar: ch,
                        },
                        acct,
                        emit,
                    )?;
                }
                '\u{00AD}' | '\u{200E}' | '\u{200F}' | '\u{061C}' if self.repeated == Some(ch) => {
                    self.push_pending(
                        PendingDebris::Immediate {
                            start,
                            end,
                            scalar: ch,
                        },
                        acct,
                        emit,
                    )?;
                }
                _ => {}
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
                    self.nj_letter_side = Some(ch);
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
}

impl RuleMachine for PasteDebrisMachine {
    #[allow(clippy::indexing_slicing)] // `self.win_len < 4` is maintained by `drain_window`.
    fn push_scalar(
        &mut self,
        scalar: char,
        _facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.is_idle() {
            self.seed_from_ctx(ctx);
        }
        self.win[self.win_len] = (scalar, start, end);
        self.win_len += 1;
        self.drain_window(false, acct, emit)
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.drain_window(true, acct, emit)?;
        self.resolve_zwsp(None);
        self.resolve_zwnj(None);
        self.flush_ready(acct, emit)
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.win_len == 0 && self.pending_is_empty()
    }
}
