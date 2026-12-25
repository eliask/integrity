#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::collections::{BTreeSet, HashSet};

use text_policy::{
    Action, Admission, BuildError, CheckPoint, Edition, Location, MatchKind, Options, PackId,
    PackSet, Policy, PolicyBuilder, PresetId, Reason, Refused, RepairImpact, Repertoire, RuleId,
    UnknownId,
};

const OPTIONS: Options = Options::for_max_input(4096);

fn accepted(policy: &Policy, text: &str) -> String {
    match policy.admit(text, &OPTIONS).unwrap() {
        Admission::Pass(accepted) => accepted.as_str().to_owned(),
        Admission::Refuse(refused) => panic!("{text:?} refused: {refused:?}"),
    }
}

fn refused(policy: &Policy, text: &str) -> Refused {
    match policy.admit(text, &OPTIONS).unwrap() {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("{text:?} passed as {:?}", accepted.as_str()),
    }
}

fn exact(start: usize, end: usize) -> Location<'static> {
    Location::Exact(start..end)
}

#[test]
fn rule_ids_round_trip_and_sort_lexically() {
    assert_eq!(RuleId::ALL.len(), 33);
    assert_eq!(RuleId::from_id("repertoire@1"), None);
    assert_eq!(RuleId::from_id("unknown@1"), None);
    assert_eq!(RuleId::from_id(""), None);
    assert_eq!("repertoire@1".parse::<RuleId>(), Err(UnknownId));

    let mut seen = HashSet::new();
    for &id in RuleId::ALL {
        assert!(seen.insert(id), "duplicate RuleId in ALL: {id}");
        assert_eq!(RuleId::from_id(id.as_str()), Some(id));
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().parse::<RuleId>(), Ok(id));
    }

    assert!(RuleId::BIDI_CONTROLS_V1 < RuleId::TAG_PAYLOADS_V1);
    let sorted: BTreeSet<RuleId> = RuleId::ALL.iter().copied().collect();
    let sorted_strs: Vec<&str> = sorted.iter().map(RuleId::as_str).collect();
    let mut expected_strs: Vec<&str> = RuleId::ALL.iter().map(RuleId::as_str).collect();
    expected_strs.sort_unstable();
    assert_eq!(sorted_strs, expected_strs);
}

#[test]
fn pack_and_preset_ids_round_trip_and_sort_lexically() {
    assert_eq!(PackId::ALL.len(), 5);
    assert_eq!(
        PackId::ALL,
        &[
            PackId::ARABIC_SCRIPT_V1,
            PackId::CYRILLIC_TEXT_V1,
            PackId::EAST_ASIAN_TEXT_V1,
            PackId::GREEK_TEXT_V1,
            PackId::LATIN_TEXT_V1,
        ]
    );
    assert_eq!(PackId::from_id("unknown@1"), None);
    assert_eq!("unknown@1".parse::<PackId>(), Err(UnknownId));
    for &id in PackId::ALL {
        assert_eq!(PackId::from_id(id.as_str()), Some(id));
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().parse::<PackId>(), Ok(id));
    }
    for pair in PackId::ALL.windows(2) {
        assert!(pair[0] < pair[1]);
        assert!(pair[0].as_str() < pair[1].as_str());
    }

    assert_eq!(PresetId::ALL.len(), 3);
    assert_eq!(
        PresetId::ALL,
        &[PresetId::LABEL_V1, PresetId::PROSE_V1, PresetId::SOURCE_V1]
    );
    assert_eq!(PresetId::from_id("unknown@1"), None);
    assert_eq!("unknown@1".parse::<PresetId>(), Err(UnknownId));
    for &id in PresetId::ALL {
        assert_eq!(PresetId::from_id(id.as_str()), Some(id));
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().parse::<PresetId>(), Ok(id));
    }
    for pair in PresetId::ALL.windows(2) {
        assert!(pair[0] < pair[1]);
        assert!(pair[0].as_str() < pair[1].as_str());
    }
}

#[test]
fn rule_repairs_match_core_1() {
    let expected_repairs = [
        (RuleId::CR_V1, RepairImpact::Spelling),
        (RuleId::SOFT_HYPHENS_V1, RepairImpact::Layout),
        (RuleId::DIRECTION_MARKS_V1, RepairImpact::Layout),
        (RuleId::PASTE_DEBRIS_V1, RepairImpact::Layout),
        (RuleId::WORD_JOINERS_V1, RepairImpact::Layout),
        (RuleId::SPACE_VARIANTS_V1, RepairImpact::Layout),
        (RuleId::HYPHEN_VARIANTS_V1, RepairImpact::Layout),
        (
            RuleId::LINE_END_WHITESPACE_V1,
            RepairImpact::DiscardedWhitespace,
        ),
        (
            RuleId::OUTER_WHITESPACE_V1,
            RepairImpact::DiscardedWhitespace,
        ),
        (RuleId::LATIN_LIGATURES_V1, RepairImpact::Spelling),
        (RuleId::NON_NFC_V1, RepairImpact::Spelling),
    ];
    for (id, impact) in expected_repairs {
        assert_eq!(id.repair_impact(), Some(impact));
    }

    for &id in RuleId::ALL {
        let is_repair = expected_repairs.iter().any(|&(r, _)| r == id);
        if !is_repair {
            assert_eq!(id.repair_impact(), None, "{id} must not be repairable");
        }
    }
    assert_eq!(RuleId::EMOJI_V1.repair_impact(), None);
}

#[test]
fn pack_set_rejects_empty_deduplicates_and_merges() {
    assert_eq!(
        PackSet::new(std::iter::empty()),
        Err(BuildError::EmptyPacks)
    );
    assert_eq!(PackSet::new([]), Err(BuildError::EmptyPacks));

    let repeated_input = std::iter::repeat_n(PackId::LATIN_TEXT_V1, 40)
        .chain(std::iter::repeat_n(PackId::EAST_ASIAN_TEXT_V1, 40));
    let mut set = PackSet::new(repeated_input).unwrap();
    assert_eq!(set.len(), 2);
    assert!(!set.is_empty());
    assert!(set.contains(PackId::EAST_ASIAN_TEXT_V1));
    assert!(set.contains(PackId::LATIN_TEXT_V1));
    assert!(!set.contains(PackId::GREEK_TEXT_V1));
    assert_eq!(
        set.iter().collect::<Vec<_>>(),
        [PackId::EAST_ASIAN_TEXT_V1, PackId::LATIN_TEXT_V1]
    );

    set.insert(PackId::GREEK_TEXT_V1);
    set.insert(PackId::LATIN_TEXT_V1);
    assert_eq!(set.len(), 3);
    assert_eq!(
        set.iter().collect::<Vec<_>>(),
        [
            PackId::EAST_ASIAN_TEXT_V1,
            PackId::GREEK_TEXT_V1,
            PackId::LATIN_TEXT_V1
        ]
    );

    let single = PackSet::single(PackId::CYRILLIC_TEXT_V1);
    assert_eq!(single.len(), 1);
    let mut union = set;
    for pack in single.iter() {
        union.insert(pack);
    }
    assert_eq!(
        union,
        PackSet::new([
            PackId::LATIN_TEXT_V1,
            PackId::GREEK_TEXT_V1,
            PackId::CYRILLIC_TEXT_V1,
            PackId::EAST_ASIAN_TEXT_V1,
        ])
        .unwrap()
    );
    assert_eq!(union.len(), 4);
}

#[test]
fn repertoire_modes_evaluate_and_a_policy_can_reject_every_rule() {
    let unrestricted = Repertoire::unrestricted();
    assert_eq!(unrestricted.pack_set(), None);

    let packs = PackSet::single(PackId::LATIN_TEXT_V1);
    let restricted = Repertoire::packs(packs);
    assert_eq!(restricted.pack_set(), Some(&packs));

    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(unrestricted)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(policy.repertoire().pack_set(), None);
    assert_eq!(accepted(&policy, "こんにちは"), "こんにちは");
    let bidi = refused(&policy, "a\u{202E}b");
    assert_eq!(bidi.at(), CheckPoint::Candidate);
    let witnesses: Vec<(&Reason, Location<'_>)> = bidi
        .violations()
        .iter()
        .map(|violation| (violation.reason(), violation.location()))
        .collect();
    let bidi_kind = MatchKind::Scalar {
        scalar: '\u{202E}',
        classes: Edition::U18_0_2026.classes('\u{202E}'),
    };
    assert_eq!(
        witnesses,
        [(
            &Reason::Rule {
                id: RuleId::BIDI_CONTROLS_V1,
                kind: bidi_kind,
            },
            exact(1, 4)
        )]
    );

    let latin_policy = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(restricted.clone())
        .build()
        .unwrap();
    assert_eq!(latin_policy.repertoire(), &restricted);
    assert_eq!(latin_policy.repertoire().pack_set().unwrap(), &packs);
    assert_eq!(latin_policy.rules().count(), 0);
    assert_eq!(accepted(&latin_policy, "hello"), "hello");
    // The Cyrillic U+0430 is outside latin-text@1.
    let outside = refused(&latin_policy, "p\u{0430}ypal");
    assert_eq!(outside.at(), CheckPoint::Candidate);
    let witnesses: Vec<(&Reason, Location<'_>)> = outside
        .violations()
        .iter()
        .map(|violation| (violation.reason(), violation.location()))
        .collect();
    assert_eq!(
        witnesses,
        [(
            &Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar: '\u{0430}' }
            },
            exact(1, 3)
        )]
    );

    let mut all_rules = PolicyBuilder::new(Edition::U18_0_2026).repertoire(restricted);
    for &rule in RuleId::ALL {
        all_rules = all_rules.action(rule, Action::Reject);
    }
    let all_rules = all_rules.build().unwrap();
    assert_eq!(all_rules.rules().count(), 33);
    assert!(
        all_rules
            .rules()
            .all(|(_, action)| action == Action::Reject)
    );
}
