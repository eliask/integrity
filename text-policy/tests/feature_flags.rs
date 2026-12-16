#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod inspector;
}

use bounded_unicode::Edition;
#[cfg(feature = "edition-u18")]
use text_policy::{
    Budget, Execution, Input, Outcome, PackSet, ParseLimits, PolicyMatcher, RefusalReason,
    ReportOptions, ResolvedPolicy,
};
use text_policy::{
    BuildError, FieldId, IngressConfig, Limits, PackId, PolicyBuilder, PolicyDocumentError,
    PolicySpec, Profile, Repertoire, RuleId,
};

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
    for &pack in PackId::ALL {
        assert_eq!(pack.as_str().parse::<PackId>(), Ok(pack));
        assert_eq!(PackId::from_id(pack.as_str()), Some(pack));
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
        Profile::from_field(
            FieldId::PROSE_V1,
            Repertoire::packs(PackId::LATIN_V1.into()),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap_err(),
        expected_build
    );
    assert_eq!(
        Profile::from_field(
            FieldId::PROSE_V1,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap_err(),
        expected_build
    );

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

    for rule_id in [RuleId::INVISIBLES_V1, RuleId::EMOJI_V1] {
        let policy_res = PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .reject(rule_id)
            .build();

        let resolved_derived_res = base_resolved.clone().into_builder().reject(rule_id).build();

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
    let unrestricted_from_field = Profile::from_field(
        FieldId::LABEL_V1,
        Repertoire::unrestricted(),
        Limits::empty(),
        IngressConfig::default(),
    );
    let unrestricted_resolved = ResolvedPolicy::field(
        Edition::U18_0_2026,
        FieldId::PROSE_V1,
        Repertoire::unrestricted(),
        Limits::empty(),
        IngressConfig::default(),
    );
    let unrestricted_builder = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .field(FieldId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build();
    let compact_unrestricted_json = format!(
        r#"{{"schema":1,"edition":"{}","field":"label@1","repertoire":{{"mode":"unrestricted"}}}}"#,
        Edition::U18_0_2026.id(),
    );
    let compact_unrestricted_res = PolicySpec::parse_str(&compact_unrestricted_json)
        .unwrap()
        .resolve();
    let compact_unrestricted_doc_res = Profile::from_policy_doc_with_limits(
        compact_unrestricted_json.as_bytes(),
        ParseLimits::default(),
    );

    if cfg!(feature = "emoji-data") {
        assert!(unrestricted_from_field.is_ok());
        assert!(unrestricted_resolved.is_ok());
        assert!(unrestricted_builder.is_ok());
        assert!(compact_unrestricted_res.is_ok());
        assert!(compact_unrestricted_doc_res.is_ok());
    } else {
        let expected_build = BuildError::FeatureDisabled {
            feature: "emoji-data",
            id: "invisibles@1",
        };
        let expected_doc = PolicyDocumentError::FeatureDisabled {
            feature: "emoji-data",
            id: "invisibles@1",
        };
        assert_eq!(unrestricted_from_field.unwrap_err(), expected_build);
        assert_eq!(unrestricted_resolved, Err(expected_build));
        assert_eq!(unrestricted_builder, Err(expected_build));
        assert_eq!(compact_unrestricted_res, Err(expected_doc));
        assert_eq!(compact_unrestricted_doc_res.unwrap_err(), expected_doc);
    }

    if !cfg!(feature = "pack-latin") {
        return;
    }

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
    let compact_json = compact_field_json("prose@1", PackId::LATIN_V1.as_str());
    let compact_res = PolicySpec::parse_str(&compact_json).unwrap().resolve();
    let compact_doc_res =
        Profile::from_policy_doc_with_limits(compact_json.as_bytes(), ParseLimits::default());

    if cfg!(feature = "emoji-data") {
        assert!(from_field_res.is_ok());
        assert!(resolved_field_res.is_ok());
        assert!(builder_res.is_ok());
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
        assert_eq!(from_field_res.unwrap_err(), expected_build);
        assert_eq!(resolved_field_res, Err(expected_build));
        assert_eq!(builder_res, Err(expected_build));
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
            .repertoire(Repertoire::packs(packs))
            .reject(RuleId::CONTROLS_V1)
            .build();
        let resolved_derived_res = base_resolved
            .clone()
            .into_builder()
            .repertoire(Repertoire::packs(packs))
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
        .evaluate_in(src, &mut exec, &ReportOptions::new())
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

    // Scalar refusal formatting through RefusalReason::Display across Profile::evaluate and Execution.
    let bidi_eval = profile.evaluate("a\u{202E}b", Budget::for_max_input(64));
    let Outcome::Refuse(refused) = bidi_eval.outcome() else {
        panic!("expected Refuse for bidi control");
    };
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
        assert_eq!(desc, "bidi-controls@1 matched U+202E");
    }

    let ctrl_src = exec.register_source(Input::Str("a\x07b")).unwrap();
    let ctrl_eval = profile
        .evaluate_in(ctrl_src, &mut exec, &ReportOptions::new())
        .unwrap();
    let Outcome::Refuse(ctrl_refused) = ctrl_eval.outcome() else {
        panic!("expected Refuse for BEL control");
    };
    let ctrl_desc = ctrl_refused.reason().to_string();
    if cfg!(feature = "scalar-names") {
        assert!(ctrl_desc.contains("BELL"), "got: {ctrl_desc}");
    } else {
        assert!(ctrl_desc.contains("U+0007"), "got: {ctrl_desc}");
    }
}

#[cfg(feature = "edition-u18")]
#[test]
fn common_rules_without_emoji_data_work_under_minimal_edition() {
    let profile = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .repair(RuleId::PASTE_DEBRIS_V1)
        .reject(&[
            RuleId::CONTROLS_EXCEPT_LF_V1,
            RuleId::NONSTANDARD_SEPARATORS_V1,
            RuleId::DETACHED_MARKS_V1,
            RuleId::EXCESSIVE_MARKS_V1,
            RuleId::BLANK_V1,
        ])
        .compile()
        .unwrap();

    for ok in [
        "hello\n",
        "#\u{FE0F}\u{20E3}",
        "ကာ",
        "สวัสดี\u{200B}ครับ",
        "𠮷\u{3000}田",
        "ᚁ\u{1680}ᚂ",
    ] {
        assert_eq!(
            profile
                .evaluate(ok, Budget::for_max_input(64))
                .accepted()
                .unwrap()
                .as_str(),
            ok,
            "{ok:?}"
        );
    }

    for (bad, expected_rule) in [
        ("a\tb", RuleId::CONTROLS_EXCEPT_LF_V1),
        ("a\u{1680}b", RuleId::NONSTANDARD_SEPARATORS_V1),
        ("a\u{3000}b", RuleId::NONSTANDARD_SEPARATORS_V1),
        ("#\u{FE0F}\u{20E3}\u{0301}", RuleId::DETACHED_MARKS_V1),
        ("a \u{0301}\n", RuleId::DETACHED_MARKS_V1),
        ("!\u{0301}", RuleId::DETACHED_MARKS_V1),
        (
            "a\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307}",
            RuleId::EXCESSIVE_MARKS_V1,
        ),
        ("\u{2800}", RuleId::BLANK_V1),
    ] {
        let ev = profile.evaluate(bad, Budget::for_max_input(64));
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {bad:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &text_policy::DecidingTarget::Rule(expected_rule),
            "{bad:?}"
        );
    }
}

#[test]
fn text_inspect_anatomy_respects_feature_availability_honestly() {
    use support::inspector::{Json, pipe};

    let input = "e\u{0301}가".as_bytes();
    let out = pipe(&["anatomy", "--json"], input);
    assert_eq!(out.status.code(), Some(0));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("decode_status").text(), "complete");

    let avail = report.field("availability");
    assert_eq!(
        avail.field("edition"),
        &Json::Bool(cfg!(feature = "edition-u18"))
    );
    assert_eq!(
        avail.field("anatomy"),
        &Json::Bool(cfg!(all(feature = "edition-u18", feature = "anatomy")))
    );
    assert_eq!(
        avail.field("scalar_names"),
        &Json::Bool(cfg!(all(feature = "edition-u18", feature = "scalar-names")))
    );

    let scalars = report.field("scalars").list();
    assert_eq!(scalars.len(), 3);
    let e = scalars.first().unwrap();
    assert_eq!(e.field("byte_span").span(), 0..1);
    let ga = scalars.get(2).unwrap();

    if cfg!(feature = "edition-u18") {
        assert_eq!(report.field("counts").field("graphemes").num(), 2);
        assert_eq!(e.field("ccc").num(), 0);
        assert_eq!(e.field("grapheme_index").num(), 0);
        if cfg!(feature = "anatomy") {
            assert_eq!(e.field("general_category").text(), "Ll");
            assert_eq!(e.field("raw_script").text(), "Latn");
        } else {
            assert_eq!(e.field("general_category").text(), "unavailable");
            assert_eq!(e.field("raw_script").text(), "unavailable");
            assert_eq!(e.field("script_extensions"), &Json::Null);
        }
        if cfg!(feature = "scalar-names") {
            assert_eq!(e.field("name").text(), "LATIN SMALL LETTER E");
        } else {
            assert_eq!(e.field("name").text(), "unavailable");
        }
        // Hangul syllable name is algorithmic when edition-u18 is enabled.
        assert_eq!(ga.field("name").text(), "HANGUL SYLLABLE GA");
    } else {
        assert_eq!(report.field("edition"), &Json::Null);
        assert_eq!(report.field("counts").field("graphemes"), &Json::Null);
        assert_eq!(e.field("general_category").text(), "unavailable");
        assert_eq!(e.field("raw_script").text(), "unavailable");
        assert_eq!(e.field("script_extensions"), &Json::Null);
        assert_eq!(e.field("ccc"), &Json::Null);
        assert_eq!(e.field("name").text(), "unavailable");
        assert_eq!(e.field("grapheme_index"), &Json::Null);
        assert_eq!(ga.field("name").text(), "unavailable");
    }
}

#[cfg(feature = "edition-u18")]
#[test]
fn inspection_reports_missing_tables_and_data_instead_of_zero_counts() {
    use text_policy::inspection::InspectionPlan;
    let plan = InspectionPlan::new(Edition::U18_0_2026);
    if !cfg!(feature = "anatomy") {
        assert_eq!(
            plan.unwrap_err().disabled_feature(),
            Some(("anatomy", Edition::U18_0_2026.id()))
        );
        return;
    }
    let plan = plan.unwrap();
    let unavailable: Vec<(&str, &str)> = plan
        .unavailable()
        .iter()
        .map(|feature| (feature.id(), feature.missing()))
        .collect();
    for (id, missing) in &unavailable {
        assert!(
            plan.feature_index(id).is_none(),
            "{id} is both counted and missing"
        );
        assert!(!missing.is_empty());
    }
    let emoji = unavailable.contains(&("rule/emoji@1", "emoji-data"));
    assert_eq!(emoji, !cfg!(feature = "emoji-data"));
    let latin = unavailable.contains(&("repertoire/latin@1", "pack-latin"));
    assert_eq!(latin, !cfg!(feature = "pack-latin"));
}
