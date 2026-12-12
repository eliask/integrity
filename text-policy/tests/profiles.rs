#![allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]

use std::borrow::Cow;

use text_policy::{
    AppliedEdit, Assurance, Budget, BuildError, Class, Classes, DecompositionTag, Edit,
    EditConflictCause, Effect, FacetIssue, Finding, Kind, Length, Limit, LimitExceeded, Policy,
    Profile, ProfileInput, Refusal, UNICODE_VERSION, Unit, Verdict,
};

const BUDGET: Budget = Budget {
    input_bytes: 131_072,
    work: 8_388_608,
    findings: 100,
    output_bytes: 131_072,
};

#[test]
fn rejects_duplicate_and_redundant_rules_regardless_of_order() {
    for profile in [
        Profile::builder()
            .check(Policy::HiddenContent)
            .check(Policy::HiddenContent),
        Profile::builder().edit(Edit::ToNfc).edit(Edit::ToNfc),
        Profile::builder()
            .limit(Unit::Bytes, 1)
            .limit(Unit::Bytes, 2),
        Profile::builder()
            .check(Policy::Lf)
            .check(Policy::SingleLine),
        Profile::builder()
            .check(Policy::SingleLine)
            .check(Policy::Lf),
        Profile::builder().edit(Edit::ToLf).check(Policy::Lf),
        Profile::builder()
            .check(Policy::SingleLine)
            .edit(Edit::ToLf),
        Profile::builder()
            .check(Policy::NoEmoji)
            .edit(Edit::RemoveEmoji),
        Profile::builder().edit(Edit::ToNfc).check(Policy::Nfc),
    ] {
        assert!(profile.build().is_err());
    }
    assert!(matches!(
        Profile::builder()
            .limit(Unit::Bytes, 1)
            .limit(Unit::Bytes, 2)
            .build(),
        Err(BuildError::DuplicateLimit(Unit::Bytes))
    ));
    for (implied, by) in [
        (Policy::HiddenContent, Policy::NoInvisible),
        (Policy::NoBidiControls, Policy::NoInvisible),
        (Policy::TextControls, Policy::NoControls),
        (Policy::Lf, Policy::NoControls),
    ] {
        for (first, second) in [(implied, by), (by, implied)] {
            assert_eq!(
                Profile::builder()
                    .check(first)
                    .check(second)
                    .build()
                    .unwrap_err(),
                BuildError::RedundantChecks { implied, by },
            );
        }
    }
    assert_eq!(
        Profile::builder()
            .check(Policy::NoControls)
            .edit(Edit::ToLf)
            .build()
            .unwrap_err(),
        BuildError::RedundantCheck {
            check: Policy::NoControls,
            edit: Edit::ToLf
        },
    );
    for (first, second) in [
        (Policy::NoInvisible, Policy::NoEmoji),
        (Policy::TextControls, Policy::Lf),
        (Policy::NoControls, Policy::SingleLine),
        (Policy::TextControls, Policy::SingleLine),
    ] {
        assert!(
            Profile::builder()
                .check(first)
                .check(second)
                .build()
                .is_ok()
        );
    }
}

fn scalar_kind(scalar: char) -> Kind {
    Kind::Scalar {
        scalar,
        classes: Classes::of(scalar),
    }
}

fn check_refusal(policy: Policy, source: std::ops::Range<usize>, kind: Kind) -> Verdict {
    Verdict::Refuse(Refusal::Check {
        policy,
        finding: Finding {
            source,
            kind,
            effect: Effect::Refusal,
        },
    })
}

#[test]
fn direction_controls_text_controls_and_assigned_text_have_distinct_findings() {
    let check = |policy, text| {
        Profile::builder()
            .check(policy)
            .build()
            .unwrap()
            .apply(
                text,
                Budget {
                    findings: 0,
                    ..BUDGET
                },
            )
            .unwrap()
            .verdict
    };
    assert_eq!(check(Policy::NoBidiControls, "שלום سلام"), Verdict::Pass);
    assert_eq!(
        check(Policy::NoBidiControls, "é\u{2067}سلام"),
        check_refusal(Policy::NoBidiControls, 2..5, scalar_kind('\u{2067}')),
    );
    assert_eq!(check(Policy::TextControls, "\té\n\r\n"), Verdict::Pass);
    for (policy, text, span, scalar) in [
        (Policy::TextControls, "é\r", 2..3, '\r'),
        (Policy::TextControls, "é\rX\n", 2..3, '\r'),
        (Policy::TextControls, "é\u{0085}", 2..4, '\u{0085}'),
        (Policy::NoControls, "é\r\n", 2..3, '\r'),
        (Policy::NoControls, "\t", 0..1, '\t'),
        (Policy::NoControls, "\n", 0..1, '\n'),
    ] {
        assert_eq!(
            check(policy, text),
            check_refusal(policy, span, scalar_kind(scalar))
        );
    }
    for (text, scalar, class) in [
        ("é\u{E000}", '\u{E000}', Class::PrivateUse),
        ("é\u{0378}", '\u{0378}', Class::Unassigned),
        ("é\u{FDD0}", '\u{FDD0}', Class::Noncharacter),
        ("é\u{10FFFF}", '\u{10FFFF}', Class::Noncharacter),
    ] {
        let classes = Classes::of(scalar);
        assert!(classes.contains(class));
        assert_eq!(
            check(Policy::AssignedText, text),
            check_refusal(
                Policy::AssignedText,
                2..text.len(),
                Kind::Scalar { scalar, classes }
            ),
        );
    }
    assert_eq!(
        check(Policy::AssignedText, "שלום سلام\u{FFFD}"),
        Verdict::Pass
    );
}

#[test]
fn text_controls_do_not_charge_for_lookahead_past_a_cr_at_the_input_boundary() {
    let policy = Policy::TextControls;
    let profile = Profile::builder().check(policy).build().unwrap();
    let budget = Budget { work: 2, ..BUDGET };
    let lone_cr = profile.apply("\r", budget).unwrap();
    assert_eq!(
        lone_cr.verdict,
        check_refusal(policy, 0..1, scalar_kind('\r'))
    );
    assert_eq!(
        lone_cr.scan.findings.first().unwrap().effect,
        Effect::Refusal
    );

    let prefix = profile
        .apply(
            "\r\n",
            Budget {
                input_bytes: 1,
                ..budget
            },
        )
        .unwrap();
    assert_eq!(prefix.verdict, Verdict::Incomplete(Limit::InputBytes));
    assert_eq!(
        prefix.scan.findings,
        [Finding {
            source: 0..1,
            kind: scalar_kind('\r'),
            effect: Effect::Observation,
        }]
    );
}

#[test]
fn styled_alphanumerics_report_the_original_scalar_and_decomposition_tag() {
    let policy = Policy::NoStyledAlphanumerics;
    let profile = Profile::builder().check(policy).build().unwrap();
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
            result.verdict,
            check_refusal(
                policy,
                2..draft.len(),
                Kind::StyledCompatibility { scalar, tag }
            )
        );
    }
}

#[test]
fn styled_alphanumerics_are_checked_after_emoji_removal() {
    let policy = Policy::NoStyledAlphanumerics;
    let profile = Profile::builder()
        .edit(Edit::RemoveEmoji)
        .check(policy)
        .build()
        .unwrap();
    let result = profile.apply("Ⓜ\u{FE0F}", BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some(""));

    let result = profile.apply("Ⓜ\u{FE0F}𝐀", BUDGET).unwrap();
    assert_eq!(result.output.as_deref(), Some("𝐀"));
    assert_eq!(
        result.verdict,
        check_refusal(
            policy,
            6..10,
            Kind::StyledCompatibility {
                scalar: '𝐀',
                tag: DecompositionTag::Font,
            },
        )
    );
}

#[test]
fn styled_alphanumerics_keep_their_source_range_after_emoji_removal_and_nfc() {
    let policy = Policy::NoStyledAlphanumerics;
    let result = Profile::builder()
        .edit(Edit::RemoveEmoji)
        .edit(Edit::ToNfc)
        .check(policy)
        .build()
        .unwrap()
        .apply("Ⓜ\u{FE0F}e\u{0301}𝐀", BUDGET)
        .unwrap();

    assert_eq!(result.output.as_deref(), Some("é𝐀"));
    assert_eq!(
        result.verdict,
        check_refusal(
            policy,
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
    let policy = Policy::NoInvisible;
    let profile = Profile::builder().check(policy).build().unwrap();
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
            check_refusal(policy, 1..4, scalar_kind('\u{200C}')),
        ),
        (
            "ب\u{200C}\u{0650}",
            check_refusal(policy, 2..5, scalar_kind('\u{200C}')),
        ),
        (
            "ا\u{200C}ب",
            check_refusal(policy, 2..5, scalar_kind('\u{200C}')),
        ),
        (
            "ب\u{200C}\u{0640}ب",
            check_refusal(policy, 2..5, scalar_kind('\u{200C}')),
        ),
        (
            "ब्\u{0301}\u{200D}",
            check_refusal(policy, 8..11, scalar_kind('\u{200D}')),
        ),
        (
            "\u{16D6B}\u{200D}",
            check_refusal(policy, 4..7, scalar_kind('\u{200D}')),
        ),
        (
            "\u{FE0F}",
            check_refusal(policy, 0..3, scalar_kind('\u{FE0F}')),
        ),
        (
            "A\u{FE0E}",
            check_refusal(policy, 1..4, scalar_kind('\u{FE0E}')),
        ),
        (
            "☺\u{FE0E}\u{0301}",
            check_refusal(policy, 3..6, scalar_kind('\u{FE0E}')),
        ),
        (
            "👩\u{200D}🍏",
            check_refusal(policy, 4..7, scalar_kind('\u{200D}')),
        ),
        (
            "👩\u{200D}🔬\u{0301}",
            check_refusal(policy, 4..7, scalar_kind('\u{200D}')),
        ),
        (
            "\u{0600}1",
            check_refusal(policy, 0..2, scalar_kind('\u{0600}')),
        ),
        (
            "\u{206A}",
            check_refusal(policy, 0..3, scalar_kind('\u{206A}')),
        ),
        (
            "\u{E0001}\u{E0061}",
            check_refusal(policy, 0..4, scalar_kind('\u{E0001}')),
        ),
        (
            "\u{E007F}",
            check_refusal(policy, 0..4, scalar_kind('\u{E007F}')),
        ),
        (
            &flag[..flag.len() - 4],
            check_refusal(policy, 4..24, Kind::TagPayload),
        ),
        (
            "🏴\u{E007A}\u{E007A}\u{E007F}",
            check_refusal(policy, 4..12, Kind::TagPayload),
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
        assert_eq!(result.verdict, expected, "{draft:?}");
        assert!(result.scan.findings.is_empty());
    }
}

#[test]
fn unicode_checks_follow_table_precedence_and_check_changed_context() {
    let policy = Policy::NoInvisible;
    let budget = Budget {
        findings: 0,
        ..BUDGET
    };
    let profile = Profile::builder()
        .check(Policy::TextControls)
        .check(Policy::AssignedText)
        .check(policy)
        .edit(Edit::ToLf)
        .edit(Edit::RemoveEmoji)
        .build()
        .unwrap();
    let result = profile
        .apply("é\r\n😀a\u{200C}b\u{0085}\u{E000}", budget)
        .unwrap();
    assert_eq!(
        result.output.as_deref(),
        Some("é\na\u{200C}b\u{0085}\u{E000}")
    );
    assert_eq!(
        result.verdict,
        check_refusal(policy, 9..12, scalar_kind('\u{200C}'))
    );

    let result = profile.apply("ب\u{200C}\u{064E}😀خ\r😀\n", budget).unwrap();
    assert_eq!(result.output.as_deref(), Some("ب\u{200C}\u{064E}خ\n\n"));
    assert_eq!(result.verdict, Verdict::Pass);

    let after_deletion = Profile::builder()
        .check(Policy::TextControls)
        .edit(Edit::RemoveEmoji)
        .build()
        .unwrap();
    assert_eq!(
        after_deletion.apply("\r😀\n", budget).unwrap().verdict,
        Verdict::Pass
    );
    let after_nfc = Profile::builder()
        .check(policy)
        .edit(Edit::ToNfc)
        .build()
        .unwrap();
    let draft = "क\u{0301}\u{094D}\u{200D}ष";
    let result = after_nfc.apply(draft, budget).unwrap();
    assert_eq!(result.output.as_deref(), Some("क\u{094D}\u{0301}\u{200D}ष"));
    assert_eq!(
        result.verdict,
        check_refusal(policy, 8..11, scalar_kind('\u{200D}'))
    );

    let profile = Profile::builder()
        .check(Policy::NoStyledAlphanumerics)
        .check(Policy::AssignedText)
        .check(Policy::NoControls)
        .build()
        .unwrap();
    assert_eq!(
        profile.apply("\u{0378}𝐀\t", budget).unwrap().verdict,
        check_refusal(Policy::NoControls, 6..7, scalar_kind('\t'))
    );
}

#[test]
fn unicode_checks_wait_for_context_and_complete_utf8_within_budgets() {
    // Soft hyphen closes the joiner's cluster and is transparent for joining.
    let result = Profile::builder()
        .check(Policy::NoInvisible)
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
    assert_eq!(result.verdict, Verdict::Incomplete(Limit::InputBytes));
    assert!(
        !result
            .scan
            .findings
            .iter()
            .any(|finding| { finding.effect == Effect::Refusal && finding.source == (2..5) })
    );

    for (policy, input) in [
        (Policy::TextControls, "é\r\nβ"),
        (Policy::NoInvisible, "☺\u{FE0E}"),
        (Policy::NoInvisible, "क्\u{200D}"),
        (Policy::NoInvisible, "ب\u{064E}\u{200C}\u{0650}ا"),
        (
            Policy::NoInvisible,
            "🏴\u{E0075}\u{E0073}\u{E0063}\u{E0061}\u{E007F}",
        ),
        (Policy::NoInvisible, "é\u{200C}a"),
    ] {
        let profile = Profile::builder().check(policy).build().unwrap();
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
                Verdict::Incomplete(Limit::InputBytes),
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
                        .all(|finding| finding.effect != Effect::Refusal)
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
                Verdict::Incomplete(Limit::Work),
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
        .edit(Edit::ToNfc)
        .edit(Edit::RemoveEmoji)
        .edit(Edit::ToLf)
        .build()
        .unwrap();
    // Hangul composes across the emoji's former position after removal.
    let input = "\r\n\u{1100}😀\u{1161}\u{0958}";
    let mut buffer = String::with_capacity(128);
    let allocation = buffer.as_ptr();
    let result = profile.apply_to(input, &mut buffer, BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("\n가\u{0915}\u{093C}"));
    assert!(matches!(result.output, Some(Cow::Borrowed(text)) if text.as_ptr() == allocation));
    assert_eq!(
        result.edits,
        [
            AppliedEdit {
                edit: Edit::ToLf,
                source: 0..2
            },
            AppliedEdit {
                edit: Edit::RemoveEmoji,
                source: 5..9
            },
            AppliedEdit {
                edit: Edit::ToNfc,
                source: 2..15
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
fn independent_checks_refuse_before_editing_and_dependent_checks_see_output() {
    let profile = Profile::builder()
        .check(Policy::SingleLine)
        .edit(Edit::ToNfc)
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
        Verdict::Refuse(Refusal::Check {
            policy: Policy::SingleLine,
            finding: Finding {
                source: 0..1,
                kind: Kind::Cr,
                effect: Effect::Refusal,
            },
        })
    );
    assert!(result.output.is_none());
    assert!(result.edits.is_empty());

    let profile = Profile::builder()
        .check(Policy::Nfc)
        .edit(Edit::RemoveEmoji)
        .build()
        .unwrap();
    let input = "\u{1100}😀\u{1161}";
    let result = profile.apply(input, BUDGET).unwrap();
    let finding = Finding {
        source: 0..input.len(),
        kind: Kind::NonNfc,
        effect: Effect::Refusal,
    };
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::Check {
            policy: Policy::Nfc,
            finding: finding.clone(),
        })
    );
    assert_eq!(result.output.as_deref(), Some("\u{1100}\u{1161}"));
    assert!(result.scan.findings.contains(&finding));

    let profile = Profile::builder()
        .edit(Edit::ToLf)
        .edit(Edit::RemoveEmoji)
        .build()
        .unwrap();
    let result = profile.apply("\r\n😀\u{0301}", BUDGET).unwrap();
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::EditConflict {
            edit: Edit::RemoveEmoji,
            cause: EditConflictCause::SplitsGrapheme,
            sources: vec![2..8],
        })
    );
}

#[test]
fn check_refusal_precedence_is_independent_of_edits_and_findings_cap() {
    let draft = "\re\u{0301}";
    let builder = Profile::builder().check(Policy::Lf).check(Policy::Nfc);
    let expected = Verdict::Refuse(Refusal::Check {
        policy: Policy::Nfc,
        finding: Finding {
            source: 1..draft.len(),
            kind: Kind::NonNfc,
            effect: Effect::Refusal,
        },
    });
    for profile in [
        builder.clone().build().unwrap(),
        builder.edit(Edit::RemoveEmoji).build().unwrap(),
    ] {
        for findings in [0, 1, 100] {
            let result = profile.apply(draft, Budget { findings, ..BUDGET }).unwrap();
            assert_eq!(result.verdict, expected);
        }
    }
}

#[test]
fn check_refusals_describe_the_candidate_or_the_input_to_a_conflicting_edit() {
    let assert_refusal =
        |builder: text_policy::ProfileBuilder, draft, output, policy, source, kind| {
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
            assert_eq!(result.output.as_deref(), output);
            assert_eq!(
                result.verdict,
                Verdict::Refuse(Refusal::Check {
                    policy,
                    finding: Finding {
                        source,
                        kind,
                        effect: Effect::Refusal,
                    },
                })
            );
        };

    let nfc = Profile::builder().check(Policy::Nfc).edit(Edit::ToLf);
    for builder in [nfc.clone(), nfc.edit(Edit::RemoveEmoji)] {
        assert_refusal(
            builder,
            "\r\n\u{0340}",
            Some("\n\u{0340}"),
            Policy::Nfc,
            0..4,
            Kind::NonNfc,
        );
    }

    for policy in [Policy::Lf, Policy::SingleLine] {
        let lines = Profile::builder().check(policy).edit(Edit::RemoveEmoji);
        for builder in [lines.clone(), lines.check(Policy::Nfc)] {
            assert_refusal(
                builder.clone(),
                "\r😀\n",
                Some("\r\n"),
                policy,
                0..6,
                Kind::CrLf,
            );
            assert_refusal(builder, "\r😀\u{0301}", None, policy, 0..1, Kind::Cr);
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
        .edit(Edit::ToLf)
        .limit(Unit::Bytes, 7)
        .limit(Unit::Scalars, 2)
        .limit(Unit::Utf16Units, 4)
        .limit(Unit::Graphemes, 2)
        .build()
        .unwrap();
    let result = profile.apply("a\r\n😀e\u{0301}", BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(result.unicode_version, UNICODE_VERSION);
    assert_eq!(result.output.as_deref(), Some("a\n😀e\u{0301}"));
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
    assert_eq!(Assurance::PublishedSpec as u8, 0);
    assert_eq!(Assurance::PinnedReferenceImplementation as u8, 1);
    assert_eq!(Assurance::AuthoritativeApi as u8, 2);
    assert_eq!(Assurance::Empirical as u8, 3);

    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/parseTweet.js#L59-L69
    let x = Profile::preset("x-post@2026-12").unwrap();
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
            Verdict::Refuse(Refusal::InvalidXCharacter {
                scalar: '\u{FEFF}',
                source
            })
        );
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
    let bluesky = Profile::preset("bluesky-post@2026-12").unwrap();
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
            Verdict::Incomplete(Limit::InputBytes)
        );
    }
}

#[test]
fn x_counts_the_reference_url_spans_and_rechecks_the_fitting_prefix() {
    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/extractUrlsWithIndices.js
    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/parseTweet.js
    let profile = Profile::preset("x-post@2026-12").unwrap();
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
            Some(297),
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
        assert_eq!(result.x_weighted_length, Some(weight), "{draft:?}");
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
}

#[test]
fn bluesky_refuses_invalid_facet_ranges() {
    // https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/richtext/facet.json
    let preset = Profile::preset("bluesky-post@2026-12").unwrap();
    let ranges = [0..4, 4..5];
    let input = ProfileInput::from("😀x").bluesky_facets(&ranges);
    let valid = preset.apply(input, BUDGET).unwrap();
    assert_eq!(valid.verdict, Verdict::Pass);
    assert_eq!(valid.bluesky_facet_count, Some(2));

    for (ranges, expected) in [
        (vec![1..2], FacetIssue::SplitsScalar),
        (vec![4..12], FacetIssue::OutOfBounds),
        (vec![4..4], FacetIssue::EmptyOrReversed),
        (vec![4..5, 0..5], FacetIssue::Overlap),
    ] {
        let input = ProfileInput::new("😀x".as_bytes()).bluesky_facets(&ranges);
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
            Profile::preset("x-post@2026-12")
                .unwrap()
                .apply(input, BUDGET)
                .is_err()
        );
    }
}
