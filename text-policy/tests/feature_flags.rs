#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used)]

use bounded_unicode::Edition;
#[cfg(feature = "edition-u18")]
use text_policy::{
    Budget, Execution, IngressConfig, Input, Limits, Outcome, PackSet, ParseLimits, PolicyMatcher,
    Refusal, RefusalReason, ReportOptions, ResolvedPolicy, Verdict,
};
use text_policy::{
    BuildError, FieldId, Pack, PackId, PolicyBuilder, PolicyDocumentError, PolicySpec, Profile,
    Repertoire, Rule, RuleId,
};
#[cfg(not(feature = "edition-u18"))]
use text_policy::{IngressConfig, Limits};

#[cfg(feature = "edition-u18")]
fn expanded_single_rule_json(rule_id: &str, action: &str, stages: &str) -> String {
    format!(
        r#"{{"edition":"{}","edition_digest":"{}","field":null,"ingress":{{"bom":"text","mode":"strict"}},"repertoire":{{"mode":"unrestricted"}},"rules":[{{"action":"{action}","id":"{rule_id}","stages":{stages}}}],"schema":1,"semantics":"core@1"}}"#,
        Edition::U18_0_2026.id(),
        Edition::U18_0_2026.digest(),
    )
}

#[cfg(feature = "edition-u18")]
fn compact_field_json(field_id: &str, pack_id: &str) -> String {
    format!(
        r#"{{"schema":1,"edition":"{}","field":"{field_id}","repertoire":{{"mode":"packs","packs":["{pack_id}"]}}}}"#,
        Edition::U18_0_2026.id(),
    )
}

#[cfg(feature = "edition-u18")]
fn expanded_pack_json(pack_id: &str) -> String {
    format!(
        r#"{{"edition":"{}","edition_digest":"{}","field":null,"ingress":{{"bom":"text","mode":"strict"}},"repertoire":{{"mode":"packs","packs":["{pack_id}"]}},"rules":[{{"action":"reject","id":"controls@1","stages":["candidate-rejection","output-rejection"]}}],"schema":1,"semantics":"core@1"}}"#,
        Edition::U18_0_2026.id(),
        Edition::U18_0_2026.digest(),
    )
}

#[test]
fn catalogue_identifiers_always_parse_regardless_of_enabled_features() {
    for &rule in RuleId::ALL {
        assert_eq!(rule.as_str().parse::<RuleId>(), Ok(rule));
        assert_eq!(RuleId::from_id(rule.as_str()), Some(rule));
    }
    for &rule in &Rule::ALL {
        assert_eq!(rule.id().parse::<Rule>(), Ok(rule));
    }
    for &pack in PackId::ALL {
        assert_eq!(pack.as_str().parse::<PackId>(), Ok(pack));
        assert_eq!(PackId::from_id(pack.as_str()), Some(pack));
        assert_eq!(pack.as_str().parse::<Pack>(), Ok(pack.as_pack()));
    }
    for &field in FieldId::ALL {
        assert_eq!(field.as_str().parse::<FieldId>(), Ok(field));
        assert_eq!(FieldId::from_id(field.as_str()), Some(field));
    }
    assert!("unknown-rule@1".parse::<RuleId>().is_err());
    assert!("unknown-pack@1".parse::<PackId>().is_err());
    assert!("unknown-field@1".parse::<FieldId>().is_err());
}

#[cfg(not(feature = "edition-u18"))]
#[test]
fn disabled_edition_u18_fails_loudly_across_all_builders_and_loaders() {
    assert!(Edition::SUPPORTED.is_empty());
    assert_eq!(Edition::latest(), None);

    let expected_build = BuildError::FeatureDisabled {
        feature: "edition-u18",
        id: "u18.0.0-e18.0-cldr49-r1",
    };
    let expected_doc = PolicyDocumentError::FeatureDisabled {
        feature: "edition-u18",
        id: "u18.0.0-e18.0-cldr49-r1",
    };

    assert_eq!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .build(),
        Err(expected_build)
    );
    assert_eq!(
        Profile::builder()
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap_err(),
        expected_build
    );
    assert_eq!(
        Profile::field("prose@1", PackId::LATIN_V1).unwrap_err(),
        expected_build
    );
    assert_eq!(
        Profile::from_field(
            FieldId::PROSE_V1,
            Repertoire::packs(PackId::LATIN_V1.into()),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap_err(),
        expected_build
    );
    assert_eq!(Profile::named("x").unwrap_err(), expected_build);

    let u18_compact = r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#;
    assert_eq!(
        PolicySpec::parse_str(u18_compact).unwrap().resolve(),
        Err(expected_doc)
    );
    assert_eq!(
        Profile::from_policy_doc(u18_compact.as_bytes()).unwrap_err(),
        expected_doc
    );

    let other_compact = r#"{"schema":1,"edition":"u19.0.0-e19.0-cldr50-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#;
    assert_eq!(
        PolicySpec::parse_str(other_compact).unwrap().resolve(),
        Err(PolicyDocumentError::UnsupportedEdition)
    );
}

#[cfg(feature = "edition-u18")]
#[test]
fn emoji_data_feature_gating_is_strict_across_all_construction_paths() {
    assert_eq!(
        Edition::U18_0_2026.has_emoji_data(),
        cfg!(feature = "emoji-data")
    );

    let base_resolved = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::CONTROLS_V1)
        .build()
        .unwrap();
    let base_profile = Profile::from_resolved_policy(base_resolved.clone()).unwrap();

    for (rule_id, rule_enum) in [
        (RuleId::INVISIBLES_V1, Rule::Invisibles),
        (RuleId::EMOJI_V1, Rule::Emoji),
    ] {
        let policy_res = PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .reject(rule_id)
            .build();

        let resolved_derived_res = base_resolved.clone().into_builder().reject(rule_id).build();
        let profile_derived_res = base_profile
            .clone()
            .into_builder()
            .reject(rule_enum)
            .build();

        let profile_reject_res = Profile::builder()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .reject(rule_enum)
            .build();

        let expanded_json = expanded_single_rule_json(
            rule_id.as_str(),
            "reject",
            r#"["candidate-rejection","output-rejection"]"#,
        );
        let spec_res = PolicySpec::parse_str(&expanded_json).unwrap().resolve();
        let doc_res = Profile::from_policy_doc(expanded_json.as_bytes());
        let doc_limits_res =
            Profile::from_policy_doc_with_limits(expanded_json.as_bytes(), ParseLimits::default());

        if cfg!(feature = "emoji-data") {
            let built = policy_res.unwrap();
            assert!(Profile::from_resolved_policy(built).is_ok());
            assert!(resolved_derived_res.is_ok());
            assert!(profile_derived_res.is_ok());
            assert!(profile_reject_res.is_ok());
            assert!(spec_res.is_ok());
            assert!(doc_res.is_ok());
            assert!(doc_limits_res.is_ok());
        } else {
            let expected_build = BuildError::FeatureDisabled {
                feature: "emoji-data",
                id: rule_id.as_str(),
            };
            let expected_doc = PolicyDocumentError::FeatureDisabled {
                feature: "emoji-data",
                id: rule_id.as_str(),
            };
            assert_eq!(policy_res, Err(expected_build));
            assert_eq!(resolved_derived_res, Err(expected_build));
            assert_eq!(profile_derived_res.unwrap_err(), expected_build);
            assert_eq!(profile_reject_res.unwrap_err(), expected_build);
            assert_eq!(spec_res, Err(expected_doc));
            assert_eq!(doc_res.unwrap_err(), expected_doc);
            assert_eq!(doc_limits_res.unwrap_err(), expected_doc);
            assert_eq!(
                expected_build.disabled_feature(),
                Some(("emoji-data", rule_id.as_str()))
            );
            assert_eq!(
                expected_doc.disabled_feature(),
                Some(("emoji-data", rule_id.as_str()))
            );
            assert!(expected_build.to_string().contains("emoji-data"));
            assert!(expected_build.to_string().contains(rule_id.as_str()));
            assert!(expected_doc.to_string().contains("emoji-data"));
            assert!(expected_doc.to_string().contains(rule_id.as_str()));
        }
    }

    // Repairing emoji@1 through ProfileBuilder and derived Profile::into_builder also requires emoji-data.
    let repair_emoji = Profile::builder()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .repair(Rule::Emoji)
        .build();
    let derived_repair_emoji = base_profile.into_builder().repair(Rule::Emoji).build();
    if cfg!(feature = "emoji-data") {
        assert!(repair_emoji.is_ok());
        assert!(derived_repair_emoji.is_ok());
    } else {
        let expected = BuildError::FeatureDisabled {
            feature: "emoji-data",
            id: "emoji@1",
        };
        assert_eq!(repair_emoji.unwrap_err(), expected);
        assert_eq!(derived_repair_emoji.unwrap_err(), expected);
    }

    // Unknown rule IDs must stay UnknownId rather than FeatureDisabled.
    let unknown_rule_json = expanded_single_rule_json(
        "nonexistent-rule@1",
        "reject",
        r#"["candidate-rejection","output-rejection"]"#,
    );
    assert_eq!(
        PolicySpec::parse_str(&unknown_rule_json).unwrap().resolve(),
        Err(PolicyDocumentError::UnknownId)
    );
}

#[cfg(feature = "edition-u18")]
#[test]
fn prose_and_label_fields_enforce_invisibles_emoji_data_dependency() {
    // Only exercise when pack-latin is enabled so prose@1 checks invisibles@1 specifically
    // without being shadowed by a disabled pack feature.
    if !cfg!(feature = "pack-latin") {
        return;
    }

    let field_res = Profile::field("prose@1", PackId::LATIN_V1);
    let from_field_res = Profile::from_field(
        FieldId::LABEL_V1,
        Repertoire::packs(PackId::LATIN_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    );
    let resolved_field_res = ResolvedPolicy::field(
        Edition::U18_0_2026,
        FieldId::PROSE_V1,
        Repertoire::packs(PackId::LATIN_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    );
    let builder_res = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .field(FieldId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .build();
    let profile_builder_res = Profile::builder()
        .edition(Edition::U18_0_2026)
        .field(FieldId::LABEL_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .build();
    let compact_json = compact_field_json("prose@1", "latin@1");
    let compact_res = PolicySpec::parse_str(&compact_json).unwrap().resolve();
    let compact_doc_res =
        Profile::from_policy_doc_with_limits(compact_json.as_bytes(), ParseLimits::default());

    if cfg!(feature = "emoji-data") {
        assert!(field_res.is_ok());
        assert!(from_field_res.is_ok());
        assert!(resolved_field_res.is_ok());
        assert!(builder_res.is_ok());
        assert!(profile_builder_res.is_ok());
        assert!(compact_res.is_ok());
        assert!(compact_doc_res.is_ok());
    } else {
        let expected_build = BuildError::FeatureDisabled {
            feature: "emoji-data",
            id: "invisibles@1",
        };
        let expected_doc = PolicyDocumentError::FeatureDisabled {
            feature: "emoji-data",
            id: "invisibles@1",
        };
        assert_eq!(field_res.unwrap_err(), expected_build);
        assert_eq!(from_field_res.unwrap_err(), expected_build);
        assert_eq!(resolved_field_res, Err(expected_build));
        assert_eq!(builder_res, Err(expected_build));
        assert_eq!(profile_builder_res.unwrap_err(), expected_build);
        assert_eq!(compact_res, Err(expected_doc));
        assert_eq!(compact_doc_res.unwrap_err(), expected_doc);
    }
}

#[cfg(feature = "edition-u18")]
#[test]
fn pack_features_are_enforced_without_falling_back_to_unknown_id() {
    let base_resolved = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::CONTROLS_V1)
        .build()
        .unwrap();
    let base_profile = Profile::from_resolved_policy(base_resolved.clone()).unwrap();

    let cases = [
        (PackId::LATIN_V1, cfg!(feature = "pack-latin"), "pack-latin"),
        (
            PackId::GREEK_LIMITED_V1,
            cfg!(feature = "pack-greek"),
            "pack-greek",
        ),
        (
            PackId::CYRILLIC_LIMITED_V1,
            cfg!(feature = "pack-cyrillic"),
            "pack-cyrillic",
        ),
        (
            PackId::CJK_LIMITED_V1,
            cfg!(feature = "pack-cjk"),
            "pack-cjk",
        ),
    ];

    for (pack_id, enabled, feature_name) in cases {
        let packs = PackSet::single(pack_id);
        let policy_res = PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(packs.clone()))
            .reject(RuleId::CONTROLS_V1)
            .build();
        let resolved_derived_res = base_resolved
            .clone()
            .into_builder()
            .repertoire(Repertoire::packs(packs.clone()))
            .build();
        let profile_derived_res = base_profile
            .clone()
            .into_builder()
            .repertoire(Repertoire::packs(packs.clone()))
            .build();
        let profile_res = Profile::builder()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(packs))
            .reject(Rule::Controls)
            .build();
        let expanded_json = expanded_pack_json(pack_id.as_str());
        let spec_res = PolicySpec::parse_str(&expanded_json).unwrap().resolve();
        let doc_res = Profile::from_policy_doc(expanded_json.as_bytes());
        let doc_limits_res =
            Profile::from_policy_doc_with_limits(expanded_json.as_bytes(), ParseLimits::default());

        if enabled {
            assert!(
                policy_res.is_ok(),
                "{pack_id} should build when {feature_name} is enabled"
            );
            assert!(resolved_derived_res.is_ok());
            assert!(profile_derived_res.is_ok());
            assert!(profile_res.is_ok());
            assert!(spec_res.is_ok());
            assert!(doc_res.is_ok());
            assert!(doc_limits_res.is_ok());
        } else {
            let expected_build = BuildError::FeatureDisabled {
                feature: feature_name,
                id: pack_id.as_str(),
            };
            let expected_doc = PolicyDocumentError::FeatureDisabled {
                feature: feature_name,
                id: pack_id.as_str(),
            };
            assert_eq!(policy_res, Err(expected_build));
            assert_eq!(resolved_derived_res, Err(expected_build));
            assert_eq!(profile_derived_res.unwrap_err(), expected_build);
            assert_eq!(profile_res.unwrap_err(), expected_build);
            assert_eq!(spec_res, Err(expected_doc));
            assert_eq!(doc_res.unwrap_err(), expected_doc);
            assert_eq!(doc_limits_res.unwrap_err(), expected_doc);
        }
    }

    // Genuinely unknown pack IDs still produce UnknownId.
    let unknown_pack_json = expanded_pack_json("martian@1");
    assert_eq!(
        PolicySpec::parse_str(&unknown_pack_json).unwrap().resolve(),
        Err(PolicyDocumentError::UnknownId)
    );
}

#[cfg(feature = "edition-u18")]
#[test]
fn minimal_unrestricted_core_policy_evaluates_and_formats_scalar_refusals() {
    let resolved = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .repair(&[RuleId::CR_V1, RuleId::NON_NFC_V1])
        .reject(&[
            RuleId::CONTROLS_V1,
            RuleId::BIDI_CONTROLS_V1,
            RuleId::TAG_PAYLOADS_V1,
        ])
        .build()
        .unwrap();

    let canonical = resolved.to_canonical_json();
    let reparsed = PolicySpec::parse_str(&canonical)
        .unwrap()
        .resolve()
        .unwrap();
    assert_eq!(reparsed, resolved);
    assert_eq!(ResolvedPolicy::from_json_str(&canonical).unwrap(), resolved);

    let profile = Profile::from_resolved_policy(reparsed).unwrap();
    assert_eq!(profile.effective_policy().unwrap(), canonical);

    let reloaded = Profile::from_policy_doc(canonical.as_bytes()).unwrap();
    assert_eq!(reloaded.effective_policy().unwrap(), canonical);

    // Passing evaluation with repair (NFD -> NFC) via Profile::evaluate.
    let pass_eval = profile.evaluate("hie\u{0301}", Budget::for_max_input(64));
    let accepted = pass_eval.accepted().unwrap();
    assert_eq!(accepted.as_str(), "hié");
    assert_eq!(accepted.ledger().records().len(), 1);

    // Shared Execution evaluation.
    let mut exec = Execution::new(Budget::for_max_input(64));
    let src = exec.register_source(Input::Str("oke\u{0301}")).unwrap();
    let exec_eval = profile
        .apply_in(src, &mut exec, &ReportOptions::new())
        .unwrap();
    let exec_accepted = exec_eval.accepted().unwrap();
    assert_eq!(exec_accepted.as_str(), "oké");

    // CR repair runs before controls@1 rejects the resulting LF.
    let cr_eval = profile.evaluate("hi\re\u{0301}", Budget::for_max_input(64));
    assert!(matches!(
        cr_eval.outcome(),
        Outcome::Refuse(refused) if matches!(
            refused.reason(),
            RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::CONTROLS_V1),
                ..
            }
        )
    ));

    // Scalar refusal through Profile::evaluate and Execution.
    let bidi_eval = profile.evaluate("a\u{202E}b", Budget::for_max_input(64));
    assert!(matches!(bidi_eval.outcome(), Outcome::Refuse(_)));
    if let Outcome::Refuse(refused) = bidi_eval.outcome() {
        assert!(matches!(
            refused.reason(),
            RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::BIDI_CONTROLS_V1),
                ..
            }
        ));
        let desc = refused.reason().to_string();
        if cfg!(feature = "scalar-names") {
            assert!(desc.contains("RIGHT-TO-LEFT OVERRIDE"), "got: {desc}");
        } else {
            assert!(desc.contains("U+202E"), "got: {desc}");
        }
    }

    let ctrl_src = exec.register_source(Input::Str("a\x07b")).unwrap();
    let ctrl_eval = profile
        .apply_in(ctrl_src, &mut exec, &ReportOptions::new())
        .unwrap();
    assert!(matches!(ctrl_eval.outcome(), Outcome::Refuse(_)));
    if let Outcome::Refuse(refused) = ctrl_eval.outcome() {
        let desc = refused.reason().to_string();
        if cfg!(feature = "scalar-names") {
            assert!(desc.contains("BELL"), "got: {desc}");
        } else {
            assert!(desc.contains("U+0007"), "got: {desc}");
        }
    }

    // Legacy Profile::apply scalar refusal formatting via Refusal::Display.
    let legacy = profile
        .apply("a\u{202E}b", Budget::for_max_input(64))
        .unwrap();
    assert!(matches!(
        legacy.verdict,
        Verdict::Refuse(Refusal::Rule { .. })
    ));
    if let Verdict::Refuse(refusal @ Refusal::Rule { .. }) = legacy.verdict {
        let msg = refusal.to_string();
        assert!(msg.contains("U+202E"), "got: {msg}");
        if cfg!(feature = "scalar-names") {
            assert!(msg.contains("RIGHT-TO-LEFT OVERRIDE"), "got: {msg}");
        } else {
            assert_eq!(msg, "bidi-controls@1 matched U+202E");
        }
    }
}
