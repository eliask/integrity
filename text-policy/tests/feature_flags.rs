#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod inspector;
}

#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;

#[cfg(feature = "edition-u18")]
use text_policy::{
    Action, BuildError, Input, Options, Outcome, PackSet, PolicyBuilder, PolicyMatcher,
    RefusalReason, Repertoire, ReportOptions,
};
use text_policy::{Edition, PackId, Policy, PolicyStringErrorKind, PresetId, RuleId};

/// `body` followed by its checksum, the first 16 hex digits of SHA-256 over the body.
fn pinned(body: &str) -> String {
    let digest = sha256::sha256_hex(body.as_bytes());
    format!("{body}:{}", digest.get(..16).unwrap())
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
    for &preset in PresetId::ALL {
        assert_eq!(preset.as_str().parse::<PresetId>(), Ok(preset));
        assert_eq!(PresetId::from_id(preset.as_str()), Some(preset));
    }
    assert!("unknown-rule@1".parse::<RuleId>().is_err());
    assert!("unknown-pack@1".parse::<PackId>().is_err());
    assert!("unknown-preset@1".parse::<PresetId>().is_err());
}

#[cfg(not(feature = "edition-u18"))]
#[test]
fn disabled_edition_u18_fails_loudly_when_a_policy_names_it() {
    assert!(Edition::installed().is_empty());
    assert_eq!(Edition::newest(), None);
    // A builder takes an edition, and this build has none to give it.

    let u18 = pinned("tp1:u18.0.0-e18.0-cldr49-r1:latin@1");
    assert_eq!(
        Policy::parse(&u18).unwrap_err().kind(),
        PolicyStringErrorKind::FeatureDisabled {
            feature: "edition-u18",
            id: "u18.0.0-e18.0-cldr49-r1",
        }
    );

    let other = pinned("tp1:u19.0.0-e19.0-cldr50-r1:latin@1");
    assert_eq!(
        Policy::parse(&other).unwrap_err().kind(),
        PolicyStringErrorKind::UnsupportedEdition
    );
}

#[cfg(feature = "edition-u18")]
#[test]
fn emoji_data_feature_gating_is_strict_across_all_construction_paths() {
    let edition = Edition::U18_0_2026;
    assert_eq!(edition.has_emoji_data(), cfg!(feature = "emoji-data"));

    let base = PolicyBuilder::new(edition)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();

    for rule_id in [RuleId::INVISIBLES_V1, RuleId::EMOJI_V1] {
        let built = PolicyBuilder::new(edition)
            .repertoire(Repertoire::unrestricted())
            .action(rule_id, Action::Reject)
            .build();
        let derived = base
            .clone()
            .into_builder()
            .action(rule_id, Action::Reject)
            .build();
        let parsed = Policy::parse(pinned(&format!(
            "tp1:{}:any:{rule_id}=reject",
            edition.id()
        )));
        let expanded = Policy::parse_or_expand(format!("any:{rule_id}=reject"), edition);

        if cfg!(feature = "emoji-data") {
            let built = built.unwrap();
            assert!(derived.is_ok());
            assert_eq!(parsed.unwrap(), built);
            assert_eq!(expanded.unwrap(), built);
        } else {
            let expected_build = BuildError::FeatureDisabled {
                feature: "emoji-data",
                id: rule_id.as_str(),
            };
            let expected_string = PolicyStringErrorKind::FeatureDisabled {
                feature: "emoji-data",
                id: rule_id.as_str(),
            };
            assert_eq!(built.unwrap_err(), expected_build);
            assert_eq!(derived.unwrap_err(), expected_build);
            assert_eq!(parsed.unwrap_err().kind(), expected_string);
            assert_eq!(expanded.unwrap_err().kind(), expected_string);
            assert_eq!(
                expected_build.disabled_feature(),
                Some(("emoji-data", rule_id.as_str()))
            );
            assert!(expected_build.to_string().contains("emoji-data"));
            assert!(expected_build.to_string().contains(rule_id.as_str()));
            assert!(expected_string.to_string().contains("emoji-data"));
            assert!(expected_string.to_string().contains(rule_id.as_str()));
        }
    }

    // Unknown rule IDs must stay UnknownId rather than FeatureDisabled.
    assert_eq!(
        Policy::parse_or_expand("any:nonexistent-rule@1=reject", edition)
            .unwrap_err()
            .kind(),
        PolicyStringErrorKind::UnknownId
    );
}

#[cfg(feature = "edition-u18")]
#[test]
fn prose_and_label_presets_enforce_invisibles_emoji_data_dependency() {
    let edition = Edition::U18_0_2026;
    let build = |preset, repertoire| {
        PolicyBuilder::new(edition)
            .preset(preset)
            .repertoire(repertoire)
            .build()
    };
    let expand = |short: &str| Policy::parse_or_expand(short, edition);

    let mut cases = vec![
        (
            build(PresetId::LABEL_V1, Repertoire::unrestricted()),
            expand("label@1:any"),
        ),
        (
            build(PresetId::PROSE_V1, Repertoire::unrestricted()),
            expand("prose@1:any"),
        ),
    ];
    if cfg!(feature = "pack-latin") {
        let latin = || Repertoire::packs(PackId::LATIN_V1.into());
        cases.push((
            build(PresetId::LABEL_V1, latin()),
            expand("label@1:latin@1"),
        ));
        cases.push((
            build(PresetId::PROSE_V1, latin()),
            expand("prose@1:latin@1"),
        ));
    }

    for (built, expanded) in cases {
        if cfg!(feature = "emoji-data") {
            assert_eq!(expanded.unwrap(), built.unwrap());
        } else {
            assert_eq!(
                built.unwrap_err(),
                BuildError::FeatureDisabled {
                    feature: "emoji-data",
                    id: "invisibles@1",
                }
            );
            assert_eq!(
                expanded.unwrap_err().kind(),
                PolicyStringErrorKind::FeatureDisabled {
                    feature: "emoji-data",
                    id: "invisibles@1",
                }
            );
        }
    }
}

#[cfg(feature = "edition-u18")]
#[test]
fn pack_features_are_enforced_without_falling_back_to_unknown_id() {
    let edition = Edition::U18_0_2026;
    let base = PolicyBuilder::new(edition)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS_V1, Action::Reject)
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
        let built = PolicyBuilder::new(edition)
            .repertoire(Repertoire::packs(packs))
            .action(RuleId::CONTROLS_V1, Action::Reject)
            .build();
        let derived = base
            .clone()
            .into_builder()
            .repertoire(Repertoire::packs(packs))
            .build();
        let parsed = Policy::parse(pinned(&format!(
            "tp1:{}:{pack_id}:controls@1=reject",
            edition.id()
        )));
        let expanded = Policy::parse_or_expand(format!("{pack_id}:controls@1=reject"), edition);

        if enabled {
            let built = built.unwrap_or_else(|error| {
                panic!("{pack_id} should build when {feature_name} is enabled: {error}")
            });
            assert_eq!(derived.unwrap(), built);
            assert_eq!(parsed.unwrap(), built);
            assert_eq!(expanded.unwrap(), built);
        } else {
            let expected_build = BuildError::FeatureDisabled {
                feature: feature_name,
                id: pack_id.as_str(),
            };
            let expected_string = PolicyStringErrorKind::FeatureDisabled {
                feature: feature_name,
                id: pack_id.as_str(),
            };
            assert_eq!(built.unwrap_err(), expected_build);
            assert_eq!(derived.unwrap_err(), expected_build);
            assert_eq!(parsed.unwrap_err().kind(), expected_string);
            assert_eq!(expanded.unwrap_err().kind(), expected_string);
        }
    }

    // Genuinely unknown pack IDs still produce UnknownId.
    assert_eq!(
        Policy::parse_or_expand("martian@1:controls@1=reject", edition)
            .unwrap_err()
            .kind(),
        PolicyStringErrorKind::UnknownId
    );
}

#[cfg(feature = "edition-u18")]
#[test]
fn minimal_unrestricted_core_policy_evaluates_and_formats_scalar_refusals() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .action(RuleId::TAG_PAYLOADS_V1, Action::Reject)
        .build()
        .unwrap();

    assert_eq!(Policy::parse(profile.as_str()).unwrap(), profile);

    // Passing evaluation with repair (NFD -> NFC).
    let pass_eval = profile
        .evaluate_with_options(
            "hie\u{0301}",
            Options::for_max_input(64),
            &ReportOptions::default(),
        )
        .unwrap();
    let accepted = pass_eval.accepted().unwrap();
    assert_eq!(accepted.as_str(), "hié");
    assert_eq!(accepted.ledger().records().len(), 1);

    // CR repair runs before controls@1 rejects the resulting LF.
    let cr_eval = profile
        .evaluate_with_options(
            "hi\re\u{0301}",
            Options::for_max_input(64),
            &ReportOptions::default(),
        )
        .unwrap();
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

    // Scalar refusal formatting through RefusalReason::Display.
    let bidi_eval = profile
        .evaluate_with_options(
            "a\u{202E}b",
            Options::for_max_input(64),
            &ReportOptions::default(),
        )
        .unwrap();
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
    let desc = refused.reason().describe(Edition::U18_0_2026).to_string();
    if cfg!(feature = "scalar-names") {
        assert!(desc.contains("RIGHT-TO-LEFT OVERRIDE"), "got: {desc}");
    } else {
        assert_eq!(desc, "bidi-controls@1 matched U+202E");
    }

    let ctrl_eval = profile
        .evaluate_with_options(
            Input::Str("a\x07b"),
            Options::for_max_input(64),
            &ReportOptions::default(),
        )
        .unwrap();
    let Outcome::Refuse(ctrl_refused) = ctrl_eval.outcome() else {
        panic!("expected Refuse for BEL control");
    };
    let ctrl_desc = ctrl_refused
        .reason()
        .describe(Edition::U18_0_2026)
        .to_string();
    if cfg!(feature = "scalar-names") {
        assert!(ctrl_desc.contains("BELL"), "got: {ctrl_desc}");
    } else {
        assert!(ctrl_desc.contains("U+0007"), "got: {ctrl_desc}");
    }
}

#[cfg(feature = "edition-u18")]
#[test]
fn common_rules_without_emoji_data_work_under_minimal_edition() {
    let mut builder = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair);
    for rule in [
        RuleId::CONTROLS_EXCEPT_LF_V1,
        RuleId::NONSTANDARD_SEPARATORS_V1,
        RuleId::DETACHED_MARKS_V1,
        RuleId::EXCESSIVE_MARKS_V1,
        RuleId::BLANK_V1,
    ] {
        builder = builder.action(rule, Action::Reject);
    }
    let profile = builder.build().unwrap();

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
                .evaluate_with_options(ok, Options::for_max_input(64), &ReportOptions::default())
                .unwrap()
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
        let ev = profile
            .evaluate_with_options(bad, Options::for_max_input(64), &ReportOptions::default())
            .unwrap();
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
    if !cfg!(feature = "edition-u18") {
        // With no edition installed, nothing names characters: the CLI refuses rather than guess.
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("installs no Unicode edition"));
        return;
    }
    assert_eq!(out.status.code(), Some(0));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("decode_status").text(), "complete");

    assert_eq!(report.field("edition").text(), "u18.0.0-e18.0-cldr49-r1");
    let avail = report.field("availability");
    assert_eq!(
        avail.field("anatomy"),
        &Json::Bool(cfg!(feature = "anatomy"))
    );
    assert_eq!(
        avail.field("scalar_names"),
        &Json::Bool(cfg!(feature = "scalar-names"))
    );

    let scalars = report.field("scalars").list();
    assert_eq!(scalars.len(), 3);
    let e = scalars.first().unwrap();
    assert_eq!(e.field("byte_span").span(), 0..1);
    let ga = scalars.get(2).unwrap();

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
