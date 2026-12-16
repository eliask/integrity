#![allow(clippy::panic, clippy::unwrap_used, clippy::cast_possible_truncation)]

use text_policy::{
    Action, Attribution, DecidingTarget, Edition, LimitBounds, Options, Outcome, PackId, PackSet,
    Policy, PolicyBuilder, PresetId, RefusalClass, Repertoire, ReportOptions, RuleId, Unit,
};
use text_policy_debugger::generated_catalogue::{
    CATALOGUE_FIELD_DOCS, CATALOGUE_PACK_DOCS, CATALOGUE_RULE_DOCS, ExampleDoc,
};

fn verify_example(ctx: &str, policy: &Policy, ex: &ExampleDoc) {
    let eval = policy
        .evaluate_with_options(
            ex.text.as_bytes(),
            Options::for_max_input(ex.text.len() as u64),
            &ReportOptions::default(),
        )
        .unwrap_or_else(|err| panic!("{ctx}/{}: {err}", ex.id));
    let outcome = eval.outcome();

    match ex.expect_verdict {
        "pass" => match outcome {
            Outcome::Pass(acc) => {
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
            other @ Outcome::Refuse(_) => panic!("{ctx}/{}: expected Pass, got {other:?}", ex.id),
        },
        "refuse" => match outcome {
            Outcome::Refuse(refused) => {
                let ref_tuple = refused.deciding_refusal();
                let want_cls = ex.expect_refusal.unwrap_or("rule");
                match want_cls {
                    "rule" => {
                        assert_eq!(ref_tuple.class(), RefusalClass::Rule, "{ctx}/{}", ex.id);
                        let want_rule = ex
                            .expect_rule
                            .unwrap_or_else(|| panic!("{ctx}/{}: missing expect_rule", ex.id));
                        if want_rule == "repertoire@1" {
                            assert_eq!(
                                *ref_tuple.target(),
                                DecidingTarget::Repertoire,
                                "{ctx}/{}: expected Repertoire refusal",
                                ex.id
                            );
                        } else {
                            let expected_id: RuleId = want_rule.parse().unwrap();
                            assert_eq!(
                                *ref_tuple.target(),
                                DecidingTarget::Rule(expected_id),
                                "{ctx}/{}: expected rule {want_rule}",
                                ex.id
                            );
                        }
                    }
                    "min-limit-not-met" => {
                        assert_eq!(
                            ref_tuple.class(),
                            RefusalClass::MinLimitNotMet,
                            "{ctx}/{}",
                            ex.id
                        );
                    }
                    "max-limit-exceeded" => {
                        assert_eq!(
                            ref_tuple.class(),
                            RefusalClass::MaxLimitExceeded,
                            "{ctx}/{}",
                            ex.id
                        );
                    }
                    other => panic!("{ctx}/{}: unsupported expect_refusal {other}", ex.id),
                }

                if let Some([want_start, want_end]) = ex.expect_span {
                    let span = match refused.attribution() {
                        Attribution::Exact(s) | Attribution::Covering(s) => *s,
                        Attribution::Disjoint(set) => set.covering_span(),
                        other => panic!("{ctx}/{}: unexpected attribution {other:?}", ex.id),
                    };
                    assert_eq!(
                        [span.start() as usize, span.end() as usize],
                        [want_start, want_end],
                        "{ctx}/{}: original span mismatch",
                        ex.id
                    );
                }
            }
            other @ Outcome::Pass(_) => panic!("{ctx}/{}: expected Refuse, got {other:?}", ex.id),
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
