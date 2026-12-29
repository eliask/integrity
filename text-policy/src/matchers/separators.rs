//! `nonstandard-separators`: line and paragraph separators, and the Ogham space outside Ogham
//! text; `space-variants`, which replaces the spaces that differ only in width or in breaking;
//! and `ideographic-space`, U+3000 outside East Asian text.

use super::Event;
use super::context::is_cjk_context_scalar;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind};

fn is_ogham_letter(edition: Edition, scalar: char) -> bool {
    let ogham = edition.tables().scripts.ogham;
    !ogham.is_empty()
        && edition
            .unicode()
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.intersects(ogham))
}

/// Trigger predicate for `nonstandard-separators`.
#[inline]
pub(crate) const fn nonstandard_separators_trigger(scalar: char) -> bool {
    matches!(scalar, '\u{2028}' | '\u{2029}' | '\u{1680}')
}

/// Trigger predicate for `space-variants`.
#[inline]
pub(crate) const fn space_variants_trigger(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}'
    )
}

/// Trigger predicate for `ideographic-space`.
#[inline]
pub(crate) const fn ideographic_space_trigger(scalar: char) -> bool {
    scalar == '\u{3000}'
}

/// Which rule a [`SeparatorsMachine`] matches for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeparatorRule {
    /// `nonstandard-separators`: U+2028, U+2029 and U+1680 outside Ogham text.
    Nonstandard,
    /// `space-variants`: the width and no-break spaces, except a U+00A0 directly before a
    /// combining mark, which is the mark's base.
    SpaceVariants,
    /// `ideographic-space`: U+3000 outside East Asian context.
    Ideographic,
}

#[derive(Clone, Copy)]
enum SepState {
    Idle,
    Ogham {
        start: usize,
        end: usize,
        prev_ogam: bool,
    },
    Ideographic {
        start: usize,
        count: usize,
        prev_cjk: bool,
    },
    /// A U+00A0 waiting for the next scalar: a combining mark makes it that mark's base.
    NoBreakSpace {
        start: usize,
        end: usize,
    },
}

/// Resumable `RuleMachine` shared by `nonstandard-separators`, `space-variants` and
/// `ideographic-space`, which all decide a space by what stands beside it. It reads the Ogham
/// and CJK script sets from the edition only at those spaces, so the three machines the
/// dispatcher holds stay small.
pub(crate) struct SeparatorsMachine {
    edition: Edition,
    rule: SeparatorRule,
    state: SepState,
}

impl SeparatorsMachine {
    pub(crate) const fn new(edition: Edition, rule: SeparatorRule) -> Self {
        Self {
            edition,
            rule,
            state: SepState::Idle,
        }
    }

    fn is_cjk_context(&self, scalar: char) -> bool {
        is_cjk_context_scalar(self.edition, self.edition.tables().scripts.cjk, scalar)
    }

    #[inline]
    pub(crate) const fn pending_start(&self) -> Option<usize> {
        match self.state {
            SepState::Idle => None,
            SepState::Ogham { start, .. }
            | SepState::Ideographic { start, .. }
            | SepState::NoBreakSpace { start, .. } => Some(start),
        }
    }

    fn flush(
        &mut self,
        after: Option<(char, ScalarFacts)>,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let state = self.state;
        self.state = SepState::Idle;
        match state {
            SepState::Idle => Ok(()),
            SepState::Ogham {
                start,
                end,
                prev_ogam,
            } => {
                let has_ogam =
                    prev_ogam || after.is_some_and(|(next, _)| is_ogham_letter(self.edition, next));
                if !has_ogam {
                    let scalar = '\u{1680}';
                    let kind = MatchKind::Scalar {
                        scalar,
                        classes: self.edition.classes(scalar),
                    };
                    emit(Event::complete(start..end, kind), acct)?;
                }
                Ok(())
            }
            SepState::Ideographic {
                start,
                count,
                prev_cjk,
            } => {
                let has_cjk = prev_cjk || after.is_some_and(|(next, _)| self.is_cjk_context(next));
                if !has_cjk {
                    let len = '\u{3000}'.len_utf8();
                    for i in 0..count {
                        let at = start + i * len;
                        emit(
                            Event::repair(at..at + len, MatchKind::IdeographicSpaceContext, " "),
                            acct,
                        )?;
                    }
                }
                Ok(())
            }
            SepState::NoBreakSpace { start, end } => {
                if after.is_some_and(|(_, facts)| facts.is_mark()) {
                    return Ok(());
                }
                let scalar = '\u{00A0}';
                emit(
                    Event::repair(
                        start..end,
                        MatchKind::Scalar {
                            scalar,
                            classes: self.edition.classes(scalar),
                        },
                        " ",
                    ),
                    acct,
                )
            }
        }
    }
}

impl RuleMachine for SeparatorsMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let SepState::Ideographic { count, .. } = &mut self.state
            && scalar == '\u{3000}'
        {
            *count += 1;
            return Ok(());
        }

        // Flush any open run or held U+00A0 against `scalar` before handling `scalar`.
        let prev_was_space_sep = !matches!(self.state, SepState::Idle);
        self.flush(Some((scalar, facts)), acct, emit)?;

        match (self.rule, scalar) {
            (SeparatorRule::Nonstandard, '\u{2028}' | '\u{2029}') => {
                emit(
                    Event::complete(
                        start..end,
                        MatchKind::Scalar {
                            scalar,
                            classes: facts.classes,
                        },
                    ),
                    acct,
                )?;
            }
            (SeparatorRule::Nonstandard, '\u{1680}') => {
                let prev_ogam = !prev_was_space_sep
                    && ctx
                        .prev_non_mark
                        .is_some_and(|prev| is_ogham_letter(self.edition, prev));
                self.state = SepState::Ogham {
                    start,
                    end,
                    prev_ogam,
                };
            }
            (SeparatorRule::Ideographic, '\u{3000}') => {
                let prev_cjk = !prev_was_space_sep
                    && ctx.prev_non_mark.is_some_and(|p| self.is_cjk_context(p));
                self.state = SepState::Ideographic {
                    start,
                    count: 1,
                    prev_cjk,
                };
            }
            (SeparatorRule::SpaceVariants, '\u{00A0}') => {
                self.state = SepState::NoBreakSpace { start, end };
            }
            (SeparatorRule::SpaceVariants, '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}') => {
                emit(
                    Event::repair(
                        start..end,
                        MatchKind::Scalar {
                            scalar,
                            classes: facts.classes,
                        },
                        " ",
                    ),
                    acct,
                )?;
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.flush(None, acct, emit)
    }

    #[inline]
    fn is_idle(&self) -> bool {
        matches!(self.state, SepState::Idle)
    }
}
