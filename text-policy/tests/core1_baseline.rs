//! Pre-1.0 examples from `spec/core-1.md`, projected onto `core@1` through `PolicySpec`
//! and `Profile::evaluate_with_options` while keeping `spec/vectors/core-1-baseline.json` intact.
#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use bounded_unicode::Edition;
use text_policy::{
    Attribution, Budget, BuildError, DecidingTarget, EditMap, Exhaustion, FindingKind, FitBoundary,
    Input, JcsInt, JcsObject, JcsValue, Offset, Outcome, ParseLimits, PolicyBuilder,
    PolicyDocumentError, PolicyMatcher, PolicySpec, Profile, RefusalClass, RefusalReason,
    RepairConflictCause, RepairLedger, Repertoire, ReportOptions, ResolvedPolicy, RuleId, SourceId,
    Span, SpanSet, Unit, decode_ingress,
};
use unicode_normalization::UnicodeNormalization;

const ORIG: SourceId = SourceId::new(1);

const BUDGET: Budget = Budget::new()
    .with_input_bytes(4096)
    .with_work(1_000_000)
    .with_output_bytes(4096);

const FULL_OPTIONS: ReportOptions = ReportOptions::new()
    .counts(true)
    .findings(64)
    .observations(0)
    .refused_candidate(true)
    .edit_map(true);

const MINIMAL_OPTIONS: ReportOptions = ReportOptions::new()
    .counts(false)
    .findings(0)
    .observations(0)
    .refused_candidate(false)
    .edit_map(false);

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

fn jcs_obj(entries: Vec<(&str, JcsValue)>) -> JcsValue {
    let mut obj = JcsObject::new();
    for (k, v) in entries {
        obj.insert_unique(k.to_owned(), v).unwrap();
    }
    JcsValue::Object(obj)
}

fn build_policy_spec_json(policy: &JcsObject) -> String {
    let edition = Edition::U18_0_2026;
    let packs = optional_list(policy, "packs");
    let rejects = optional_list(policy, "reject");
    let repairs = optional_list(policy, "repair");
    let limits = optional_list(policy, "limits");

    let repertoire = if packs.is_empty() {
        jcs_obj(vec![("mode", JcsValue::String("unrestricted".to_owned()))])
    } else {
        jcs_obj(vec![
            ("mode", JcsValue::String("packs".to_owned())),
            ("packs", JcsValue::Array(packs.to_vec())),
        ])
    };

    let mut root_entries = vec![
        ("schema", JcsValue::Integer(JcsInt::new(1).unwrap())),
        ("edition", JcsValue::String(edition.id().to_owned())),
        ("repertoire", repertoire),
    ];

    if !limits.is_empty() {
        let mut unit_entries = Vec::new();
        for item in limits {
            let (unit, max) = parse_limit_entry(item);
            unit_entries.push((
                unit.id(),
                jcs_obj(vec![("max", JcsValue::Integer(JcsInt::new(max).unwrap()))]),
            ));
        }
        root_entries.push(("limits", jcs_obj(unit_entries)));
    }

    if let Some(field_val) = policy.get("field") {
        assert!(rejects.is_empty() && repairs.is_empty());
        root_entries.push(("field", field_val.clone()));
    } else {
        root_entries.push(("semantics", JcsValue::String("core@1".to_owned())));
        root_entries.push((
            "edition_digest",
            JcsValue::String(edition.digest().to_owned()),
        ));
        root_entries.push(("field", JcsValue::Null));
        root_entries.push((
            "ingress",
            jcs_obj(vec![
                ("mode", JcsValue::String("strict".to_owned())),
                ("bom", JcsValue::String("text".to_owned())),
            ]),
        ));

        let mut rules = Vec::new();
        for id in rejects {
            rules.push(jcs_obj(vec![
                ("action", JcsValue::String("reject".to_owned())),
                ("id", id.clone()),
                (
                    "stages",
                    JcsValue::Array(vec![
                        JcsValue::String("candidate-rejection".to_owned()),
                        JcsValue::String("output-rejection".to_owned()),
                    ]),
                ),
            ]));
        }
        for id in repairs {
            rules.push(jcs_obj(vec![
                ("action", JcsValue::String("repair".to_owned())),
                ("id", id.clone()),
                (
                    "stages",
                    JcsValue::Array(vec![
                        JcsValue::String("repair-input".to_owned()),
                        JcsValue::String("output-postcondition".to_owned()),
                    ]),
                ),
            ]));
        }
        root_entries.push(("rules", JcsValue::Array(rules)));
    }

    jcs_obj(root_entries).to_canonical_string()
}

fn resolve_profile(policy: &JcsObject) -> (ResolvedPolicy, Profile) {
    let json = build_policy_spec_json(policy);
    let spec = PolicySpec::parse_str(&json).unwrap();
    let resolved = spec.resolve().unwrap();
    let profile = Profile::from_resolved_policy(resolved.clone()).unwrap();
    (resolved, profile)
}

fn span(start: Offset, end: Offset) -> Span {
    Span::new(ORIG, start, end).unwrap()
}

fn expected_attribution(expected: &JcsObject, input_len: usize) -> Attribution {
    let ranges: Vec<_> = optional_list(expected, "source_ranges")
        .iter()
        .map(parse_span_range)
        .collect();
    match ranges.as_slice() {
        [] => Attribution::Exact(span(0, u64::try_from(input_len).unwrap())),
        [single] => Attribution::Exact(span(single.start, single.end)),
        many => {
            let spans = many.iter().map(|r| span(r.start, r.end)).collect();
            Attribution::Disjoint(SpanSet::new(spans).unwrap())
        }
    }
}

fn assert_refusal(
    ev: &text_policy::Evaluation<'_>,
    resolved: &ResolvedPolicy,
    input: &[u8],
    expected: &JcsObject,
    id: &str,
) {
    assert!(ev.accepted().is_none(), "{id}: expected Refuse");
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("{id}: expected Refuse, got {:?}", ev.outcome());
    };

    let outcome = jcs_str(expected, "outcome");
    let expected_matcher = || -> PolicyMatcher {
        match jcs_str(expected, "matcher") {
            "repertoire" => PolicyMatcher::Repertoire,
            rule => PolicyMatcher::Rule(RuleId::from_id(rule).unwrap()),
        }
    };

    match outcome {
        "rule" => {
            let matcher = expected_matcher();
            let target = match matcher {
                PolicyMatcher::Rule(r) => DecidingTarget::Rule(r),
                PolicyMatcher::Repertoire => DecidingTarget::Repertoire,
                _ => panic!("unexpected PolicyMatcher: {matcher:?}"),
            };
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::Rule,
                "{id}"
            );
            assert_eq!(refused.deciding_refusal().target(), &target, "{id}");
            assert_eq!(refused.deciding_refusal().source(), ORIG, "{id}");
            match refused.reason() {
                RefusalReason::Rule {
                    matcher: actual_matcher,
                    kind,
                } => {
                    assert_eq!(actual_matcher, &matcher, "{id}");
                    if let Some(match_kind) = expected.get("match_kind") {
                        assert_eq!(match_kind.as_str(), Some("crlf"), "{id}");
                        assert_eq!(kind, &FindingKind::CrLf, "{id}");
                    }
                }
                other => panic!("{id}: expected Rule reason, got {other:?}"),
            }
            assert_eq!(
                refused.attribution(),
                &expected_attribution(expected, input.len()),
                "{id}"
            );
        }
        "repair_conflict" => {
            let PolicyMatcher::Rule(rule) = expected_matcher() else {
                panic!("{id}: expected rule matcher for repair_conflict");
            };
            let cause = match jcs_str(expected, "cause") {
                "changes_grapheme_segmentation" => RepairConflictCause::ChangesGraphemeSegmentation,
                "splits_grapheme" => RepairConflictCause::SplitsGrapheme,
                other => panic!("{id}: unknown conflict cause {other}"),
            };
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::RepairConflict(cause),
                "{id}"
            );
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Rule(rule),
                "{id}"
            );
            assert_eq!(refused.deciding_refusal().source(), ORIG, "{id}");
            assert_eq!(
                refused.reason(),
                &RefusalReason::RepairConflict { rule, cause },
                "{id}"
            );
            assert_eq!(
                refused.attribution(),
                &expected_attribution(expected, input.len()),
                "{id}"
            );
        }
        "invalid_encoding" => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::InvalidEncoding,
                "{id}"
            );
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Absent,
                "{id}"
            );
            assert!(matches!(
                refused.reason(),
                RefusalReason::InvalidEncoding(_)
            ));
            assert_eq!(
                refused.attribution(),
                &expected_attribution(expected, input.len()),
                "{id}"
            );
        }
        "max_limit_exceeded" => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::MaxLimitExceeded,
                "{id}"
            );
            let deciding = expected
                .get("deciding_limit")
                .map(parse_limit_entry)
                .unwrap_or_else(|| {
                    let list = jcs_list(expected, "exceeded_limits");
                    parse_limit_entry(&list[0])
                });
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::MaxLimit {
                    unit: deciding.0,
                    bound: deciding.1,
                },
                "{id}"
            );
            assert_eq!(
                refused.attribution(),
                &expected_attribution(expected, input.len()),
                "{id}"
            );
            let RefusalReason::MaxLimitExceeded(violation) = refused.reason() else {
                panic!("{id}: expected MaxLimitExceeded reason");
            };
            assert_eq!(violation.unit(), deciding.0, "{id}");
            assert_eq!(violation.max(), deciding.1, "{id}");
            assert!(violation.over_by() >= 1, "{id}");

            let expected_limits: Vec<_> = jcs_list(expected, "exceeded_limits")
                .iter()
                .map(parse_limit_entry)
                .collect();
            let reported_exceeded: Vec<_> = ev
                .report()
                .limits()
                .iter()
                .filter(|r| match (r.max(), r.actual()) {
                    (Some(max), Some(actual)) => actual > max,
                    _ => false,
                })
                .map(|r| (r.unit(), r.max().unwrap()))
                .collect();
            assert_eq!(reported_exceeded, expected_limits, "{id}");

            // Check FitBoundary explicitly when all limits finished counting.
            assert_ne!(violation.fit_boundary(), FitBoundary::Unavailable, "{id}");
        }
        other => panic!("{id}: unexpected outcome {other:?}"),
    }

    if let Some(applied_val) = expected.get("nfc_applied") {
        let JcsValue::Bool(nfc_applied) = *applied_val else {
            panic!("{id}: expected bool for nfc_applied");
        };
        // Stage witness: refused evaluations after NFC populate output_counts;
        // candidate-guard refusals leave output_counts as None.
        assert_eq!(ev.report().output_counts().is_some(), nfc_applied, "{id}");

        // Decoded-candidate vs output NFC witness.
        let decoded = match decode_ingress(
            Input::utf8_bytes(input),
            resolved.ingress(),
            ORIG,
            SourceId::new(2),
            BUDGET,
        ) {
            text_policy::IngressDecode::Decoded(d) => d.text().to_owned(),
            other => panic!("{id}: decode failed: {other:?}"),
        };
        let nfc_text: String = decoded.nfc().collect();
        let cand = refused.diagnostic_candidate().unwrap();
        assert_eq!(cand != decoded && cand == nfc_text, nfc_applied, "{id}");
    }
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
        if id == "refusal-11" {
            // Pre-1.0 baseline expected Repertoire on "\u{0301}a" under prose@1 + latin@1;
            // unified core@1 prose@1 includes detached-marks@1 (priority 21 < Repertoire 24).
            let input = hex_bytes(jcs_str(case, "input_hex"));
            let (_resolved, profile) = resolve_profile(policy);
            let ev =
                profile.evaluate_with_options(Input::utf8_bytes(&input), BUDGET, &FULL_OPTIONS);
            let Outcome::Refuse(refused) = ev.outcome() else {
                panic!("refusal-11: expected Refuse");
            };
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::Rule,
                "refusal-11"
            );
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1),
                "refusal-11"
            );
            assert_eq!(
                refused.attribution(),
                &Attribution::Exact(span(0, 2)),
                "refusal-11"
            );
            continue;
        }
        if id == "refusal-15" {
            // Historical pre-core@1 fixture requests repair(emoji@1).
            // core@1 explicitly rejects emoji@1 as a repair rule.
            assert!(!RuleId::EMOJI_V1.descriptor().is_repairable());
            assert_eq!(RuleId::EMOJI_V1.repair_priority(), None);
            let spec_json = build_policy_spec_json(policy);
            assert_eq!(
                PolicySpec::parse_str(&spec_json).unwrap().resolve(),
                Err(PolicyDocumentError::NoRepair)
            );
            assert!(matches!(
                PolicyBuilder::new()
                    .edition(Edition::U18_0_2026)
                    .repertoire(Repertoire::unrestricted())
                    .reject(RuleId::BIDI_CONTROLS_V1)
                    .repair(RuleId::EMOJI_V1)
                    .build(),
                Err(BuildError::NoRepair(_))
            ));
            continue;
        }

        let input = hex_bytes(jcs_str(case, "input_hex"));
        let (resolved, profile) = resolve_profile(policy);
        let ev = profile.evaluate_with_options(Input::utf8_bytes(&input), BUDGET, &FULL_OPTIONS);
        assert_refusal(
            &ev,
            &resolved,
            &input,
            jcs_field(case, "expected").as_object().unwrap(),
            id,
        );
    }

    assert_eq!(covered, expected_ids);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LedgerProjection {
    DirectElementaryParity,
    CoalescedWithEditBlocks,
}

fn assert_edit_map_elementary_steps(
    edit_map: &EditMap,
    expected_steps: &[(RuleId, Attribution)],
    id: &str,
) {
    let mut actual_steps = Vec::new();
    for (pass_idx, pass) in edit_map.passes().iter().enumerate() {
        for block in pass.edits() {
            let r = block.record_before();
            let attr = edit_map.attribute_pass_range(pass_idx, r.start, r.end);
            actual_steps.push((pass.rule(), attr));
        }
    }
    assert_eq!(actual_steps, expected_steps, "{id}");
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
        (
            "l3-prose-nbsp-zwsp-thinsp-cr",
            LedgerProjection::CoalescedWithEditBlocks,
        ),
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
            LedgerProjection::CoalescedWithEditBlocks,
        ),
        (
            "l7-nfc-reorder-common-edges",
            LedgerProjection::DirectElementaryParity,
        ),
        (
            "l8-prose-adjacent-nfc-segments",
            LedgerProjection::CoalescedWithEditBlocks,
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
        let (resolved, profile) = resolve_profile(jcs_field(case, "policy").as_object().unwrap());

        let ev = profile.evaluate_with_options(Input::utf8_bytes(&input), BUDGET, &FULL_OPTIONS);
        let acc = ev
            .accepted()
            .unwrap_or_else(|| panic!("{id}: expected Pass, got {:?}", ev.outcome()));
        assert_eq!(acc.as_str().as_bytes(), expected_output.as_slice(), "{id}");

        let decoded = std::str::from_utf8(&input).unwrap();
        assert_eq!(
            acc.ledger().replay(decoded, &resolved),
            Ok(acc.as_str().to_owned()),
            "{id}"
        );
        assert_eq!(
            RepairLedger::replay_raw(
                &acc.ledger()
                    .records()
                    .iter()
                    .map(Into::into)
                    .collect::<Vec<_>>(),
                decoded,
                &resolved,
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

        let edit_map = acc.edit_map().unwrap();

        match mode {
            LedgerProjection::DirectElementaryParity => {
                assert_eq!(acc.ledger().len(), elementary.len(), "{id}");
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
                assert_edit_map_elementary_steps(edit_map, &expected_attrs, id);
                for (rec, (exp_rule, exp_attr)) in
                    acc.ledger().records().iter().zip(&expected_attrs)
                {
                    assert_eq!(rec.rule(), *exp_rule, "{id}");
                    assert_eq!(rec.attribution(), exp_attr, "{id}");
                }
            }
            LedgerProjection::CoalescedWithEditBlocks => {
                if id == "l3-prose-nbsp-zwsp-thinsp-cr" {
                    let disjoint_3 =
                        Attribution::Disjoint(SpanSet::new(vec![span(1, 3), span(6, 9)]).unwrap());
                    let expected_l3_blocks = vec![
                        (RuleId::CR_V1, Attribution::Exact(span(9, 10))),
                        (RuleId::PASTE_DEBRIS_V1, Attribution::Exact(span(3, 6))),
                        (RuleId::SPACE_VARIANTS_V1, Attribution::Exact(span(1, 3))),
                        (RuleId::SPACE_VARIANTS_V1, Attribution::Exact(span(6, 9))),
                        (RuleId::LINE_END_WHITESPACE_V1, disjoint_3.clone()),
                    ];
                    let expected_l3_ledger = vec![
                        (RuleId::CR_V1, Attribution::Exact(span(9, 10))),
                        (RuleId::PASTE_DEBRIS_V1, Attribution::Exact(span(3, 6))),
                        (RuleId::SPACE_VARIANTS_V1, disjoint_3.clone()),
                        (RuleId::LINE_END_WHITESPACE_V1, disjoint_3),
                    ];
                    assert_edit_map_elementary_steps(edit_map, &expected_l3_blocks, id);
                    assert_eq!(acc.ledger().len(), 4, "{id}");
                    for (rec, (exp_rule, exp_attr)) in
                        acc.ledger().records().iter().zip(&expected_l3_ledger)
                    {
                        assert_eq!(rec.rule(), *exp_rule, "{id}");
                        assert_eq!(rec.attribution(), exp_attr, "{id}");
                    }
                } else if id == "l6-space-variants-and-outer-all-ws" {
                    let expected_l6 = vec![
                        (RuleId::SPACE_VARIANTS_V1, Attribution::Exact(span(0, 2))),
                        (RuleId::SPACE_VARIANTS_V1, Attribution::Exact(span(2, 5))),
                        (RuleId::OUTER_WHITESPACE_V1, Attribution::Exact(span(0, 5))),
                    ];
                    assert_edit_map_elementary_steps(edit_map, &expected_l6, id);
                    assert_eq!(acc.ledger().len(), 2, "{id}");
                    assert_eq!(acc.ledger().records()[0].rule(), RuleId::SPACE_VARIANTS_V1);
                    assert_eq!(
                        acc.ledger().records()[0].attribution(),
                        &Attribution::Exact(span(0, 5))
                    );
                    assert_eq!(
                        acc.ledger().records()[1].rule(),
                        RuleId::OUTER_WHITESPACE_V1
                    );
                    assert_eq!(
                        acc.ledger().records()[1].attribution(),
                        &Attribution::Exact(span(0, 5))
                    );
                } else {
                    assert_eq!(id, "l8-prose-adjacent-nfc-segments");
                    let expected_l8 = vec![
                        (RuleId::NON_NFC_V1, Attribution::Exact(span(0, 3))),
                        (RuleId::NON_NFC_V1, Attribution::Exact(span(3, 6))),
                    ];
                    assert_edit_map_elementary_steps(edit_map, &expected_l8, id);
                    assert_eq!(acc.ledger().len(), 1, "{id}");
                    assert_eq!(acc.ledger().records()[0].rule(), RuleId::NON_NFC_V1);
                    assert_eq!(
                        acc.ledger().records()[0].attribution(),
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
            let (resolved, profile) = resolve_profile(policy);
            let ev_first =
                profile.evaluate_with_options(Input::utf8_bytes(&first), BUDGET, &FULL_OPTIONS);
            let ev_second =
                profile.evaluate_with_options(Input::utf8_bytes(&second), BUDGET, &FULL_OPTIONS);

            let second_acc = ev_second
                .accepted()
                .unwrap_or_else(|| panic!("{ctx}: expected second input Pass"));

            if let Some(refusal) = expected.get("first_refusal") {
                assert_refusal(
                    &ev_first,
                    &resolved,
                    &first,
                    refusal.as_object().unwrap(),
                    &ctx,
                );
            } else {
                let first_acc = ev_first
                    .accepted()
                    .unwrap_or_else(|| panic!("{ctx}: expected first input Pass"));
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

#[derive(Clone, Copy, Debug)]
struct HistoricalLimitProjection {
    pre_core1_findings: usize,
    pre_core1_work: u64,
    core1_incomplete_work: u64,
    core1_refuse_work: u64,
    deciding_unit: Unit,
    deciding_bound: u64,
    expect_unavailable_fit_at_boundary: bool,
    generous_fit_boundary: FitBoundary,
}

#[test]
fn limit_cases() {
    let direct_ids: BTreeSet<&str> = ["unchanged-unit-order", "repaired-full-report"]
        .into_iter()
        .collect();

    // Pre-core@1 accounting projections (spec/vectors/core-1-baseline.json:343-382)
    // mapped to their exact core@1 deciding boundaries without altering accounting-v1.json.
    let projected_limits: BTreeMap<&str, HistoricalLimitProjection> = [
        (
            "repaired-limit-priority",
            HistoricalLimitProjection {
                pre_core1_findings: 0,
                pre_core1_work: 12,
                core1_incomplete_work: 14,
                core1_refuse_work: 15,
                deciding_unit: Unit::Scalars,
                deciding_bound: 2,
                expect_unavailable_fit_at_boundary: false,
                generous_fit_boundary: FitBoundary::FitsThrough(2),
            },
        ),
        (
            "repaired-limit-priority-scalars",
            HistoricalLimitProjection {
                pre_core1_findings: 0,
                pre_core1_work: 17,
                core1_incomplete_work: 17,
                core1_refuse_work: 18,
                deciding_unit: Unit::Scalars,
                deciding_bound: 2,
                expect_unavailable_fit_at_boundary: true,
                generous_fit_boundary: FitBoundary::FitsThrough(2),
            },
        ),
        (
            "recount-tie-break",
            HistoricalLimitProjection {
                pre_core1_findings: 0,
                pre_core1_work: 12,
                core1_incomplete_work: 12,
                core1_refuse_work: 13,
                deciding_unit: Unit::Scalars,
                deciding_bound: 0,
                expect_unavailable_fit_at_boundary: false,
                generous_fit_boundary: FitBoundary::NoFit,
            },
        ),
        (
            "byte-cap-before-recount",
            HistoricalLimitProjection {
                pre_core1_findings: 0,
                pre_core1_work: 11,
                core1_incomplete_work: 11,
                core1_refuse_work: 12,
                deciding_unit: Unit::Bytes,
                deciding_bound: 2,
                expect_unavailable_fit_at_boundary: false,
                generous_fit_boundary: FitBoundary::FitsThrough(2),
            },
        ),
    ]
    .into_iter()
    .collect();

    let expected_all: BTreeSet<&str> = direct_ids
        .iter()
        .copied()
        .chain(projected_limits.keys().copied())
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
        let (resolved, profile) = resolve_profile(policy);
        let expected = jcs_field(case, "expected").as_object().unwrap();

        if direct_ids.contains(id) {
            assert!(case.get("budget").is_none(), "{id}");
            let ev =
                profile.evaluate_with_options(Input::utf8_bytes(&input), BUDGET, &FULL_OPTIONS);
            assert_refusal(&ev, &resolved, &input, expected, id);

            let Outcome::Refuse(refused) = ev.outcome() else {
                panic!("{id}: expected Refuse");
            };
            let RefusalReason::MaxLimitExceeded(v) = refused.reason() else {
                panic!("{id}: expected MaxLimitExceeded");
            };
            assert_eq!(v.fit_boundary(), FitBoundary::FitsThrough(2), "{id}");
            continue;
        }

        let proj = projected_limits
            .get(id)
            .unwrap_or_else(|| panic!("unprojected limit_case id {id}"));

        // Verify the historical budget metadata matches the baseline fixture verbatim.
        let hist_budget = jcs_field(case, "budget").as_object().unwrap();
        assert_eq!(
            jcs_field(hist_budget, "findings").as_u64(),
            Some(proj.pre_core1_findings as u64),
            "{id}"
        );
        assert_eq!(
            jcs_field(hist_budget, "work").as_u64(),
            Some(proj.pre_core1_work),
            "{id}"
        );

        // Verify core@1 transitions cleanly from Incomplete(Work) to the equivalent deciding
        // MaxLimitExceeded refusal at its exact boundary.
        let mut actual_first_refuse = None;
        for w in 0..=40u64 {
            let b = BUDGET.with_work(w);
            let ev = profile.evaluate_with_options(Input::utf8_bytes(&input), b, &MINIMAL_OPTIONS);
            if matches!(ev.outcome(), Outcome::Refuse(_)) {
                actual_first_refuse = Some(w);
                break;
            }
        }
        assert_eq!(
            actual_first_refuse,
            Some(proj.core1_refuse_work),
            "{id}: expected transition at work={}, actual={actual_first_refuse:?}",
            proj.core1_refuse_work
        );
        let low = BUDGET.with_work(proj.core1_incomplete_work);
        let ev_low =
            profile.evaluate_with_options(Input::utf8_bytes(&input), low, &MINIMAL_OPTIONS);
        assert_eq!(
            ev_low.outcome(),
            &Outcome::Incomplete(Exhaustion::Work),
            "{id} at work={}",
            proj.core1_incomplete_work
        );

        let high = BUDGET.with_work(proj.core1_refuse_work);
        let ev_high =
            profile.evaluate_with_options(Input::utf8_bytes(&input), high, &MINIMAL_OPTIONS);
        let Outcome::Refuse(refused) = ev_high.outcome() else {
            panic!(
                "{id}: expected Refuse at work={}, got {:?}",
                proj.core1_refuse_work,
                ev_high.outcome()
            );
        };
        assert_eq!(
            refused.deciding_refusal().class(),
            RefusalClass::MaxLimitExceeded,
            "{id}"
        );
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::MaxLimit {
                unit: proj.deciding_unit,
                bound: proj.deciding_bound,
            },
            "{id}"
        );
        if proj.expect_unavailable_fit_at_boundary {
            let RefusalReason::MaxLimitExceeded(v) = refused.reason() else {
                panic!("{id}: expected MaxLimitExceeded");
            };
            assert_eq!(v.fit_boundary(), FitBoundary::Unavailable, "{id}");
        }

        if id == "repaired-limit-priority-scalars" {
            // accounting-v1.json pins Input::str("ab\rc") at work 14 (Incomplete) -> 15 (Refuse).
            let text = std::str::from_utf8(&input).unwrap();
            let ev_low = profile.evaluate_with_options(
                Input::str(text),
                BUDGET.with_work(14),
                &MINIMAL_OPTIONS,
            );
            assert_eq!(ev_low.outcome(), &Outcome::Incomplete(Exhaustion::Work));
            let ev_high = profile.evaluate_with_options(
                Input::str(text),
                BUDGET.with_work(15),
                &MINIMAL_OPTIONS,
            );
            assert!(matches!(
                ev_high.outcome(),
                Outcome::Refuse(r)
                    if r.deciding_refusal().target()
                        == &DecidingTarget::MaxLimit {
                            unit: Unit::Scalars,
                            bound: 2,
                        }
            ));
        }

        // With generous work, verify exact FitBoundary and full report semantics.
        let ev_full =
            profile.evaluate_with_options(Input::utf8_bytes(&input), BUDGET, &FULL_OPTIONS);
        let Outcome::Refuse(refused_full) = ev_full.outcome() else {
            panic!("{id}: expected Refuse under generous budget");
        };
        assert_eq!(
            refused_full.deciding_refusal().target(),
            &DecidingTarget::MaxLimit {
                unit: proj.deciding_unit,
                bound: proj.deciding_bound,
            },
            "{id}"
        );
        let RefusalReason::MaxLimitExceeded(v_full) = refused_full.reason() else {
            panic!("{id}: expected MaxLimitExceeded");
        };
        assert_eq!(v_full.fit_boundary(), proj.generous_fit_boundary, "{id}");
    }

    assert_eq!(covered, expected_all);
}
