//! Rules that judge each scalar by itself (14 stateless rules) plus the 2 minimal-lookahead
//! stateful scalar machines (`controls-except-tab-lf` CR and `source-controls`).

use std::ops::Range;

use super::Event;
use super::context::is_direction_mark;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext, rule_bit};
use crate::accounting::Accounting;
use crate::editions::bmp_page_hit;
use crate::{Class, Classes, Edition, Exhaustion, MatchKind, RuleId, range_value};

/// Whether `scalar` is `U+00AD` SOFT HYPHEN (`soft-hyphens`).
#[inline]
pub(crate) const fn is_soft_hyphen(scalar: char) -> bool {
    scalar == '\u{00AD}'
}

/// Whether `scalar` is a hyphen variant repaired by `hyphen-variants`.
#[inline]
pub(crate) const fn is_hyphen_variant(scalar: char) -> bool {
    matches!(scalar, '\u{2010}' | '\u{2011}')
}

/// Whether `scalar` is `U+FFFC` OBJECT REPLACEMENT CHARACTER (`object-replacements`).
#[inline]
pub(crate) const fn is_object_replacement(scalar: char) -> bool {
    scalar == '\u{FFFC}'
}

/// Whether `scalar` is `U+FFFD` REPLACEMENT CHARACTER (`replacement-characters`).
#[inline]
pub(crate) const fn is_replacement_char(scalar: char) -> bool {
    scalar == '\u{FFFD}'
}

/// Whether `scalar` is a width form matched by `width-forms`. U+3000 has a rule of its own, and
/// U+FFA0 HALFWIDTH HANGUL FILLER, which shows nothing, is `invisibles`'s.
#[inline]
pub(crate) fn is_width_form(edition: Edition, scalar: char) -> bool {
    scalar != '\u{3000}'
        && scalar != '\u{FFA0}'
        && bmp_page_hit(&edition.tables().width_bmp_pages, scalar)
        && range_value(edition.tables().width_forms, scalar)
}

/// Whether `scalar` is a Latin ligature matched by `latin-ligatures`.
#[inline]
pub(crate) fn is_latin_ligature(edition: Edition, scalar: char) -> bool {
    let tables = edition.tables();
    let cp = u32::from(scalar);
    let (lo, hi) = tables.latin_ligatures_bounds;
    cp >= lo
        && cp <= hi
        && tables
            .latin_ligatures
            .iter()
            .any(|&(ligature, _)| ligature == cp)
}

/// Whether `scalar` is a styled compatibility character matched by `styled-alphanumerics`.
#[inline]
pub(crate) fn is_styled_compatibility_stateless(edition: Edition, scalar: char) -> bool {
    scalar >= '\u{00B2}'
        && bmp_page_hit(&edition.tables().styled_bmp_pages, scalar)
        && range_value(edition.tables().styled_compatibility, scalar).is_some()
}

/// Whether `review` notes `scalar` as a compatibility character: a non-ASCII scalar in the
/// edition's compatibility notes table.
#[inline]
pub(crate) fn is_compatibility_note(edition: Edition, scalar: char) -> bool {
    !scalar.is_ascii() && range_value(edition.tables().compatibility_notes, scalar)
}

/// Fast char-only check for stateless rules outside `NEEDS_FACTS_FOR_TRIGGER_MASK`.
#[inline(always)]
pub(crate) fn char_only_stateless_hits(
    edition: Edition,
    scalar: char,
    active_stateless: u64,
) -> u64 {
    if scalar < '\u{00AD}' {
        return 0;
    }
    const SPECIFIC: u64 = rule_bit(RuleId::DIRECTION_MARKS)
        | rule_bit(RuleId::SOFT_HYPHENS)
        | rule_bit(RuleId::HYPHEN_VARIANTS)
        | rule_bit(RuleId::OBJECT_REPLACEMENTS)
        | rule_bit(RuleId::REPLACEMENT_CHARACTERS);
    let mut hits = 0u64;
    if (active_stateless & SPECIFIC) != 0 {
        if (active_stateless & rule_bit(RuleId::DIRECTION_MARKS)) != 0 && is_direction_mark(scalar)
        {
            hits |= rule_bit(RuleId::DIRECTION_MARKS);
        } else if (active_stateless & rule_bit(RuleId::SOFT_HYPHENS)) != 0 && is_soft_hyphen(scalar)
        {
            hits |= rule_bit(RuleId::SOFT_HYPHENS);
        } else if (active_stateless & rule_bit(RuleId::HYPHEN_VARIANTS)) != 0
            && is_hyphen_variant(scalar)
        {
            hits |= rule_bit(RuleId::HYPHEN_VARIANTS);
        } else if (active_stateless & rule_bit(RuleId::OBJECT_REPLACEMENTS)) != 0
            && is_object_replacement(scalar)
        {
            hits |= rule_bit(RuleId::OBJECT_REPLACEMENTS);
        } else if (active_stateless & rule_bit(RuleId::REPLACEMENT_CHARACTERS)) != 0
            && is_replacement_char(scalar)
        {
            hits |= rule_bit(RuleId::REPLACEMENT_CHARACTERS);
        }
    }
    if (active_stateless & rule_bit(RuleId::WIDTH_FORMS)) != 0 && is_width_form(edition, scalar) {
        hits |= rule_bit(RuleId::WIDTH_FORMS);
    }
    if (active_stateless & rule_bit(RuleId::LATIN_LIGATURES)) != 0
        && is_latin_ligature(edition, scalar)
    {
        hits |= rule_bit(RuleId::LATIN_LIGATURES);
    }
    hits & active_stateless
}

/// The three direction-control rules, which together own every `Bidi_Control` scalar but the
/// direction marks.
pub(crate) const DIRECTION_CONTROLS_MASK: u64 = rule_bit(RuleId::DIRECTION_OVERRIDES)
    | rule_bit(RuleId::DIRECTION_ISOLATES)
    | rule_bit(RuleId::DIRECTION_EMBEDDINGS);

/// The direction-control rule that owns `scalar`: U+202A and U+202B open embeddings and U+202C
/// POP DIRECTIONAL FORMATTING closes one, U+202D and U+202E open overrides, and U+2066 to U+2069
/// open and close isolates. U+202C goes with the embeddings, since it can only end what an
/// opener before it in the same paragraph started, and an override opener stays its own rule's.
#[inline]
pub(crate) const fn direction_control_rule(scalar: char) -> Option<RuleId> {
    match scalar {
        '\u{202A}' | '\u{202B}' | '\u{202C}' => Some(RuleId::DIRECTION_EMBEDDINGS),
        '\u{202D}' | '\u{202E}' => Some(RuleId::DIRECTION_OVERRIDES),
        '\u{2066}'..='\u{2069}' => Some(RuleId::DIRECTION_ISOLATES),
        _ => None,
    }
}

/// All 16 rules that have a stateless single-scalar component.
pub(crate) const STATELESS_RULES_MASK: u64 = DIRECTION_CONTROLS_MASK
    | rule_bit(RuleId::DIRECTION_MARKS)
    | rule_bit(RuleId::CONTROLS)
    | rule_bit(RuleId::CONTROLS_EXCEPT_LF)
    | rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF)
    | rule_bit(RuleId::STYLED_ALPHANUMERICS)
    | rule_bit(RuleId::WIDTH_FORMS)
    | rule_bit(RuleId::PRIVATE_USE)
    | rule_bit(RuleId::UNASSIGNED)
    | rule_bit(RuleId::OBJECT_REPLACEMENTS)
    | rule_bit(RuleId::REPLACEMENT_CHARACTERS)
    | rule_bit(RuleId::SOFT_HYPHENS)
    | rule_bit(RuleId::HYPHEN_VARIANTS)
    | rule_bit(RuleId::LATIN_LIGATURES);

/// Compute the bitmask of stateless rules in `active_stateless` that match `scalar`.
///
/// The hot path for ordinary scalars checks all 16 stateless rules with one bitmask test and
/// skips binary searches via compile-time BMP page masks.
#[inline(always)]
pub(crate) fn stateless_hits(
    edition: Edition,
    scalar: char,
    facts: ScalarFacts,
    active_stateless: u64,
) -> u64 {
    if active_stateless == 0 {
        return 0;
    }
    const CTRL_MASK: u64 = rule_bit(RuleId::CONTROLS)
        | rule_bit(RuleId::CONTROLS_EXCEPT_LF)
        | rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF);
    const CLASS_MASK: u64 = CTRL_MASK
        | DIRECTION_CONTROLS_MASK
        | rule_bit(RuleId::PRIVATE_USE)
        | rule_bit(RuleId::UNASSIGNED);
    const SPECIFIC_CHAR_MASK: u64 = rule_bit(RuleId::DIRECTION_MARKS)
        | rule_bit(RuleId::SOFT_HYPHENS)
        | rule_bit(RuleId::HYPHEN_VARIANTS)
        | rule_bit(RuleId::OBJECT_REPLACEMENTS)
        | rule_bit(RuleId::REPLACEMENT_CHARACTERS);

    let classes = facts.classes;
    let mut hits = 0u64;

    if (active_stateless & CLASS_MASK) != 0 && !classes.is_empty() {
        if (active_stateless & CTRL_MASK) != 0 && classes.contains(Class::Control) {
            if (active_stateless & rule_bit(RuleId::CONTROLS)) != 0 {
                hits |= rule_bit(RuleId::CONTROLS);
            }
            if scalar != '\n' {
                if (active_stateless & rule_bit(RuleId::CONTROLS_EXCEPT_LF)) != 0 {
                    hits |= rule_bit(RuleId::CONTROLS_EXCEPT_LF);
                }
                if (active_stateless & rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF)) != 0
                    && scalar != '\t'
                    && scalar != '\r'
                {
                    hits |= rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF);
                }
            }
        }
        if (active_stateless & DIRECTION_CONTROLS_MASK) != 0
            && classes.contains(Class::BidiControl)
            && let Some(rule) = direction_control_rule(scalar)
        {
            hits |= rule_bit(rule);
        }
        if (active_stateless & rule_bit(RuleId::PRIVATE_USE)) != 0
            && classes.contains(Class::PrivateUse)
        {
            hits |= rule_bit(RuleId::PRIVATE_USE);
        }
        if (active_stateless & rule_bit(RuleId::UNASSIGNED)) != 0
            && (classes.contains(Class::Unassigned) || classes.contains(Class::Noncharacter))
        {
            hits |= rule_bit(RuleId::UNASSIGNED);
        }
    }
    if (active_stateless
        & (SPECIFIC_CHAR_MASK | rule_bit(RuleId::WIDTH_FORMS) | rule_bit(RuleId::LATIN_LIGATURES)))
        != 0
    {
        hits |= char_only_stateless_hits(edition, scalar, active_stateless);
    }
    if (active_stateless & rule_bit(RuleId::STYLED_ALPHANUMERICS)) != 0
        && is_styled_compatibility_stateless(edition, scalar)
    {
        hits |= rule_bit(RuleId::STYLED_ALPHANUMERICS);
    }

    hits & active_stateless
}

/// Emit the event for a stateless rule bit known to be set by [`stateless_hits`].
pub(crate) fn emit_stateless_hit(
    edition: Edition,
    rule: RuleId,
    scalar: char,
    facts: ScalarFacts,
    span: Range<usize>,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let kind = MatchKind::Scalar {
        scalar,
        classes: facts.classes,
    };
    let event = match rule {
        RuleId::DIRECTION_MARKS | RuleId::SOFT_HYPHENS => Event::repair(span, kind, ""),
        RuleId::HYPHEN_VARIANTS => Event::repair(span, kind, "-"),
        RuleId::STYLED_ALPHANUMERICS => {
            let Some(tag) = range_value(edition.tables().styled_compatibility, scalar) else {
                return Err(Exhaustion::Internal);
            };
            Event::complete(span, MatchKind::StyledCompatibility { scalar, tag })
        }
        RuleId::LATIN_LIGATURES => {
            let cp = u32::from(scalar);
            let Some(&(_, letters)) = edition
                .tables()
                .latin_ligatures
                .iter()
                .find(|&&(ligature, _)| ligature == cp)
            else {
                return Err(Exhaustion::Internal);
            };
            Event::repair(span, kind, letters)
        }
        _ => Event::complete(span, kind),
    };
    emit(event, acct)
}

/// Trigger predicate for `controls-except-tab-lf`'s stateful CR lookahead.
#[inline]
pub(crate) const fn controls_except_tab_lf_cr_trigger(scalar: char) -> bool {
    scalar == '\r'
}

/// 1-scalar lookahead for `U+000D` under `controls-except-tab-lf`: suppresses a CR that starts
/// a CRLF.
#[derive(Clone, Copy)]
pub(crate) struct ControlsExceptTabLfCrMachine {
    pending: Option<(usize, Classes)>,
}

impl ControlsExceptTabLfCrMachine {
    pub(crate) const fn new() -> Self {
        Self { pending: None }
    }
}

impl RuleMachine for ControlsExceptTabLfCrMachine {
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
        if let Some((cr_start, cr_classes)) = self.pending.take()
            && scalar != '\n'
        {
            emit(
                Event::complete(
                    cr_start..cr_start + 1,
                    MatchKind::Scalar {
                        scalar: '\r',
                        classes: cr_classes,
                    },
                ),
                acct,
            )?;
        }
        if scalar == '\r' {
            self.pending = Some((start, facts.classes));
        }
        Ok(())
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some((cr_start, cr_classes)) = self.pending.take() {
            emit(
                Event::complete(
                    cr_start..cr_start + 1,
                    MatchKind::Scalar {
                        scalar: '\r',
                        classes: cr_classes,
                    },
                ),
                acct,
            )?;
        }
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.pending.is_none()
    }
}

/// Trigger predicate for `source-controls`.
#[inline]
pub(crate) const fn source_controls_trigger(scalar: char, facts: ScalarFacts) -> bool {
    facts.classes.contains(Class::Control) && !matches!(scalar, '\t' | '\n')
}

#[derive(Clone, Copy)]
enum SourceCtrlState {
    Idle,
    Cr {
        start: usize,
        classes: Classes,
    },
    FormFeed {
        start: usize,
        classes: Classes,
    },
    FormFeedCr {
        ff_start: usize,
        ff_classes: Classes,
        cr_start: usize,
        cr_classes: Classes,
    },
}

/// Resumable state machine for `source-controls`: as `controls-except-tab-lf`, plus a
/// `U+000C` FORM FEED that is the whole of its line passes.
#[derive(Clone, Copy)]
pub(crate) struct SourceControlsMachine {
    state: SourceCtrlState,
}

impl SourceControlsMachine {
    pub(crate) const fn new() -> Self {
        Self {
            state: SourceCtrlState::Idle,
        }
    }

    fn emit_ctrl(
        start: usize,
        scalar: char,
        classes: Classes,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        emit(
            Event::complete(
                start..start + scalar.len_utf8(),
                MatchKind::Scalar { scalar, classes },
            ),
            acct,
        )
    }
}

impl RuleMachine for SourceControlsMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        match self.state {
            SourceCtrlState::Idle => {}
            SourceCtrlState::Cr {
                start: cr_start,
                classes: cr_classes,
            } => {
                self.state = SourceCtrlState::Idle;
                if scalar == '\n' {
                    return Ok(());
                }
                Self::emit_ctrl(cr_start, '\r', cr_classes, acct, emit)?;
            }
            SourceCtrlState::FormFeed {
                start: ff_start,
                classes: ff_classes,
            } => {
                if scalar == '\n' {
                    self.state = SourceCtrlState::Idle;
                    return Ok(());
                }
                if scalar == '\r' {
                    self.state = SourceCtrlState::FormFeedCr {
                        ff_start,
                        ff_classes,
                        cr_start: start,
                        cr_classes: facts.classes,
                    };
                    return Ok(());
                }
                self.state = SourceCtrlState::Idle;
                Self::emit_ctrl(ff_start, '\u{000C}', ff_classes, acct, emit)?;
            }
            SourceCtrlState::FormFeedCr {
                ff_start,
                ff_classes,
                cr_start,
                cr_classes,
            } => {
                self.state = SourceCtrlState::Idle;
                if scalar == '\n' {
                    return Ok(());
                }
                Self::emit_ctrl(ff_start, '\u{000C}', ff_classes, acct, emit)?;
                Self::emit_ctrl(cr_start, '\r', cr_classes, acct, emit)?;
            }
        }

        if facts.classes.contains(Class::Control) && !matches!(scalar, '\t' | '\n') {
            if scalar == '\r' {
                self.state = SourceCtrlState::Cr {
                    start,
                    classes: facts.classes,
                };
            } else if scalar == '\u{000C}' && (ctx.prev.is_none() || ctx.prev == Some('\n')) {
                self.state = SourceCtrlState::FormFeed {
                    start,
                    classes: facts.classes,
                };
            } else {
                Self::emit_ctrl(start, scalar, facts.classes, acct, emit)?;
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let state = self.state;
        self.state = SourceCtrlState::Idle;
        match state {
            SourceCtrlState::Idle | SourceCtrlState::FormFeed { .. } => Ok(()),
            SourceCtrlState::Cr { start, classes } => {
                Self::emit_ctrl(start, '\r', classes, acct, emit)
            }
            SourceCtrlState::FormFeedCr {
                ff_start,
                ff_classes,
                cr_start,
                cr_classes,
            } => {
                Self::emit_ctrl(ff_start, '\u{000C}', ff_classes, acct, emit)?;
                Self::emit_ctrl(cr_start, '\r', cr_classes, acct, emit)
            }
        }
    }

    #[inline]
    fn is_idle(&self) -> bool {
        matches!(self.state, SourceCtrlState::Idle)
    }
}
