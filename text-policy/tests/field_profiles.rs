#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use std::borrow::Cow;

use text_policy::Edition;
use text_policy::{
    Attribution, Budget, BuildError, DecidingTarget, DecompositionTag, Exhaustion, FieldId,
    FindingKind, IngressConfig, Input, Limits, Outcome, PackId, PackSet, PolicyBuilder,
    PolicyMatcher, Profile, RefusalClass, RefusalReason, Repertoire, ReportOptions, ResolvedPolicy,
    RuleAction, RuleId, SourceId, Span, SpanSet,
};
use unicode_normalization::UnicodeNormalization;

const ORIG: SourceId = SourceId::new(1);

const BUDGET: Budget = Budget::new()
    .with_input_bytes(4096)
    .with_work(262_144)
    .with_output_bytes(4096);

fn span(start: u64, end: u64) -> Span {
    Span::new(ORIG, start, end).unwrap()
}

fn field(field_id: FieldId) -> Profile {
    Profile::from_field(
        Edition::U18_0_2026,
        field_id,
        Repertoire::packs(PackId::LATIN_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap()
}

#[test]
fn library_refusal_display_uses_inspection_names_or_code_points() {
    let scalar = '\u{202E}';
    let profile_bidi = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .reject(RuleId::BIDI_CONTROLS_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let ev_bidi = profile_bidi.evaluate_with_options("\u{202E}", BUDGET, &ReportOptions::default());
    let Outcome::Refuse(refused_bidi) = ev_bidi.outcome() else {
        panic!("expected Refuse");
    };
    let bidi_msg = refused_bidi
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

    let profile_rep = field(FieldId::PROSE_V1);
    let ev_rep = profile_rep.evaluate_with_options("\u{0430}", BUDGET, &ReportOptions::default());
    let Outcome::Refuse(refused_rep) = ev_rep.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused_rep
            .reason()
            .describe(Edition::U18_0_2026)
            .to_string(),
        "repertoire@1 matched character outside the selected repertoire"
    );
}

#[test]
fn pack_configuration_and_frozen_identity() {
    let latin = PackSet::from(PackId::LATIN_V1);
    let resolved = PolicyBuilder::new()
        .repertoire(Repertoire::packs(latin.union(&latin)))
        .build()
        .unwrap();
    let profile = Profile::from_resolved_policy(resolved.clone()).unwrap();
    assert_eq!(profile.packs().collect::<Vec<_>>(), ["latin@1"]);
    assert!(resolved.rules().is_empty());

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
        let profile = Profile::from_field(
            Edition::U18_0_2026,
            FieldId::PROSE_V1,
            Repertoire::packs(packs),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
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
            PolicyBuilder::new()
                .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
                .repertoire(Repertoire::unrestricted()),
            BuildError::ConflictingRepertoire,
        ),
        (
            PolicyBuilder::new()
                .repertoire(Repertoire::unrestricted())
                .allow(PackId::LATIN_V1),
            BuildError::ConflictingRepertoire,
        ),
    ] {
        assert_eq!(builder.build().unwrap_err(), error);
    }
    assert!(matches!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::MIXED_SCRIPT_WORDS_V1)
            .build(),
        Err(BuildError::NoRepair(_))
    ));

    for (field_id, id_str) in [
        (FieldId::PROSE_V1, "prose@1"),
        (FieldId::LABEL_V1, "label@1"),
    ] {
        assert_eq!(FieldId::from_id(id_str), Some(field_id));
        let mut limits = Limits::empty();
        limits.scalars.max = Some(3);
        limits.bytes.max = Some(3);
        let policy = ResolvedPolicy::field(
            Edition::U18_0_2026,
            field_id,
            Repertoire::packs(PackId::LATIN_V1.into()),
            limits,
            IngressConfig::default(),
        )
        .unwrap();
        let profile = Profile::from_resolved_policy(policy.clone()).unwrap();
        assert_eq!(profile.field_id().map(|f| f.as_str()), Some(id_str));
        assert_eq!(profile.packs().collect::<Vec<_>>(), ["latin@1"], "{id_str}");
        assert!(
            profile
                .evaluate_with_options("abc", BUDGET, &ReportOptions::default())
                .accepted()
                .is_some()
        );
        assert!(matches!(
            profile.evaluate_with_options("éé", BUDGET, &ReportOptions::default()).outcome(),
            Outcome::Refuse(r) if r.deciding_refusal().class() == RefusalClass::MaxLimitExceeded
        ));
        assert!(matches!(
            profile.evaluate_with_options("abcd", BUDGET, &ReportOptions::default()).outcome(),
            Outcome::Refuse(r) if r.deciding_refusal().class() == RefusalClass::MaxLimitExceeded
        ));

        let inherited = policy.clone().into_builder().build().unwrap();
        assert_eq!(inherited.field_id(), policy.field_id());
        assert_eq!(
            Profile::from_resolved_policy(inherited)
                .unwrap()
                .evaluate_with_options("abcd", BUDGET, &ReportOptions::default())
                .outcome()
                .clone(),
            profile
                .evaluate_with_options("abcd", BUDGET, &ReportOptions::default())
                .outcome()
                .clone()
        );

        let greek = policy
            .clone()
            .into_builder()
            .repertoire(Repertoire::packs(PackId::GREEK_LIMITED_V1.into()))
            .build()
            .unwrap();
        assert_eq!(greek.field_id(), policy.field_id());
        assert_eq!(
            Profile::from_resolved_policy(greek)
                .unwrap()
                .packs()
                .collect::<Vec<_>>(),
            ["greek-limited@1"]
        );

        let unrestricted = policy
            .clone()
            .into_builder()
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        assert_eq!(unrestricted.field_id(), Some(field_id));
        assert_eq!(
            Profile::from_resolved_policy(unrestricted)
                .unwrap()
                .packs()
                .count(),
            0
        );

        let custom_rules = policy
            .into_builder()
            .without(RuleId::CR_V1)
            .build()
            .unwrap();
        assert_eq!(custom_rules.field_id(), None);
    }
}

#[test]
fn repairs_run_before_the_repertoire_guard_and_nfc_runs_after_it() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .repair(&[
                RuleId::PASTE_DEBRIS_V1,
                RuleId::SPACE_VARIANTS_V1,
                RuleId::NON_NFC_V1,
            ])
            .build()
            .unwrap(),
    )
    .unwrap();
    let ev = profile.evaluate_with_options(
        "hy\u{00AD}phen\u{00A0}e\u{0301}",
        BUDGET,
        &ReportOptions::default(),
    );
    assert_eq!(ev.accepted().unwrap().as_str(), "hyphen é");

    let opts = ReportOptions::new().findings(0);
    for (pack, scalar, nfc) in [
        (PackId::LATIN_V1, '\u{1FEF}', '`'),
        (PackId::LATIN_V1, '\u{037E}', ';'),
        (PackId::GREEK_LIMITED_V1, '\u{037E}', ';'),
        (PackId::CYRILLIC_LIMITED_V1, '\u{037E}', ';'),
        (PackId::CJK_LIMITED_V1, '\u{037E}', ';'),
    ] {
        let input = format!("\u{FEFF}{scalar}");
        let normalized = nfc.to_string();
        assert_eq!(scalar.to_string().nfc().collect::<String>(), normalized);
        for field_id in [FieldId::PROSE_V1, FieldId::LABEL_V1] {
            let profile = Profile::from_field(
                Edition::U18_0_2026,
                field_id,
                Repertoire::packs(pack.into()),
                Limits::empty(),
                IngressConfig::default(),
            )
            .unwrap();
            let ev_ref = profile.evaluate_with_options(input.as_str(), BUDGET, &opts);
            let Outcome::Refuse(refused) = ev_ref.outcome() else {
                panic!("expected Refuse on {field_id} {pack}");
            };
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Repertoire
            );
            assert_eq!(
                refused.reason(),
                &RefusalReason::Rule {
                    matcher: PolicyMatcher::Repertoire,
                    kind: FindingKind::OutsideRepertoire { scalar },
                }
            );
            assert_eq!(
                refused.attribution(),
                &Attribution::Exact(span(3, input.len() as u64))
            );

            let ev_pass = profile.evaluate_with_options(
                normalized.as_str(),
                BUDGET,
                &ReportOptions::default(),
            );
            assert_eq!(
                ev_pass.accepted().unwrap().as_str(),
                normalized.as_str(),
                "{field_id} {pack}"
            );
        }
    }
}

#[test]
fn limited_packs_accept_real_orthographies_in_nfc_and_nfd() {
    for (packs, sample) in [
        (
            PackSet::from(PackId::GREEK_LIMITED_V1),
            "Καλημέρα σας, πώς είστε;",
        ),
        (
            PackSet::from(PackId::CYRILLIC_LIMITED_V1),
            "Всё хорошо, ещё увидимся.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_LIMITED_V1),
            "Українська мова єднає, ґанок біля хати.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_LIMITED_V1),
            "Добро јутро, људи! Ђорђе чита књигу.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_LIMITED_V1),
            "Казах ѝ новината. КАЗАХ Ѝ НОВИНАТА.",
        ),
        (
            PackSet::from(PackId::CYRILLIC_LIMITED_V1),
            "Сѐ е добро. СЀ Е ДОБРО.",
        ),
        (
            PackSet::from(PackId::CJK_LIMITED_V1),
            "　「おはよう」、みんなで学校へ行こう。",
        ),
        (
            PackSet::from(PackId::CJK_LIMITED_V1),
            "二〇二六年に会いましょう。",
        ),
        (
            PackSet::from(PackId::CJK_LIMITED_V1),
            "今天我们一起学习中文。",
        ),
        (PackSet::from(PackId::CJK_LIMITED_V1), "我们二〇二六年见。"),
        (
            PackSet::from(PackId::CJK_LIMITED_V1),
            "今天我們一起學習中文。",
        ),
        (PackSet::from(PackId::CJK_LIMITED_V1), "𠮟る"),
        (
            PackSet::from(PackId::CJK_LIMITED_V1),
            "鿏和鿔都是化学元素。",
        ),
        (PackSet::from(PackId::CJK_LIMITED_V1), "㶲分析"),
        (
            PackSet::from(PackId::CJK_LIMITED_V1),
            "𨧀和䥑都是化學元素。",
        ),
        (
            PackSet::from(PackId::CJK_LIMITED_V1),
            "안녕하세요! 같이 한글을 읽어요.",
        ),
        (PackSet::from(PackId::CJK_LIMITED_V1), "ㄱ자 모양"),
        (PackSet::from(PackId::CJK_LIMITED_V1), "ㄷ 불규칙 활용"),
        (PackSet::from(PackId::CJK_LIMITED_V1), "ㅋㅋㅋ"),
        (PackSet::from(PackId::CJK_LIMITED_V1), "　「」"),
        (PackSet::MULTILINGUAL_LIMITED, "が　text"),
        (PackSet::MULTILINGUAL_LIMITED, "Tシャツ iPhone用 K팝"),
    ] {
        let profile = Profile::from_field(
            Edition::U18_0_2026,
            FieldId::PROSE_V1,
            Repertoire::packs(packs),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        let nfc: String = sample.nfc().collect();
        let nfd: String = sample.nfd().collect();
        for input in [&nfc, &nfd] {
            let ev =
                profile.evaluate_with_options(input.as_str(), BUDGET, &ReportOptions::default());
            let acc = ev.accepted().unwrap_or_else(|| panic!("{input:?}"));
            assert_eq!(acc.as_str(), nfc.as_str());
            let again =
                profile.evaluate_with_options(acc.as_str(), BUDGET, &ReportOptions::default());
            let again_acc = again.accepted().unwrap();
            assert_eq!(again_acc.as_str(), nfc.as_str());
            assert!(again_acc.ledger().is_empty());
        }
    }
}

#[test]
fn cjk_labels_accept_japanese_marks_and_name_spellings() {
    let profile = Profile::from_field(
        Edition::U18_0_2026,
        FieldId::LABEL_V1,
        Repertoire::packs(PackId::CJK_LIMITED_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    for input in [
        "時々",
        "人々",
        "佐々木",
        "〆切",
        "山﨑",
        "々\u{3000}!",
        "!\u{3000}々",
    ] {
        let ev = profile.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        assert_eq!(ev.accepted().unwrap().as_str(), input, "{input:?}");
    }
}

#[test]
fn limited_packs_refuse_characters_outside_their_spelling_and_space_rules() {
    let cjk = PackSet::from(PackId::CJK_LIMITED_V1);
    let greek = PackSet::from(PackId::GREEK_LIMITED_V1);
    let multi = PackSet::MULTILINGUAL_LIMITED;
    for (packs, input, range, kind) in [
        (
            multi,
            "Latin　text",
            5..8,
            FindingKind::IdeographicSpaceContext,
        ),
        (multi, "á　text", 2..5, FindingKind::IdeographicSpaceContext),
        (cjk, "　!", 0..3, FindingKind::IdeographicSpaceContext),
        (cjk, "　ᄀ!", 0..3, FindingKind::IdeographicSpaceContext),
        (
            greek,
            "ἀ",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'ἀ' },
        ),
        (
            greek,
            "ά",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'ά' },
        ),
        (
            greek,
            "ϐ",
            0..2,
            FindingKind::OutsideRepertoire { scalar: 'ϐ' },
        ),
        (greek, "α\u{0341}", 0..4, FindingKind::InvalidMarkSequence),
        (
            cjk,
            "ｱ",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'ｱ' },
        ),
        (
            cjk,
            "ゟ",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'ゟ' },
        ),
        (
            cjk,
            "ㅥ",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'ㅥ' },
        ),
        (
            cjk,
            "〡",
            0..3,
            FindingKind::OutsideRepertoire { scalar: '〡' },
        ),
        (
            cjk,
            "〸",
            0..3,
            FindingKind::OutsideRepertoire { scalar: '〸' },
        ),
        (
            multi,
            "Ａ",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'Ａ' },
        ),
        (
            cjk,
            "𠀀",
            0..4,
            FindingKind::OutsideRepertoire { scalar: '𠀀' },
        ),
        (
            cjk,
            "𠮷",
            0..4,
            FindingKind::OutsideRepertoire { scalar: '𠮷' },
        ),
        (
            cjk,
            "ㄅ",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'ㄅ' },
        ),
        (
            cjk,
            "ᄀ",
            0..3,
            FindingKind::OutsideRepertoire { scalar: 'ᄀ' },
        ),
        (cjk, "ᅡ", 0..3, FindingKind::OutsideRepertoire { scalar: 'ᅡ' }),
        (
            cjk,
            "각ᆨ",
            3..6,
            FindingKind::OutsideRepertoire { scalar: 'ᆨ' },
        ),
    ] {
        let profile = Profile::from_field(
            Edition::U18_0_2026,
            FieldId::PROSE_V1,
            Repertoire::packs(packs),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        let repertoire_only = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .allow(packs)
                .repair(RuleId::NON_NFC_V1)
                .build()
                .unwrap(),
        )
        .unwrap();
        let ev_rep =
            repertoire_only.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused_rep) = ev_rep.outcome() else {
            panic!("expected Repertoire Refuse on {input:?}");
        };
        assert_eq!(
            refused_rep.deciding_refusal().target(),
            &DecidingTarget::Repertoire,
            "{input:?}"
        );
        assert_eq!(
            refused_rep.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Repertoire,
                kind,
            },
            "{input:?}"
        );
        assert_eq!(
            refused_rep.attribution(),
            &Attribution::Exact(span(range.start, range.end)),
            "{input:?}"
        );

        let ev = profile.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {input:?}");
        };
        let expected_target = if kind == FindingKind::IdeographicSpaceContext && input != "　ᄀ!"
        {
            DecidingTarget::Rule(RuleId::NONSTANDARD_SEPARATORS_V1)
        } else {
            DecidingTarget::Repertoire
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &expected_target,
            "{input:?}"
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end)),
            "{input:?}"
        );
    }
}

#[test]
fn cjk_fields_refuse_circled_kana() {
    // label@1 refuses the styled letter; prose@1 permits styled letters, and the pack leaves out
    // circled forms.
    let input = "㋐";
    for (field_id, target, matcher, kind) in [
        (
            FieldId::PROSE_V1,
            DecidingTarget::Repertoire,
            PolicyMatcher::Repertoire,
            FindingKind::OutsideRepertoire { scalar: '㋐' },
        ),
        (
            FieldId::LABEL_V1,
            DecidingTarget::Rule(RuleId::STYLED_ALPHANUMERICS_V1),
            PolicyMatcher::Rule(RuleId::STYLED_ALPHANUMERICS_V1),
            FindingKind::StyledCompatibility {
                scalar: '㋐',
                tag: DecompositionTag::Circle,
            },
        ),
    ] {
        let profile = Profile::from_field(
            Edition::U18_0_2026,
            field_id,
            Repertoire::packs(PackId::CJK_LIMITED_V1.into()),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        let ev = profile.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse");
        };
        assert_eq!(refused.deciding_refusal().target(), &target);
        assert_eq!(refused.reason(), &RefusalReason::Rule { matcher, kind });
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(0, input.len() as u64))
        );
    }
}

#[test]
fn mixed_script_checks_letter_and_mark_words() {
    let opts = ReportOptions::new().findings(0);
    let prose = Profile::from_field(
        Edition::U18_0_2026,
        FieldId::PROSE_V1,
        Repertoire::packs(PackSet::EUROPEAN_LIMITED),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    assert_eq!(
        prose
            .evaluate_with_options("A pаypal", BUDGET, &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        "A pаypal",
        "prose@1 permits mixed-script words"
    );
    let label = Profile::from_field(
        Edition::U18_0_2026,
        FieldId::LABEL_V1,
        Repertoire::packs(PackSet::EUROPEAN_LIMITED),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    let ev = label.evaluate_with_options("A pаypal", BUDGET, &opts);
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::MIXED_SCRIPT_WORDS_V1)
    );
    assert_eq!(
        refused.reason(),
        &RefusalReason::Rule {
            matcher: PolicyMatcher::Rule(RuleId::MIXED_SCRIPT_WORDS_V1),
            kind: FindingKind::MixedScriptWord,
        }
    );
    assert_eq!(refused.attribution(), &Attribution::Exact(span(2, 9)));

    let input = "x\u{FEFF}éа";
    let ev2 = label.evaluate_with_options(input, BUDGET, &ReportOptions::default());
    let Outcome::Refuse(refused2) = ev2.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused2.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::MIXED_SCRIPT_WORDS_V1)
    );
    assert_eq!(
        refused2.attribution(),
        &Attribution::Disjoint(SpanSet::new(vec![span(0, 1), span(4, 8)]).unwrap())
    );

    let standalone = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .reject(RuleId::MIXED_SCRIPT_WORDS_V1)
            .build()
            .unwrap(),
    )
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
        // A script written without spaces between words changes words where it meets another.
        "ต้องwfhรับ",
        "α粒子",
        "ພາສາlao",
        "ဗမာnameမြန်မာ",
        // Tatweel joins a prefix to any word.
        "ل\u{0640}ABC",
    ] {
        assert!(
            standalone
                .evaluate_with_options(input, BUDGET, &ReportOptions::default())
                .accepted()
                .is_some(),
            "{input:?}"
        );
    }
    for (input, range) in [
        ("!\u{0301}a\u{0301}а\u{0301}1", 1..10),
        ("aʼа", 0..5),
        // The Highly Restrictive combinations still judge mixes among their own scripts.
        ("한カ", 0..6),
        ("aλ", 0..3),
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
        let ev = standalone.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {input:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::MIXED_SCRIPT_WORDS_V1),
            "{input:?}"
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end)),
            "{input:?}"
        );
    }
}

#[test]
fn latin_mark_runs_use_admitted_spellings_and_report_original_byte_ranges() {
    let profile = field(FieldId::PROSE_V1);
    let repertoire_only = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .repair(&[RuleId::PASTE_DEBRIS_V1, RuleId::NON_NFC_V1])
            .build()
            .unwrap(),
    )
    .unwrap();
    for text in ["é", "e\u{0301}", "ế", "ê\u{0301}", "e\u{0302}\u{0301}"] {
        assert!(
            profile
                .evaluate_with_options(text, BUDGET, &ReportOptions::default())
                .accepted()
                .is_some(),
            "{text:?}"
        );
    }
    for (text, range) in [
        ("é\u{0301}", 0..4),
        ("x\u{0301}\u{0300}", 0..5),
        ("\u{0301}\u{0300}x", 0..4),
        ("a\u{102B}\u{0301}", 1..6),
        ("\u{FEFF}x\u{0301}", 3..6),
        ("!\u{0301}", 0..3),
    ] {
        let ev_rep = repertoire_only.evaluate_with_options(text, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused_rep) = ev_rep.outcome() else {
            panic!("expected Repertoire Refuse on {text:?}");
        };
        assert_eq!(
            refused_rep.deciding_refusal().target(),
            &DecidingTarget::Repertoire,
            "{text:?}"
        );
        assert_eq!(
            refused_rep.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Repertoire,
                kind: FindingKind::InvalidMarkSequence,
            },
            "{text:?}"
        );
        assert_eq!(
            refused_rep.attribution(),
            &Attribution::Exact(span(range.start, range.end)),
            "{text:?}"
        );

        let ev = profile.evaluate_with_options(text, BUDGET, &ReportOptions::default());
        assert!(
            matches!(ev.outcome(), Outcome::Refuse(_)),
            "expected Refuse on {text:?}"
        );
    }
}

#[test]
fn hard_breaks_detach_mark_runs_and_the_first_mark_proves_refusal() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let input = "a\n\u{0301}x";
    let ev = profile.evaluate_with_options(input, BUDGET, &ReportOptions::default());
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::Repertoire
    );
    assert_eq!(
        refused.reason(),
        &RefusalReason::Rule {
            matcher: PolicyMatcher::Repertoire,
            kind: FindingKind::InvalidMarkSequence,
        }
    );
    assert_eq!(refused.attribution(), &Attribution::Exact(span(2, 4)));

    let deciding_work = (0..=256)
        .find(|&work| {
            !matches!(
                profile
                    .evaluate_with_options(
                        input,
                        BUDGET.with_work(work),
                        &ReportOptions::new().findings(0),
                    )
                    .outcome(),
                Outcome::Incomplete(_)
            )
        })
        .unwrap();
    let short = profile.evaluate_with_options(
        input,
        BUDGET.with_work(deciding_work),
        &ReportOptions::new().findings(0),
    );
    assert!(matches!(
        short.outcome(),
        Outcome::Refuse(r)
            if r.deciding_refusal().target() == &DecidingTarget::Repertoire
                && r.reason()
                    == &RefusalReason::Rule {
                        matcher: PolicyMatcher::Repertoire,
                        kind: FindingKind::InvalidMarkSequence,
                    }
    ));
    let two_marks = profile.evaluate_with_options(
        "a\n\u{0301}\u{0300}x",
        BUDGET,
        &ReportOptions::new().findings(0),
    );
    assert!(matches!(
        two_marks.outcome(),
        Outcome::Refuse(r)
            if r.deciding_refusal().target() == &DecidingTarget::Repertoire
                && r.reason()
                    == &RefusalReason::Rule {
                        matcher: PolicyMatcher::Repertoire,
                        kind: FindingKind::InvalidMarkSequence,
                    }
                && r.attribution() == &Attribution::Exact(span(2, 6))
    ));

    for separator in [
        "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}", "\x0B", "\x0C",
    ] {
        let input = format!("a{separator}\u{0301}\u{0300}x");
        let ev = profile.evaluate_with_options(
            input.as_str(),
            BUDGET,
            &ReportOptions::new().findings(64),
        );
        let start = (1 + separator.len()) as u64;
        let mut runs = ev
            .report()
            .findings()
            .iter()
            .filter(|finding| finding.kind() == FindingKind::InvalidMarkSequence)
            .map(|finding| finding.attribution().clone());
        assert_eq!(
            runs.next(),
            Some(Attribution::Exact(span(start, start + 4))),
            "{separator:?}"
        );
        assert_eq!(runs.next(), None, "{separator:?}");
    }
}

#[test]
fn impossible_mark_spellings_refuse_before_looking_ahead_for_the_range() {
    for (packs, input, range) in [
        (PackSet::from(PackId::GREEK_LIMITED_V1), "α\u{0341}β", 0..4),
        (PackSet::EUROPEAN_LIMITED, "α\u{0341}β", 0..4),
        (PackSet::from(PackId::LATIN_V1), "x\u{0301}y", 0..3),
        (
            PackSet::from(PackId::GREEK_LIMITED_V1),
            "ι\u{0301}\u{0308}β",
            0..6,
        ),
    ] {
        let profile = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .repertoire(Repertoire::packs(packs))
                .build()
                .unwrap(),
        )
        .unwrap();
        let full = profile.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = full.outcome() else {
            panic!("expected Refuse on {input:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Repertoire,
            "{input:?}"
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Repertoire,
                kind: FindingKind::InvalidMarkSequence,
            }
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end))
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
    for profile in [field(FieldId::PROSE_V1), field(FieldId::LABEL_V1)] {
        for text in samples {
            let nfc: String = text.nfc().collect();
            let nfd: String = text.nfd().collect();
            for input in [&nfc, &nfd] {
                let ev = profile.evaluate_with_options(
                    input.as_str(),
                    BUDGET,
                    &ReportOptions::default(),
                );
                let acc = ev.accepted().unwrap_or_else(|| panic!("{input:?}"));
                assert_eq!(acc.as_str(), nfc.as_str());
                let again =
                    profile.evaluate_with_options(acc.as_str(), BUDGET, &ReportOptions::default());
                let Outcome::Pass(again_acc) = again.into_outcome() else {
                    panic!("{input:?} failed on reapplication");
                };
                assert!(matches!(again_acc.into_cow(), Cow::Borrowed(s) if s == nfc.as_str()));
            }
        }
    }
}

#[test]
fn frozen_profiles_have_exact_ordered_rules() {
    use RuleAction::{Reject, Repair};

    let prose_rules: Vec<(RuleId, RuleAction)> =
        ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1)
            .iter()
            .map(|e| (e.id, e.action))
            .collect();
    let expected_prose = vec![
        (RuleId::BIDI_CONTROLS_V1, Reject),
        (RuleId::CONTROLS_EXCEPT_LF_V1, Reject),
        (RuleId::CR_V1, Repair),
        (RuleId::DETACHED_MARKS_V1, Reject),
        (RuleId::EXCESSIVE_MARKS_V1, Reject),
        (RuleId::HYPHEN_VARIANTS_V1, Repair),
        (RuleId::INVISIBLES_V1, Reject),
        (RuleId::LINE_END_WHITESPACE_V1, Repair),
        (RuleId::NON_NFC_V1, Repair),
        (RuleId::NONSTANDARD_SEPARATORS_V1, Reject),
        (RuleId::PASTE_DEBRIS_V1, Repair),
        (RuleId::PRIVATE_USE_V1, Reject),
        (RuleId::SPACE_VARIANTS_V1, Repair),
        (RuleId::TAG_PAYLOADS_V1, Reject),
        (RuleId::UNASSIGNED_V1, Reject),
    ];
    assert_eq!(prose_rules, expected_prose, "prose@1");

    let label_rules: Vec<(RuleId, RuleAction)> =
        ResolvedPolicy::field_definition_rules(FieldId::LABEL_V1)
            .iter()
            .map(|e| (e.id, e.action))
            .collect();
    let expected_label = vec![
        (RuleId::BIDI_CONTROLS_V1, Reject),
        (RuleId::BLANK_V1, Reject),
        (RuleId::CONTROLS_EXCEPT_LF_V1, Reject),
        (RuleId::CR_V1, Repair),
        (RuleId::DETACHED_MARKS_V1, Reject),
        (RuleId::EXCESSIVE_MARKS_V1, Reject),
        (RuleId::HYPHEN_VARIANTS_V1, Repair),
        (RuleId::INVISIBLES_V1, Reject),
        (RuleId::LINE_BREAKS_V1, Reject),
        (RuleId::MIXED_SCRIPT_WORDS_V1, Reject),
        (RuleId::NON_NFC_V1, Repair),
        (RuleId::NONSTANDARD_SEPARATORS_V1, Reject),
        (RuleId::OUTER_WHITESPACE_V1, Repair),
        (RuleId::PASTE_DEBRIS_V1, Repair),
        (RuleId::PRIVATE_USE_V1, Reject),
        (RuleId::REPEATED_SPACES_V1, Reject),
        (RuleId::SPACE_VARIANTS_V1, Repair),
        (RuleId::STYLED_ALPHANUMERICS_V1, Reject),
        (RuleId::TAG_PAYLOADS_V1, Reject),
        (RuleId::UNASSIGNED_V1, Reject),
    ];
    assert_eq!(label_rules, expected_label, "label@1");
}

#[test]
fn frozen_profile_boundaries_and_refusals() {
    let prose = field(FieldId::from_id("prose@1").unwrap());
    let label = field(FieldId::from_id("label@1").unwrap());
    assert_eq!(prose.field_id().unwrap().as_str(), "prose@1");
    assert_eq!(label.field_id().unwrap().as_str(), "label@1");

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
        let ev = profile.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let acc = ev.accepted().unwrap();
        assert_eq!(acc.as_str(), output);
        assert!(acc.ledger().records().iter().any(|r| r.rule() == rule));

        let again = profile.evaluate_with_options(output, BUDGET, &ReportOptions::default());
        let again_acc = again.accepted().unwrap();
        assert_eq!(again_acc.as_str(), output);
        assert!(again_acc.ledger().is_empty());

        let short = profile.evaluate_with_options(
            Input::utf8_bytes(input.as_bytes()),
            BUDGET.with_input_bytes((input.len() - 1) as u64),
            &ReportOptions::default(),
        );
        assert_eq!(
            short.outcome(),
            &Outcome::Incomplete(Exhaustion::InputBytes)
        );
    }

    for (text, rule) in [
        ("Å\nö", RuleId::LINE_BREAKS_V1),
        ("a\u{2028}b", RuleId::LINE_BREAKS_V1),
        ("Å\u{202F} ö", RuleId::REPEATED_SPACES_V1),
    ] {
        let ev = label.evaluate_with_options(text, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {text:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(rule)
        );
        if rule == RuleId::REPEATED_SPACES_V1 {
            assert_eq!(refused.attribution(), &Attribution::Exact(span(2, 6)));
        }
    }

    for (scalar, target) in [
        ('а', DecidingTarget::Repertoire),
        ('Ａ', DecidingTarget::Repertoire),
        ('𝐀', DecidingTarget::Rule(RuleId::STYLED_ALPHANUMERICS_V1)),
        ('\t', DecidingTarget::Rule(RuleId::CONTROLS_EXCEPT_LF_V1)),
        ('\r', DecidingTarget::Rule(RuleId::LINE_BREAKS_V1)),
    ] {
        let text = format!("a{scalar}b");
        for profile in [&prose, &label] {
            // prose@1 permits styled letters, so its pack refuses 𝐀 instead.
            let target = if scalar == '𝐀' && profile.field_id() == Some(FieldId::PROSE_V1) {
                DecidingTarget::Repertoire
            } else {
                target
            };
            let ev =
                profile.evaluate_with_options(text.as_str(), BUDGET, &ReportOptions::default());
            if scalar == '\r' && profile.field_id() == Some(FieldId::PROSE_V1) {
                assert_eq!(ev.accepted().unwrap().as_str(), "a\nb");
            } else {
                let Outcome::Refuse(refused) = ev.outcome() else {
                    panic!("expected Refuse on {text:?}");
                };
                assert_eq!(refused.deciding_refusal().target(), &target, "{text:?}");
                if target == DecidingTarget::Repertoire {
                    assert!(matches!(
                        refused.reason(),
                        RefusalReason::Rule {
                            matcher: PolicyMatcher::Repertoire,
                            ..
                        }
                    ));
                }
                assert_eq!(
                    refused.attribution(),
                    &Attribution::Exact(span(1, 1 + scalar.len_utf8() as u64))
                );
            }
        }
    }
}

#[test]
fn multilingual_display_name_and_prose_corpus() {
    let label_unrestricted = Profile::from_field(
        Edition::U18_0_2026,
        FieldId::LABEL_V1,
        Repertoire::unrestricted(),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    let prose_unrestricted = Profile::from_field(
        Edition::U18_0_2026,
        FieldId::PROSE_V1,
        Repertoire::unrestricted(),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    let prose_latin = Profile::from_field(
        Edition::U18_0_2026,
        FieldId::PROSE_V1,
        Repertoire::packs(PackId::LATIN_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();

    assert_eq!(
        label_unrestricted.field_id(),
        Some(FieldId::from_id("label@1").unwrap())
    );
    assert_eq!(
        prose_unrestricted.field_id(),
        Some(FieldId::from_id("prose@1").unwrap())
    );
    assert_eq!(prose_latin.field_id(), Some(FieldId::PROSE_V1));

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
    ] {
        let ev = label_unrestricted.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let acc = ev
            .accepted()
            .unwrap_or_else(|| panic!("label@1 should accept {input:?}: {:?}", ev.outcome()));
        assert_eq!(acc.as_str(), expected_out, "label@1 on {input:?}");

        let re_ev = label_unrestricted.evaluate_with_options(
            acc.as_str(),
            BUDGET,
            &ReportOptions::default(),
        );
        let re_acc = re_ev.accepted().unwrap();
        assert_eq!(re_acc.as_str(), expected_out);
        assert!(re_acc.ledger().is_empty());
    }

    for (input, expected_rule) in [
        ("p\u{0430}ypal", RuleId::MIXED_SCRIPT_WORDS_V1),
        ("\u{24B6}dmin", RuleId::STYLED_ALPHANUMERICS_V1),
        ("p\u{1D41A}ypal", RuleId::STYLED_ALPHANUMERICS_V1),
        ("a\tb", RuleId::CONTROLS_EXCEPT_LF_V1),
        ("a\u{1680}b", RuleId::NONSTANDARD_SEPARATORS_V1),
        ("a\u{3000}b", RuleId::NONSTANDARD_SEPARATORS_V1),
        ("a\u{3000}\u{3000}b", RuleId::NONSTANDARD_SEPARATORS_V1),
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
        let ev = label_unrestricted.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("label@1 should refuse {input:?}, got {:?}", ev.outcome());
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(expected_rule),
            "label@1 on {input:?}"
        );
        if input == "a\u{2028}b" {
            assert!(ev.report().findings().iter().any(|f| {
                f.matcher() == PolicyMatcher::Rule(RuleId::NONSTANDARD_SEPARATORS_V1)
            }));
        }
        if input == "#\u{FE0F}\u{20E3}\u{0301}" {
            assert!(
                ev.report()
                    .findings()
                    .iter()
                    .any(|f| f.matcher() == PolicyMatcher::Rule(RuleId::DETACHED_MARKS_V1))
            );
        }
    }

    // "   " trims to "" and passes blank@1; requiring non-empty uses min_limit.
    let mut non_empty_limits = Limits::empty();
    non_empty_limits.graphemes.min = Some(1);
    let non_empty_label = Profile::from_field(
        Edition::U18_0_2026,
        FieldId::LABEL_V1,
        Repertoire::unrestricted(),
        non_empty_limits,
        IngressConfig::default(),
    )
    .unwrap();
    let trimmed_empty =
        non_empty_label.evaluate_with_options("   ", BUDGET, &ReportOptions::default());
    let Outcome::Refuse(refused) = trimmed_empty.outcome() else {
        panic!("expected MinLimitNotMet on trimmed whitespace");
    };
    assert_eq!(
        refused.deciding_refusal().class(),
        RefusalClass::MinLimitNotMet
    );
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::MinLimit {
            unit: text_policy::Unit::Graphemes,
            bound: 1,
        }
    );

    // prose@1 unrestricted and prose@1 with latin@1.
    let multiline = "𠮷田\nKalāʻau\nสวัสดี\u{200B}ครับ";
    assert_eq!(
        prose_unrestricted
            .evaluate_with_options(multiline, BUDGET, &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        multiline
    );
    for (input, expected) in [
        ("\u{3000}\u{3000}日", "\u{3000}\u{3000}日"),
        ("=\u{0338}", "≠"),
        ("1\u{20DD}", "1\u{20DD}"),
        ("‼️", "‼️"),
        ("#\u{FE0F}\u{20E3}", "#\u{FE0F}\u{20E3}"),
        ("ကာ", "ကာ"),
        ("ก\u{00AD}\u{200B}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{00AD}ข", "ก\u{200B}ข"),
    ] {
        assert_eq!(
            prose_unrestricted
                .evaluate_with_options(input, BUDGET, &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            expected,
            "prose@1 on {input:?}"
        );
    }
    assert_eq!(
        prose_latin
            .evaluate_with_options("Kalāʻau\r\n", BUDGET, &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        "Kalāʻau\n"
    );
    assert_eq!(
        prose_unrestricted
            .evaluate_with_options("a\u{200B}b \t\n", BUDGET, &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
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
        let ev = prose_unrestricted.evaluate_with_options(input, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("prose@1 should refuse {input:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(expected_rule),
            "prose@1 on {input:?}"
        );
    }

    // Yoruba multi-scalar letters have no single precomposed NFC scalar: latin@1
    // refuses them, whereas Repertoire::unrestricted() accepts them.
    for yoruba in [
        "\u{1EB9}\u{0301}",
        "\u{1ECD}\u{0301}",
        "m\u{0304}",
        "n\u{0304}",
    ] {
        assert_eq!(
            prose_unrestricted
                .evaluate_with_options(yoruba, BUDGET, &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            yoruba
        );
        let ev = prose_latin.evaluate_with_options(yoruba, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("latin@1 should refuse multi-scalar {yoruba:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Repertoire
        );
    }

    // Assumption-removal on unrestricted field profiles: removing one structural rule
    // via into_builder().without(rule) drops that guard while sibling guards remain active.
    let label_policy = ResolvedPolicy::field(
        Edition::U18_0_2026,
        FieldId::LABEL_V1,
        Repertoire::unrestricted(),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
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
            RuleId::BLANK_V1,
            "\u{2800}",
            "a\u{3000}b",
            RuleId::NONSTANDARD_SEPARATORS_V1,
        ),
    ] {
        let relaxed = Profile::from_resolved_policy(
            label_policy
                .clone()
                .into_builder()
                .without(removed_rule)
                .build()
                .unwrap(),
        )
        .unwrap();
        assert!(
            relaxed
                .evaluate_with_options(released_witness, BUDGET, &ReportOptions::default())
                .accepted()
                .is_some(),
            "without {removed_rule} should admit {released_witness:?}"
        );
        let ev = relaxed.evaluate_with_options(still_refused, BUDGET, &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("without {removed_rule} should still refuse {still_refused:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(still_refused_rule)
        );
    }
}
