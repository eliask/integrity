//! Experimental: one field's check for a validation library, such as a serde deserializer or a
//! form handler. [`Field::admit`] gives the accepted text, repairs applied, or a [`FieldError`]
//! listing each finding with its words, its catalogue ID, its line and column and its byte range,
//! in the form every binding's adapter writes them, so a Rust, Python and JavaScript service
//! report a refusal in the same words.
//!
//! A pass costs one admission. Only a refusal runs [`Policy::check`] for the words, so a form
//! that accepts most values pays for the words only when it shows them.

use std::fmt;
use std::ops::Range;

use crate::check::CheckError;
use crate::{Admission, OperationError, Options, Policy, PolicyStringError};

/// A field's pinned policy and the caps sized for its longest input.
#[derive(Clone, Debug)]
pub struct Field {
    policy: Policy,
    options: Options,
}

/// Why a field refused a value: each finding, in the order of the refusal's findings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldError {
    violations: Vec<FieldViolation>,
}

/// One finding of a refusal, for the person who typed the value and for logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldViolation {
    /// The catalogue ID of the primary reason, such as `direction-overrides` or `limit:max`; key
    /// translations by it. `input-too-large` for a value over the input cap, which was not read,
    /// and `no-decision` when a cap or an allocation stopped the check.
    pub id: String,
    /// The finding's words, completing a sentence whose subject is the field.
    pub message: String,
    /// What the person can do, from the catalogue; empty for the two adapter IDs.
    pub next_step: String,
    /// The line, counted from 1 (a line feed ends a line), and the column, counted in Unicode
    /// scalars from 1, where the finding starts; `None` for the whole field, as for a length
    /// limit.
    pub position: Option<(usize, usize)>,
    /// The finding's range in UTF-8 bytes of the value; `None` for the whole field.
    pub bytes: Option<Range<usize>>,
}

impl Field {
    /// Read the field's pinned `tp1:` string and size its caps for values of at most
    /// `max_input_bytes` UTF-8 bytes. A short form is refused: expand it once, when the field is
    /// configured, and store the pinned string it gives.
    ///
    /// # Errors
    ///
    /// The [`PolicyStringError`] of [`Policy::parse`].
    pub fn new(pinned: &str, max_input_bytes: u64) -> Result<Self, PolicyStringError> {
        let policy = Policy::parse(pinned)?;
        let options = policy.options_for_input(max_input_bytes);
        Ok(Self { policy, options })
    }

    /// The field's policy.
    pub const fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Admit `value`: the accepted text, the only text to store, or why it was refused.
    ///
    /// # Errors
    ///
    /// A [`FieldError`] with every finding of a refusal; for a value over the input cap, one
    /// `input-too-large` violation, and when a cap or an allocation stopped the check, one
    /// `no-decision` violation, since the value was not accepted.
    pub fn admit(&self, value: &str) -> Result<String, FieldError> {
        match self.policy.admit(value, &self.options) {
            Ok(Admission::Pass(accepted)) => Ok(accepted.as_str().to_owned()),
            Ok(Admission::Refuse(_)) => Err(self.refusal(value)),
            Err(error) => Err(FieldError::stopped(&error)),
        }
    }

    fn refusal(&self, value: &str) -> FieldError {
        let checked = match self.policy.check(value, &self.options) {
            Ok(checked) => checked,
            Err(CheckError::Operation(error)) => return FieldError::stopped(&error),
            Err(error) => return FieldError::no_decision(&error),
        };
        let violations = checked
            .messages()
            .iter()
            .map(|message| FieldViolation {
                id: message.id.to_owned(),
                message: message.text.clone(),
                next_step: message.next_step.to_owned(),
                position: message
                    .span
                    .as_ref()
                    .map(|span| position(value, span.start)),
                bytes: message.span.clone(),
            })
            .collect();
        FieldError { violations }
    }
}

/// The line and the column, both from 1, of byte `offset` of `value`.
fn position(value: &str, offset: usize) -> (usize, usize) {
    let before = value.get(..offset).unwrap_or(value);
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = before.bytes().filter(|&byte| byte == b'\n').count() + 1;
    let column = before
        .get(line_start..)
        .map_or(0, |text| text.chars().count())
        + 1;
    (line, column)
}

impl FieldError {
    fn stopped(error: &OperationError) -> Self {
        match *error {
            OperationError::InputTooLarge { limit, .. } => Self::adapter(
                "input-too-large",
                format!("is too long to check (more than {limit} bytes)"),
            ),
            _ => Self::no_decision(error),
        }
    }

    fn no_decision(error: &dyn fmt::Display) -> Self {
        Self::adapter("no-decision", format!("could not be checked ({error})"))
    }

    fn adapter(id: &str, message: String) -> Self {
        Self {
            violations: vec![FieldViolation {
                id: id.to_owned(),
                message,
                next_step: String::new(),
                position: None,
                bytes: None,
            }],
        }
    }

    /// Each finding, in the order of the refusal's findings; never empty.
    pub fn violations(&self) -> &[FieldViolation] {
        &self.violations
    }
}

/// `LINE:COLUMN (bytes START-END): MESSAGE [ID]`, or `MESSAGE [ID]` for the whole field: the
/// form every binding's adapter writes.
impl fmt::Display for FieldViolation {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let (Some((line, column)), Some(bytes)) = (self.position, &self.bytes) {
            write!(
                out,
                "{line}:{column} (bytes {}-{}): ",
                bytes.start, bytes.end
            )?;
        }
        write!(out, "{} [{}]", self.message, self.id)
    }
}

/// The violations, one per line: a violation's words never hold a line break, so a program that
/// gets only this text, such as a serde error's, can split it into violations again.
impl fmt::Display for FieldError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, violation) in self.violations.iter().enumerate() {
            if index > 0 {
                out.write_str("\n")?;
            }
            write!(out, "{violation}")?;
        }
        Ok(())
    }
}

impl std::error::Error for FieldError {}

/// The shared field table every adapter runs: each policy field's cases, with the accepted text
/// of a pass and each violation's ID, place and byte range of a refusal.
#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "scalar-names",
    feature = "emoji-data",
    feature = "pack-latin-text"
))]
mod tests {
    #![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

    use super::*;
    use crate::json::{JcsValue, ParseLimits};

    const FIELDS: &str = include_str!("../../examples/integrations/fields/fields.json");
    const CASES: &str = include_str!("../../examples/integrations/fields/cases.json");

    fn parse(json: &str) -> JcsValue {
        JcsValue::parse_with_limits(
            json.as_bytes(),
            ParseLimits::new(1 << 20, 16, 1 << 16, 1 << 16),
        )
        .expect("the field table is JSON")
    }

    fn text(value: &JcsValue) -> String {
        match value {
            JcsValue::String(text) => text.clone(),
            JcsValue::Object(spec) => {
                let unit = spec
                    .get("repeat")
                    .and_then(JcsValue::as_str)
                    .expect("repeat");
                let times = spec.get("times").and_then(JcsValue::as_u64).expect("times");
                unit.repeat(usize::try_from(times).expect("times fits"))
            }
            other => panic!("not a text input: {other:?}"),
        }
    }

    /// `ID LINE:COLUMN START-END`, or `ID` for the whole field, as the table writes them.
    fn summary(violation: &FieldViolation) -> String {
        match (violation.position, &violation.bytes) {
            (Some((line, column)), Some(bytes)) => {
                format!(
                    "{} {line}:{column} {}-{}",
                    violation.id, bytes.start, bytes.end
                )
            }
            _ => violation.id.clone(),
        }
    }

    #[test]
    fn every_policy_field_of_the_shared_table_gives_the_expected_outcome() {
        let fields = parse(FIELDS);
        let mut checked = 0;
        for field in fields
            .as_object()
            .expect("object")
            .get("fields")
            .and_then(JcsValue::as_array)
            .expect("fields")
        {
            let field = field.as_object().expect("field");
            let Some(pinned) = field.get("pinned").and_then(JcsValue::as_str) else {
                continue; // checked by the application's grammar, not by a policy
            };
            let name = field.get("name").and_then(JcsValue::as_str).expect("name");
            let max_input = field
                .get("max_input")
                .and_then(JcsValue::as_u64)
                .expect("max_input");
            // The table's caps count code points: four UTF-8 bytes at most each.
            let adapter = Field::new(pinned, 4 * max_input).expect("pinned policy");
            for case in parse(CASES).as_array().expect("cases") {
                let case = case.as_object().expect("case");
                if case.get("field").and_then(JcsValue::as_str) != Some(name) {
                    continue;
                }
                let label = case
                    .get("case")
                    .and_then(JcsValue::as_str)
                    .expect("case name");
                let input = text(case.get("input").expect("input"));
                let outcome = adapter.admit(&input);
                match case.get("outcome").and_then(JcsValue::as_str) {
                    Some("pass") => {
                        let expected = case.get("text").and_then(JcsValue::as_str).expect("text");
                        assert_eq!(outcome.as_deref(), Ok(expected), "{name}/{label}");
                        if name == "password" {
                            assert_eq!(
                                expected, input,
                                "{name}/{label}: a password is never changed"
                            );
                        }
                    }
                    Some("refuse") => {
                        let error = outcome.expect_err(label);
                        let got: Vec<String> = error.violations().iter().map(summary).collect();
                        let expected: Vec<&str> = case
                            .get("violations")
                            .and_then(JcsValue::as_array)
                            .expect("violations")
                            .iter()
                            .map(|v| v.as_str().expect("violation"))
                            .collect();
                        assert_eq!(got, expected, "{name}/{label}");
                    }
                    other => panic!("{name}/{label}: outcome {other:?}"),
                }
                checked += 1;
            }
        }
        assert!(checked > 300, "only {checked} cases ran");
    }

    #[test]
    fn a_refusal_reads_as_every_adapter_writes_it() {
        let fields = parse(FIELDS);
        let pinned = fields
            .as_object()
            .expect("object")
            .get("fields")
            .and_then(JcsValue::as_array)
            .expect("fields")
            .iter()
            .filter_map(JcsValue::as_object)
            .find(|field| field.get("name").and_then(JcsValue::as_str) == Some("display_name"))
            .and_then(|field| field.get("pinned").and_then(JcsValue::as_str))
            .expect("display_name");
        let field = Field::new(pinned, 1024).expect("pinned policy");
        assert_eq!(
            field.admit("  Ada\u{00A0}Lovelace "),
            Ok("Ada Lovelace".to_owned())
        );
        let error = field
            .admit("Ad\u{00E4}\nAl\u{202E}ice")
            .expect_err("refused");
        assert_eq!(
            error.to_string(),
            "1:4 (bytes 4-5): contains a line break (U+000A LINE FEED (LF)) after 'Ad\u{00E4}' [line-breaks@1]\n\
             2:3 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'Al' on line 2 [direction-overrides@1]"
        );
        assert!(!error.violations()[1].next_step.is_empty());
        let error = field.admit("").expect_err("required");
        assert_eq!(
            error.to_string(),
            "is shorter than this field requires (0 graphemes, at least 1) [limit:min]"
        );
        let small = Field::new(pinned, 4).expect("pinned policy");
        assert_eq!(
            small
                .admit("Ada Lovelace")
                .expect_err("over the cap")
                .to_string(),
            "is too long to check (more than 4 bytes) [input-too-large]"
        );
        assert!(
            Field::new("label:any", 16).is_err(),
            "a short form is refused"
        );
    }
}
