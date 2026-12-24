//! The match-kind list in `spec/core-1.md` ("Match kinds") says which kind of match each rule
//! reports. This test makes the engine and the list agree: each witness input is refused under
//! one rule or repertoire and must report exactly the kinds written for it, the list must name
//! exactly those rule and kind pairs, and every rule of this build must appear in the list, so a
//! new rule cannot ship without an entry.
#![cfg(all(
    feature = "edition-u18",
    feature = "scalar-names",
    feature = "emoji-data",
    feature = "pack-latin-text",
    feature = "pack-east-asian-text"
))]
#![forbid(unsafe_code)]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
#[allow(dead_code)]
#[path = "../src/records.rs"]
mod records;

use std::collections::BTreeSet;

use json::{JcsValue, ParseLimits};
use records::Style;
use text_policy::{Admission, Edition, Input, Options, Policy, RuleId};

const SPEC: &str = include_str!("../spec/core-1.md");

/// Each witness: the policy that refuses it (a rule rejected under an unrestricted repertoire,
/// or a repertoire), the text, and the match kinds its violations carry.
const WITNESSES: &[(&str, &str, &[&str])] = &[
    (
        "any:tag-payloads@1=reject",
        "a\u{E0061}\u{E0062}",
        &["tag_payload"],
    ),
    ("any:emoji@1=reject", "a\u{2764}\u{FE0F}", &["emoji"]),
    ("any:bidi-controls@1=reject", "a\u{202E}b", &["scalar"]),
    ("any:direction-marks@1=reject", "a\u{200F}b", &["scalar"]),
    ("any:invisibles@1=reject", "a\u{2064}b", &["scalar"]),
    (
        "any:invisibles@1=reject",
        "\u{0E01}\u{200B}\u{200B}\u{0E02}",
        &["repeated_word_break"],
    ),
    (
        "any:invisibles@1=reject",
        "\u{0628}\u{200C}\u{064E}\u{0628}",
        &["mark_after_joiner"],
    ),
    (
        "any:invisibles@1=reject",
        "\u{0C86}\u{0CAB}\u{0CCD}\u{200C}",
        &["final_virama_non_joiner"],
    ),
    (
        "any:invisibles@1=reject",
        "\u{0CB8}\u{0CCD}\u{200D}\u{200C}\u{0C97}",
        &["virama_joiner_pair"],
    ),
    (
        "any:invisibles@1=reject",
        "\u{0D2B}\u{0D7D}\u{200C}\u{0D17}",
        &["chillu_non_joiner"],
    ),
    (
        "any:invisibles@1=reject",
        "\u{0C38}\u{0C4D}\u{200B}\u{0C32}",
        &["virama_zero_width_space"],
    ),
    (
        "any:invisibles@1=reject",
        "\u{1C66}\u{1C69}\u{200C}\u{1C6D}",
        &["ol_chiki_non_joiner"],
    ),
    (
        "any:invisibles@1=reject",
        "\u{0DB6}\u{0DDC}\u{200C}\u{0DC4}",
        &["sinhala_vowel_sign_non_joiner"],
    ),
    (
        "any:invisibles@1=reject",
        "a\u{0301}\u{E0061}",
        &["tag_payload"],
    ),
    ("any:controls@1=reject", "a\tb", &["scalar"]),
    ("any:controls-except-tab-lf@1=reject", "a\rb", &["scalar"]),
    ("any:controls-except-lf@1=reject", "a\tb", &["scalar"]),
    ("any:source-controls@1=reject", "a\u{000C}b", &["scalar"]),
    (
        "any:styled-alphanumerics@1=reject",
        "\u{1D400}b",
        &["styled_compatibility"],
    ),
    ("any:width-forms@1=reject", "a\u{FF41}", &["scalar"]),
    ("any:private-use@1=reject", "a\u{E000}", &["scalar"]),
    ("any:unassigned@1=reject", "a\u{0378}", &["scalar"]),
    (
        "any:object-replacements@1=reject",
        "a\u{FFFC}b",
        &["scalar"],
    ),
    ("any:non-nfc@1=reject", "ae\u{0301}", &["non_nfc"]),
    ("any:cr@1=reject", "a\rb", &["cr"]),
    ("any:cr@1=reject", "a\r\nb", &["crlf"]),
    ("any:line-breaks@1=reject", "a\r\nb", &["crlf"]),
    ("any:line-breaks@1=reject", "a\rb", &["cr"]),
    ("any:line-breaks@1=reject", "a\nb", &["hard_break"]),
    ("any:soft-hyphens@1=reject", "a\u{00AD}b", &["scalar"]),
    ("any:paste-debris@1=reject", "a\u{200B}b", &["scalar"]),
    ("any:word-joiners@1=reject", "a\u{2060}b", &["scalar"]),
    ("any:space-variants@1=reject", "a\u{00A0}b", &["scalar"]),
    ("any:hyphen-variants@1=reject", "a\u{2010}b", &["scalar"]),
    ("any:latin-ligatures@1=reject", "a\u{FB02}b", &["scalar"]),
    (
        "any:nonstandard-separators@1=reject",
        "a\u{2028}b",
        &["scalar"],
    ),
    (
        "any:nonstandard-separators@1=reject",
        "a\u{3000}b",
        &["ideographic_space_context"],
    ),
    (
        "any:line-end-whitespace@1=reject",
        "a \nb",
        &["line_end_whitespace"],
    ),
    ("any:outer-whitespace@1=reject", " a", &["outer_whitespace"]),
    ("any:repeated-spaces@1=reject", "a  b", &["repeated_spaces"]),
    (
        "any:detached-marks@1=reject",
        "\u{0301}a",
        &["invalid_mark_sequence"],
    ),
    (
        "any:excessive-marks@1=reject",
        "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
        &["excessive_marks"],
    ),
    ("any:blank@1=reject", "  ", &["blank_field"]),
    ("any:blank-substitutes@1=reject", "a\u{2800}b", &["scalar"]),
    (
        "any:mixed-script-words@1=reject",
        "pa\u{0443}pal",
        &["mixed_script_word"],
    ),
    ("latin-text@1", "a\u{0434}", &["outside_repertoire"]),
    ("latin-text@1", "\u{0301}a", &["invalid_mark_sequence"]),
    (
        "latin-text@1",
        "\u{1ECD}\u{0301}",
        &["unsupported_spelling"],
    ),
    (
        "east-asian-text@1",
        "a\u{3000}b",
        &["outside_repertoire", "ideographic_space_context"],
    ),
];

/// The set of match kinds in a refusal's violations.
fn kinds_reported(policy: &str, text: &str) -> BTreeSet<String> {
    let policy = Policy::parse_or_expand(policy, Edition::U18_0_2026)
        .unwrap_or_else(|err| panic!("{policy}: {err}"));
    let options = Options::for_max_input(65_536);
    let Admission::Refuse(refused) = policy.admit(Input::str(text), &options).unwrap() else {
        panic!("{policy:?} admitted {text:?}");
    };
    let mut record = String::new();
    records::refusal(
        &mut record,
        Style {
            edition: policy.edition(),
            ascii: false,
        },
        &refused,
    )
    .unwrap();
    let limits = ParseLimits::new(1 << 20, 32, 10_000, 20_000);
    let root = JcsValue::parse_with_limits(record.as_bytes(), limits).unwrap();
    let items = root.as_object().unwrap().get("violations").unwrap();
    let items = items.as_object().unwrap().get("items").unwrap();
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|violation| {
            let reason = violation.as_object().unwrap().get("reason").unwrap();
            let found = reason.as_object().unwrap().get("match").unwrap();
            let kind = found.as_object().unwrap().get("kind").unwrap();
            kind.as_str().unwrap().to_owned()
        })
        .collect()
}

/// The `(producer, kind)` pairs the spec's list states. A producer is a rule ID without its
/// `@1`, or `repertoire`.
fn documented_pairs() -> BTreeSet<(String, String)> {
    let section = SPEC
        .split("### Match kinds")
        .nth(1)
        .expect("the Match kinds section");
    let section = section.split("\n#").next().unwrap();
    let mut pairs = BTreeSet::new();
    let mut kind = "";
    for line in section.lines() {
        if let Some(rest) = line.strip_prefix("- **`") {
            kind = rest.split_once("`**").expect("a kind entry").0;
            continue;
        }
        let Some(produced_by) = line.strip_prefix("  - **Produced by.** ") else {
            continue;
        };
        let mut producers: Vec<String> = produced_by
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|token| !token.contains('@'))
            .map(str::to_owned)
            .collect();
        if produced_by.contains("the repertoire") {
            producers.push("repertoire".to_owned());
        }
        assert!(!producers.is_empty(), "{kind}: no producer");
        pairs.extend(
            producers
                .into_iter()
                .map(|producer| (producer, kind.to_owned())),
        );
    }
    pairs
}

#[test]
fn every_witness_reports_the_kinds_it_documents() {
    for &(policy, text, kinds) in WITNESSES {
        let expected: BTreeSet<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
        assert_eq!(
            kinds_reported(policy, text),
            expected,
            "{policy} on {text:?}"
        );
    }
}

#[test]
fn the_table_names_exactly_the_pairs_the_witnesses_show() {
    let shown: BTreeSet<(String, String)> = WITNESSES
        .iter()
        .flat_map(|&(policy, _, kinds)| {
            let producer = match policy.strip_prefix("any:") {
                Some(rule) => rule.split("@1=").next().unwrap(),
                None => "repertoire",
            };
            kinds
                .iter()
                .map(move |kind| (producer.to_owned(), (*kind).to_owned()))
        })
        .collect();
    let documented = documented_pairs();
    assert_eq!(
        documented.difference(&shown).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "the list claims pairs no witness shows"
    );
    assert_eq!(
        shown.difference(&documented).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "the witnesses show pairs the list lacks"
    );
}

#[test]
fn every_rule_of_this_build_has_a_row() {
    let documented: BTreeSet<String> = documented_pairs()
        .into_iter()
        .map(|(producer, _)| producer)
        .collect();
    let missing: Vec<&str> = RuleId::ALL
        .iter()
        .map(RuleId::as_str)
        .filter(|id| !documented.contains(id.trim_end_matches("@1")))
        .collect();
    assert!(
        missing.is_empty(),
        "rules the Match kinds list leaves out: {missing:?}"
    );
}
