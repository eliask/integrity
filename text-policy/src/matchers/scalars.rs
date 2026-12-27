//! Rules that judge each scalar by itself (14 stateless rules) plus the 3 minimal-lookahead
//! stateful scalar machines (`controls-except-tab-lf@1` CR, `styled-alphanumerics@1` unit
//! exponents, and `source-controls@1`).

use std::ops::Range;

use bounded_unicode::MajorCategory;

use super::Event;
use super::context::is_direction_mark;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext, rule_bit};
use crate::accounting::Accounting;
use crate::editions::bmp_page_hit;
use crate::{Class, Classes, Edition, Exhaustion, MatchKind, RuleId, range_value};

/// Whether `scalar` is `U+00AD` SOFT HYPHEN (`soft-hyphens@1`).
#[inline]
pub(crate) const fn is_soft_hyphen(scalar: char) -> bool {
    scalar == '\u{00AD}'
}

/// Whether `scalar` is a hyphen variant repaired by `hyphen-variants@1`.
#[inline]
pub(crate) const fn is_hyphen_variant(scalar: char) -> bool {
    matches!(scalar, '\u{2010}' | '\u{2011}')
}

/// Whether `scalar` is `U+FFFC` OBJECT REPLACEMENT CHARACTER (`object-replacements@1`).
#[inline]
pub(crate) const fn is_object_replacement(scalar: char) -> bool {
    scalar == '\u{FFFC}'
}

/// Whether `scalar` is `U+FFFD` REPLACEMENT CHARACTER (`replacement-characters@1`).
#[inline]
pub(crate) const fn is_replacement_char(scalar: char) -> bool {
    scalar == '\u{FFFD}'
}

/// Whether `scalar` is a width form matched by `width-forms@1`.
#[inline]
pub(crate) fn is_width_form(edition: Edition, scalar: char) -> bool {
    scalar != '\u{3000}'
        && bmp_page_hit(&edition.tables().width_bmp_pages, scalar)
        && range_value(edition.tables().width_forms, scalar)
}

/// Whether `scalar` is a Latin ligature matched by `latin-ligatures@1`.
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

/// Whether `scalar` is a styled compatibility character matched statelessly by
/// `styled-alphanumerics@1` (excluding `U+00B2`/`U+00B3`, handled by [`StyledExponentMachine`]).
#[inline]
pub(crate) fn is_styled_compatibility_stateless(edition: Edition, scalar: char) -> bool {
    scalar >= '\u{00B2}'
        && !styled_exponent_trigger(scalar)
        && bmp_page_hit(&edition.tables().styled_bmp_pages, scalar)
        && range_value(edition.tables().styled_compatibility, scalar).is_some()
}

/// Whether `review@1` notes `scalar` as a compatibility character: a non-ASCII scalar in the
/// edition's compatibility notes table, or `U+00B2` / `U+00B3`.
#[inline]
pub(crate) fn is_compatibility_note(edition: Edition, scalar: char) -> bool {
    !scalar.is_ascii()
        && (range_value(edition.tables().compatibility_notes, scalar)
            || styled_exponent_trigger(scalar))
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
    const SPECIFIC: u64 = rule_bit(RuleId::DIRECTION_MARKS_V1)
        | rule_bit(RuleId::SOFT_HYPHENS_V1)
        | rule_bit(RuleId::HYPHEN_VARIANTS_V1)
        | rule_bit(RuleId::OBJECT_REPLACEMENTS_V1)
        | rule_bit(RuleId::REPLACEMENT_CHARACTERS_V1);
    let mut hits = 0u64;
    if (active_stateless & SPECIFIC) != 0 {
        if (active_stateless & rule_bit(RuleId::DIRECTION_MARKS_V1)) != 0
            && is_direction_mark(scalar)
        {
            hits |= rule_bit(RuleId::DIRECTION_MARKS_V1);
        } else if (active_stateless & rule_bit(RuleId::SOFT_HYPHENS_V1)) != 0
            && is_soft_hyphen(scalar)
        {
            hits |= rule_bit(RuleId::SOFT_HYPHENS_V1);
        } else if (active_stateless & rule_bit(RuleId::HYPHEN_VARIANTS_V1)) != 0
            && is_hyphen_variant(scalar)
        {
            hits |= rule_bit(RuleId::HYPHEN_VARIANTS_V1);
        } else if (active_stateless & rule_bit(RuleId::OBJECT_REPLACEMENTS_V1)) != 0
            && is_object_replacement(scalar)
        {
            hits |= rule_bit(RuleId::OBJECT_REPLACEMENTS_V1);
        } else if (active_stateless & rule_bit(RuleId::REPLACEMENT_CHARACTERS_V1)) != 0
            && is_replacement_char(scalar)
        {
            hits |= rule_bit(RuleId::REPLACEMENT_CHARACTERS_V1);
        }
    }
    if (active_stateless & rule_bit(RuleId::WIDTH_FORMS_V1)) != 0 && is_width_form(edition, scalar)
    {
        hits |= rule_bit(RuleId::WIDTH_FORMS_V1);
    }
    if (active_stateless & rule_bit(RuleId::LATIN_LIGATURES_V1)) != 0
        && is_latin_ligature(edition, scalar)
    {
        hits |= rule_bit(RuleId::LATIN_LIGATURES_V1);
    }
    hits & active_stateless
}

/// All 14 rules that have a stateless single-scalar component.
pub(crate) const STATELESS_RULES_MASK: u64 = rule_bit(RuleId::BIDI_CONTROLS_V1)
    | rule_bit(RuleId::DIRECTION_MARKS_V1)
    | rule_bit(RuleId::CONTROLS_V1)
    | rule_bit(RuleId::CONTROLS_EXCEPT_LF_V1)
    | rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF_V1)
    | rule_bit(RuleId::STYLED_ALPHANUMERICS_V1)
    | rule_bit(RuleId::WIDTH_FORMS_V1)
    | rule_bit(RuleId::PRIVATE_USE_V1)
    | rule_bit(RuleId::UNASSIGNED_V1)
    | rule_bit(RuleId::OBJECT_REPLACEMENTS_V1)
    | rule_bit(RuleId::REPLACEMENT_CHARACTERS_V1)
    | rule_bit(RuleId::SOFT_HYPHENS_V1)
    | rule_bit(RuleId::HYPHEN_VARIANTS_V1)
    | rule_bit(RuleId::LATIN_LIGATURES_V1);

/// Compute the bitmask of stateless rules in `active_stateless` that match `scalar`.
///
/// The hot path for ordinary scalars checks all 14 stateless rules with one bitmask test and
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
    const CTRL_MASK: u64 = rule_bit(RuleId::CONTROLS_V1)
        | rule_bit(RuleId::CONTROLS_EXCEPT_LF_V1)
        | rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF_V1);
    const CLASS_MASK: u64 = CTRL_MASK
        | rule_bit(RuleId::BIDI_CONTROLS_V1)
        | rule_bit(RuleId::PRIVATE_USE_V1)
        | rule_bit(RuleId::UNASSIGNED_V1);
    const SPECIFIC_CHAR_MASK: u64 = rule_bit(RuleId::DIRECTION_MARKS_V1)
        | rule_bit(RuleId::SOFT_HYPHENS_V1)
        | rule_bit(RuleId::HYPHEN_VARIANTS_V1)
        | rule_bit(RuleId::OBJECT_REPLACEMENTS_V1)
        | rule_bit(RuleId::REPLACEMENT_CHARACTERS_V1);

    let classes = facts.classes;
    let mut hits = 0u64;

    if (active_stateless & CLASS_MASK) != 0 && !classes.is_empty() {
        if (active_stateless & CTRL_MASK) != 0 && classes.contains(Class::Control) {
            if (active_stateless & rule_bit(RuleId::CONTROLS_V1)) != 0 {
                hits |= rule_bit(RuleId::CONTROLS_V1);
            }
            if scalar != '\n' {
                if (active_stateless & rule_bit(RuleId::CONTROLS_EXCEPT_LF_V1)) != 0 {
                    hits |= rule_bit(RuleId::CONTROLS_EXCEPT_LF_V1);
                }
                if (active_stateless & rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF_V1)) != 0
                    && scalar != '\t'
                    && scalar != '\r'
                {
                    hits |= rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF_V1);
                }
            }
        }
        if (active_stateless & rule_bit(RuleId::BIDI_CONTROLS_V1)) != 0
            && classes.contains(Class::BidiControl)
            && !is_direction_mark(scalar)
        {
            hits |= rule_bit(RuleId::BIDI_CONTROLS_V1);
        }
        if (active_stateless & rule_bit(RuleId::PRIVATE_USE_V1)) != 0
            && classes.contains(Class::PrivateUse)
        {
            hits |= rule_bit(RuleId::PRIVATE_USE_V1);
        }
        if (active_stateless & rule_bit(RuleId::UNASSIGNED_V1)) != 0
            && (classes.contains(Class::Unassigned) || classes.contains(Class::Noncharacter))
        {
            hits |= rule_bit(RuleId::UNASSIGNED_V1);
        }
    }
    if (active_stateless
        & (SPECIFIC_CHAR_MASK
            | rule_bit(RuleId::WIDTH_FORMS_V1)
            | rule_bit(RuleId::LATIN_LIGATURES_V1)))
        != 0
    {
        hits |= char_only_stateless_hits(edition, scalar, active_stateless);
    }
    if (active_stateless & rule_bit(RuleId::STYLED_ALPHANUMERICS_V1)) != 0
        && is_styled_compatibility_stateless(edition, scalar)
    {
        hits |= rule_bit(RuleId::STYLED_ALPHANUMERICS_V1);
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
        RuleId::DIRECTION_MARKS_V1 | RuleId::SOFT_HYPHENS_V1 => Event::repair(span, kind, ""),
        RuleId::HYPHEN_VARIANTS_V1 => Event::repair(span, kind, "-"),
        RuleId::STYLED_ALPHANUMERICS_V1 => {
            let Some(tag) = range_value(edition.tables().styled_compatibility, scalar) else {
                return Err(Exhaustion::Internal);
            };
            Event::complete(span, MatchKind::StyledCompatibility { scalar, tag })
        }
        RuleId::LATIN_LIGATURES_V1 => {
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

/// Trigger predicate for `controls-except-tab-lf@1`'s stateful CR lookahead.
#[inline]
pub(crate) const fn controls_except_tab_lf_cr_trigger(scalar: char) -> bool {
    scalar == '\r'
}

/// 1-scalar lookahead for `U+000D` under `controls-except-tab-lf@1`: suppresses a CR that starts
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

/// Trigger predicate for `styled-alphanumerics@1`'s unit-exponent lookahead.
#[inline]
pub(crate) const fn styled_exponent_trigger(scalar: char) -> bool {
    matches!(scalar, '\u{00B2}' | '\u{00B3}')
}

/// 1-scalar lookahead for `U+00B2` and `U+00B3` under `styled-alphanumerics@1`.
#[derive(Clone, Copy)]
pub(crate) struct StyledExponentMachine {
    edition: Edition,
    pending: Option<(usize, char, char)>,
}

impl StyledExponentMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            pending: None,
        }
    }

    #[inline]
    pub(crate) fn pending_start(&self) -> Option<usize> {
        self.pending.map(|(start, _, _)| start)
    }

    fn emit_exponent(
        &self,
        start: usize,
        scalar: char,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(tag) = range_value(self.edition.tables().styled_compatibility, scalar) else {
            return Ok(());
        };
        emit(
            Event::complete(
                start..start + scalar.len_utf8(),
                MatchKind::StyledCompatibility { scalar, tag },
            ),
            acct,
        )
    }
}

impl RuleMachine for StyledExponentMachine {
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
        let unicode = self.edition.unicode();
        if let Some((exp_start, exp_ch, unit)) = self.pending.take() {
            let next_cat = facts.major_category();
            let same_script = unicode
                .letter_scripts(unit)
                .zip(unicode.letter_scripts(scalar))
                .is_some_and(|(u, n)| u.intersects(n));
            let blocks = next_cat == MajorCategory::Number
                || facts.is_mark()
                || (next_cat == MajorCategory::Letter && same_script);
            if blocks {
                self.emit_exponent(exp_start, exp_ch, acct, emit)?;
            }
        }
        if matches!(scalar, '\u{00B2}' | '\u{00B3}') {
            let unit = match ctx.prev_non_mark {
                Some('.') => ctx.prev_before_non_mark,
                other => other,
            }
            .filter(|&c| unicode.major_category(c) == MajorCategory::Letter);
            if let Some(unit) = unit {
                self.pending = Some((start, scalar, unit));
            } else {
                self.emit_exponent(start, scalar, acct, emit)?;
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        _end: usize,
        _acct: &mut Accounting<'_>,
        _emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        // EOF passes a pending unit exponent.
        self.pending = None;
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.pending.is_none()
    }
}

/// Trigger predicate for `source-controls@1`.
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

/// Resumable state machine for `source-controls@1`: as `controls-except-tab-lf@1`, plus a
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
