//! Shared per-scalar facts, sliding context, `RuleMachine` trait, and bitmask helpers for the
//! fused single-pass matcher engine.

use bounded_unicode::{JoiningType, MajorCategory, ScalarClasses, ScalarProps};

use super::context::is_line_break;
use super::{Event, Start};
use crate::accounting::Accounting;
use crate::{Class, Classes, Edition, Exhaustion, RuleId};

// Every catalogue rule plus the repertoire fits in one `u64` bitmask.
const _: () = {
    assert!(RuleId::ALL.len() < 64);
};

/// Bit position of `rule` in dispatcher masks.
#[inline]
pub(crate) const fn rule_bit(rule: RuleId) -> u64 {
    1u64 << rule.index()
}

/// Bit position of `repertoire@1` in dispatcher masks.
#[allow(dead_code)]
pub(crate) const REPERTOIRE_BIT: u64 = 1u64 << RuleId::ALL.len();

/// Every rule bit we can address in a `u64`.
#[cfg(test)]
#[allow(dead_code)]
pub(crate) const ALL_RULES_MASK: u64 = (1u64 << RuleId::ALL.len()) - 1;

/// Per-scalar properties fetched **once** per scalar and shared by every rule.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScalarFacts {
    pub(crate) props: ScalarProps,
    pub(crate) classes: Classes,
    pub(crate) grapheme_extender: bool,
    /// Set by the dispatcher when grapheme-cluster tracking is active; `false` otherwise.
    #[allow(dead_code)]
    pub(crate) is_cluster_start: bool,
}

impl ScalarFacts {
    /// Load all shared properties for `scalar` with one `bounded-unicode` lookup.
    #[inline]
    pub(crate) fn of(edition: Edition, scalar: char) -> Self {
        let unicode = edition.unicode();
        let props = unicode.scalar_props(scalar);
        let classes = Classes::from_scalar_classes(props.scalar_classes());
        let grapheme_extender = unicode.is_grapheme_extender_props(props);
        Self {
            props,
            classes,
            grapheme_extender,
            is_cluster_start: false,
        }
    }

    #[inline]
    #[allow(dead_code)]
    pub(crate) const fn scalar_classes(self) -> ScalarClasses {
        self.props.scalar_classes()
    }

    #[inline]
    pub(crate) const fn major_category(self) -> MajorCategory {
        self.props.major_category()
    }

    #[inline]
    #[allow(dead_code)]
    pub(crate) const fn joining_type(self) -> JoiningType {
        self.props.joining_type()
    }

    #[inline]
    pub(crate) const fn is_mark(self) -> bool {
        self.props.is_mark()
    }

    #[inline]
    #[allow(dead_code)]
    pub(crate) const fn is_nfc_quick_check_yes(self) -> bool {
        self.props.is_nfc_quick_check_yes()
    }

    #[inline]
    pub(crate) const fn is_grapheme_extender(self) -> bool {
        self.grapheme_extender
    }

    #[inline]
    pub(crate) const fn is_line_end_space(self, scalar: char) -> bool {
        scalar == '\t'
            || (matches!(self.major_category(), MajorCategory::Separator)
                && !is_line_break(scalar)
                && scalar != '\u{1680}')
    }

    #[inline]
    pub(crate) const fn is_outer_whitespace(self, scalar: char) -> bool {
        matches!(scalar, '\n' | '\r') || self.is_line_end_space(scalar)
    }

    #[inline]
    pub(crate) const fn is_horizontal_whitespace(self, scalar: char) -> bool {
        self.classes.contains(Class::WhiteSpace) && !is_line_break(scalar)
    }
}

/// Sliding O(1) context maintained by the dispatcher between scalars, using zero table lookups.
///
/// Matches the exact previous-scalar definitions required by each rule machine when waking from
/// idle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SharedContext {
    pub(crate) prev: Option<char>,
    pub(crate) prev_start: usize,
    pub(crate) prev2: Option<char>,
    pub(crate) prev3: Option<char>,
    pub(crate) prev_is_mark: bool,
    pub(crate) prev_non_mark: Option<char>,
    pub(crate) prev_before_non_mark: Option<char>,
    /// Latest scalar skipped over by `detached-marks@1` NOT applied: i.e. latest scalar that is
    /// neither `U+200D` nor a format grapheme extender.
    pub(crate) prev_non_format_extender: Option<char>,
    pub(crate) seen_any: bool,
    // Context excluding a leading signature U+FEFF (when `start == Start::Input && !seen_any`),
    // used by `paste-debris@1` and `invisibles@1`.
    pub(crate) prev_non_sig: Option<char>,
    pub(crate) prev_non_zwnj: Option<char>,
    pub(crate) prev2_non_zwnj: Option<char>,
    pub(crate) prev_non_zwnj_is_mark: bool,
    pub(crate) prev_non_mark_non_zwnj: Option<char>,
    pub(crate) prev_non_mark_non_sig: Option<char>,
    pub(crate) prev_debris_side: Option<char>,
    pub(crate) prev_zwsp_side: Option<char>,
    /// Latest scalar other than `U+200B` and `U+2060` (for repeated direction marks / soft hyphens).
    pub(crate) prev_non_zwsp_wj: Option<char>,
}

/// How much sliding context the active rules require.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CtxMode {
    None,
    PrevOnly,
    Basic,
    #[allow(dead_code)]
    Full,
}

impl SharedContext {
    pub(crate) const fn new() -> Self {
        Self {
            prev: None,
            prev_start: 0,
            prev2: None,
            prev3: None,
            prev_is_mark: false,
            prev_non_mark: None,
            prev_before_non_mark: None,
            prev_non_format_extender: None,
            seen_any: false,
            prev_non_sig: None,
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
    pub(crate) fn advance_prev_only(&mut self, scalar: char) {
        self.prev = Some(scalar);
    }

    #[inline]
    pub(crate) fn advance_basic(&mut self, scalar: char, facts: ScalarFacts, at: usize) {
        let is_mark = facts.is_mark();
        self.prev = Some(scalar);
        self.prev_start = at;
        self.seen_any = true;
        if !is_mark {
            self.prev_before_non_mark = self.prev_non_mark;
            self.prev_non_mark = Some(scalar);
        }
        if !(scalar == '\u{200D}'
            || (facts.grapheme_extender && facts.classes.contains(Class::Format)))
        {
            self.prev_non_format_extender = Some(scalar);
        }
    }

    pub(crate) fn advance(&mut self, scalar: char, facts: ScalarFacts, at: usize, start: Start) {
        let is_mark = facts.is_mark();
        let fast = self.seen_any && !is_mark && facts.classes.is_empty();
        self.prev3 = self.prev2;
        self.prev2 = self.prev;
        self.prev = Some(scalar);
        self.prev_start = at;
        self.prev_is_mark = is_mark;
        if !is_mark {
            self.prev_before_non_mark = self.prev_non_mark;
            self.prev_non_mark = Some(scalar);
        }
        if fast {
            self.prev_non_format_extender = Some(scalar);
            self.prev_non_zwsp_wj = Some(scalar);
            self.prev_non_sig = Some(scalar);
            self.prev2_non_zwnj = self.prev_non_zwnj;
            self.prev_non_zwnj = Some(scalar);
            self.prev_non_zwnj_is_mark = false;
            self.prev_non_mark_non_zwnj = Some(scalar);
            self.prev_non_mark_non_sig = Some(scalar);
            self.prev_debris_side = Some(scalar);
            self.prev_zwsp_side = Some(scalar);
            return;
        }
        let signature = !self.seen_any && start == Start::Input && scalar == '\u{FEFF}';
        self.seen_any = true;

        if !(scalar == '\u{200D}'
            || (facts.grapheme_extender && facts.classes.contains(Class::Format)))
        {
            self.prev_non_format_extender = Some(scalar);
        }

        if !matches!(scalar, '\u{200B}' | '\u{2060}') {
            self.prev_non_zwsp_wj = Some(scalar);
        }

        if !signature {
            self.prev_non_sig = Some(scalar);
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

    /// Sync all context fields after a non-empty boring run ending at byte offset
    /// `dec_offset_after`. Rolls onto prior `self` when the run had fewer than 3 scalars or
    /// fewer than 2 non-mark scalars.
    #[inline]
    pub(crate) fn sync_boring_run(
        &mut self,
        dec_offset_after: usize,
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
        let last_start = dec_offset_after.saturating_sub(last.len_utf8());
        self.prev_start = last_start;
        self.prev_is_mark = false;
        match tail.prev_before_non_mark {
            Some(pb) => {
                self.prev_before_non_mark = Some(pb);
                self.prev_non_mark = Some(last);
            }
            None => {
                self.prev_before_non_mark = self.prev_non_mark;
                self.prev_non_mark = Some(last);
            }
        }
        self.prev_non_format_extender = Some(last);
        self.seen_any = dec_offset_after > 0;
        self.prev_non_sig = Some(last);
        self.prev_non_zwnj_is_mark = false;
        self.prev_non_mark_non_zwnj = Some(last);
        self.prev_non_mark_non_sig = Some(last);
        self.prev_debris_side = Some(last);
        self.prev_zwsp_side = Some(last);
        self.prev_non_zwsp_wj = Some(last);
    }
}

/// Sink for events emitted by one [`RuleMachine`].
pub(crate) type RuleSink<'s> = dyn FnMut(Event, &mut Accounting<'_>) -> Result<(), Exhaustion> + 's;

/// Resumable, chunk-invariant state machine implementing one matcher rule.
pub(crate) trait RuleMachine {
    /// Consume one decoded scalar with its precomputed [`ScalarFacts`], sliding context, and
    /// UTF-8 byte span `start..end`.
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion>;

    /// Flush any pending state at end of input (`end` is total decoded UTF-8 byte length).
    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion>;

    /// Whether the machine holds no open state and can skip scalars whose trigger bit is unset.
    fn is_idle(&self) -> bool;

    /// Whether the machine can never emit any further event for the rest of the input.
    fn is_permanently_done(&self) -> bool {
        false
    }
}

pub(crate) const CTX_NONE: u8 = 0;
pub(crate) const CTX_PREV: u8 = 1;
pub(crate) const CTX_BASIC: u8 = 2;
#[allow(dead_code)]
pub(crate) const CTX_FULL: u8 = 3;

#[inline(always)]
fn advance_ctx<const CTX: u8>(
    ctx: &mut SharedContext,
    scalar: char,
    facts: ScalarFacts,
    at: usize,
    start: Start,
) {
    match CTX {
        CTX_NONE => {}
        CTX_PREV => ctx.advance_prev_only(scalar),
        CTX_BASIC => ctx.advance_basic(scalar, facts, at),
        _ => ctx.advance(scalar, facts, at, start),
    }
}

/// Monomorphized single-rule driver for a stateless rule calling `stateless_hits` and
/// `emit_stateless_hit` directly so LLVM constant-folds away every unrelated rule check.
pub(crate) fn run_single_stateless<const RULE_IDX: usize, const NEEDS_FACTS: bool>(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let Some(&rule) = RuleId::ALL.get(RULE_IDX) else {
        return Err(Exhaustion::Internal);
    };
    let mask = 1u64 << RULE_IDX;
    for (at, scalar) in text.char_indices() {
        let end = at + scalar.len_utf8();
        if NEEDS_FACTS {
            let facts = ScalarFacts::of(edition, scalar);
            if super::scalars::stateless_hits(edition, scalar, facts, mask) != 0 {
                super::scalars::emit_stateless_hit(
                    edition,
                    rule,
                    scalar,
                    facts,
                    at..end,
                    acct,
                    emit,
                )?;
            }
        } else if super::dispatcher::char_only_stateless_hits(edition, scalar, mask) != 0 {
            let facts = ScalarFacts::of(edition, scalar);
            super::scalars::emit_stateless_hit(edition, rule, scalar, facts, at..end, acct, emit)?;
        }
    }
    Ok(())
}

/// Monomorphized single-rule driver for a stateful [`RuleMachine`] whose trigger reads
/// [`ScalarFacts`].
pub(crate) fn run_single_machine<M: RuleMachine, const CTX: u8>(
    edition: Edition,
    text: &str,
    start: Start,
    mut machine: M,
    trigger: impl Fn(char, ScalarFacts) -> bool,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let mut ctx = SharedContext::new();
    for (at, scalar) in text.char_indices() {
        let end = at + scalar.len_utf8();
        let facts = ScalarFacts::of(edition, scalar);
        if !machine.is_idle() || trigger(scalar, facts) {
            machine.push_scalar(scalar, facts, &ctx, at, end, acct, emit)?;
            if machine.is_permanently_done() {
                return Ok(());
            }
        }
        advance_ctx::<CTX>(&mut ctx, scalar, facts, at, start);
    }
    machine.finish(text.len(), acct, emit)
}

/// Monomorphized single-rule driver for a stateful [`RuleMachine`] whose trigger depends only
/// on `scalar`, skipping `ScalarFacts::of` completely on idle non-trigger scalars.
pub(crate) fn run_single_char_machine<M: RuleMachine, const CTX: u8>(
    edition: Edition,
    text: &str,
    start: Start,
    mut machine: M,
    trigger: impl Fn(char) -> bool,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let mut ctx = SharedContext::new();
    for (at, scalar) in text.char_indices() {
        let end = at + scalar.len_utf8();
        if !machine.is_idle() || trigger(scalar) {
            let facts = ScalarFacts::of(edition, scalar);
            machine.push_scalar(scalar, facts, &ctx, at, end, acct, emit)?;
            if machine.is_permanently_done() {
                return Ok(());
            }
            advance_ctx::<CTX>(&mut ctx, scalar, facts, at, start);
        } else if CTX == CTX_PREV {
            ctx.advance_prev_only(scalar);
        } else if CTX != CTX_NONE {
            let facts = ScalarFacts::of(edition, scalar);
            advance_ctx::<CTX>(&mut ctx, scalar, facts, at, start);
        }
    }
    machine.finish(text.len(), acct, emit)
}

/// Monomorphized single-rule driver for a stateful [`RuleMachine`] requiring
/// `facts.is_cluster_start` (`emoji@1`, `invisibles@1`).
pub(crate) fn run_single_cluster_machine<M: RuleMachine, const CTX: u8>(
    edition: Edition,
    text: &str,
    start: Start,
    mut machine: M,
    trigger: impl Fn(char, ScalarFacts) -> bool,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let mut ctx = SharedContext::new();
    let mut boundaries = edition.unicode().grapheme_boundaries();
    for (at, scalar) in text.char_indices() {
        let end = at + scalar.len_utf8();
        let mut facts = ScalarFacts::of(edition, scalar);
        facts.is_cluster_start = boundaries.starts_cluster_props(facts.props);
        if !machine.is_idle() || trigger(scalar, facts) {
            machine.push_scalar(scalar, facts, &ctx, at, end, acct, emit)?;
            if machine.is_permanently_done() {
                return Ok(());
            }
        }
        advance_ctx::<CTX>(&mut ctx, scalar, facts, at, start);
    }
    machine.finish(text.len(), acct, emit)
}

/// Monomorphized single-rule driver for a rule with both a stateless component and a stateful
/// [`RuleMachine`] (`controls-except-tab-lf@1`, `styled-alphanumerics@1`).
pub(crate) fn run_single_hybrid<const RULE_IDX: usize, M: RuleMachine, const CTX: u8>(
    edition: Edition,
    text: &str,
    start: Start,
    mut machine: M,
    trigger: impl Fn(char, ScalarFacts) -> bool,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let Some(&rule) = RuleId::ALL.get(RULE_IDX) else {
        return Err(Exhaustion::Internal);
    };
    let mask = 1u64 << RULE_IDX;
    let mut ctx = SharedContext::new();
    for (at, scalar) in text.char_indices() {
        let end = at + scalar.len_utf8();
        let facts = ScalarFacts::of(edition, scalar);
        if !machine.is_idle() || trigger(scalar, facts) {
            machine.push_scalar(scalar, facts, &ctx, at, end, acct, emit)?;
        }
        if super::scalars::stateless_hits(edition, scalar, facts, mask) != 0 {
            super::scalars::emit_stateless_hit(edition, rule, scalar, facts, at..end, acct, emit)?;
        }
        advance_ctx::<CTX>(&mut ctx, scalar, facts, at, start);
    }
    machine.finish(text.len(), acct, emit)
}
