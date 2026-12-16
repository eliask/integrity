#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used, clippy::single_range_in_vec_init)]

use bounded_unicode::Edition;
use text_policy::{
    Attribution, BomMode, Budget, BuildError, DecidingTarget, EncodingErrorKind, Exhaustion,
    FieldId, FitBoundary, IngressConfig, IngressMode, Input, LimitBounds, Limits, MAX_POLICY_INT,
    Outcome, PackId, PackSet, PolicyBuilder, PolicyDocumentError, PolicySpec, Profile,
    ProjectedSpan, RefusalClass, RefusalReason, Repertoire, ReportOptions, ResolvedPolicy,
    RuleAction, RuleEntry, RuleId, Span, Stage, Unit,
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
        "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded"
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

    // 3. Set repertoire to unrestricted -> retains prose@1, keeps rules and max 100.
    let unrestricted = base
        .clone()
        .into_builder()
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(unrestricted.field_id(), Some(FieldId::PROSE_V1));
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
fn direct_field_construction_accepts_both_packs_and_unrestricted() {
    for field in [FieldId::PROSE_V1, FieldId::LABEL_V1] {
        let resolved = ResolvedPolicy::field(
            Edition::LATEST,
            field,
            Repertoire::unrestricted(),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        assert_eq!(resolved.field_id(), Some(field));
        assert!(resolved.repertoire().is_unrestricted());
        assert_eq!(
            Profile::from_field(
                field,
                Repertoire::unrestricted(),
                Limits::empty(),
                IngressConfig::default(),
            )
            .unwrap()
            .field_id(),
            Some(field)
        );
        assert_eq!(
            PolicyBuilder::new()
                .field(field)
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap()
                .field_id(),
            Some(field)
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
        profile.resolved_policy().field_id(),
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
            assert!(matches!(
                PolicyBuilder::new()
                    .repertoire(Repertoire::unrestricted())
                    .repair(rule)
                    .build(),
                Err(BuildError::NoRepair(_))
            ));
        }
    }
    assert!(matches!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::EMOJI_V1)
            .build(),
        Err(BuildError::NoRepair(_))
    ));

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
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .repertoire(greek_repertoire()),
        PolicyBuilder::new()
            .repertoire(greek_repertoire())
            .allow(PackId::LATIN_V1),
        PolicyBuilder::new().allow(PackId::LATIN_V1).allow(greek),
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .allow(PackId::LATIN_V1),
    ] {
        assert_eq!(
            builder.build().unwrap_err(),
            BuildError::ConflictingRepertoire
        );
    }

    let mut max_100 = Limits::empty();
    max_100.graphemes.max = Some(100);
    let profile = Profile::from_field(
        FieldId::PROSE_V1,
        latin_repertoire(),
        max_100,
        IngressConfig::default(),
    )
    .unwrap();
    assert_eq!(profile.resolved_policy(), &prose_max_100());

    let custom = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::BIDI_CONTROLS_V1)
        .repair(RuleId::NON_NFC_V1)
        .max_limit(Unit::Bytes, 64)
        .build()
        .unwrap();
    assert_eq!(custom.field_id(), None);
    assert_eq!(custom.repertoire(), &Repertoire::unrestricted());
    assert_eq!(
        custom.limits().bytes,
        LimitBounds {
            min: None,
            max: Some(64),
        }
    );

    let mut min_ten = Limits::empty();
    min_ten.graphemes.min = Some(10);
    let base_min_ten = ResolvedPolicy::field(
        Edition::U18_0_2026,
        FieldId::PROSE_V1,
        latin_repertoire(),
        min_ten,
        IngressConfig::default(),
    )
    .unwrap();
    assert_eq!(
        base_min_ten
            .into_builder()
            .max_limit(Unit::Graphemes, 5)
            .build(),
        Err(BuildError::ConflictingLimits(Unit::Graphemes))
    );
}

#[test]
fn policy_doc_and_builder_profiles_agree_and_expose_effective_identity() {
    let budget = Budget::new()
        .with_input_bytes(4096)
        .with_work(262_144)
        .with_output_bytes(4096);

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
    let expected_prose_digest = "1529e725d7362276077de9465684f6378cf9959d311dab703129444a3712d43f";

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
        let r1 = prose_from_spec.evaluate_with_options(
            Input::utf8_bytes(input),
            budget,
            &ReportOptions::default(),
        );
        let r2 = prose_from_doc.evaluate_with_options(
            Input::utf8_bytes(input),
            budget,
            &ReportOptions::default(),
        );
        let r3 = prose_from_field.evaluate_with_options(
            Input::utf8_bytes(input),
            budget,
            &ReportOptions::default(),
        );
        assert_eq!(r1.outcome(), r2.outcome());
        assert_eq!(r2.outcome(), r3.outcome());
        assert_eq!(r1.policy(), r2.policy());
        assert_eq!(r2.policy(), r3.policy());
        assert_eq!(r1.policy().edition(), Edition::U18_0_2026);
        assert_eq!(r1.policy().edition_digest(), Edition::U18_0_2026.digest());
        assert_eq!(r1.policy().field(), Some(FieldId::PROSE_V1));
        assert_eq!(
            r1.policy().policy_digest_hex().as_deref(),
            Some(expected_prose_digest)
        );
        assert_eq!(
            r1.policy().policy_digest(),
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
    let mut label_limits = Limits::empty();
    label_limits.graphemes.max = Some(80);
    let label_from_field = Profile::from_field(
        FieldId::LABEL_V1,
        Repertoire::packs(PackSet::new([PackId::GREEK_LIMITED_V1, PackId::LATIN_V1]).unwrap()),
        label_limits,
        IngressConfig::default(),
    )
    .unwrap();
    let expected_label_digest = "aa37a523e2713c1c29586f93f06077c8a7775dae75de95c96d38f4ec1ef6cbc4";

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
        let r_doc = label_from_doc.evaluate_with_options(input, budget, &ReportOptions::default());
        let r_field =
            label_from_field.evaluate_with_options(input, budget, &ReportOptions::default());
        assert_eq!(r_doc.outcome(), r_field.outcome());
        assert_eq!(r_doc.policy().field(), Some(FieldId::LABEL_V1));
        assert_eq!(
            r_doc.policy().policy_digest_hex().as_deref(),
            Some(expected_label_digest)
        );
    }

    // 3. Custom JSON document vs PolicyBuilder
    let custom_json = r#"{
        "schema": 1,
        "semantics": "core@1",
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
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
    let expected_custom_digest = "fb8cf5d99ebf8183684b4c47ff4b661481c0e51ac684f35baec33ac24bcd75fe";
    let custom_from_doc = Profile::from_policy_doc(custom_json.as_bytes()).unwrap();
    let custom_from_builder = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .edition(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .reject(&[RuleId::CONTROLS_V1, RuleId::BIDI_CONTROLS_V1])
            .repair(&[RuleId::NON_NFC_V1])
            .max_limit(Unit::Bytes, 96)
            .min_limit(Unit::Graphemes, 1)
            .build()
            .unwrap(),
    )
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
        let r_doc = custom_from_doc.evaluate_with_options(input, budget, &ReportOptions::default());
        let r_builder =
            custom_from_builder.evaluate_with_options(input, budget, &ReportOptions::default());
        assert_eq!(r_doc.outcome(), r_builder.outcome());
        assert_eq!(r_doc.policy().field(), None);
        assert_eq!(
            r_doc.policy().policy_digest_hex().as_deref(),
            Some(expected_custom_digest)
        );
    }

    // ResolvedPolicy::into_builder() preserves edition, ingress, limits, repertoire, rules,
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
    let kept_profile = Profile::from_resolved_policy(
        base_profile
            .resolved_policy()
            .clone()
            .into_builder()
            .repertoire(greek_repertoire())
            .build()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(kept_profile.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(kept_profile.resolved_policy().ingress(), strip_ingress);
    assert_eq!(
        kept_profile.resolved_policy().limits().graphemes.min,
        Some(2)
    );
    assert_eq!(
        kept_profile.resolved_policy().repertoire(),
        &greek_repertoire()
    );

    let dropped_by_rule = Profile::from_resolved_policy(
        base_profile
            .resolved_policy()
            .clone()
            .into_builder()
            .without(RuleId::CR_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(dropped_by_rule.field_id(), None);

    let derived_profile = Profile::from_resolved_policy(
        base_profile
            .resolved_policy()
            .clone()
            .into_builder()
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(derived_profile.field_id(), Some(FieldId::PROSE_V1));
    let derived_resolved = derived_profile.resolved_policy();
    assert_eq!(derived_resolved.ingress(), strip_ingress);
    assert_eq!(derived_resolved.limits().graphemes.min, Some(2));
    assert_eq!(derived_resolved.repertoire(), &Repertoire::unrestricted());
    let derived_eval =
        derived_profile.evaluate_with_options("a", budget, &ReportOptions::default());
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
    let budget = Budget::new()
        .with_input_bytes(4096)
        .with_work(262_144)
        .with_output_bytes(4096);

    let strip_prose = Profile::from_field(
        FieldId::PROSE_V1,
        latin_repertoire(),
        Limits::empty(),
        IngressConfig::strip_encoded_signature(),
    )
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
    let reject_paste = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .ingress(IngressConfig::strip_encoded_signature())
            .repertoire(Repertoire::unrestricted())
            .reject(&[RuleId::PASTE_DEBRIS_V1])
            .build()
            .unwrap(),
    )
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
    let budget = Budget::new()
        .with_input_bytes(4096)
        .with_work(262_144)
        .with_output_bytes(4096);

    // Examples from spec/core-1.md tie-break section:
    // "a" with min(scalars, 2) and min(graphemes, 2) -> MinLimit(scalars, 2).
    let scalars_before_graphemes = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .min_limit(Unit::Graphemes, 2)
            .min_limit(Unit::Scalars, 2)
            .build()
            .unwrap(),
    )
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
    let max_before_min = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .min_limit(Unit::Bytes, 2)
            .max_limit(Unit::Graphemes, 0)
            .build()
            .unwrap(),
    )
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
    let repaired_min_bytes = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::NON_NFC_V1])
            .min_limit(Unit::Graphemes, 2)
            .min_limit(Unit::Utf16Units, 2)
            .min_limit(Unit::Scalars, 2)
            .min_limit(Unit::Bytes, 3)
            .build()
            .unwrap(),
    )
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

    let repaired_min_utf16 = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::NON_NFC_V1])
            .min_limit(Unit::Graphemes, 2)
            .min_limit(Unit::Utf16Units, 2)
            .build()
            .unwrap(),
    )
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

    let repaired_min_graphemes = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::NON_NFC_V1])
            .min_limit(Unit::Graphemes, 2)
            .build()
            .unwrap(),
    )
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
    let repaired_max_and_min = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::NON_NFC_V1])
            .min_limit(Unit::Bytes, 3)
            .max_limit(Unit::Graphemes, 0)
            .build()
            .unwrap(),
    )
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
fn unsupported_emoji_repair_and_non_core_documents_are_rejected() {
    let emoji_repair = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .repair(&[RuleId::EMOJI_V1])
        .build()
        .unwrap_err();
    assert!(matches!(emoji_repair, BuildError::NoRepair(_)));

    let doc_with_emoji_repair = r#"{
        "schema": 1,
        "semantics": "core@1",
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
        "field": null,
        "ingress": {"mode": "strict", "bom": "text"},
        "repertoire": {"mode": "unrestricted"},
        "rules": [
            {"action": "repair", "id": "emoji@1", "stages": ["repair-input", "output-postcondition"]}
        ],
        "limits": {}
    }"#;
    let doc_err = PolicySpec::parse_str(doc_with_emoji_repair)
        .unwrap()
        .resolve()
        .unwrap_err();
    assert!(matches!(doc_err, PolicyDocumentError::NoRepair));

    let non_core_doc = r#"{
        "schema": 1,
        "semantics": "bluesky@1",
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
        "field": null,
        "ingress": {"mode": "strict", "bom": "text"},
        "repertoire": {"mode": "unrestricted"},
        "rules": [],
        "limits": {}
    }"#;
    assert!(Profile::from_policy_doc(non_core_doc.as_bytes()).is_err());
}

#[test]
fn strip_encoded_signature_composes_with_edit_map() {
    struct UnlimitedMeter;
    impl bounded_unicode::Meter for UnlimitedMeter {
        type Error = std::convert::Infallible;
        fn charge(&mut self, _units: u64) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    let budget = Budget::new()
        .with_input_bytes(4096)
        .with_work(262_144)
        .with_output_bytes(4096);
    let strip = IngressConfig::strip_encoded_signature();
    let opts = ReportOptions::new().edit_map(true);

    // 1. StripEncodedSignature on EF BB BF + "abcdef": raw byte spans shift by -3.
    let strip_only = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .ingress(strip)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap(),
    )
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
    let map = acc.edit_map().unwrap();
    let src_id = res.report().sources().first().unwrap().id();
    let p1 = map
        .project_span(Span::new(src_id, 3, 4).unwrap(), &mut UnlimitedMeter)
        .unwrap();
    let p2 = map
        .project_span(Span::new(src_id, 8, 9).unwrap(), &mut UnlimitedMeter)
        .unwrap();
    assert!(matches!(p1, ProjectedSpan::Exact(s) if s.start() == 0 && s.end() == 1));
    assert!(matches!(p2, ProjectedSpan::Exact(s) if s.start() == 5 && s.end() == 6));

    // BomMode::Text preserves U+FEFF and keeps raw byte offsets unchanged.
    let keep_bom = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .ingress(IngressConfig::strict_text())
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap(),
    )
    .unwrap();
    let kept =
        keep_bom.evaluate_with_options(Input::utf8_bytes(b"\xEF\xBB\xBFabcdef"), budget, &opts);
    let Outcome::Pass(kept_acc) = kept.outcome() else {
        panic!("expected pass, got {kept:?}");
    };
    assert_eq!(kept_acc.as_str(), "\u{FEFF}abcdef");
    assert_eq!(kept_acc.consumed_signature(), None);
    let kept_src = kept.report().sources().first().unwrap().id();
    let kept_proj = kept_acc
        .edit_map()
        .unwrap()
        .project_span(Span::new(kept_src, 3, 4).unwrap(), &mut UnlimitedMeter)
        .unwrap();
    assert!(matches!(kept_proj, ProjectedSpan::Exact(s) if s.start() == 3 && s.end() == 4));

    // 2. Composed BOM strip + non-nfc@1 repair: [7, 12) ("@name") -> output [3, 8).
    let strip_nfc = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .ingress(strip)
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::NON_NFC_V1])
            .build()
            .unwrap(),
    )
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
    let nfc_src = nfc_res.report().sources().first().unwrap().id();
    let projected_handle = nfc_acc
        .edit_map()
        .unwrap()
        .project_span(Span::new(nfc_src, 7, 12).unwrap(), &mut UnlimitedMeter)
        .unwrap();
    assert!(matches!(
        projected_handle,
        ProjectedSpan::Exact(s) if s.start() == 3 && s.end() == 8
    ));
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

    // 3. Spans touching deleted BOM trim to surviving text or Deleted; splitting NFC is Ambiguous.
    let deleted_bom = map
        .project_span(Span::new(src_id, 0, 3).unwrap(), &mut UnlimitedMeter)
        .unwrap();
    assert!(matches!(deleted_bom, ProjectedSpan::Deleted(_)));
    let crosses_bom = map
        .project_span(Span::new(src_id, 0, 4).unwrap(), &mut UnlimitedMeter)
        .unwrap();
    assert!(matches!(
        crosses_bom,
        ProjectedSpan::Exact(s) if s.start() == 0 && s.end() == 1
    ));
    let crosses_nfc = nfc_acc
        .edit_map()
        .unwrap()
        .project_span(Span::new(nfc_src, 3, 4).unwrap(), &mut UnlimitedMeter)
        .unwrap();
    assert!(matches!(crosses_nfc, ProjectedSpan::Ambiguous { .. }));
}

#[test]
fn limits_enforce_max_policy_int_across_all_constructors_and_round_trip() {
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

        let profile_max = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .edition(Edition::U18_0_2026)
                .field(FieldId::PROSE_V1)
                .repertoire(latin_repertoire())
                .min_limit(unit, MAX_POLICY_INT)
                .max_limit(unit, MAX_POLICY_INT)
                .build()
                .unwrap(),
        )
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

        // Derived PolicyBuilder at MAX_POLICY_INT succeeds.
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
        let derived_profile = Profile::from_resolved_policy(
            profile_max
                .resolved_policy()
                .clone()
                .into_builder()
                .repertoire(greek_repertoire())
                .build()
                .unwrap(),
        )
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
                PolicyBuilder::new()
                    .field(FieldId::PROSE_V1)
                    .repertoire(latin_repertoire())
                    .max_limit(unit, bad)
                    .build()
                    .unwrap_err(),
                BuildError::LimitOutOfRange(unit)
            );
        }
    }
}

#[test]
fn policy_builder_compile_matches_build_and_exposes_resolved_policy() {
    let builder = PolicyBuilder::new()
        .field(FieldId::PROSE_V1)
        .repertoire(latin_repertoire())
        .max_limit(Unit::Graphemes, 64)
        .repair(RuleId::NON_NFC_V1);

    let resolved = builder.clone().build().unwrap();
    let compiled = builder.compile().unwrap();
    let from_resolved = Profile::from_resolved_policy(resolved.clone()).unwrap();

    assert_eq!(compiled.resolved_policy(), &resolved);
    assert_eq!(from_resolved.resolved_policy(), &resolved);
    assert_eq!(compiled.policy_digest().unwrap(), resolved.policy_digest());
    assert_eq!(
        compiled.effective_policy().unwrap(),
        resolved.to_canonical_json()
    );

    assert_eq!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::EMOJI_V1)
            .compile()
            .unwrap_err(),
        BuildError::NoRepair(RuleId::EMOJI_V1)
    );
}

#[test]
fn fields_retain_identity_across_packs_and_unrestricted_derived_builders() {
    let latin = Repertoire::packs(PackId::LATIN_V1.into());
    for field in [FieldId::PROSE_V1, FieldId::LABEL_V1] {
        let mut limits = Limits::empty();
        limits.graphemes.min = Some(1);
        limits.graphemes.max = Some(80);
        let from_packs = ResolvedPolicy::field(
            Edition::U18_0_2026,
            field,
            latin.clone(),
            limits,
            IngressConfig::strip_encoded_signature(),
        )
        .unwrap();
        assert_eq!(from_packs.field_id(), Some(field));

        let switched_unrestricted = from_packs
            .clone()
            .into_builder()
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        assert_eq!(switched_unrestricted.field_id(), Some(field));
        assert!(switched_unrestricted.repertoire().is_unrestricted());
        assert_eq!(switched_unrestricted.limits(), &limits);
        assert_eq!(
            switched_unrestricted.ingress(),
            IngressConfig::strip_encoded_signature()
        );

        let net_zero = switched_unrestricted
            .clone()
            .into_builder()
            .without(RuleId::PASTE_DEBRIS_V1)
            .repair(RuleId::PASTE_DEBRIS_V1)
            .repertoire(latin.clone())
            .build()
            .unwrap();
        assert_eq!(net_zero, from_packs);
        assert_eq!(net_zero.field_id(), Some(field));

        let dropped_rule = switched_unrestricted
            .clone()
            .into_builder()
            .without(RuleId::DETACHED_MARKS_V1)
            .build()
            .unwrap();
        assert_eq!(dropped_rule.field_id(), None);

        let profile = Profile::from_resolved_policy(switched_unrestricted.clone()).unwrap();
        assert_eq!(profile.field_id(), Some(field));
        assert_eq!(profile.resolved_policy(), &switched_unrestricted);
        let reparsed = ResolvedPolicy::from_json_str(&profile.effective_policy().unwrap()).unwrap();
        assert_eq!(reparsed, switched_unrestricted);
    }
}
