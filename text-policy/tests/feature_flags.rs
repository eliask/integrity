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
    Action, Admission, BuildError, CheckPoint, Input, Options, PackSet, PolicyBuilder, Reason,
    Repertoire, ScalarSet, ScalarSpan, Subject,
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

    let u18 = pinned("tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1");
    assert_eq!(
        Policy::parse(&u18).unwrap_err().kind(),
        PolicyStringErrorKind::FeatureDisabled {
            feature: "edition-u18",
            id: "u18.0.0-e18.0-cldr49-r1",
        }
    );

    let other = pinned("tp1:u19.0.0-e19.0-cldr50-r1:latin-text@1");
    assert_eq!(
        Policy::parse(&other).unwrap_err().kind(),
        PolicyStringErrorKind::UnsupportedEdition
    );
}

#[cfg(feature = "edition-u18")]
#[test]
fn emoji_data_feature_gating_is_strict_across_all_construction_paths() {
    let edition = Edition::U18_0_2026;
    assert_eq!(
        edition.unicode().has_emoji_data(),
        cfg!(feature = "emoji-data")
    );
    assert_eq!(edition.unicode().has_ivd_data(), cfg!(feature = "ivd-data"));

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

        let missing = if !cfg!(feature = "emoji-data") {
            Some("emoji-data")
        } else if rule_id == RuleId::INVISIBLES_V1 && !cfg!(feature = "ivd-data") {
            Some("ivd-data")
        } else {
            None
        };

        if let Some(feature) = missing {
            let expected_build = BuildError::FeatureDisabled {
                feature,
                id: rule_id.as_str(),
            };
            let expected_string = PolicyStringErrorKind::FeatureDisabled {
                feature,
                id: rule_id.as_str(),
            };
            assert_eq!(built.unwrap_err(), expected_build);
            assert_eq!(derived.unwrap_err(), expected_build);
            assert_eq!(parsed.unwrap_err().kind(), expected_string);
            assert_eq!(expanded.unwrap_err().kind(), expected_string);
            assert!(expected_build.to_string().contains(feature));
            assert!(expected_build.to_string().contains(rule_id.as_str()));
            assert!(expected_string.to_string().contains(feature));
            assert!(expected_string.to_string().contains(rule_id.as_str()));
        } else {
            let built = built.unwrap();
            assert!(derived.is_ok());
            assert_eq!(parsed.unwrap(), built);
            assert_eq!(expanded.unwrap(), built);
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

    let any_cases = [
        (
            build(PresetId::LABEL_V1, Repertoire::unrestricted()),
            expand("label@1:any"),
        ),
        (
            build(PresetId::PROSE_V1, Repertoire::unrestricted()),
            expand("prose@1:any"),
        ),
    ];

    let any_missing = if !cfg!(feature = "emoji-data") {
        Some("emoji-data")
    } else if !cfg!(feature = "ivd-data") {
        Some("ivd-data")
    } else {
        None
    };

    for (built, expanded) in any_cases {
        if let Some(feature) = any_missing {
            assert_eq!(
                built.unwrap_err(),
                BuildError::FeatureDisabled {
                    feature,
                    id: "invisibles@1",
                }
            );
            assert_eq!(
                expanded.unwrap_err().kind(),
                PolicyStringErrorKind::FeatureDisabled {
                    feature,
                    id: "invisibles@1",
                }
            );
        } else {
            assert_eq!(expanded.unwrap(), built.unwrap());
        }
    }

    // Non-East-Asian packs accept neither emoji nor Han IVS, so prose@1/label@1 build and admit
    // even when emoji-data and ivd-data are both disabled.
    if cfg!(feature = "pack-latin-text") {
        let latin = || Repertoire::packs(PackId::LATIN_TEXT_V1.into());
        for (built, expanded) in [
            (
                build(PresetId::LABEL_V1, latin()),
                expand("label@1:latin-text@1"),
            ),
            (
                build(PresetId::PROSE_V1, latin()),
                expand("prose@1:latin-text@1"),
            ),
        ] {
            let policy = built.unwrap();
            assert_eq!(expanded.unwrap(), policy);
            let options = Options::for_max_input(64);
            assert!(matches!(
                policy.admit("Caf\u{00E9}", &options).unwrap(),
                Admission::Pass(_)
            ));
            // `paste-debris@1` repairs U+200B inside a Latin word; `invisibles@1` refuses U+2061.
            let Admission::Pass(repaired) = policy.admit("a\u{200B}b", &options).unwrap() else {
                panic!("expected paste-debris@1 to repair U+200B in {policy}");
            };
            assert_eq!(repaired.as_str(), "ab");
            assert!(matches!(
                policy.admit("a\u{2061}b", &options).unwrap(),
                Admission::Refuse(_)
            ));
        }
    }

    // east-asian-text@1 implies ivd-data.
    if cfg!(feature = "pack-east-asian-text") {
        assert!(edition.unicode().has_ivd_data());
    }

    // arabic-script@1 pack-only accepts neither emoji nor Han IVS, so prose@1/label@1 build and
    // admit Arabic text even when emoji-data and ivd-data are both disabled.
    if cfg!(feature = "pack-arabic-script") {
        let arabic = || Repertoire::packs(PackId::ARABIC_SCRIPT_V1.into());
        for (built, expanded) in [
            (
                build(PresetId::LABEL_V1, arabic()),
                expand("label@1:arabic-script@1"),
            ),
            (
                build(PresetId::PROSE_V1, arabic()),
                expand("prose@1:arabic-script@1"),
            ),
        ] {
            let policy = built.unwrap();
            assert_eq!(expanded.unwrap(), policy);
            let options = Options::for_max_input(64);
            assert!(matches!(
                policy
                    .admit(
                        "\u{0645}\u{064E}\u{0631}\u{0652}\u{062D}\u{064E}\u{0628}\u{064B}\u{0627}",
                        &options
                    )
                    .unwrap(),
                Admission::Pass(_)
            ));
        }
    }
}

#[cfg(feature = "edition-u18")]
#[test]
fn explicit_scalar_additions_enforce_invisibles_emoji_and_ivd_dependencies() {
    let edition = Edition::U18_0_2026;
    let options = Options::for_max_input(64);
    let missing = if !cfg!(feature = "emoji-data") {
        Some("emoji-data")
    } else if !cfg!(feature = "ivd-data") {
        Some("ivd-data")
    } else {
        None
    };

    let base_bare = PolicyBuilder::new(edition)
        .repertoire(
            Repertoire::scalars(ScalarSet::from_spans([ScalarSpan::single('\u{03B1}')]).unwrap())
                .unwrap(),
        )
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let zwj_pair = ScalarSet::from_spans([
        ScalarSpan::single('\u{1F468}'),
        ScalarSpan::single('\u{1F3EB}'),
    ])
    .unwrap();
    let ivd_base = ScalarSet::from_spans([ScalarSpan::single('\u{845B}')]).unwrap();
    let greek_alpha = ScalarSet::from_spans([ScalarSpan::single('\u{03B1}')]).unwrap();

    // Bare explicit scalar additions with invisibles@1=reject and presets.
    let mut bare_cases: Vec<(String, Repertoire, &str)> = vec![
        (
            "u1f3eb+u1f468".to_owned(),
            Repertoire::scalars(zwj_pair.clone()).unwrap(),
            "u1f468+u1f3eb",
        ),
        (
            "u845b".to_owned(),
            Repertoire::scalars(ivd_base.clone()).unwrap(),
            "u845b",
        ),
        (
            "u03b1".to_owned(),
            Repertoire::scalars(greek_alpha.clone()).unwrap(),
            "u03b1",
        ),
    ];
    if cfg!(feature = "pack-latin-text") {
        let latin = PackSet::single(PackId::LATIN_TEXT_V1);
        bare_cases.push((
            "latin-text@1+u1f3eb+u1f468".to_owned(),
            Repertoire::packs_and_scalars(latin, zwj_pair.clone()),
            "latin-text@1+u1f468+u1f3eb",
        ));
        bare_cases.push((
            "latin-text@1+u845b".to_owned(),
            Repertoire::packs_and_scalars(latin, ivd_base.clone()),
            "latin-text@1+u845b",
        ));
    }

    for (canon, rep, short) in &bare_cases {
        let built = PolicyBuilder::new(edition)
            .repertoire(rep.clone())
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .build();
        let derived = base_bare
            .clone()
            .into_builder()
            .repertoire(rep.clone())
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .build();
        let parsed = Policy::parse(pinned(&format!(
            "tp1:{}:{canon}:invisibles@1=reject",
            edition.id()
        )));
        let expanded = Policy::parse_or_expand(format!("{short}:invisibles@1=reject"), edition);

        for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
            let p_built = PolicyBuilder::new(edition)
                .preset(preset)
                .repertoire(rep.clone())
                .build();
            let p_expanded = Policy::parse_or_expand(format!("{preset}:{short}"), edition);
            if let Some(feature) = missing {
                assert_eq!(
                    p_built.unwrap_err(),
                    BuildError::FeatureDisabled {
                        feature,
                        id: "invisibles@1",
                    },
                    "{preset}:{short}"
                );
                assert_eq!(
                    p_expanded.unwrap_err().kind(),
                    PolicyStringErrorKind::FeatureDisabled {
                        feature,
                        id: "invisibles@1",
                    },
                    "{preset}:{short}"
                );
            } else {
                assert_eq!(p_expanded.unwrap(), p_built.unwrap(), "{preset}:{short}");
            }
        }

        if let Some(feature) = missing {
            let expected_build = BuildError::FeatureDisabled {
                feature,
                id: "invisibles@1",
            };
            let expected_string = PolicyStringErrorKind::FeatureDisabled {
                feature,
                id: "invisibles@1",
            };
            assert_eq!(built.unwrap_err(), expected_build, "{canon}");
            assert_eq!(derived.unwrap_err(), expected_build, "{canon}");
            assert_eq!(parsed.unwrap_err().kind(), expected_string, "{canon}");
            assert_eq!(expanded.unwrap_err().kind(), expected_string, "{canon}");
        } else {
            let policy = built.unwrap();
            assert!(derived.is_ok(), "{canon}");
            assert_eq!(parsed.unwrap(), policy, "{canon}");
            assert_eq!(expanded.unwrap(), policy, "{canon}");
        }
    }

    // When both features are enabled, the ZWJ emoji pair passes invisibles@1.
    if missing.is_none() {
        let policy = PolicyBuilder::new(edition)
            .repertoire(Repertoire::scalars(zwj_pair).unwrap())
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .build()
            .unwrap();
        assert!(matches!(
            policy
                .admit("\u{1F468}\u{200D}\u{1F3EB}", &options)
                .unwrap(),
            Admission::Pass(_)
        ));
    }

    // Explicit scalar additions WITHOUT invisibles@1 always build even when both features are off.
    let smile = ScalarSet::from_spans([ScalarSpan::single('\u{1F600}')]).unwrap();
    let bare_no_inv = PolicyBuilder::new(edition)
        .repertoire(Repertoire::scalars(smile.clone()).unwrap())
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        Policy::parse_or_expand("u1f600:controls@1=reject", edition).unwrap(),
        bare_no_inv
    );
    assert!(matches!(
        bare_no_inv.admit("\u{1F600}", &options).unwrap(),
        Admission::Pass(_)
    ));
    if cfg!(feature = "pack-latin-text") {
        let pack_no_inv = PolicyBuilder::new(edition)
            .repertoire(Repertoire::packs_and_scalars(
                PackSet::single(PackId::LATIN_TEXT_V1),
                smile,
            ))
            .action(RuleId::CONTROLS_V1, Action::Reject)
            .build()
            .unwrap();
        assert_eq!(
            Policy::parse_or_expand("latin-text@1+u1f600:controls@1=reject", edition).unwrap(),
            pack_no_inv
        );
        assert!(matches!(
            pack_no_inv.admit("hi \u{1F600}", &options).unwrap(),
            Admission::Pass(_)
        ));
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
        (
            PackId::ARABIC_SCRIPT_V1,
            cfg!(feature = "pack-arabic-script"),
            "pack-arabic-script",
        ),
        (
            PackId::LATIN_TEXT_V1,
            cfg!(feature = "pack-latin-text"),
            "pack-latin-text",
        ),
        (
            PackId::GREEK_TEXT_V1,
            cfg!(feature = "pack-greek-text"),
            "pack-greek-text",
        ),
        (
            PackId::CYRILLIC_TEXT_V1,
            cfg!(feature = "pack-cyrillic-text"),
            "pack-cyrillic-text",
        ),
        (
            PackId::EAST_ASIAN_TEXT_V1,
            cfg!(feature = "pack-east-asian-text"),
            "pack-east-asian-text",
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
    let options = Options::for_max_input(64);
    let refused = |input: Input<'_>| match profile.admit(input, &options).unwrap() {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("expected Refuse for {input:?}, got {accepted:?}"),
    };

    assert_eq!(Policy::parse(profile.as_str()).unwrap(), profile);

    // Passing admission with repair (NFD -> NFC).
    let Admission::Pass(accepted) = profile.admit("hie\u{0301}", &options).unwrap() else {
        panic!("expected the NFD text to pass");
    };
    assert_eq!(accepted.as_str(), "hié");
    assert_eq!(accepted.repairs().len(), 1);

    // CR repair runs before controls@1 rejects the resulting LF.
    let cr = refused(Input::Str("hi\re\u{0301}"));
    assert_eq!(cr.at(), CheckPoint::Candidate);
    assert!(cr.violations().iter().any(|violation| matches!(
        violation.reason(),
        Reason::Rule {
            id: RuleId::CONTROLS_V1,
            ..
        }
    )));

    // Scalar refusal formatting through Reason::describe.
    let bidi = refused(Input::Str("a\u{202E}b"));
    let [violation] = bidi.violations() else {
        panic!("expected one violation, got {bidi:?}");
    };
    assert!(matches!(
        violation.reason(),
        Reason::Rule {
            id: RuleId::BIDI_CONTROLS_V1,
            ..
        }
    ));
    let desc = violation.reason().describe(Edition::U18_0_2026).to_string();
    if cfg!(feature = "scalar-names") {
        assert!(desc.contains("RIGHT-TO-LEFT OVERRIDE"), "got: {desc}");
    } else {
        assert_eq!(desc, "bidi-controls@1 matched U+202E");
    }

    let ctrl = refused(Input::Str("a\x07b"));
    let [ctrl_violation] = ctrl.violations() else {
        panic!("expected one violation, got {ctrl:?}");
    };
    let ctrl_desc = ctrl_violation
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
    let options = Options::for_max_input(64);

    for ok in [
        "hello\n",
        "#\u{FE0F}\u{20E3}",
        "ကာ",
        "สวัสดี\u{200B}ครับ",
        "𠮷\u{3000}田",
        "ᚁ\u{1680}ᚂ",
    ] {
        let Admission::Pass(accepted) = profile.admit(ok, &options).unwrap() else {
            panic!("expected {ok:?} to pass");
        };
        assert_eq!(accepted.as_str(), ok, "{ok:?}");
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
        let Admission::Refuse(refused) = profile.admit(bad, &options).unwrap() else {
            panic!("expected Refuse on {bad:?}");
        };
        assert_eq!(refused.at(), CheckPoint::Candidate, "{bad:?}");
        let subjects: Vec<_> = refused
            .violations()
            .iter()
            .map(|violation| violation.reason().subject())
            .collect();
        assert!(
            subjects.contains(&Subject::Rule(expected_rule)),
            "{bad:?}: {subjects:?}"
        );
    }
}

#[test]
fn text_inspect_anatomy_respects_feature_availability_honestly() {
    use support::inspector::{Json, pipe};

    let input = "e\u{0301}가".as_bytes();
    let out = pipe(&["anatomy", "--format=json"], input);
    if !cfg!(feature = "edition-u18") {
        // With no edition installed, nothing names characters: the CLI refuses rather than guess,
        // with the exit status of an edition this build lacks and a JSON error.
        assert_eq!(out.status.code(), Some(4));
        assert!(String::from_utf8_lossy(&out.stdout).contains("installs no Unicode edition"));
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
    use text_policy::inspection::Vocabulary;
    let plan = Vocabulary::new(Edition::U18_0_2026);
    if !cfg!(feature = "anatomy") {
        assert_eq!(
            plan.unwrap_err(),
            BuildError::FeatureDisabled {
                feature: "anatomy",
                id: Edition::U18_0_2026.id(),
            }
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
    let invisibles_missing = if !cfg!(feature = "emoji-data") {
        Some("emoji-data")
    } else if !cfg!(feature = "ivd-data") {
        Some("ivd-data")
    } else {
        None
    };
    let invisibles_entry = unavailable
        .iter()
        .find(|(id, _)| *id == "rule/invisibles@1")
        .map(|(_, missing)| *missing);
    assert_eq!(invisibles_entry, invisibles_missing);
    let latin = unavailable.contains(&("repertoire/latin-text@1", "pack-latin-text"));
    assert_eq!(latin, !cfg!(feature = "pack-latin-text"));
}

/// Inspection needs the anatomy tables: a build without them refuses the request with the
/// disabled-feature error that names `anatomy`, and the inspector exits with a usage error
/// naming it in its JSON error, rather than failing as an internal error.
#[cfg(feature = "edition-u18")]
#[test]
fn inspection_without_anatomy_fails_as_a_disabled_feature() {
    use support::inspector::pipe;
    use text_policy::inspection::{InspectionOutcome, InspectionRequest, inspect};

    let request = InspectionRequest::new(Edition::U18_0_2026);
    let cli = pipe(&["--format=json", "-"], b"a\xE2\x80\x8Bb");
    if cfg!(feature = "anatomy") {
        let outcome = inspect("a", &request.unwrap(), &Options::for_max_input(16)).unwrap();
        assert!(matches!(outcome, InspectionOutcome::Complete(_)));
        assert_eq!(cli.status.code(), Some(1));
        return;
    }
    assert_eq!(
        request.unwrap_err(),
        BuildError::FeatureDisabled {
            feature: "anatomy",
            id: Edition::U18_0_2026.id(),
        }
    );
    assert_eq!(cli.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&cli.stdout).contains("anatomy"));
}
