//! `detached-marks` and `excessive-marks`: combining marks without a base, and long runs of
//! them.

use bounded_unicode::MajorCategory;

use super::Event;
use super::context::is_registered_variation;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Class, Edition, Exhaustion, MatchKind, range_value};

pub(crate) const MAX_CONSECUTIVE_NFD_MARKS: usize = 6;

pub(super) fn visit_nfd_leaves(
    edition: Edition,
    scalar: char,
    depth: u8,
    visit: &mut impl FnMut(char) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    if depth > 32 {
        return Err(Exhaustion::Internal);
    }
    let values = edition
        .unicode()
        .decomposition_values(scalar)
        .map_err(|_| Exhaustion::Internal)?;
    if let Some(values) = values {
        for &value in values {
            let sub = char::from_u32(value).ok_or(Exhaustion::Internal)?;
            visit_nfd_leaves(edition, sub, depth + 1, visit)?;
        }
        Ok(())
    } else {
        visit(scalar)
    }
}

/// Trigger predicate for `excessive-marks`.
#[inline]
pub(crate) fn excessive_marks_trigger(
    _edition: Edition,
    _scalar: char,
    facts: ScalarFacts,
) -> bool {
    facts.props.nfd_mark_count() != 0
}

/// Seven or more consecutive combining marks after canonical decomposition, spanning the scalars
/// that hold them.
#[derive(Clone, Copy)]
pub(crate) struct ExcessiveMarksMachine {
    edition: Edition,
    mark_count: usize,
    run_start: Option<usize>,
}

impl ExcessiveMarksMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            mark_count: 0,
            run_start: None,
        }
    }

    #[inline]
    pub(crate) const fn run_state(&self) -> Option<(usize, bool)> {
        match self.run_start {
            Some(start) => Some((start, self.mark_count > MAX_CONSECUTIVE_NFD_MARKS)),
            None => None,
        }
    }
}

impl RuleMachine for ExcessiveMarksMachine {
    fn push_scalar(
        &mut self,
        _scalar: char,
        facts: ScalarFacts,
        _ctx: &SharedContext,
        start: usize,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let _ = self.edition;
        let resets = facts.props.nfd_resets_mark_run();
        let marks = usize::from(facts.props.nfd_mark_count());
        if resets {
            if self.mark_count > MAX_CONSECUTIVE_NFD_MARKS {
                let run_start = self.run_start.ok_or(Exhaustion::Internal)?;
                emit(
                    Event::complete(run_start..start, MatchKind::ExcessiveMarks),
                    acct,
                )?;
            }
            if marks > 0 {
                self.run_start = Some(start);
                self.mark_count = marks;
            } else {
                self.mark_count = 0;
                self.run_start = None;
            }
        } else if marks > 0 {
            self.run_start.get_or_insert(start);
            self.mark_count += marks;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.mark_count > MAX_CONSECUTIVE_NFD_MARKS
            && let Some(run_start) = self.run_start.take()
        {
            emit(
                Event::complete(run_start..end, MatchKind::ExcessiveMarks),
                acct,
            )?;
        }
        self.mark_count = 0;
        self.run_start = None;
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.run_start.is_none()
    }
}

#[derive(Clone, Copy)]
enum MarkAttachState {
    Detached,
    Attached,
    /// Directly after U+00A0 NO-BREAK SPACE, on which The Unicode Standard shows a combining mark
    /// alone (section 2.11.4): its combining marks attach, any other extender does not.
    MarksOnly,
    KeycapBase {
        is_digit: bool,
    },
    KeycapAfterVs {
        allow_enclosing: bool,
    },
    EmojiVariationBase,
}

/// Whether `scalar` is transparent to `detached-marks` (`U+200D` or a format grapheme extender).
#[inline]
pub(crate) const fn is_detached_marks_ignored(scalar: char, facts: ScalarFacts) -> bool {
    scalar == '\u{200D}' || (facts.is_grapheme_extender() && facts.classes.contains(Class::Format))
}

/// Whether `scalar` is an ASCII keycap base (`0..=9`, `#`, or `*`).
#[inline]
pub(crate) const fn is_ascii_keycap_base(scalar: char) -> bool {
    matches!(scalar, '0'..='9' | '#' | '*')
}

/// Trigger predicate for `detached-marks`.
#[inline]
pub(crate) const fn detached_marks_trigger(scalar: char, facts: ScalarFacts) -> bool {
    (facts.is_grapheme_extender() || facts.is_mark()) && !is_detached_marks_ignored(scalar, facts)
}

/// Whether `scalar` is a variation selector registered for `prev_scalar` as a base that is not
/// itself a mark or a grapheme extender.
fn is_non_mark_variation_pair(edition: Edition, prev_scalar: Option<char>, scalar: char) -> bool {
    prev_scalar.is_some_and(|base| {
        !edition.unicode().is_mark(base)
            && !edition.unicode().is_grapheme_extender(base)
            && is_registered_variation(edition, base, scalar)
    })
}

/// Whether a combining mark right after `scalar` attaches to it as to a plain base, with no
/// keycap or emoji variation sequence to finish.
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
pub(crate) fn takes_marks(edition: Edition, scalar: char) -> bool {
    matches!(
        attach_state_after_base(edition, scalar),
        MarkAttachState::Attached
    )
}

fn attach_state_after_base(edition: Edition, scalar: char) -> MarkAttachState {
    match scalar {
        '\u{00A0}' => MarkAttachState::MarksOnly,
        '0'..='9' => MarkAttachState::KeycapBase { is_digit: true },
        '#' | '*' => MarkAttachState::KeycapBase { is_digit: false },
        '\u{203C}' | '\u{2049}' | '\u{3030}' | '\u{303D}' => MarkAttachState::EmojiVariationBase,
        _ => {
            let classes = edition.classes(scalar);
            let cat = edition.unicode().major_category(scalar);
            if cat == MajorCategory::Punctuation
                && edition.unicode().has_emoji_data()
                && edition.unicode().text_presentation_base(scalar)
            {
                MarkAttachState::EmojiVariationBase
            } else if !classes.contains(Class::WhiteSpace)
                && !classes.contains(Class::DefaultIgnorable)
                && matches!(
                    cat,
                    MajorCategory::Letter | MajorCategory::Number | MajorCategory::Symbol
                )
            {
                MarkAttachState::Attached
            } else {
                MarkAttachState::Detached
            }
        }
    }
}

/// Resumable state machine for `detached-marks`: each run of combining marks and grapheme
/// extenders from the first one with no base to attach to, up to the next scalar that is neither.
#[derive(Clone, Copy)]
pub(crate) struct DetachedMarksMachine {
    edition: Edition,
    awake: bool,
    state: MarkAttachState,
    prev_scalar: Option<char>,
    bad_start: Option<usize>,
}

impl DetachedMarksMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            awake: false,
            state: MarkAttachState::Detached,
            prev_scalar: None,
            bad_start: None,
        }
    }

    #[inline]
    pub(crate) const fn bad_start(&self) -> Option<usize> {
        self.bad_start
    }
}

impl RuleMachine for DetachedMarksMachine {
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
        let edition = self.edition;
        let extender = facts.is_grapheme_extender();
        if is_detached_marks_ignored(scalar, facts) {
            return Ok(());
        }

        if !self.awake {
            self.prev_scalar = ctx.prev_non_format_extender;
            self.state = match self.prev_scalar {
                // A mark takes U+00A0 as its base only directly after it, as `space-variants`,
                // `outer-whitespace` and `repeated-spaces` keep U+00A0 only there.
                Some('\u{00A0}') if ctx.prev != Some('\u{00A0}') => MarkAttachState::Detached,
                Some(prev) => attach_state_after_base(edition, prev),
                None => MarkAttachState::Detached,
            };
            self.awake = true;
        }

        // A modifier after a base it can attach to is part of that base's cluster; alone it is
        // a symbol, which marks can follow as they follow an emoji.
        let swatch = range_value(edition.tables().emoji_modifiers, scalar)
            && matches!(self.state, MarkAttachState::Detached)
            && !self
                .prev_scalar
                .is_some_and(|c| edition.classes(c).contains(Class::WhiteSpace));
        if (extender || facts.is_mark()) && !swatch {
            let mut is_detached = false;
            match self.state {
                MarkAttachState::Attached => {}
                MarkAttachState::MarksOnly => {
                    if !facts.is_mark() {
                        is_detached = true;
                        self.state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::KeycapBase { is_digit } => match scalar {
                    '\u{20E3}' => {
                        self.state = MarkAttachState::Detached;
                    }
                    '\u{FE0F}' => {
                        self.state = MarkAttachState::KeycapAfterVs {
                            allow_enclosing: true,
                        };
                    }
                    '\u{FE0E}' => {
                        self.state = MarkAttachState::KeycapAfterVs {
                            allow_enclosing: false,
                        };
                    }
                    _ if is_digit => {
                        self.state = MarkAttachState::Attached;
                    }
                    _ if self.bad_start.is_none()
                        && is_non_mark_variation_pair(edition, self.prev_scalar, scalar) =>
                    {
                        self.state = MarkAttachState::Detached;
                    }
                    _ => {
                        is_detached = true;
                        self.state = MarkAttachState::Detached;
                    }
                },
                MarkAttachState::KeycapAfterVs { allow_enclosing } => {
                    if allow_enclosing && scalar == '\u{20E3}' {
                        self.state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                        self.state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::EmojiVariationBase => {
                    if matches!(scalar, '\u{FE0E}' | '\u{FE0F}')
                        || (self.bad_start.is_none()
                            && is_non_mark_variation_pair(edition, self.prev_scalar, scalar))
                    {
                        self.state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                        self.state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::Detached => {
                    if self.bad_start.is_none()
                        && is_non_mark_variation_pair(edition, self.prev_scalar, scalar)
                    {
                        self.state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                    }
                }
            }
            if is_detached {
                self.bad_start.get_or_insert(start);
            }
            self.prev_scalar = Some(scalar);
            return Ok(());
        }

        if let Some(bad_start) = self.bad_start.take() {
            emit(
                Event::complete(bad_start..start, MatchKind::InvalidMarkSequence),
                acct,
            )?;
        }
        self.awake = false;
        self.state = MarkAttachState::Detached;
        self.prev_scalar = None;
        Ok(())
    }

    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(bad_start) = self.bad_start.take() {
            emit(
                Event::complete(bad_start..end, MatchKind::InvalidMarkSequence),
                acct,
            )?;
        }
        self.awake = false;
        self.state = MarkAttachState::Detached;
        self.prev_scalar = None;
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        !self.awake
    }
}
