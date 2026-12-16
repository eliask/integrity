#![allow(clippy::panic, clippy::unwrap_used, clippy::cast_possible_truncation)]

use text_policy::{
    Attribution, Budget, DecidingTarget, Edition, FieldId, IngressConfig, Limits, Outcome, PackId,
    PolicyBuilder, Profile, RefusalClass, Repertoire, ReportOptions, RuleId, Unit,
};
use text_policy_debugger::generated_catalogue::{
    CATALOGUE_FIELD_DOCS, CATALOGUE_PACK_DOCS, CATALOGUE_RULE_DOCS, ExampleDoc,
};

fn verify_example(ctx: &str, profile: &Profile, ex: &ExampleDoc) {
    let eval = profile.evaluate_with_options(
        ex.text.as_bytes(),
        Budget::for_max_input(ex.text.len() as u64),
        &ReportOptions::default(),
    );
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
            other => panic!("{ctx}/{}: expected Pass, got {other:?}", ex.id),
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
            other => panic!("{ctx}/{}: expected Refuse, got {other:?}", ex.id),
        },
        other => panic!("{ctx}/{}: unknown expect_verdict {other}", ex.id),
    }
}

#[test]
fn catalogue_field_examples_match_engine() {
    for field_doc in CATALOGUE_FIELD_DOCS {
        let field_id: FieldId = field_doc.id.parse().unwrap();
        let profile = Profile::from_field(
            Edition::U18_0_2026,
            field_id,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        for ex in field_doc.examples {
            verify_example(&format!("field:{}", field_doc.id), &profile, ex);
        }
    }
}

#[test]
fn catalogue_pack_examples_match_engine() {
    for pack_doc in CATALOGUE_PACK_DOCS {
        let pack_id: PackId = pack_doc.id.parse().unwrap();
        let profile = PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .allow(pack_id)
            .compile()
            .unwrap();
        for ex in pack_doc.examples {
            verify_example(&format!("pack:{}", pack_doc.id), &profile, ex);
        }
    }
}

#[test]
fn catalogue_rule_examples_match_engine() {
    for rule_doc in CATALOGUE_RULE_DOCS {
        let rule_id: RuleId = rule_doc.id.parse().unwrap();
        for ex in rule_doc.examples {
            let mut builder = PolicyBuilder::new()
                .edition(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted());
            let action = ex.action.unwrap_or(
                if ex.expect_verdict == "refuse" && ex.expect_refusal == Some("rule") {
                    "reject"
                } else if rule_id.descriptor().is_repairable() && ex.action == Some("repair") {
                    "repair"
                } else {
                    "reject"
                },
            );
            builder = match action {
                "repair" => builder.repair(rule_id),
                _ => builder.reject(rule_id),
            };
            for extra in ex.extra_repairs {
                let extra_id: RuleId = extra.parse().unwrap();
                builder = builder.repair(extra_id);
            }
            if let Some(min_b) = ex.min_bytes {
                builder = builder.min_limit(Unit::Bytes, min_b);
            }
            let profile = builder.compile().unwrap();
            verify_example(&format!("rule:{}", rule_doc.id), &profile, ex);
        }
    }
}
