//! Runs the shared field table through serde_json and an axum `Json` extractor, each with the
//! serde helper over `text_policy::field`, and writes what each reported, normalized, one line per
//! case, to OUT/rs-LIBRARY.jsonl, and the error one library shows for one case to OUT/rs-LIBRARY.txt.
//!
//!     text-policy-integrations REPO OUT

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use text_policy::field::Field;
use text_policy_integrations::{AccountName, Admitted, EmailAddress, FieldSpec, Tags};
use tower::ServiceExt;

/// The table's policy fields, in its order, read once.
static FIELDS: OnceLock<Vec<Field>> = OnceLock::new();

/// The table's `N`th policy field.
struct Policy<const N: usize>;

impl<const N: usize> FieldSpec for Policy<N> {
    fn field() -> &'static Field {
        &FIELDS.get().expect("fields are read first")[N]
    }
}

/// The form every route takes: `{"value": ...}`.
#[derive(Deserialize)]
struct Form<T> {
    value: T,
}

/// What a value gives the application.
trait Output {
    fn output(self) -> Value;
}

impl<F> Output for Admitted<F> {
    fn output(self) -> Value {
        Value::String(self.into_string())
    }
}

impl Output for EmailAddress {
    fn output(self) -> Value {
        Value::String(self.0)
    }
}

impl Output for AccountName {
    fn output(self) -> Value {
        Value::String(self.0)
    }
}

impl<F, const MAX: usize> Output for Tags<F, MAX> {
    fn output(self) -> Value {
        json!(self.0)
    }
}

/// What one library reported for one case: the value, or the error's text as the library gives it.
type Outcome = Result<Value, String>;

fn with_serde<T: DeserializeOwned + Output>(body: &str) -> Outcome {
    serde_json::from_str::<Form<T>>(body)
        .map(|form| form.value.output())
        .map_err(|error| error.to_string())
}

async fn route<T: DeserializeOwned + Output>(Json(form): Json<Form<T>>) -> Json<Value> {
    Json(json!({ "value": form.value.output() }))
}

fn with_axum<T: DeserializeOwned + Output + Send + 'static>(body: &str) -> Outcome {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let app = Router::new().route("/", post(route::<T>));
        let request = Request::post("/")
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .expect("request");
        let response = app.oneshot(request).await.expect("infallible");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let text = String::from_utf8(bytes.to_vec()).expect("UTF-8 body");
        if status == StatusCode::OK {
            let parsed: Value = serde_json::from_str(&text).expect("JSON");
            Ok(parsed["value"].clone())
        } else {
            Err(format!("HTTP {}\n{text}", status.as_u16()))
        }
    })
}

/// Run `$run::<T>` with the field type of `$name`: a policy field by its index, or the
/// application's types.
macro_rules! dispatch {
    ($index:expr, $name:expr, $run:ident, $body:expr) => {
        match ($name, $index) {
            ("email_address", _) => $run::<EmailAddress>($body),
            ("account_name", _) => $run::<AccountName>($body),
            ("tags", _) => $run::<Tags<Policy<7>, 10>>($body),
            (_, Some(0)) => $run::<Admitted<Policy<0>>>($body),
            (_, Some(1)) => $run::<Admitted<Policy<1>>>($body),
            (_, Some(2)) => $run::<Admitted<Policy<2>>>($body),
            (_, Some(3)) => $run::<Admitted<Policy<3>>>($body),
            (_, Some(4)) => $run::<Admitted<Policy<4>>>($body),
            (_, Some(5)) => $run::<Admitted<Policy<5>>>($body),
            (_, Some(6)) => $run::<Admitted<Policy<6>>>($body),
            (_, Some(7)) => $run::<Admitted<Policy<7>>>($body),
            (_, Some(8)) => $run::<Admitted<Policy<8>>>($body),
            (_, Some(9)) => $run::<Admitted<Policy<9>>>($body),
            (_, Some(10)) => $run::<Admitted<Policy<10>>>($body),
            (_, Some(11)) => $run::<Admitted<Policy<11>>>($body),
            (_, Some(12)) => $run::<Admitted<Policy<12>>>($body),
            (_, Some(13)) => $run::<Admitted<Policy<13>>>($body),
            (_, Some(14)) => $run::<Admitted<Policy<14>>>($body),
            (_, Some(15)) => $run::<Admitted<Policy<15>>>($body),
            (_, Some(16)) => $run::<Admitted<Policy<16>>>($body),
            (_, Some(17)) => $run::<Admitted<Policy<17>>>($body),
            (_, Some(18)) => $run::<Admitted<Policy<18>>>($body),
            (_, Some(19)) => $run::<Admitted<Policy<19>>>($body),
            (name, index) => panic!("no field type for {name} ({index:?})"),
        }
    };
}

/// The messages of an error's text, by path: one per line, an item's starting `[INDEX] `.
fn errors(text: &str) -> Value {
    let mut by_path: Vec<(Value, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let (path, message) = match line
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
        {
            Some((index, rest)) => (json!([index.parse::<u64>().expect("index")]), rest),
            None => (json!([]), line),
        };
        match by_path.iter_mut().find(|(seen, _)| *seen == path) {
            Some((_, messages)) => messages.push(message.to_owned()),
            None => by_path.push((path, vec![message.to_owned()])),
        }
    }
    by_path.sort_by_key(|(path, _)| path.to_string());
    Value::Array(
        by_path
            .into_iter()
            .map(|(path, messages)| json!({ "path": path, "messages": messages }))
            .collect(),
    )
}

/// serde_json ends a message with where in the JSON it failed.
fn without_position(text: &str) -> &str {
    match text.rfind(" at line ") {
        Some(at) if text[at..].contains(" column ") => &text[..at],
        _ => text,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (repo, out) = (Path::new(&args[1]), Path::new(&args[2]));
    let table = repo.join("examples/integrations/fields");
    let fields: Value =
        serde_json::from_str(&fs::read_to_string(table.join("fields.json")).expect("fields"))
            .expect("JSON");
    let cases: Value =
        serde_json::from_str(&fs::read_to_string(table.join("cases.json")).expect("cases"))
            .expect("JSON");
    let policy_fields: Vec<&Value> = fields["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter(|field| field.get("pinned").is_some())
        .collect();
    // The table's caps count code points: four UTF-8 bytes at most each.
    FIELDS
        .set(
            policy_fields
                .iter()
                .map(|field| {
                    Field::new(
                        field["pinned"].as_str().expect("pinned"),
                        4 * field["max_input"].as_u64().expect("max_input"),
                    )
                    .expect("pinned policy")
                })
                .collect(),
        )
        .ok();
    let index_of = |name: &str| policy_fields.iter().position(|field| field["name"] == name);
    assert_eq!(
        index_of("tag"),
        Some(7),
        "the tags list takes the table's eighth policy field"
    );

    for library in ["serde", "axum"] {
        let mut lines = String::new();
        let mut sample = String::new();
        for case in cases.as_array().expect("cases") {
            let name = case["field"].as_str().expect("field");
            let input = match &case["input"] {
                Value::Object(spec) => {
                    Value::String(spec["repeat"].as_str().expect("repeat").repeat(
                        usize::try_from(spec["times"].as_u64().expect("times")).expect("fits"),
                    ))
                }
                other => other.clone(),
            };
            let body = json!({ "value": input }).to_string();
            let outcome = match library {
                "serde" => dispatch!(index_of(name), name, with_serde, &body),
                _ => dispatch!(index_of(name), name, with_axum, &body),
            };
            let id = format!("{name}/{}", case["case"].as_str().expect("case"));
            let line = match &outcome {
                Ok(value) => json!({ "case": id, "outcome": "pass", "value": value }),
                Err(shown) => {
                    let text = match library {
                        "serde" => without_position(shown),
                        // axum answers 422 with its rejection's text: what it failed to do, then
                        // the field's path and serde_json's message.
                        _ => without_position(
                            shown
                                .split_once(": value: ")
                                .map_or(shown.as_str(), |(_, rest)| rest),
                        ),
                    };
                    json!({ "case": id, "outcome": "refuse", "errors": errors(text) })
                }
            };
            lines.push_str(&line.to_string());
            lines.push('\n');
            if id == "display_name/bidi_override" {
                sample = outcome.err().unwrap_or_default();
            }
        }
        fs::write(out.join(format!("rs-{library}.jsonl")), lines).expect("write");
        fs::write(out.join(format!("rs-{library}.txt")), format!("{sample}\n")).expect("write");
    }
}
