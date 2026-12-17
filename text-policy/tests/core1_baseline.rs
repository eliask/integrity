//! Pre-1.0 examples from `spec/core-1.md`, projected onto `core@1` through `PolicyBuilder`
//! and `Policy::admit` while keeping `spec/vectors/core-1-baseline.json` intact.
//!
//! Each baseline refusal names one deciding refusal. `core@1` reports every violation at the
//! first stage that fails, so the baseline's refusal must be among them, at that stage.
#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
use json::{JcsObject, JcsValue, ParseLimits};

mod support {
    pub mod replay;
}

use support::replay::{Replay, replay_raw};

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use text_policy::Edition;
use text_policy::{
    Action, Admission, Attribution, BuildError, CheckPoint, ConflictCause, Direction, Input,
    LimitBounds, Location, MatchKind, Offset, Options, PackId, PackSet, Policy, PolicyBuilder,
    PresetId, Reason, Refused, Repertoire, RuleId, SourceId, Span, SpanSet, Subject, Unit,
};
use unicode_normalization::UnicodeNormalization;

const ORIG: SourceId = SourceId::new(1);

/// Keeps a refusal's diagnostic: the refused text shows whether NFC ran.
const OPTIONS: Options = Options::for_max_input(4096).with_diagnostic(true);

fn fixture() -> JcsObject {
    let limits = ParseLimits::new(1024 * 1024, 32, 10_000, 10_000);
    let root = JcsValue::parse_with_limits(
        include_bytes!("../spec/vectors/core-1-baseline.json"),
        limits,
    )
    .unwrap();
    let obj = root.as_object().unwrap().clone();
    assert_eq!(obj.get("format_version").unwrap().as_u64(), Some(1));
    assert_eq!(obj.get("encoding").unwrap().as_str(), Some("utf-8"));
    obj
}

fn jcs_field<'a>(obj: &'a JcsObject, key: &str) -> &'a JcsValue {
    obj.get(key)
        .unwrap_or_else(|| panic!("missing field {key:?}"))
}

fn jcs_str<'a>(obj: &'a JcsObject, key: &str) -> &'a str {
    jcs_field(obj, key)
        .as_str()
        .unwrap_or_else(|| panic!("expected string for {key:?}"))
}

fn jcs_list<'a>(obj: &'a JcsObject, key: &str) -> &'a [JcsValue] {
    jcs_field(obj, key)
        .as_array()
        .unwrap_or_else(|| panic!("expected array for {key:?}"))
}

fn optional_list<'a>(obj: &'a JcsObject, key: &str) -> &'a [JcsValue] {
    obj.get(key).map_or(&[], |v| v.as_array().unwrap())
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    let pairs = hex.as_bytes().chunks_exact(2);
    assert!(pairs.remainder().is_empty(), "expected complete hex bytes");
    pairs
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn parse_span_range(val: &JcsValue) -> Range<Offset> {
    let arr = val.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    let start = arr[0].as_u64().unwrap();
    let end = arr[1].as_u64().unwrap();
    start..end
}

fn parse_limit_entry(val: &JcsValue) -> (Unit, u64) {
    let obj = val.as_object().unwrap();
    (
        jcs_str(obj, "unit").parse().unwrap(),
        jcs_field(obj, "max").as_u64().unwrap(),
    )
}

/// The fixture's `{field, packs, reject, repair, limits}` description as a policy under the
/// fixture's edition.
fn build_policy(policy: &JcsObject) -> Result<Policy, BuildError> {
    let packs = optional_list(policy, "packs");
    let rejects = optional_list(policy, "reject");
    let repairs = optional_list(policy, "repair");
    let rule = |id: &JcsValue| RuleId::from_id(id.as_str().unwrap()).unwrap();

    let repertoire = if packs.is_empty() {
        Repertoire::unrestricted()
    } else {
        Repertoire::packs(
            PackSet::new(
                packs
                    .iter()
                    .map(|pack| PackId::from_id(pack.as_str().unwrap()).unwrap()),
            )
            .unwrap(),
        )
    };
    let mut builder = PolicyBuilder::new(Edition::U18_0_2026).repertoire(repertoire);
    if let Some(field) = policy.get("field") {
        assert!(rejects.is_empty() && repairs.is_empty());
        builder = builder.preset(PresetId::from_id(field.as_str().unwrap()).unwrap());
    }
    for id in rejects {
        builder = builder.action(rule(id), Action::Reject);
    }
    for id in repairs {
        builder = builder.action(rule(id), Action::Repair);
    }
    for item in optional_list(policy, "limits") {
        let (unit, max) = parse_limit_entry(item);
        builder = builder.limit(
            unit,
            LimitBounds {
                min: None,
                max: Some(max),
            },
        );
    }
    builder.build()
}

fn span(start: Offset, end: Offset) -> Span {
    Span::new(ORIG, start, end).unwrap()
}

/// The baseline's source ranges as a violation location: none for a length limit, which covers
/// the whole field.
fn expected_location(expected: &JcsObject) -> Location {
    let ranges: Vec<_> = optional_list(expected, "source_ranges")
        .iter()
        .map(parse_span_range)
        .collect();
    match ranges.as_slice() {
        [] => Location::WholeField,
        [single] => Location::Exact(span(single.start, single.end)),
        many => {
            let spans = many.iter().map(|r| span(r.start, r.end)).collect();
            Location::Disjoint(SpanSet::new(spans).unwrap())
        }
    }
}

/// The stage the baseline's refusal fails: ingress for an encoding error, the repair pass for a
/// conflict, the output after NFC for a limit or when NFC applied, and the candidate otherwise.
fn expected_checkpoint(expected: &JcsObject) -> CheckPoint {
    let nfc_applied = matches!(expected.get("nfc_applied"), Some(JcsValue::Bool(true)));
    match jcs_str(expected, "outcome") {
        "invalid_encoding" => CheckPoint::Ingress,
        "repair_conflict" => {
            CheckPoint::Repair(RuleId::from_id(jcs_str(expected, "matcher")).unwrap())
        }
        "max_limit_exceeded" => CheckPoint::Output,
        _ if nfc_applied => CheckPoint::Output,
        _ => CheckPoint::Candidate,
    }
}

/// `admission` refuses at the baseline refusal's stage, and that refusal is among its
/// violations.
fn assert_refusal(admission: &Admission<'_>, input: &[u8], expected: &JcsObject, id: &str) {
    let Admission::Refuse(refused) = admission else {
        panic!("{id}: expected Refuse, got {admission:?}");
    };
    assert_eq!(refused.at(), expected_checkpoint(expected), "{id}");
    assert!(!refused.is_truncated(), "{id}");
    assert!(
        refused.violations().iter().all(|v| v.at() == refused.at()),
        "{id}"
    );
    let location = expected_location(expected);
    let among = |wanted: &dyn Fn(&Reason) -> bool| {
        refused
            .violations()
            .iter()
            .any(|v| wanted(v.reason()) && v.location() == &location)
    };

    match jcs_str(expected, "outcome") {
        "rule" => {
            let subject = match jcs_str(expected, "matcher") {
                "repertoire" => Subject::Repertoire,
                rule => Subject::Rule(RuleId::from_id(rule).unwrap()),
            };
            let kind = expected.get("match_kind").map(|kind| {
                assert_eq!(kind.as_str(), Some("crlf"), "{id}");
                MatchKind::CrLf
            });
            assert!(
                among(&|reason| {
                    matches!(
                        reason,
                        Reason::Rule { .. } | Reason::OutsideRepertoire { .. }
                    ) && reason.subject() == subject
                        && kind.is_none_or(|kind| reason.kind() == Some(kind))
                }),
                "{id}: {subject:?} at {location:?} not among {:?}",
                refused.violations()
            );
        }
        "repair_conflict" => {
            let rule = RuleId::from_id(jcs_str(expected, "matcher")).unwrap();
            let cause = match jcs_str(expected, "cause") {
                "changes_grapheme_segmentation" => ConflictCause::ChangesGraphemeSegmentation,
                other => panic!("{id}: unknown conflict cause {other}"),
            };
            assert!(
                among(&|reason| *reason == Reason::RepairConflict { id: rule, cause }),
                "{id}: {rule} conflict at {location:?} not among {:?}",
                refused.violations()
            );
        }
        "invalid_encoding" => {
            assert!(
                among(&|reason| matches!(reason, Reason::InvalidEncoding(_))),
                "{id}: encoding error at {location:?} not among {:?}",
                refused.violations()
            );
        }
        "max_limit_exceeded" => {
            let exceeded: Vec<(Unit, u64)> = refused
                .violations()
                .iter()
                .filter_map(|v| match *v.reason() {
                    Reason::Limit {
                        unit,
                        direction: Direction::Max,
                        bound,
                        actual,
                    } => {
                        assert!(actual > bound, "{id}");
                        assert_eq!(v.location(), &location, "{id}");
                        Some((unit, bound))
                    }
                    _ => None,
                })
                .collect();
            let expected_limits: Vec<_> = jcs_list(expected, "exceeded_limits")
                .iter()
                .map(parse_limit_entry)
                .collect();
            assert_eq!(exceeded, expected_limits, "{id}");
            let deciding = expected
                .get("deciding_limit")
                .map_or(expected_limits[0], parse_limit_entry);
            assert!(exceeded.contains(&deciding), "{id}");
        }
        other => panic!("{id}: unexpected outcome {other:?}"),
    }

    if let Some(applied_val) = expected.get("nfc_applied") {
        let JcsValue::Bool(nfc_applied) = *applied_val else {
            panic!("{id}: expected bool for nfc_applied");
        };
        // The diagnostic is the refused text at the failing stage: the output after NFC, or
        // the candidate before it.
        let diagnostic = refused.diagnostic().unwrap();
        assert_eq!(diagnostic.at() == CheckPoint::Output, nfc_applied, "{id}");
        let decoded = std::str::from_utf8(input).unwrap();
        let nfc_text: String = decoded.nfc().collect();
        let text = diagnostic.text();
        assert_eq!(text != decoded && text == nfc_text, nfc_applied, "{id}");
    }
}

fn admit<'a>(policy: &Policy, input: &'a [u8]) -> Admission<'a> {
    policy.admit(Input::utf8_bytes(input), &OPTIONS).unwrap()
}

/// Each violation's subject and exact span.
fn witnesses(refused: &Refused) -> Vec<(Subject, Span)> {
    refused
        .violations()
        .iter()
        .map(|v| match v.location() {
            Location::Exact(span) => (v.reason().subject(), *span),
            other => panic!("expected an exact location, got {other:?}"),
        })
        .collect()
}

#[test]
fn refusal_examples() {
    let expected_ids: BTreeSet<&str> = [
        "refusal-01",
        "refusal-02",
        "refusal-03",
        "refusal-04",
        "refusal-05",
        "refusal-06",
        "refusal-07",
        "refusal-08",
        "refusal-09",
        "refusal-10",
        "refusal-11",
        "refusal-12",
        "refusal-13",
        "refusal-14",
        "refusal-15",
        "refusal-16",
        "refusal-17",
        "refusal-18",
        "refusal-19",
        "refusal-20",
        "refusal-21",
        "refusal-22",
        "refusal-23",
        "refusal-24",
        "refusal-25",
    ]
    .into_iter()
    .collect();

    let root = fixture();
    let cases = jcs_list(&root, "refusals");
    let mut covered = BTreeSet::new();

    for case_val in cases {
        let case = case_val.as_object().unwrap();
        let id = jcs_str(case, "id");
        assert!(covered.insert(id), "duplicate refusal id {id}");

        let policy = jcs_field(case, "policy").as_object().unwrap();
        if id == "refusal-15" {
            // Historical pre-core@1 fixture requests repair(emoji@1).
            // core@1 explicitly rejects emoji@1 as a repair rule.
            assert!(!RuleId::EMOJI_V1.descriptor().is_repairable());
            assert_eq!(
                build_policy(policy),
                Err(BuildError::NoRepair(RuleId::EMOJI_V1))
            );
            continue;
        }

        let input = hex_bytes(jcs_str(case, "input_hex"));
        let built = build_policy(policy).unwrap();
        let admission = admit(&built, &input);
        assert_refusal(
            &admission,
            &input,
            jcs_field(case, "expected").as_object().unwrap(),
            id,
        );
        if id == "refusal-11" {
            // The baseline predates detached-marks@1, which core@1 prose@1 rejects too: the
            // leading mark is a violation of both.
            let Admission::Refuse(refused) = &admission else {
                panic!("{id}: expected Refuse");
            };
            assert_eq!(
                witnesses(refused),
                [
                    (Subject::Rule(RuleId::DETACHED_MARKS_V1), span(0, 2)),
                    (Subject::Repertoire, span(0, 2)),
                ],
                "{id}"
            );
        }
    }

    assert_eq!(covered, expected_ids);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LedgerProjection {
    DirectElementaryParity,
    Coalesced,
}

#[test]
fn worked_ledgers() {
    let expected_ids: BTreeMap<&str, LedgerProjection> = [
        (
            "l1-prose-zwsp-cr-space-lf",
            LedgerProjection::DirectElementaryParity,
        ),
        (
            "l2-label-tab-nbsp-hyphen-nfd-space-crlf",
            LedgerProjection::DirectElementaryParity,
        ),
        ("l3-prose-nbsp-zwsp-thinsp-cr", LedgerProjection::Coalesced),
        (
            "l4-label-cr-zwsp-sp-tab-a-nbsp",
            LedgerProjection::DirectElementaryParity,
        ),
        (
            "l5-prose-two-lines-nbsp-narrownbsp",
            LedgerProjection::DirectElementaryParity,
        ),
        (
            "l6-space-variants-and-outer-all-ws",
            LedgerProjection::Coalesced,
        ),
        (
            "l7-nfc-reorder-common-edges",
            LedgerProjection::DirectElementaryParity,
        ),
        (
            "l8-prose-adjacent-nfc-segments",
            LedgerProjection::Coalesced,
        ),
    ]
    .into_iter()
    .collect();

    let root = fixture();
    let cases = jcs_list(&root, "worked_ledgers");
    let mut covered = BTreeSet::new();

    for case_val in cases {
        let case = case_val.as_object().unwrap();
        let id = jcs_str(case, "id");
        assert!(covered.insert(id), "duplicate worked_ledger id {id}");
        let mode = *expected_ids
            .get(id)
            .unwrap_or_else(|| panic!("unprojected worked_ledger id {id}"));

        let input = hex_bytes(jcs_str(case, "input_hex"));
        let expected_output = hex_bytes(jcs_str(case, "expected_output_hex"));
        let built = build_policy(jcs_field(case, "policy").as_object().unwrap()).unwrap();

        let Admission::Pass(acc) = admit(&built, &input) else {
            panic!("{id}: expected Pass");
        };
        assert_eq!(acc.as_str().as_bytes(), expected_output.as_slice(), "{id}");

        let decoded = std::str::from_utf8(&input).unwrap();
        assert_eq!(
            acc.repairs().replay(decoded, &built),
            Ok(acc.as_str().to_owned()),
            "{id}"
        );
        assert_eq!(
            replay_raw(
                &acc.repairs()
                    .records()
                    .iter()
                    .map(Into::into)
                    .collect::<Vec<_>>(),
                decoded,
                &built,
            ),
            Ok(acc.as_str().to_owned()),
            "{id}"
        );

        let elementary: Vec<(RuleId, Range<Offset>)> = jcs_list(case, "elementary_repairs")
            .iter()
            .map(|item| {
                let obj = item.as_object().unwrap();
                (
                    RuleId::from_id(jcs_str(obj, "rule")).unwrap(),
                    parse_span_range(jcs_field(obj, "source_range")),
                )
            })
            .collect();

        match mode {
            LedgerProjection::DirectElementaryParity => {
                assert_eq!(acc.repairs().len(), elementary.len(), "{id}");
                let expected_attrs: Vec<(RuleId, Attribution)> = if id
                    == "l4-label-cr-zwsp-sp-tab-a-nbsp"
                {
                    let disjoint_4 =
                        Attribution::Disjoint(SpanSet::new(vec![span(0, 1), span(4, 6)]).unwrap());
                    vec![
                        (RuleId::CR_V1, Attribution::Exact(span(0, 1))),
                        (RuleId::PASTE_DEBRIS_V1, Attribution::Exact(span(1, 4))),
                        (RuleId::SPACE_VARIANTS_V1, Attribution::Exact(span(7, 9))),
                        (RuleId::OUTER_WHITESPACE_V1, disjoint_4),
                        (RuleId::OUTER_WHITESPACE_V1, Attribution::Exact(span(7, 9))),
                    ]
                } else {
                    elementary
                        .iter()
                        .map(|(r, sp)| (*r, Attribution::Exact(span(sp.start, sp.end))))
                        .collect()
                };
                for (rec, (exp_rule, exp_attr)) in
                    acc.repairs().records().iter().zip(&expected_attrs)
                {
                    assert_eq!(rec.rule(), *exp_rule, "{id}");
                    assert_eq!(rec.attribution(), exp_attr, "{id}");
                }
            }
            LedgerProjection::Coalesced => {
                if id == "l3-prose-nbsp-zwsp-thinsp-cr" {
                    let disjoint_3 =
                        Attribution::Disjoint(SpanSet::new(vec![span(1, 3), span(6, 9)]).unwrap());
                    let expected_l3_ledger = vec![
                        (RuleId::CR_V1, Attribution::Exact(span(9, 10))),
                        (RuleId::PASTE_DEBRIS_V1, Attribution::Exact(span(3, 6))),
                        (RuleId::SPACE_VARIANTS_V1, disjoint_3.clone()),
                        (RuleId::LINE_END_WHITESPACE_V1, disjoint_3),
                    ];
                    assert_eq!(acc.repairs().len(), 4, "{id}");
                    for (rec, (exp_rule, exp_attr)) in
                        acc.repairs().records().iter().zip(&expected_l3_ledger)
                    {
                        assert_eq!(rec.rule(), *exp_rule, "{id}");
                        assert_eq!(rec.attribution(), exp_attr, "{id}");
                    }
                } else if id == "l6-space-variants-and-outer-all-ws" {
                    assert_eq!(acc.repairs().len(), 2, "{id}");
                    assert_eq!(acc.repairs().records()[0].rule(), RuleId::SPACE_VARIANTS_V1);
                    assert_eq!(
                        acc.repairs().records()[0].attribution(),
                        &Attribution::Exact(span(0, 5))
                    );
                    assert_eq!(
                        acc.repairs().records()[1].rule(),
                        RuleId::OUTER_WHITESPACE_V1
                    );
                    assert_eq!(
                        acc.repairs().records()[1].attribution(),
                        &Attribution::Exact(span(0, 5))
                    );
                } else {
                    assert_eq!(id, "l8-prose-adjacent-nfc-segments");
                    assert_eq!(acc.repairs().len(), 1, "{id}");
                    assert_eq!(acc.repairs().records()[0].rule(), RuleId::NON_NFC_V1);
                    assert_eq!(
                        acc.repairs().records()[0].attribution(),
                        &Attribution::Exact(span(0, 6))
                    );
                }
            }
        }
    }

    let expected_keys: BTreeSet<&str> = expected_ids.keys().copied().collect();
    assert_eq!(covered, expected_keys);
}

#[test]
fn equivalence_pairs() {
    let expected_ids: BTreeSet<&str> = [
        "both-zwsp",
        "both-nfc",
        "both-hyphen",
        "prose-cr-sp-lf",
        "prose-cr-sp-lf-vs-crlf",
        "prose-cr-zwsp-lf",
        "prose-leading-space",
        "prose-double-space",
        "label-edge-ws-nbsp",
        "label-interior-space",
        "label-double-space-refuse",
    ]
    .into_iter()
    .collect();

    let root = fixture();
    let cases = jcs_list(&root, "equivalence_pairs");
    let mut covered = BTreeSet::new();

    for case_val in cases {
        let case = case_val.as_object().unwrap();
        let id = jcs_str(case, "id");
        assert!(covered.insert(id), "duplicate equivalence_pair id {id}");

        let first = hex_bytes(jcs_str(case, "first_input_hex"));
        let second = hex_bytes(jcs_str(case, "second_input_hex"));
        let expected = jcs_field(case, "expected").as_object().unwrap();

        for policy_val in jcs_list(case, "policies") {
            let policy = policy_val.as_object().unwrap();
            let ctx = format!("{id} under {}", jcs_str(policy, "field"));
            let built = build_policy(policy).unwrap();
            let first_admission = admit(&built, &first);
            let Admission::Pass(second_acc) = admit(&built, &second) else {
                panic!("{ctx}: expected second input Pass");
            };

            if let Some(refusal) = expected.get("first_refusal") {
                assert_refusal(&first_admission, &first, refusal.as_object().unwrap(), &ctx);
            } else {
                let Admission::Pass(first_acc) = first_admission else {
                    panic!("{ctx}: expected first input Pass");
                };
                match jcs_str(expected, "output_relation") {
                    "same" => assert_eq!(first_acc.as_str(), second_acc.as_str(), "{ctx}"),
                    "different" => assert_ne!(first_acc.as_str(), second_acc.as_str(), "{ctx}"),
                    other => panic!("{ctx}: unknown output relation {other}"),
                }
            }
        }
    }

    assert_eq!(covered, expected_ids);
}

#[test]
fn limit_cases() {
    let expected_ids: BTreeSet<&str> = [
        "repaired-limit-priority-scalars",
        "unchanged-unit-order",
        "repaired-full-report",
        "recount-tie-break",
        "byte-cap-before-recount",
    ]
    .into_iter()
    .collect();

    let root = fixture();
    let cases = jcs_list(&root, "limit_cases");
    let mut covered = BTreeSet::new();

    for case_val in cases {
        let case = case_val.as_object().unwrap();
        let id = jcs_str(case, "id");
        assert!(covered.insert(id), "duplicate limit_case id {id}");

        let input = hex_bytes(jcs_str(case, "input_hex"));
        let policy = jcs_field(case, "policy").as_object().unwrap();
        let built = build_policy(policy).unwrap();
        let expected = jcs_field(case, "expected").as_object().unwrap();

        let admission = admit(&built, &input);
        assert_refusal(&admission, &input, expected, id);

        // A native string gives the same refusal as its UTF-8 bytes.
        let text = std::str::from_utf8(&input).unwrap();
        assert_eq!(
            built.admit(Input::str(text), &OPTIONS).unwrap(),
            admission,
            "{id}"
        );
    }

    assert_eq!(covered, expected_ids);
}
