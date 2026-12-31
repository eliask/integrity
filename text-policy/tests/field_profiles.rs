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
        PackId::LATIN_TEXT,
        PackId::GREEK_TEXT,
        PackId::CYRILLIC_TEXT,
    ])
    .unwrap()
}

/// Latin, Greek, Cyrillic and CJK.
fn multilingual() -> PackSet {
    let mut packs = european();
    packs.insert(PackId::EAST_ASIAN_TEXT);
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
/// `candidate: repertoire [3,5)`.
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
                Subject::Repertoire => "repertoire".to_owned(),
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
    PolicyBuilder::new(Edition::U18)
        .preset(field_id)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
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
    let profile_bidi = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
        .build()
        .unwrap();
    let refused_bidi = refuse(&profile_bidi, "\u{202E}");
    let bidi_msg = refused_bidi.violations()[0]
        .reason()
        .describe(Edition::U18)
        .to_string();
    if cfg!(feature = "scalar-names") {
        assert_eq!(
            bidi_msg,
            "direction-overrides matched RIGHT-TO-LEFT OVERRIDE"
        );
    } else {
        assert_eq!(
            bidi_msg,
            format!("direction-overrides matched U+{:04X}", u32::from(scalar))
        );
    }

    let profile_rep = field(PresetId::PROSE);
    let refused_rep = refuse(&profile_rep, "\u{0430}");
    // A character outside the repertoire is named by its code point, and its name where the build
    // has names.
    let expected = if cfg!(feature = "scalar-names") {
        "repertoire matched U+0430 CYRILLIC SMALL LETTER A outside the selected repertoire"
    } else {
        "repertoire matched U+0430 outside the selected repertoire"
    };
    assert_eq!(
        refused_rep.violations()[0]
            .reason()
            .describe(Edition::U18)
            .to_string(),
        expected
    );
}

#[test]
fn pack_configuration_and_frozen_identity() {
    let latin = PackSet::from(PackId::LATIN_TEXT);
    let mut doubled = latin;
    doubled.insert(PackId::LATIN_TEXT);
    let resolved = PolicyBuilder::new(Edition::U18)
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
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(PresetId::PROSE)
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
    assert_eq!(PackId::from_id("unknown"), None);

    let latin = || Repertoire::packs(PackId::LATIN_TEXT.into());
    for (builder, last) in [
        (
            PolicyBuilder::new(Edition::U18)
                .repertoire(latin())
                .repertoire(Repertoire::unrestricted()),
            Repertoire::unrestricted(),
        ),
        (
            PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .repertoire(latin()),
            latin(),
        ),
    ] {
        assert_eq!(builder.build().unwrap().repertoire(), &last);
    }
    assert!(matches!(
        PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::MIXED_SCRIPT_WORDS, Action::Repair)
            .build(),
        Err(BuildError::NoRepair(_))
    ));

    let at_most_3 = LimitBounds {
        min: None,
        max: Some(3),
    };
    for (field_id, id_str) in [(PresetId::PROSE, "prose@1"), (PresetId::LABEL, "label@1")] {
        assert_eq!(PresetId::from_id(id_str), Some(field_id));
        let policy = PolicyBuilder::new(Edition::U18)
            .preset(field_id)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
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
            .repertoire(Repertoire::packs(PackId::GREEK_TEXT.into()))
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
            .action(RuleId::CR, Action::Permit)
            .build()
            .unwrap();
        assert_eq!(custom_rules.preset(), None);
    }
}

#[test]
fn repairs_run_before_the_repertoire_guard_and_nfc_runs_after_it() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::SOFT_HYPHENS, Action::Repair)
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::SPACE_VARIANTS, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(
        accepted(&profile, "hy\u{00AD}phen\u{00A0}e\u{0301}").as_str(),
        "hyphen é"
    );

    for (pack, scalar, nfc) in [
        (PackId::LATIN_TEXT, '\u{1FEF}', '`'),
        (PackId::LATIN_TEXT, '\u{037E}', ';'),
        (PackId::GREEK_TEXT, '\u{037E}', ';'),
        (PackId::CYRILLIC_TEXT, '\u{037E}', ';'),
        (PackId::EAST_ASIAN_TEXT, '\u{037E}', ';'),
    ] {
        let input = format!("\u{FEFF}{scalar}");
        let normalized = nfc.to_string();
        assert_eq!(scalar.to_string().nfc().collect::<String>(), normalized);
        for field_id in [PresetId::PROSE, PresetId::LABEL] {
            let profile = PolicyBuilder::new(Edition::U18)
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
                format!("candidate: repertoire [3,{end})"),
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
            PackSet::from(PackId::GREEK_TEXT),
            "Καλημέρα σας, πώς είστε;",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT),
            "Всё хорошо, ещё увидимся.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT),
            "Українська мова єднає, ґанок біля хати.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT),
            "Добро јутро, људи! Ђорђе чита књигу.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT),
            "Казах ѝ новината. КАЗАХ Ѝ НОВИНАТА.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_TEXT),
            "Сѐ е добро. СЀ Е ДОБРО.",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT),
            "　「おはよう」、みんなで学校へ行こう。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT),
            "二〇二六年に会いましょう。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT),
            "今天我们一起学习中文。",
        ),
        (PackSet::from(PackId::EAST_ASIAN_TEXT), "我们二〇二六年见。"),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT),
            "今天我們一起學習中文。",
        ),
        (PackSet::from(PackId::EAST_ASIAN_TEXT), "𠮟る"),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT),
            "鿏和鿔都是化学元素。",
        ),
        (PackSet::from(PackId::EAST_ASIAN_TEXT), "㶲分析"),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT),
            "𨧀和䥑都是化學元素。",
        ),
        (
            PackSet::from(PackId::EAST_ASIAN_TEXT),
            "안녕하세요! 같이 한글을 읽어요.",
        ),
        (PackSet::from(PackId::EAST_ASIAN_TEXT), "ㄱ자 모양"),
        (PackSet::from(PackId::EAST_ASIAN_TEXT), "ㄷ 불규칙 활용"),
        (PackSet::from(PackId::EAST_ASIAN_TEXT), "ㅋㅋㅋ"),
        (PackSet::from(PackId::EAST_ASIAN_TEXT), "　「」"),
        (multilingual(), "が　text"),
        (multilingual(), "Tシャツ iPhone用 K팝"),
    ] {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(PresetId::PROSE)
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
    let profile = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT.into()))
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
    let cjk = PackSet::from(PackId::EAST_ASIAN_TEXT);
    let greek = PackSet::from(PackId::GREEK_TEXT);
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
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(PresetId::PROSE)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        let repertoire_only = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(packs))
            .action(RuleId::NON_NFC, Action::Repair)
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

    // U+3000 is delegated from repertoire to ideographic-space only when a rule governs it or
    // White_Space.
    for (packs, input, range) in [
        (multi, "Latin\u{3000}text", 5..8),
        (multi, "á\u{3000}text", 2..5),
        (cjk, "\u{3000}!", 0..3),
    ] {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(PresetId::PROSE)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        let repertoire_only = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(packs))
            .action(RuleId::NON_NFC, Action::Repair)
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
            Subject::Rule(RuleId::IDEOGRAPHIC_SPACE),
            &exact(range.start, range.end),
        );
    }
    // Outside-repertoire scalars beside U+3000 are still refused by repertoire.
    for (input, range, scalar) in [
        ("\u{3000}\u{1100}!", 3..6, '\u{1100}'),
        ("\u{FF00}\u{3000}\u{FF00}", 0..3, '\u{FF00}'),
        ("\u{FF5F}\u{3000}\u{FF5F}", 0..3, '\u{FF5F}'),
    ] {
        let repertoire_only = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(cjk))
            .action(RuleId::NON_NFC, Action::Repair)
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
    // label refuses the styled letter; prose permits styled letters, and the pack leaves out
    // circled forms.
    let input = "㋐";
    for (field_id, expected, subject, reason) in [
        (
            PresetId::PROSE,
            "candidate: repertoire [0,3)",
            Subject::Repertoire,
            Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar: '㋐' },
            },
        ),
        (
            PresetId::LABEL,
            "candidate: styled-alphanumerics@1 [0,3), repertoire [0,3)",
            Subject::Rule(RuleId::STYLED_ALPHANUMERICS),
            Reason::Rule {
                id: RuleId::STYLED_ALPHANUMERICS,
                kind: MatchKind::StyledCompatibility {
                    scalar: '㋐',
                    tag: DecompositionTag::Circle,
                },
            },
        ),
    ] {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(field_id)
            .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT.into()))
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
    let prose = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(european()))
        .build()
        .unwrap();
    assert_eq!(
        accepted(&prose, "A pаypal").as_str(),
        "A pаypal",
        "prose permits mixed-script words"
    );
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(european()))
        .build()
        .unwrap();
    let refused = refuse(&label, "A pаypal");
    assert_eq!(describe(&refused), "candidate: mixed-script-words@1 [2,9)");
    assert_eq!(
        refused.violations()[0].reason(),
        &Reason::Rule {
            id: RuleId::MIXED_SCRIPT_WORDS,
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
        Subject::Rule(RuleId::MIXED_SCRIPT_WORDS),
        &Place::Disjoint(vec![0..1, 4..8]),
    );

    let standalone = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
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
        // An underscore ends a word.
        "v_а",
    ] {
        assert_eq!(accepted(&standalone, input).as_str(), input);
    }
    for (input, range) in [
        ("!\u{0301}a\u{0301}а\u{0301}1", 1..10),
        ("aʼа", 0..5),
        // The Highly Restrictive combinations still judge mixes among their own scripts.
        ("한カ", 0..6),
        ("aα", 0..3),
        // Numbers stay inside a word, and an underscore ends one, so a mixed word before it is
        // refused alone.
        ("a1а", 0..4),
        ("pаy_x", 0..4),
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
    let profile = field(PresetId::PROSE);
    let repertoire_only = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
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
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    let invalid = Reason::OutsideRepertoire {
        kind: MatchKind::InvalidMarkSequence,
    };
    let refused_one = refuse(&profile, "a\n\u{0301}x");
    assert_eq!(describe(&refused_one), "candidate: repertoire [2,4)");
    assert_eq!(refused_one.violations()[0].reason(), &invalid);
    let two_marks = refuse(&profile, "a\n\u{0301}\u{0300}x");
    assert_eq!(describe(&two_marks), "candidate: repertoire [2,6)");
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
        (PackSet::from(PackId::GREEK_TEXT), "α\u{0341}β", 0..4),
        (european(), "α\u{0341}β", 0..4),
        (PackSet::from(PackId::LATIN_TEXT), "x\u{0301}y", 0..3),
        (
            PackSet::from(PackId::GREEK_TEXT),
            "ι\u{0301}\u{0308}β",
            0..6,
        ),
    ] {
        let profile = PolicyBuilder::new(Edition::U18)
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
    for profile in [field(PresetId::PROSE), field(PresetId::LABEL)] {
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

/// `prose` keeps the author's line-breaking choices, `label` folds them, and each
/// typographic rule still applies when a field selects it.
#[test]
fn line_breaking_characters_follow_the_field_and_their_own_rules() {
    let unrestricted = |preset: PresetId| {
        PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
    };
    let prose = unrestricted(PresetId::PROSE).build().unwrap();
    let label = unrestricted(PresetId::LABEL).build().unwrap();

    // A soft hyphen passes prose unchanged, labels remove it, and soft-hyphens alone can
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
    assert_eq!(record.rule(), RuleId::SOFT_HYPHENS);
    assert_eq!(record.source(), text_policy::Attribution::Exact(4..6));
    let refusing = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SOFT_HYPHENS, Action::Reject)
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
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
    let folding = unrestricted(PresetId::PROSE)
        .action(RuleId::SPACE_VARIANTS, Action::Repair)
        .action(RuleId::HYPHEN_VARIANTS, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(
        accepted(&folding, typography).as_str(),
        "10 000 10 000 10 000 Jean-Pierre co-op"
    );

    // Every pack admits them, so prose keeps them under a pack as well, and labels still fold
    // them before the pack check.
    let latin = "10\u{00A0}000 10\u{202F}000 co\u{2010}op Jean\u{2011}Pierre hand\u{00AD}book";
    assert_eq!(accepted(&field(PresetId::PROSE), latin).as_str(), latin);
    assert_eq!(
        accepted(&field(PresetId::LABEL), latin).as_str(),
        "10 000 10 000 co-op Jean-Pierre handbook"
    );
    let typeset = "10\u{00A0}000 10\u{202F}000 10\u{2007}000 1\u{2009}2 1\u{205F}2 \
                   1\u{2010}2 1\u{2011}2 1\u{00AD}2";
    for &pack in PackId::ALL {
        let with_pack = |preset: PresetId| {
            PolicyBuilder::new(Edition::U18)
                .preset(preset)
                .repertoire(Repertoire::packs(pack.into()))
                .build()
                .unwrap()
        };
        assert_eq!(
            accepted(&with_pack(PresetId::PROSE), typeset).as_str(),
            typeset,
            "prose with {pack}"
        );
        assert_eq!(
            accepted(&with_pack(PresetId::LABEL), typeset).as_str(),
            "10 000 10 000 10 000 1 2 1 2 1-2 1-2 12",
            "label with {pack}"
        );
    }
}

/// The required-name minimum and the `maxlength` maximum compose, and the pinned string keeps
/// both. Setting a unit's bounds again replaces both of them.
#[test]
fn a_minimum_and_a_utf16_maximum_compose_and_round_trip() {
    let builder = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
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
    assert_eq!(policy.preset(), Some(PresetId::LABEL));
    let short = Policy::parse_or_expand("label:any:graphemes=1..,utf16=..5", Edition::U18).unwrap();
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

    let prose_rules = PresetId::PROSE.expansion().to_vec();
    let expected_prose = vec![
        (RuleId::CONTROLS_EXCEPT_TAB_LF, Reject),
        (RuleId::CR, Repair),
        (RuleId::DETACHED_MARKS, Reject),
        (RuleId::DIRECTION_EMBEDDINGS, Reject),
        (RuleId::DIRECTION_ISOLATES, Reject),
        (RuleId::DIRECTION_OVERRIDES, Reject),
        (RuleId::EXCESSIVE_MARKS, Reject),
        (RuleId::IDEOGRAPHIC_SPACE, Reject),
        (RuleId::INVISIBLES, Reject),
        (RuleId::LINE_END_WHITESPACE, Repair),
        (RuleId::NON_NFC, Repair),
        (RuleId::NONSTANDARD_SEPARATORS, Reject),
        (RuleId::OBJECT_REPLACEMENTS, Reject),
        (RuleId::PASTE_DEBRIS, Repair),
        (RuleId::PRIVATE_USE, Reject),
        (RuleId::REPLACEMENT_CHARACTERS, Reject),
        (RuleId::TAG_PAYLOADS, Reject),
        (RuleId::UNASSIGNED, Reject),
    ];
    assert_eq!(prose_rules, expected_prose, "prose@1");

    let label_rules = PresetId::LABEL.expansion().to_vec();
    let expected_label = vec![
        (RuleId::APOSTROPHE_VARIANTS, Repair),
        (RuleId::BLANK_SUBSTITUTES, Reject),
        (RuleId::BLANK, Reject),
        (RuleId::CONTROLS_EXCEPT_LF, Repair),
        (RuleId::CR, Repair),
        (RuleId::DETACHED_MARKS, Reject),
        (RuleId::DIRECTION_EMBEDDINGS, Reject),
        (RuleId::DIRECTION_ISOLATES, Reject),
        (RuleId::DIRECTION_MARKS, Reject),
        (RuleId::DIRECTION_OVERRIDES, Reject),
        (RuleId::EXCESSIVE_MARKS, Reject),
        (RuleId::HYPHEN_VARIANTS, Repair),
        (RuleId::IDEOGRAPHIC_SPACE, Repair),
        (RuleId::INVISIBLES, Reject),
        (RuleId::LATIN_LIGATURES, Repair),
        (RuleId::LINE_BREAKS, Reject),
        (RuleId::MIXED_SCRIPT_WORDS, Reject),
        (RuleId::NON_NFC, Repair),
        (RuleId::NONSTANDARD_SEPARATORS, Reject),
        (RuleId::OBJECT_REPLACEMENTS, Reject),
        (RuleId::OUTER_WHITESPACE, Repair),
        (RuleId::PASTE_DEBRIS, Repair),
        (RuleId::PRIVATE_USE, Reject),
        (RuleId::REPEATED_SPACES, Repair),
        (RuleId::REPLACEMENT_CHARACTERS, Reject),
        (RuleId::SOFT_HYPHENS, Repair),
        (RuleId::SPACE_VARIANTS, Repair),
        (RuleId::STYLED_ALPHANUMERICS, Reject),
        (RuleId::TAG_PAYLOADS, Reject),
        (RuleId::UNASSIGNED, Reject),
        (RuleId::WORD_JOINERS, Repair),
    ];
    assert_eq!(label_rules, expected_label, "label@1");

    let source_rules = PresetId::SOURCE.expansion().to_vec();
    let expected_source = vec![
        (RuleId::BLANK_SUBSTITUTES, Reject),
        (RuleId::DIRECTION_EMBEDDINGS, Reject),
        (RuleId::DIRECTION_ISOLATES, Reject),
        (RuleId::DIRECTION_MARKS, Reject),
        (RuleId::DIRECTION_OVERRIDES, Reject),
        (RuleId::IDEOGRAPHIC_SPACE, Reject),
        (RuleId::INVISIBLES, Reject),
        (RuleId::NONSTANDARD_SEPARATORS, Reject),
        (RuleId::OBJECT_REPLACEMENTS, Reject),
        (RuleId::SOFT_HYPHENS, Reject),
        (RuleId::SOURCE_CONTROLS, Reject),
        (RuleId::TAG_PAYLOADS, Reject),
        (RuleId::UNASSIGNED, Reject),
        (RuleId::WORD_JOINERS, Reject),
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
            RuleId::LINE_END_WHITESPACE,
        ),
        (
            &label,
            " \tÅ ä\u{202F}\r\n",
            "Å ä",
            RuleId::OUTER_WHITESPACE,
        ),
        (&label, "   ", "", RuleId::OUTER_WHITESPACE),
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
    ] {
        assert_eq!(describe(&refuse(&label, text)), expected, "{text:?}");
    }
    // The repaired U+202F and the space after it are one space.
    let collapsed = accepted(&label, "Å\u{202F} ö");
    assert_eq!(collapsed.as_str(), "Å ö");
    assert!(
        collapsed
            .repairs()
            .iter()
            .any(|repair| repair.rule() == RuleId::REPEATED_SPACES)
    );

    for (scalar, subject) in [
        ('а', Subject::Repertoire),
        ('Ａ', Subject::Repertoire),
        ('𝐀', Subject::Rule(RuleId::STYLED_ALPHANUMERICS)),
        ('\u{0003}', Subject::Rule(RuleId::CONTROLS_EXCEPT_LF)),
        ('\r', Subject::Rule(RuleId::LINE_BREAKS)),
    ] {
        let text = format!("a{scalar}b");
        for profile in [&prose, &label] {
            let is_prose = profile.preset() == Some(PresetId::PROSE);
            // prose permits styled letters, so only its pack refuses 𝐀, and it passes tabs, so
            // the control rule that refuses U+0003 there is controls-except-tab-lf.
            let subject = if scalar == '𝐀' && is_prose {
                Subject::Repertoire
            } else if scalar == '\u{0003}' && is_prose {
                Subject::Rule(RuleId::CONTROLS_EXCEPT_TAB_LF)
            } else {
                subject
            };
            if scalar == '\r' && profile.preset() == Some(PresetId::PROSE) {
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
    let label_unrestricted = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let prose_unrestricted = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let prose_latin = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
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
    assert_eq!(prose_latin.preset(), Some(PresetId::PROSE));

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
        // A tab, and a run of spaces, show as one space in one line.
        ("a\tb", "a b"),
        ("a \t  b", "a b"),
        ("a\u{3000}\u{3000}b", "a b"),
        ("日\u{3000}\u{3000}日", "日\u{3000}日"),
    ] {
        let acc = accepted(&label_unrestricted, input);
        assert_eq!(acc.as_str(), expected_out, "label on {input:?}");

        let re_acc = accepted(&label_unrestricted, acc.as_str());
        assert_eq!(re_acc.as_str(), expected_out);
        assert!(re_acc.repairs().is_empty());
    }

    for (input, expected_rule) in [
        ("p\u{0430}ypal", RuleId::MIXED_SCRIPT_WORDS),
        ("\u{24B6}dmin", RuleId::STYLED_ALPHANUMERICS),
        ("p\u{1D41A}ypal", RuleId::STYLED_ALPHANUMERICS),
        ("a\u{0003}b", RuleId::CONTROLS_EXCEPT_LF),
        ("a\u{1680}b", RuleId::NONSTANDARD_SEPARATORS),
        ("a\u{2028}b", RuleId::LINE_BREAKS),
        (
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
            RuleId::EXCESSIVE_MARKS,
        ),
        ("\u{0301}", RuleId::DETACHED_MARKS),
        (" \u{0301}", RuleId::OUTER_WHITESPACE),
        ("a \u{0301}b", RuleId::DETACHED_MARKS),
        ("!\u{0301}", RuleId::DETACHED_MARKS),
        ("#\u{FE0F}\u{20E3}\u{0301}", RuleId::INVISIBLES),
        (" \u{102C}", RuleId::DETACHED_MARKS),
        ("\u{2800}", RuleId::BLANK),
        (" \u{2800}\t", RuleId::BLANK),
    ] {
        let refused = refuse(&label_unrestricted, input);
        assert!(
            has(&refused, Subject::Rule(expected_rule)),
            "label on {input:?}: {}",
            describe(&refused)
        );
        if input == "a\u{2028}b" {
            assert!(has(&refused, Subject::Rule(RuleId::NONSTANDARD_SEPARATORS)));
        }
        if input == "#\u{FE0F}\u{20E3}\u{0301}" {
            assert!(has(&refused, Subject::Rule(RuleId::DETACHED_MARKS)));
        }
    }

    // "   " trims to "" and passes blank; requiring non-empty uses a minimum limit.
    let non_empty_label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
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

    // prose unrestricted and prose with latin-text.
    let multiline = "𠮷田\nKalāʻau\nสวัสดี\u{200B}ครับ";
    assert_eq!(accepted(&prose_unrestricted, multiline).as_str(), multiline);
    for (input, expected) in [
        ("\u{3000}\u{3000}日", "\u{3000}\u{3000}日"),
        ("=\u{0338}", "≠"),
        ("1\u{20DD}", "1\u{20DD}"),
        ("‼️", "‼️"),
        ("#\u{FE0F}\u{20E3}", "#\u{FE0F}\u{20E3}"),
        ("ကာ", "ကာ"),
        // prose keeps the soft hyphen, which then stands between the zero-width space and
        // the Thai letter, so the space is no word break and is deleted.
        ("ก\u{00AD}\u{200B}ข", "ก\u{00AD}ข"),
        ("ก\u{200B}\u{00AD}ข", "ก\u{00AD}ข"),
    ] {
        assert_eq!(
            accepted(&prose_unrestricted, input).as_str(),
            expected,
            "prose on {input:?}"
        );
    }
    // label removes the soft hyphen first, so the zero-width space is a word break and stays.
    for input in ["ก\u{00AD}\u{200B}ข", "ก\u{200B}\u{00AD}ข"] {
        assert_eq!(
            accepted(&label_unrestricted, input).as_str(),
            "ก\u{200B}ข",
            "label on {input:?}"
        );
    }
    assert_eq!(accepted(&prose_latin, "Kalāʻau\r\n").as_str(), "Kalāʻau\n");
    assert_eq!(
        accepted(&prose_unrestricted, "a\u{200B}b \t\n").as_str(),
        "ab\n"
    );
    assert_eq!(accepted(&prose_unrestricted, "a\tb").as_str(), "a\tb");
    for (input, expected_rule) in [
        ("a\u{0003}b", RuleId::CONTROLS_EXCEPT_TAB_LF),
        ("a \u{0301} \n", RuleId::DETACHED_MARKS),
        (" \u{0301}a", RuleId::DETACHED_MARKS),
        (" \u{0301}", RuleId::LINE_END_WHITESPACE),
        ("\u{0301}", RuleId::DETACHED_MARKS),
        ("a\u{2028}b", RuleId::NONSTANDARD_SEPARATORS),
        ("\u{3000}\u{3000}abc", RuleId::IDEOGRAPHIC_SPACE),
        ("  \u{3000}\u{3000}abc", RuleId::IDEOGRAPHIC_SPACE),
    ] {
        let refused = refuse(&prose_unrestricted, input);
        assert!(
            has(&refused, Subject::Rule(expected_rule)),
            "prose on {input:?}: {}",
            describe(&refused)
        );
    }

    // Yoruba multi-scalar letters have no single precomposed NFC scalar; latin-text admits them
    // from CLDR's Yoruba exemplars, as Repertoire::unrestricted() does, and still refuses a
    // letter with marks that no language writes.
    for yoruba in [
        "\u{1EB9}\u{0301}",
        "\u{1ECD}\u{0301}",
        "m\u{0304}",
        "n\u{0304}",
    ] {
        assert_eq!(accepted(&prose_unrestricted, yoruba).as_str(), yoruba);
        assert_eq!(accepted(&prose_latin, yoruba).as_str(), yoruba);
    }
    let refused = refuse(&prose_latin, "q\u{0304}");
    assert!(
        has(&refused, Subject::Repertoire),
        "latin-text on q with macron: {}",
        describe(&refused)
    );

    // Assumption-removal on unrestricted field profiles: removing one structural rule
    // with into_builder() and a permit action drops that guard while sibling guards remain
    // active.
    for (removed_rule, released_witness, still_refused, still_refused_rule) in [
        (
            RuleId::CONTROLS_EXCEPT_LF,
            "a\tb",
            "\u{2800}",
            RuleId::BLANK,
        ),
        (
            RuleId::NONSTANDARD_SEPARATORS,
            "a\u{1680}b",
            "a\u{0003}b",
            RuleId::CONTROLS_EXCEPT_LF,
        ),
        (
            RuleId::IDEOGRAPHIC_SPACE,
            "a\u{3000}b",
            "a\u{1680}b",
            RuleId::NONSTANDARD_SEPARATORS,
        ),
        (
            RuleId::EXCESSIVE_MARKS,
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
            "a \u{0301}b",
            RuleId::DETACHED_MARKS,
        ),
        (
            RuleId::DETACHED_MARKS,
            "\u{0301}",
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
            RuleId::EXCESSIVE_MARKS,
        ),
        (
            RuleId::BLANK_SUBSTITUTES,
            "a\u{2800}b",
            "a\u{1680}b",
            RuleId::NONSTANDARD_SEPARATORS,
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
