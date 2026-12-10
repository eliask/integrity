#![allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]

use std::borrow::Cow;

use text_policy::{
    AppliedEdit, Assurance, Budget, BuildError, Edit, EditConflictCause, Effect, FacetIssue,
    Finding, Kind, Length, Limit, LimitExceeded, Policy, Profile, ProfileInput, Refusal,
    UNICODE_VERSION, Unit, Verdict,
};

const BUDGET: Budget = Budget {
    input_bytes: 131_072,
    work: 8_388_608,
    findings: 100,
    output_bytes: 131_072,
};

fn decoded(hex: &str) -> String {
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    assert!(rest.is_empty());
    String::from_utf8(
        pairs
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect(),
    )
    .unwrap()
}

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
fn aliases_report_the_dated_presets_and_preset_limits_are_distinct_from_budgets() {
    for (alias, id, assurance) in [
        (
            "x",
            "x-post@2026-12",
            Assurance::PinnedReferenceImplementation,
        ),
        ("bluesky", "bluesky-post@2026-12", Assurance::PublishedSpec),
    ] {
        let aliased = Profile::preset(alias)
            .unwrap()
            .apply("cafe\u{301}", BUDGET)
            .unwrap();
        let dated = Profile::preset(id)
            .unwrap()
            .apply("cafe\u{301}", BUDGET)
            .unwrap();
        assert_eq!(aliased, dated);
        assert_eq!(dated.preset.unwrap().id, id);
        assert_eq!(dated.preset.unwrap().assurance, assurance);
    }

    let x = Profile::preset("x").unwrap();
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

    let bluesky = Profile::preset("bluesky").unwrap();
    let family = "👨\u{200D}👩\u{200D}👧\u{200D}👦";
    for (text, unit, boundary) in [
        (family.repeat(121), Unit::Bytes, 3000),
        ("x".repeat(301), Unit::Graphemes, 300),
    ] {
        let result = bluesky.apply(text.as_str(), BUDGET).unwrap();
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        assert_eq!(result.exceeded_limits.len(), 1);
        assert!(
            result
                .exceeded_limits
                .iter()
                .any(|limit| limit.length == Length::Unit(unit) && limit.last_boundary == boundary)
        );
        assert_eq!(
            bluesky.apply(&text[..boundary], BUDGET).unwrap().verdict,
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
    let profile = Profile::preset("x").unwrap();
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
                    .apply(draft.get(..limit.last_boundary).unwrap(), BUDGET)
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
fn at_protocol_interop_string_maximums_use_bytes_and_graphemes() {
    let bluesky = Profile::preset("bluesky").unwrap();
    for row in include_str!("fixtures/presets/bluesky-length.tsv").lines() {
        let [name, unit, max, valid, hex] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let unit: Unit = unit.parse().unwrap();
        let text = decoded(hex);
        let limit = Profile::builder()
            .limit(unit, max.parse().unwrap())
            .build()
            .unwrap();
        let checked = limit.apply(text.as_str(), BUDGET).unwrap();
        assert_eq!(checked.verdict == Verdict::Pass, valid == "true", "{name}");
        let post = bluesky.apply(text.as_str(), BUDGET).unwrap();
        assert_eq!(post.verdict, Verdict::Pass);
        assert_eq!(post.counts, checked.counts, "{name}");
        assert_eq!(post.output.as_deref(), Some(text.as_str()));
    }
}

#[test]
fn bluesky_facet_ranges_follow_sdk_offsets_and_refuse_invalid_ranges() {
    let preset = Profile::preset("bluesky").unwrap();
    for row in include_str!("fixtures/presets/bluesky-facets.tsv").lines() {
        let [name, hex, offsets] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let text = decoded(hex);
        let ranges: Vec<_> = offsets
            .split(',')
            .map(|span| {
                let (start, end) = span.split_once(':').unwrap();
                start.parse().unwrap()..end.parse().unwrap()
            })
            .collect();
        let result = preset
            .apply(
                ProfileInput::new(text.as_bytes()).bluesky_facets(&ranges),
                BUDGET,
            )
            .unwrap();
        assert_eq!(result.verdict, Verdict::Pass, "{name}");
        assert_eq!(result.bluesky_facet_count, Some(ranges.len()));
    }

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
        assert!(Profile::preset("x").unwrap().apply(input, BUDGET).is_err());
    }
}
