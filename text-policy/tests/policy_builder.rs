#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used, clippy::single_range_in_vec_init)]

use text_policy::{
    Action, Attribution, BomMode, Budget, BuildError, DecidingTarget, Edition, EncodingErrorKind,
    Exhaustion, FitBoundary, Input, LimitBounds, MAX_POLICY_INT, Outcome, PackId, PackSet, Policy,
    PolicyBuilder, PresetId, RefusalClass, RefusalReason, Repertoire, ReportOptions, RuleId, Unit,
};

const ED: Edition = Edition::U18_0_2026;

const UNITS: [Unit; 4] = [
    Unit::Bytes,
    Unit::Scalars,
    Unit::Utf16Units,
    Unit::Graphemes,
];

const MAX_100: LimitBounds = LimitBounds {
    min: None,
    max: Some(100),
};

const MAX_80: LimitBounds = LimitBounds {
    min: None,
    max: Some(80),
};

fn latin_repertoire() -> Repertoire {
    Repertoire::packs(PackId::LATIN_V1.into())
}

fn greek_repertoire() -> Repertoire {
    Repertoire::packs(PackId::GREEK_LIMITED_V1.into())
}

fn prose_max_100() -> Policy {
    PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(latin_repertoire())
        .limit(Unit::Graphemes, MAX_100)
        .build()
        .unwrap()
}

fn budget() -> Budget {
    Budget::new()
        .with_input_bytes(4096)
        .with_work(262_144)
        .with_output_bytes(4096)
}

#[test]
fn preset_expansions_are_sorted_repair_valid_and_build_exactly() {
    for &preset in PresetId::ALL {
        let expansion = preset.expansion();
        assert!(!expansion.is_empty(), "{preset}");
        for pair in expansion.windows(2) {
            if let [(a, _), (b, _)] = pair {
                assert!(a.as_str() < b.as_str(), "{preset}: {a} before {b}");
            }
        }
        for &(rule, action) in expansion {
            assert_ne!(action, Action::Permit, "{preset} lists {rule} as permit");
            if action == Action::Repair {
                assert!(rule.descriptor().is_repairable(), "{preset} repairs {rule}");
            }
        }

        let policy = PolicyBuilder::new(ED)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        assert_eq!(policy.rules().collect::<Vec<_>>(), expansion);
        assert_eq!(policy.preset(), Some(preset));
        for &rule in RuleId::ALL {
            let expected = expansion
                .iter()
                .find(|&&(listed, _)| listed == rule)
                .map_or(Action::Permit, |&(_, action)| action);
            assert_eq!(policy.action(rule), expected, "{preset} {rule}");
        }
    }
}

#[test]
fn into_builder_replaces_only_what_it_sets() {
    let base = prose_max_100();
    assert_eq!(base.preset(), Some(PresetId::PROSE_V1));
    assert_eq!(base.edition(), ED);
    assert_eq!(
        base.edition().digest(),
        "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded"
    );
    assert_eq!(base.clone().into_builder().build().unwrap(), base);

    // A new repertoire keeps the rules, limits, BOM handling and edition.
    let greek = base
        .clone()
        .into_builder()
        .repertoire(greek_repertoire())
        .build()
        .unwrap();
    assert_eq!(greek.preset(), Some(PresetId::PROSE_V1));
    assert_eq!(greek.repertoire(), &greek_repertoire());
    assert_eq!(greek.limit(Unit::Graphemes), MAX_100);
    assert_eq!(
        greek.rules().collect::<Vec<_>>(),
        PresetId::PROSE_V1.expansion()
    );
    assert_eq!(greek.bom(), BomMode::Text);
    assert_eq!(greek.edition(), ED);

    // Calls that set different things commute.
    let greek_80_a = base
        .clone()
        .into_builder()
        .repertoire(greek_repertoire())
        .limit(Unit::Graphemes, MAX_80)
        .build()
        .unwrap();
    let greek_80_b = base
        .clone()
        .into_builder()
        .limit(Unit::Graphemes, MAX_80)
        .repertoire(greek_repertoire())
        .build()
        .unwrap();
    assert_eq!(greek_80_a, greek_80_b);
    assert_eq!(greek_80_a.preset(), Some(PresetId::PROSE_V1));
    assert_eq!(greek_80_a.repertoire(), &greek_repertoire());
    assert_eq!(greek_80_a.limit(Unit::Graphemes), MAX_80);

    let unrestricted = base
        .clone()
        .into_builder()
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(unrestricted.preset(), Some(PresetId::PROSE_V1));
    assert!(unrestricted.repertoire().is_unrestricted());
    assert_eq!(unrestricted.limit(Unit::Graphemes), MAX_100);

    // Setting the same thing twice keeps the last setting.
    let twice = base
        .clone()
        .into_builder()
        .limit(Unit::Graphemes, MAX_80)
        .limit(Unit::Graphemes, MAX_100)
        .repertoire(greek_repertoire())
        .repertoire(latin_repertoire())
        .bom(BomMode::StripEncodedSignature)
        .bom(BomMode::Text)
        .build()
        .unwrap();
    assert_eq!(twice, base);

    // A limit replaces both bounds of its unit.
    let min_only = base
        .into_builder()
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .build()
        .unwrap();
    assert_eq!(
        min_only.limit(Unit::Graphemes),
        LimitBounds {
            min: Some(1),
            max: None,
        }
    );
}

#[test]
fn independent_settings_commute_and_rules_list_in_id_order() {
    let bytes_96 = LimitBounds {
        min: None,
        max: Some(96),
    };
    let graphemes_1 = LimitBounds {
        min: Some(1),
        max: None,
    };
    let first = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Bytes, bytes_96)
        .limit(Unit::Graphemes, graphemes_1)
        .build()
        .unwrap();
    let second = PolicyBuilder::new(ED)
        .limit(Unit::Graphemes, graphemes_1)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Bytes, bytes_96)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();

    assert_eq!(first, second);
    assert_eq!(first.as_str(), second.as_str());
    assert_eq!(first.preset(), None);
    assert_eq!(first.bom(), BomMode::Text);
    assert_eq!(
        first.rules().collect::<Vec<_>>(),
        [
            (RuleId::BIDI_CONTROLS_V1, Action::Reject),
            (RuleId::CONTROLS_V1, Action::Reject),
            (RuleId::NON_NFC_V1, Action::Repair),
        ]
    );
    assert_eq!(first.limit(Unit::Bytes), bytes_96);
    assert_eq!(first.limit(Unit::Graphemes), graphemes_1);
    assert!(first.limit(Unit::Scalars).is_empty());
    assert!(first.limit(Unit::Utf16Units).is_empty());
}

#[test]
fn an_action_replaces_one_rule_and_the_label_follows_the_rule_map() {
    let base = prose_max_100();
    let graphemes_1_100 = LimitBounds {
        min: Some(1),
        max: Some(100),
    };

    // Removing a preset rule and setting its own action back restores the preset; the BOM
    // handling and limits do not affect the label.
    let restored = base
        .clone()
        .into_builder()
        .action(RuleId::CR_V1, Action::Permit)
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Permit)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .bom(BomMode::StripEncodedSignature)
        .limit(Unit::Graphemes, graphemes_1_100)
        .build()
        .unwrap();
    assert_eq!(restored.preset(), Some(PresetId::PROSE_V1));
    assert_eq!(restored.bom(), BomMode::StripEncodedSignature);
    assert_eq!(restored.limit(Unit::Graphemes), graphemes_1_100);

    // The last action for a rule wins.
    let removed = base
        .clone()
        .into_builder()
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::CR_V1, Action::Permit)
        .build()
        .unwrap();
    assert_eq!(removed.action(RuleId::CR_V1), Action::Permit);
    assert_eq!(removed.preset(), None);
    let rejected = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::CR_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        rejected.rules().collect::<Vec<_>>(),
        [(RuleId::CR_V1, Action::Reject)]
    );

    // Changing a preset rule's action leaves the preset.
    let changed = base
        .clone()
        .into_builder()
        .action(RuleId::CR_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(changed.preset(), None);
    assert_eq!(changed.action(RuleId::CR_V1), Action::Reject);

    // Permit for a rule the policy does not set changes nothing.
    assert_eq!(
        base.clone()
            .into_builder()
            .action(RuleId::EMOJI_V1, Action::Permit)
            .build()
            .unwrap(),
        base
    );

    // Adding a rule leaves the preset; removing it again returns to the preset.
    let with_emoji = base
        .clone()
        .into_builder()
        .action(RuleId::EMOJI_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(with_emoji.preset(), None);
    let without_emoji = with_emoji
        .into_builder()
        .action(RuleId::EMOJI_V1, Action::Permit)
        .build()
        .unwrap();
    assert_eq!(without_emoji, base);
    assert_eq!(without_emoji.preset(), Some(PresetId::PROSE_V1));

    // Setting every preset rule one by one gives the preset's policy and label.
    for &preset in PresetId::ALL {
        let mut custom = PolicyBuilder::new(ED).repertoire(latin_repertoire());
        for &(rule, action) in preset.expansion() {
            custom = custom.action(rule, action);
        }
        let custom = custom.build().unwrap();
        assert_eq!(custom.preset(), Some(preset));
        assert_eq!(
            custom,
            PolicyBuilder::new(ED)
                .preset(preset)
                .repertoire(latin_repertoire())
                .build()
                .unwrap()
        );
    }
}

#[test]
fn a_preset_replaces_the_whole_rule_map() {
    let prose = PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let after_action = PolicyBuilder::new(ED)
        .action(RuleId::EMOJI_V1, Action::Reject)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(after_action, prose);
    assert_eq!(after_action.action(RuleId::EMOJI_V1), Action::Permit);
    let after_label = PolicyBuilder::new(ED)
        .preset(PresetId::LABEL_V1)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(after_label, prose);
    assert_eq!(after_label.action(RuleId::BLANK_V1), Action::Permit);
}

#[test]
fn presets_keep_their_label_across_repertoires_limits_and_bom() {
    let graphemes_1_80 = LimitBounds {
        min: Some(1),
        max: Some(80),
    };
    for &preset in PresetId::ALL {
        for repertoire in [latin_repertoire(), Repertoire::unrestricted()] {
            let policy = PolicyBuilder::new(ED)
                .preset(preset)
                .repertoire(repertoire.clone())
                .limit(Unit::Graphemes, graphemes_1_80)
                .bom(BomMode::StripEncodedSignature)
                .build()
                .unwrap();
            assert_eq!(policy.preset(), Some(preset));
            assert_eq!(policy.repertoire(), &repertoire);
            let parsed = Policy::parse(policy.as_str()).unwrap();
            assert_eq!(parsed, policy);
            assert_eq!(parsed.preset(), Some(preset));

            let switched = policy
                .clone()
                .into_builder()
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap();
            assert_eq!(switched.preset(), Some(preset));
            assert!(switched.repertoire().is_unrestricted());
            assert_eq!(switched.limit(Unit::Graphemes), graphemes_1_80);
            assert_eq!(switched.bom(), BomMode::StripEncodedSignature);

            let back = switched
                .clone()
                .into_builder()
                .action(RuleId::PASTE_DEBRIS_V1, Action::Permit)
                .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
                .repertoire(repertoire)
                .build()
                .unwrap();
            assert_eq!(back, policy);

            let dropped = switched
                .into_builder()
                .action(RuleId::DETACHED_MARKS_V1, Action::Permit)
                .build()
                .unwrap();
            assert_eq!(dropped.preset(), None);
        }
    }
}

#[test]
fn building_needs_a_repertoire_repairable_rules_and_ordered_limits() {
    assert_eq!(
        PolicyBuilder::new(ED)
            .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
            .build(),
        Err(BuildError::MissingRepertoire)
    );
    assert_eq!(
        PolicyBuilder::new(ED).preset(PresetId::PROSE_V1).build(),
        Err(BuildError::MissingRepertoire)
    );

    for &rule in RuleId::ALL {
        let repaired = PolicyBuilder::new(ED)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Repair)
            .build();
        if rule.descriptor().is_repairable() {
            assert_eq!(repaired.unwrap().action(rule), Action::Repair);
        } else {
            assert_eq!(repaired, Err(BuildError::NoRepair(rule)));
        }
    }
    assert_eq!(
        prose_max_100()
            .into_builder()
            .action(RuleId::EMOJI_V1, Action::Repair)
            .build(),
        Err(BuildError::NoRepair(RuleId::EMOJI_V1))
    );

    for unit in UNITS {
        assert_eq!(
            PolicyBuilder::new(ED)
                .repertoire(Repertoire::unrestricted())
                .limit(
                    unit,
                    LimitBounds {
                        min: Some(5),
                        max: Some(4),
                    },
                )
                .build(),
            Err(BuildError::ConflictingLimits(unit))
        );
        assert_eq!(
            PolicyBuilder::new(ED)
                .preset(PresetId::PROSE_V1)
                .repertoire(latin_repertoire())
                .limit(
                    unit,
                    LimitBounds {
                        min: Some(2),
                        max: Some(1),
                    },
                )
                .build(),
            Err(BuildError::ConflictingLimits(unit))
        );
    }
    assert_eq!(
        prose_max_100()
            .into_builder()
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: Some(101),
                    max: Some(100),
                },
            )
            .build(),
        Err(BuildError::ConflictingLimits(Unit::Graphemes))
    );
}

#[test]
fn a_zero_minimum_is_a_limit_and_empty_bounds_remove_one() {
    let base = prose_max_100();
    let zero_min = base
        .clone()
        .into_builder()
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(0),
                max: None,
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(0),
                max: Some(100),
            },
        )
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(0),
            },
        )
        .build()
        .unwrap();
    assert_eq!(
        zero_min.limit(Unit::Bytes),
        LimitBounds {
            min: Some(0),
            max: None,
        }
    );
    assert_eq!(
        zero_min.limit(Unit::Graphemes),
        LimitBounds {
            min: Some(0),
            max: Some(100),
        }
    );
    assert_eq!(
        zero_min.limit(Unit::Scalars),
        LimitBounds {
            min: None,
            max: Some(0),
        }
    );
    assert_ne!(zero_min, base);
    assert_eq!(Policy::parse(zero_min.as_str()).unwrap(), zero_min);

    // Setting what the policy already has gives an equal policy.
    let same = zero_min
        .clone()
        .into_builder()
        .repertoire(latin_repertoire())
        .bom(BomMode::Text)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(0),
                max: None,
            },
        )
        .action(RuleId::CR_V1, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(same, zero_min);

    let cleared = zero_min
        .into_builder()
        .limit(Unit::Bytes, LimitBounds::empty())
        .limit(Unit::Scalars, LimitBounds::empty())
        .limit(Unit::Graphemes, MAX_100)
        .build()
        .unwrap();
    assert_eq!(cleared, base);
}

#[test]
fn limits_up_to_max_policy_int_build_and_round_trip() {
    for unit in UNITS {
        let exact = LimitBounds {
            min: Some(MAX_POLICY_INT),
            max: Some(MAX_POLICY_INT),
        };
        assert!(exact.is_valid());

        let custom = PolicyBuilder::new(ED)
            .repertoire(Repertoire::unrestricted())
            .limit(unit, exact)
            .build()
            .unwrap();
        assert_eq!(custom.limit(unit), exact);
        assert_eq!(Policy::parse(custom.as_str()).unwrap(), custom);

        let preset = PolicyBuilder::new(ED)
            .preset(PresetId::PROSE_V1)
            .repertoire(latin_repertoire())
            .limit(unit, exact)
            .build()
            .unwrap();
        assert_eq!(preset.preset(), Some(PresetId::PROSE_V1));
        assert_eq!(Policy::parse(preset.as_str()).unwrap(), preset);

        let derived = preset
            .clone()
            .into_builder()
            .repertoire(greek_repertoire())
            .build()
            .unwrap();
        assert_eq!(derived.limit(unit), exact);
        assert_eq!(Policy::parse(derived.as_str()).unwrap(), derived);

        for bad in [MAX_POLICY_INT + 1, u64::MAX] {
            for bounds in [
                LimitBounds {
                    min: Some(bad),
                    max: None,
                },
                LimitBounds {
                    min: None,
                    max: Some(bad),
                },
            ] {
                assert!(!bounds.is_valid());
                assert_eq!(
                    PolicyBuilder::new(ED)
                        .repertoire(Repertoire::unrestricted())
                        .limit(unit, bounds)
                        .build(),
                    Err(BuildError::LimitOutOfRange(unit))
                );
                assert_eq!(
                    PolicyBuilder::new(ED)
                        .preset(PresetId::PROSE_V1)
                        .repertoire(latin_repertoire())
                        .limit(unit, bounds)
                        .build(),
                    Err(BuildError::LimitOutOfRange(unit))
                );
                assert_eq!(
                    preset.clone().into_builder().limit(unit, bounds).build(),
                    Err(BuildError::LimitOutOfRange(unit))
                );
            }
        }
    }
}

#[test]
fn parsed_pinned_strings_evaluate_like_the_built_policies() {
    let prose = PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(latin_repertoire())
        .build()
        .unwrap();
    let label = PolicyBuilder::new(ED)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::GREEK_LIMITED_V1, PackId::LATIN_V1]).unwrap(),
        ))
        .limit(Unit::Graphemes, MAX_80)
        .build()
        .unwrap();
    let custom = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(96),
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .build()
        .unwrap();
    assert_eq!(prose.preset(), Some(PresetId::PROSE_V1));
    assert_eq!(label.preset(), Some(PresetId::LABEL_V1));
    assert_eq!(custom.preset(), None);

    let x81 = "x".repeat(81);
    let a97 = "a".repeat(97);
    let cases: [(&Policy, &[&[u8]]); 3] = [
        (&prose, &[b"Hello e\xCC\x81\r\n", b"p\xD0\xB0ypal", b"\xFF"]),
        (
            &label,
            &["\tΑθήνα e\u{0301} ".as_bytes(), b"a  b", x81.as_bytes()],
        ),
        (
            &custom,
            &[
                b"",
                "e\u{0301}".as_bytes(),
                "a\u{202E}".as_bytes(),
                a97.as_bytes(),
            ],
        ),
    ];
    for (policy, inputs) in cases {
        let parsed = Policy::parse(policy.as_str()).unwrap();
        assert_eq!(&parsed, policy);
        assert_eq!(parsed.preset(), policy.preset());
        for &input in inputs {
            let built = policy.evaluate_with_options(
                Input::utf8_bytes(input),
                budget(),
                &ReportOptions::default(),
            );
            let read = parsed.evaluate_with_options(
                Input::utf8_bytes(input),
                budget(),
                &ReportOptions::default(),
            );
            assert_eq!(built.outcome(), read.outcome());
            assert_eq!(built.edition(), ED);
            assert_eq!(read.edition(), ED);
        }
    }
}

#[test]
fn a_derived_policy_keeps_bom_handling_and_limits() {
    let strip = PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(latin_repertoire())
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .bom(BomMode::StripEncodedSignature)
        .build()
        .unwrap();

    let greek = strip
        .clone()
        .into_builder()
        .repertoire(greek_repertoire())
        .build()
        .unwrap();
    assert_eq!(greek.preset(), Some(PresetId::PROSE_V1));
    assert_eq!(greek.bom(), BomMode::StripEncodedSignature);
    assert_eq!(greek.limit(Unit::Graphemes).min, Some(2));
    assert_eq!(greek.repertoire(), &greek_repertoire());

    let without_cr = strip
        .clone()
        .into_builder()
        .action(RuleId::CR_V1, Action::Permit)
        .build()
        .unwrap();
    assert_eq!(without_cr.preset(), None);

    let unrestricted = strip
        .into_builder()
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(unrestricted.preset(), Some(PresetId::PROSE_V1));
    assert_eq!(unrestricted.bom(), BomMode::StripEncodedSignature);
    assert_eq!(unrestricted.limit(Unit::Graphemes).min, Some(2));
    assert!(unrestricted.repertoire().is_unrestricted());
    let derived_eval = unrestricted.evaluate_with_options("a", budget(), &ReportOptions::default());
    let Outcome::Refuse(refusal) = derived_eval.outcome() else {
        panic!("expected refusal, got {derived_eval:?}");
    };
    assert_eq!(
        refusal.deciding_refusal().class(),
        RefusalClass::MinLimitNotMet
    );
    assert_eq!(
        refusal.deciding_refusal().target(),
        &DecidingTarget::MinLimit {
            unit: Unit::Graphemes,
            bound: 2,
        }
    );
    assert!(matches!(
        refusal.reason(),
        RefusalReason::MinLimitNotMet(v)
            if v.unit() == Unit::Graphemes && v.min() == 2 && v.actual() == 1
    ));
}

#[test]
fn strip_encoded_signature_handles_raw_bytes_str_double_bom_and_tight_budgets() {
    let budget = budget();

    let strip_prose = PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(latin_repertoire())
        .bom(BomMode::StripEncodedSignature)
        .build()
        .unwrap();

    // 1. Raw bytes with leading UTF-8 BOM: consumed_signature is 0..3, not a repair.
    let single_bom = strip_prose.evaluate_with_options(
        Input::utf8_bytes(b"\xEF\xBB\xBFa\r"),
        budget,
        &ReportOptions::default(),
    );
    let Outcome::Pass(single_acc) = single_bom.outcome() else {
        panic!("expected pass, got {single_bom:?}");
    };
    assert_eq!(single_acc.as_str(), "a\n");
    assert_eq!(
        single_acc.consumed_signature().map(|s| s.start()..s.end()),
        Some(0..3)
    );
    assert_eq!(
        single_acc
            .ledger()
            .records()
            .iter()
            .map(|r| {
                let Attribution::Exact(src) = r.attribution() else {
                    panic!("expected exact attribution: {:?}", r.attribution());
                };
                (r.rule(), src.start()..src.end())
            })
            .collect::<Vec<_>>(),
        [(RuleId::CR_V1, 4..5)]
    );

    // 2. Double BOM on raw bytes: first 0..3 is signature, second 3..6 is decoded text (paste-debris@1).
    let double_bom = strip_prose.evaluate_with_options(
        Input::utf8_bytes(b"\xEF\xBB\xBF\xEF\xBB\xBFa"),
        budget,
        &ReportOptions::default(),
    );
    let Outcome::Pass(double_acc) = double_bom.outcome() else {
        panic!("expected pass, got {double_bom:?}");
    };
    assert_eq!(double_acc.as_str(), "a");
    assert_eq!(
        double_acc.consumed_signature().map(|s| s.start()..s.end()),
        Some(0..3)
    );
    assert_eq!(
        double_acc
            .ledger()
            .records()
            .iter()
            .map(|r| {
                let Attribution::Exact(src) = r.attribution() else {
                    panic!("expected exact attribution: {:?}", r.attribution());
                };
                (r.rule(), src.start()..src.end())
            })
            .collect::<Vec<_>>(),
        [(RuleId::PASTE_DEBRIS_V1, 3..6)]
    );

    // 3. &str input never strips U+FEFF even with StripEncodedSignature.
    let decoded_str =
        strip_prose.evaluate_with_options("\u{FEFF}a", budget, &ReportOptions::default());
    let Outcome::Pass(decoded_acc) = decoded_str.outcome() else {
        panic!("expected pass, got {decoded_str:?}");
    };
    assert_eq!(decoded_acc.as_str(), "a");
    assert_eq!(decoded_acc.consumed_signature(), None);
    assert_eq!(
        decoded_acc
            .ledger()
            .records()
            .iter()
            .map(|r| {
                let Attribution::Exact(src) = r.attribution() else {
                    panic!("expected exact attribution: {:?}", r.attribution());
                };
                (r.rule(), src.start()..src.end())
            })
            .collect::<Vec<_>>(),
        [(RuleId::PASTE_DEBRIS_V1, 0..3)]
    );

    // 4. Rule refusal and invalid UTF-8 after stripped BOM shift source offsets by +3.
    let reject_paste = PolicyBuilder::new(ED)
        .bom(BomMode::StripEncodedSignature)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Reject)
        .build()
        .unwrap();
    let refused_double = reject_paste.evaluate_with_options(
        Input::utf8_bytes(b"\xEF\xBB\xBF\xEF\xBB\xBFa"),
        budget,
        &ReportOptions::default(),
    );
    let Outcome::Refuse(refusal) = refused_double.outcome() else {
        panic!("expected refusal, got {refused_double:?}");
    };
    assert_eq!(refusal.deciding_refusal().class(), RefusalClass::Rule);
    assert_eq!(
        refusal.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::PASTE_DEBRIS_V1)
    );
    assert_eq!(
        refusal.consumed_signature().map(|s| s.start()..s.end()),
        Some(0..3)
    );
    assert!(matches!(
        refusal.attribution(),
        Attribution::Exact(s) if s.start() == 3 && s.end() == 6
    ));

    let refused_str =
        reject_paste.evaluate_with_options("\u{FEFF}a", budget, &ReportOptions::default());
    let Outcome::Refuse(ref_str) = refused_str.outcome() else {
        panic!("expected refusal, got {refused_str:?}");
    };
    assert_eq!(ref_str.consumed_signature(), None);
    assert!(matches!(
        ref_str.attribution(),
        Attribution::Exact(s) if s.start() == 0 && s.end() == 3
    ));

    let invalid_after_bom = strip_prose.evaluate_with_options(
        Input::utf8_bytes(b"\xEF\xBB\xBF\xFFa"),
        budget,
        &ReportOptions::default(),
    );
    let Outcome::Refuse(invalid_refusal) = invalid_after_bom.outcome() else {
        panic!("expected invalid encoding, got {invalid_after_bom:?}");
    };
    assert_eq!(
        invalid_refusal.deciding_refusal().class(),
        RefusalClass::InvalidEncoding
    );
    assert_eq!(
        invalid_refusal
            .consumed_signature()
            .map(|s| s.start()..s.end()),
        Some(0..3)
    );
    assert!(matches!(
        invalid_refusal.reason(),
        RefusalReason::InvalidEncoding(failure) if failure.kind() == EncodingErrorKind::InvalidUtf8
    ));
    assert!(matches!(
        invalid_refusal.attribution(),
        Attribution::Exact(s) if s.start() == 3 && s.end() == 4
    ));

    // 5. Truncated BOM bytes are invalid UTF-8, not stripped.
    let truncated = strip_prose.evaluate_with_options(
        Input::utf8_bytes(b"\xEF\xBB"),
        budget,
        &ReportOptions::default(),
    );
    let Outcome::Refuse(trunc_refusal) = truncated.outcome() else {
        panic!("expected invalid encoding, got {truncated:?}");
    };
    assert_eq!(
        trunc_refusal.deciding_refusal().class(),
        RefusalClass::InvalidEncoding
    );
    assert_eq!(trunc_refusal.consumed_signature(), None);
    assert!(matches!(
        trunc_refusal.attribution(),
        Attribution::Exact(s) if s.start() == 0 && s.end() == 2
    ));

    // 6. Tight input_bytes budget (< 3) does not consume a partial signature.
    for cap in [0, 1, 2] {
        let short = strip_prose.evaluate_with_options(
            Input::utf8_bytes(b"\xEF\xBB\xBFa"),
            budget.with_input_bytes(cap),
            &ReportOptions::default(),
        );
        assert_eq!(
            short.outcome(),
            &Outcome::Incomplete(Exhaustion::InputBytes)
        );
        assert_eq!(short.report().input_counts(), None);
    }

    // 7. Exact 3-byte BOM-only input passes with empty output and consumed_signature 0..3.
    let bom_only = strip_prose.evaluate_with_options(
        Input::utf8_bytes(b"\xEF\xBB\xBF"),
        budget.with_input_bytes(3),
        &ReportOptions::default(),
    );
    let Outcome::Pass(bom_acc) = bom_only.outcome() else {
        panic!("expected pass, got {bom_only:?}");
    };
    assert_eq!(bom_acc.as_str(), "");
    assert_eq!(
        bom_acc.consumed_signature().map(|s| s.start()..s.end()),
        Some(0..3)
    );
}

#[test]
fn core_min_and_max_limits_follow_unit_order_and_maxima_precede_minima() {
    let budget = budget();
    let min_2 = LimitBounds {
        min: Some(2),
        max: None,
    };
    let min_3 = LimitBounds {
        min: Some(3),
        max: None,
    };
    let max_0 = LimitBounds {
        min: None,
        max: Some(0),
    };

    // Examples from spec/core-1.md tie-break section:
    // "a" with min(scalars, 2) and min(graphemes, 2) -> MinLimit(scalars, 2).
    let scalars_before_graphemes = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .limit(Unit::Graphemes, min_2)
        .limit(Unit::Scalars, min_2)
        .build()
        .unwrap();
    let res =
        scalars_before_graphemes.evaluate_with_options("a", budget, &ReportOptions::default());
    let Outcome::Refuse(refusal) = res.outcome() else {
        panic!("expected refusal, got {res:?}");
    };
    assert_eq!(
        refusal.deciding_refusal().class(),
        RefusalClass::MinLimitNotMet
    );
    assert_eq!(
        refusal.deciding_refusal().target(),
        &DecidingTarget::MinLimit {
            unit: Unit::Scalars,
            bound: 2,
        }
    );
    assert!(matches!(
        refusal.reason(),
        RefusalReason::MinLimitNotMet(v)
            if v.unit() == Unit::Scalars && v.min() == 2 && v.actual() == 1
    ));
    assert!(matches!(
        refusal.attribution(),
        Attribution::Exact(s) if s.start() == 0 && s.end() == 1
    ));

    // "a" with min(bytes, 2) and max(graphemes, 0) -> MaxLimit(graphemes, 0).
    let max_before_min = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .limit(Unit::Bytes, min_2)
        .limit(Unit::Graphemes, max_0)
        .build()
        .unwrap();
    let res = max_before_min.evaluate_with_options("a", budget, &ReportOptions::default());
    let Outcome::Refuse(refusal) = res.outcome() else {
        panic!("expected refusal, got {res:?}");
    };
    assert_eq!(
        refusal.deciding_refusal().class(),
        RefusalClass::MaxLimitExceeded
    );
    assert_eq!(
        refusal.deciding_refusal().target(),
        &DecidingTarget::MaxLimit {
            unit: Unit::Graphemes,
            bound: 0,
        }
    );
    assert!(matches!(
        refusal.reason(),
        RefusalReason::MaxLimitExceeded(v)
            if v.unit() == Unit::Graphemes && v.max() == 0 && v.fit_boundary() == FitBoundary::NoFit
    ));
    assert_eq!(
        res.report()
            .limits()
            .iter()
            .filter(|r| r.max().is_some() && r.actual() > r.max())
            .map(|r| r.unit())
            .collect::<Vec<_>>(),
        [Unit::Graphemes]
    );

    // Repaired text ("e\u{0301}" -> "é": 2 bytes, 1 scalar, 1 utf16, 1 grapheme):
    // test unit order bytes > scalars > utf16 > graphemes for minima, and maxima-before-minima.
    let repaired_min_bytes = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Graphemes, min_2)
        .limit(Unit::Utf16Units, min_2)
        .limit(Unit::Scalars, min_2)
        .limit(Unit::Bytes, min_3)
        .build()
        .unwrap();
    let bytes_eval =
        repaired_min_bytes.evaluate_with_options("e\u{0301}", budget, &ReportOptions::default());
    let Outcome::Refuse(bytes_refusal) = bytes_eval.outcome() else {
        panic!("expected refusal, got {bytes_eval:?}");
    };
    assert_eq!(
        bytes_refusal.deciding_refusal().target(),
        &DecidingTarget::MinLimit {
            unit: Unit::Bytes,
            bound: 3,
        }
    );
    assert!(matches!(
        bytes_refusal.reason(),
        RefusalReason::MinLimitNotMet(v)
            if v.unit() == Unit::Bytes && v.min() == 3 && v.actual() == 2
    ));

    let repaired_min_utf16 = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Graphemes, min_2)
        .limit(Unit::Utf16Units, min_2)
        .build()
        .unwrap();
    let utf16_eval =
        repaired_min_utf16.evaluate_with_options("e\u{0301}", budget, &ReportOptions::default());
    let Outcome::Refuse(utf16_refusal) = utf16_eval.outcome() else {
        panic!("expected refusal, got {utf16_eval:?}");
    };
    assert_eq!(
        utf16_refusal.deciding_refusal().target(),
        &DecidingTarget::MinLimit {
            unit: Unit::Utf16Units,
            bound: 2,
        }
    );
    assert!(matches!(
        utf16_refusal.reason(),
        RefusalReason::MinLimitNotMet(v)
            if v.unit() == Unit::Utf16Units && v.min() == 2 && v.actual() == 1
    ));

    let repaired_min_graphemes = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Graphemes, min_2)
        .build()
        .unwrap();
    let pass = repaired_min_graphemes.evaluate_with_options(
        "e\u{0301}a",
        budget,
        &ReportOptions::default(),
    );
    assert!(matches!(pass.outcome(), Outcome::Pass(_)));
    assert_eq!(pass.accepted().unwrap().as_str(), "éa");

    // Budget monotonicity when a repaired policy has both min(bytes) and max(graphemes):
    // low work budgets must return Incomplete(Work) rather than deciding MinLimit early.
    let repaired_max_and_min = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Bytes, min_3)
        .limit(Unit::Graphemes, max_0)
        .build()
        .unwrap();
    let mut saw_incomplete = false;
    let mut saw_limits = false;
    for work in 0..=64 {
        let step = repaired_max_and_min.evaluate_with_options(
            "e\u{0301}",
            budget.with_work(work),
            &ReportOptions::default(),
        );
        if step.outcome() == &Outcome::Incomplete(Exhaustion::Work) {
            assert!(!saw_limits, "outcome regressed at work={work}");
            saw_incomplete = true;
        } else {
            let Outcome::Refuse(limit_refusal) = step.outcome() else {
                panic!("expected refusal at work={work}, got {step:?}");
            };
            assert_eq!(
                limit_refusal.deciding_refusal().class(),
                RefusalClass::MaxLimitExceeded,
                "work={work}"
            );
            assert_eq!(
                limit_refusal.deciding_refusal().target(),
                &DecidingTarget::MaxLimit {
                    unit: Unit::Graphemes,
                    bound: 0,
                }
            );
            saw_limits = true;
        }
    }
    assert!(saw_incomplete && saw_limits);
}

#[test]
fn strip_encoded_signature_keeps_original_coordinates() {
    let budget = budget();
    let opts = ReportOptions::new();

    // 1. StripEncodedSignature on EF BB BF + "abcdef" reports the signature at [0, 3).
    let strip_only = PolicyBuilder::new(ED)
        .bom(BomMode::StripEncodedSignature)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let res =
        strip_only.evaluate_with_options(Input::utf8_bytes(b"\xEF\xBB\xBFabcdef"), budget, &opts);
    let Outcome::Pass(acc) = res.outcome() else {
        panic!("expected pass, got {res:?}");
    };
    assert_eq!(acc.as_str(), "abcdef");
    assert_eq!(
        acc.consumed_signature().map(|s| s.start()..s.end()),
        Some(0..3)
    );

    // BomMode::Text preserves U+FEFF.
    let keep_bom = PolicyBuilder::new(ED)
        .bom(BomMode::Text)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let kept =
        keep_bom.evaluate_with_options(Input::utf8_bytes(b"\xEF\xBB\xBFabcdef"), budget, &opts);
    let Outcome::Pass(kept_acc) = kept.outcome() else {
        panic!("expected pass, got {kept:?}");
    };
    assert_eq!(kept_acc.as_str(), "\u{FEFF}abcdef");
    assert_eq!(kept_acc.consumed_signature(), None);

    // 2. Composed BOM strip + non-nfc@1 repair attributes the repair to original bytes [3, 6).
    let strip_nfc = PolicyBuilder::new(ED)
        .bom(BomMode::StripEncodedSignature)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let nfc_res = strip_nfc.evaluate_with_options(
        Input::utf8_bytes(b"\xEF\xBB\xBFe\xCC\x81 @name"),
        budget,
        &opts,
    );
    let Outcome::Pass(nfc_acc) = nfc_res.outcome() else {
        panic!("expected pass, got {nfc_res:?}");
    };
    assert_eq!(nfc_acc.as_str(), "é @name");
    assert_eq!(
        nfc_acc.consumed_signature().map(|s| s.start()..s.end()),
        Some(0..3)
    );
    assert_eq!(
        nfc_acc
            .ledger()
            .records()
            .iter()
            .map(|r| {
                let Attribution::Exact(s) = r.attribution() else {
                    panic!("expected exact attribution: {:?}", r.attribution());
                };
                (r.rule(), s.start()..s.end())
            })
            .collect::<Vec<_>>(),
        [(RuleId::NON_NFC_V1, 3..6)]
    );
}
