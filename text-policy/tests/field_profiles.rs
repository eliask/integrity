#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod coordinates;
}

use std::borrow::Cow;
use std::ops::Range;

use support::coordinates::Place;
use text_policy::Edition;
use text_policy::{
    Accepted, Action, Admission, BuildError, CheckPoint, DecompositionTag, Direction, Input,
    LimitBounds, Location, MatchKind, OperationError, Options, PackId, PackSet, Policy,
    PolicyBuilder, PresetId, Reason, Refused, Repertoire, RuleId, Subject, Unit, Violation,
};
use unicode_normalization::UnicodeNormalization;

const OPTIONS: Options = Options::for_max_input(4096);

fn exact(start: usize, end: usize) -> Place {
    Place::Exact(start..end)
}

/// Latin, Greek and Cyrillic.
fn european() -> PackSet {
    PackSet::new([
        PackId::LATIN_TEXT_V1,
        PackId::GREEK_TEXT_V1,
        PackId::CYRILLIC_TEXT_V1,
    ])
    .unwrap()
}

/// Latin, Greek, Cyrillic and CJK.
fn multilingual() -> PackSet {
    let mut packs = european();
    packs.insert(PackId::EAST_ASIAN_TEXT_V1);
    packs
}

fn admit<'a>(policy: &Policy, input: &'a str) -> Admission<'a> {
    policy.admit(input, &OPTIONS).unwrap()
}

fn accepted<'a>(policy: &Policy, input: &'a str) -> Accepted<'a> {
    match admit(policy, input) {
        Admission::Pass(accepted) => accepted,
        Admission::Refuse(refused) => {
            panic!("{policy} refused {input:?}: {}", describe(&refused))
        }
    }
}

fn refuse(policy: &Policy, input: &str) -> Refused {
    match admit(policy, input) {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => {
            panic!("{policy} passed {input:?} as {:?}", accepted.as_str())
        }
    }
}

/// A refusal as `CHECKPOINT: SUBJECT LOCATION, ...` with its violations in order, such as
/// `candidate: repertoire@1 [3,5)`.
fn describe(refused: &Refused) -> String {
    let at = match refused.at() {
        CheckPoint::Repair(rule) => format!("repair:{rule}"),
        other => other.id().to_owned(),
    };
    let violations: Vec<String> = refused
        .violations()
        .iter()
        .map(|violation| {
            let subject = match violation.reason().subject() {
                Subject::Rule(rule) => rule.as_str().to_owned(),
                Subject::Repertoire => "repertoire@1".to_owned(),
                Subject::Limit { unit, direction } => format!("{}:{}", unit.id(), direction.id()),
                other => format!("{other:?}"),
            };
            let range = |span: Range<usize>| format!("[{},{})", span.start, span.end);
            let location = match violation.location() {
                Location::Exact(exact) => range(exact),
                Location::Disjoint(spans) => spans.iter().map(range).collect(),
                Location::Covering(covering) => format!("~{}", range(covering)),
                Location::WholeField => "field".to_owned(),
            };
            format!("{subject} {location}")
        })
        .collect();
    format!("{at}: {}", violations.join(", "))
}

/// The violation of `refused` against `subject` at `location`, which it must have.
fn violation<'r>(refused: &'r Refused, subject: Subject, location: &Place) -> &'r Violation {
    refused
        .violations()
        .iter()
        .find(|violation| {
            violation.reason().subject() == subject
                && Place::location(violation.location()) == *location
        })
        .unwrap_or_else(|| panic!("no {subject:?} at {location:?} in {}", describe(refused)))
}

/// Whether `refused` has a violation against `subject`.
fn has(refused: &Refused, subject: Subject) -> bool {
    refused.count(subject) > 0
}

fn field(field_id: PresetId) -> Policy {
    PolicyBuilder::new(Edition::U18_0_2026)
        .preset(field_id)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap()
}

/// The pack IDs of `policy`'s repertoire, empty when it is unrestricted.
fn pack_ids(policy: &Policy) -> Vec<&'static str> {
    policy
        .repertoire()
        .pack_set()
        .into_iter()
        .flat_map(|packs| packs.iter().map(|pack| pack.as_str()))
        .collect()
}

#[test]
fn library_refusal_display_uses_inspection_names_or_code_points() {
    let scalar = '\u{202E}';
    let profile_bidi = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let refused_bidi = refuse(&profile_bidi, "\u{202E}");
    let bidi_msg = refused_bidi.violations()[0]
        .reason()
        .describe(Edition::U18_0_2026)
        .to_string();
    if cfg!(feature = "scalar-names") {
        assert_eq!(bidi_msg, "bidi-controls@1 matched RIGHT-TO-LEFT OVERRIDE");
    } else {
        assert_eq!(
            bidi_msg,
            format!("bidi-controls@1 matched U+{:04X}", u32::from(scalar))
        );
    }

    let profile_rep = field(PresetId::PROSE_V1);
    let refused_rep = refuse(&profile_rep, "\u{0430}");
    // A character outside the repertoire is named by its code point, and its name where the build
    // has names.
    let expected = if cfg!(feature = "scalar-names") {
        "repertoire@1 matched U+0430 CYRILLIC SMALL LETTER A outside the selected repertoire"
    } else {
        "repertoire@1 matched U+0430 outside the selected repertoire"
    };
    assert_eq!(
        refused_rep.violations()[0]
            .reason()
            .describe(Edition::U18_0_2026)
            .to_string(),
        expected
    );
}

#[test]
fn pack_configuration_and_frozen_identity() {
    let latin = PackSet::from(PackId::LATIN_TEXT_V1);
    let mut doubled = latin;
    doubled.insert(PackId::LATIN_TEXT_V1);
    let resolved = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(doubled))
        .build()
        .unwrap();
    assert_eq!(pack_ids(&resolved), ["latin-text@1"]);
    assert!(resolved.rules().next().is_none());

    for (packs, ids) in [
        (
            european(),
            &["cyrillic-text@1", "greek-text@1", "latin-text@1"][..],
        ),
        (
            multilingual(),
            &[
                "cyrillic-text@1",
                "east-asian-text@1",
                "greek-text@1",
                "latin-text@1",
            ][..],
        ),
    ] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        assert_eq!(pack_ids(&profile), ids);
        let ids = PackSet::new(ids.iter().map(|id| id.parse::<PackId>().unwrap())).unwrap();
        assert_eq!(packs, ids);
    }

    assert_eq!(
        PackSet::new(std::iter::empty()),
        Err(BuildError::EmptyPacks)
    );
    assert_eq!(PackId::from_id("unknown@1"), None);

    let latin = || Repertoire::packs(PackId::LATIN_TEXT_V1.into());
    for (builder, last) in [
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(latin())
                .repertoire(Repertoire::unrestricted()),
            Repertoire::unrestricted(),
        ),
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .repertoire(latin()),
            latin(),
        ),
    ] {
        assert_eq!(builder.build().unwrap().repertoire(), &last);
    }
    assert!(matches!(
        PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Repair)
            .build(),
        Err(BuildError::NoRepair(_))
    ));

    let at_most_3 = LimitBounds {
        min: None,
        max: Some(3),
    };
    for (field_id, id_str) in [
        (PresetId::PROSE_V1, "prose@1"),
        (PresetId::LABEL_V1, "label@1"),
    ] {
        assert_eq!(PresetId::from_id(id_str), Some(field_id));
        let policy = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(field_id)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
            .limit(Unit::Scalars, at_most_3)
            .limit(Unit::Bytes, at_most_3)
            .build()
            .unwrap();
        let profile = policy.clone();
        assert_eq!(profile.preset().map(|f| f.as_str()), Some(id_str));
        assert_eq!(pack_ids(&profile), ["latin-text@1"], "{id_str}");
        assert_eq!(accepted(&profile, "abc").as_str(), "abc");
        assert_eq!(describe(&refuse(&profile, "éé")), "output: bytes:max field");
        assert_eq!(
            describe(&refuse(&profile, "abcd")),
            "output: bytes:max field, scalars:max field"
        );

        let inherited = policy.clone().into_builder().build().unwrap();
        assert_eq!(inherited, policy);
        assert_eq!(admit(&inherited, "abcd"), admit(&profile, "abcd"));

        let greek = policy
            .clone()
            .into_builder()
            .repertoire(Repertoire::packs(PackId::GREEK_TEXT_V1.into()))
            .build()
            .unwrap();
        assert_eq!(greek.preset(), policy.preset());
        assert_eq!(pack_ids(&greek), ["greek-text@1"]);

        let unrestricted = policy
            .clone()
            .into_builder()
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        assert_eq!(unrestricted.preset(), Some(field_id));
        assert_eq!(unrestricted.repertoire().pack_set(), None);

        let custom_rules = policy
            .into_builder()
            .action(RuleId::CR_V1, Action::Permit)
            .build()
            .unwrap();
        assert_eq!(custom_rules.preset(), None);
    }
}

#[test]
fn repairs_run_before_the_repertoire_guard_and_nfc_runs_after_it() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .action(RuleId::SOFT_HYPHENS_V1, Action::Repair)
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::SPACE_VARIANTS_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(
        accepted(&profile, "hy\u{00AD}phen\u{00A0}e\u{0301}").as_str(),
        "hyphen é"
    );

    for (pack, scalar, nfc) in [
        (PackId::LATIN_TEXT_V1, '\u{1FEF}', '`'),
        (PackId::LATIN_TEXT_V1, '\u{037E}', ';'),
        (PackId::GREEK_TEXT_V1, '\u{037E}', ';'),
        (PackId::CYRILLIC_TEXT_V1, '\u{037E}', ';'),
        (PackId::EAST_ASIAN_TEXT_V1, '\u{037E}', ';'),
    ] {
        let input = format!("\u{FEFF}{scalar}");
        let normalized = nfc.to_string();
        assert_eq!(scalar.to_string().nfc().collect::<String>(), normalized);
        for field_id in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
            let profile = PolicyBuilder::new(Edition::U18_0_2026)
                .preset(field_id)
                .repertoire(Repertoire::packs(pack.into()))
                .build()
                .unwrap();
            // The deleted U+FEFF leaves the scalar, which the candidate's repertoire check
            // refuses before NFC would replace it.
            let refused = refuse(&profile, &input);
            let end = input.len() as u64;
            assert_eq!(
                describe(&refused),
                format!("candidate: repertoire@1 [3,{end})"),
                "{field_id} {pack}"
            );
            assert_eq!(
                refused.violations()[0].reason(),
                &Reason::OutsideRepertoire {
                    kind: MatchKind::OutsideRepertoire { scalar },
                }
            );

            assert_eq!(
                accepted(&profile, &normalized).as_str(),
                normalized.as_str(),
                "{field_id} {pack}"
            );
        }
    }
}

#[test]
fn packs_accept_real_orthographies_in_nfc_and_nfd() {
    for (packs, sample) in [
        (
            PackSet::from(PackId::GREEK_TEXT_V1),
            "Καλημέρα σας, πώς είστε;",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT_V1),
            "Всё хорошо, ещё увидимся.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT_V1),
            "Українська мова єднає, ґанок біля хати.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT_V1),
            "Добро јутро, људи! Ђорђе чита књигу.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT_V1),
            "Казах ѝ новината. КАЗАХ Ѝ НОВИНАТА.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT_V1),
            "Сѐ е добро. СЀ Е ДОБРО.",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "　「おはよう」、みんなで学校へ行こう。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "二〇二六年に会いましょう。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "今天我们一起学习中文。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "我们二〇二六年见。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "今天我們一起學習中文。",
        ),
        (PackSet::from(PackId::EAST_ASIAN_TEXT_V1), "𠮟る"),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "鿏和鿔都是化学元素。",
        ),
        (PackSet::from(PackId::EAST_ASIAN_TEXT_V1), "㶲分析"),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "𨧀和䥑都是化學元素。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT_V1),
            "안녕하세요! 같이 한글을 읽어요.",
        ),
        (PackSet::from(PackId::EAST_ASIAN_TEXT_V1), "ㄱ자 모양"),
        (PackSet::from(PackId::EAST_ASIAN_TEXT_V1), "ㄷ 불규칙 활용"),
        (PackSet::from(PackId::EAST_ASIAN_TEXT_V1), "ㅋㅋㅋ"),
        (PackSet::from(PackId::EAST_ASIAN_TEXT_V1), "　「」"),
        (multilingual(), "が　text"),
        (multilingual(), "Tシャツ iPhone用 K팝"),
    ] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        let nfc: String = sample.nfc().collect();
        let nfd: String = sample.nfd().collect();
        for input in [&nfc, &nfd] {
            let acc = accepted(&profile, input);
            assert_eq!(acc.as_str(), nfc.as_str());
            let again_acc = accepted(&profile, acc.as_str());
            assert_eq!(again_acc.as_str(), nfc.as_str());
            assert!(again_acc.repairs().is_empty());
        }
    }
}

#[test]
fn cjk_labels_accept_japanese_marks_and_name_spellings() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT_V1.into()))
        .build()
        .unwrap();
    for input in [
        "時々",
        "人々",
        "佐々木",
        "〆切",
        "山﨑",
        "々\u{3000}!",
        "!\u{3000}々",
        "\u{FF23}\u{3000}\u{FF12}",
        "\u{FF01}\u{3000}\u{FF5E}",
        "\u{FF01}\u{3000}!",
        "!\u{3000}\u{FF5E}",
    ] {
        assert_eq!(accepted(&profile, input).as_str(), input, "{input:?}");
    }
}

#[test]
fn packs_refuse_characters_outside_their_spelling_and_space_rules() {
    let cjk = PackSet::from(PackId::EAST_ASIAN_TEXT_V1);
    let greek = PackSet::from(PackId::GREEK_TEXT_V1);
    let multi = multilingual();
    for (packs, input, range, kind) in [
        (
            greek,
            "ϝ",
            0..2,
            MatchKind::OutsideRepertoire { scalar: 'ϝ' },
        ),
        (
            greek,
            "ά",
            0..3,
            MatchKind::OutsideRepertoire { scalar: 'ά' },
        ),
        (
            greek,
            "ϐ",
            0..2,
            MatchKind::OutsideRepertoire { scalar: 'ϐ' },
        ),
        (greek, "α\u{0341}", 0..4, MatchKind::UnsupportedSpelling),
        (cjk, "ﾡ", 0..3, MatchKind::OutsideRepertoire { scalar: 'ﾡ' }),
        (
            cjk,
            "ゟ",
            0..3,
            MatchKind::OutsideRepertoire { scalar: 'ゟ' },
        ),
        (
            cjk,
            "ㅥ",
            0..3,
            MatchKind::OutsideRepertoire { scalar: 'ㅥ' },
        ),
        (
            cjk,
            "〡",
            0..3,
            MatchKind::OutsideRepertoire { scalar: '〡' },
        ),
        (
            cjk,
            "〸",
            0..3,
            MatchKind::OutsideRepertoire { scalar: '〸' },
        ),
        (
            multi,
            "ﾡ",
            0..3,
            MatchKind::OutsideRepertoire { scalar: 'ﾡ' },
        ),
        (
            cjk,
            "𠀀",
            0..4,
            MatchKind::OutsideRepertoire { scalar: '𠀀' },
        ),
        (
            cjk,
            "𠮷",
            0..4,
            MatchKind::OutsideRepertoire { scalar: '𠮷' },
        ),
        (
            cjk,
            "ㄅ",
            0..3,
            MatchKind::OutsideRepertoire { scalar: 'ㄅ' },
        ),
        (
            cjk,
            "ᄀ",
            0..3,
            MatchKind::OutsideRepertoire { scalar: 'ᄀ' },
        ),
        (cjk, "ᅡ", 0..3, MatchKind::OutsideRepertoire { scalar: 'ᅡ' }),
        (cjk, "각ᆨ", 3..6, MatchKind::OutsideRepertoire { scalar: 'ᆨ' }),
    ] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        let repertoire_only = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(packs))
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .build()
            .unwrap();
        let location = exact(range.start, range.end);
        let refused_rep = refuse(&repertoire_only, input);
        assert_eq!(refused_rep.at(), CheckPoint::Candidate, "{input:?}");
        assert_eq!(
            violation(&refused_rep, Subject::Repertoire, &location).reason(),
            &Reason::OutsideRepertoire { kind },
            "{input:?}"
        );

        let refused = refuse(&profile, input);
        assert_eq!(refused.at(), CheckPoint::Candidate, "{input:?}");
        violation(&refused, Subject::Repertoire, &location);
    }

    // U+3000 is delegated from repertoire@1 to nonstandard-separators@1 only when a rule governs
    // White_Space / space variants.
    for (packs, input, range) in [
        (multi, "Latin\u{3000}text", 5..8),
        (multi, "á\u{3000}text", 2..5),
        (cjk, "\u{3000}!", 0..3),
    ] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        let repertoire_only = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(packs))
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .build()
            .unwrap();
        let refused_rep = refuse(&repertoire_only, input);
        assert_eq!(refused_rep.at(), CheckPoint::Candidate, "{input:?}");
        assert_eq!(
            violation(
                &refused_rep,
                Subject::Repertoire,
                &exact(range.start, range.end)
            )
            .reason(),
            &Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar: '\u{3000}' }
            },
            "{input:?}"
        );
        let refused = refuse(&profile, input);
        assert_eq!(refused.at(), CheckPoint::Candidate, "{input:?}");
        assert_eq!(
            refused.violations().len(),
            1,
            "{input:?}: {:?}",
            refused.violations()
        );
        violation(
            &refused,
            Subject::Rule(RuleId::NONSTANDARD_SEPARATORS_V1),
            &exact(range.start, range.end),
        );
    }
    // Outside-repertoire scalars beside U+3000 are still refused by repertoire@1.
    for (input, range, scalar) in [
        ("\u{3000}\u{1100}!", 3..6, '\u{1100}'),
        ("\u{FF00}\u{3000}\u{FF00}", 0..3, '\u{FF00}'),
        ("\u{FF5F}\u{3000}\u{FF5F}", 0..3, '\u{FF5F}'),
    ] {
        let repertoire_only = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(cjk))
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .build()
            .unwrap();
        let refused = refuse(&repertoire_only, input);
        assert_eq!(
            violation(
                &refused,
                Subject::Repertoire,
                &exact(range.start, range.end)
            )
            .reason(),
            &Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar }
            },
            "{input:?}"
        );
    }
}

#[test]
fn cjk_fields_refuse_circled_kana() {
    // label@1 refuses the styled letter; prose@1 permits styled letters, and the pack leaves out
    // circled forms.
    let input = "㋐";
    for (field_id, expected, subject, reason) in [
        (
            PresetId::PROSE_V1,
            "candidate: repertoire@1 [0,3)",
            Subject::Repertoire,
            Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar: '㋐' },
            },
        ),
        (
            PresetId::LABEL_V1,
            "candidate: styled-alphanumerics@1 [0,3), repertoire@1 [0,3)",
            Subject::Rule(RuleId::STYLED_ALPHANUMERICS_V1),
            Reason::Rule {
                id: RuleId::STYLED_ALPHANUMERICS_V1,
                kind: MatchKind::StyledCompatibility {
                    scalar: '㋐',
                    tag: DecompositionTag::Circle,
                },
            },
        ),
    ] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(field_id)
            .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT_V1.into()))
            .build()
            .unwrap();
        let refused = refuse(&profile, input);
        assert_eq!(describe(&refused), expected, "{field_id}");
        assert_eq!(
            violation(&refused, subject, &exact(0, input.len())).reason(),
            &reason
        );
    }
}

#[test]
fn mixed_script_checks_letter_and_mark_words() {
    let prose = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(european()))
        .build()
        .unwrap();
    assert_eq!(
        accepted(&prose, "A pаypal").as_str(),
        "A pаypal",
        "prose@1 permits mixed-script words"
    );
    let label = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(european()))
        .build()
        .unwrap();
    let refused = refuse(&label, "A pаypal");
    assert_eq!(describe(&refused), "candidate: mixed-script-words@1 [2,9)");
    assert_eq!(
        refused.violations()[0].reason(),
        &Reason::Rule {
            id: RuleId::MIXED_SCRIPT_WORDS_V1,
            kind: MatchKind::MixedScriptWord,
        }
    );

    // The deleted U+200B splits the word's original location in two.
    let refused2 = refuse(&label, "x\u{200B}éа");
    assert_eq!(
        describe(&refused2),
        "candidate: mixed-script-words@1 [0,1)[4,8)"
    );
    violation(
        &refused2,
        Subject::Rule(RuleId::MIXED_SCRIPT_WORDS_V1),
        &Place::Disjoint(vec![0..1, 4..8]),
    );

    let standalone = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
        .build()
        .unwrap();
    for input in [
        "Tシャツ",
        "iPhone用",
        "K팝",
        "A漢ㄅ",
        "A漢한",
        "aʼ",
        "ʼа",
        "a-α",
        // A Greek letter that looks like no Latin letter counts as Latin too.
        "aλ",
        "5μs",
        "aʻ",
        // A script written without spaces between words changes words where it meets another.
        "ต้องwfhรับ",
        "α粒子",
        "ພາສາlao",
        "ဗမာnameမြန်မာ",
        // Tatweel joins a prefix to any word.
        "ل\u{0640}ABC",
    ] {
        assert_eq!(accepted(&standalone, input).as_str(), input);
    }
    for (input, range) in [
        ("!\u{0301}a\u{0301}а\u{0301}1", 1..10),
        ("aʼа", 0..5),
        // The Highly Restrictive combinations still judge mixes among their own scripts.
        ("한カ", 0..6),
        ("aα", 0..3),
        // Numbers and underscores stay inside a word.
        ("a1а", 0..4),
        ("v_а", 0..4),
        // A Latin i for the final YEH of a Persian word.
        ("اضافi", 0..9),
        // A lookalike word inside unspaced text or after tatweel is still one word.
        ("ภาษาp\u{0430}ypalไทย", 12..19),
        ("ل\u{0640}p\u{0430}ypal", 4..11),
        // Tatweel after a Latin letter stays inside the word.
        ("p\u{0640}\u{0430}\u{0640}ypal", 0..11),
        // Letters from scripts written without spaces between letters of one other script
        // are inserted into its word: Thai, Lao, Khmer and Myanmar lookalikes in Latin words.
        ("ba\u{0E17}k", 0..6),
        ("yo\u{0E9A}tube", 0..9),
        ("face\u{1794}ook", 0..10),
        ("g\u{101D}ogle", 0..8),
        ("ใช้g\u{101D}ogle", 9..17),
        // So is an ordinary Thai word between Latin words written without spaces.
        ("ใช้Facebookและline", 9..30),
        // Latin and Han are both Highly Restrictive scripts, so 用 stays in the word.
        ("p\u{0430}ypal用", 0..10),
    ] {
        assert_eq!(
            describe(&refuse(&standalone, input)),
            format!(
                "candidate: mixed-script-words@1 [{},{})",
                range.start, range.end
            ),
            "{input:?}"
        );
    }
}

#[test]
fn latin_mark_runs_use_admitted_spellings_and_report_original_byte_ranges() {
    let profile = field(PresetId::PROSE_V1);
    let repertoire_only = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    for text in ["é", "e\u{0301}", "ế", "ê\u{0301}", "e\u{0302}\u{0301}"] {
        assert!(
            matches!(admit(&profile, text), Admission::Pass(_)),
            "{text:?}"
        );
    }
    // A mark run with an admitted base is a spelling the pack does not support; one with no
    // base is an invalid sequence.
    let unsupported = MatchKind::UnsupportedSpelling;
    let invalid = MatchKind::InvalidMarkSequence;
    for (text, range, kind) in [
        ("é\u{0301}", 0..4, unsupported),
        ("x\u{0301}\u{0300}", 0..5, unsupported),
        ("\u{0301}\u{0300}x", 0..4, invalid),
        ("a\u{102B}\u{0301}", 1..6, invalid),
        ("\u{FEFF}x\u{0301}", 3..6, unsupported),
        ("!\u{0301}", 0..3, unsupported),
    ] {
        let refused_rep = refuse(&repertoire_only, text);
        assert_eq!(refused_rep.at(), CheckPoint::Candidate, "{text:?}");
        assert_eq!(
            violation(
                &refused_rep,
                Subject::Repertoire,
                &exact(range.start, range.end)
            )
            .reason(),
            &Reason::OutsideRepertoire { kind },
            "{text:?}"
        );

        refuse(&profile, text);
    }
}

#[test]
fn hard_breaks_detach_mark_runs_and_the_first_mark_proves_refusal() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap();
    let invalid = Reason::OutsideRepertoire {
        kind: MatchKind::InvalidMarkSequence,
    };
    let refused_one = refuse(&profile, "a\n\u{0301}x");
    assert_eq!(describe(&refused_one), "candidate: repertoire@1 [2,4)");
    assert_eq!(refused_one.violations()[0].reason(), &invalid);
    let two_marks = refuse(&profile, "a\n\u{0301}\u{0300}x");
    assert_eq!(describe(&two_marks), "candidate: repertoire@1 [2,6)");
    assert_eq!(two_marks.violations()[0].reason(), &invalid);

    // After any hard break, the run of two marks is one invalid sequence.
    for separator in [
        "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}", "\x0B", "\x0C",
    ] {
        let input = format!("a{separator}\u{0301}\u{0300}x");
        let refused = refuse(&profile, &input);
        let start = 1 + separator.len();
        let runs: Vec<Place> = refused
            .violations()
            .iter()
            .filter(|violation| violation.reason() == &invalid)
            .map(|violation| Place::location(violation.location()))
            .collect();
        assert_eq!(runs, [exact(start, start + 4)], "{separator:?}");
    }
}

#[test]
fn impossible_mark_spellings_refuse_before_looking_ahead_for_the_range() {
    for (packs, input, range) in [
        (PackSet::from(PackId::GREEK_TEXT_V1), "α\u{0341}β", 0..4),
        (european(), "α\u{0341}β", 0..4),
        (PackSet::from(PackId::LATIN_TEXT_V1), "x\u{0301}y", 0..3),
        (
            PackSet::from(PackId::GREEK_TEXT_V1),
            "ι\u{0301}\u{0308}β",
            0..6,
        ),
    ] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        let refused = refuse(&profile, input);
        assert_eq!(refused.at(), CheckPoint::Candidate, "{input:?}");
        assert_eq!(
            violation(
                &refused,
                Subject::Repertoire,
                &exact(range.start, range.end)
            )
            .reason(),
            &Reason::OutsideRepertoire {
                kind: MatchKind::UnsupportedSpelling,
            },
            "{input:?}"
        );
    }
}

#[test]
fn frozen_profiles_accept_real_latin_orthographies_in_nfc_and_nfd() {
    let samples = [
        "Hyvää päivää, ystävä!",
        "På lördag äter vi blåbär.",
        "Sie sagte: „Schöne Grüße!“",
        "Elle a dit « À bientôt ! »",
        "¿Dónde está el café? ¡Aquí!",
        "Zażółć gęślą jaźń.",
        "Příliš žluťoučký kůň úpěl ďábelské ódy.",
        "București, țara și tradițiile.",
        "Işık, ılık bir gün.",
        "Góðan dag, hvernig hefurðu það?",
        "Tiếng Việt thật đẹp.",
        "Ĳmuiden ligt aan zee.",
        "Mae'r dŵr yn oer.",
    ];
    for profile in [field(PresetId::PROSE_V1), field(PresetId::LABEL_V1)] {
        for text in samples {
            let nfc: String = text.nfc().collect();
            let nfd: String = text.nfd().collect();
            for input in [&nfc, &nfd] {
                let acc = accepted(&profile, input);
                assert_eq!(acc.as_str(), nfc.as_str());
                let again_acc = accepted(&profile, acc.as_str());
                assert!(matches!(again_acc.into_cow(), Cow::Borrowed(s) if s == nfc.as_str()));
            }
        }
    }
}

/// `prose@1` keeps the author's line-breaking choices, `label@1` folds them, and each
/// typographic rule still applies when a field selects it.
#[test]
fn line_breaking_characters_follow_the_field_and_their_own_rules() {
    let unrestricted = |preset: PresetId| {
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
    };
    let prose = unrestricted(PresetId::PROSE_V1).build().unwrap();
    let label = unrestricted(PresetId::LABEL_V1).build().unwrap();

    // A soft hyphen passes prose unchanged, labels remove it, and soft-hyphens@1 alone can
    // refuse it, at its original range, before the paste repair could touch it.
    assert_eq!(
        accepted(&prose, "hand\u{00AD}book").as_str(),
        "hand\u{00AD}book"
    );
    let removed = accepted(&label, "hand\u{00AD}book");
    assert_eq!(removed.as_str(), "handbook");
    let [record] = removed.repairs().iter().collect::<Vec<_>>()[..] else {
        panic!("one repair");
    };
    assert_eq!(record.rule(), RuleId::SOFT_HYPHENS_V1);
    assert_eq!(record.source(), text_policy::Attribution::Exact(4..6));
    let refusing = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SOFT_HYPHENS_V1, Action::Reject)
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(
        describe(&refuse(&refusing, "hand\u{00AD}book")),
        "candidate: soft-hyphens@1 [4,6)"
    );
    // Removing it is checked like any repair: here it would attach the accent to the e.
    assert_eq!(
        describe(&refuse(&label, "e\u{00AD}\u{0301}")),
        "repair:soft-hyphens@1: soft-hyphens@1 [0,1)[3,5)"
    );

    // Keeping soft hyphens keeps the other invisible-character checks: prose refuses an
    // invisible operator and still deletes a zero-width space inside a Latin word.
    assert_eq!(
        describe(&refuse(&prose, "a\u{2062}b hand\u{00AD}book")),
        "candidate: invisibles@1 [1,4)"
    );
    assert_eq!(
        accepted(&prose, "a\u{200B}b hand\u{00AD}book").as_str(),
        "ab hand\u{00AD}book"
    );

    // No-break and figure spaces and the two hyphens survive prose and fold under the variant
    // repairs when a field selects them.
    let typography = "10\u{00A0}000 10\u{202F}000 10\u{2007}000 Jean\u{2011}Pierre co\u{2010}op";
    assert_eq!(accepted(&prose, typography).as_str(), typography);
    let folding = unrestricted(PresetId::PROSE_V1)
        .action(RuleId::SPACE_VARIANTS_V1, Action::Repair)
        .action(RuleId::HYPHEN_VARIANTS_V1, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(
        accepted(&folding, typography).as_str(),
        "10 000 10 000 10 000 Jean-Pierre co-op"
    );

    // Every pack admits them, so prose keeps them under a pack as well, and labels still fold
    // them before the pack check.
    let latin = "10\u{00A0}000 10\u{202F}000 co\u{2010}op Jean\u{2011}Pierre hand\u{00AD}book";
    assert_eq!(accepted(&field(PresetId::PROSE_V1), latin).as_str(), latin);
    assert_eq!(
        accepted(&field(PresetId::LABEL_V1), latin).as_str(),
        "10 000 10 000 co-op Jean-Pierre handbook"
    );
    let typeset = "10\u{00A0}000 10\u{202F}000 10\u{2007}000 1\u{2009}2 1\u{205F}2 \
                   1\u{2010}2 1\u{2011}2 1\u{00AD}2";
    for &pack in PackId::ALL {
        let with_pack = |preset: PresetId| {
            PolicyBuilder::new(Edition::U18_0_2026)
                .preset(preset)
                .repertoire(Repertoire::packs(pack.into()))
                .build()
                .unwrap()
        };
        assert_eq!(
            accepted(&with_pack(PresetId::PROSE_V1), typeset).as_str(),
            typeset,
            "prose@1 with {pack}"
        );
        assert_eq!(
            accepted(&with_pack(PresetId::LABEL_V1), typeset).as_str(),
            "10 000 10 000 10 000 1 2 1 2 1-2 1-2 12",
            "label@1 with {pack}"
        );
    }
}

/// The required-name minimum and the `maxlength` maximum compose, and the pinned string keeps
/// both. Setting a unit's bounds again replaces both of them.
#[test]
fn a_minimum_and_a_utf16_maximum_compose_and_round_trip() {
    let builder = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .limit(
            Unit::Utf16Units,
            LimitBounds {
                min: None,
                max: Some(5),
            },
        );
    let policy = builder.clone().build().unwrap();
    assert_eq!(policy.preset(), Some(PresetId::LABEL_V1));
    let short = Policy::parse_or_expand("label@1:any:graphemes=1..,utf16=..5", Edition::U18_0_2026)
        .unwrap();
    assert_eq!(short, policy);
    assert_eq!(Policy::parse(policy.as_str()).unwrap(), policy);
    assert!(policy.as_str().contains(",graphemes=1..,"));
    assert!(policy.as_str().contains(",utf16=..5,"));

    assert_eq!(accepted(&policy, "Rene\u{0301}e").as_str(), "Ren\u{00E9}e");
    assert_eq!(
        describe(&refuse(&policy, "   ")),
        "output: graphemes:min field"
    );
    assert_eq!(
        describe(&refuse(&policy, "Li \u{1F469}\u{200D}\u{1F4BB}")),
        "output: utf16:max field"
    );

    // A second call for graphemes replaces the minimum with the new bounds.
    let replaced = builder
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(80),
            },
        )
        .build()
        .unwrap();
    assert_eq!(
        replaced.limit(Unit::Graphemes),
        LimitBounds {
            min: None,
            max: Some(80),
        }
    );
    assert_eq!(accepted(&replaced, "   ").as_str(), "");
}

#[test]
fn frozen_profiles_have_exact_ordered_rules() {
    use Action::{Reject, Repair};

    let prose_rules = PresetId::PROSE_V1.expansion().to_vec();
    let expected_prose = vec![
        (RuleId::BIDI_CONTROLS_V1, Reject),
        (RuleId::CONTROLS_EXCEPT_LF_V1, Reject),
        (RuleId::CR_V1, Repair),
        (RuleId::DETACHED_MARKS_V1, Reject),
        (RuleId::EXCESSIVE_MARKS_V1, Reject),
        (RuleId::INVISIBLES_V1, Reject),
        (RuleId::LINE_END_WHITESPACE_V1, Repair),
        (RuleId::NON_NFC_V1, Repair),
        (RuleId::NONSTANDARD_SEPARATORS_V1, Reject),
        (RuleId::OBJECT_REPLACEMENTS_V1, Reject),
        (RuleId::PASTE_DEBRIS_V1, Repair),
        (RuleId::PRIVATE_USE_V1, Reject),
        (RuleId::REPLACEMENT_CHARACTERS_V1, Reject),
        (RuleId::TAG_PAYLOADS_V1, Reject),
        (RuleId::UNASSIGNED_V1, Reject),
    ];
    assert_eq!(prose_rules, expected_prose, "prose@1");

    let label_rules = PresetId::LABEL_V1.expansion().to_vec();
    let expected_label = vec![
        (RuleId::BIDI_CONTROLS_V1, Reject),
        (RuleId::BLANK_SUBSTITUTES_V1, Reject),
        (RuleId::BLANK_V1, Reject),
        (RuleId::CONTROLS_EXCEPT_LF_V1, Reject),
        (RuleId::CR_V1, Repair),
        (RuleId::DETACHED_MARKS_V1, Reject),
        (RuleId::DIRECTION_MARKS_V1, Reject),
        (RuleId::EXCESSIVE_MARKS_V1, Reject),
        (RuleId::HYPHEN_VARIANTS_V1, Repair),
        (RuleId::INVISIBLES_V1, Reject),
        (RuleId::LATIN_LIGATURES_V1, Repair),
        (RuleId::LINE_BREAKS_V1, Reject),
        (RuleId::MIXED_SCRIPT_WORDS_V1, Reject),
        (RuleId::NON_NFC_V1, Repair),
        (RuleId::NONSTANDARD_SEPARATORS_V1, Reject),
        (RuleId::OBJECT_REPLACEMENTS_V1, Reject),
        (RuleId::OUTER_WHITESPACE_V1, Repair),
        (RuleId::PASTE_DEBRIS_V1, Repair),
        (RuleId::PRIVATE_USE_V1, Reject),
        (RuleId::REPEATED_SPACES_V1, Reject),
        (RuleId::REPLACEMENT_CHARACTERS_V1, Reject),
        (RuleId::SOFT_HYPHENS_V1, Repair),
        (RuleId::SPACE_VARIANTS_V1, Repair),
        (RuleId::STYLED_ALPHANUMERICS_V1, Reject),
        (RuleId::TAG_PAYLOADS_V1, Reject),
        (RuleId::UNASSIGNED_V1, Reject),
        (RuleId::WORD_JOINERS_V1, Repair),
    ];
    assert_eq!(label_rules, expected_label, "label@1");

    let source_rules = PresetId::SOURCE_V1.expansion().to_vec();
    let expected_source = vec![
        (RuleId::BIDI_CONTROLS_V1, Reject),
        (RuleId::BLANK_SUBSTITUTES_V1, Reject),
        (RuleId::DIRECTION_MARKS_V1, Reject),
        (RuleId::INVISIBLES_V1, Reject),
        (RuleId::NONSTANDARD_SEPARATORS_V1, Reject),
        (RuleId::OBJECT_REPLACEMENTS_V1, Reject),
        (RuleId::SOFT_HYPHENS_V1, Reject),
        (RuleId::SOURCE_CONTROLS_V1, Reject),
        (RuleId::TAG_PAYLOADS_V1, Reject),
        (RuleId::UNASSIGNED_V1, Reject),
        (RuleId::WORD_JOINERS_V1, Reject),
    ];
    assert_eq!(source_rules, expected_source, "source@1");
}

#[test]
fn frozen_profile_boundaries_and_refusals() {
    let prose = field(PresetId::from_id("prose@1").unwrap());
    let label = field(PresetId::from_id("label@1").unwrap());
    assert_eq!(prose.preset().unwrap().as_str(), "prose@1");
    assert_eq!(label.preset().unwrap().as_str(), "label@1");

    for (profile, input, output, rule) in [
        (
            &prose,
            "  Å  ä  \r\nÖ  ",
            "  Å  ä\nÖ",
            RuleId::LINE_END_WHITESPACE_V1,
        ),
        (
            &label,
            " \tÅ ä\u{202F}\r\n",
            "Å ä",
            RuleId::OUTER_WHITESPACE_V1,
        ),
        (&label, "   ", "", RuleId::OUTER_WHITESPACE_V1),
    ] {
        let acc = accepted(profile, input);
        assert_eq!(acc.as_str(), output);
        assert!(acc.repairs().iter().any(|r| r.rule() == rule));

        let again_acc = accepted(profile, output);
        assert_eq!(again_acc.as_str(), output);
        assert!(again_acc.repairs().is_empty());

        let limit = (input.len() - 1) as u64;
        let short = profile.admit(
            Input::utf8_bytes(input.as_bytes()),
            &OPTIONS.with_input_bytes(limit),
        );
        assert_eq!(
            short,
            Err(OperationError::InputTooLarge {
                limit,
                size: Some(limit + 1)
            })
        );
    }

    for (text, expected) in [
        ("Å\nö", "candidate: line-breaks@1 [2,3)"),
        (
            "a\u{2028}b",
            "candidate: line-breaks@1 [1,4), nonstandard-separators@1 [1,4)",
        ),
        // The repaired U+202F and the space after it.
        ("Å\u{202F} ö", "candidate: repeated-spaces@1 [2,6)"),
    ] {
        assert_eq!(describe(&refuse(&label, text)), expected, "{text:?}");
    }

    for (scalar, subject) in [
        ('а', Subject::Repertoire),
        ('Ａ', Subject::Repertoire),
        ('𝐀', Subject::Rule(RuleId::STYLED_ALPHANUMERICS_V1)),
        ('\t', Subject::Rule(RuleId::CONTROLS_EXCEPT_LF_V1)),
        ('\r', Subject::Rule(RuleId::LINE_BREAKS_V1)),
    ] {
        let text = format!("a{scalar}b");
        for profile in [&prose, &label] {
            // prose@1 permits styled letters, so only its pack refuses 𝐀.
            let subject = if scalar == '𝐀' && profile.preset() == Some(PresetId::PROSE_V1) {
                Subject::Repertoire
            } else {
                subject
            };
            if scalar == '\r' && profile.preset() == Some(PresetId::PROSE_V1) {
                assert_eq!(accepted(profile, &text).as_str(), "a\nb");
            } else {
                let refused = refuse(profile, &text);
                assert_eq!(refused.at(), CheckPoint::Candidate, "{text:?}");
                violation(&refused, subject, &exact(1, 1 + scalar.len_utf8()));
            }
        }
    }
}

#[test]
fn multilingual_display_name_and_prose_corpus() {
    let label_unrestricted = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let prose_unrestricted = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let prose_latin = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap();

    assert_eq!(
        label_unrestricted.preset(),
        Some(PresetId::from_id("label@1").unwrap())
    );
    assert_eq!(
        prose_unrestricted.preset(),
        Some(PresetId::from_id("prose@1").unwrap())
    );
    assert_eq!(prose_latin.preset(), Some(PresetId::PROSE_V1));

    for (input, expected_out) in [
        ("𠮷田", "𠮷田"),
        ("Kalāʻau", "Kalāʻau"),
        ("ἀρχή", "ἀρχή"),
        ("محمد", "محمد"),
        ("שלום", "שלום"),
        ("สวัสดี\u{200B}ครับ", "สวัสดี\u{200B}ครับ"),
        ("ကာ", "ကာ"),
        ("שָׁלוֹם", "שָׁלוֹם"),
        ("مُحَمَّدٌ", "مُحَمَّدٌ"),
        ("Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t", "Tiếng Việt"),
        ("བོད་སྐད།", "བོད་སྐད།"),
        (
            "ཀ\u{0F71}\u{0F72}\u{0F7A}\u{0F7C}\u{0F80}\u{0F74}",
            "ཀ\u{0F71}\u{0F72}\u{0F7A}\u{0F7C}\u{0F80}\u{0F74}",
        ),
        ("t\u{0361}ʃəˈnɪtɪk n\u{0329}", "t\u{0361}ʃəˈnɪtɪk n\u{0329}"),
        ("#\u{FE0F}\u{20E3}", "#\u{FE0F}\u{20E3}"),
        ("e\u{0301}", "é"),
        ("=\u{0338}", "≠"),
        ("1\u{20DD}", "1\u{20DD}"),
        ("‼️", "‼️"),
        ("𠮷\u{3000}田", "𠮷\u{3000}田"),
        ("\u{3000}\u{3000}日", "日"),
        ("  \u{3000}\u{3000}abc", "abc"),
        ("   ", ""),
        // An ideographic space with no CJK text beside it becomes an ordinary space.
        ("a\u{3000}b", "a b"),
    ] {
        let acc = accepted(&label_unrestricted, input);
        assert_eq!(acc.as_str(), expected_out, "label@1 on {input:?}");

        let re_acc = accepted(&label_unrestricted, acc.as_str());
        assert_eq!(re_acc.as_str(), expected_out);
        assert!(re_acc.repairs().is_empty());
    }

    for (input, expected_rule) in [
        ("p\u{0430}ypal", RuleId::MIXED_SCRIPT_WORDS_V1),
        ("\u{24B6}dmin", RuleId::STYLED_ALPHANUMERICS_V1),
        ("p\u{1D41A}ypal", RuleId::STYLED_ALPHANUMERICS_V1),
        ("a\tb", RuleId::CONTROLS_EXCEPT_LF_V1),
        ("a\u{1680}b", RuleId::NONSTANDARD_SEPARATORS_V1),
        ("a\u{3000}\u{3000}b", RuleId::REPEATED_SPACES_V1),
        ("a\u{2028}b", RuleId::LINE_BREAKS_V1),
        (
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
            RuleId::EXCESSIVE_MARKS_V1,
        ),
        ("\u{0301}", RuleId::DETACHED_MARKS_V1),
        (" \u{0301}", RuleId::OUTER_WHITESPACE_V1),
        ("a \u{0301}b", RuleId::DETACHED_MARKS_V1),
        ("!\u{0301}", RuleId::DETACHED_MARKS_V1),
        ("#\u{FE0F}\u{20E3}\u{0301}", RuleId::INVISIBLES_V1),
        (" \u{102C}", RuleId::DETACHED_MARKS_V1),
        ("日\u{3000}\u{3000}日", RuleId::REPEATED_SPACES_V1),
        ("\u{2800}", RuleId::BLANK_V1),
        (" \u{2800}\t", RuleId::BLANK_V1),
    ] {
        let refused = refuse(&label_unrestricted, input);
        assert!(
            has(&refused, Subject::Rule(expected_rule)),
            "label@1 on {input:?}: {}",
            describe(&refused)
        );
        if input == "a\u{2028}b" {
            assert!(has(
                &refused,
                Subject::Rule(RuleId::NONSTANDARD_SEPARATORS_V1)
            ));
        }
        if input == "#\u{FE0F}\u{20E3}\u{0301}" {
            assert!(has(&refused, Subject::Rule(RuleId::DETACHED_MARKS_V1)));
        }
    }

    // "   " trims to "" and passes blank@1; requiring non-empty uses a minimum limit.
    let non_empty_label = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .build()
        .unwrap();
    let trimmed_empty = refuse(&non_empty_label, "   ");
    assert_eq!(describe(&trimmed_empty), "output: graphemes:min field");
    assert_eq!(
        trimmed_empty.violations()[0].reason(),
        &Reason::Limit {
            unit: Unit::Graphemes,
            direction: Direction::Min,
            bound: 1,
            actual: 0,
        }
    );

    // prose@1 unrestricted and prose@1 with latin-text@1.
    let multiline = "𠮷田\nKalāʻau\nสวัสดี\u{200B}ครับ";
    assert_eq!(accepted(&prose_unrestricted, multiline).as_str(), multiline);
    for (input, expected) in [
        ("\u{3000}\u{3000}日", "\u{3000}\u{3000}日"),
        ("=\u{0338}", "≠"),
        ("1\u{20DD}", "1\u{20DD}"),
        ("‼️", "‼️"),
        ("#\u{FE0F}\u{20E3}", "#\u{FE0F}\u{20E3}"),
        ("ကာ", "ကာ"),
        // prose@1 keeps the soft hyphen, which then stands between the zero-width space and
        // the Thai letter, so the space is no word break and is deleted.
        ("ก\u{00AD}\u{200B}ข", "ก\u{00AD}ข"),
        ("ก\u{200B}\u{00AD}ข", "ก\u{00AD}ข"),
    ] {
        assert_eq!(
            accepted(&prose_unrestricted, input).as_str(),
            expected,
            "prose@1 on {input:?}"
        );
    }
    // label@1 removes the soft hyphen first, so the zero-width space is a word break and stays.
    for input in ["ก\u{00AD}\u{200B}ข", "ก\u{200B}\u{00AD}ข"] {
        assert_eq!(
            accepted(&label_unrestricted, input).as_str(),
            "ก\u{200B}ข",
            "label@1 on {input:?}"
        );
    }
    assert_eq!(accepted(&prose_latin, "Kalāʻau\r\n").as_str(), "Kalāʻau\n");
    assert_eq!(
        accepted(&prose_unrestricted, "a\u{200B}b \t\n").as_str(),
        "ab\n"
    );
    for (input, expected_rule) in [
        ("a\tb", RuleId::CONTROLS_EXCEPT_LF_V1),
        ("a \u{0301} \n", RuleId::DETACHED_MARKS_V1),
        (" \u{0301}a", RuleId::DETACHED_MARKS_V1),
        (" \u{0301}", RuleId::LINE_END_WHITESPACE_V1),
        ("\u{0301}", RuleId::DETACHED_MARKS_V1),
        ("a\u{2028}b", RuleId::NONSTANDARD_SEPARATORS_V1),
        ("\u{3000}\u{3000}abc", RuleId::NONSTANDARD_SEPARATORS_V1),
        ("  \u{3000}\u{3000}abc", RuleId::NONSTANDARD_SEPARATORS_V1),
    ] {
        let refused = refuse(&prose_unrestricted, input);
        assert!(
            has(&refused, Subject::Rule(expected_rule)),
            "prose@1 on {input:?}: {}",
            describe(&refused)
        );
    }

    // Yoruba multi-scalar letters have no single precomposed NFC scalar: latin-text@1
    // refuses them, whereas Repertoire::unrestricted() accepts them.
    for yoruba in [
        "\u{1EB9}\u{0301}",
        "\u{1ECD}\u{0301}",
        "m\u{0304}",
        "n\u{0304}",
    ] {
        assert_eq!(accepted(&prose_unrestricted, yoruba).as_str(), yoruba);
        let refused = refuse(&prose_latin, yoruba);
        assert!(
            has(&refused, Subject::Repertoire),
            "latin-text@1 on {yoruba:?}: {}",
            describe(&refused)
        );
    }

    // Assumption-removal on unrestricted field profiles: removing one structural rule
    // with into_builder() and a permit action drops that guard while sibling guards remain
    // active.
    for (removed_rule, released_witness, still_refused, still_refused_rule) in [
        (
            RuleId::CONTROLS_EXCEPT_LF_V1,
            "a\tb",
            "\u{2800}",
            RuleId::BLANK_V1,
        ),
        (
            RuleId::NONSTANDARD_SEPARATORS_V1,
            "a\u{3000}b",
            "a\tb",
            RuleId::CONTROLS_EXCEPT_LF_V1,
        ),
        (
            RuleId::EXCESSIVE_MARKS_V1,
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
            "a \u{0301}b",
            RuleId::DETACHED_MARKS_V1,
        ),
        (
            RuleId::DETACHED_MARKS_V1,
            "\u{0301}",
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
            RuleId::EXCESSIVE_MARKS_V1,
        ),
        (
            RuleId::BLANK_SUBSTITUTES_V1,
            "a\u{2800}b",
            "a\u{1680}b",
            RuleId::NONSTANDARD_SEPARATORS_V1,
        ),
    ] {
        let relaxed = label_unrestricted
            .clone()
            .into_builder()
            .action(removed_rule, Action::Permit)
            .build()
            .unwrap();
        assert!(
            matches!(admit(&relaxed, released_witness), Admission::Pass(_)),
            "without {removed_rule} should admit {released_witness:?}"
        );
        let refused = refuse(&relaxed, still_refused);
        assert!(
            has(&refused, Subject::Rule(still_refused_rule)),
            "without {removed_rule} on {still_refused:?}: {}",
            describe(&refused)
        );
    }
}
