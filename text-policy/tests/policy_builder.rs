#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used, clippy::single_range_in_vec_init)]

use text_policy::{
    Accepted, Action, Admission, Attribution, BomMode, BuildError, CheckPoint, Direction, Edition,
    EncodingErrorKind, IngressInfo, Input, LimitBounds, Location, MAX_POLICY_INT, MatchKind,
    OperationError, Options, PackId, PackSet, Policy, PolicyBuilder, PresetId, Reason, Refused,
    Repertoire, RuleId, Unit,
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
    Repertoire::packs(PackId::LATIN_TEXT_V1.into())
}

fn greek_repertoire() -> Repertoire {
    Repertoire::packs(PackId::GREEK_TEXT_V1.into())
}

fn prose_max_100() -> Policy {
    PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(latin_repertoire())
        .limit(Unit::Graphemes, MAX_100)
        .build()
        .unwrap()
}

const OPTIONS: Options = Options::for_max_input(4096);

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
                assert!(rule.repair_impact().is_some(), "{preset} repairs {rule}");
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
    assert_eq!(unrestricted.repertoire().pack_set(), None);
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
        let mut custom = PolicyBuilder::new(ED)
            .repertoire(latin_repertoire())
            .bom(preset.bom());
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
            assert_eq!(switched.repertoire().pack_set(), None);
            assert_eq!(switched.limit(Unit::Graphemes), graphemes_1_80);
            assert_eq!(switched.bom(), BomMode::StripEncodedSignature);

            let [(rule, action), ..] = preset.expansion() else {
                panic!("{preset} sets no rule");
            };
            let back = switched
                .clone()
                .into_builder()
                .action(*rule, Action::Permit)
                .action(*rule, *action)
                .repertoire(repertoire)
                .build()
                .unwrap();
            assert_eq!(back, policy);

            let dropped = switched
                .into_builder()
                .action(*rule, Action::Permit)
                .build()
                .unwrap();
            assert_eq!(dropped.preset(), None);
        }
    }
}

#[test]
fn building_starts_unrestricted_and_needs_repairable_rules_and_ordered_limits() {
    assert_eq!(
        PolicyBuilder::new(ED).preset(PresetId::PROSE_V1).build(),
        PolicyBuilder::new(ED)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::unrestricted())
            .build()
    );

    for &rule in RuleId::ALL {
        let repaired = PolicyBuilder::new(ED)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Repair)
            .build();
        if rule.repair_impact().is_some() {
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

/// The admission of `input` under `policy` with [`OPTIONS`].
fn admit<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> Admission<'a> {
    policy.admit(input, &OPTIONS).unwrap()
}

fn passed<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> Accepted<'a> {
    match admit(policy, input) {
        Admission::Pass(accepted) => accepted,
        Admission::Refuse(refused) => panic!("expected a pass, got {refused:?}"),
    }
}

fn refused<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> Refused {
    match admit(policy, input) {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("expected a refusal, got {:?}", accepted.as_str()),
    }
}

/// Each violation's reason and location, in order.
fn witnesses(refused: &Refused) -> Vec<(Reason, Location<'_>)> {
    refused
        .violations()
        .iter()
        .map(|violation| (*violation.reason(), violation.location()))
        .collect()
}

/// Each violated length bound in order: unit, direction, bound and actual length.
fn limits(refused: &Refused) -> Vec<(Unit, Direction, u64, u64)> {
    refused
        .violations()
        .iter()
        .filter_map(|violation| match *violation.reason() {
            Reason::Limit {
                unit,
                direction,
                bound,
                actual,
            } => Some((unit, direction, bound, actual)),
            _ => None,
        })
        .collect()
}

fn exact(start: usize, end: usize) -> Location<'static> {
    Location::Exact(start..end)
}

/// Each repair's rule and exact original span.
fn repairs(accepted: &Accepted<'_>) -> Vec<(RuleId, std::ops::Range<usize>)> {
    accepted
        .repairs()
        .iter()
        .map(|r| {
            let Attribution::Exact(src) = r.source() else {
                panic!("expected exact attribution: {:?}", r.source());
            };
            (r.rule(), src)
        })
        .collect()
}

fn signature(ingress: &IngressInfo) -> Option<std::ops::Range<usize>> {
    ingress.consumed_signature()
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
            PackSet::new([PackId::GREEK_TEXT_V1, PackId::LATIN_TEXT_V1]).unwrap(),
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
        assert_eq!(parsed.edition(), ED);
        for &input in inputs {
            let built = admit(policy, Input::utf8_bytes(input));
            let read = admit(&parsed, Input::utf8_bytes(input));
            assert_eq!(built, read);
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
    assert_eq!(unrestricted.repertoire().pack_set(), None);
    let refusal = refused(&unrestricted, "a");
    assert_eq!(refusal.at(), CheckPoint::Output);
    assert_eq!(
        witnesses(&refusal),
        [(
            Reason::Limit {
                unit: Unit::Graphemes,
                direction: Direction::Min,
                bound: 2,
                actual: 1,
            },
            Location::WholeField
        )]
    );
}

#[test]
fn strip_encoded_signature_handles_raw_bytes_str_double_bom_and_tight_budgets() {
    let strip_prose = PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(latin_repertoire())
        .bom(BomMode::StripEncodedSignature)
        .build()
        .unwrap();

    // 1. Raw bytes with leading UTF-8 BOM: the consumed signature is 0..3, not a repair.
    let single = passed(&strip_prose, Input::utf8_bytes(b"\xEF\xBB\xBFa\r"));
    assert_eq!(single.as_str(), "a\n");
    assert_eq!(signature(single.ingress()), Some(0..3));
    assert_eq!(repairs(&single), [(RuleId::CR_V1, 4..5)]);

    // 2. Double BOM on raw bytes: the first, 0..3, is the signature; the second, 3..6, is
    // decoded text, no signature, which paste-debris@1 leaves and invisibles@1 refuses.
    let double = refused(
        &strip_prose,
        Input::utf8_bytes(b"\xEF\xBB\xBF\xEF\xBB\xBFa"),
    );
    assert_eq!(signature(double.ingress()), Some(0..3));
    let feff = MatchKind::Scalar {
        scalar: '\u{FEFF}',
        classes: ED.classes('\u{FEFF}'),
    };
    assert_eq!(
        witnesses(&double),
        [(
            Reason::Rule {
                id: RuleId::INVISIBLES_V1,
                kind: feff,
            },
            exact(3, 6)
        )]
    );

    // 3. &str input never strips U+FEFF even with StripEncodedSignature.
    let decoded = passed(&strip_prose, "\u{FEFF}a");
    assert_eq!(decoded.as_str(), "a");
    assert_eq!(decoded.ingress().consumed_signature(), None);
    assert_eq!(repairs(&decoded), [(RuleId::PASTE_DEBRIS_V1, 0..3)]);

    // 4. Rule refusal and invalid UTF-8 after a stripped BOM shift source offsets by +3.
    let reject_paste = PolicyBuilder::new(ED)
        .bom(BomMode::StripEncodedSignature)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Reject)
        .build()
        .unwrap();
    let debris = Reason::Rule {
        id: RuleId::PASTE_DEBRIS_V1,
        kind: feff,
    };
    let zwsp = Reason::Rule {
        id: RuleId::PASTE_DEBRIS_V1,
        kind: MatchKind::Scalar {
            scalar: '\u{200B}',
            classes: ED.classes('\u{200B}'),
        },
    };
    let refusal = refused(
        &reject_paste,
        Input::utf8_bytes(b"\xEF\xBB\xBFa\xE2\x80\x8Bb"),
    );
    assert_eq!(refusal.at(), CheckPoint::Candidate);
    assert_eq!(signature(refusal.ingress()), Some(0..3));
    assert_eq!(witnesses(&refusal), [(zwsp, exact(4, 7))]);
    // A U+FEFF after the consumed signature is no paste debris.
    let second = passed(
        &reject_paste,
        Input::utf8_bytes(b"\xEF\xBB\xBF\xEF\xBB\xBFa"),
    );
    assert_eq!(second.as_str(), "\u{FEFF}a");

    let refusal = refused(&reject_paste, "\u{FEFF}a");
    assert_eq!(refusal.ingress().consumed_signature(), None);
    assert_eq!(witnesses(&refusal), [(debris, exact(0, 3))]);

    let refusal = refused(&strip_prose, Input::utf8_bytes(b"\xEF\xBB\xBF\xFFa"));
    assert_eq!(refusal.at(), CheckPoint::Ingress);
    assert_eq!(signature(refusal.ingress()), Some(0..3));
    assert_eq!(
        witnesses(&refusal),
        [(
            Reason::InvalidEncoding(EncodingErrorKind::InvalidUtf8),
            exact(3, 4)
        )]
    );

    // 5. Truncated BOM bytes are invalid UTF-8, not stripped.
    let refusal = refused(&strip_prose, Input::utf8_bytes(b"\xEF\xBB"));
    assert_eq!(refusal.at(), CheckPoint::Ingress);
    assert_eq!(refusal.ingress().consumed_signature(), None);
    assert_eq!(
        witnesses(&refusal),
        [(
            Reason::InvalidEncoding(EncodingErrorKind::InvalidUtf8),
            exact(0, 2)
        )]
    );

    // 6. An input cap below the signature (< 3) refuses the input before decoding it.
    for cap in [0, 1, 2] {
        let short = strip_prose.admit(
            Input::utf8_bytes(b"\xEF\xBB\xBFa"),
            &OPTIONS.with_input_bytes(cap),
        );
        assert_eq!(
            short,
            Err(OperationError::InputTooLarge {
                limit: cap,
                size: Some(4)
            })
        );
    }

    // 7. An exact 3-byte BOM-only input passes with empty output and signature 0..3.
    let Ok(Admission::Pass(bom_only)) = strip_prose.admit(
        Input::utf8_bytes(b"\xEF\xBB\xBF"),
        &OPTIONS.with_input_bytes(3),
    ) else {
        panic!("expected a pass for a BOM-only input");
    };
    assert_eq!(bom_only.as_str(), "");
    assert_eq!(signature(bom_only.ingress()), Some(0..3));
}

#[test]
fn core_min_and_max_limits_follow_unit_order_and_maxima_precede_minima() {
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
    let (max, min) = (Direction::Max, Direction::Min);

    // Examples from spec/core-1.md: "a" under min(scalars, 2) and min(graphemes, 2) violates
    // both minima, scalars first.
    let scalars_before_graphemes = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .limit(Unit::Graphemes, min_2)
        .limit(Unit::Scalars, min_2)
        .build()
        .unwrap();
    let refusal = refused(&scalars_before_graphemes, "a");
    assert_eq!(refusal.at(), CheckPoint::Output);
    assert_eq!(
        limits(&refusal),
        [(Unit::Scalars, min, 2, 1), (Unit::Graphemes, min, 2, 1)]
    );
    assert!(
        refusal
            .violations()
            .iter()
            .all(|violation| violation.location() == Location::WholeField)
    );

    // "a" under min(bytes, 2) and max(graphemes, 0): the maximum comes first.
    let max_before_min = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .limit(Unit::Bytes, min_2)
        .limit(Unit::Graphemes, max_0)
        .build()
        .unwrap();
    let refusal = refused(&max_before_min, "a");
    assert_eq!(
        limits(&refusal),
        [(Unit::Graphemes, max, 0, 1), (Unit::Bytes, min, 2, 1)]
    );

    // Repaired text ("e\u{0301}" -> "é": 2 bytes, 1 scalar, 1 UTF-16 unit, 1 grapheme): the
    // minima follow unit order, bytes, scalars, UTF-16 units, graphemes.
    let repaired_min_bytes = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Graphemes, min_2)
        .limit(Unit::Utf16Units, min_2)
        .limit(Unit::Scalars, min_2)
        .limit(Unit::Bytes, min_3)
        .build()
        .unwrap();
    assert_eq!(
        limits(&refused(&repaired_min_bytes, "e\u{0301}")),
        [
            (Unit::Bytes, min, 3, 2),
            (Unit::Scalars, min, 2, 1),
            (Unit::Utf16Units, min, 2, 1),
            (Unit::Graphemes, min, 2, 1),
        ]
    );

    let repaired_min_utf16 = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Graphemes, min_2)
        .limit(Unit::Utf16Units, min_2)
        .build()
        .unwrap();
    assert_eq!(
        limits(&refused(&repaired_min_utf16, "e\u{0301}")),
        [(Unit::Utf16Units, min, 2, 1), (Unit::Graphemes, min, 2, 1)]
    );

    let repaired_min_graphemes = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Graphemes, min_2)
        .build()
        .unwrap();
    assert_eq!(passed(&repaired_min_graphemes, "e\u{0301}a").as_str(), "éa");

    // A repaired policy with min(bytes) and max(graphemes) violates both, the maximum first.
    let repaired_max_and_min = PolicyBuilder::new(ED)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(Unit::Bytes, min_3)
        .limit(Unit::Graphemes, max_0)
        .build()
        .unwrap();
    let refusal = refused(&repaired_max_and_min, "e\u{0301}");
    assert_eq!(refusal.at(), CheckPoint::Output);
    assert_eq!(
        limits(&refusal),
        [(Unit::Graphemes, max, 0, 1), (Unit::Bytes, min, 3, 2)]
    );
}

#[test]
fn strip_encoded_signature_keeps_original_coordinates() {
    // 1. StripEncodedSignature on EF BB BF + "abcdef" reports the signature at [0, 3).
    let strip_only = PolicyBuilder::new(ED)
        .bom(BomMode::StripEncodedSignature)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let stripped = passed(&strip_only, Input::utf8_bytes(b"\xEF\xBB\xBFabcdef"));
    assert_eq!(stripped.as_str(), "abcdef");
    assert_eq!(signature(stripped.ingress()), Some(0..3));

    // BomMode::Text preserves U+FEFF.
    let keep_bom = PolicyBuilder::new(ED)
        .bom(BomMode::Text)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let kept = passed(&keep_bom, Input::utf8_bytes(b"\xEF\xBB\xBFabcdef"));
    assert_eq!(kept.as_str(), "\u{FEFF}abcdef");
    assert_eq!(kept.ingress().consumed_signature(), None);

    // 2. Composed BOM strip + non-nfc@1 repair attributes the repair to original bytes [3, 6).
    let strip_nfc = PolicyBuilder::new(ED)
        .bom(BomMode::StripEncodedSignature)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let nfc = passed(
        &strip_nfc,
        Input::utf8_bytes(b"\xEF\xBB\xBFe\xCC\x81 @name"),
    );
    assert_eq!(nfc.as_str(), "é @name");
    assert_eq!(signature(nfc.ingress()), Some(0..3));
    assert_eq!(repairs(&nfc), [(RuleId::NON_NFC_V1, 3..6)]);
}

#[test]
fn with_edition_keeps_every_definition_and_writes_its_own_pin() {
    let policy = PolicyBuilder::new(ED)
        .preset(PresetId::LABEL_V1)
        .repertoire(latin_repertoire())
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: Some(80),
            },
        )
        .bom(BomMode::StripEncodedSignature)
        .build()
        .unwrap();
    for &edition in Edition::installed() {
        let moved = policy.with_edition(edition).unwrap();
        assert_eq!(moved.edition(), edition);
        assert_eq!(moved.preset(), policy.preset());
        assert_eq!(moved.repertoire(), policy.repertoire());
        assert_eq!(
            moved.rules().collect::<Vec<_>>(),
            policy.rules().collect::<Vec<_>>()
        );
        assert_eq!(moved.limit(Unit::Graphemes), policy.limit(Unit::Graphemes));
        assert_eq!(moved.bom(), policy.bom());
        assert!(moved.as_str().contains(edition.id()));
        assert_eq!(Policy::parse(moved.as_str()).unwrap(), moved);
    }
    assert_eq!(policy.with_edition(ED).unwrap(), policy);
}

#[test]
fn explicit_scalar_additions_coalesce_validate_and_warn() {
    use text_policy::{
        MAX_REPERTOIRE_SPANS, RepertoireWarningKind, ScalarSpan, repertoire_warnings,
    };

    // Coalescing singletons and adjacent/overlapping ranges.
    let policy = PolicyBuilder::new(ED)
        .preset(PresetId::PROSE_V1)
        .repertoire(latin_repertoire())
        .repertoire_scalar('\u{2212}')
        .repertoire_scalar('\u{00B3}')
        .repertoire_scalar_range('\u{00B2}', '\u{00B2}')
        .repertoire_scalar('\u{03BC}')
        .build()
        .unwrap();
    assert!(
        policy
            .as_str()
            .contains(":latin-text@1+u00b2..u00b3+u03bc+u2212:")
    );
    assert_eq!(
        policy.repertoire().scalar_set().spans(),
        &[
            ScalarSpan::new('\u{00B2}', '\u{00B3}').unwrap(),
            ScalarSpan::single('\u{03BC}'),
            ScalarSpan::single('\u{2212}'),
        ]
    );
    assert!(matches!(
        policy
            .admit("\u{2212}1 x\u{00B2} \u{03BC}m", &OPTIONS)
            .unwrap(),
        Admission::Pass(_)
    ));

    // Bare scalar-list admits listed scalars and refuses unlisted ASCII letters.
    let bare = PolicyBuilder::new(ED)
        .repertoire_scalar('\u{2212}')
        .repertoire_scalar_range('0', '9')
        .build()
        .unwrap();
    assert!(bare.as_str().contains(":u0030..u0039+u2212"));
    assert!(matches!(
        bare.admit("\u{2212}42", &OPTIONS).unwrap(),
        Admission::Pass(_)
    ));
    assert!(matches!(
        bare.admit("a42", &OPTIONS).unwrap(),
        Admission::Refuse(_)
    ));

    // Reversed range fails with InvalidScalarRange.
    assert!(matches!(
        PolicyBuilder::new(ED)
            .repertoire_scalar_range('\u{2213}', '\u{2212}')
            .build(),
        Err(BuildError::InvalidScalarRange)
    ));

    // Exceeding MAX_REPERTOIRE_SPANS fails with TooManyRepertoireSpans.
    let mut too_many = PolicyBuilder::new(ED);
    for i in 0..=MAX_REPERTOIRE_SPANS {
        let ch = char::from_u32(0x2200 + u32::try_from(i).unwrap() * 2).unwrap();
        too_many = too_many.repertoire_scalar(ch);
    }
    assert!(matches!(
        too_many.build(),
        Err(BuildError::TooManyRepertoireSpans)
    ));

    // Gate 4 rejections.
    for ineligible in [
        '\u{0009}', // Cc
        '\u{00A0}', // White_Space
        '\u{200B}', // non-PCM Cf
        '\u{0301}', // combining mark Mn
        '\u{E000}', // Co Private Use
        '\u{0378}', // Cn unassigned
        '\u{FDD0}', // Noncharacter
        '\u{212B}', // NFC_QC=No
        '\u{1161}', // NFC_QC=Maybe
    ] {
        assert_eq!(
            PolicyBuilder::new(ED)
                .repertoire(latin_repertoire())
                .repertoire_scalar(ineligible)
                .build()
                .unwrap_err(),
            BuildError::IneligibleRepertoireScalar(ineligible),
            "expected U+{:04X} to be ineligible",
            u32::from(ineligible)
        );
    }

    // Advisory warnings: U+2212 has none; U+03BC warns foreign-script; U+00B2 warns compat.
    let clean = PolicyBuilder::new(ED)
        .repertoire(latin_repertoire())
        .repertoire_scalar('\u{2212}')
        .build()
        .unwrap();
    assert!(repertoire_warnings(ED, clean.repertoire()).is_empty());

    let warnings = repertoire_warnings(ED, policy.repertoire());
    assert!(
        warnings.iter().any(
            |w| w.kind() == RepertoireWarningKind::CompatibilityDecomposition
                && w.span() == ScalarSpan::new('\u{00B2}', '\u{00B3}').unwrap()
        ),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.kind() == RepertoireWarningKind::ForeignScriptLetter
                && w.span() == ScalarSpan::single('\u{03BC}')),
        "{warnings:?}"
    );
}
