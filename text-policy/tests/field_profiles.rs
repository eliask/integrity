#![allow(clippy::unwrap_used)]

use text_policy::{
    Action, Budget, BuildError, Classes, DecompositionTag, FieldId, Kind, Pack, PackId, PackSet,
    Profile, Refusal, Repertoire, Resource, Rule, RuleId, SourceText, Unit, Verdict,
};
use unicode_normalization::UnicodeNormalization;

const BUDGET: Budget = Budget {
    input_bytes: 4096,
    work: 262_144,
    findings: 100,
    output_bytes: 4096,
};

fn field(id: &str) -> Profile {
    Profile::field(id, Pack::Latin).unwrap()
}

#[test]
fn library_refusal_display_uses_inspection_names_or_code_points() {
    let scalar = '\u{202E}';
    let bidi = Refusal::Rule {
        rule: Rule::BidiControls,
        text: SourceText::Input,
        kind: Kind::Scalar {
            scalar,
            classes: Classes::of(scalar),
        },
    };
    assert_eq!(
        bidi.to_string(),
        "bidi-controls@1 matched RIGHT-TO-LEFT OVERRIDE (U+202E)"
    );

    let homoglyph = Refusal::Rule {
        rule: Rule::Repertoire,
        text: SourceText::Input,
        kind: Kind::OutsideRepertoire { scalar: '\u{0430}' },
    };
    assert_eq!(
        homoglyph.to_string(),
        "repertoire@1 matched U+0430 outside the selected repertoire"
    );
}

#[test]
fn pack_configuration_and_frozen_identity() {
    let latin = PackSet::from(PackId::LATIN_V1);
    let profile = Profile::builder()
        .repertoire(Repertoire::packs(latin.union(&latin)))
        .build()
        .unwrap();
    assert_eq!(profile.packs().collect::<Vec<_>>(), ["latin@1"]);
    assert_eq!(
        profile.rules().collect::<Vec<_>>(),
        [(Rule::Repertoire, Action::Reject)]
    );
    for (packs, ids) in [
        (
            PackSet::EUROPEAN_LIMITED,
            &["cyrillic-limited@1", "greek-limited@1", "latin@1"][..],
        ),
        (
            PackSet::MULTILINGUAL_LIMITED,
            &[
                "cjk-limited@1",
                "cyrillic-limited@1",
                "greek-limited@1",
                "latin@1",
            ][..],
        ),
    ] {
        let profile = Profile::field("prose@1", packs.clone()).unwrap();
        assert_eq!(profile.packs().collect::<Vec<_>>(), ids);
        let ids = PackSet::new(ids.iter().map(|id| id.parse::<PackId>().unwrap())).unwrap();
        assert_eq!(packs, ids);
    }
    assert_eq!(
        PackSet::new(std::iter::empty()),
        Err(BuildError::EmptyPacks)
    );
    assert_eq!(PackId::from_id("unknown@1"), None);
    for (builder, error) in [
        (
            Profile::builder().reject(Rule::Repertoire),
            BuildError::EmptyPacks,
        ),
        (
            Profile::builder()
                .repertoire(Repertoire::unrestricted())
                .reject(Rule::Repertoire),
            BuildError::ConflictingRepertoire,
        ),
        (
            Profile::builder()
                .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
                .repertoire(Repertoire::unrestricted()),
            BuildError::ConflictingRepertoire,
        ),
        (
            Profile::builder()
                .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
                .repair(Rule::Repertoire),
            BuildError::NoRepair(Rule::Repertoire),
        ),
        (
            Profile::builder().repair(Rule::MixedScriptWords),
            BuildError::NoRepair(Rule::MixedScriptWords),
        ),
    ] {
        assert_eq!(builder.build().unwrap_err(), error);
    }
    for id in ["prose@1", "label@1"] {
        assert_eq!(Profile::named(id).unwrap_err(), BuildError::UnknownId);
        let profile = field(id)
            .limit(Unit::Scalars, 4)
            .limit(Unit::Scalars, 2)
            .limit(Unit::Scalars, 3)
            .limit(Unit::Bytes, 3);
        assert_eq!(profile.field_id().map(|field| field.as_str()), Some(id));
        assert_eq!(profile.packs().collect::<Vec<_>>(), ["latin@1"], "{id}");
        assert_eq!(profile.apply("ab", BUDGET).unwrap().verdict, Verdict::Pass);
        assert_eq!(
            profile.apply("éé", BUDGET).unwrap().verdict,
            Verdict::Refuse(Refusal::Limits)
        );
        let result = profile.apply("abc", BUDGET).unwrap();
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        let inherited = profile.clone().into_builder().build().unwrap();
        assert_eq!(inherited.field_id(), profile.field_id());
        assert_eq!(inherited.packs().collect::<Vec<_>>(), ["latin@1"]);
        assert_eq!(
            inherited.apply("abc", BUDGET).unwrap().verdict,
            result.verdict
        );

        let greek = profile
            .clone()
            .into_builder()
            .repertoire(Repertoire::packs(PackId::GREEK_LIMITED_V1.into()))
            .build()
            .unwrap();
        assert_eq!(greek.field_id(), profile.field_id());
        assert_eq!(greek.packs().collect::<Vec<_>>(), ["greek-limited@1"]);

        let unrestricted = profile
            .clone()
            .into_builder()
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        assert_eq!(unrestricted.field_id(), None);
        assert_eq!(unrestricted.packs().count(), 0);

        let custom_rules = profile
            .into_builder()
            .without(RuleId::CR_V1)
            .build()
            .unwrap();
        assert_eq!(custom_rules.field_id(), None);
    }
    let id = "bluesky-post@2026-12";
    assert_eq!(
        Profile::field(id, Pack::Latin).unwrap_err(),
        BuildError::UnknownId
    );
    let profile = Profile::named(id).unwrap().limit(Unit::Graphemes, 301);
    let result = profile
        .apply("a".repeat(301).as_str(), BUDGET)
        .unwrap()
        .verdict;
    assert_eq!(result, Verdict::Refuse(Refusal::Limits));
    let profile = profile.limit(Unit::Graphemes, 2);
    assert_eq!(profile.apply("ab", BUDGET).unwrap().preset.unwrap().id, id);
    for profile in [profile.clone(), profile.into_builder().build().unwrap()] {
        assert_eq!(
            profile.apply("abc", BUDGET).unwrap().verdict,
            Verdict::Refuse(Refusal::Limits)
        );
    }
}

#[test]
fn repairs_run_before_the_repertoire_guard_and_nfc_runs_after_it() {
    let profile = Profile::builder()
        .allow(Pack::Latin)
        .repair(Rule::PasteDebris)
        .repair(Rule::SpaceVariants)
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    let result = profile
        .apply("hy\u{00AD}phen\u{00A0}e\u{0301}", BUDGET)
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("hyphen é"));
    for (pack, scalar, nfc) in [
        (Pack::Latin, '\u{1FEF}', '`'),
        (Pack::Latin, '\u{037E}', ';'),
        (Pack::GreekLimited, '\u{037E}', ';'),
        (Pack::CyrillicLimited, '\u{037E}', ';'),
        (Pack::CjkLimited, '\u{037E}', ';'),
    ] {
        let input = format!("\u{FEFF}{scalar}");
        let normalized = nfc.to_string();
        assert_eq!(scalar.to_string().nfc().collect::<String>(), normalized);
        for field in ["prose@1", "label@1"] {
            let profile = Profile::field(field, pack).unwrap();
            let result = profile
                .apply(
                    input.as_str(),
                    Budget {
                        findings: 0,
                        ..BUDGET
                    },
                )
                .unwrap();
            assert_eq!(
                result.verdict,
                Verdict::Refuse(Refusal::Rule {
                    rule: Rule::Repertoire,
                    text: SourceText::Input,
                    kind: Kind::OutsideRepertoire { scalar },
                })
            );
            assert_eq!(result.refusal_source, Some(3..input.len()));
            assert!(result.output.is_none());
            let result = profile.apply(normalized.as_str(), BUDGET).unwrap();
            assert_eq!(result.verdict, Verdict::Pass, "{field} {pack:?}");
            assert_eq!(result.output.as_deref(), Some(normalized.as_str()));
        }
    }
}

#[test]
fn limited_packs_accept_real_orthographies_in_nfc_and_nfd() {
    for (packs, sample) in [
        (Pack::GreekLimited.into(), "Καλημέρα σας, πώς είστε;"),
        (Pack::CyrillicLimited.into(), "Всё хорошо, ещё увидимся."),
        (
            Pack::CyrillicLimited.into(),
            "Українська мова єднає, ґанок біля хати.",
        ),
        (
            Pack::CyrillicLimited.into(),
            "Добро јутро, људи! Ђорђе чита књигу.",
        ),
        (
            Pack::CyrillicLimited.into(),
            "Казах ѝ новината. КАЗАХ Ѝ НОВИНАТА.",
        ),
        (Pack::CyrillicLimited.into(), "Сѐ е добро. СЀ Е ДОБРО."),
        (
            Pack::CjkLimited.into(),
            "　「おはよう」、みんなで学校へ行こう。",
        ),
        (Pack::CjkLimited.into(), "二〇二六年に会いましょう。"),
        (Pack::CjkLimited.into(), "今天我们一起学习中文。"),
        (Pack::CjkLimited.into(), "我们二〇二六年见。"),
        (Pack::CjkLimited.into(), "今天我們一起學習中文。"),
        (Pack::CjkLimited.into(), "𠮟る"),
        (Pack::CjkLimited.into(), "鿏和鿔都是化学元素。"),
        (Pack::CjkLimited.into(), "㶲分析"),
        (Pack::CjkLimited.into(), "𨧀和䥑都是化學元素。"),
        (Pack::CjkLimited.into(), "안녕하세요! 같이 한글을 읽어요."),
        (Pack::CjkLimited.into(), "ㄱ자 모양"),
        (Pack::CjkLimited.into(), "ㄷ 불규칙 활용"),
        (Pack::CjkLimited.into(), "ㅋㅋㅋ"),
        (Pack::CjkLimited.into(), "　「」"),
        (PackSet::MULTILINGUAL_LIMITED, "が　text"),
        (PackSet::MULTILINGUAL_LIMITED, "Tシャツ iPhone用 K팝"),
    ] {
        let profile = Profile::field("prose@1", packs).unwrap();
        let nfc: String = sample.nfc().collect();
        let nfd: String = sample.nfd().collect();
        for input in [&nfc, &nfd] {
            let result = profile.apply(input.as_str(), BUDGET).unwrap();
            assert_eq!(result.verdict, Verdict::Pass, "{input:?}");
            assert_eq!(result.output.as_deref(), Some(nfc.as_str()));
            let again = profile
                .apply(result.output.as_deref().unwrap(), BUDGET)
                .unwrap();
            assert_eq!(again.verdict, Verdict::Pass);
            assert_eq!(again.output.as_deref(), Some(nfc.as_str()));
            assert!(again.repairs.is_empty());
        }
    }
}

#[test]
fn cjk_labels_accept_japanese_marks_and_name_spellings() {
    let profile = Profile::field("label@1", Pack::CjkLimited).unwrap();
    for input in [
        "時々",
        "人々",
        "佐々木",
        "〆切",
        "山﨑",
        "々\u{3000}!",
        "!\u{3000}々",
    ] {
        let result = profile.apply(input, BUDGET).unwrap();
        assert_eq!(result.verdict, Verdict::Pass, "{input:?}");
        assert_eq!(result.output.as_deref(), Some(input));
    }
}

#[test]
fn limited_packs_refuse_characters_outside_their_spelling_and_space_rules() {
    let cjk = Pack::CjkLimited;
    let multi = PackSet::MULTILINGUAL_LIMITED;
    for (packs, input, source, kind) in [
        (
            multi.clone(),
            "Latin　text",
            5..8,
            Kind::IdeographicSpaceContext,
        ),
        (
            multi.clone(),
            "á　text",
            2..5,
            Kind::IdeographicSpaceContext,
        ),
        (cjk.into(), "　!", 0..3, Kind::IdeographicSpaceContext),
        (cjk.into(), "　ᄀ!", 0..3, Kind::IdeographicSpaceContext),
        (
            Pack::GreekLimited.into(),
            "ἀ",
            0..3,
            Kind::OutsideRepertoire { scalar: 'ἀ' },
        ),
        (
            Pack::GreekLimited.into(),
            "ά",
            0..3,
            Kind::OutsideRepertoire { scalar: 'ά' },
        ),
        (
            Pack::GreekLimited.into(),
            "ϐ",
            0..2,
            Kind::OutsideRepertoire { scalar: 'ϐ' },
        ),
        (
            Pack::GreekLimited.into(),
            "α\u{0341}",
            0..4,
            Kind::InvalidMarkSequence,
        ),
        (
            cjk.into(),
            "ｱ",
            0..3,
            Kind::OutsideRepertoire { scalar: 'ｱ' },
        ),
        (
            cjk.into(),
            "ゟ",
            0..3,
            Kind::OutsideRepertoire { scalar: 'ゟ' },
        ),
        (
            cjk.into(),
            "ㅥ",
            0..3,
            Kind::OutsideRepertoire { scalar: 'ㅥ' },
        ),
        (
            cjk.into(),
            "〡",
            0..3,
            Kind::OutsideRepertoire { scalar: '〡' },
        ),
        (
            cjk.into(),
            "〸",
            0..3,
            Kind::OutsideRepertoire { scalar: '〸' },
        ),
        (multi, "Ａ", 0..3, Kind::OutsideRepertoire { scalar: 'Ａ' }),
        (
            cjk.into(),
            "𠀀",
            0..4,
            Kind::OutsideRepertoire { scalar: '𠀀' },
        ),
        (
            cjk.into(),
            "𠮷",
            0..4,
            Kind::OutsideRepertoire { scalar: '𠮷' },
        ),
        (
            cjk.into(),
            "ㄅ",
            0..3,
            Kind::OutsideRepertoire { scalar: 'ㄅ' },
        ),
        (
            cjk.into(),
            "ᄀ",
            0..3,
            Kind::OutsideRepertoire { scalar: 'ᄀ' },
        ),
        (cjk.into(), "ᅡ", 0..3, Kind::OutsideRepertoire { scalar: 'ᅡ' }),
        (
            cjk.into(),
            "각ᆨ",
            3..6,
            Kind::OutsideRepertoire { scalar: 'ᆨ' },
        ),
    ] {
        let result = Profile::field("prose@1", packs)
            .unwrap()
            .apply(input, BUDGET)
            .unwrap();
        assert_eq!(
            result.verdict,
            Verdict::Refuse(Refusal::Rule {
                rule: Rule::Repertoire,
                text: SourceText::Input,
                kind,
            }),
            "{input:?}"
        );
        assert_eq!(result.refusal_source, Some(source));
        assert!(result.output.is_none());
    }
}

#[test]
fn cjk_fields_refuse_circled_kana() {
    let input = "㋐";
    for id in ["prose@1", "label@1"] {
        let result = Profile::field(id, Pack::CjkLimited)
            .unwrap()
            .apply(input, BUDGET)
            .unwrap();
        assert_eq!(
            result.verdict,
            Verdict::Refuse(Refusal::Rule {
                rule: Rule::StyledAlphanumerics,
                text: SourceText::Input,
                kind: Kind::StyledCompatibility {
                    scalar: '㋐',
                    tag: DecompositionTag::Circle,
                },
            })
        );
        assert_eq!(result.refusal_source, Some(0..input.len()));
        assert!(result.output.is_none());
    }
}

#[test]
fn mixed_script_checks_maximal_letter_and_mark_runs() {
    let expected = Verdict::Refuse(Refusal::Rule {
        rule: Rule::MixedScriptWords,
        text: SourceText::Input,
        kind: Kind::MixedScriptWord,
    });
    for id in ["prose@1", "label@1"] {
        let profile = Profile::field(id, PackSet::EUROPEAN_LIMITED).unwrap();
        let result = profile
            .apply(
                "A pаypal",
                Budget {
                    findings: 0,
                    ..BUDGET
                },
            )
            .unwrap();
        assert_eq!(result.verdict, expected);
        assert_eq!(result.refusal_source, Some(2..9));
        assert!(result.output.is_none());
        let input = "x\u{FEFF}éа";
        let result = profile.apply(input, BUDGET).unwrap();
        assert_eq!(result.verdict, expected);
        assert_eq!(result.refusal_source, Some(0..input.len()));
    }
    let standalone = Profile::builder()
        .reject(Rule::MixedScriptWords)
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
        "a1а",
        "a-α",
        "aʻ",
    ] {
        assert_eq!(
            standalone.apply(input, BUDGET).unwrap().verdict,
            Verdict::Pass,
            "{input:?}"
        );
    }
    for (input, span) in [
        ("!\u{0301}a\u{0301}а\u{0301}1", 1..10),
        ("aʼа", 0..5),
        ("한カ", 0..6),
        ("aλ", 0..3),
    ] {
        let result = standalone.apply(input, BUDGET).unwrap();
        assert_eq!(result.verdict, expected, "{input:?}");
        assert_eq!(result.refusal_source, Some(span));
    }
}

#[test]
fn latin_mark_runs_use_admitted_spellings_and_report_original_byte_ranges() {
    let profile = field("prose@1");
    for text in ["é", "e\u{0301}", "ế", "ê\u{0301}", "e\u{0302}\u{0301}"] {
        assert_eq!(
            profile.apply(text, BUDGET).unwrap().verdict,
            Verdict::Pass,
            "{text:?}"
        );
    }
    for (text, span) in [
        ("é\u{0301}", 0..4),
        ("x\u{0301}\u{0300}", 0..5),
        ("\u{0301}\u{0300}x", 0..4),
        ("a\u{102B}\u{0301}", 1..6), // U+102B starts a new grapheme cluster.
        ("\u{FEFF}x\u{0301}", 3..6),
        ("!\u{0301}", 0..3),
    ] {
        let result = profile.apply(text, BUDGET).unwrap();
        assert_eq!(
            result.verdict,
            Verdict::Refuse(Refusal::Rule {
                rule: Rule::Repertoire,
                text: SourceText::Input,
                kind: Kind::InvalidMarkSequence,
            }),
            "{text:?}"
        );
        assert_eq!(result.refusal_source, Some(span), "{text:?}");
    }
}

#[test]
fn hard_breaks_detach_mark_runs_and_the_first_mark_proves_refusal() {
    let profile = Profile::builder().allow(Pack::Latin).build().unwrap();
    let kind = Kind::InvalidMarkSequence;
    let verdict = Verdict::Refuse(Refusal::Rule {
        rule: Rule::Repertoire,
        text: SourceText::Input,
        kind,
    });
    let input = "a\n\u{0301}x";
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(result.verdict, verdict);
    assert_eq!(result.refusal_source, Some(2..4));
    let short = profile.apply(input, Budget { work: 8, ..BUDGET }).unwrap();
    assert_eq!(short.verdict, verdict);

    for separator in [
        "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}", "\x0B", "\x0C",
    ] {
        let input = format!("a{separator}\u{0301}\u{0300}x");
        let result = profile.apply(input.as_str(), BUDGET).unwrap();
        let start = 1 + separator.len();
        let mut runs = result
            .scan
            .findings
            .iter()
            .filter(|finding| finding.kind == kind)
            .map(|finding| finding.source.clone());
        assert_eq!(runs.next(), Some(start..start + 4), "{separator:?}");
        assert_eq!(runs.next(), None, "{separator:?}");
    }
}

#[test]
fn impossible_mark_spellings_refuse_before_looking_ahead_for_the_range() {
    for (packs, input, work, source) in [
        (Pack::GreekLimited.into(), "α\u{0341}β", 8, 0..4),
        (PackSet::EUROPEAN_LIMITED, "α\u{0341}β", 8, 0..4),
        (Pack::Latin.into(), "x\u{0301}y", 6, 0..3),
        (Pack::GreekLimited.into(), "ι\u{0301}\u{0308}β", 11, 0..6),
    ] {
        let profile = Profile::builder()
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap();
        let verdict = Verdict::Refuse(Refusal::Rule {
            rule: Rule::Repertoire,
            text: SourceText::Input,
            kind: Kind::InvalidMarkSequence,
        });
        let short = profile.apply(input, Budget { work, ..BUDGET }).unwrap();
        assert_eq!(short.verdict, verdict, "{input:?}");
        assert_eq!(short.refusal_source, None);
        let full = profile.apply(input, BUDGET).unwrap();
        assert_eq!(full.verdict, verdict, "{input:?}");
        assert_eq!(full.refusal_source, Some(source));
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
    for profile in [field("prose@1"), field("label@1")] {
        for text in samples {
            let nfc: String = text.nfc().collect();
            let nfd: String = text.nfd().collect();
            for input in [&nfc, &nfd] {
                let result = profile.apply(input.as_str(), BUDGET).unwrap();
                assert_eq!(result.verdict, Verdict::Pass, "{input:?}");
                assert_eq!(result.output.as_deref(), Some(nfc.as_str()));
                let again = profile
                    .apply(result.output.as_deref().unwrap(), BUDGET)
                    .unwrap();
                assert_eq!(again.verdict, Verdict::Pass);
                assert_eq!(
                    again.output,
                    result.output.as_deref().map(std::borrow::Cow::Borrowed)
                );
                assert!(again.repairs.is_empty());
            }
        }
    }
}

#[test]
fn frozen_profiles_have_exact_ordered_rules() {
    use Action::{Reject, Repair};

    assert_eq!(
        field("prose@1").rules().collect::<Vec<_>>(),
        [
            (Rule::TagPayloads, Reject),
            (Rule::BidiControls, Reject),
            (Rule::Invisibles, Reject),
            (Rule::ControlsExceptTabLf, Reject),
            (Rule::StyledAlphanumerics, Reject),
            (Rule::PrivateUse, Reject),
            (Rule::Unassigned, Reject),
            (Rule::NonNfc, Repair),
            (Rule::Cr, Repair),
            (Rule::PasteDebris, Repair),
            (Rule::SpaceVariants, Repair),
            (Rule::HyphenVariants, Repair),
            (Rule::LineEndWhitespace, Repair),
            (Rule::Repertoire, Reject),
            (Rule::MixedScriptWords, Reject),
        ],
        "prose@1"
    );
    assert_eq!(
        field("label@1").rules().collect::<Vec<_>>(),
        [
            (Rule::TagPayloads, Reject),
            (Rule::BidiControls, Reject),
            (Rule::Invisibles, Reject),
            (Rule::ControlsExceptTabLf, Reject),
            (Rule::StyledAlphanumerics, Reject),
            (Rule::PrivateUse, Reject),
            (Rule::Unassigned, Reject),
            (Rule::NonNfc, Repair),
            (Rule::Cr, Repair),
            (Rule::LineBreaks, Reject),
            (Rule::PasteDebris, Repair),
            (Rule::SpaceVariants, Repair),
            (Rule::HyphenVariants, Repair),
            (Rule::OuterWhitespace, Repair),
            (Rule::RepeatedSpaces, Reject),
            (Rule::Repertoire, Reject),
            (Rule::MixedScriptWords, Reject),
        ],
        "label@1"
    );
}

#[test]
fn frozen_profile_boundaries_and_refusals() {
    let prose = field("prose@1");
    let label = field("label@1");
    for (profile, input, output, rule) in [
        (
            &prose,
            "  Å  ä  \r\nÖ  ",
            "  Å  ä\nÖ",
            Rule::LineEndWhitespace,
        ),
        (&label, " \tÅ ä\u{202F}\r\n", "Å ä", Rule::OuterWhitespace),
        (&label, "   ", "", Rule::OuterWhitespace),
    ] {
        let report = profile.apply(input, BUDGET).unwrap();
        assert_eq!(report.verdict, Verdict::Pass);
        assert_eq!(report.output.as_deref(), Some(output));
        assert!(report.repairs.iter().any(|repair| repair.rule == rule));
        let again = profile.apply(output, BUDGET).unwrap();
        assert_eq!(again.verdict, Verdict::Pass);
        assert_eq!(again.output.as_deref(), Some(output));
        assert!(again.repairs.is_empty());
        let short = profile
            .apply(
                input,
                Budget {
                    input_bytes: input.len() - 1,
                    ..BUDGET
                },
            )
            .unwrap();
        assert_eq!(short.verdict, Verdict::Incomplete(Resource::InputBytes));
    }
    for (text, rule) in [
        ("Å\nö", Rule::LineBreaks),
        ("a\u{2028}b", Rule::LineBreaks),
        ("Å\u{202F} ö", Rule::RepeatedSpaces),
    ] {
        let report = label.apply(text, BUDGET).unwrap();
        assert!(
            matches!(report.verdict, Verdict::Refuse(Refusal::Rule { rule: matched, .. }) if matched == rule)
        );
        if rule == Rule::RepeatedSpaces {
            assert!(
                report
                    .repairs
                    .iter()
                    .any(|repair| repair.rule == Rule::SpaceVariants && repair.source == (2..5))
            );
        }
    }
    for (scalar, rule) in [
        ('а', Rule::Repertoire),
        ('Ａ', Rule::Repertoire),
        ('𝐀', Rule::StyledAlphanumerics),
        ('\t', Rule::Repertoire),
        ('ʻ', Rule::Repertoire),
        ('\r', Rule::LineBreaks),
    ] {
        let text = format!("a{scalar}b");
        for profile in [&prose, &label] {
            let result = profile.apply(text.as_str(), BUDGET).unwrap();
            if scalar == '\r' && profile.field_id() == Some(FieldId::PROSE_V1) {
                assert_eq!(result.output.as_deref(), Some("a\nb"));
            } else {
                assert!(
                    matches!(result.verdict, Verdict::Refuse(Refusal::Rule { rule: matched, .. }) if matched == rule),
                    "{text:?}: {:?}",
                    result.verdict
                );
                assert_eq!(result.refusal_source, Some(1..1 + scalar.len_utf8()));
            }
        }
    }
}
