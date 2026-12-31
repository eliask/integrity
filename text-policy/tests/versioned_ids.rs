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
    assert_eq!(RuleId::ALL.len(), 37);
    assert_eq!(RuleId::from_id("repertoire"), None);
    assert_eq!(RuleId::from_id("unknown"), None);
    assert_eq!(RuleId::from_id("emoji"), None);
    assert_eq!(RuleId::from_id("emoji@2"), None);
    assert_eq!(RuleId::from_id(""), None);
    assert_eq!(RuleId::from_id("emoji@1"), Some(RuleId::EMOJI));
    assert_eq!(RuleId::resolve("emoji"), Some(RuleId::EMOJI));
    assert_eq!(RuleId::resolve("emoji@1"), Some(RuleId::EMOJI));
    assert_eq!(RuleId::resolve("emoji@2"), None);
    assert_eq!("repertoire".parse::<RuleId>(), Err(UnknownId));
    assert_eq!("emoji".parse::<RuleId>(), Err(UnknownId));
    assert_eq!("emoji@1".parse::<RuleId>(), Ok(RuleId::EMOJI));

    // Reserved names must never be registered as rules, packs or presets.
    for reserved in [
        "any",
        "bytes",
        "scalars",
        "utf16",
        "graphemes",
        "bom",
        "tp1",
        "tp2",
        "u2212",
        "u0a",
    ] {
        assert_eq!(RuleId::from_id(reserved), None, "rule {reserved}");
        assert_eq!(PackId::from_id(reserved), None, "pack {reserved}");
        assert_eq!(PresetId::from_id(reserved), None, "preset {reserved}");
    }
    // Presets and packs never share a name.
    for &preset in PresetId::ALL {
        assert_eq!(
            PackId::from_id(preset.as_str()),
            None,
            "preset/pack collision on {}",
            preset.as_str()
        );
    }
    // `blank-substitutes@1` sorts before `blank@1` in ASCII ('-' < '@').
    assert!(RuleId::BLANK_SUBSTITUTES < RuleId::BLANK);

    let mut seen = HashSet::new();
    for &id in RuleId::ALL {
        assert!(seen.insert(id), "duplicate RuleId in ALL: {id}");
        assert_eq!(RuleId::from_id(id.as_str()), Some(id));
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().parse::<RuleId>(), Ok(id));
    }

    assert!(RuleId::DIRECTION_OVERRIDES < RuleId::TAG_PAYLOADS);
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
            PackId::ARABIC_SCRIPT,
            PackId::CYRILLIC_TEXT,
            PackId::EAST_ASIAN_TEXT,
            PackId::GREEK_TEXT,
            PackId::LATIN_TEXT,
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
        &[PresetId::LABEL, PresetId::PROSE, PresetId::SOURCE]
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
        (RuleId::CR, RepairImpact::Spelling),
        (RuleId::CONTROLS_EXCEPT_LF, RepairImpact::Layout),
        (RuleId::SOFT_HYPHENS, RepairImpact::Layout),
        (RuleId::DIRECTION_MARKS, RepairImpact::Layout),
        (RuleId::PASTE_DEBRIS, RepairImpact::Layout),
        (RuleId::WORD_JOINERS, RepairImpact::Layout),
        (RuleId::SPACE_VARIANTS, RepairImpact::Layout),
        (RuleId::IDEOGRAPHIC_SPACE, RepairImpact::Layout),
        (RuleId::HYPHEN_VARIANTS, RepairImpact::Layout),
        (
            RuleId::LINE_END_WHITESPACE,
            RepairImpact::DiscardedWhitespace,
        ),
        (RuleId::OUTER_WHITESPACE, RepairImpact::DiscardedWhitespace),
        (RuleId::REPEATED_SPACES, RepairImpact::DiscardedWhitespace),
        (RuleId::LATIN_LIGATURES, RepairImpact::Spelling),
        (RuleId::APOSTROPHE_VARIANTS, RepairImpact::Spelling),
        (RuleId::NON_NFC, RepairImpact::Spelling),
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
    assert_eq!(RuleId::EMOJI.repair_impact(), None);
}

#[test]
fn pack_set_rejects_empty_deduplicates_and_merges() {
    assert_eq!(
        PackSet::new(std::iter::empty()),
        Err(BuildError::EmptyPacks)
    );
    assert_eq!(PackSet::new([]), Err(BuildError::EmptyPacks));

    let repeated_input = std::iter::repeat_n(PackId::LATIN_TEXT, 40)
        .chain(std::iter::repeat_n(PackId::EAST_ASIAN_TEXT, 40));
    let mut set = PackSet::new(repeated_input).unwrap();
    assert_eq!(set.len(), 2);
    assert!(!set.is_empty());
    assert!(set.contains(PackId::EAST_ASIAN_TEXT));
    assert!(set.contains(PackId::LATIN_TEXT));
    assert!(!set.contains(PackId::GREEK_TEXT));
    assert_eq!(
        set.iter().collect::<Vec<_>>(),
        [PackId::EAST_ASIAN_TEXT, PackId::LATIN_TEXT]
    );

    set.insert(PackId::GREEK_TEXT);
    set.insert(PackId::LATIN_TEXT);
    assert_eq!(set.len(), 3);
    assert_eq!(
        set.iter().collect::<Vec<_>>(),
        [
            PackId::EAST_ASIAN_TEXT,
            PackId::GREEK_TEXT,
            PackId::LATIN_TEXT
        ]
    );

    let single = PackSet::single(PackId::CYRILLIC_TEXT);
    assert_eq!(single.len(), 1);
    let mut union = set;
    for pack in single.iter() {
        union.insert(pack);
    }
    assert_eq!(
        union,
        PackSet::new([
            PackId::LATIN_TEXT,
            PackId::GREEK_TEXT,
            PackId::CYRILLIC_TEXT,
            PackId::EAST_ASIAN_TEXT,
        ])
        .unwrap()
    );
    assert_eq!(union.len(), 4);
}

#[test]
fn repertoire_modes_evaluate_and_a_policy_can_reject_every_rule() {
    let unrestricted = Repertoire::unrestricted();
    assert_eq!(unrestricted.pack_set(), None);

    let packs = PackSet::single(PackId::LATIN_TEXT);
    let restricted = Repertoire::packs(packs);
    assert_eq!(restricted.pack_set(), Some(&packs));

    let policy = PolicyBuilder::new(Edition::U18)
        .repertoire(unrestricted)
        .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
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
        classes: Edition::U18.classes('\u{202E}'),
    };
    assert_eq!(
        witnesses,
        [(
            &Reason::Rule {
                id: RuleId::DIRECTION_OVERRIDES,
                kind: bidi_kind,
            },
            exact(1, 4)
        )]
    );

    let latin_policy = PolicyBuilder::new(Edition::U18)
        .repertoire(restricted.clone())
        .build()
        .unwrap();
    assert_eq!(latin_policy.repertoire(), &restricted);
    assert_eq!(latin_policy.repertoire().pack_set().unwrap(), &packs);
    assert_eq!(latin_policy.rules().count(), 0);
    assert_eq!(accepted(&latin_policy, "hello"), "hello");
    // The Cyrillic U+0430 is outside latin-text.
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

    let mut all_rules = PolicyBuilder::new(Edition::U18).repertoire(restricted);
    for &rule in RuleId::ALL {
        all_rules = all_rules.action(rule, Action::Reject);
    }
    let all_rules = all_rules.build().unwrap();
    assert_eq!(all_rules.rules().count(), 37);
    assert!(
        all_rules
            .rules()
            .all(|(_, action)| action == Action::Reject)
    );
}
