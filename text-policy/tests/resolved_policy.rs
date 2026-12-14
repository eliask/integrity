#![allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]

use std::borrow::Cow;

use bounded_unicode::Edition;
use text_policy::{
    BomMode, Budget, BuildError, Context, Error, FacetIssue, FieldId, IngressConfig, IngressMode,
    Length, LimitBounds, Limits, MAX_POLICY_INT, OutputContext, Pack, PackId, PackSet,
    PolicyBuilder, PolicySpec, Profile, ProfileInput, Refusal, Repair, Repertoire, ResolvedPolicy,
    Resource, Rule, RuleAction, RuleEntry, RuleId, SourceText, Stage, Unit, Verdict,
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

#[test]
fn strip_encoded_signature_composes_with_bluesky_facets_and_youtube_tag_ranges() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };
    let strip = IngressConfig::strip_encoded_signature();

    // 1. Bluesky with StripEncodedSignature: EF BB BF + "abcdef" with facets [3, 4) and [8, 9).
    let bluesky_strip = Profile::builder()
        .destination("bluesky")
        .ingress(strip)
        .build()
        .unwrap();

    for (raw_facet, expected_out_facet) in [([3..4], [0..1]), ([8..9], [5..6])] {
        let input = ProfileInput::new(b"\xEF\xBB\xBFabcdef")
            .with_context(Context::BlueskyFacets(&raw_facet));
        let res = bluesky_strip.apply(input, budget).unwrap();
        assert_eq!(res.verdict, Verdict::Pass);
        assert_eq!(res.output.as_deref(), Some("abcdef"));
        assert_eq!(res.consumed_signature(), Some(0..3));
        assert_eq!(
            res.output_context,
            Some(OutputContext::BlueskyFacets(Cow::Owned(
                expected_out_facet.to_vec()
            )))
        );
    }
    let multi = bluesky_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFabcdef")
                .with_context(Context::BlueskyFacets(&[3..4, 8..9])),
            budget,
        )
        .unwrap();
    assert_eq!(multi.verdict, Verdict::Pass);
    assert_eq!(multi.output.as_deref(), Some("abcdef"));
    assert_eq!(multi.consumed_signature(), Some(0..3));
    assert_eq!(
        multi.output_context,
        Some(OutputContext::BlueskyFacets(Cow::Owned(vec![0..1, 5..6])))
    );

    // Controls: BomMode::Text on same raw bytes, and decoded &str under StripEncodedSignature.
    let bluesky_text_reject = Profile::builder()
        .destination("bluesky")
        .ingress(IngressConfig::strict_text())
        .reject(Rule::PasteDebris)
        .build()
        .unwrap();
    let ctrl_raw_text = bluesky_text_reject
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFabcdef").with_context(Context::BlueskyFacets(&[3..4])),
            budget,
        )
        .unwrap();
    assert_eq!(ctrl_raw_text.consumed_signature(), None);
    assert_eq!(ctrl_raw_text.refusal_source, Some(0..3));
    assert!(matches!(
        ctrl_raw_text.verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::PasteDebris,
            text: SourceText::Input,
            ..
        })
    ));

    let bluesky_text_only = Profile::builder()
        .destination("bluesky")
        .ingress(IngressConfig::strict_text())
        .build()
        .unwrap();
    let ctrl_keep_bom = bluesky_text_only
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFabcdef").with_context(Context::BlueskyFacets(&[3..4])),
            budget,
        )
        .unwrap();
    assert_eq!(ctrl_keep_bom.verdict, Verdict::Pass);
    assert_eq!(ctrl_keep_bom.output.as_deref(), Some("\u{FEFF}abcdef"));
    assert_eq!(ctrl_keep_bom.consumed_signature(), None);
    assert_eq!(
        ctrl_keep_bom.output_context,
        Some(OutputContext::BlueskyFacets(Cow::Borrowed(&[3..4])))
    );

    let bluesky_strip_reject_paste = Profile::builder()
        .destination("bluesky")
        .ingress(strip)
        .reject(Rule::PasteDebris)
        .build()
        .unwrap();
    let ctrl_str = bluesky_strip_reject_paste
        .apply(
            ProfileInput::from("\u{FEFF}abcdef").with_context(Context::BlueskyFacets(&[3..4])),
            budget,
        )
        .unwrap();
    assert_eq!(ctrl_str.consumed_signature(), None);
    assert_eq!(ctrl_str.refusal_source, Some(0..3));
    assert!(matches!(
        ctrl_str.verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::PasteDebris,
            text: SourceText::Input,
            ..
        })
    ));

    // 2. Composed BOM strip + non-nfc@1 repair + Bluesky facet [7, 12) -> output [3, 8).
    let bluesky_nfc = Profile::builder()
        .destination("bluesky")
        .ingress(strip)
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    let nfc_res = bluesky_nfc
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFe\xCC\x81 @name")
                .with_context(Context::BlueskyFacets(&[7..12])),
            budget,
        )
        .unwrap();
    assert_eq!(nfc_res.verdict, Verdict::Pass);
    assert_eq!(nfc_res.output.as_deref(), Some("é @name"));
    assert_eq!(nfc_res.consumed_signature(), Some(0..3));
    assert_eq!(
        nfc_res.output_context,
        Some(OutputContext::BlueskyFacets(Cow::Owned(vec![3..8])))
    );
    assert_eq!(
        nfc_res.repairs,
        [Repair {
            rule: Rule::NonNfc,
            text: SourceText::Input,
            source: 3..6,
        }]
    );

    // 3. Facets touching or splitting BOM under StripEncodedSignature: [0, 3), [0, 4), [1, 4).
    let removed_bom = bluesky_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFabcdef").with_context(Context::BlueskyFacets(&[0..3])),
            budget,
        )
        .unwrap();
    assert_eq!(removed_bom.consumed_signature(), Some(0..3));
    assert_eq!(removed_bom.refusal_source, Some(0..3));
    assert!(matches!(
        removed_bom.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::Input,
            ..
        })
    ));

    let crosses_bom = bluesky_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFabcdef").with_context(Context::BlueskyFacets(&[0..4])),
            budget,
        )
        .unwrap();
    assert_eq!(crosses_bom.consumed_signature(), Some(0..3));
    assert_eq!(crosses_bom.refusal_source, Some(0..4));
    assert!(matches!(
        crosses_bom.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::Input,
            ..
        })
    ));

    let splits_bom = bluesky_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFabcdef").with_context(Context::BlueskyFacets(&[1..4])),
            budget,
        )
        .unwrap();
    assert_eq!(splits_bom.consumed_signature(), Some(0..3));
    assert_eq!(splits_bom.refusal_source, None);
    assert_eq!(
        splits_bom.verdict,
        Verdict::Refuse(Refusal::BlueskyFacet {
            index: 0,
            range: 1..4,
            issue: FacetIssue::SplitsScalar,
        })
    );

    // Subsequent repair refusal after stripped BOM must not double-shift refusal_source.
    let bluesky_emoji = Profile::builder()
        .destination("bluesky")
        .ingress(strip)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let emoji_removed = bluesky_emoji
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBF\xF0\x9F\x98\x80 #tag")
                .with_context(Context::BlueskyFacets(&[3..7])),
            budget,
        )
        .unwrap();
    assert_eq!(emoji_removed.refusal_source, Some(3..7));
    assert!(matches!(
        emoji_removed.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::Input,
            ..
        })
    ));

    let nfc_crossed = bluesky_nfc
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFe\xCC\x81")
                .with_context(Context::BlueskyFacets(&[3..4])),
            budget,
        )
        .unwrap();
    assert_eq!(nfc_crossed.refusal_source, Some(3..4));
    assert!(matches!(
        nfc_crossed.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::Input,
            ..
        })
    ));

    // 4. YouTubeTagRanges with StripEncodedSignature.
    let yt_strip = Profile::builder()
        .destination("youtube-tags")
        .ingress(strip)
        .build()
        .unwrap();

    // Raw EF BB BF + "abcd" with [0, 5), [5, 7) -> Pass preserving "ab" and "cd".
    let yt_pass = yt_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFabcd")
                .with_context(Context::YouTubeTagRanges(&[0..5, 5..7])),
            budget,
        )
        .unwrap();
    assert_eq!(yt_pass.verdict, Verdict::Pass);
    assert_eq!(yt_pass.output.as_deref(), Some("abcd"));
    assert_eq!(yt_pass.consumed_signature(), Some(0..3));
    assert_eq!(
        yt_pass.output_context,
        Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
            0..2,
            2..4
        ])))
    );

    // Raw EF BB BF + non-Latin-1 single scalars "\u{3042}\u{3044}" with [0, 6), [6, 9) -> Pass.
    let yt_non_latin1 = yt_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBF\xE3\x81\x82\xE3\x81\x84")
                .with_context(Context::YouTubeTagRanges(&[0..6, 6..9])),
            budget,
        )
        .unwrap();
    assert_eq!(yt_non_latin1.verdict, Verdict::Pass);
    assert_eq!(yt_non_latin1.output.as_deref(), Some("あい"));
    assert_eq!(
        yt_non_latin1.output_context,
        Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
            0..3,
            3..6
        ])))
    );

    // Raw EF BB BF + "ab" with [0, 4), [4, 5) validates boundaries and projects to "a" and "b"
    // (YouTube drops single Latin-1 tag "a" at tag 0 with tag-relative refusal_source 0..1).
    let yt_single_latin1 = yt_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFab")
                .with_context(Context::YouTubeTagRanges(&[0..4, 4..5])),
            budget,
        )
        .unwrap();
    assert_eq!(yt_single_latin1.consumed_signature(), Some(0..3));
    assert_eq!(yt_single_latin1.refusal_source, Some(0..1));
    assert!(matches!(
        yt_single_latin1.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::YouTubeTag(0),
            ..
        })
    ));

    // BOM-only first tag [0, 3) + [3, 5) on EF BB BF + "ab" -> Pass with empty "" + "ab".
    let yt_empty_bom_tag = yt_strip
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFab")
                .with_context(Context::YouTubeTagRanges(&[0..3, 3..5])),
            budget,
        )
        .unwrap();
    assert_eq!(yt_empty_bom_tag.verdict, Verdict::Pass);
    assert_eq!(yt_empty_bom_tag.output.as_deref(), Some("ab"));
    assert_eq!(yt_empty_bom_tag.consumed_signature(), Some(0..3));
    assert_eq!(
        yt_empty_bom_tag.output_context,
        Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
            0..0,
            0..2
        ])))
    );

    // Repaired tag after stripped BOM: EF BB BF + "e\u{0301}xab" with [0, 7), [7, 9) + NonNfc.
    let yt_nfc = Profile::builder()
        .destination("youtube-tags")
        .ingress(strip)
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    let yt_repaired = yt_nfc
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFe\xCC\x81xab")
                .with_context(Context::YouTubeTagRanges(&[0..7, 7..9])),
            budget,
        )
        .unwrap();
    assert_eq!(yt_repaired.verdict, Verdict::Pass);
    assert_eq!(yt_repaired.output.as_deref(), Some("éxab"));
    assert_eq!(
        yt_repaired.output_context,
        Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
            0..3,
            3..5
        ])))
    );
    assert_eq!(
        yt_repaired.repairs,
        [Repair {
            rule: Rule::NonNfc,
            text: SourceText::YouTubeTag(0),
            source: 0..3,
        }]
    );

    // Repaired single Latin-1 tag after stripped BOM: "e\u{0301}" -> "é" is refused with tag-relative 0..3.
    let yt_repaired_single = yt_nfc
        .apply(
            ProfileInput::new(b"\xEF\xBB\xBFe\xCC\x81ab")
                .with_context(Context::YouTubeTagRanges(&[0..6, 6..8])),
            budget,
        )
        .unwrap();
    assert_eq!(yt_repaired_single.refusal_source, Some(0..3));
    assert!(matches!(
        yt_repaired_single.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::YouTubeTag(0),
            ..
        })
    ));

    // Invalid YouTube splits/ranges under StripEncodedSignature -> Err(InvalidTagRanges).
    for bad_ranges in [[1..4, 4..5].as_slice(), &[0..2, 2..5], &[0..4], &[3..5]] {
        let err = yt_strip
            .apply(
                ProfileInput::new(b"\xEF\xBB\xBFab")
                    .with_context(Context::YouTubeTagRanges(bad_ranges)),
                budget,
            )
            .unwrap_err();
        assert!(
            matches!(err, Error::InvalidTagRanges),
            "expected InvalidTagRanges for {bad_ranges:?}, got {err:?}"
        );
    }
}

#[test]
fn limits_enforce_max_policy_int_across_all_constructors_and_round_trip() {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    for unit in [
        Unit::Bytes,
        Unit::Scalars,
        Unit::Utf16Units,
        Unit::Graphemes,
    ] {
        // Exact MAX_POLICY_INT succeeds and round-trips byte-for-byte through canonical JSON.
        let custom_max = PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .min_limit(unit, MAX_POLICY_INT)
            .max_limit(unit, MAX_POLICY_INT)
            .build()
            .unwrap();
        let custom_json = custom_max.to_canonical_json();
        assert_eq!(
            ResolvedPolicy::from_json_str(&custom_json)
                .unwrap()
                .to_canonical_json(),
            custom_json
        );

        let mut exact_limits = Limits::empty();
        *exact_limits.get_mut(unit) = LimitBounds {
            min: Some(MAX_POLICY_INT),
            max: Some(MAX_POLICY_INT),
        };
        assert!(exact_limits.get(unit).is_valid());
        let field_max = ResolvedPolicy::field(
            Edition::U18_0_2026,
            FieldId::PROSE_V1,
            latin_repertoire(),
            exact_limits,
            IngressConfig::default(),
        )
        .unwrap();
        let field_json = field_max.to_canonical_json();
        assert_eq!(
            ResolvedPolicy::from_json_str(&field_json)
                .unwrap()
                .to_canonical_json(),
            field_json
        );

        let profile_max = Profile::builder()
            .edition(Edition::U18_0_2026)
            .field(FieldId::PROSE_V1)
            .repertoire(latin_repertoire())
            .min_limit(unit, MAX_POLICY_INT)
            .max_limit(unit, MAX_POLICY_INT)
            .build()
            .unwrap();
        let eff_json = profile_max.effective_policy().unwrap();
        assert_eq!(eff_json, field_json);
        assert_eq!(
            Profile::from_policy_doc(eff_json.as_bytes())
                .unwrap()
                .effective_policy()
                .unwrap(),
            eff_json
        );
        assert_eq!(
            Profile::from_resolved_policy(field_max.clone())
                .unwrap()
                .effective_policy()
                .unwrap(),
            field_json
        );

        // Derived PolicyBuilder & ProfileBuilder at MAX_POLICY_INT succeed.
        let derived_policy = field_max
            .clone()
            .into_builder()
            .repertoire(greek_repertoire())
            .build()
            .unwrap();
        assert_eq!(
            ResolvedPolicy::from_json_str(&derived_policy.to_canonical_json())
                .unwrap()
                .to_canonical_json(),
            derived_policy.to_canonical_json()
        );
        let derived_profile = profile_max
            .into_builder()
            .repertoire(greek_repertoire())
            .build()
            .unwrap();
        assert_eq!(
            derived_profile.effective_policy().unwrap(),
            derived_policy.to_canonical_json()
        );

        // Out-of-range limits fail across all constructors for both min and max.
        for bad in [MAX_POLICY_INT + 1, u64::MAX] {
            assert_eq!(
                PolicyBuilder::new()
                    .repertoire(Repertoire::unrestricted())
                    .min_limit(unit, bad)
                    .build(),
                Err(BuildError::LimitOutOfRange(unit))
            );
            assert_eq!(
                PolicyBuilder::new()
                    .repertoire(Repertoire::unrestricted())
                    .max_limit(unit, bad)
                    .build(),
                Err(BuildError::LimitOutOfRange(unit))
            );
            assert_eq!(
                field_max
                    .clone()
                    .into_builder()
                    .min_limit(unit, bad)
                    .build(),
                Err(BuildError::LimitOutOfRange(unit))
            );
            assert_eq!(
                field_max
                    .clone()
                    .into_builder()
                    .max_limit(unit, bad)
                    .build(),
                Err(BuildError::LimitOutOfRange(unit))
            );

            for bad_bounds in [
                LimitBounds {
                    min: Some(bad),
                    max: None,
                },
                LimitBounds {
                    min: None,
                    max: Some(bad),
                },
            ] {
                assert!(!bad_bounds.is_valid());
                let mut bad_limits = Limits::empty();
                *bad_limits.get_mut(unit) = bad_bounds;
                assert_eq!(
                    ResolvedPolicy::field(
                        Edition::U18_0_2026,
                        FieldId::PROSE_V1,
                        latin_repertoire(),
                        bad_limits,
                        IngressConfig::default(),
                    ),
                    Err(BuildError::LimitOutOfRange(unit))
                );
                assert_eq!(
                    Profile::from_field(
                        FieldId::PROSE_V1,
                        latin_repertoire(),
                        bad_limits,
                        IngressConfig::default(),
                    )
                    .unwrap_err(),
                    BuildError::LimitOutOfRange(unit)
                );
            }

            assert_eq!(
                Profile::builder().min_limit(unit, bad).build().unwrap_err(),
                BuildError::LimitOutOfRange(unit)
            );
            assert_eq!(
                Profile::builder().max_limit(unit, bad).build().unwrap_err(),
                BuildError::LimitOutOfRange(unit)
            );
            assert_eq!(
                Profile::builder()
                    .field(FieldId::PROSE_V1)
                    .repertoire(latin_repertoire())
                    .max_limit(unit, bad)
                    .build()
                    .unwrap_err(),
                BuildError::LimitOutOfRange(unit)
            );
            assert_eq!(
                Profile::named("bluesky")
                    .unwrap()
                    .into_builder()
                    .max_limit(unit, bad)
                    .build()
                    .unwrap_err(),
                BuildError::LimitOutOfRange(unit)
            );
            assert_eq!(
                Profile::named("bluesky")
                    .unwrap()
                    .into_builder()
                    .min_limit(unit, bad)
                    .build()
                    .unwrap_err(),
                BuildError::LimitOutOfRange(unit)
            );
        }

        // 64-bit usize boundary tests for ProfileBuilder::limit and Profile::limit.
        if let Ok(exact_usize) = usize::try_from(MAX_POLICY_INT) {
            let via_limit = Profile::field("prose@1", Pack::Latin)
                .unwrap()
                .limit(unit, exact_usize);
            let json = via_limit.effective_policy().unwrap();
            assert_eq!(
                ResolvedPolicy::from_json_str(&json)
                    .unwrap()
                    .to_canonical_json(),
                json
            );
        }
        if let Ok(over_usize) = usize::try_from(MAX_POLICY_INT + 1) {
            for bad_usize in [over_usize, usize::MAX] {
                assert_eq!(
                    Profile::builder()
                        .limit(unit, bad_usize)
                        .build()
                        .unwrap_err(),
                    BuildError::LimitOutOfRange(unit)
                );
                let out_of_range = Profile::field("prose@1", Pack::Latin)
                    .unwrap()
                    .limit(unit, bad_usize);
                assert_eq!(
                    out_of_range.resolved_policy(),
                    Err(BuildError::LimitOutOfRange(unit))
                );
                assert_eq!(
                    out_of_range.effective_policy(),
                    Err(BuildError::LimitOutOfRange(unit))
                );
                assert_eq!(
                    out_of_range.policy_digest(),
                    Err(BuildError::LimitOutOfRange(unit))
                );
                assert_eq!(
                    out_of_range.policy_digest_hex(),
                    Err(BuildError::LimitOutOfRange(unit))
                );
                assert_eq!(
                    out_of_range.clone().into_builder().build().unwrap_err(),
                    BuildError::LimitOutOfRange(unit)
                );
                let applied = out_of_range.apply("abc", budget).unwrap();
                assert_eq!(applied.policy_digest(), None);
                assert_eq!(applied.policy_digest_hex(), None);
            }
        }
    }
}
