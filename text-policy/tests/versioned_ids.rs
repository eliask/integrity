#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeSet, HashSet};

use text_policy::{
    Action, Budget, BuildError, FieldId, Pack, PackId, PackSet, PolicyMatcher, Profile, Refusal,
    RepairImpact, Repertoire, Rule, RuleId, UnknownId, Verdict,
};

const BUDGET: Budget = Budget::new()
    .with_input_bytes(4096)
    .with_work(262_144)
    .with_findings(100)
    .with_output_bytes(4096);

#[test]
fn rule_ids_round_trip_and_sort_lexically() {
    assert_eq!(RuleId::ALL.len(), 19);
    assert_eq!(RuleId::from_id("repertoire@1"), None);
    assert_eq!(RuleId::from_id("unknown@1"), None);
    assert_eq!(RuleId::from_id(""), None);
    assert_eq!("repertoire@1".parse::<RuleId>(), Err(UnknownId));
    assert_eq!(RuleId::try_from(Rule::Repertoire), Err(UnknownId));

    let mut seen = HashSet::new();
    let mut prev_priority = 0u16;
    for &id in RuleId::ALL {
        assert!(seen.insert(id), "duplicate RuleId in ALL: {id}");
        assert_eq!(RuleId::from_id(id.as_str()), Some(id));
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().parse::<RuleId>(), Ok(id));
        assert_eq!(RuleId::try_from(Rule::from(id)), Ok(id));

        let prio = id.matcher_priority();
        assert!(
            prio > prev_priority,
            "{id} priority {prio} <= {prev_priority}"
        );
        prev_priority = prio;
    }

    assert!(RuleId::BIDI_CONTROLS_V1 < RuleId::TAG_PAYLOADS_V1);
    let sorted: BTreeSet<RuleId> = RuleId::ALL.iter().copied().collect();
    let sorted_strs: Vec<&str> = sorted.iter().map(RuleId::as_str).collect();
    let mut expected_strs: Vec<&str> = RuleId::ALL.iter().map(RuleId::as_str).collect();
    expected_strs.sort_unstable();
    assert_eq!(sorted_strs, expected_strs);
}

#[test]
fn pack_and_field_ids_round_trip_and_sort_lexically() {
    assert_eq!(PackId::ALL.len(), 4);
    assert_eq!(
        PackId::ALL,
        &[
            PackId::CJK_LIMITED_V1,
            PackId::CYRILLIC_LIMITED_V1,
            PackId::GREEK_LIMITED_V1,
            PackId::LATIN_V1,
        ]
    );
    assert_eq!(PackId::from_id("unknown@1"), None);
    assert_eq!("unknown@1".parse::<PackId>(), Err(UnknownId));
    for &id in PackId::ALL {
        assert_eq!(PackId::from_id(id.as_str()), Some(id));
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().parse::<PackId>(), Ok(id));
        assert_eq!(PackId::from(Pack::from(id)), id);
    }
    for pair in PackId::ALL.windows(2) {
        assert!(pair[0] < pair[1]);
        assert!(pair[0].as_str() < pair[1].as_str());
    }

    assert_eq!(FieldId::ALL.len(), 2);
    assert_eq!(FieldId::ALL, &[FieldId::LABEL_V1, FieldId::PROSE_V1]);
    assert_eq!(FieldId::from_id("unknown@1"), None);
    assert_eq!("unknown@1".parse::<FieldId>(), Err(UnknownId));
    for &id in FieldId::ALL {
        assert_eq!(FieldId::from_id(id.as_str()), Some(id));
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().parse::<FieldId>(), Ok(id));
    }
    assert!(FieldId::LABEL_V1 < FieldId::PROSE_V1);
}

#[test]
fn rule_descriptors_and_policy_matcher_priorities_match_core_1() {
    let expected_priorities = [
        (RuleId::TAG_PAYLOADS_V1, 1),
        (RuleId::EMOJI_V1, 2),
        (RuleId::BIDI_CONTROLS_V1, 3),
        (RuleId::INVISIBLES_V1, 4),
        (RuleId::CONTROLS_V1, 5),
        (RuleId::CONTROLS_EXCEPT_TAB_LF_V1, 6),
        (RuleId::STYLED_ALPHANUMERICS_V1, 7),
        (RuleId::PRIVATE_USE_V1, 8),
        (RuleId::UNASSIGNED_V1, 9),
        (RuleId::NON_NFC_V1, 10),
        (RuleId::CR_V1, 11),
        (RuleId::LINE_BREAKS_V1, 12),
        (RuleId::PASTE_DEBRIS_V1, 13),
        (RuleId::SPACE_VARIANTS_V1, 14),
        (RuleId::HYPHEN_VARIANTS_V1, 15),
        (RuleId::LINE_END_WHITESPACE_V1, 16),
        (RuleId::OUTER_WHITESPACE_V1, 17),
        (RuleId::REPEATED_SPACES_V1, 18),
        (RuleId::MIXED_SCRIPT_WORDS_V1, 20),
    ];
    for (id, prio) in expected_priorities {
        let desc = id.descriptor();
        assert_eq!(desc.id(), id.as_str());
        assert_eq!(desc.matcher_priority(), prio);
        assert_eq!(PolicyMatcher::from(id).matcher_priority(), prio);
    }

    assert_eq!(PolicyMatcher::REPERTOIRE_MATCHER_PRIORITY, 19);
    assert_eq!(PolicyMatcher::Repertoire.matcher_priority(), 19);
    assert!(
        RuleId::REPEATED_SPACES_V1.matcher_priority()
            < PolicyMatcher::Repertoire.matcher_priority()
    );
    assert!(
        PolicyMatcher::Repertoire.matcher_priority()
            < RuleId::MIXED_SCRIPT_WORDS_V1.matcher_priority()
    );

    let expected_repairs = [
        (RuleId::CR_V1, 1, RepairImpact::Spelling),
        (RuleId::PASTE_DEBRIS_V1, 2, RepairImpact::Layout),
        (RuleId::SPACE_VARIANTS_V1, 3, RepairImpact::Layout),
        (RuleId::HYPHEN_VARIANTS_V1, 4, RepairImpact::Layout),
        (
            RuleId::LINE_END_WHITESPACE_V1,
            5,
            RepairImpact::DiscardedWhitespace,
        ),
        (
            RuleId::OUTER_WHITESPACE_V1,
            6,
            RepairImpact::DiscardedWhitespace,
        ),
        (RuleId::NON_NFC_V1, 7, RepairImpact::Spelling),
    ];
    for (id, repair_prio, impact) in expected_repairs {
        let desc = id.descriptor();
        assert!(desc.is_repairable());
        assert_eq!(desc.repair_priority(), Some(repair_prio));
        assert_eq!(desc.impact(), Some(impact));
        assert_eq!(id.repair_priority(), Some(repair_prio));
        assert_eq!(id.repair_impact(), Some(impact));
    }

    for &id in RuleId::ALL {
        let is_schema_1_repair = expected_repairs.iter().any(|&(r, _, _)| r == id);
        if !is_schema_1_repair {
            let desc = id.descriptor();
            assert!(!desc.is_repairable(), "{id} must not be repairable");
            assert_eq!(desc.repair_priority(), None);
            assert_eq!(desc.impact(), None);
        }
    }
    assert!(!RuleId::EMOJI_V1.descriptor().is_repairable());
    assert_eq!(RuleId::EMOJI_V1.repair_priority(), None);
    assert_eq!(RuleId::EMOJI_V1.repair_impact(), None);
}

#[test]
fn pack_set_rejects_empty_deduplicates_and_merges() {
    assert_eq!(
        PackSet::new(std::iter::empty()),
        Err(BuildError::EmptyPacks)
    );
    assert_eq!(PackSet::new([]), Err(BuildError::EmptyPacks));

    let repeated_input = std::iter::repeat_n(PackId::LATIN_V1, 40)
        .chain(std::iter::repeat_n(PackId::CJK_LIMITED_V1, 40));
    let mut set = PackSet::new(repeated_input).unwrap();
    assert_eq!(set.len(), 2);
    assert!(!set.is_empty());
    assert!(set.contains(PackId::CJK_LIMITED_V1));
    assert!(set.contains(PackId::LATIN_V1));
    assert!(!set.contains(PackId::GREEK_LIMITED_V1));
    assert_eq!(
        set.iter().collect::<Vec<_>>(),
        [PackId::CJK_LIMITED_V1, PackId::LATIN_V1]
    );

    set.insert(PackId::GREEK_LIMITED_V1);
    set.insert(PackId::LATIN_V1);
    assert_eq!(set.len(), 3);
    assert_eq!(
        set.iter().collect::<Vec<_>>(),
        [
            PackId::CJK_LIMITED_V1,
            PackId::GREEK_LIMITED_V1,
            PackId::LATIN_V1
        ]
    );

    let single = PackSet::single(PackId::CYRILLIC_LIMITED_V1);
    assert_eq!(single.len(), 1);
    let union = set.union(&single);
    assert_eq!(union, PackSet::MULTILINGUAL_LIMITED);
    assert_eq!(union.len(), 4);
}

#[test]
fn repertoire_and_builder_reject_conflicts_and_accept_all_rules() {
    let unrestricted = Repertoire::unrestricted();
    assert!(unrestricted.is_unrestricted());
    assert_eq!(unrestricted.pack_set(), None);

    let packs = PackSet::single(PackId::LATIN_V1);
    let restricted = Repertoire::packs(packs.clone());
    assert!(!restricted.is_unrestricted());
    assert_eq!(restricted.pack_set(), Some(&packs));

    let profile = Profile::builder()
        .repertoire(unrestricted.clone())
        .reject(RuleId::BIDI_CONTROLS_V1)
        .build()
        .unwrap();
    assert!(profile.repertoire().is_unrestricted());
    assert_eq!(profile.packs().count(), 0);
    assert_eq!(
        profile.apply("こんにちは", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    assert!(matches!(
        profile.apply("a\u{202E}b", BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::BidiControls,
            ..
        })
    ));

    let latin_profile = Profile::builder()
        .repertoire(restricted.clone())
        .build()
        .unwrap();
    assert_eq!(latin_profile.repertoire(), &restricted);
    assert_eq!(latin_profile.packs().collect::<Vec<_>>(), ["latin@1"]);
    assert_eq!(
        latin_profile.rules().collect::<Vec<_>>(),
        [(Rule::Repertoire, Action::Reject)]
    );
    assert_eq!(
        latin_profile.apply("hello", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    assert!(matches!(
        latin_profile.apply("pаypal", BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::Repertoire,
            ..
        })
    ));

    for conflicting in [
        Profile::builder()
            .repertoire(unrestricted.clone())
            .repertoire(unrestricted.clone()),
        Profile::builder()
            .repertoire(unrestricted.clone())
            .repertoire(restricted.clone()),
        Profile::builder()
            .repertoire(restricted.clone())
            .repertoire(unrestricted.clone()),
        Profile::builder()
            .repertoire(restricted.clone())
            .repertoire(restricted.clone()),
        Profile::builder()
            .repertoire(unrestricted.clone())
            .reject(Rule::Repertoire),
        Profile::builder()
            .reject(Rule::Repertoire)
            .repertoire(unrestricted.clone()),
        Profile::builder()
            .repertoire(unrestricted)
            .allow(PackId::LATIN_V1),
        Profile::builder()
            .allow(PackId::LATIN_V1)
            .repertoire(Repertoire::unrestricted()),
    ] {
        assert_eq!(
            conflicting.build().unwrap_err(),
            BuildError::ConflictingRepertoire
        );
    }

    let all_rules = Profile::builder()
        .reject(RuleId::ALL)
        .repertoire(restricted)
        .build()
        .unwrap();
    assert_eq!(all_rules.rules().count(), 20);
}
