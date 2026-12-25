//! Matchers. Each finds every complete occurrence of one rule, or of the repertoire, in a
//! complete text and reports it as an [`Event`], in text order, to one sink. A matcher holds no
//! policy decision: admission refuses an occurrence, a repair replaces it and inspection counts
//! it, each from the same events.
//!
//! Each matcher's module defines what it matches and any exemption it names. The contextual
//! predicates that several matchers share are in [`context`].

use std::ops::Range;

use crate::accounting::{Accounting, AccountingMatchMeter};
use crate::{Edition, Exhaustion, MatchKind, PolicyMatcher, Repertoire, RuleId};

mod blanks;
pub(crate) mod context;
mod debris;
mod direction;
mod emoji;
mod invisibles;
mod marks;
mod scalars;
mod separators;
mod tags;
mod whitespace;
mod words;

pub use invisibles::InvisibleExemption;
pub(crate) use words::{is_word_transparent, joins_word};

/// What a matcher reports.
pub(crate) enum Event<'a> {
    /// One complete occurrence. An occurrence of a repairable rule carries the text the rule
    /// replaces it with.
    Complete {
        span: Range<usize>,
        kind: MatchKind,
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
    pub(crate) const fn complete(span: Range<usize>, kind: MatchKind) -> Self {
        Self::Complete {
            span,
            kind,
            replacement: None,
        }
    }

    const fn repair(span: Range<usize>, kind: MatchKind, replacement: &'static str) -> Self {
        Self::Complete {
            span,
            kind,
            replacement: Some(Replacement::Text(replacement)),
        }
    }
}

/// Whether `scalar` alone is an emoji that `emoji@1` matches.
pub(crate) fn is_emoji(edition: Edition, scalar: char) -> bool {
    let mut buffer = [0; 4];
    let mut found = false;
    emoji::emoji(edition, scalar.encode_utf8(&mut buffer), &mut |_| {
        found = true;
        Ok(())
    })
    .is_ok()
        && found
}

/// The matcher to run: one rule, or the repertoire.
#[derive(Clone, Copy)]
pub(crate) enum Matcher<'a> {
    Rule(RuleId),
    Repertoire(&'a Repertoire, crate::profile::repertoire::DelegatedClasses),
}

impl<'a> Matcher<'a> {
    /// The matcher a policy with this repertoire runs for `matcher`.
    pub(crate) fn of(
        matcher: PolicyMatcher,
        repertoire: &'a Repertoire,
        delegated: crate::profile::repertoire::DelegatedClasses,
    ) -> Result<Self, Exhaustion> {
        Ok(match matcher {
            PolicyMatcher::Rule(rule) => Self::Rule(rule),
            PolicyMatcher::Repertoire => {
                if repertoire.is_unrestricted() {
                    return Err(Exhaustion::Internal);
                }
                Self::Repertoire(repertoire, delegated)
            }
        })
    }
}

/// Where the text a matcher reads starts, which decides what a U+FEFF at its first byte is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Start {
    /// At the input's first scalar, with no encoding signature consumed before it: a U+FEFF
    /// there is the signature a paste brought along, which `paste-debris@1` deletes.
    Input,
    /// After a consumed encoding signature, or after a repair edited the input's start: a U+FEFF
    /// there is a second one, text that `invisibles@1` judges like any other.
    Later,
}

/// Where a matcher sends its events.
pub(crate) type Emit<'s> = dyn FnMut(Event<'_>) -> Result<(), Exhaustion> + 's;

/// Run `matcher` over all of `text`, which starts at `start`, giving `sink` each event and the
/// account the matcher draws its scratch storage from.
pub(crate) fn run(
    edition: Edition,
    text: &str,
    start: Start,
    matcher: Matcher<'_>,
    acct: &mut Accounting<'_>,
    mut sink: impl FnMut(Event<'_>, &mut Accounting<'_>) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    if matches!(matcher, Matcher::Rule(RuleId::NON_NFC_V1)) {
        return non_nfc(edition, text, acct, &mut sink);
    }
    let mut emit = |event: Event<'_>| sink(event, acct);
    match matcher {
        Matcher::Rule(rule) => rule_matches(edition, text, start, rule, &mut emit),
        Matcher::Repertoire(repertoire, delegated) => {
            crate::profile::repertoire::matches(edition, repertoire, delegated, text, &mut emit)
        }
    }
}

fn rule_matches(
    edition: Edition,
    text: &str,
    start: Start,
    rule: RuleId,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    match rule {
        RuleId::TAG_PAYLOADS_V1 => tags::tags(edition, text, emit),
        RuleId::EMOJI_V1 => emoji::emoji(edition, text, emit),
        RuleId::INVISIBLES_V1 => invisibles::invisibles(edition, text, start, emit),
        RuleId::DIRECTION_MARKS_V1 => direction::direction_marks(edition, text, emit),
        RuleId::BLANK_SUBSTITUTES_V1 => blanks::blank_substitutes(edition, text, emit),
        RuleId::BIDI_CONTROLS_V1
        | RuleId::CONTROLS_V1
        | RuleId::CONTROLS_EXCEPT_TAB_LF_V1
        | RuleId::SOURCE_CONTROLS_V1
        | RuleId::CONTROLS_EXCEPT_LF_V1
        | RuleId::STYLED_ALPHANUMERICS_V1
        | RuleId::WIDTH_FORMS_V1
        | RuleId::PRIVATE_USE_V1
        | RuleId::UNASSIGNED_V1
        | RuleId::OBJECT_REPLACEMENTS_V1
        | RuleId::REPLACEMENT_CHARACTERS_V1
        | RuleId::HYPHEN_VARIANTS_V1
        | RuleId::SOFT_HYPHENS_V1
        | RuleId::LATIN_LIGATURES_V1 => scalars::scalar_rule(edition, text, rule, emit),
        RuleId::CR_V1 | RuleId::LINE_BREAKS_V1 => whitespace::line_breaks(text, rule, emit),
        RuleId::PASTE_DEBRIS_V1 => debris::paste_debris(edition, text, start, emit),
        RuleId::WORD_JOINERS_V1 => debris::word_joiners(edition, text, emit),
        RuleId::NONSTANDARD_SEPARATORS_V1 => {
            separators::nonstandard_separators(edition, text, emit)
        }
        RuleId::SPACE_VARIANTS_V1 => separators::space_variants(edition, text, emit),
        RuleId::LINE_END_WHITESPACE_V1 => whitespace::line_end_whitespace(edition, text, emit),
        RuleId::OUTER_WHITESPACE_V1 => whitespace::outer_whitespace(edition, text, emit),
        RuleId::REPEATED_SPACES_V1 => whitespace::repeated_spaces(edition, text, emit),
        RuleId::DETACHED_MARKS_V1 => marks::detached_marks(edition, text, emit),
        RuleId::EXCESSIVE_MARKS_V1 => marks::excessive_marks(edition, text, emit),
        RuleId::BLANK_V1 => whitespace::blank(edition, text, emit),
        RuleId::MIXED_SCRIPT_WORDS_V1 => words::mixed_script_words(edition, text, emit),
        // non-nfc@1 needs the storage account; `run` calls it directly.
        _ => Err(Exhaustion::Internal),
    }
}

/// `non-nfc@1`: each segment that NFC changes, replaced by its NFC. Normalization draws scratch
/// storage from `acct`, which the sink receives too.
fn non_nfc(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
    sink: &mut dyn FnMut(Event<'_>, &mut Accounting<'_>) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    let mut meter = AccountingMatchMeter(acct);
    edition
        .unicode()
        .normalization_changes(text, true, &mut meter, |change, meter| {
            let event = Event::Complete {
                span: change.start()..change.start() + change.source().len(),
                kind: MatchKind::NonNfc,
                replacement: Some(Replacement::Normalized {
                    scalars: change.normalized_scalars(),
                    utf8_len: change.normalized_utf8_len(),
                }),
            };
            sink(event, meter.0)
        })
}
