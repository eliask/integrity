#![allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]

use std::borrow::Cow;

use text_policy::{
    Action, Budget, BuildError, Class, Classes, Context, DecompositionTag, DestinationAssurance,
    FacetIssue, Finding, Kind, Length, LimitExceeded, OutputContext, Profile, ProfileInput,
    ProfileResult, Refusal, Repair, RepairConflictCause, Resource, Rule, SourceText,
    UNICODE_VERSION, Unit, Verdict,
};

const BUDGET: Budget = Budget {
    input_bytes: 131_072,
    work: 8_388_608,
    findings: 100,
    output_bytes: 131_072,
};

#[test]
fn copy_paste_repairs_are_opt_in_and_keep_original_ranges() {
    let rules = [
        Rule::PasteDebris,
        Rule::SpaceVariants,
        Rule::HyphenVariants,
        Rule::OuterWhitespace,
    ];
    let builder = Profile::builder();
    let repair = rules
        .into_iter()
        .fold(builder.clone(), |builder, rule| builder.repair(rule))
        .build()
        .unwrap();
    let reject = builder.clone().reject(&rules).build().unwrap();
    let input =
        "\u{FEFF}\t hy\u{00AD}phenation\u{2060}: 10\u{00A0}000, call\u{2009}555\u{2011}0123 \n";
    let result = repair.apply(input, BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(
        result.output.as_deref(),
        Some("hyphenation: 10 000, call 555-0123")
    );
    assert_eq!(
        result
            .repairs
            .iter()
            .map(|edit| (edit.rule, &input[edit.source.clone()]))
            .collect::<Vec<_>>(),
        [
            (Rule::PasteDebris, "\u{FEFF}"),
            (Rule::PasteDebris, "\u{00AD}"),
            (Rule::PasteDebris, "\u{2060}"),
            (Rule::SpaceVariants, "\u{00A0}"),
            (Rule::SpaceVariants, "\u{2009}"),
            (Rule::HyphenVariants, "\u{2011}"),
            (Rule::OuterWhitespace, "\t "),
            (Rule::OuterWhitespace, " \n"),
        ],
    );
    assert_eq!(
        refusal_report(&reject.apply(input, BUDGET).unwrap()),
        check_refusal(Rule::PasteDebris, 0..3, scalar_kind('\u{FEFF}')),
    );

    let thai = "สวัสดี\u{200B}ครับ";
    assert_eq!(
        builder
            .build()
            .unwrap()
            .apply(thai, BUDGET)
            .unwrap()
            .output
            .as_deref(),
        Some(thai)
    );
    let end = "สวัสดี".len();
    let result = repair.apply(thai, BUDGET).unwrap();
    assert_eq!(result.output.as_deref(), Some("สวัสดีครับ"));
    assert_eq!(
        result.repairs,
        [Repair {
            rule: Rule::PasteDebris,
            text: SourceText::Input,
            source: end..end + 3,
        }]
    );
    assert_eq!(
        refusal_report(&reject.apply(thai, BUDGET).unwrap()),
        check_refusal(Rule::PasteDebris, end..end + 3, scalar_kind('\u{200B}')),
    );
    let invisibles = Profile::builder().reject(Rule::Invisibles).build().unwrap();
    assert_eq!(
        refusal_report(&invisibles.apply(thai, BUDGET).unwrap()),
        check_refusal(Rule::Invisibles, end..end + 3, scalar_kind('\u{200B}')),
    );
    assert_eq!(
        repair
            .apply("東\u{3000}京", BUDGET)
            .unwrap()
            .output
            .as_deref(),
        Some("東\u{3000}京")
    );
}

#[test]
fn repair_conflicts_preserve_boundaries_at_gaps_and_field_edges() {
    for (rule, input, sources) in [
        (Rule::PasteDebris, "e\u{200B}\u{0301}", vec![0..1, 4..6]),
        (Rule::OuterWhitespace, " \u{0301}a", vec![0..3]),
        (Rule::OuterWhitespace, "a\u{0600} ", vec![1..4]),
        (Rule::LineEndWhitespace, "a \u{0301}\n", vec![0..1, 2..4]),
        (Rule::Emoji, "🇫😀🇮", vec![0..4, 8..12]),
    ] {
        let profile = Profile::builder().repair(rule).build().unwrap();
        let result = profile.apply(input, BUDGET).unwrap();
        assert_eq!(
            result.verdict,
            Verdict::Refuse(Refusal::RepairConflict {
                rule,
                cause: RepairConflictCause::ChangesGraphemeSegmentation,
                text: SourceText::Input,
            }),
        );
        assert_eq!(result.repair_conflict_sources, sources);
        assert!(result.refused_candidate.is_none());
    }
}

#[test]
fn repaired_candidate_counts_are_optional_when_only_bytes_decide() {
    let budget = Budget {
        input_bytes: 4,
        output_bytes: 1,
        work: 14,
        findings: 0,
    };
    let builder = Profile::builder().repair(Rule::PasteDebris);
    for (profile, verdict) in [
        (builder.clone().build().unwrap(), Verdict::Pass),
        (
            builder.clone().limit(Unit::Bytes, 1).build().unwrap(),
            Verdict::Pass,
        ),
        (
            builder.clone().limit(Unit::Bytes, 0).build().unwrap(),
            Verdict::Refuse(Refusal::Limits),
        ),
        (
            builder
                .clone()
                .destination("github-pr-title")
                .build()
                .unwrap(),
            Verdict::Pass,
        ),
    ] {
        let result = profile.apply("a\u{200B}", budget).unwrap();
        assert_eq!(result.verdict, verdict);
        let (output, refused) = if verdict == Verdict::Pass {
            (Some("a"), None)
        } else {
            (None, Some("a"))
        };
        assert_eq!(result.output.as_deref(), output);
        assert_eq!(result.refused_candidate.as_deref(), refused);
        assert!(result.counts.is_none());
        assert!(result.findings_complete());
        if verdict == Verdict::Refuse(Refusal::Limits) {
            assert_eq!(result.exceeded_limits.len(), 1);
            let exceeded = result.exceeded_limits.first().unwrap();
            assert_eq!(exceeded.length, Length::Unit(Unit::Bytes));
            assert_eq!((exceeded.max, exceeded.over_by), (0, 1));
            assert!(!result.fitting_boundary_unavailable(exceeded));
            assert_eq!(result.unavailable_limit_count(), None);
        }
    }

    let profile = builder.limit(Unit::Scalars, 0).build().unwrap();
    let result = profile.apply("a\u{200B}", budget).unwrap();
    assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
    assert!(result.output.is_none());
}

#[test]
fn repaired_tag_output_survives_without_report_counts() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::PasteDebris)
        .build()
        .unwrap();
    let input = "night\u{200B} sky\nstars";
    let full = profile.apply(input, BUDGET).unwrap();
    let result = profile
        .apply(
            input,
            Budget {
                work: BUDGET.work - full.work_remaining() - full.counts.unwrap().scalars,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("night sky\nstars"));
    assert_eq!(result.output_context, full.output_context);
    assert_eq!(result.destination_length, full.destination_length);
    assert!(result.counts.is_none());
}

#[test]
fn repeated_spaces_reports_the_run_after_folding_spaces() {
    let profile = Profile::builder()
        .repair(Rule::SpaceVariants)
        .reject(&[Rule::RepeatedSpaces, Rule::RepeatedSpaces])
        .build()
        .unwrap();
    let text = "a \u{202F}\u{2002}b";
    let result = profile.apply(text, BUDGET).unwrap();
    assert_eq!(
        refusal_report(&result),
        check_refusal(
            Rule::RepeatedSpaces,
            1..text.len() - 1,
            Kind::RepeatedSpaces
        )
    );
    assert!(result.output.is_none());
    assert_eq!(result.refused_candidate.as_deref(), Some("a   b"));
}

#[test]
fn deleting_zero_width_space_exposes_a_repeated_space_run() {
    let input = "a \u{200B} b";
    let check = Profile::builder().reject(Rule::RepeatedSpaces);
    let original = check.clone().build().unwrap().apply(input, BUDGET).unwrap();
    assert_eq!(original.verdict, Verdict::Pass);
    assert_eq!(original.output.as_deref(), Some(input));

    let repaired = check.repair(Rule::PasteDebris).build().unwrap();
    let label = Profile::field("label@1", text_policy::Pack::Latin).unwrap();
    for (profile, candidate) in [(repaired, Some("a  b")), (label, None)] {
        let result = profile.apply(input, BUDGET).unwrap();
        assert!(result.output.is_none());
        assert_eq!(result.refused_candidate.as_deref(), candidate);
        assert_eq!(
            result.repairs,
            [Repair {
                text: SourceText::Input,
                rule: Rule::PasteDebris,
                source: 2..5,
            }]
        );
        assert_eq!(
            refusal_report(&result),
            check_refusal(Rule::RepeatedSpaces, 1..6, Kind::RepeatedSpaces)
        );
    }
}

#[test]
fn horizontal_whitespace_runs_use_scalar_boundaries() {
    let profile = Profile::builder()
        .reject(Rule::RepeatedSpaces)
        .build()
        .unwrap();
    for (input, span) in [(" \u{3000}", 0..4), ("a\t\tb", 1..3)] {
        let result = profile.apply(input, BUDGET).unwrap();
        assert_eq!(
            refusal_report(&result),
            check_refusal(Rule::RepeatedSpaces, span, Kind::RepeatedSpaces)
        );
    }
    for line_break in [
        "\n", "\x0B", "\x0C", "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}",
    ] {
        let input = format!("a {line_break}\u{3000}b");
        assert_eq!(
            profile.apply(input.as_str(), BUDGET).unwrap().verdict,
            Verdict::Pass
        );
    }
    assert_eq!(
        profile.apply("a\u{3000}b", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
}

#[test]
fn line_end_whitespace_matches_every_hard_break_and_field_end() {
    let rule = Rule::LineEndWhitespace;
    let reject = Profile::builder().reject(rule).build().unwrap();
    let repair = Profile::builder().repair(rule).build().unwrap();
    for line_break in [
        "\n", "\x0B", "\x0C", "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}",
    ] {
        let input = format!("a \t\u{3000}{line_break}\u{3000}b ");
        let result = reject.apply(input.as_str(), BUDGET).unwrap();
        assert_eq!(
            refusal_report(&result),
            check_refusal(rule, 1..6, Kind::LineEndWhitespace)
        );
        let result = repair.apply(input.as_str(), BUDGET).unwrap();
        assert_eq!(result.verdict, Verdict::Pass);
        assert_eq!(
            result.output.as_deref(),
            Some(format!("a{line_break}\u{3000}b").as_str())
        );
        assert_eq!(
            result
                .repairs
                .iter()
                .map(|edit| edit.source.clone())
                .collect::<Vec<_>>(),
            [1..6, input.len() - 1..input.len()]
        );
    }
    let input = "    code\n \n\u{3000}paragraph";
    assert_eq!(
        repair.apply(input, BUDGET).unwrap().output.as_deref(),
        Some("    code\n\n\u{3000}paragraph")
    );
    assert_eq!(
        reject.apply("a \u{0301}\n", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    let input = "\u{0600} \u{0301}\n";
    for profile in [reject, repair] {
        let result = profile.apply(input, BUDGET).unwrap();
        assert_eq!(result.verdict, Verdict::Pass);
        assert_eq!(result.output.as_deref(), Some(input));
        assert!(result.repairs.is_empty());
        assert!(
            result
                .scan
                .findings
                .iter()
                .all(|finding| finding.rule != Some(rule))
        );
    }
}

#[test]
fn line_end_repair_runs_after_paste_and_emoji_repairs_and_before_edge_trimming() {
    let rules = [
        Rule::Cr,
        Rule::PasteDebris,
        Rule::SpaceVariants,
        Rule::HyphenVariants,
        Rule::Emoji,
        Rule::LineEndWhitespace,
        Rule::OuterWhitespace,
    ];
    let profile = rules
        .into_iter()
        .rev()
        .fold(Profile::builder(), |builder, rule| builder.repair(rule))
        .build()
        .unwrap();
    let result = profile
        .apply(
            "\t\u{FEFF}55\u{2011}12\u{00A0}😀\r\n\u{3000}Start\u{3000}",
            BUDGET,
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("55-12\n\u{3000}Start"));
    assert!(
        result.repairs.iter().map(|edit| edit.rule).eq(rules[..6]
            .iter()
            .copied()
            .chain([Rule::LineEndWhitespace, Rule::OuterWhitespace]))
    );
}

#[test]
fn repeated_actions_and_overlapping_rules_are_sets() {
    let rules = &[Rule::Invisibles, Rule::BidiControls, Rule::Invisibles];
    let profile = Profile::builder()
        .reject(rules)
        .reject(Rule::BidiControls)
        .repair(Rule::NonNfc)
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    assert!(profile.rules().eq([
        (Rule::BidiControls, Action::Reject),
        (Rule::Invisibles, Action::Reject),
        (Rule::NonNfc, Action::Repair),
    ]));
    let result = profile.apply("\u{2067}", BUDGET).unwrap();
    assert_eq!(
        refusal_report(&result),
        check_refusal(Rule::BidiControls, 0..3, scalar_kind('\u{2067}'))
    );
    assert!(
        result
            .scan
            .findings
            .iter()
            .filter_map(|finding| finding.rule)
            .eq([Rule::BidiControls, Rule::Invisibles])
    );

    let result = Profile::builder()
        .reject(&[
            Rule::LineBreaks,
            Rule::Cr,
            Rule::Controls,
            Rule::ControlsExceptTabLf,
        ])
        .build()
        .unwrap()
        .apply("\r", BUDGET)
        .unwrap();
    assert_eq!(
        refusal_report(&result),
        check_refusal(Rule::Controls, 0..1, scalar_kind('\r'))
    );
    assert!(
        result
            .scan
            .findings
            .iter()
            .filter_map(|finding| finding.rule)
            .eq([
                Rule::Controls,
                Rule::ControlsExceptTabLf,
                Rule::Cr,
                Rule::LineBreaks,
            ])
    );
}

#[test]
fn build_errors_are_independent_of_call_order() {
    for rule in Rule::ALL {
        let builder = Profile::builder();
        if rule.repairable() {
            for conflicting in [
                builder.clone().repair(rule).reject(rule),
                builder.reject(rule).repair(rule),
            ] {
                assert_eq!(
                    conflicting.build().unwrap_err(),
                    BuildError::ConflictingActions(rule)
                );
            }
        } else {
            assert_eq!(
                builder.repair(rule).build().unwrap_err(),
                BuildError::NoRepair(rule)
            );
        }
    }
    for builder in [
        Profile::builder()
            .limit(Unit::Bytes, 1)
            .limit(Unit::Bytes, 2),
        Profile::builder()
            .destination("bluesky")
            .limit(Unit::Bytes, 1),
        Profile::builder()
            .limit(Unit::Bytes, 1)
            .destination("bluesky"),
    ] {
        assert_eq!(
            builder.build().unwrap_err(),
            BuildError::DuplicateLimit(Unit::Bytes)
        );
    }
    for builder in [
        Profile::builder().destination("x").reject(Rule::NonNfc),
        Profile::builder().reject(Rule::NonNfc).destination("x"),
        Profile::named("x")
            .unwrap()
            .into_builder()
            .reject(Rule::NonNfc),
    ] {
        assert_eq!(
            builder.build().unwrap_err(),
            BuildError::ConflictingActions(Rule::NonNfc)
        );
    }
    for builder in [
        Profile::builder().destination("unknown"),
        Profile::builder()
            .destination("x")
            .destination("github-comment"),
        Profile::builder()
            .destination("github-comment")
            .destination("x"),
        Profile::builder().destination("unknown").destination("x"),
        Profile::builder().destination("x").destination("unknown"),
        Profile::builder().destination("x").destination("x"),
        Profile::named("x").unwrap().into_builder().destination("x"),
    ] {
        assert_eq!(builder.build().unwrap_err(), BuildError::UnknownId);
    }
}

fn scalar_kind(scalar: char) -> Kind {
    Kind::Scalar {
        scalar,
        classes: Classes::of(scalar),
    }
}

fn check_refusal(
    rule: Rule,
    source: std::ops::Range<usize>,
    kind: Kind,
) -> (Verdict, Option<std::ops::Range<usize>>) {
    (
        Verdict::Refuse(Refusal::Rule {
            rule,
            text: SourceText::Input,
            kind,
        }),
        Some(source),
    )
}

fn refusal_report(result: &ProfileResult<'_>) -> (Verdict, Option<std::ops::Range<usize>>) {
    (result.verdict.clone(), result.refusal_source.clone())
}

#[test]
fn scalar_rules_report_distinct_findings() {
    let check = |rule, text| {
        refusal_report(
            &Profile::builder()
                .reject(rule)
                .build()
                .unwrap()
                .apply(
                    text,
                    Budget {
                        findings: 0,
                        ..BUDGET
                    },
                )
                .unwrap(),
        )
    };
    assert_eq!(check(Rule::BidiControls, "שלום سلام"), (Verdict::Pass, None));
    assert_eq!(
        check(Rule::BidiControls, "é\u{2067}سلام"),
        check_refusal(Rule::BidiControls, 2..5, scalar_kind('\u{2067}')),
    );
    assert_eq!(
        check(Rule::ControlsExceptTabLf, "\té\n\r\n"),
        (Verdict::Pass, None)
    );
    for (rule, text, span, scalar) in [
        (Rule::ControlsExceptTabLf, "é\r", 2..3, '\r'),
        (Rule::ControlsExceptTabLf, "é\rX\n", 2..3, '\r'),
        (Rule::ControlsExceptTabLf, "é\u{0085}", 2..4, '\u{0085}'),
        (Rule::Controls, "é\0", 2..3, '\0'),
        (Rule::Controls, "é\x03", 2..3, '\x03'),
        (Rule::Controls, "é\x1B[31m", 2..3, '\x1B'),
        (Rule::Controls, "é\x7f", 2..3, '\x7f'),
        (Rule::Controls, "é\r\n", 2..3, '\r'),
        (Rule::Controls, "\t", 0..1, '\t'),
        (Rule::Controls, "\n", 0..1, '\n'),
    ] {
        assert_eq!(
            check(rule, text),
            check_refusal(rule, span, scalar_kind(scalar))
        );
    }
    for (text, scalar, class, rule, other) in [
        (
            "é\u{E000}",
            '\u{E000}',
            Class::PrivateUse,
            Rule::PrivateUse,
            Rule::Unassigned,
        ),
        (
            "é\u{0378}",
            '\u{0378}',
            Class::Unassigned,
            Rule::Unassigned,
            Rule::PrivateUse,
        ),
        (
            "é\u{FDD0}",
            '\u{FDD0}',
            Class::Noncharacter,
            Rule::Unassigned,
            Rule::PrivateUse,
        ),
        (
            "é\u{10FFFF}",
            '\u{10FFFF}',
            Class::Noncharacter,
            Rule::Unassigned,
            Rule::PrivateUse,
        ),
    ] {
        let classes = Classes::of(scalar);
        assert!(classes.contains(class));
        assert_eq!(
            check(rule, text),
            check_refusal(rule, 2..text.len(), Kind::Scalar { scalar, classes }),
        );
        assert_eq!(check(other, text), (Verdict::Pass, None));
    }
    for rule in [Rule::PrivateUse, Rule::Unassigned] {
        assert_eq!(check(rule, "שלום سلام\u{FFFD}"), (Verdict::Pass, None));
    }
}

#[test]
fn text_controls_do_not_charge_for_lookahead_past_a_cr_at_the_input_boundary() {
    let rule = Rule::ControlsExceptTabLf;
    let profile = Profile::builder().reject(rule).build().unwrap();
    let budget = Budget { work: 2, ..BUDGET };
    let lone_cr = profile.apply("\r", budget).unwrap();
    assert_eq!(
        refusal_report(&lone_cr),
        check_refusal(rule, 0..1, scalar_kind('\r'))
    );
    assert_eq!(lone_cr.scan.findings.first().unwrap().rule, Some(rule));

    let prefix = profile
        .apply(
            "\r\n",
            Budget {
                input_bytes: 1,
                ..budget
            },
        )
        .unwrap();
    assert_eq!(prefix.verdict, Verdict::Incomplete(Resource::InputBytes));
    assert_eq!(
        prefix.scan.findings,
        [Finding {
            text: SourceText::Input,
            source: 0..1,
            kind: scalar_kind('\r'),
            rule: None,
        }]
    );
}

#[test]
fn styled_alphanumerics_report_the_original_scalar_and_decomposition_tag() {
    let rule = Rule::StyledAlphanumerics;
    let profile = Profile::builder().reject(rule).build().unwrap();
    assert_eq!(
        profile.apply("ª º ™ ℹ Ĳ ﬁ Ａ", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    for (text, scalar, tag) in [
        ("𝐀", '𝐀', DecompositionTag::Font),
        ("①", '①', DecompositionTag::Circle),
        ("²", '²', DecompositionTag::Super),
        ("₀", '₀', DecompositionTag::Sub),
        ("㊩", '㊩', DecompositionTag::Circle),
        ("㎞", '㎞', DecompositionTag::Square),
    ] {
        let draft = format!("é{text}");
        let result = profile
            .apply(
                draft.as_str(),
                Budget {
                    findings: 0,
                    ..BUDGET
                },
            )
            .unwrap();
        assert_eq!(
            refusal_report(&result),
            check_refusal(
                rule,
                2..draft.len(),
                Kind::StyledCompatibility { scalar, tag }
            )
        );
    }
}

#[test]
fn styled_alphanumerics_are_checked_after_emoji_removal() {
    let rule = Rule::StyledAlphanumerics;
    let profile = Profile::builder()
        .repair(Rule::Emoji)
        .reject(rule)
        .build()
        .unwrap();
    let result = profile.apply("Ⓜ\u{FE0F}", BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some(""));

    let result = profile.apply("Ⓜ\u{FE0F}𝐀", BUDGET).unwrap();
    assert_eq!(result.refused_candidate.as_deref(), Some("𝐀"));
    assert_eq!(
        refusal_report(&result),
        check_refusal(
            rule,
            6..10,
            Kind::StyledCompatibility {
                scalar: '𝐀',
                tag: DecompositionTag::Font,
            },
        )
    );
}

#[test]
fn the_guard_maps_a_refusal_after_emoji_removal_and_before_nfc() {
    let rule = Rule::StyledAlphanumerics;
    let result = Profile::builder()
        .repair(Rule::Emoji)
        .repair(Rule::NonNfc)
        .reject(rule)
        .build()
        .unwrap()
        .apply("Ⓜ\u{FE0F}e\u{0301}𝐀", BUDGET)
        .unwrap();

    assert!(result.refused_candidate.is_none());
    assert!(
        !result
            .repairs
            .iter()
            .any(|repair| repair.rule == Rule::NonNfc)
    );
    assert_eq!(
        refusal_report(&result),
        check_refusal(
            rule,
            9..13,
            Kind::StyledCompatibility {
                scalar: '𝐀',
                tag: DecompositionTag::Font,
            },
        )
    );
}

#[test]
fn only_listed_emoji_and_contextj_explain_invisible_scalars() {
    let rule = Rule::Invisibles;
    let profile = Profile::builder().reject(rule).build().unwrap();
    let flag = "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
    for draft in [
        flag,
        "☺\u{FE0E}",
        "☺\u{FE0F}",
        "👩\u{200D}🔬",
        "می\u{200C}خواهم",
        "ب\u{064E}\u{200C}\u{0650}ا",
        "क्\u{200D}ष",
        "क्\u{200C}ष",
        "\u{094D}\u{200D}",
    ] {
        assert_eq!(
            profile.apply(draft, BUDGET).unwrap().verdict,
            Verdict::Pass,
            "{draft:?}"
        );
    }
    for (draft, expected) in [
        (
            "a\u{200C}b",
            check_refusal(rule, 1..4, scalar_kind('\u{200C}')),
        ),
        (
            "ب\u{200C}\u{0650}",
            check_refusal(rule, 2..5, scalar_kind('\u{200C}')),
        ),
        (
            "ا\u{200C}ب",
            check_refusal(rule, 2..5, scalar_kind('\u{200C}')),
        ),
        (
            "ب\u{200C}\u{0640}ب",
            check_refusal(rule, 2..5, scalar_kind('\u{200C}')),
        ),
        (
            "ब्\u{0301}\u{200D}",
            check_refusal(rule, 8..11, scalar_kind('\u{200D}')),
        ),
        (
            "\u{16D6B}\u{200D}",
            check_refusal(rule, 4..7, scalar_kind('\u{200D}')),
        ),
        (
            "\u{FE0F}",
            check_refusal(rule, 0..3, scalar_kind('\u{FE0F}')),
        ),
        (
            "A\u{FE0E}",
            check_refusal(rule, 1..4, scalar_kind('\u{FE0E}')),
        ),
        (
            "☺\u{FE0E}\u{0301}",
            check_refusal(rule, 3..6, scalar_kind('\u{FE0E}')),
        ),
        (
            "👩\u{200D}🍏",
            check_refusal(rule, 4..7, scalar_kind('\u{200D}')),
        ),
        (
            "👩\u{200D}🔬\u{0301}",
            check_refusal(rule, 4..7, scalar_kind('\u{200D}')),
        ),
        (
            "\u{0600}1",
            check_refusal(rule, 0..2, scalar_kind('\u{0600}')),
        ),
        (
            "\u{3164}",
            check_refusal(rule, 0..3, scalar_kind('\u{3164}')),
        ),
        (
            "\u{206A}",
            check_refusal(rule, 0..3, scalar_kind('\u{206A}')),
        ),
        (
            "\u{E0001}\u{E006A}\u{E0061}",
            check_refusal(rule, 0..4, scalar_kind('\u{E0001}')),
        ),
        (
            "\u{E007F}",
            check_refusal(rule, 0..4, scalar_kind('\u{E007F}')),
        ),
        (
            &flag[..flag.len() - 4],
            check_refusal(rule, 4..24, Kind::TagPayload),
        ),
        (
            "🏴\u{E007A}\u{E007A}\u{E007F}",
            check_refusal(rule, 4..12, Kind::TagPayload),
        ),
    ] {
        let result = profile
            .apply(
                draft,
                Budget {
                    findings: 0,
                    ..BUDGET
                },
            )
            .unwrap();
        assert_eq!(refusal_report(&result), expected, "{draft:?}");
        assert!(result.scan.findings.is_empty());
    }
}

#[test]
fn unicode_checks_follow_table_precedence_and_check_changed_context() {
    let rule = Rule::Invisibles;
    let budget = Budget {
        findings: 0,
        ..BUDGET
    };
    let profile = Profile::builder()
        .reject(Rule::ControlsExceptTabLf)
        .reject(&[Rule::PrivateUse, Rule::Unassigned])
        .reject(rule)
        .repair(Rule::Cr)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let result = profile
        .apply("é\r\n😀a\u{200C}b\u{0085}\u{E000}", budget)
        .unwrap();
    assert_eq!(
        result.refused_candidate.as_deref(),
        Some("é\na\u{200C}b\u{0085}\u{E000}")
    );
    assert_eq!(
        refusal_report(&result),
        check_refusal(rule, 9..12, scalar_kind('\u{200C}'))
    );

    let result = profile.apply("ب\u{200C}\u{064E}😀خ\r😀\n", budget).unwrap();
    assert_eq!(result.output.as_deref(), Some("ب\u{200C}\u{064E}خ\n\n"));
    assert_eq!(result.verdict, Verdict::Pass);

    let after_deletion = Profile::builder()
        .reject(Rule::ControlsExceptTabLf)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let result = after_deletion.apply("\r😀\n", budget).unwrap();
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::RepairConflict {
            rule: Rule::Emoji,
            cause: RepairConflictCause::ChangesGraphemeSegmentation,
            text: SourceText::Input,
        })
    );
    assert_eq!(result.repair_conflict_sources, vec![0..1, 5..6]);
    assert!(result.refused_candidate.is_none());

    let profile = Profile::builder()
        .reject(Rule::StyledAlphanumerics)
        .reject(&[Rule::PrivateUse, Rule::Unassigned])
        .reject(Rule::Controls)
        .build()
        .unwrap();
    assert_eq!(
        refusal_report(&profile.apply("\u{0378}𝐀\t", budget).unwrap()),
        check_refusal(Rule::Controls, 6..7, scalar_kind('\t'))
    );
}

#[test]
fn nfc_can_create_or_remove_an_invisibles_match() {
    let rule = Rule::Invisibles;
    let builder = Profile::builder().reject(rule);
    let check = builder.clone().build().unwrap();
    let profile = builder.repair(Rule::NonNfc).build().unwrap();
    let nfc = Profile::builder().repair(Rule::NonNfc).build().unwrap();
    for (created, draft, normalized, source) in [
        (
            true,
            "क\u{0301}\u{094D}\u{200D}ष",
            "क\u{094D}\u{0301}\u{200D}ष",
            8..11,
        ),
        (
            false,
            "a\u{094D}\u{0301}\u{200D}",
            "á\u{094D}\u{200D}",
            6..9,
        ),
    ] {
        assert_eq!(
            nfc.apply(draft, BUDGET).unwrap().output.as_deref(),
            Some(normalized)
        );
        assert_eq!(
            check.apply(draft, BUDGET).unwrap().verdict == Verdict::Pass,
            created
        );
        assert_eq!(
            check.apply(normalized, BUDGET).unwrap().verdict == Verdict::Pass,
            !created
        );
        let result = profile
            .apply(
                draft,
                Budget {
                    findings: 0,
                    ..BUDGET
                },
            )
            .unwrap();
        assert_eq!(
            refusal_report(&result),
            check_refusal(rule, source, scalar_kind('\u{200D}'))
        );
        assert!(result.output.is_none());
        assert_eq!(
            result.refused_candidate.as_deref(),
            created.then_some(normalized)
        );
        assert_eq!(result.repairs.is_empty(), !created);
    }

    let result = profile
        .into_builder()
        .reject(Rule::LineBreaks)
        .build()
        .unwrap()
        .apply("क\u{0301}\u{094D}\u{200D}\n", BUDGET)
        .unwrap();
    assert_eq!(
        refusal_report(&result),
        check_refusal(Rule::LineBreaks, 11..12, Kind::HardBreak { scalar: '\n' })
    );
    assert!(result.repairs.is_empty());
}

#[test]
fn unicode_checks_wait_for_context_and_complete_utf8_within_budgets() {
    // Soft hyphen closes the joiner's cluster and is transparent for joining.
    let result = Profile::builder()
        .reject(Rule::Invisibles)
        .build()
        .unwrap()
        .apply(
            "ب\u{200C}\u{00AD}ا",
            Budget {
                input_bytes: 7,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Incomplete(Resource::InputBytes));
    assert!(
        !result
            .scan
            .findings
            .iter()
            .any(|finding| { finding.rule.is_some() && finding.source == (2..5) })
    );

    for (rule, input) in [
        (Rule::ControlsExceptTabLf, "é\r\nβ"),
        (Rule::Invisibles, "☺\u{FE0E}"),
        (Rule::Invisibles, "क्\u{200D}"),
        (Rule::Invisibles, "ب\u{064E}\u{200C}\u{0650}ا"),
        (
            Rule::Invisibles,
            "🏴\u{E0075}\u{E0073}\u{E0063}\u{E0061}\u{E007F}",
        ),
        (Rule::Invisibles, "é\u{200C}a"),
    ] {
        let profile = Profile::builder().reject(rule).build().unwrap();
        let expected = profile.apply(input, BUDGET).unwrap();
        for cut in 0..input.len() {
            let result = profile
                .apply(
                    input,
                    Budget {
                        input_bytes: cut,
                        ..BUDGET
                    },
                )
                .unwrap();
            assert_eq!(
                result.verdict,
                Verdict::Incomplete(Resource::InputBytes),
                "{input:?} {cut}"
            );
            assert!(result.output.is_none());
            assert!(input.is_char_boundary(result.scan.scanned.end));
            if expected.verdict == Verdict::Pass {
                assert!(
                    result
                        .scan
                        .findings
                        .iter()
                        .all(|finding| finding.rule.is_none())
                );
            }
        }
        let mut complete = false;
        for work in 0..=(input.len() * 8) {
            let result = profile.apply(input, Budget { work, ..BUDGET }).unwrap();
            if result.verdict == expected.verdict {
                assert!(work > input.len());
                complete = true;
                break;
            }
            assert_eq!(
                result.verdict,
                Verdict::Incomplete(Resource::Work),
                "{input:?} {work}"
            );
            assert!(result.output.is_none());
        }
        assert!(complete, "{input:?}");
    }
}

#[test]
fn edits_run_in_fixed_order_and_report_original_coordinates() {
    let profile = Profile::builder()
        .repair(Rule::NonNfc)
        .repair(Rule::Emoji)
        .repair(Rule::Cr)
        .build()
        .unwrap();
    // The NFC segment spans the gap without joining grapheme clusters.
    let input = "\r\nx😀\u{2126}\u{0958}";
    let mut buffer = String::with_capacity(128);
    let allocation = buffer.as_ptr();
    let result = profile.apply_to(input, &mut buffer, BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("\nxΩ\u{0915}\u{093C}"));
    assert!(matches!(result.output, Some(Cow::Borrowed(text)) if text.as_ptr() == allocation));
    assert_eq!(
        result.repairs,
        [
            Repair {
                text: SourceText::Input,
                rule: Rule::Cr,
                source: 0..2
            },
            Repair {
                text: SourceText::Input,
                rule: Rule::Emoji,
                source: 3..7
            },
            Repair {
                text: SourceText::Input,
                rule: Rule::NonNfc,
                source: 2..13
            },
        ]
    );

    let unchanged = "plain";
    let result = profile.apply_to(unchanged, &mut buffer, BUDGET).unwrap();
    assert!(
        matches!(result.output, Some(Cow::Borrowed(text)) if text.as_ptr() == unchanged.as_ptr())
    );

    let result = profile.apply("a\r\n", BUDGET).unwrap();
    assert!(matches!(result.output, Some(Cow::Owned(text)) if text == "a\n"));
}

#[test]
fn findings_after_crlf_repair_keep_original_coordinates() {
    let input = "a\r\nb  c";
    let result = Profile::builder()
        .repair(Rule::Cr)
        .reject(Rule::RepeatedSpaces)
        .build()
        .unwrap()
        .apply(input, BUDGET)
        .unwrap();
    assert_eq!(result.refused_candidate.as_deref(), Some("a\nb  c"));
    assert_eq!(
        result.repairs,
        [Repair {
            text: SourceText::Input,
            rule: Rule::Cr,
            source: 1..3,
        }]
    );
    assert!(result.scan.findings.contains(&Finding {
        text: SourceText::Input,
        source: 4..6,
        kind: Kind::RepeatedSpaces,
        rule: Some(Rule::RepeatedSpaces),
    }));
}

#[test]
fn independent_checks_refuse_before_editing_and_dependent_checks_see_output() {
    let profile = Profile::builder()
        .reject(Rule::LineBreaks)
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    let result = profile
        .apply(
            "\r😀",
            Budget {
                output_bytes: 0,
                findings: 0,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::LineBreaks,
            text: SourceText::Input,
            kind: Kind::Cr
        })
    );
    assert_eq!(result.refusal_source, Some(0..1));
    assert!(result.refused_candidate.is_none());
    assert!(result.repairs.is_empty());

    let profile = Profile::builder()
        .reject(Rule::NonNfc)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let input = "x😀\u{2126}";
    let result = profile.apply(input, BUDGET).unwrap();
    let finding = Finding {
        text: SourceText::Input,
        source: 0..input.len(),
        kind: Kind::NonNfc,
        rule: Some(Rule::NonNfc),
    };
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::Rule {
            rule: Rule::NonNfc,
            text: finding.text,
            kind: finding.kind,
        })
    );
    assert_eq!(result.refusal_source, Some(finding.source.clone()));
    assert_eq!(result.refused_candidate.as_deref(), Some("x\u{2126}"));
    assert!(result.scan.findings.contains(&finding));

    let profile = Profile::builder()
        .repair(Rule::Cr)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let result = profile.apply("\r\n😀\u{0301}", BUDGET).unwrap();
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::RepairConflict {
            rule: Rule::Emoji,
            cause: RepairConflictCause::SplitsGrapheme,
            text: SourceText::Input,
        })
    );
    assert_eq!(result.repair_conflict_sources, vec![2..8]);
}

#[test]
fn check_refusal_precedence_is_independent_of_edits_and_findings_cap() {
    let draft = "\re\u{0301}";
    let builder = Profile::builder().reject(Rule::Cr).reject(Rule::NonNfc);
    let expected = Verdict::Refuse(Refusal::Rule {
        rule: Rule::NonNfc,
        text: SourceText::Input,
        kind: Kind::NonNfc,
    });
    for profile in [
        builder.clone().build().unwrap(),
        builder.repair(Rule::Emoji).build().unwrap(),
    ] {
        for findings in [0, 1, 100] {
            let result = profile.apply(draft, Budget { findings, ..BUDGET }).unwrap();
            assert_eq!(result.verdict, expected);
            assert_eq!(result.refusal_source, Some(1..draft.len()));
        }
    }
}

#[test]
fn guard_refusal_decides_at_exact_work_with_or_without_nfc() {
    let builder = Profile::builder()
        .repair(Rule::Cr)
        .reject(Rule::ControlsExceptTabLf);
    let expected = check_refusal(Rule::ControlsExceptTabLf, 1..2, scalar_kind('\0'));
    for (builder, work) in [(builder.clone(), 12), (builder.repair(Rule::Emoji), 20)] {
        for (builder, nfc) in [
            (builder.clone(), false),
            (builder.repair(Rule::NonNfc), true),
        ] {
            let profile = builder.build().unwrap();
            let budget = Budget {
                work,
                findings: 0,
                ..BUDGET
            };
            let mut buffer = String::from("scratch");
            let result = profile.apply_to("\r\0", &mut buffer, budget).unwrap();
            assert_eq!(refusal_report(&result), expected);
            assert!(result.output.is_none());
            assert_eq!(
                result.refused_candidate.as_deref(),
                (!nfc).then_some("\n\0")
            );
            let short = profile
                .apply(
                    "\r\0",
                    Budget {
                        work: work - 2,
                        ..budget
                    },
                )
                .unwrap();
            assert_eq!(short.verdict, result.verdict);
            assert_eq!(short.refusal_source, None);
            assert_eq!(
                profile
                    .apply(
                        "\r\0",
                        Budget {
                            work: work - 3,
                            ..budget
                        }
                    )
                    .unwrap()
                    .verdict,
                Verdict::Incomplete(Resource::Work)
            );
        }
    }
}

#[test]
fn guard_refusal_precedes_the_output_cap_with_or_without_nfc() {
    let builder = Profile::builder()
        .repair(Rule::Cr)
        .reject(Rule::ControlsExceptTabLf);
    let expected = check_refusal(Rule::ControlsExceptTabLf, 0..1, scalar_kind('\0'));
    for builder in [builder.clone(), builder.repair(Rule::NonNfc)] {
        let profile = builder.build().unwrap();
        let budget = Budget {
            output_bytes: 0,
            ..BUDGET
        };
        let result = profile.apply("\0", budget).unwrap();
        assert_eq!(refusal_report(&result), expected);
        assert!(result.refused_candidate.is_none());
        assert!(result.counts.is_none());

        let result = profile.apply("a", budget).unwrap();
        assert_eq!(result.verdict, Verdict::Incomplete(Resource::OutputBytes));
        assert!(result.output.is_none());
    }
}

#[test]
fn check_refusals_describe_the_candidate_after_successful_repairs() {
    let assert_refusal =
        |builder: text_policy::ProfileBuilder, draft, candidate, rule, source, kind| {
            let result = builder
                .build()
                .unwrap()
                .apply(
                    draft,
                    Budget {
                        findings: 0,
                        ..BUDGET
                    },
                )
                .unwrap();
            assert!(result.output.is_none());
            assert_eq!(result.refused_candidate.as_deref(), candidate);
            assert_eq!(result.refusal_source, Some(source));
            assert_eq!(
                result.verdict,
                Verdict::Refuse(Refusal::Rule {
                    rule,
                    text: SourceText::Input,
                    kind,
                })
            );
        };

    let nfc = Profile::builder().reject(Rule::NonNfc).repair(Rule::Cr);
    for builder in [nfc.clone(), nfc.repair(Rule::Emoji)] {
        assert_refusal(
            builder,
            "\r\n\u{0340}",
            Some("\n\u{0340}"),
            Rule::NonNfc,
            0..4,
            Kind::NonNfc,
        );
    }

    for rule in [Rule::Cr, Rule::LineBreaks] {
        let lines = Profile::builder().reject(rule).repair(Rule::Emoji);
        for builder in [lines.clone(), lines.reject(Rule::NonNfc)] {
            assert_refusal(builder.clone(), "\r😀x", Some("\rx"), rule, 0..1, Kind::Cr);
        }
    }
}

#[test]
fn deletion_conflicts_decide_before_rejected_rules() {
    for rule in [Rule::Cr, Rule::LineBreaks, Rule::BidiControls] {
        let profile = Profile::builder()
            .reject(rule)
            .repair(Rule::Emoji)
            .build()
            .unwrap();
        for (draft, cause, sources) in [
            (
                "\u{202e}\r😀\n",
                RepairConflictCause::ChangesGraphemeSegmentation,
                vec![3..4, 8..9],
            ),
            (
                "\u{202e}\r😀\u{0301}",
                RepairConflictCause::SplitsGrapheme,
                vec![4..10],
            ),
        ] {
            let result = profile.apply(draft, BUDGET).unwrap();
            assert_eq!(
                result.verdict,
                Verdict::Refuse(Refusal::RepairConflict {
                    rule: Rule::Emoji,
                    cause,
                    text: SourceText::Input,
                })
            );
            assert_eq!(result.repair_conflict_sources, sources);
            assert!(result.refused_candidate.is_none());
        }
    }
}

#[test]
fn limit_only_profile_reuses_validated_text_and_source_counts() {
    for draft in ["", "a", "é", "😀"] {
        let profile = Profile::builder()
            .limit(Unit::Bytes, draft.len())
            .build()
            .unwrap();
        for input in [
            ProfileInput::from(draft),
            ProfileInput::from(draft.as_bytes()),
        ] {
            let result = profile
                .apply(
                    input,
                    Budget {
                        work: draft.len(),
                        ..BUDGET
                    },
                )
                .unwrap();
            assert_eq!(result.verdict, Verdict::Pass);
            assert_eq!(result.counts, result.scan.counts);
            assert!(
                matches!(result.output, Some(Cow::Borrowed(text)) if text.as_ptr() == draft.as_ptr())
            );
        }
    }
}

#[test]
fn counts_and_limits_apply_to_output_and_use_complete_boundaries() {
    let profile = Profile::builder()
        .repair(Rule::Cr)
        .limit(Unit::Bytes, 7)
        .limit(Unit::Scalars, 2)
        .limit(Unit::Utf16Units, 4)
        .limit(Unit::Graphemes, 2)
        .build()
        .unwrap();
    let result = profile.apply("a\r\n😀e\u{0301}", BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(result.unicode_version, UNICODE_VERSION);
    assert_eq!(result.refused_candidate.as_deref(), Some("a\n😀e\u{0301}"));
    let counts = result.counts.unwrap();
    assert_eq!(
        (
            counts.bytes,
            counts.scalars,
            counts.utf16_units,
            counts.graphemes
        ),
        (9, 5, 6, 4)
    );
    let expected = [
        (Unit::Bytes, 7, 2, 7),
        (Unit::Scalars, 2, 3, 2),
        (Unit::Utf16Units, 4, 2, 6),
        (Unit::Graphemes, 2, 2, 2),
    ]
    .map(|(unit, max, over_by, last_boundary)| LimitExceeded {
        length: Length::Unit(unit),
        max,
        over_by,
        last_boundary,
    });
    assert_eq!(result.exceeded_limits, expected);

    let profile = Profile::builder()
        .limit(Unit::Graphemes, 1)
        .limit(Unit::Bytes, 4)
        .build()
        .unwrap();
    let result = profile.apply("e\u{301}😀", BUDGET).unwrap();
    assert_eq!(
        result
            .exceeded_limits
            .iter()
            .map(|limit| limit.last_boundary)
            .collect::<Vec<_>>(),
        [3, 3]
    );
    assert_eq!(
        profile.apply("e\u{301}", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
}

#[test]
fn dated_presets_preserve_assurance_values_and_report_limits() {
    assert_eq!(DestinationAssurance::PublishedSpec as u8, 0);
    assert_eq!(DestinationAssurance::PinnedReferenceImplementation as u8, 1);
    assert_eq!(DestinationAssurance::AuthoritativeApi as u8, 2);
    assert_eq!(DestinationAssurance::Empirical as u8, 3);

    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/parseTweet.js#L59-L69
    let x = Profile::named("x-post@2026-12").unwrap();
    assert_eq!(
        x.apply("", BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::EmptyXPost)
    );
    for (draft, source) in [
        ("e\u{301}\u{FEFF}", 3..6),
        ("\u{FEFF}\u{0340}", 0..3),
        ("e\u{301}\u{FEFF}\u{0340}", 3..6),
    ] {
        let invalid = x
            .apply(
                draft,
                Budget {
                    findings: 0,
                    ..BUDGET
                },
            )
            .unwrap();
        assert_eq!(
            invalid.verdict,
            Verdict::Refuse(Refusal::InvalidXCharacter { scalar: '\u{FEFF}' })
        );
        assert_eq!(invalid.refusal_source, Some(source));
    }
    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/config/v3.json
    let draft = format!("{}https://example.com", "a ".repeat(130));
    let result = x.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(
        result.exceeded_limits,
        [LimitExceeded {
            length: Length::XWeighted,
            max: 280,
            over_by: 3,
            last_boundary: 260,
        }]
    );

    // https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/feed/post.json
    let bluesky = Profile::named("bluesky-post@2026-12").unwrap();
    let family = "👨\u{200D}👩\u{200D}👧\u{200D}👦";
    for (text, unit, boundary) in [
        (family.repeat(121), Unit::Bytes, 3000),
        ("x".repeat(301), Unit::Graphemes, 300),
    ] {
        let result = bluesky.apply(text.as_str(), BUDGET).unwrap();
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        assert_eq!(result.exceeded_limits.len(), 1);
        let limit = result.exceeded_limits.first().unwrap();
        assert_eq!(
            (limit.length, limit.last_boundary),
            (Length::Unit(unit), boundary)
        );
        assert_eq!(
            bluesky
                .apply(&text[..limit.last_boundary], BUDGET)
                .unwrap()
                .verdict,
            Verdict::Pass
        );
        assert_eq!(
            bluesky
                .apply(
                    text.as_str(),
                    Budget {
                        input_bytes: boundary,
                        ..BUDGET
                    }
                )
                .unwrap()
                .verdict,
            Verdict::Incomplete(Resource::InputBytes)
        );
    }
}

#[test]
fn x_counts_the_reference_url_spans_and_rechecks_the_fitting_prefix() {
    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/extractUrlsWithIndices.js
    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/parseTweet.js
    let profile = Profile::named("x-post@2026-12").unwrap();
    for (draft, weight, boundary) in [
        (format!("éclair.fr {}", "0".repeat(256)), 281, Some(266)),
        (
            format!("{} https://t.co/a,foo.com", "0".repeat(248)),
            280,
            None,
        ),
        (format!("{} a.comx", "0".repeat(274)), 281, Some(278)),
        (format!("{} a.com中.com/t", "x".repeat(256)), 285, Some(257)),
        (
            format!("{} https://xn--中a.com", "0".repeat(260)),
            284,
            Some(261),
        ),
        (format!("{} https://a.com/Ȿ", "y".repeat(256)), 280, None),
        (
            format!("{} {}.comx", "x".repeat(252), "y".repeat(40)),
            298,
            Some(280),
        ),
        ("a.com😀.com/".into(), 30, None),
        ("a.com中.com:90/t?q=y".into(), 28, None),
        ("https://xn--中.com".into(), 18, None),
        ("https://a.com/(Ɀ)x".into(), 23, None),
        ("https://a.com/ᲀ".into(), 23, None),
        ("Ȿ.com/t".into(), 23, None),
        ("https://a.ϵλ".into(), 23, None),
    ] {
        let result = profile.apply(draft.as_str(), BUDGET).unwrap();
        assert_eq!(
            result.destination_length,
            Some((Length::XWeighted, weight)),
            "{draft:?}"
        );
        if let Some(boundary) = boundary {
            assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
            assert_eq!(result.exceeded_limits.len(), 1);
            let limit = result.exceeded_limits.first().unwrap();
            assert_eq!(limit.length, Length::XWeighted);
            assert_eq!(limit.last_boundary, boundary, "{draft:?}");
            assert_eq!(
                profile
                    .apply(draft.get(..boundary).unwrap(), BUDGET)
                    .unwrap()
                    .verdict,
                Verdict::Pass
            );
            if draft.ends_with("a.comx") {
                for end in 279..=280 {
                    let prefix = draft.get(..end).unwrap();
                    assert_eq!(
                        profile.apply(prefix, BUDGET).unwrap().verdict,
                        Verdict::Refuse(Refusal::Limits)
                    );
                }
            }
        } else {
            assert_eq!(result.verdict, Verdict::Pass);
        }
    }

    let draft = format!("{}\u{FEFF}", "a ".repeat(141));
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::InvalidXCharacter { scalar: '\u{FEFF}' })
    );
    assert_eq!(result.refusal_source, Some(282..285));
    assert_eq!(
        result.fitting_boundary(result.exceeded_limits.first().unwrap()),
        Some(280)
    );
}

#[test]
fn cutoffs_skip_empty_prefixes_and_leave_other_rules_to_submission_checks() {
    let x = Profile::named("x").unwrap();
    let draft = format!("\u{FEFF}{}", "a".repeat(280));
    let result = x.apply(draft.as_str(), BUDGET).unwrap();
    let limit = result.exceeded_limits.first().unwrap();
    assert_eq!(limit.length, Length::XWeighted);
    assert_eq!(result.fitting_boundary(limit), Some("\u{FEFF}".len() + 278));
    assert!(!result.fitting_boundary_unavailable(limit));

    let zulip = Profile::named("zulip-message").unwrap();
    let draft = format!("{}a", " ".repeat(10_000));
    let result = zulip.apply(draft.as_str(), BUDGET).unwrap();
    let limit = result.exceeded_limits.first().unwrap();
    assert_eq!(result.fitting_boundary(limit), None);

    let profile = x.into_builder().limit(Unit::Bytes, 1).build().unwrap();
    let result = profile.apply("é", BUDGET).unwrap();
    assert_eq!(
        result.fitting_boundary(result.exceeded_limits.first().unwrap()),
        None
    );
}

#[test]
fn bluesky_refuses_invalid_facet_ranges() {
    // https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/richtext/facet.json
    let preset = Profile::named("bluesky-post@2026-12").unwrap();
    let ranges = [0..4, 4..5];
    let input = ProfileInput::from("😀x").with_context(Context::BlueskyFacets(&ranges));
    let valid = preset.apply(input, BUDGET).unwrap();
    assert_eq!(valid.verdict, Verdict::Pass);
    assert_eq!(
        valid.output_context,
        Some(OutputContext::BlueskyFacets(Cow::Borrowed(&ranges)))
    );

    for (ranges, expected) in [
        (vec![1..2], FacetIssue::SplitsScalar),
        (vec![4..12], FacetIssue::OutOfBounds),
        (vec![4..4], FacetIssue::EmptyOrReversed),
        (vec![4..5, 0..5], FacetIssue::Overlap),
    ] {
        let input =
            ProfileInput::new("😀x".as_bytes()).with_context(Context::BlueskyFacets(&ranges));
        let result = preset
            .apply(
                input,
                Budget {
                    findings: 0,
                    ..BUDGET
                },
            )
            .unwrap();
        assert!(
            matches!(result.verdict, Verdict::Refuse(Refusal::BlueskyFacet { issue, .. }) if issue == expected)
        );
        assert!(
            Profile::named("x-post@2026-12")
                .unwrap()
                .apply(input, BUDGET)
                .is_err()
        );
    }
}
