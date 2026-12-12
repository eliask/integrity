#![allow(clippy::unwrap_used)]

use text_policy::{
    Action, Budget, BuildError, Classes, Kind, Pack, PackSet, Profile, Refusal, Resource, Rule,
    SourceText, Unit, Verdict,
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
    let latin = PackSet::from(Pack::Latin);
    let profile = Profile::builder()
        .allow(latin.union(latin))
        .allow(Pack::Latin)
        .build()
        .unwrap();
    assert_eq!(profile.packs().collect::<Vec<_>>(), ["latin@1"]);
    assert_eq!(
        profile.rules().collect::<Vec<_>>(),
        [(Rule::Repertoire, Action::Reject)]
    );
    for (builder, error) in [
        (
            Profile::builder().allow(PackSet::default()),
            BuildError::EmptyPacks,
        ),
        (
            Profile::builder().allow("unknown@1"),
            BuildError::UnknownPack,
        ),
        (
            Profile::builder().reject(Rule::Repertoire),
            BuildError::EmptyPacks,
        ),
        (
            Profile::builder()
                .allow(Pack::Latin)
                .repair(Rule::Repertoire),
            BuildError::NoRepair(Rule::Repertoire),
        ),
    ] {
        assert_eq!(builder.build().unwrap_err(), error);
    }
    for id in ["prose@1", "label@1"] {
        assert_eq!(Profile::named(id).unwrap_err(), BuildError::UnknownId);
        assert_eq!(
            Profile::field(id, PackSet::default()).unwrap_err(),
            BuildError::EmptyPacks
        );
        assert_eq!(
            Profile::field(id, "unknown@1").unwrap_err(),
            BuildError::UnknownPack
        );
        let profile = field(id)
            .limit(Unit::Scalars, 4)
            .limit(Unit::Scalars, 2)
            .limit(Unit::Scalars, 3)
            .limit(Unit::Bytes, 3);
        assert_eq!(profile.field_id(), Some(id));
        assert_eq!(profile.packs().collect::<Vec<_>>(), ["latin@1"], "{id}");
        assert_eq!(profile.apply("ab", BUDGET).unwrap().verdict, Verdict::Pass);
        assert_eq!(
            profile.apply("éé", BUDGET).unwrap().verdict,
            Verdict::Refuse(Refusal::Limits)
        );
        let result = profile.apply("abc", BUDGET).unwrap();
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        let ad_hoc = profile.into_builder().build().unwrap();
        assert_eq!(ad_hoc.field_id(), None);
        assert_eq!(ad_hoc.packs().collect::<Vec<_>>(), ["latin@1"]);
        assert_eq!(ad_hoc.apply("abc", BUDGET).unwrap().verdict, result.verdict);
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
    for (scalar, nfc) in [('\u{1FEF}', '`'), ('\u{037E}', ';')] {
        let input = format!("\u{FEFF}{scalar}");
        assert_eq!(
            scalar.to_string().nfc().collect::<String>(),
            nfc.to_string()
        );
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
    }
}

#[test]
fn mark_runs_have_exact_spellings_and_original_byte_ranges() {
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
        ],
        "label@1"
    );
}

#[test]
fn frozen_profile_boundaries_and_refusals() {
    let prose = field("prose@1");
    let label = field("label@1");
    for (profile, input, output) in [
        (&prose, "  Å  ä  \r\nÖ  ", "  Å  ä\nÖ"),
        (&label, " \tÅ ä\u{202F}\r\n", "Å ä"),
        (&label, "   ", ""),
    ] {
        let report = profile.apply(input, BUDGET).unwrap();
        assert_eq!(report.verdict, Verdict::Pass);
        assert_eq!(report.output.as_deref(), Some(output));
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
        ("Å\u{202F} ö", Rule::RepeatedSpaces),
    ] {
        let report = label.apply(text, BUDGET).unwrap();
        assert!(
            matches!(report.verdict, Verdict::Refuse(Refusal::Rule { rule: matched, .. }) if matched == rule)
        );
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
            if scalar == '\r' && profile.field_id() == Some("prose@1") {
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
