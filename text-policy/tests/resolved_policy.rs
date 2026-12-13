#![allow(clippy::unwrap_used)]

use bounded_unicode::Edition;
use text_policy::{
    BomMode, BuildError, FieldId, IngressConfig, IngressMode, LimitBounds, Limits, Pack, PackId,
    PackSet, PolicyBuilder, Profile, Repertoire, ResolvedPolicy, Rule, RuleAction, RuleEntry,
    RuleId, Stage, Unit,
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
    assert_eq!(profile.field_id(), Some("label@1"));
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
}
