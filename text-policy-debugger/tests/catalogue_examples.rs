#![allow(clippy::panic, clippy::unwrap_used, clippy::cast_possible_truncation)]

use text_policy::{
    Action, Admission, Direction, Edition, LimitBounds, Location, Options, PackId, PackSet, Policy,
    PolicyBuilder, PresetId, Reason, Repertoire, RuleId, Unit,
};
use text_policy_debugger::generated_catalogue::{
    CATALOGUE_FIELD_DOCS, CATALOGUE_PACK_DOCS, CATALOGUE_RULE_DOCS, ExampleDoc,
};

/// Whether `reason` is the refusal the example expects: a match of its rule or of the
/// repertoire, or its length limit.
fn is_expected(ctx: &str, ex: &ExampleDoc, reason: &Reason) -> bool {
    match ex.expect_refusal.unwrap_or("rule") {
        "rule" => {
            let want_rule = ex
                .expect_rule
                .unwrap_or_else(|| panic!("{ctx}/{}: missing expect_rule", ex.id));
            if want_rule == "repertoire@1" {
                matches!(reason, Reason::OutsideRepertoire { .. })
            } else {
                let expected_id: RuleId = want_rule.parse().unwrap();
                matches!(reason, Reason::Rule { id, .. } if *id == expected_id)
            }
        }
        "min-limit-not-met" => matches!(
            reason,
            Reason::Limit {
                direction: Direction::Min,
                ..
            }
        ),
        "max-limit-exceeded" => matches!(
            reason,
            Reason::Limit {
                direction: Direction::Max,
                ..
            }
        ),
        other => panic!("{ctx}/{}: unsupported expect_refusal {other}", ex.id),
    }
}

fn verify_example(ctx: &str, policy: &Policy, ex: &ExampleDoc) {
    let admission = policy
        .admit(
            ex.text.as_bytes(),
            &Options::for_max_input(ex.text.len() as u64),
        )
        .unwrap_or_else(|err| panic!("{ctx}/{}: {err}", ex.id));

    match ex.expect_verdict {
        "pass" => match admission {
            Admission::Pass(acc) => {
                let want = ex
                    .expect_accepted
                    .unwrap_or_else(|| panic!("{ctx}/{}: missing expect_accepted", ex.id));
                assert_eq!(
                    acc.as_str(),
                    want,
                    "{ctx}/{}: accepted text mismatch",
                    ex.id
                );
            }
            other @ Admission::Refuse(_) => {
                panic!("{ctx}/{}: expected Pass, got {other:?}", ex.id)
            }
        },
        // A refusal lists every violation at the stage that fails; the example's is among them,
        // at its span when it names one.
        "refuse" => match admission {
            Admission::Refuse(refused) => {
                let expected: Vec<_> = refused
                    .violations()
                    .iter()
                    .filter(|v| is_expected(ctx, ex, v.reason()))
                    .collect();
                assert!(
                    !expected.is_empty(),
                    "{ctx}/{}: no expected violation in {:?}",
                    ex.id,
                    refused.violations()
                );
                if let Some(want) = ex.expect_span {
                    let spans: Vec<[usize; 2]> = expected
                        .iter()
                        .map(|v| match v.location() {
                            Location::Exact(s) | Location::Covering(s) => {
                                [s.start() as usize, s.end() as usize]
                            }
                            Location::Disjoint(set) => {
                                let s = set.covering_span();
                                [s.start() as usize, s.end() as usize]
                            }
                            // A length limit covers the whole field.
                            _ => [0, ex.text.len()],
                        })
                        .collect();
                    assert!(
                        spans.contains(&want),
                        "{ctx}/{}: original span {want:?} not among {spans:?}",
                        ex.id
                    );
                }
            }
            other @ Admission::Pass(_) => {
                panic!("{ctx}/{}: expected Refuse, got {other:?}", ex.id)
            }
        },
        other => panic!("{ctx}/{}: unknown expect_verdict {other}", ex.id),
    }
}

#[test]
fn catalogue_preset_examples_match_engine() {
    for preset_doc in CATALOGUE_FIELD_DOCS {
        let preset = PresetId::from_id(preset_doc.id).unwrap();
        let policy = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        for ex in preset_doc.examples {
            verify_example(&format!("preset:{}", preset_doc.id), &policy, ex);
        }
    }
}

#[test]
fn catalogue_pack_examples_match_engine() {
    for pack_doc in CATALOGUE_PACK_DOCS {
        let pack_id: PackId = pack_doc.id.parse().unwrap();
        let policy = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(PackSet::single(pack_id)))
            .build()
            .unwrap();
        for ex in pack_doc.examples {
            verify_example(&format!("pack:{}", pack_doc.id), &policy, ex);
        }
    }
}

#[test]
fn catalogue_rule_examples_match_engine() {
    for rule_doc in CATALOGUE_RULE_DOCS {
        let rule_id: RuleId = rule_doc.id.parse().unwrap();
        for ex in rule_doc.examples {
            let action = ex.action.unwrap_or(
                if ex.expect_verdict == "refuse" && ex.expect_refusal == Some("rule") {
                    "reject"
                } else if rule_id.descriptor().is_repairable() && ex.action == Some("repair") {
                    "repair"
                } else {
                    "reject"
                },
            );
            let action = match action {
                "repair" => Action::Repair,
                _ => Action::Reject,
            };
            let mut builder = PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(rule_id, action);
            for extra in ex.extra_repairs {
                let extra_id: RuleId = extra.parse().unwrap();
                builder = builder.action(extra_id, Action::Repair);
            }
            if let Some(min_b) = ex.min_bytes {
                builder = builder.limit(
                    Unit::Bytes,
                    LimitBounds {
                        min: Some(min_b),
                        max: None,
                    },
                );
            }
            let policy = builder.build().unwrap();
            verify_example(&format!("rule:{}", rule_doc.id), &policy, ex);
        }
    }
}
