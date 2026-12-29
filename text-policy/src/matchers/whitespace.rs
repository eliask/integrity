//! Resumable `RuleMachine` implementations for line breaks, whitespace runs, and blank fields.

use super::Event;
use super::blanks::is_blank_rendering;
use super::context::is_line_break;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Exhaustion, MatchKind};

/// Trigger predicate for `cr`.
#[inline]
pub(crate) const fn cr_trigger(scalar: char) -> bool {
    scalar == '\r'
}

/// Trigger predicate for `line-breaks`.
#[inline]
pub(crate) const fn line_breaks_trigger(scalar: char) -> bool {
    is_line_break(scalar)
}

/// Resumable state machine for `cr` (replaces CR/CRLF with LF) and `line-breaks` (also
/// matches every other hard line break).
#[derive(Clone, Copy)]
pub(crate) struct LineBreaksMachine {
    is_cr_only: bool,
    pending_cr: Option<usize>,
}

impl LineBreaksMachine {
    pub(crate) const fn new(is_cr_only: bool) -> Self {
        Self {
            is_cr_only,
            pending_cr: None,
        }
    }

    fn emit_break(
        &self,
        span: std::ops::Range<usize>,
        kind: MatchKind,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let event = if self.is_cr_only {
            Event::repair(span, kind, "\n")
        } else {
            Event::complete(span, kind)
        };
        emit(event, acct)
    }
}

impl RuleMachine for LineBreaksMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        _facts: ScalarFacts,
        _ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(cr_start) = self.pending_cr.take() {
            if scalar == '\n' {
                return self.emit_break(cr_start..end, MatchKind::CrLf, acct, emit);
            }
            self.emit_break(cr_start..cr_start + 1, MatchKind::Cr, acct, emit)?;
        }
        if scalar == '\r' {
            self.pending_cr = Some(start);
        } else if !self.is_cr_only && is_line_break(scalar) {
            emit(
                Event::complete(start..end, MatchKind::HardBreak { scalar }),
                acct,
            )?;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(cr_start) = self.pending_cr.take() {
            self.emit_break(cr_start..cr_start + 1, MatchKind::Cr, acct, emit)?;
        }
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.pending_cr.is_none()
    }
}

impl LineBreaksMachine {
    #[inline]
    pub(crate) const fn pending_start(&self) -> Option<usize> {
        self.pending_cr
    }
}

/// Trigger predicate for `line-end-whitespace`.
#[inline]
pub(crate) const fn line_end_whitespace_trigger(scalar: char, facts: ScalarFacts) -> bool {
    facts.is_line_end_space(scalar)
}

/// Horizontal spaces (`U+0009` and `General_Category=Zs` except `U+1680`) before a line break or
/// end of text, deleted by the repair.
#[derive(Clone, Copy)]
pub(crate) struct LineEndWhitespaceMachine {
    run_start: Option<usize>,
}

impl LineEndWhitespaceMachine {
    pub(crate) const fn new() -> Self {
        Self { run_start: None }
    }
}

impl RuleMachine for LineEndWhitespaceMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        _ctx: &SharedContext,
        start: usize,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if facts.is_line_end_space(scalar) {
            self.run_start.get_or_insert(start);
        } else if let Some(run_start) = self.run_start.take()
            && is_line_break(scalar)
        {
            emit(
                Event::repair(run_start..start, MatchKind::LineEndWhitespace, ""),
                acct,
            )?;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(run_start) = self.run_start.take() {
            emit(
                Event::repair(run_start..end, MatchKind::LineEndWhitespace, ""),
                acct,
            )?;
        }
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.run_start.is_none()
    }
}

impl LineEndWhitespaceMachine {
    #[inline]
    pub(crate) const fn run_start(&self) -> Option<usize> {
        self.run_start
    }
}
#[inline]
pub(crate) const fn outer_whitespace_trigger(scalar: char, facts: ScalarFacts) -> bool {
    facts.is_outer_whitespace(scalar)
}

/// Edge whitespace (`U+0009`, `U+000A`, `U+000D` and `General_Category=Zs` except `U+1680`) at
/// the start or end of the text, deleted by the repair. A U+00A0 directly before a combining mark
/// is that mark's base, so the leading run ends before it.
#[derive(Clone, Copy)]
pub(crate) struct OuterWhitespaceMachine {
    run_start: Option<usize>,
    /// Where the run's last scalar starts, when it is U+00A0.
    last_nbsp: Option<usize>,
}

impl OuterWhitespaceMachine {
    pub(crate) const fn new() -> Self {
        Self {
            run_start: None,
            last_nbsp: None,
        }
    }

    #[inline]
    pub(crate) const fn run_start(&self) -> Option<usize> {
        self.run_start
    }
}

impl RuleMachine for OuterWhitespaceMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        _ctx: &SharedContext,
        start: usize,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let last_nbsp = self.last_nbsp.take();
        if facts.is_outer_whitespace(scalar) {
            self.run_start.get_or_insert(start);
            if scalar == '\u{00A0}' {
                self.last_nbsp = Some(start);
            }
        } else if self.run_start.take() == Some(0) {
            let end = match last_nbsp {
                Some(base) if facts.is_mark() => base,
                _ => start,
            };
            if end > 0 {
                emit(Event::repair(0..end, MatchKind::OuterWhitespace, ""), acct)?;
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.last_nbsp = None;
        if let Some(run_start) = self.run_start.take() {
            emit(
                Event::repair(run_start..end, MatchKind::OuterWhitespace, ""),
                acct,
            )?;
        }
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.run_start.is_none()
    }
}

/// Trigger predicate for `repeated-spaces`.
#[inline]
pub(crate) const fn repeated_spaces_trigger(scalar: char, facts: ScalarFacts) -> bool {
    facts.is_horizontal_whitespace(scalar)
}

/// A run of two or more horizontal whitespace scalars. A U+00A0 directly before a combining mark
/// is that mark's base, not part of a run, so a U+00A0 waits for the next scalar.
#[derive(Clone, Copy)]
pub(crate) struct RepeatedSpacesMachine {
    /// The run's start and whether it holds more than one scalar, not counting a held U+00A0.
    run: Option<(usize, bool)>,
    /// Where a held U+00A0 starts.
    pending_nbsp: Option<usize>,
}

impl RepeatedSpacesMachine {
    pub(crate) const fn new() -> Self {
        Self {
            run: None,
            pending_nbsp: None,
        }
    }

    #[inline]
    pub(crate) const fn run_state(&self) -> Option<(usize, bool)> {
        match (self.run, self.pending_nbsp) {
            (Some((start, _)), Some(_)) => Some((start, true)),
            (Some(run), None) => Some(run),
            (None, Some(start)) => Some((start, false)),
            (None, None) => None,
        }
    }

    fn extend(&mut self, start: usize) {
        if let Some((_, multiple)) = &mut self.run {
            *multiple = true;
        } else {
            self.run = Some((start, false));
        }
    }

    fn close(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some((run_start, true)) = self.run.take() {
            emit(
                Event::complete(run_start..end, MatchKind::RepeatedSpaces),
                acct,
            )?;
        }
        Ok(())
    }
}

impl RuleMachine for RepeatedSpacesMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        _ctx: &SharedContext,
        start: usize,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(base) = self.pending_nbsp.take() {
            if facts.is_mark() {
                return self.close(base, acct, emit);
            }
            self.extend(base);
        }
        if scalar == '\u{00A0}' {
            self.pending_nbsp = Some(start);
        } else if facts.is_horizontal_whitespace(scalar) {
            self.extend(start);
        } else {
            self.close(start, acct, emit)?;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(base) = self.pending_nbsp.take() {
            self.extend(base);
        }
        self.close(end, acct, emit)
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.run.is_none() && self.pending_nbsp.is_none()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlankState {
    Empty,
    AllBlank,
    NotBlank,
}

/// A nonempty text of characters that display blank only: whitespace, default ignorable code
/// points, and the blank glyphs of `blank-substitutes`.
#[derive(Clone, Copy)]
pub(crate) struct BlankMachine {
    state: BlankState,
}

impl BlankMachine {
    pub(crate) const fn new() -> Self {
        Self {
            state: BlankState::Empty,
        }
    }

    #[inline]
    pub(crate) const fn mark_not_blank(&mut self) {
        self.state = BlankState::NotBlank;
    }
}

impl RuleMachine for BlankMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        _ctx: &SharedContext,
        _start: usize,
        _end: usize,
        _acct: &mut Accounting<'_>,
        _emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.state == BlankState::NotBlank {
            return Ok(());
        }
        if is_blank_rendering(scalar, facts) {
            self.state = BlankState::AllBlank;
        } else {
            self.state = BlankState::NotBlank;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.state == BlankState::AllBlank && end > 0 {
            emit(Event::complete(0..end, MatchKind::BlankField), acct)?;
        }
        self.state = BlankState::NotBlank;
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        // Once NotBlank, never needs to wake again; otherwise stays awake to catch the first
        // non-blank scalar.
        self.state == BlankState::NotBlank
    }

    #[inline]
    fn is_permanently_done(&self) -> bool {
        self.state == BlankState::NotBlank
    }
}
