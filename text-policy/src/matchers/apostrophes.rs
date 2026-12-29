//! `apostrophe-variants`: U+00B4 ACUTE ACCENT typed between two letters for an apostrophe, as
//! the acute dead key of Spanish, German and French keyboards makes easy ("don´t", "l´homme").
//! U+1FFD GREEK OXIA counts as U+00B4, its NFC. Anywhere else the accent stands for itself, as in
//! linguistics and keyboard documentation, and the rule does not match it.

use bounded_unicode::MajorCategory;

use super::Event;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind};

/// What `apostrophe-variants` writes in place of a match: U+2019 RIGHT SINGLE QUOTATION MARK.
pub(crate) const APOSTROPHE: &str = "\u{2019}";

/// Trigger predicate for `apostrophe-variants`: U+00B4 and U+1FFD, whose NFC is U+00B4, so that
/// NFC can never bring a match into the output after the rule's pass.
#[inline]
pub(crate) const fn apostrophe_variants_trigger(scalar: char) -> bool {
    matches!(scalar, '\u{00B4}' | '\u{1FFD}')
}

/// Whether `scalar` is a letter (`General_Category` `L*`).
#[inline]
pub(crate) fn is_letter(edition: Edition, scalar: char) -> bool {
    edition.unicode().major_category(scalar) == MajorCategory::Letter
}

/// Whether an accent with `before`, the nearest scalar before it that is not a combining mark,
/// can start a match: that scalar is a letter, so the marks attached to the first letter count as
/// part of it.
#[inline]
pub(crate) fn opens_apostrophe(edition: Edition, before: Option<char>) -> bool {
    before.is_some_and(|prev| is_letter(edition, prev))
}

/// Resumable `RuleMachine` for `apostrophe-variants`: an accent whose nearest non-mark scalar
/// before it is a letter waits for the next scalar, and matches when that scalar is a letter.
pub(crate) struct ApostropheVariantsMachine {
    edition: Edition,
    pending: Option<(usize, usize, char)>,
}

impl ApostropheVariantsMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            pending: None,
        }
    }
}

impl RuleMachine for ApostropheVariantsMachine {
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
        if let Some((at, until, accent)) = self.pending.take()
            && facts.major_category() == MajorCategory::Letter
        {
            let kind = MatchKind::Scalar {
                scalar: accent,
                classes: self.edition.classes(accent),
            };
            emit(Event::repair(at..until, kind, APOSTROPHE), acct)?;
        }
        if apostrophe_variants_trigger(scalar) && opens_apostrophe(self.edition, ctx.prev_non_mark)
        {
            self.pending = Some((start, end, scalar));
        }
        Ok(())
    }

    fn finish(
        &mut self,
        _end: usize,
        _acct: &mut Accounting<'_>,
        _emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.pending = None;
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.pending.is_none()
    }
}
