//! Matchers. Each finds every complete occurrence of one rule, or of the repertoire, in a
//! complete text and reports it as an [`Event`], in text order, to one sink. A matcher holds no
//! policy decision: admission refuses an occurrence, a repair replaces it and inspection counts
//! it, each from the same events.
//!
//! Each matcher's module defines what it matches and any exemption it names. The contextual
//! predicates that several matchers share are in [`context`].

use std::ops::Range;

use crate::accounting::{Accounting, AccountingMatchMeter, MatchBreak, MatchControl};
use crate::{Edition, Exhaustion, FindingKind, PackSet, PolicyMatcher, RuleId};

pub(crate) mod context;
mod debris;
mod emoji;
mod invisibles;
mod marks;
mod scalars;
mod separators;
mod tags;
mod whitespace;
mod words;

pub use invisibles::InvisibleExemption;

/// What a matcher reports.
pub(crate) enum Event<'a> {
    /// One complete occurrence. An occurrence of a repairable rule carries the text the rule
    /// replaces it with.
    Complete {
        span: Range<usize>,
        kind: FindingKind,
        replacement: Option<Replacement<'a>>,
    },
    /// A scalar the matcher passes because of its context, and the exemption that passes it.
    Exempt {
        span: Range<usize>,
        exemption: InvisibleExemption,
    },
}

/// The text a repair writes in place of an occurrence.
pub(crate) enum Replacement<'a> {
    /// Text the rule defines.
    Text(&'static str),
    /// The occurrence in NFC: its scalars and their length in UTF-8 bytes.
    Normalized {
        scalars: &'a [char],
        utf8_len: usize,
    },
}

impl Event<'_> {
    pub(crate) const fn complete(span: Range<usize>, kind: FindingKind) -> Self {
        Self::Complete {
            span,
            kind,
            replacement: None,
        }
    }

    const fn repair(span: Range<usize>, kind: FindingKind, replacement: &'static str) -> Self {
        Self::Complete {
            span,
            kind,
            replacement: Some(Replacement::Text(replacement)),
        }
    }
}

/// The matcher to run: one rule, or the repertoire of these packs.
#[derive(Clone, Copy)]
pub(crate) enum Matcher<'a> {
    Rule(RuleId),
    Repertoire(&'a PackSet),
}

impl<'a> Matcher<'a> {
    /// The matcher a policy with these packs runs for `matcher`.
    pub(crate) fn of(
        matcher: PolicyMatcher,
        packs: Option<&'a PackSet>,
    ) -> Result<Self, Exhaustion> {
        Ok(match matcher {
            PolicyMatcher::Rule(rule) => Self::Rule(rule),
            PolicyMatcher::Repertoire => Self::Repertoire(packs.ok_or(Exhaustion::Internal)?),
        })
    }
}

/// Where a matcher sends its events. `MatchBreak::Decided` stops the matcher.
pub(crate) type Emit<'s> = dyn FnMut(Event<'_>) -> Result<(), MatchBreak> + 's;

/// Run `matcher` over `text`, giving `sink` each event and the account the matcher draws its
/// scratch storage from. The sink stops the matcher with `MatchControl::Decided`.
pub(crate) fn run(
    edition: Edition,
    text: &str,
    matcher: Matcher<'_>,
    acct: &mut Accounting<'_>,
    mut sink: impl FnMut(Event<'_>, &mut Accounting<'_>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let result = if matches!(matcher, Matcher::Rule(RuleId::NON_NFC_V1)) {
        non_nfc(edition, text, acct, &mut sink)
    } else {
        let mut emit = |event: Event<'_>| match sink(event, acct)? {
            MatchControl::Continue => Ok(()),
            MatchControl::Decided(()) => Err(MatchBreak::Decided),
        };
        match matcher {
            Matcher::Rule(rule) => rule_matches(edition, text, rule, &mut emit),
            Matcher::Repertoire(packs) => {
                crate::profile::repertoire::matches(edition, packs, text, &mut emit)
            }
        }
    };
    match result {
        Ok(()) => Ok(MatchControl::Continue),
        Err(MatchBreak::Decided) => Ok(MatchControl::Decided(())),
        Err(MatchBreak::Exhausted(ex)) => Err(ex),
    }
}

fn rule_matches(
    edition: Edition,
    text: &str,
    rule: RuleId,
    emit: &mut Emit<'_>,
) -> Result<(), MatchBreak> {
    match rule {
        RuleId::TAG_PAYLOADS_V1 => tags::tags(edition, text, emit),
        RuleId::EMOJI_V1 => emoji::emoji(edition, text, emit),
        RuleId::INVISIBLES_V1 => invisibles::invisibles(edition, text, emit),
        RuleId::BIDI_CONTROLS_V1
        | RuleId::CONTROLS_V1
        | RuleId::CONTROLS_EXCEPT_TAB_LF_V1
        | RuleId::CONTROLS_EXCEPT_LF_V1
        | RuleId::STYLED_ALPHANUMERICS_V1
        | RuleId::PRIVATE_USE_V1
        | RuleId::UNASSIGNED_V1
        | RuleId::SPACE_VARIANTS_V1
        | RuleId::HYPHEN_VARIANTS_V1 => scalars::scalar_rule(edition, text, rule, emit),
        RuleId::CR_V1 | RuleId::LINE_BREAKS_V1 => whitespace::line_breaks(text, rule, emit),
        RuleId::PASTE_DEBRIS_V1 => debris::paste_debris(edition, text, emit),
        RuleId::NONSTANDARD_SEPARATORS_V1 => {
            separators::nonstandard_separators(edition, text, emit)
        }
        RuleId::LINE_END_WHITESPACE_V1 => whitespace::line_end_whitespace(edition, text, emit),
        RuleId::OUTER_WHITESPACE_V1 => whitespace::outer_whitespace(edition, text, emit),
        RuleId::REPEATED_SPACES_V1 => whitespace::repeated_spaces(edition, text, emit),
        RuleId::DETACHED_MARKS_V1 => marks::detached_marks(edition, text, emit),
        RuleId::EXCESSIVE_MARKS_V1 => marks::excessive_marks(edition, text, emit),
        RuleId::BLANK_V1 => whitespace::blank(edition, text, emit),
        RuleId::MIXED_SCRIPT_WORDS_V1 => words::mixed_script_words(edition, text, emit),
        // non-nfc@1 needs the storage account; `run` calls it directly.
        _ => Err(Exhaustion::Internal.into()),
    }
}

/// `non-nfc@1`: each segment that NFC changes, replaced by its NFC. Normalization draws scratch
/// storage from `acct`, which the sink receives too.
fn non_nfc(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
    sink: &mut dyn FnMut(Event<'_>, &mut Accounting<'_>) -> Result<MatchControl, Exhaustion>,
) -> Result<(), MatchBreak> {
    let mut meter = AccountingMatchMeter(acct);
    edition.normalization_changes(text, true, &mut meter, |change, meter| {
        let event = Event::Complete {
            span: change.start()..change.start() + change.source().len(),
            kind: FindingKind::NonNfc,
            replacement: Some(Replacement::Normalized {
                scalars: change.normalized_scalars(),
                utf8_len: change.normalized_utf8_len(),
            }),
        };
        match sink(event, meter.0)? {
            MatchControl::Continue => Ok(()),
            MatchControl::Decided(()) => Err(MatchBreak::Decided),
        }
    })
}
