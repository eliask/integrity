//! Experimental: one call that gives a form what it shows. [`check`] admits a value and gives
//! whether it was accepted, the accepted text, each finding of a refusal as a message (its words
//! for the person who typed it from [`Finding::describe`](crate::Finding::describe), the
//! catalogue's next step, the reason ID and where it is), the checks a refusal did not reach, and
//! what a pass changed, as [`clean`](crate::transform::clean) with an empty recipe and
//! [`cleaned_changes`](crate::changes::cleaned_changes) give it.
//!
//! It adds nothing to those calls: a check gives exactly what admitting, describing and cleaning
//! with an empty recipe give one at a time.

use std::fmt;
use std::ops::Range;

use crate::changes::{self, ChangesError, Precision};
use crate::describe::DescribeError;
use crate::transform::{self, Cleaned, Recipe, TransformError};
use crate::{
    Admission, Checks, IngressInfo, Input, Location, OperationError, Options, Policy, RuleId,
    catalogue,
};

/// What a check gives: the decision, the accepted text, the words for a refusal and the changes
/// of a pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked<'a> {
    messages: Vec<CheckMessage>,
    checks_not_run: Checks,
    changes: Vec<CheckChange>,
    cleaned: Option<Cleaned<'a>>,
    ingress: IngressInfo,
}

/// One finding of a refusal, for the person who typed the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckMessage {
    /// The finding in words, completing a sentence whose subject is the field
    /// ([`Finding::describe`](crate::Finding::describe)).
    pub text: String,
    /// The catalogue's next step for the primary reason: what the person can do.
    pub next_step: &'static str,
    /// The primary reason's catalogue ID, such as `invisibles@1` or `limit:min`: key
    /// translations by it.
    pub id: &'static str,
    /// Where the finding is, in the input's units, the covering range of a disjoint location;
    /// `None` for the whole field, as for a length limit.
    pub span: Option<Range<usize>>,
}

/// One change a pass made: a range of the decoded input replaced by a range of the accepted text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckChange {
    /// The replaced range: UTF-8 bytes of the decoded input, after any byte-order mark the policy
    /// strips.
    pub original: Range<usize>,
    /// Where the replacement is: UTF-8 bytes of the accepted text.
    pub output: Range<usize>,
    /// The text the change removed.
    pub removed: String,
    /// The text that replaces it; empty for a deletion.
    pub replacement: String,
    /// The rules whose repairs made it, in catalogue order.
    pub rules: Vec<RuleId>,
    pub precision: Precision,
    /// Whether the change removed controls inside a line that may have stood for a character
    /// ([`Change::may_stand_for_character`](crate::changes::Change::may_stand_for_character)).
    pub may_stand_for_character: bool,
}

impl<'a> Checked<'a> {
    /// Whether the policy accepted the value.
    pub const fn is_accepted(&self) -> bool {
        self.cleaned.is_some()
    }

    /// The accepted text, the only text to store; `None` for a refusal.
    pub fn text(&self) -> Option<&str> {
        self.cleaned
            .as_ref()
            .and_then(Cleaned::accepted)
            .map(crate::Accepted::as_str)
    }

    /// Each finding of a refusal, in the order of the findings; empty for a pass.
    pub fn messages(&self) -> &[CheckMessage] {
        &self.messages
    }

    /// The checks of the policy a refusal never reached, which say nothing about the value; empty
    /// for a pass.
    pub const fn checks_not_run(&self) -> Checks {
        self.checks_not_run
    }

    /// What a pass changed, in position order; empty for a refusal.
    pub fn changes(&self) -> &[CheckChange] {
        &self.changes
    }

    /// The cleaning of a pass that the changes come from, with its records.
    pub const fn cleaned(&self) -> Option<&Cleaned<'a>> {
        self.cleaned.as_ref()
    }

    /// The input's encoding, offset unit and any consumed byte-order mark, in whose units every
    /// message's span counts.
    pub const fn ingress(&self) -> &IngressInfo {
        &self.ingress
    }
}

/// Why a check gave no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CheckError {
    /// A cap or an allocation stopped admission, the cleaning or the change list.
    Operation(OperationError),
    /// A finding could not be put in words.
    Describe(DescribeError),
    /// The change list did not replay; an internal error.
    Changes(ChangesError),
    /// The cleaning stopped for another reason; an internal error.
    Transform(TransformError),
}

impl fmt::Display for CheckError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Operation(error) => write!(out, "{error}"),
            Self::Describe(error) => write!(out, "{error}"),
            Self::Changes(error) => write!(out, "{error}"),
            Self::Transform(error) => write!(out, "{error}"),
        }
    }
}

impl std::error::Error for CheckError {}

/// Experimental: admit `input` under `policy` and give what a form shows. See the module
/// documentation.
///
/// # Errors
///
/// [`CheckError::Operation`] when `input` is over the input cap of `options`, or a call needs
/// more output or storage than it allows; the other kinds are internal errors.
pub fn check<'a>(
    policy: &Policy,
    input: impl Into<Input<'a>>,
    options: &Options,
) -> Result<Checked<'a>, CheckError> {
    let input = input.into();
    let edition = policy.edition();
    let admitted = policy
        .admit(input, options)
        .map_err(CheckError::Operation)?;
    let ingress = match &admitted {
        Admission::Pass(accepted) => *accepted.ingress(),
        Admission::Refuse(refused) => *refused.ingress(),
    };
    if let Admission::Refuse(refused) = admitted {
        let messages = refused
            .findings(edition)
            .iter()
            .map(|finding| {
                let reason = finding.primary();
                let explanation = reason.map(catalogue::reason);
                Ok(CheckMessage {
                    text: finding.describe(edition, input)?,
                    next_step: explanation.map_or("", |e| e.next_step),
                    id: reason.map_or("", catalogue::reason_id),
                    span: match finding.location() {
                        Location::Exact(span) | Location::Covering(span) => Some(span),
                        Location::Disjoint(spans) => Some(spans.covering()),
                        Location::WholeField => None,
                    },
                })
            })
            .collect::<Result<_, _>>()
            .map_err(CheckError::Describe)?;
        return Ok(Checked {
            messages,
            checks_not_run: refused.checks_not_run(policy),
            changes: Vec::new(),
            cleaned: None,
            ingress,
        });
    }
    let empty = Recipe::new(edition, Vec::new())
        .map_err(|_| CheckError::Operation(OperationError::Internal))?;
    let cleaned =
        transform::clean(&empty, policy, input, options).map_err(|error| match error {
            TransformError::Operation(error) => CheckError::Operation(error),
            other => CheckError::Transform(other),
        })?;
    let changes = match changes::cleaned_changes(&cleaned, options) {
        Some(Ok(changes)) => changes
            .iter()
            .map(|change| CheckChange {
                original: change.original_range(),
                output: change.output_range(),
                removed: change.removed().to_owned(),
                replacement: change.replacement().to_owned(),
                rules: change.rules().collect(),
                precision: change.precision(),
                may_stand_for_character: change.may_stand_for_character(),
            })
            .collect(),
        Some(Err(ChangesError::Operation(error))) => return Err(CheckError::Operation(error)),
        Some(Err(error)) => return Err(CheckError::Changes(error)),
        // Admission passed this input, so the same admission in the cleaning passes it too.
        None => return Err(CheckError::Operation(OperationError::Internal)),
    };
    Ok(Checked {
        messages: Vec::new(),
        checks_not_run: Checks::default(),
        changes,
        cleaned: Some(cleaned),
        ingress,
    })
}

impl Policy {
    /// Experimental: [`check`] `input` under this policy.
    ///
    /// # Errors
    ///
    /// As [`check`].
    pub fn check<'a>(
        &self,
        input: impl Into<Input<'a>>,
        options: &Options,
    ) -> Result<Checked<'a>, CheckError> {
        check(self, input, options)
    }
}

#[cfg(all(test, feature = "edition-u18", feature = "emoji-data"))]
mod tests {
    #![allow(clippy::expect_used, clippy::indexing_slicing)]

    use super::*;
    use crate::{Action, Edition};

    /// Field-trial texts: names with hidden characters, direction marks and decomposed accents,
    /// lengths over and under the limit, and malformed input.
    const TEXTS: &[&str] = &[
        "Alice",
        "  Jo\u{200B}hn\u{00A0}Smith  ",
        "a\u{200F}b",
        "\u{200E}x",
        "Jose\u{0301}",
        "Ali\u{202E}ce",
        "e\u{200B}\u{0301}",
        "",
        "   ",
        "a\r\nb",
        "line\u{0003}feed",
        "\u{1F469}\u{200D}\u{1F52C} and \u{1F1EB}\u{1F1EE}",
        "p\u{0430}ypal",
        "x\u{E0041}\u{E0042}y",
        "a very long name that is over the limit of twenty graphemes",
    ];

    fn policies() -> Vec<Policy> {
        let edition = Edition::from_id("u18.0.0-e18.0-cldr49-r1").expect("installed");
        let mut policies: Vec<Policy> = [
            "label@1:any:graphemes=1..20",
            "prose@1:any",
            "label@1:latin-text@1",
        ]
        .iter()
        .map(|short| Policy::parse_or_expand(short, edition).expect("a short form"))
        .collect();
        let label = &policies[0];
        let mut builder = label.clone().into_builder();
        for (rule, action) in label.rules() {
            if action == Action::Repair {
                builder = builder.action(rule, Action::Reject);
            }
        }
        policies.push(builder.build().expect("rejecting every repair builds"));
        policies
    }

    /// A check gives what admitting, describing and an empty-recipe cleaning give one at a time.
    #[test]
    fn a_check_gives_what_the_three_steps_give() {
        let options = Options::for_max_input(4096);
        for policy in policies() {
            let edition = policy.edition();
            for text in TEXTS {
                let units: Vec<u16> = text.encode_utf16().collect();
                let inputs = [
                    Input::from(*text),
                    Input::utf8_bytes(text.as_bytes()),
                    Input::Utf16Units(&units),
                ];
                for input in inputs.into_iter().chain([Input::utf8_bytes(b"a\xFFb")]) {
                    let checked = check(&policy, input, &options).expect("a result");
                    match policy.admit(input, &options).expect("a decision") {
                        Admission::Pass(accepted) => {
                            assert!(
                                checked.is_accepted() && checked.messages().is_empty(),
                                "{text:?}"
                            );
                            assert_eq!(checked.text(), Some(accepted.as_str()), "{text:?}");
                            let recipe = Recipe::new(edition, Vec::new()).expect("empty");
                            let cleaned = transform::clean(&recipe, &policy, input, &options)
                                .expect("cleaned");
                            let expected = changes::cleaned_changes(&cleaned, &options)
                                .expect("a pass")
                                .expect("changes");
                            let found: Vec<_> = checked
                                .changes()
                                .iter()
                                .map(|c| {
                                    (
                                        c.original.clone(),
                                        c.output.clone(),
                                        c.removed.as_str(),
                                        c.replacement.as_str(),
                                    )
                                })
                                .collect();
                            let wanted: Vec<_> = expected
                                .iter()
                                .map(|c| {
                                    (
                                        c.original_range(),
                                        c.output_range(),
                                        c.removed(),
                                        c.replacement(),
                                    )
                                })
                                .collect();
                            assert_eq!(found, wanted, "{text:?}");
                            // For a str the decoded input is the str, so the admission ledger's
                            // own change view must agree too.
                            if let Input::Str(original) = input {
                                let ledger = changes::changes(original, &accepted, &options)
                                    .expect("changes");
                                assert_eq!(ledger.len(), checked.changes().len(), "{text:?}");
                            }
                        }
                        Admission::Refuse(refused) => {
                            assert!(
                                !checked.is_accepted() && checked.text().is_none(),
                                "{text:?}"
                            );
                            assert!(checked.changes().is_empty());
                            // The findings record's own fields, read one at a time.
                            let expected: Vec<_> = refused
                                .findings(edition)
                                .iter()
                                .map(|f| {
                                    let reason = f.primary().expect("a reason");
                                    let explained =
                                        catalogue::explain(catalogue::reason_id(reason))
                                            .expect("explained");
                                    let span = match f.location() {
                                        Location::WholeField => None,
                                        Location::Disjoint(spans) => Some(spans.covering()),
                                        Location::Exact(s) | Location::Covering(s) => Some(s),
                                    };
                                    (
                                        f.describe(edition, input).expect("words"),
                                        explained.next_step,
                                        explained.id,
                                        span,
                                    )
                                })
                                .collect();
                            let found: Vec<_> = checked
                                .messages()
                                .iter()
                                .map(|m| (m.text.clone(), m.next_step, m.id, m.span.clone()))
                                .collect();
                            assert!(!expected.is_empty(), "{text:?}");
                            assert_eq!(found, expected, "{text:?}");
                            assert_eq!(
                                checked.checks_not_run(),
                                refused.checks_not_run(&policy),
                                "{text:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_cap_stops_a_check_with_its_error() {
        let policy = &policies()[0];
        let error =
            check(policy, "too long", &Options::for_max_input(2)).expect_err("over the cap");
        assert!(matches!(
            error,
            CheckError::Operation(OperationError::InputTooLarge { .. })
        ));
    }
}
