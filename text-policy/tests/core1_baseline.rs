//! Pre-1.0 examples from spec/core-1.md, evaluated through the public API.
#![allow(clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)] // Only the JSON reader is needed from the inspector test support.
#[path = "support/inspector.rs"]
mod inspector;

use inspector::Json;
use text_policy::{
    Budget, Kind, Length, PackId, PackSet, Profile, ProfileResult, Refusal, Repair,
    RepairConflictCause, Repertoire, Resource, Rule, SourceText, Unit, Verdict,
};

const BUDGET: Budget = Budget::new()
    .with_input_bytes(4096)
    .with_work(1_000_000)
    .with_findings(100)
    .with_output_bytes(4096);

fn fixture() -> Json {
    let fixture = Json::parse(include_bytes!("../spec/vectors/core-1-baseline.json"));
    assert_eq!(fixture.field("format_version").num(), 1);
    assert_eq!(fixture.field("encoding").text(), "utf-8");
    fixture
}

fn bytes(value: &Json) -> Vec<u8> {
    let pairs = value.text().as_bytes().chunks_exact(2);
    assert!(pairs.remainder().is_empty(), "expected complete hex bytes");
    pairs
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn optional_list<'a>(object: &'a Json, field: &str) -> &'a [Json] {
    object.get(field).map_or(&[], Json::list)
}

fn maximum(value: &Json) -> (Unit, usize) {
    (
        value.field("unit").text().parse().unwrap(),
        value.field("max").num(),
    )
}

fn profile(policy: &Json) -> Profile {
    let packs = optional_list(policy, "packs");
    let rejects = optional_list(policy, "reject");
    let repairs = optional_list(policy, "repair");
    let maxima = optional_list(policy, "limits").iter().map(maximum);
    if let Some(field) = policy.get("field") {
        assert!(rejects.is_empty() && repairs.is_empty());
        let pack_set = PackSet::new(
            packs
                .iter()
                .map(|pack| pack.text().parse::<PackId>().unwrap()),
        )
        .unwrap();
        let profile = Profile::field(field.text(), pack_set).unwrap();
        return maxima.fold(profile, |profile, (unit, max)| profile.limit(unit, max));
    }

    let mut builder = Profile::builder();
    if !packs.is_empty() {
        let pack_set = PackSet::new(
            packs
                .iter()
                .map(|pack| pack.text().parse::<PackId>().unwrap()),
        )
        .unwrap();
        builder = builder.repertoire(Repertoire::packs(pack_set));
    }
    for rule in rejects {
        builder = builder.reject(rule.text().parse::<Rule>().unwrap());
    }
    for rule in repairs {
        builder = builder.repair(rule.text().parse().unwrap());
    }
    for (unit, max) in maxima {
        builder = builder.limit(unit, max);
    }
    builder.build().unwrap()
}

fn evaluate<'a>(case: &Json, input: &'a [u8]) -> ProfileResult<'a> {
    let mut budget = BUDGET;
    if let Some(caps) = case.get("budget") {
        budget = budget
            .with_work(caps.field("work").num() as u64)
            .with_findings(caps.field("findings").num());
    }
    profile(case.field("policy")).apply(input, budget).unwrap()
}

fn assert_refusal(result: &ProfileResult<'_>, expected: &Json, id: &str) {
    assert_eq!(result.output, None, "{id}");
    let outcome = expected.field("outcome").text();
    let matcher = || match expected.field("matcher").text() {
        "repertoire" => Rule::Repertoire,
        rule => rule.parse().unwrap(),
    };
    match (outcome, &result.verdict) {
        ("rule", Verdict::Refuse(Refusal::Rule { rule, text, kind })) => {
            assert_eq!((*rule, *text), (matcher(), SourceText::Input), "{id}");
            if let Some(match_kind) = expected.get("match_kind") {
                assert_eq!(match_kind.text(), "crlf", "{id}");
                assert_eq!(*kind, Kind::CrLf, "{id}");
            }
        }
        ("repair_conflict", Verdict::Refuse(Refusal::RepairConflict { rule, cause, text })) => {
            let expected_cause = match expected.field("cause").text() {
                "changes_grapheme_segmentation" => RepairConflictCause::ChangesGraphemeSegmentation,
                "splits_grapheme" => RepairConflictCause::SplitsGrapheme,
                cause => panic!("{id}: unknown conflict cause {cause}"),
            };
            assert_eq!(
                (*rule, *cause, *text),
                (matcher(), expected_cause, SourceText::Input),
                "{id}"
            );
        }
        ("invalid_encoding", Verdict::InvalidUtf8) => {}
        ("incomplete", Verdict::Incomplete(resource)) => {
            let expected_resource = match expected.field("resource").text() {
                "work" => Resource::Work,
                "input_bytes" => Resource::InputBytes,
                "output_bytes" => Resource::OutputBytes,
                other => panic!("{id}: unknown resource {other}"),
            };
            assert_eq!(*resource, expected_resource, "{id}");
        }
        ("max_limit_exceeded", Verdict::Refuse(Refusal::Limits)) => {
            let actual: Vec<_> = result
                .exceeded_limits
                .iter()
                .map(|limit| (limit.length, limit.max))
                .collect();
            let limits: Vec<_> = expected
                .field("exceeded_limits")
                .list()
                .iter()
                .map(maximum)
                .map(|(unit, max)| (Length::Unit(unit), max))
                .collect();
            let unavailable = expected
                .get("unavailable_limit_count")
                .map(maximum)
                .map(|(unit, max)| (Length::Unit(unit), max));
            assert_eq!(actual, limits, "{id}");
            assert_eq!(result.unavailable_limit_count(), unavailable, "{id}");
            if let Some(deciding) = expected.get("deciding_limit") {
                let (unit, max) = maximum(deciding);
                assert_eq!(
                    result.deciding_limit(),
                    Some((Length::Unit(unit), max)),
                    "{id}"
                );
            }
        }
        _ => panic!("{id}: expected {outcome}, got {:?}", result.verdict),
    }

    let ranges: Vec<_> = optional_list(expected, "source_ranges")
        .iter()
        .map(Json::span)
        .collect();
    let reported: Vec<_> = if result.repair_conflict_sources.is_empty() {
        result.refusal_source.iter().cloned().collect()
    } else {
        result.repair_conflict_sources.clone()
    };
    assert_eq!(reported, ranges, "{id}");

    if let Some(applied) = expected.get("nfc_applied") {
        // The current refusal reports source coordinates, so use the NFC edit
        // to distinguish these examples' candidate and output guards.
        let repaired = result
            .repairs
            .iter()
            .any(|repair| repair.rule == Rule::NonNfc);
        assert_eq!(&Json::Bool(repaired), applied, "{id}");
    }
}

#[test]
fn refusal_examples() {
    for case in fixture().field("refusals").list() {
        let input = bytes(case.field("input_hex"));
        let result = evaluate(case, &input);
        assert_refusal(&result, case.field("expected"), case.field("id").text());
    }
}

#[test]
fn worked_ledgers() {
    for case in fixture().field("worked_ledgers").list() {
        let id = case.field("id").text();
        let input = bytes(case.field("input_hex"));
        let result = evaluate(case, &input);
        assert_eq!(result.verdict, Verdict::Pass, "{id}");
        assert_eq!(
            result.output.unwrap().as_bytes(),
            bytes(case.field("expected_output_hex")),
            "{id}"
        );
        let repairs: Vec<_> = case
            .field("elementary_repairs")
            .list()
            .iter()
            .map(|edit| Repair {
                rule: edit.field("rule").text().parse().unwrap(),
                text: SourceText::Input,
                source: edit.field("source_range").span(),
            })
            .collect();
        assert_eq!(result.repairs, repairs, "{id}");
    }
}

#[test]
fn equivalence_pairs() {
    for case in fixture().field("equivalence_pairs").list() {
        let first = bytes(case.field("first_input_hex"));
        let second = bytes(case.field("second_input_hex"));
        let expected = case.field("expected");
        for policy in case.field("policies").list() {
            let id = format!(
                "{} under {}",
                case.field("id").text(),
                policy.field("field").text()
            );
            let profile = profile(policy);
            let first = profile.apply(first.as_slice(), BUDGET).unwrap();
            let second = profile.apply(second.as_slice(), BUDGET).unwrap();
            assert_eq!(second.verdict, Verdict::Pass, "{id}");
            let second_output = second.output.unwrap();
            if let Some(refusal) = expected.get("first_refusal") {
                assert_refusal(&first, refusal, &id);
            } else {
                assert_eq!(first.verdict, Verdict::Pass, "{id}");
                let first_output = first.output.unwrap();
                match expected.field("output_relation").text() {
                    "same" => assert_eq!(first_output, second_output, "{id}"),
                    "different" => assert_ne!(first_output, second_output, "{id}"),
                    relation => panic!("{id}: unknown output relation {relation}"),
                }
            }
        }
    }
}

#[test]
fn limit_cases() {
    // Verifies core@1 multi-limit unit-order priority (bytes > scalars > utf16 > graphemes)
    // for both unchanged and repaired output.
    // See spec/core-1.md#known-change-from-pre-10-behaviour.
    for case in fixture().field("limit_cases").list() {
        let input = bytes(case.field("input_hex"));
        let result = evaluate(case, &input);
        assert_refusal(&result, case.field("expected"), case.field("id").text());
    }
}
