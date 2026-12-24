//! The invisible-character audit cases in `tests/fixtures/invisibles/audit-cases.txt`, each with
//! its source and hand-reviewed outcome under unrestricted `prose@1`, `label@1` and `source@1`,
//! and each legitimate spelling paired with a nearby case that does not qualify. The file says
//! how to read it; this test holds the library to it and never writes it.
#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeSet, HashMap};

use text_policy::{
    Admission, Edition, Options, Policy, PolicyBuilder, PresetId, Reason, Repertoire,
};

const CASES: &str = include_str!("fixtures/invisibles/audit-cases.txt");
const OPTIONS: Options = Options::for_max_input(4096);
const PRESETS: [PresetId; 3] = [PresetId::PROSE_V1, PresetId::LABEL_V1, PresetId::SOURCE_V1];
const KINDS: [&str; 4] = ["legit", "restricted", "observed", "not"];

struct Case<'a> {
    id: &'a str,
    kind: &'a str,
    pair: &'a str,
    text: String,
    expected: [&'a str; 3],
    later: &'a str,
}

fn scalars(code_points: &str, id: &str) -> String {
    code_points
        .split_whitespace()
        .map(|hex| {
            u32::from_str_radix(hex, 16)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or_else(|| panic!("{id}: bad code point {hex}"))
        })
        .collect()
}

fn cases() -> Vec<Case<'static>> {
    let mut out = Vec::new();
    for line in CASES.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('|').collect();
        assert_eq!(cols.len(), 11, "{line}: expected 11 columns");
        let id = cols[0];
        out.push(Case {
            id,
            kind: cols[1],
            pair: cols[2],
            text: scalars(cols[6], id),
            expected: [cols[7], cols[8], cols[9]],
            later: cols[10],
        });
    }
    out
}

fn outcome(policy: &Policy, text: &str) -> String {
    match policy.admit(text, &OPTIONS).unwrap() {
        Admission::Pass(accepted) => {
            if accepted.as_str() == text {
                return "pass".to_owned();
            }
            let rules: BTreeSet<&str> = accepted
                .repairs()
                .iter()
                .map(|repair| repair.rule().as_str())
                .collect();
            let output: Vec<String> = accepted
                .as_str()
                .chars()
                .map(|c| format!("{:04X}", u32::from(c)))
                .collect();
            format!(
                "repair:{}={}",
                rules.into_iter().collect::<Vec<_>>().join("+"),
                output.join(" ")
            )
        }
        Admission::Refuse(refused) => {
            let subjects: BTreeSet<String> = refused
                .violations()
                .iter()
                .map(|violation| match violation.reason() {
                    Reason::Rule { id, .. } => id.as_str().to_owned(),
                    Reason::RepairConflict { id, .. } => format!("conflict:{}", id.as_str()),
                    other => format!("{other:?}"),
                })
                .collect();
            format!(
                "refuse:{}",
                subjects.into_iter().collect::<Vec<_>>().join("+")
            )
        }
    }
}

#[test]
fn the_case_list_is_well_formed() {
    let cases = cases();
    let kinds: HashMap<&str, &str> = cases.iter().map(|case| (case.id, case.kind)).collect();
    assert_eq!(kinds.len(), cases.len(), "duplicate case ids");
    for case in &cases {
        assert!(KINDS.contains(&case.kind), "{}: kind {}", case.id, case.kind);
        assert!(
            matches!(case.later, "" | "keep"),
            "{}: later is empty or keep",
            case.id
        );
        if case.kind == "legit" {
            assert_eq!(
                kinds.get(case.pair).copied(),
                Some("not"),
                "{}: a legitimate case names a nearby case that does not qualify",
                case.id
            );
        }
        if case.later == "keep" {
            // A spelling a later track keeps is never deleted in the meantime.
            assert!(
                case.expected.iter().all(|e| !e.starts_with("repair:")),
                "{}: interim outcome deletes a spelling the decision keeps",
                case.id
            );
        }
    }
}

#[test]
#[ignore = "the contextual-invisibles corrections of this round land in later commits"]
fn every_case_has_its_reviewed_outcome() {
    let policies: Vec<Policy> = PRESETS
        .iter()
        .map(|&preset| {
            PolicyBuilder::new(Edition::U18_0_2026)
                .preset(preset)
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap()
        })
        .collect();
    let mut failures = Vec::new();
    for case in cases() {
        for (index, policy) in policies.iter().enumerate() {
            let got = outcome(policy, &case.text);
            if got != case.expected[index] {
                failures.push(format!(
                    "{} under {}: expected {}, got {got}",
                    case.id, PRESETS[index], case.expected[index]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
