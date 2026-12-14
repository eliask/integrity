#![allow(clippy::unwrap_used)]

use bounded_unicode::Edition;
use text_policy::{
    BomMode, Budget, BuildError, Context, FieldId, IngressConfig, IngressMode, Length, LimitBounds,
    Limits, Pack, PackId, PackSet, PolicyBuilder, PolicySpec, Profile, ProfileInput, Refusal,
    Repertoire, ResolvedPolicy, Resource, Rule, RuleAction, RuleEntry, RuleId, SourceText, Stage,
    Unit, Verdict,
};

fn latin_repertoire() -> Repertoire {
    Repertoire::packs(PackId::LATIN_V1.into())
}

fn greek_repertoire() -> Repertoire {
    Repertoire::packs(PackId::GREEK_LIMITED_V1.into())
}

fn prose_max_100() -> ResolvedPolicy {
    let mut limits = Limits::empty();
    limits.graphemes.max = Some(100);
    ResolvedPolicy::field(
        Edition::U18_0_2026,
        FieldId::PROSE_V1,
        latin_repertoire(),
        limits,
        IngressConfig::strict_text(),
    )
    .unwrap()
}

#[test]
fn derived_builders_match_spec_vectors() {
    let base = prose_max_100();
    assert_eq!(base.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(
        base.edition_digest(),
        "8b6d8c1471955b8c0d0138b8fff0c732dbc92035ad9e64a31549d317ae857fe7"
    );
    assert_eq!(
        base.rules(),
        ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1)
    );

    // 1. Replace repertoire with greek-limited@1 -> retains prose@1 and max 100.
    let greek = base
        .clone()
        .into_builder()
        .repertoire(greek_repertoire())
        .build()
        .unwrap();
    assert_eq!(greek.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(greek.repertoire(), &greek_repertoire());
    assert_eq!(
        greek.limits().graphemes,
        LimitBounds {
            min: None,
            max: Some(100),
        }
    );
    assert_eq!(
        greek.rules(),
        ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1)
    );
    assert_eq!(greek.ingress(), IngressConfig::strict_text());
    assert_eq!(greek.edition(), Edition::U18_0_2026);

    // 2. Replace repertoire with greek-limited@1 and max 80 in both call orders.
    let greek_80_a = base
        .clone()
        .into_builder()
        .repertoire(greek_repertoire())
        .max_limit(Unit::Graphemes, 80)
        .build()
        .unwrap();
    let greek_80_b = base
        .clone()
        .into_builder()
        .max_limit(Unit::Graphemes, 80)
        .repertoire(greek_repertoire())
        .build()
        .unwrap();
    assert_eq!(greek_80_a, greek_80_b);
    assert_eq!(greek_80_a.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(greek_80_a.repertoire(), &greek_repertoire());
    assert_eq!(
        greek_80_a.limits().graphemes,
        LimitBounds {
            min: None,
            max: Some(80),
        }
    );
    assert_eq!(
        greek_80_a.rules(),
        ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1)
    );

    // 3. Set repertoire to unrestricted -> drops field to None, keeps rules and max 100.
    let unrestricted = base
        .clone()
        .into_builder()
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(unrestricted.field_id(), None);
    assert_eq!(unrestricted.repertoire(), &Repertoire::unrestricted());
    assert_eq!(
        unrestricted.limits().graphemes,
        LimitBounds {
            min: None,
            max: Some(100),
        }
    );
    assert_eq!(
        unrestricted.rules(),
        ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1)
    );

    // 4. Setting grapheme maximum to 80 twice -> DuplicateLimit(Graphemes).
    assert_eq!(
        base.into_builder()
            .max_limit(Unit::Graphemes, 80)
            .max_limit(Unit::Graphemes, 80)
            .build(),
        Err(BuildError::DuplicateLimit(Unit::Graphemes))
    );
}

#[test]
fn custom_builder_example_is_order_independent_and_sorted() {
    let first = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::CONTROLS_V1)
        .reject(RuleId::BIDI_CONTROLS_V1)
        .repair(RuleId::NON_NFC_V1)
        .max_limit(Unit::Bytes, 96)
        .min_limit(Unit::Graphemes, 1)
        .build()
        .unwrap();

    let second = PolicyBuilder::new()
        .min_limit(Unit::Graphemes, 1)
        .repair(RuleId::NON_NFC_V1)
        .max_limit(Unit::Bytes, 96)
        .reject(RuleId::BIDI_CONTROLS_V1)
        .reject(RuleId::CONTROLS_V1)
        .repertoire(Repertoire::unrestricted())
        .edition(Edition::U18_0_2026)
        .build()
        .unwrap();

    assert_eq!(first, second);
    assert_eq!(first.field_id(), None);
    assert_eq!(first.ingress(), IngressConfig::strict_text());
    assert_eq!(
        first.rules(),
        &[
            RuleEntry {
                id: RuleId::BIDI_CONTROLS_V1,
                action: RuleAction::Reject,
                stages: &[Stage::CandidateRejection, Stage::OutputRejection],
            },
            RuleEntry {
                id: RuleId::CONTROLS_V1,
                action: RuleAction::Reject,
                stages: &[Stage::CandidateRejection, Stage::OutputRejection],
            },
            RuleEntry {
                id: RuleId::NON_NFC_V1,
                action: RuleAction::Repair,
                stages: &[Stage::RepairInput, Stage::OutputPostcondition],
            },
        ]
    );
    assert_eq!(
        first.limits().bytes,
        LimitBounds {
            min: None,
            max: Some(96),
        }
    );
    assert_eq!(
        first.limits().graphemes,
        LimitBounds {
            min: Some(1),
            max: None,
        }
    );
}

#[test]
fn derived_builder_order_independence_and_net_zero_without_readd() {
    let base = prose_max_100();
    let strip_bom = IngressConfig::new(IngressMode::Strict, BomMode::StripEncodedSignature);

    // Removing a base rule and adding it back with the same action in either order
    // preserves field identity.
    let net_zero_a = base
        .clone()
        .into_builder()
        .without(RuleId::CR_V1)
        .repair(RuleId::CR_V1)
        .without(RuleId::BIDI_CONTROLS_V1)
        .reject(RuleId::BIDI_CONTROLS_V1)
        .ingress(strip_bom)
        .min_limit(Unit::Graphemes, 1)
        .build()
        .unwrap();

    let net_zero_b = base
        .clone()
        .into_builder()
        .min_limit(Unit::Graphemes, 1)
        .ingress(strip_bom)
        .reject(RuleId::BIDI_CONTROLS_V1)
        .without(RuleId::BIDI_CONTROLS_V1)
        .repair(RuleId::CR_V1)
        .without(RuleId::CR_V1)
        .build()
        .unwrap();

    assert_eq!(net_zero_a, net_zero_b);
    assert_eq!(net_zero_a.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(net_zero_a.ingress(), strip_bom);
    assert_eq!(
        net_zero_a.limits().graphemes,
        LimitBounds {
            min: Some(1),
            max: Some(100),
        }
    );

    // Changing a base rule's action via without + opposite action works in either order
    // and drops field identity to None.
    let changed_a = base
        .clone()
        .into_builder()
        .without(RuleId::CR_V1)
        .reject(RuleId::CR_V1)
        .build()
        .unwrap();
    let changed_b = base
        .into_builder()
        .reject(RuleId::CR_V1)
        .without(RuleId::CR_V1)
        .build()
        .unwrap();
    assert_eq!(changed_a, changed_b);
    assert_eq!(changed_a.field_id(), None);
    assert!(
        changed_a
            .rules()
            .iter()
            .any(|entry| entry.id == RuleId::CR_V1 && entry.action == RuleAction::Reject)
    );
}

#[test]
fn custom_builder_never_infers_field_id_and_dropped_field_stays_none() {
    for &field in FieldId::ALL {
        let mut custom = PolicyBuilder::new().repertoire(latin_repertoire());
        for entry in ResolvedPolicy::field_definition_rules(field) {
            custom = if entry.action == RuleAction::Reject {
                custom.reject(entry.id)
            } else {
                assert_eq!(entry.action, RuleAction::Repair);
                custom.repair(entry.id)
            };
        }
        let custom = custom.build().unwrap();
        assert_eq!(custom.field_id(), None, "{field} must not be inferred");
        assert_eq!(
            custom.rules(),
            ResolvedPolicy::field_definition_rules(field)
        );
    }

    let dropped = prose_max_100()
        .into_builder()
        .reject(RuleId::EMOJI_V1)
        .build()
        .unwrap();
    assert_eq!(dropped.field_id(), None);

    let restored = dropped
        .into_builder()
        .without(RuleId::EMOJI_V1)
        .build()
        .unwrap();
    assert_eq!(restored.field_id(), None);
    assert_eq!(
        restored.rules(),
        ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1)
    );
}

#[test]
fn incompatible_policy_on_direct_field_construction_with_unrestricted() {
    for &field in FieldId::ALL {
        assert_eq!(
            ResolvedPolicy::field(
                Edition::LATEST,
                field,
                Repertoire::unrestricted(),
                Limits::empty(),
                IngressConfig::default(),
            ),
            Err(BuildError::IncompatiblePolicy)
        );
        assert_eq!(
            Profile::from_field(
                field,
                Repertoire::unrestricted(),
                Limits::empty(),
                IngressConfig::default(),
            )
            .unwrap_err(),
            BuildError::IncompatiblePolicy
        );
        assert_eq!(
            PolicyBuilder::new()
                .field(field)
                .repertoire(Repertoire::unrestricted())
                .build(),
            Err(BuildError::IncompatiblePolicy)
        );
        assert_eq!(
            Profile::builder()
                .field(field)
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap_err(),
            BuildError::IncompatiblePolicy
        );
    }

    let profile = Profile::from_field(
        FieldId::LABEL_V1,
        latin_repertoire(),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    assert_eq!(profile.field_id(), Some(FieldId::LABEL_V1));
    assert_eq!(
        profile.resolved_policy().unwrap().field_id(),
        Some(FieldId::LABEL_V1)
    );
}

#[test]
fn builder_validation_errors_and_explicit_zero_min() {
    // MissingRepertoire on custom builder and field builder without repertoire.
    assert_eq!(
        PolicyBuilder::new()
            .reject(RuleId::BIDI_CONTROLS_V1)
            .build(),
        Err(BuildError::MissingRepertoire)
    );
    assert_eq!(
        PolicyBuilder::new().field(FieldId::PROSE_V1).build(),
        Err(BuildError::MissingRepertoire)
    );

    // NotInBase when removing a rule absent from base (even if added in either order).
    let base = prose_max_100();
    assert_eq!(
        base.clone()
            .into_builder()
            .without(RuleId::EMOJI_V1)
            .build(),
        Err(BuildError::NotInBase(RuleId::EMOJI_V1))
    );
    assert_eq!(
        base.clone()
            .into_builder()
            .without(RuleId::EMOJI_V1)
            .reject(RuleId::EMOJI_V1)
            .build(),
        Err(BuildError::NotInBase(RuleId::EMOJI_V1))
    );
    assert_eq!(
        base.clone()
            .into_builder()
            .reject(RuleId::EMOJI_V1)
            .without(RuleId::EMOJI_V1)
            .build(),
        Err(BuildError::NotInBase(RuleId::EMOJI_V1))
    );

    // NoRepair on emoji@1 and all non-repairable rules.
    for &rule in RuleId::ALL {
        if !rule.descriptor().is_repairable() {
            assert_eq!(
                PolicyBuilder::new()
                    .repertoire(Repertoire::unrestricted())
                    .repair(rule)
                    .build(),
                Err(BuildError::NoRepair(rule.as_rule()))
            );
        }
    }
    assert_eq!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::EMOJI_V1)
            .build(),
        Err(BuildError::NoRepair(RuleId::EMOJI_V1.as_rule()))
    );

    // ConflictingRuleAction on added rules in either order, and against unremoved base rule.
    assert_eq!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .reject(RuleId::CR_V1)
            .repair(RuleId::CR_V1)
            .build(),
        Err(BuildError::ConflictingRuleAction(RuleId::CR_V1))
    );
    assert_eq!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .reject(RuleId::CR_V1)
            .build(),
        Err(BuildError::ConflictingRuleAction(RuleId::CR_V1))
    );
    assert_eq!(
        base.clone().into_builder().reject(RuleId::CR_V1).build(),
        Err(BuildError::ConflictingRuleAction(RuleId::CR_V1))
    );

    // ConflictingLimits when min > max (direct, custom, and derived).
    for unit in [
        Unit::Bytes,
        Unit::Scalars,
        Unit::Utf16Units,
        Unit::Graphemes,
    ] {
        assert_eq!(
            PolicyBuilder::new()
                .repertoire(Repertoire::unrestricted())
                .min_limit(unit, 5)
                .max_limit(unit, 4)
                .build(),
            Err(BuildError::ConflictingLimits(unit))
        );
        let mut bad_limits = Limits::empty();
        *bad_limits.get_mut(unit) = LimitBounds {
            min: Some(2),
            max: Some(1),
        };
        assert_eq!(
            ResolvedPolicy::field(
                Edition::LATEST,
                FieldId::PROSE_V1,
                latin_repertoire(),
                bad_limits,
                IngressConfig::default(),
            ),
            Err(BuildError::ConflictingLimits(unit))
        );
    }
    assert_eq!(
        base.clone()
            .into_builder()
            .min_limit(Unit::Graphemes, 101)
            .build(),
        Err(BuildError::ConflictingLimits(Unit::Graphemes))
    );

    // Explicit min: 0 is preserved, and repeating same slot fails with DuplicateLimit.
    let zero_min = base
        .into_builder()
        .min_limit(Unit::Bytes, 0)
        .min_limit(Unit::Graphemes, 0)
        .max_limit(Unit::Scalars, 0)
        .build()
        .unwrap();
    assert_eq!(
        zero_min.limits().bytes,
        LimitBounds {
            min: Some(0),
            max: None,
        }
    );
    assert_eq!(
        zero_min.limits().graphemes,
        LimitBounds {
            min: Some(0),
            max: Some(100),
        }
    );
    assert_eq!(
        zero_min.limits().scalars,
        LimitBounds {
            min: None,
            max: Some(0),
        }
    );

    // Inherited parameters can be replaced once even with same value, then error on second set.
    let replaced_once = zero_min
        .clone()
        .into_builder()
        .repertoire(latin_repertoire())
        .ingress(IngressConfig::strict_text())
        .min_limit(Unit::Bytes, 0)
        .max_limit(Unit::Graphemes, 100)
        .build()
        .unwrap();
    assert_eq!(replaced_once, zero_min);
    assert_eq!(
        zero_min
            .clone()
            .into_builder()
            .repertoire(latin_repertoire())
            .repertoire(latin_repertoire())
            .build(),
        Err(BuildError::ConflictingRepertoire)
    );
    assert_eq!(
        zero_min
            .into_builder()
            .min_limit(Unit::Bytes, 0)
            .min_limit(Unit::Bytes, 0)
            .build(),
        Err(BuildError::DuplicateLimit(Unit::Bytes))
    );
}

#[test]
fn allow_and_repertoire_are_symmetric_and_single_assignment() {
    let greek = PackSet::single(PackId::GREEK_LIMITED_V1);

    for builder in [
        Profile::builder()
            .allow(Pack::Latin)
            .repertoire(greek_repertoire()),
        Profile::builder()
            .repertoire(greek_repertoire())
            .allow(Pack::Latin),
        Profile::builder()
            .allow(Pack::Latin)
            .allow(Pack::GreekLimited),
        Profile::builder().allow(Pack::Latin).allow(Pack::Latin),
    ] {
        assert_eq!(
            builder.build().unwrap_err(),
            BuildError::ConflictingRepertoire
        );
    }

    for builder in [
        PolicyBuilder::new()
            .allow(Pack::Latin)
            .repertoire(greek_repertoire()),
        PolicyBuilder::new()
            .repertoire(greek_repertoire())
            .allow(Pack::Latin),
        PolicyBuilder::new().allow(Pack::Latin).allow(greek.clone()),
        PolicyBuilder::new().allow(Pack::Latin).allow(Pack::Latin),
    ] {
        assert_eq!(
            builder.build().unwrap_err(),
            BuildError::ConflictingRepertoire
        );
    }

    let profile = Profile::field("prose@1", Pack::Latin)
        .unwrap()
        .limit(Unit::Graphemes, 100);
    assert_eq!(profile.resolved_policy().unwrap(), prose_max_100());

    let custom = Profile::builder()
        .reject(Rule::BidiControls)
        .repair(Rule::NonNfc)
        .limit(Unit::Bytes, 64)
        .build()
        .unwrap();
    let resolved = custom.resolved_policy().unwrap();
    assert_eq!(resolved.field_id(), None);
    assert_eq!(resolved.repertoire(), &Repertoire::unrestricted());
    assert_eq!(
        resolved.limits().bytes,
        LimitBounds {
            min: None,
            max: Some(64),
        }
    );

    let mut min_ten = Limits::empty();
    min_ten.graphemes.min = Some(10);
    let conflicted = Profile::from_field(
        FieldId::PROSE_V1,
        latin_repertoire(),
        min_ten,
        IngressConfig::default(),
    )
    .unwrap()
    .limit(Unit::Graphemes, 5);
    assert_eq!(
        conflicted.resolved_policy(),
        Err(BuildError::ConflictingLimits(Unit::Graphemes))
    );
    assert_eq!(
        conflicted.effective_policy(),
        Err(BuildError::ConflictingLimits(Unit::Graphemes))
    );
    assert_eq!(
        conflicted.policy_digest_hex(),
        Err(BuildError::ConflictingLimits(Unit::Graphemes))
    );
    let conflicted_result = conflicted
        .apply(
            "abc",
            Budget {
                input_bytes: 1024,
                work: 10_000,
                findings: 16,
                output_bytes: 1024,
            },
        )
        .unwrap();
    assert_eq!(conflicted_result.edition(), Edition::LATEST);
    assert_eq!(conflicted_result.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(conflicted_result.policy_digest(), None);
    assert_eq!(conflicted_result.policy_digest_hex(), None);
}

#[test]
fn policy_doc_and_builder_profiles_agree_and_expose_effective_identity() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    // 1. prose@1 + latin@1
    let prose_compact = r#"{
        "schema": 1,
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "field": "prose@1",
        "repertoire": {"mode": "packs", "packs": ["latin@1"]}
    }"#;
    let prose_from_spec = Profile::from_resolved_policy(
        PolicySpec::parse_str(prose_compact)
            .unwrap()
            .resolve()
            .unwrap(),
    )
    .unwrap();
    let prose_from_doc = Profile::from_policy_doc(prose_compact.as_bytes()).unwrap();
    let prose_from_field = Profile::from_field(
        FieldId::PROSE_V1,
        latin_repertoire(),
        Limits::empty(),
        IngressConfig::strict_text(),
    )
    .unwrap();
    let expected_prose_digest = "28f1839c037f825c52f0324dbbdfed7e311e5e655388f8c8e96bfc30259a4b38";

    for profile in [&prose_from_spec, &prose_from_doc, &prose_from_field] {
        assert_eq!(profile.edition(), Edition::U18_0_2026);
        assert_eq!(profile.edition_digest(), Edition::U18_0_2026.digest());
        assert_eq!(profile.field_id(), Some(FieldId::PROSE_V1));
        assert_eq!(
            profile.policy_digest_hex().as_deref(),
            Ok(expected_prose_digest)
        );
        assert_eq!(
            profile.effective_policy().unwrap(),
            prose_from_spec.effective_policy().unwrap()
        );
    }

    for input in [
        b"Hello e\xCC\x81\r\n".as_slice(),
        b"p\xD0\xB0ypal".as_slice(),
        b"\xFF".as_slice(),
    ] {
        let r1 = prose_from_spec.apply(input, budget).unwrap();
        let r2 = prose_from_doc.apply(input, budget).unwrap();
        let r3 = prose_from_field.apply(input, budget).unwrap();
        assert_eq!(r1, r2);
        assert_eq!(r2, r3);
        assert_eq!(r1.edition(), Edition::U18_0_2026);
        assert_eq!(r1.edition_digest(), Edition::U18_0_2026.digest());
        assert_eq!(r1.field_id(), Some(FieldId::PROSE_V1));
        assert_eq!(
            r1.policy_digest_hex().as_deref(),
            Some(expected_prose_digest)
        );
        assert_eq!(
            r1.policy_digest(),
            Some(prose_from_spec.policy_digest().unwrap())
        );
    }

    // 2. label@1 + latin@1 + greek-limited@1, max 80 graphemes
    let label_compact = r#"{
        "schema": 1,
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "field": "label@1",
        "limits": {"graphemes": {"max": 80}},
        "repertoire": {"mode": "packs", "packs": ["latin@1", "greek-limited@1"]}
    }"#;
    let label_from_doc = Profile::from_policy_doc(label_compact.as_bytes()).unwrap();
    let label_from_field = Profile::field(
        "label@1",
        PackSet::new([PackId::GREEK_LIMITED_V1, PackId::LATIN_V1]).unwrap(),
    )
    .unwrap()
    .limit(Unit::Graphemes, 80);
    let expected_label_digest = "82e2902226364eea48035394a318dc52202496181936f7ec7319327ee024fd58";

    assert_eq!(
        label_from_doc.policy_digest_hex().as_deref(),
        Ok(expected_label_digest)
    );
    assert_eq!(
        label_from_field.policy_digest_hex().as_deref(),
        Ok(expected_label_digest)
    );
    assert_eq!(label_from_doc.field_id(), Some(FieldId::LABEL_V1));
    assert_eq!(label_from_field.field_id(), Some(FieldId::LABEL_V1));

    for input in ["\tΑθήνα e\u{0301} ", "a  b", &"x".repeat(81)] {
        let r_doc = label_from_doc.apply(input, budget).unwrap();
        let r_field = label_from_field.apply(input, budget).unwrap();
        assert_eq!(r_doc, r_field);
        assert_eq!(r_doc.field_id(), Some(FieldId::LABEL_V1));
        assert_eq!(
            r_doc.policy_digest_hex().as_deref(),
            Some(expected_label_digest)
        );
    }

    // 3. Custom JSON document vs Profile::builder()
    let custom_json = r#"{
        "schema": 1,
        "semantics": "core@1",
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "edition_digest": "8b6d8c1471955b8c0d0138b8fff0c732dbc92035ad9e64a31549d317ae857fe7",
        "field": null,
        "ingress": {"mode": "strict", "bom": "text"},
        "repertoire": {"mode": "unrestricted"},
        "rules": [
            {"action": "reject", "id": "bidi-controls@1", "stages": ["candidate-rejection", "output-rejection"]},
            {"action": "reject", "id": "controls@1", "stages": ["candidate-rejection", "output-rejection"]},
            {"action": "repair", "id": "non-nfc@1", "stages": ["repair-input", "output-postcondition"]}
        ],
        "limits": {"bytes": {"max": 96}, "graphemes": {"min": 1}}
    }"#;
    let expected_custom_digest = "90efe81c0a699a31175475959e793d136ded53ec92a3061a8b42ac77845fc1a9";
    let custom_from_doc = Profile::from_policy_doc(custom_json.as_bytes()).unwrap();
    let custom_from_builder = Profile::builder()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .reject(Rule::Controls)
        .reject(Rule::BidiControls)
        .repair(Rule::NonNfc)
        .max_limit(Unit::Bytes, 96)
        .min_limit(Unit::Graphemes, 1)
        .build()
        .unwrap();

    assert_eq!(
        custom_from_doc.policy_digest_hex().as_deref(),
        Ok(expected_custom_digest)
    );
    assert_eq!(
        custom_from_builder.policy_digest_hex().as_deref(),
        Ok(expected_custom_digest)
    );
    assert_eq!(
        custom_from_doc.effective_policy(),
        custom_from_builder.effective_policy()
    );
    assert_eq!(custom_from_doc.field_id(), None);

    for input in ["", "e\u{0301}", "a\u{202E}", &"a".repeat(97)] {
        let r_doc = custom_from_doc.apply(input, budget).unwrap();
        let r_builder = custom_from_builder.apply(input, budget).unwrap();
        assert_eq!(r_doc, r_builder);
        assert_eq!(r_doc.field_id(), None);
        assert_eq!(
            r_doc.policy_digest_hex().as_deref(),
            Some(expected_custom_digest)
        );
    }

    // Profile::into_builder() preserves edition, ingress, limits, repertoire, rules,
    // and derived field identity when the resolved result still satisfies the field.
    let strip_ingress = IngressConfig::strip_encoded_signature();
    let mut min_two = Limits::empty();
    min_two.graphemes.min = Some(2);
    let base_profile = Profile::from_field(
        FieldId::PROSE_V1,
        latin_repertoire(),
        min_two,
        strip_ingress,
    )
    .unwrap();
    let kept_profile = base_profile
        .clone()
        .into_builder()
        .repertoire(greek_repertoire())
        .build()
        .unwrap();
    assert_eq!(kept_profile.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(
        kept_profile.resolved_policy().unwrap().ingress(),
        strip_ingress
    );
    assert_eq!(
        kept_profile
            .resolved_policy()
            .unwrap()
            .limits()
            .graphemes
            .min,
        Some(2)
    );
    assert_eq!(
        kept_profile.resolved_policy().unwrap().repertoire(),
        &greek_repertoire()
    );

    let dropped_by_rule = base_profile
        .clone()
        .into_builder()
        .without(RuleId::CR_V1)
        .build()
        .unwrap();
    assert_eq!(dropped_by_rule.field_id(), None);

    let derived_profile = base_profile
        .into_builder()
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(derived_profile.field_id(), None);
    let derived_resolved = derived_profile.resolved_policy().unwrap();
    assert_eq!(derived_resolved.ingress(), strip_ingress);
    assert_eq!(derived_resolved.limits().graphemes.min, Some(2));
    assert_eq!(derived_resolved.repertoire(), &Repertoire::unrestricted());
    assert_eq!(
        derived_profile.apply("a", budget).unwrap().verdict,
        Verdict::Refuse(Refusal::MinLimitNotMet {
            unit: Unit::Graphemes,
            min: 2,
            actual: 1,
        })
    );
}

#[test]
fn strip_encoded_signature_handles_raw_bytes_str_double_bom_and_tight_budgets() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    let strip_prose = Profile::from_field(
        FieldId::PROSE_V1,
        latin_repertoire(),
        Limits::empty(),
        IngressConfig::strip_encoded_signature(),
    )
    .unwrap();

    // 1. Raw bytes with leading UTF-8 BOM: consumed_signature is 0..3, not a repair.
    let single_bom = strip_prose.apply(b"\xEF\xBB\xBFa\r", budget).unwrap();
    assert_eq!(single_bom.verdict, Verdict::Pass);
    assert_eq!(single_bom.output.as_deref(), Some("a\n"));
    assert_eq!(single_bom.consumed_signature(), Some(0..3));
    assert_eq!(single_bom.scan.scanned, 0..5);
    assert_eq!(
        single_bom
            .repairs
            .iter()
            .map(|r| (r.rule, r.source.clone()))
            .collect::<Vec<_>>(),
        [(Rule::Cr, 4..5)]
    );

    // 2. Double BOM on raw bytes: first 0..3 is signature, second 3..6 is decoded text (paste-debris@1).
    let double_bom = strip_prose
        .apply(b"\xEF\xBB\xBF\xEF\xBB\xBFa", budget)
        .unwrap();
    assert_eq!(double_bom.verdict, Verdict::Pass);
    assert_eq!(double_bom.output.as_deref(), Some("a"));
    assert_eq!(double_bom.consumed_signature(), Some(0..3));
    assert_eq!(double_bom.scan.scanned, 0..7);
    assert_eq!(
        double_bom
            .repairs
            .iter()
            .map(|r| (r.rule, r.source.clone()))
            .collect::<Vec<_>>(),
        [(Rule::PasteDebris, 3..6)]
    );

    // 3. &str input never strips U+FEFF even with StripEncodedSignature.
    let decoded_str = strip_prose.apply("\u{FEFF}a", budget).unwrap();
    assert_eq!(decoded_str.verdict, Verdict::Pass);
    assert_eq!(decoded_str.output.as_deref(), Some("a"));
    assert_eq!(decoded_str.consumed_signature(), None);
    assert_eq!(
        decoded_str
            .repairs
            .iter()
            .map(|r| (r.rule, r.source.clone()))
            .collect::<Vec<_>>(),
        [(Rule::PasteDebris, 0..3)]
    );

    // 4. Rule refusal and invalid UTF-8 after stripped BOM shift source offsets by +3.
    let reject_paste = Profile::builder()
        .ingress(IngressConfig::strip_encoded_signature())
        .repertoire(Repertoire::unrestricted())
        .reject(Rule::PasteDebris)
        .build()
        .unwrap();
    let refused_double = reject_paste
        .apply(b"\xEF\xBB\xBF\xEF\xBB\xBFa", budget)
        .unwrap();
    assert!(matches!(
        refused_double.verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::PasteDebris,
            ..
        })
    ));
    assert_eq!(refused_double.consumed_signature(), Some(0..3));
    assert_eq!(refused_double.refusal_source, Some(3..6));

    let refused_str = reject_paste.apply("\u{FEFF}a", budget).unwrap();
    assert_eq!(refused_str.consumed_signature(), None);
    assert_eq!(refused_str.refusal_source, Some(0..3));

    let invalid_after_bom = strip_prose.apply(b"\xEF\xBB\xBF\xFFa", budget).unwrap();
    assert_eq!(invalid_after_bom.verdict, Verdict::InvalidUtf8);
    assert_eq!(invalid_after_bom.consumed_signature(), Some(0..3));
    assert_eq!(invalid_after_bom.refusal_source, Some(3..4));
    assert_eq!(invalid_after_bom.scan.scanned, 0..5);

    // 5. Truncated BOM bytes are invalid UTF-8, not stripped.
    let truncated = strip_prose.apply(b"\xEF\xBB", budget).unwrap();
    assert_eq!(truncated.verdict, Verdict::InvalidUtf8);
    assert_eq!(truncated.consumed_signature(), None);
    assert_eq!(truncated.refusal_source, Some(0..2));

    // 6. Tight input_bytes budget (< 3) does not consume a partial signature.
    for cap in [0, 1, 2] {
        let short = strip_prose
            .apply(
                b"\xEF\xBB\xBFa",
                Budget {
                    input_bytes: cap,
                    ..budget
                },
            )
            .unwrap();
        assert_eq!(short.verdict, Verdict::Incomplete(Resource::InputBytes));
        assert_eq!(short.consumed_signature(), None);
        assert_eq!(short.scan.scanned, 0..0);
    }

    // 7. Exact 3-byte BOM-only input passes with empty output and consumed_signature 0..3.
    let bom_only = strip_prose
        .apply(
            b"\xEF\xBB\xBF",
            Budget {
                input_bytes: 3,
                ..budget
            },
        )
        .unwrap();
    assert_eq!(bom_only.verdict, Verdict::Pass);
    assert_eq!(bom_only.output.as_deref(), Some(""));
    assert_eq!(bom_only.consumed_signature(), Some(0..3));
    assert_eq!(bom_only.scan.scanned, 0..3);
}

#[test]
fn core_min_and_max_limits_follow_unit_order_and_maxima_precede_minima() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    // Examples from spec/core-1.md tie-break section:
    // "a" with min(scalars, 2) and min(graphemes, 2) -> MinLimitNotMet(scalars, 2).
    let scalars_before_graphemes = Profile::builder()
        .min_limit(Unit::Graphemes, 2)
        .min_limit(Unit::Scalars, 2)
        .build()
        .unwrap();
    let res = scalars_before_graphemes.apply("a", budget).unwrap();
    assert_eq!(
        res.verdict,
        Verdict::Refuse(Refusal::MinLimitNotMet {
            unit: Unit::Scalars,
            min: 2,
            actual: 1,
        })
    );
    assert_eq!(res.refusal_source, None);
    assert!(res.exceeded_limits.is_empty());

    // "a" with min(bytes, 2) and max(graphemes, 0) -> MaxLimitExceeded(graphemes, 0).
    let max_before_min = Profile::builder()
        .min_limit(Unit::Bytes, 2)
        .max_limit(Unit::Graphemes, 0)
        .build()
        .unwrap();
    let res = max_before_min.apply("a", budget).unwrap();
    assert_eq!(res.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(
        res.deciding_limit(),
        Some((Length::Unit(Unit::Graphemes), 0))
    );
    assert_eq!(
        res.exceeded_limits
            .iter()
            .map(|limit| limit.length)
            .collect::<Vec<_>>(),
        [Length::Unit(Unit::Graphemes)]
    );

    // Repaired text ("e\u{0301}" -> "é": 2 bytes, 1 scalar, 1 utf16, 1 grapheme):
    // test unit order bytes > scalars > utf16 > graphemes for minima, and maxima-before-minima.
    let repaired_min_bytes = Profile::builder()
        .repair(Rule::NonNfc)
        .min_limit(Unit::Graphemes, 2)
        .min_limit(Unit::Utf16Units, 2)
        .min_limit(Unit::Scalars, 2)
        .min_limit(Unit::Bytes, 3)
        .build()
        .unwrap();
    assert_eq!(
        repaired_min_bytes
            .apply("e\u{0301}", budget)
            .unwrap()
            .verdict,
        Verdict::Refuse(Refusal::MinLimitNotMet {
            unit: Unit::Bytes,
            min: 3,
            actual: 2,
        })
    );

    let repaired_min_utf16 = Profile::builder()
        .repair(Rule::NonNfc)
        .min_limit(Unit::Graphemes, 2)
        .min_limit(Unit::Utf16Units, 2)
        .build()
        .unwrap();
    assert_eq!(
        repaired_min_utf16
            .apply("e\u{0301}", budget)
            .unwrap()
            .verdict,
        Verdict::Refuse(Refusal::MinLimitNotMet {
            unit: Unit::Utf16Units,
            min: 2,
            actual: 1,
        })
    );

    let repaired_min_graphemes = Profile::builder()
        .repair(Rule::NonNfc)
        .min_limit(Unit::Graphemes, 2)
        .build()
        .unwrap();
    let pass = repaired_min_graphemes.apply("e\u{0301}a", budget).unwrap();
    assert_eq!(pass.verdict, Verdict::Pass);
    assert_eq!(pass.output.as_deref(), Some("éa"));

    // Budget monotonicity when a repaired policy has both min(bytes) and max(graphemes):
    // low work budgets must return Incomplete(Work) rather than deciding MinLimitNotMet early.
    let repaired_max_and_min = Profile::builder()
        .repair(Rule::NonNfc)
        .min_limit(Unit::Bytes, 3)
        .max_limit(Unit::Graphemes, 0)
        .build()
        .unwrap();
    let mut saw_incomplete = false;
    let mut saw_limits = false;
    for work in 0..=64 {
        let step = repaired_max_and_min
            .apply("e\u{0301}", Budget { work, ..budget })
            .unwrap();
        if step.verdict == Verdict::Incomplete(Resource::Work) {
            assert!(!saw_limits, "verdict regressed at work={work}");
            saw_incomplete = true;
        } else {
            assert_eq!(
                step.verdict,
                Verdict::Refuse(Refusal::Limits),
                "work={work}"
            );
            assert_eq!(
                step.deciding_limit(),
                Some((Length::Unit(Unit::Graphemes), 0))
            );
            saw_limits = true;
        }
    }
    assert!(saw_incomplete && saw_limits);
}

#[test]
fn destination_presets_stay_outside_core_policy_documents() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    for id in [
        "bluesky",
        "x",
        "mastodon",
        "discourse-topic-title",
        "youtube-tags",
    ] {
        let preset = Profile::named(id).unwrap();
        assert_eq!(preset.edition(), Edition::LATEST);
        assert_eq!(preset.edition_digest(), Edition::LATEST.digest());
        assert_eq!(preset.field_id(), None);
        assert_eq!(
            preset.resolved_policy(),
            Err(BuildError::IncompatiblePolicy)
        );
        assert_eq!(
            preset.effective_policy(),
            Err(BuildError::IncompatiblePolicy)
        );
        assert_eq!(
            preset.policy_digest_hex(),
            Err(BuildError::IncompatiblePolicy)
        );

        let result = preset.apply("hello world", budget).unwrap();
        assert!(result.preset.is_some(), "{id}");
        assert_eq!(result.edition(), Edition::LATEST);
        assert_eq!(result.edition_digest(), Edition::LATEST.digest());
        assert_eq!(result.field_id(), None);
        assert_eq!(result.policy_digest(), None);
        assert_eq!(result.policy_digest_hex(), None);
    }

    let custom_with_dest = Profile::builder()
        .destination("bluesky")
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    assert_eq!(
        custom_with_dest.resolved_policy(),
        Err(BuildError::IncompatiblePolicy)
    );
    assert_eq!(
        custom_with_dest.effective_policy(),
        Err(BuildError::IncompatiblePolicy)
    );
    assert_eq!(
        custom_with_dest.policy_digest_hex(),
        Err(BuildError::IncompatiblePolicy)
    );

    // Narrowed preset limits become replaceable defaults in into_builder().
    for id in ["x", "bluesky"] {
        let narrowed = Profile::named(id)
            .unwrap()
            .limit(Unit::Bytes, 10)
            .into_builder()
            .limit(Unit::Bytes, 4)
            .build()
            .unwrap();
        assert_eq!(
            narrowed.apply("1234", budget).unwrap().verdict,
            Verdict::Pass
        );
        assert_eq!(
            narrowed.apply("12345", budget).unwrap().verdict,
            Verdict::Refuse(Refusal::Limits)
        );
        assert_eq!(
            Profile::named(id)
                .unwrap()
                .limit(Unit::Bytes, 10)
                .into_builder()
                .limit(Unit::Bytes, 4)
                .limit(Unit::Bytes, 3)
                .build()
                .unwrap_err(),
            BuildError::DuplicateLimit(Unit::Bytes)
        );
    }
}

#[test]
fn multi_step_into_builder_on_preset_and_emoji_repair_preserves_and_overrides_state() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    // Multi-step derivation on a destination preset.
    let step1 = Profile::named("bluesky")
        .unwrap()
        .into_builder()
        .reject(Rule::LineBreaks)
        .repertoire(latin_repertoire())
        .limit(Unit::Bytes, 100)
        .build()
        .unwrap();
    assert_eq!(step1.apply("hello", budget).unwrap().verdict, Verdict::Pass);
    assert!(matches!(
        step1.apply("hello\n", budget).unwrap().verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::LineBreaks,
            ..
        })
    ));

    let step2 = step1
        .into_builder()
        .repertoire(greek_repertoire())
        .limit(Unit::Bytes, 10)
        .without(Rule::LineBreaks)
        .build()
        .unwrap();
    assert_eq!(step2.apply("α\n", budget).unwrap().verdict, Verdict::Pass);
    assert_eq!(
        step2.apply("hello", budget).unwrap().verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::Repertoire,
            text: SourceText::Input,
            kind: text_policy::Kind::OutsideRepertoire { scalar: 'h' },
        })
    );
    assert_eq!(
        step2.apply("α".repeat(6).as_str(), budget).unwrap().verdict,
        Verdict::Refuse(Refusal::Limits)
    );

    // Multi-step derivation on a legacy Rule::Emoji repair profile.
    let emoji1 = Profile::builder()
        .repair(Rule::Emoji)
        .reject(Rule::BidiControls)
        .repertoire(latin_repertoire())
        .limit(Unit::Bytes, 20)
        .build()
        .unwrap();
    let emoji2 = emoji1
        .into_builder()
        .repertoire(Repertoire::unrestricted())
        .limit(Unit::Bytes, 5)
        .without(Rule::BidiControls)
        .build()
        .unwrap();
    let pass = emoji2.apply("😀\u{202E}a", budget).unwrap();
    assert_eq!(pass.verdict, Verdict::Pass);
    assert_eq!(pass.output.as_deref(), Some("\u{202E}a"));
    assert_eq!(
        emoji2.apply("123456", budget).unwrap().verdict,
        Verdict::Refuse(Refusal::Limits)
    );
}

#[test]
fn reject_only_profile_reports_source_examined_for_input_and_mastodon_warning() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    let core_reject = Profile::builder()
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    let res = core_reject.apply("abc\u{202E}", budget).unwrap();
    assert!(matches!(res.verdict, Verdict::Refuse(Refusal::Rule { .. })));
    assert!(res.source_examined(SourceText::Input));

    let mastodon_reject = Profile::named("mastodon")
        .unwrap()
        .into_builder()
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    let input = ProfileInput::from("body").with_context(Context::MastodonStatus {
        warning: Some("cw\u{202E}"),
        quote: false,
    });
    let res = mastodon_reject.apply(input, budget).unwrap();
    assert!(matches!(
        res.verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::BidiControls,
            text: SourceText::MastodonWarning,
            ..
        })
    ));
    assert!(res.source_examined(SourceText::Input));
    assert!(res.source_examined(SourceText::MastodonWarning));
}
