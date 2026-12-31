//! Matchers. Each finds every complete occurrence of one rule, or of the repertoire, in a
//! complete text and reports it as an [`Event`], in text order, to one sink. A matcher holds no
//! policy decision: admission refuses an occurrence, a repair replaces it and inspection counts
//! it, each from the same events.
//!
//! Each matcher's module defines what it matches and any exemption it names. The contextual
//! predicates that several matchers share are in [`context`].

use std::ops::Range;

use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind, Repertoire, RuleId};

mod apostrophes;
mod blanks;
#[cfg(all(test, feature = "edition-u18"))]
mod chunk_invariance;
pub(crate) mod context;
pub(crate) mod core;
mod debris;
pub(crate) mod dispatcher;
mod emoji;
mod invisibles;
mod marks;
mod non_nfc;
#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "ivd-data"
))]
mod ownership;
pub(crate) mod scalars;
mod separators;
mod tags;
mod whitespace;
pub(crate) mod words;

pub(crate) use apostrophes::{
    APOSTROPHE, apostrophe_variants_trigger, is_letter, opens_apostrophe,
};
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
pub(crate) use blanks::is_blank_rendering;
pub(crate) use context::{is_direction_mark as is_direction_mark_pub, is_regional_indicator};
pub(crate) use core::rule_bit;
pub(crate) use debris::{paste_debris_trigger, word_joiners_trigger};
pub(crate) use dispatcher::FusedDispatcher;
pub use invisibles::InvisibleExemption;
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
pub(crate) use marks::takes_marks;
pub(crate) use marks::{MAX_CONSECUTIVE_NFD_MARKS, is_ascii_keycap_base};
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
pub(crate) use non_nfc::non_nfc_trigger;
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
pub(crate) use scalars::is_compatibility_note;
pub(crate) use scalars::{
    direction_control_rule, is_hyphen_variant, is_latin_ligature, is_soft_hyphen,
};
pub(crate) use separators::space_variants_trigger;
pub(crate) use tags::tag_payload_ascii;
pub(crate) use whitespace::{
    cr_trigger, line_end_whitespace_trigger, outer_whitespace_trigger, repeated_spaces_trigger,
};
pub(crate) use words::{is_word_transparent, joins_word};

/// What a matcher reports.
pub(crate) enum Event {
    /// One complete occurrence. An occurrence of a repairable rule carries the text the rule
    /// replaces it with.
    Complete {
        span: Range<usize>,
        kind: MatchKind,
        #[allow(dead_code)]
        replacement: Option<&'static str>,
    },
    /// A scalar the matcher passes because of its context, and the exemption that passes it.
    Exempt {
        span: Range<usize>,
        exemption: InvisibleExemption,
    },
}

impl Event {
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
            replacement: Some(replacement),
        }
    }
}

/// Whether `scalar` alone is an emoji that `emoji` matches.
pub(crate) fn is_emoji(edition: Edition, scalar: char) -> bool {
    let mut buffer = [0; 4];
    let mut found = false;
    let mut acct = Accounting::new(None);
    let mut sink = |_: Event, _: &mut Accounting<'_>| {
        found = true;
        Ok(())
    };
    dispatcher::run_single_step3_rule(
        edition,
        scalar.encode_utf8(&mut buffer),
        Start::Input,
        RuleId::EMOJI,
        &mut acct,
        &mut sink,
    )
    .is_ok()
        && found
}

/// The matcher to run: one rule, or the repertoire.
#[derive(Clone, Copy)]
pub(crate) enum Matcher<'a> {
    Rule(RuleId),
    Repertoire(&'a Repertoire, crate::profile::repertoire::DelegatedClasses),
}

/// Where the text a matcher reads starts, which decides what a U+FEFF at its first byte is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Start {
    /// At the input's first scalar, with no encoding signature consumed before it: a U+FEFF
    /// there is the signature a paste brought along, which `paste-debris` deletes.
    Input,
    /// After a consumed encoding signature, or after a repair edited the input's start: a U+FEFF
    /// there is a second one, text that `invisibles` judges like any other.
    Later,
}

/// Run `matcher` over all of `text`, which starts at `start`, giving `sink` each event and the
/// account the matcher draws its scratch storage from.
pub(crate) fn run(
    edition: Edition,
    text: &str,
    start: Start,
    matcher: Matcher<'_>,
    acct: &mut Accounting<'_>,
    mut sink: impl FnMut(Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    match matcher {
        Matcher::Rule(rule) => {
            dispatcher::run_single_step3_rule(edition, text, start, rule, acct, &mut sink)
        }
        Matcher::Repertoire(repertoire, delegated) => crate::profile::repertoire::run_repertoire(
            edition, repertoire, delegated, text, acct, &mut sink,
        ),
    }
}
