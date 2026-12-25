//! `nonstandard-separators@1`: line and paragraph separators, and the Ogham and ideographic
//! spaces outside the script they belong to; and `space-variants@1`, which replaces the spaces
//! that differ only in width, an ideographic space outside CJK text among them.

use bounded_unicode::{Script, ScriptSet};

use super::Event;
use super::context::{CJK_PUNCTUATION, cjk_scripts, is_fullwidth_ascii};
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind};

fn is_ogham_letter(edition: Edition, ogam: Option<Script>, scalar: char) -> bool {
    ogam.is_some_and(|ogam| {
        edition
            .unicode()
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.contains(ogam))
    })
}

fn is_cjk_context_scalar(edition: Edition, cjk_scripts: ScriptSet, scalar: char) -> bool {
    scalar == '\u{3007}'
        || CJK_PUNCTUATION.contains(scalar)
        || is_fullwidth_ascii(scalar)
        || edition
            .unicode()
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.intersects(cjk_scripts))
}

/// Trigger predicate for `nonstandard-separators@1`.
#[inline]
pub(crate) const fn nonstandard_separators_trigger(scalar: char) -> bool {
    matches!(scalar, '\u{2028}' | '\u{2029}' | '\u{1680}' | '\u{3000}')
}

/// Trigger predicate for `space-variants@1`.
#[inline]
pub(crate) const fn space_variants_trigger(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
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
}

/// Resumable `RuleMachine` for both `nonstandard-separators@1` (`separators = true`) and
/// `space-variants@1` (`separators = false`).
pub(crate) struct SeparatorsMachine {
    edition: Edition,
    separators: bool,
    ogam: Option<Script>,
    cjk_scripts: ScriptSet,
    state: SepState,
}

impl SeparatorsMachine {
    pub(crate) fn new(edition: Edition, separators: bool) -> Self {
        Self {
            edition,
            separators,
            ogam: if separators {
                edition.unicode().script_from_name("Ogam")
            } else {
                None
            },
            cjk_scripts: cjk_scripts(edition),
            state: SepState::Idle,
        }
    }

    #[inline]
    pub(crate) const fn pending_start(&self) -> Option<usize> {
        match self.state {
            SepState::Idle => None,
            SepState::Ogham { start, .. } | SepState::Ideographic { start, .. } => Some(start),
        }
    }

    fn flush(
        &mut self,
        after: Option<char>,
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
                let has_ogam = prev_ogam
                    || after.is_some_and(|next| is_ogham_letter(self.edition, self.ogam, next));
                if !has_ogam && self.separators {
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
                let has_cjk = prev_cjk
                    || after.is_some_and(|next| {
                        is_cjk_context_scalar(self.edition, self.cjk_scripts, next)
                    });
                if !has_cjk {
                    let len = '\u{3000}'.len_utf8();
                    let classes = self.edition.classes('\u{3000}');
                    for i in 0..count {
                        let at = start + i * len;
                        let event = if self.separators {
                            Event::complete(at..at + len, MatchKind::IdeographicSpaceContext)
                        } else {
                            Event::repair(
                                at..at + len,
                                MatchKind::Scalar {
                                    scalar: '\u{3000}',
                                    classes,
                                },
                                " ",
                            )
                        };
                        emit(event, acct)?;
                    }
                }
                Ok(())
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

        // Flush any open Ogham or U+3000 run against `scalar` before handling `scalar`.
        let prev_was_space_sep = !matches!(self.state, SepState::Idle);
        self.flush(Some(scalar), acct, emit)?;

        match scalar {
            '\u{2028}' | '\u{2029}' if self.separators => {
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
            '\u{1680}' if self.separators => {
                let prev_ogam = !prev_was_space_sep
                    && ctx
                        .prev_non_mark
                        .is_some_and(|prev| is_ogham_letter(self.edition, self.ogam, prev));
                self.state = SepState::Ogham {
                    start,
                    end,
                    prev_ogam,
                };
            }
            '\u{3000}' => {
                let prev_cjk = !prev_was_space_sep
                    && ctx.prev_non_mark.is_some_and(|prev| {
                        is_cjk_context_scalar(self.edition, self.cjk_scripts, prev)
                    });
                self.state = SepState::Ideographic {
                    start,
                    count: 1,
                    prev_cjk,
                };
            }
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' if !self.separators => {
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
