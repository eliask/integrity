#![allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]

use std::borrow::Cow;

use text_policy::{
    Action, Budget, Context, DestinationAssurance, Error, Length, LimitExceeded, OutputContext,
    Profile, ProfileInput, Refusal, Repair, RepairConflictCause, Resource, Rule, SourceText, Unit,
    Verdict,
};

const BUDGET: Budget = Budget {
    input_bytes: 524_288,
    output_bytes: 524_288,
    work: 8_388_608,
    findings: 0,
};

#[test]
fn presets_compose_with_rules_on_either_builder_entry_point() {
    let before = Profile::builder()
        .reject(Rule::BidiControls)
        .destination("x")
        .build()
        .unwrap();
    let after = Profile::named("x-post@2026-12")
        .unwrap()
        .into_builder()
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    assert!(before.rules().eq([
        (Rule::BidiControls, Action::Reject),
        (Rule::NonNfc, Action::Repair),
    ]));
    for input in ["Cafe\u{301}", "Cafe\u{301}\u{202E}"] {
        assert_eq!(
            before.apply(input, BUDGET).unwrap(),
            after.apply(input, BUDGET).unwrap()
        );
    }
}

#[test]
fn destination_reports_keep_source_coordinates_after_repairs() {
    let bluesky = Profile::builder()
        .repair(Rule::Emoji)
        .destination("bluesky")
        .build()
        .unwrap();
    let input = "😀 #tag";
    let result = bluesky
        .apply(
            ProfileInput::from(input).with_context(Context::BlueskyFacets(&[5..9, 4..5])),
            BUDGET,
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some(" #tag"));
    assert_eq!(
        result.output_context,
        Some(OutputContext::BlueskyFacets(Cow::Owned(vec![1..5, 0..1])))
    );
    let result = bluesky
        .apply(
            ProfileInput::from(input).with_context(Context::BlueskyFacets(&[0..4, 5..9])),
            BUDGET,
        )
        .unwrap();
    assert_eq!(result.refusal_source, Some(0..4));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));

    let youtube = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    let input = "Cafe\u{301}stars";
    let result = youtube
        .apply(
            ProfileInput::from(input).with_context(Context::YouTubeTagRanges(&[0..6, 6..11])),
            BUDGET,
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("Caféstars"));
    assert_eq!(
        result.output_context,
        Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
            0..5,
            5..10
        ])))
    );
    assert_eq!(result.destination_length, Some((Length::YouTubeTags, 10)));
    let result = youtube
        .apply(
            ProfileInput::from(input).with_context(Context::YouTubeTagRanges(&[0..4, 4..11])),
            BUDGET,
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some(input));
    assert!(result.repairs.is_empty());

    let zulip = Profile::builder()
        .destination("zulip-message")
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let result = zulip.apply("😀a\0b", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(5..6));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));
}

#[test]
fn each_context_requires_its_matching_destination() {
    let contexts = [
        ("bluesky", "Bluesky post", Context::BlueskyFacets(&[])),
        (
            "mastodon",
            "Mastodon status",
            Context::MastodonStatus {
                warning: None,
                quote: true,
            },
        ),
        (
            "youtube-tags",
            "YouTube tags",
            Context::YouTubeTagRanges(&[]),
        ),
    ];
    for (matching, required, context) in contexts {
        let draft = ProfileInput::from("").with_context(context);
        for id in [
            "bluesky",
            "mastodon",
            "mastodon-content-warning",
            "youtube-tags",
            "youtube-title",
            "x",
        ] {
            if id != matching {
                assert!(
                    matches!(
                        Profile::named(id).unwrap().apply(draft, BUDGET),
                        Err(Error::ContextMismatch { required: actual }) if actual == required
                    ),
                    "{id}: {context:?}"
                );
            }
        }
        assert!(matches!(
            Profile::builder().build().unwrap().apply(draft, BUDGET),
            Err(Error::ContextMismatch { required: actual }) if actual == required
        ));
    }
}

#[test]
fn mastodon_rules_report_both_fields_and_check_the_warning_at_zero_findings() {
    let profile = Profile::builder()
        .destination("mastodon")
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    let context = Context::MastodonStatus {
        warning: Some("é\u{202E}"),
        quote: false,
    };
    let input = ProfileInput::from("Body\u{202E}").with_context(context);
    let result = profile
        .apply(
            input,
            Budget {
                findings: 10,
                ..BUDGET
            },
        )
        .unwrap();
    let matched: Vec<_> = result
        .scan
        .findings
        .iter()
        .filter(|finding| finding.rule == Some(Rule::BidiControls))
        .map(|finding| (finding.text, finding.source.clone()))
        .collect();
    assert_eq!(
        matched,
        [
            (SourceText::Input, 4..7),
            (SourceText::MastodonWarning, 2..5)
        ]
    );
    let input = ProfileInput::from("Body").with_context(context);
    let result = profile.apply(input, BUDGET).unwrap();
    assert!(result.scan.findings.is_empty());
    assert_eq!(result.refusal_source, Some(2..5));
    assert!(
        matches!(result.verdict, Verdict::Refuse(Refusal::Rule { text, .. }) if text == SourceText::MastodonWarning)
    );
}

#[test]
fn mastodon_repair_conflicts_preserve_field_order_and_warning_findings() {
    let profile = Profile::builder()
        .destination("mastodon")
        .reject(Rule::BidiControls)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let cleanly_refused = "body\u{202E}";
    let conflict = "😀\u{301}";
    let draft = |body, warning| {
        ProfileInput::from(body).with_context(Context::MastodonStatus {
            warning: Some(warning),
            quote: false,
        })
    };
    let result = profile
        .apply(draft(cleanly_refused, conflict), BUDGET)
        .unwrap();
    assert_eq!(result.refusal_source, Some(4..7));
    assert!(
        matches!(result.verdict, Verdict::Refuse(Refusal::Rule { text, .. }) if text == SourceText::Input)
    );

    let result = profile
        .apply(
            draft(conflict, cleanly_refused),
            Budget {
                findings: 10,
                ..BUDGET
            },
        )
        .unwrap();
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::RepairConflict {
            rule: Rule::Emoji,
            text: SourceText::Input,
            ..
        })
    ));
    assert!(
        result
            .scan
            .findings
            .iter()
            .any(|finding| finding.text == SourceText::MastodonWarning
                && finding.rule == Some(Rule::BidiControls))
    );
}

#[test]
fn mastodon_warning_keeps_its_scratch_allowance_after_a_body_refusal() {
    let profile = Profile::builder()
        .destination("mastodon")
        .reject(Rule::NonNfc)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let draft = ProfileInput::from("e\u{301}😀").with_context(Context::MastodonStatus {
        warning: Some("x😀"),
        quote: false,
    });
    let result = profile
        .apply(
            draft,
            Budget {
                output_bytes: 3,
                ..BUDGET
            },
        )
        .unwrap();
    assert!(
        matches!(result.verdict, Verdict::Refuse(Refusal::Rule { rule: Rule::NonNfc, text, .. }) if text == SourceText::Input)
    );
    assert!(result.output_context.is_none());
    assert_eq!(
        result.refused_candidate_context,
        Some(OutputContext::MastodonStatus {
            warning: Some(Cow::Owned("x".into())),
            quote: false,
        })
    );
}

#[test]
fn mastodon_repairs_return_both_candidates_and_count_the_repaired_warning() {
    let profile = Profile::builder()
        .destination("mastodon")
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let body = "body😀";
    let warning = "A😀B";
    let input = ProfileInput::from(body).with_context(Context::MastodonStatus {
        warning: Some(warning),
        quote: true,
    });
    let mut buffer = String::new();
    let result = profile
        .apply_to(
            input,
            &mut buffer,
            Budget {
                output_bytes: 6,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output, Some(Cow::Borrowed("body")));
    assert_eq!(
        result.output_context,
        Some(OutputContext::MastodonStatus {
            warning: Some(Cow::Owned("AB".into())),
            quote: true,
        })
    );
    assert_eq!(
        result.destination_length,
        Some((Length::MastodonWeighted, 6))
    );
    assert_eq!(
        result.repairs,
        [
            Repair {
                rule: Rule::Emoji,
                text: SourceText::Input,
                source: 4..8
            },
            Repair {
                rule: Rule::Emoji,
                text: SourceText::MastodonWarning,
                source: 1..5
            },
        ]
    );
    for (budget, resource) in [
        (
            Budget {
                output_bytes: 5,
                ..BUDGET
            },
            Resource::OutputBytes,
        ),
        (
            Budget {
                input_bytes: body.len() + warning.len() - 1,
                ..BUDGET
            },
            Resource::InputBytes,
        ),
        (
            Budget {
                work: body.len(),
                ..BUDGET
            },
            Resource::Work,
        ),
    ] {
        let result = profile.apply(input, budget).unwrap();
        assert_eq!(result.verdict, Verdict::Incomplete(resource));
        assert!(result.output_context.is_none());
    }
}

#[test]
fn youtube_rules_use_tag_local_coordinates_and_ignore_lf_separators() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::LineBreaks)
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    assert_eq!(
        profile.apply("stars\nnight sky\n", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    let report = profile
        .apply(
            "stars\né\u{202E}sky\nx\u{202D}x",
            Budget {
                findings: 10,
                ..BUDGET
            },
        )
        .unwrap();
    let matched: Vec<_> = report
        .scan
        .findings
        .iter()
        .filter(|finding| finding.rule.is_some())
        .map(|finding| (finding.text, finding.source.clone()))
        .collect();
    assert_eq!(
        matched,
        [
            (SourceText::YouTubeTag(1), 2..5),
            (SourceText::YouTubeTag(2), 1..4)
        ]
    );
    assert_eq!(report.refusal_source, Some(2..5));
    assert!(
        matches!(report.verdict, Verdict::Refuse(Refusal::Rule { text, .. }) if text == SourceText::YouTubeTag(1))
    );
    let input = ProfileInput::from("starsnight\nsky")
        .with_context(Context::YouTubeTagRanges(&[0..5, 5..14]));
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(5..6));
    assert!(
        matches!(result.verdict, Verdict::Refuse(Refusal::Rule { rule: Rule::LineBreaks, text, .. }) if text == SourceText::YouTubeTag(1))
    );
}

#[test]
fn youtube_tag_conflicts_preserve_the_first_refusal_and_later_findings() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::BidiControls)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let input = "stars\u{202E}\n😀\u{301}\nsky\u{202E}";
    for findings in [0, 10] {
        let result = profile.apply(input, Budget { findings, ..BUDGET }).unwrap();
        assert_eq!(result.refusal_source, Some(5..8));
        assert!(
            matches!(result.verdict, Verdict::Refuse(Refusal::Rule { rule: Rule::BidiControls, text, .. }) if text == SourceText::YouTubeTag(0))
        );
        let matches: Vec<_> = result
            .scan
            .findings
            .iter()
            .filter(|finding| finding.rule.is_some())
            .map(|finding| (finding.text, finding.source.clone()))
            .collect();
        if findings == 0 {
            assert!(matches.is_empty());
        } else {
            assert_eq!(
                matches,
                [
                    (SourceText::YouTubeTag(0), 5..8),
                    (SourceText::YouTubeTag(2), 3..6)
                ]
            );
        }
    }
}

#[test]
fn youtube_assembly_overflow_keeps_checking_later_tags() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::BidiControls)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let budget = Budget {
        output_bytes: 4,
        ..BUDGET
    };
    for (input, expected) in [
        ("😀ab\ncd\nsky\u{202E}", SourceText::YouTubeTag(2)),
        ("ab\ncd\nsky\u{202E}", SourceText::YouTubeTag(2)),
    ] {
        let result = profile.apply(input, budget).unwrap();
        assert_eq!(result.refusal_source, Some(3..6));
        assert!(
            matches!(result.verdict, Verdict::Refuse(Refusal::Rule { rule: Rule::BidiControls, text, .. }) if text == expected)
        );
        assert!(result.refused_candidate.is_none());
    }
    let result = profile.apply("😀ab\ncd\nsky", budget).unwrap();
    assert_eq!(result.verdict, Verdict::Incomplete(Resource::OutputBytes));
    assert!(result.output.is_none());
    let result = profile.apply("😀ab\ncd\nab", budget).unwrap();
    assert_eq!(result.refusal_source, Some(0..2));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            reason: "YouTube drops duplicate tags",
            text: SourceText::YouTubeTag(2),
            scalar: None,
        })
    ));
    assert!(result.refused_candidate.is_none());
}

#[test]
fn bluesky_checks_facets_when_the_body_cannot_fit() {
    let profile = Profile::builder()
        .destination("bluesky")
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let draft = ProfileInput::from("first😀").with_context(Context::BlueskyFacets(&[0..2, 2..2]));
    let result = profile
        .apply(
            draft,
            Budget {
                output_bytes: 1,
                ..BUDGET
            },
        )
        .unwrap();
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::BlueskyFacet { index: 1, range, .. }) if range == (2..2)
    ));
    assert!(result.refused_candidate.is_none());
}

#[test]
fn youtube_tag_scratch_allowance_resets_after_the_first_refusal() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::BidiControls)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let result = profile
        .apply(
            "stars\u{202E}\nx😀\nsky\u{202E}",
            Budget {
                output_bytes: 8,
                findings: 10,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(result.refusal_source, Some(5..8));
    assert!(
        matches!(result.verdict, Verdict::Refuse(Refusal::Rule { rule: Rule::BidiControls, text, .. }) if text == SourceText::YouTubeTag(0))
    );
    assert!(result.refused_candidate.is_none());
    assert_eq!(
        result.repairs,
        [Repair {
            rule: Rule::Emoji,
            text: SourceText::YouTubeTag(1),
            source: 1..5,
        }]
    );
    assert!(result.scan.findings.iter().any(|finding| {
        finding.text == SourceText::YouTubeTag(2)
            && finding.rule == Some(Rule::BidiControls)
            && finding.source == (3..6)
    }));
}

#[test]
fn youtube_repairs_preserve_tag_identity_and_recheck_destination_rules() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::Cr)
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let result = profile.apply("a\rb\n😀", BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("a\nb\n"));
    assert_eq!(
        result.output_context,
        Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
            0..3,
            4..4
        ])))
    );
    assert_eq!(result.destination_length, Some((Length::YouTubeTags, 4)));
    assert_eq!(
        result.repairs,
        [
            Repair {
                rule: Rule::Cr,
                text: SourceText::YouTubeTag(0),
                source: 1..2
            },
            Repair {
                rule: Rule::Emoji,
                text: SourceText::YouTubeTag(1),
                source: 0..4
            },
        ]
    );
    let result = profile.apply("stars\n😀\u{301}", BUDGET).unwrap();
    assert_eq!(result.repair_conflict_sources, [0..6]);
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::RepairConflict {
            rule: Rule::Emoji,
            cause: RepairConflictCause::SplitsGrapheme,
            text: SourceText::YouTubeTag(1),
        })
    ));
    let result = profile.apply("stars\n😀stars", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(0..9));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::YouTubeTag(1),
            ..
        })
    ));
}

#[test]
fn youtube_fitting_tag_count_distinguishes_empty_repaired_tags() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let tags = ['a', 'b', 'c', 'd', 'e'].map(|letter| letter.to_string().repeat(99));
    let mut input = tags.concat();
    let mut ranges: Vec<_> = (0..5).map(|i| i * 99..(i + 1) * 99).collect();
    input.push('😀');
    ranges.push(495..499);
    let at_limit = profile
        .apply(
            ProfileInput::from(input.as_str()).with_context(Context::YouTubeTagRanges(&ranges)),
            BUDGET,
        )
        .unwrap();
    assert_eq!(at_limit.verdict, Verdict::Pass);
    assert_eq!(
        at_limit.destination_length,
        Some((Length::YouTubeTags, 500))
    );

    input.push('👍');
    ranges.push(499..503);
    let over_limit = profile
        .apply(
            ProfileInput::from(input.as_str()).with_context(Context::YouTubeTagRanges(&ranges)),
            BUDGET,
        )
        .unwrap();
    assert_eq!(over_limit.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(
        over_limit.destination_length,
        Some((Length::YouTubeTags, 501))
    );
    let limit = over_limit.exceeded_limits.first().unwrap();
    assert_eq!(over_limit.fitting_boundary(limit), Some(495));
    assert_eq!(over_limit.fitting_tags(limit), Some(6));
    assert!(over_limit.output.is_none() && over_limit.output_context.is_none());
    assert_eq!(over_limit.refused_candidate.as_deref(), input.get(..495));
    assert!(matches!(
        over_limit.refused_candidate_context,
        Some(OutputContext::YouTubeTagRanges(ranges))
            if ranges.get(5..) == Some(&[495..495, 495..495][..])
    ));
}

#[test]
fn released_ids_stay_resolvable() {
    for id in [
        "x-post@2026-12",
        "bluesky-post@2026-12",
        "mastodon-status@2026-12",
        "mastodon-content-warning@2026-12",
        "discourse-topic-title@2026-12",
        "discourse-pm-title@2026-12",
        "discourse-first-post@2026-12",
        "discourse-reply@2026-12",
        "discourse-pm-body@2026-12",
        "zulip-message@2026-12",
        "zulip-topic@2026-12",
        "mediawiki-title@2026-12",
        "telegram-message@2026-12",
        "telegram-caption@2026-12",
        "youtube-title@2026-12",
        "youtube-description@2026-12",
        "youtube-tags@2026-12",
        "github-issue-title@2026-12",
        "github-issue-body@2026-12",
        "github-issue-edit-body@2026-12",
        "github-pr-title@2026-12",
        "github-pr-body@2026-12",
        "github-comment@2026-12",
        "github-review-comment@2026-12",
        "hacker-news-title@2026-12",
        "hacker-news-show-body@2026-12",
        "hacker-news-ask-body@2026-12",
        "hacker-news-tell-body@2026-12",
        "hacker-news-comment@2026-12",
        "hacker-news-about@2026-12",
        "hacker-news-url@2026-12",
        "linkedin-post@2026-12",
        "linkedin-comment@2026-12",
    ] {
        let profile = Profile::named(id).unwrap();
        assert!(profile.rules().all(|(_, action)| action == Action::Repair));
        let result = profile.apply("draft", BUDGET).unwrap();
        assert_eq!(result.preset.unwrap().id, id);
    }
}

#[test]
fn listed_aliases_resolve_to_distinct_latest_rules() {
    let presets: Vec<_> = Profile::presets().collect();
    for (i, (alias, preset)) in presets.iter().enumerate() {
        let dated = Profile::named(preset.id)
            .unwrap()
            .apply("draft", BUDGET)
            .unwrap();
        let latest = Profile::named(alias)
            .unwrap()
            .apply("draft", BUDGET)
            .unwrap();
        assert_eq!(dated, latest);
        assert_eq!(dated.preset, Some(*preset));
        assert!(
            !presets
                .iter()
                .take(i)
                .any(|(old_alias, old)| old.id == preset.id || old_alias == alias)
        );
    }
}

#[test]
fn mastodon_counts_the_two_fields_without_changing_either() {
    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb#L16-L43
    let preset = Profile::named("mastodon-status@2026-12").unwrap();
    let body = "\u{301} https://example.net/post @mira@somewhere.example";
    let warning = "a".repeat(469);
    let input = ProfileInput::from(body).with_context(Context::MastodonStatus {
        warning: Some(&warning),
        quote: false,
    });
    let result = preset.apply(input, BUDGET).unwrap();
    assert_eq!(result.output, Some(Cow::Borrowed(body)));
    assert_eq!(
        result.destination_length,
        Some((Length::MastodonWeighted, 499))
    );
    assert_eq!(result.verdict, Verdict::Pass);

    let warning = "a".repeat(471);
    let input = ProfileInput::from(body).with_context(Context::MastodonStatus {
        warning: Some(&warning),
        quote: false,
    });
    let result = preset.apply(input, BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    let limit = result.exceeded_limits.first().unwrap();
    assert_eq!((limit.max, limit.over_by), (500, 1));
    let prefix = body.get(..limit.last_boundary).unwrap();
    assert_eq!(
        preset
            .apply(
                ProfileInput::from(prefix).with_context(Context::MastodonStatus {
                    warning: Some(&warning),
                    quote: false
                }),
                BUDGET
            )
            .unwrap()
            .verdict,
        Verdict::Pass
    );
    assert_eq!(
        preset
            .apply(
                input,
                Budget {
                    input_bytes: body.len() + warning.len() - 1,
                    ..BUDGET
                }
            )
            .unwrap()
            .verdict,
        Verdict::Incomplete(Resource::InputBytes)
    );
}

#[test]
fn mastodon_counts_interior_nul_without_promoting_the_warning() {
    let profile = Profile::named("mastodon").unwrap();
    let warning = "w".repeat(498);
    let context = Context::MastodonStatus {
        warning: Some(&warning),
        quote: false,
    };
    for (body, total) in [("\u{2003}", 498), ("\u{2003}\0\u{2003}", 501)] {
        let result = profile
            .apply(ProfileInput::from(body).with_context(context), BUDGET)
            .unwrap();
        assert_eq!(
            result.destination_length,
            Some((Length::MastodonWeighted, total))
        );
        if total > 500 {
            assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
            assert_eq!(result.exceeded_limits.len(), 1);
            let limit = result.exceeded_limits.first().unwrap();
            assert_eq!(limit.over_by, 1);
            assert_eq!(result.fitting_boundary(limit), Some("\u{2003}\0".len()));
        } else {
            assert_eq!(result.verdict, Verdict::Pass);
        }
    }
}

#[test]
fn mastodon_promotes_before_stripping_and_counts_blank_bodies_as_empty() {
    let profile = Profile::named("mastodon").unwrap();
    let long_url = format!("https://example.com/{}", "a".repeat(482));
    let w500 = "w".repeat(500);
    for (body, warning, quote, total, verdict) in [
        (
            "\0",
            long_url.as_str(),
            false,
            502,
            Verdict::Refuse(Refusal::Limits),
        ),
        ("\u{2003}", w500.as_str(), false, 500, Verdict::Pass),
        ("\u{2003}", long_url.as_str(), false, 23, Verdict::Pass),
        ("\u{2003}", w500.as_str(), true, 500, Verdict::Pass),
        ("", "\u{2003}", false, 1, Verdict::Pass),
        ("", "\0\u{2003}", false, 0, Verdict::Pass),
    ] {
        let input = ProfileInput::from(body).with_context(Context::MastodonStatus {
            warning: Some(warning),
            quote,
        });
        let result = profile.apply(input, BUDGET).unwrap();
        assert_eq!(result.verdict, verdict, "body {body:?}, quote {quote}");
        assert_eq!(
            result.destination_length,
            Some((Length::MastodonWeighted, total)),
            "body {body:?}, quote {quote}"
        );
    }
}

#[test]
fn mastodon_rechecks_cuts_and_counts_promoted_warnings_as_body_text() {
    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb#L16-L43
    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/services/post_status_service.rb#L82-L85
    let profile = Profile::named("mastodon-status@2026-12").unwrap();
    let draft = format!("{} https://t.comx", "a".repeat(486));
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    let boundary = result.exceeded_limits.first().unwrap().last_boundary;
    assert_eq!(
        draft.get(..boundary).unwrap(),
        format!("{} https://t.c", "a".repeat(486))
    );
    assert_eq!(
        profile.apply(&draft[..boundary], BUDGET).unwrap().verdict,
        Verdict::Pass
    );

    let warning = format!("https://example.com/{}", "a".repeat(482));
    let input = ProfileInput::from("").with_context(Context::MastodonStatus {
        warning: Some(&warning),
        quote: false,
    });
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(
        result.destination_length,
        Some((Length::MastodonWeighted, 23))
    );
    assert_eq!(result.output.as_deref(), Some(""));
    let quote = profile
        .apply(
            input.with_context(Context::MastodonStatus {
                warning: Some(&warning),
                quote: true,
            }),
            BUDGET,
        )
        .unwrap();
    assert_eq!(
        quote.destination_length,
        Some((Length::MastodonWeighted, 502))
    );
    let limit = quote.exceeded_limits.first().unwrap();
    assert_eq!(limit.last_boundary, 0);
    assert_eq!(quote.fitting_boundary(limit), None);

    let input = ProfileInput::from("body").with_context(Context::MastodonStatus {
        warning: Some(&warning),
        quote: false,
    });
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(
        result.fitting_boundary(result.exceeded_limits.first().unwrap()),
        None
    );

    let warning = "a".repeat(501);
    let input = ProfileInput::from("body").with_context(Context::MastodonStatus {
        warning: Some(&warning),
        quote: false,
    });
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(
        result.fitting_boundary(result.exceeded_limits.first().unwrap()),
        None
    );

    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/lib/extractor.rb#L30-L39
    let draft = format!("{} https://co.uk/example", "a".repeat(477));
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(
        result.preset.unwrap().destination_assurance,
        DestinationAssurance::ReferenceApproximation
    );
    assert_eq!(
        result.destination_length,
        Some((Length::MastodonWeighted, 501))
    );
}

#[test]
fn mastodon_cutoff_stays_before_overflow_when_a_later_prefix_recognizes_a_url() {
    let profile = Profile::named("mastodon").unwrap();
    let draft = format!("{} https://{}.comz", "a".repeat(476), "b".repeat(30));
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    let limit = result.exceeded_limits.first().unwrap();
    assert_eq!(result.fitting_boundary(limit), Some(500));
    let candidate = result.refused_candidate.as_deref().unwrap();
    for (end, verdict) in [
        (500, Verdict::Pass),
        (501, Verdict::Refuse(Refusal::Limits)),
        (519, Verdict::Pass),
    ] {
        let prefix = profile
            .apply(candidate.get(..end).unwrap(), BUDGET)
            .unwrap();
        assert_eq!(prefix.verdict, verdict, "candidate byte {end}");
    }
}

#[test]
fn mastodon_counts_with_the_reported_unicode_version_and_keeps_trimmed_space_at_the_cut() {
    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb#L16-L43
    // https://www.unicode.org/Public/18.0.0/ucd/auxiliary/GraphemeBreakProperty.txt
    for (id, fixed_warning) in [
        ("mastodon-content-warning@2026-12", None),
        ("mastodon-status@2026-12", Some("note")),
    ] {
        let profile = Profile::named(id).unwrap();
        let base = "א\u{05C8}".repeat(500 - fixed_warning.map_or(0, str::len));
        let draft = format!("{base} \tb");
        let apply = |text| {
            let input = ProfileInput::from(text);
            let input = match fixed_warning {
                Some(warning) => input.with_context(Context::MastodonStatus {
                    warning: Some(warning),
                    quote: false,
                }),
                None => input,
            };
            profile.apply(input, BUDGET).unwrap()
        };
        let result = apply(draft.as_str());
        assert_eq!(
            result.destination_length,
            Some((Length::MastodonWeighted, 503))
        );
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        let limit = result.exceeded_limits.first().unwrap();
        assert_eq!(result.fitting_boundary(limit), Some(base.len() + 2));
        assert_eq!(apply(&draft[..limit.last_boundary]).verdict, Verdict::Pass);
    }
}

#[test]
fn mastodon_only_discounts_mentions_after_supported_separators() {
    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/models/account.rb#L75-L83
    let profile = Profile::named("mastodon-status@2026-12").unwrap();
    for (before, total) in [
        ("\u{203F}", 506),
        ("\u{2054}", 506),
        ("\u{05B0}", 505),
        ("_", 506),
        ("=", 506),
        ("/", 506),
        (" ", 498),
        ("(", 498),
        ("\u{00A0}", 498),
    ] {
        let draft = format!("{}{before}@a@invalid", "a".repeat(495));
        let result = profile.apply(draft.as_str(), BUDGET).unwrap();
        assert_eq!(
            result.destination_length,
            Some((Length::MastodonWeighted, total))
        );
        assert_eq!(result.verdict == Verdict::Pass, total <= 500);
    }
}

#[test]
fn discourse_uses_english_defaults_and_applies_body_minimum_after_stripping() {
    // https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/config/site_settings.yml#L1335-L1440
    // https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/stripped_length_validator.rb#L4-L33
    for (alias, min) in [
        ("discourse-topic-title@2026-12", 15),
        ("discourse-pm-title@2026-12", 2),
        ("discourse-first-post@2026-12", 20),
        ("discourse-reply@2026-12", 20),
        ("discourse-pm-body@2026-12", 10),
    ] {
        let profile = Profile::named(alias).unwrap();
        assert_eq!(
            profile
                .apply("é".repeat(min).as_str(), BUDGET)
                .unwrap()
                .verdict,
            Verdict::Pass
        );
        assert_eq!(
            profile
                .apply("😀".repeat(min - 1).as_str(), BUDGET)
                .unwrap()
                .verdict,
            Verdict::Refuse(Refusal::DestinationMinimum {
                length: Length::Unit(Unit::Scalars),
                min,
                actual: min - 1
            })
        );
    }
    let body = format!("{}<!--invisible-->......:hello:,,,,, ", "a".repeat(16));
    let profile = Profile::named("discourse-reply@2026-12").unwrap();
    assert_eq!(
        profile.apply(body.as_str(), BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::DestinationMinimum {
            length: Length::Unit(Unit::Scalars),
            min: 20,
            actual: 19
        })
    );
    for (body, actual) in [
        (format!("<!--x--> {}:hello:", "a".repeat(15)), 16),
        ("<!--x-->  é:abc:".into(), 2),
        ("\u{00A0}".repeat(20), 0),
    ] {
        assert_eq!(
            profile.apply(body.as_str(), BUDGET).unwrap().verdict,
            Verdict::Refuse(Refusal::DestinationMinimum {
                length: Length::Unit(Unit::Scalars),
                min: 20,
                actual,
            })
        );
    }
}

#[test]
fn discourse_body_minimum_is_reported_alongside_a_custom_limit() {
    let profile = Profile::builder()
        .destination("discourse-reply")
        .limit(Unit::Bytes, 1)
        .build()
        .unwrap();
    let result = profile.apply("short", BUDGET).unwrap();
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationMinimum {
            length: Length::Unit(Unit::Scalars),
            min: 20,
            actual: 5,
        })
    );
    assert_eq!(
        result.exceeded_limits,
        [LimitExceeded {
            length: Length::Unit(Unit::Bytes),
            max: 1,
            over_by: 4,
            last_boundary: 1,
        }]
    );
    let overlong = ".".repeat(32_001);
    assert_eq!(
        profile.apply(overlong.as_str(), BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::Limits)
    );
}

#[test]
fn ordinary_prefixes_use_their_own_limit_and_the_destination_boundaries() {
    for (destination, draft, max, expected) in [
        ("zulip-message", "   a", 2, None),
        ("zulip-message", " a b", 2, Some(2)),
        ("zulip-topic", "   a", 2, None),
        ("x", "é", 0, None),
        ("x", "a\u{FEFF}b", 2, Some(4)),
        ("x", "a https://example.com", 10, Some(2)),
        ("mastodon", "\0  a", 3, None),
        ("mastodon", "a b", 2, Some(2)),
        ("mastodon", "a\u{301}b", 1, None),
        ("mastodon-content-warning", "   a", 2, None),
        ("telegram-message", "\r\u{200B}a", 2, None),
        ("telegram-caption", "\r\u{200B}a", 2, Some(4)),
        ("mediawiki-title", "./name", 1, Some(1)),
        ("mediawiki-title", "name/..a", 7, Some(7)),
        ("discourse-topic-title", "a valid title here", 12, Some(12)),
        ("discourse-reply", "a long enough message", 20, Some(20)),
        ("github-issue-title", " \ta", 2, Some(2)),
        ("hn-title", " \ta", 2, Some(2)),
        ("youtube-title", "<abc", 2, Some(2)),
        ("youtube-description", "<abc", 2, Some(2)),
        ("youtube-tags", "stars\nnight sky", 8, Some(6)),
        ("youtube-tags", "stars\nnight sky", 5, Some(5)),
        ("bluesky", "hello", 3, Some(3)),
        ("github-pr-title", "a", 0, None),
    ] {
        let unit = match destination {
            "discourse-topic-title" | "discourse-reply" | "youtube-title" => Unit::Bytes,
            _ => Unit::Scalars,
        };
        let profile = Profile::builder()
            .destination(destination)
            .limit(unit, max)
            .build()
            .unwrap();
        let result = profile.apply(draft, BUDGET).unwrap();
        let limit = result.exceeded_limits.first().unwrap();
        assert_eq!(
            result.fitting_boundary(limit),
            expected,
            "{destination}: {draft:?}"
        );
    }

    for (unit, max) in [
        (Unit::Bytes, 2),
        (Unit::Utf16Units, 2),
        (Unit::Graphemes, 2),
    ] {
        let profile = Profile::builder()
            .destination("zulip-message")
            .limit(unit, max)
            .build()
            .unwrap();
        let result = profile.apply("   a", BUDGET).unwrap();
        let limit = result.exceeded_limits.first().unwrap();
        assert_eq!(result.fitting_boundary(limit), None, "{unit:?}");
        assert!(!result.fitting_boundary_unavailable(limit));
    }

    let profile = Profile::builder()
        .destination("mastodon")
        .limit(Unit::Bytes, 1)
        .build()
        .unwrap();
    for (warning, quote) in [(Some("warning"), false), (None, true)] {
        let context = Context::MastodonStatus { warning, quote };
        let result = profile
            .apply(ProfileInput::from(" ab").with_context(context), BUDGET)
            .unwrap();
        assert_eq!(
            result.fitting_boundary(result.exceeded_limits.first().unwrap()),
            None
        );
    }
}

#[test]
fn a_refusal_only_returns_examined_side_fields() {
    let profile = Profile::builder()
        .destination("mastodon")
        .limit(Unit::Bytes, 1)
        .build()
        .unwrap();
    let draft = ProfileInput::from("ab").with_context(Context::MastodonStatus {
        warning: Some("unread"),
        quote: true,
    });
    let result = profile.apply(draft, Budget { work: 2, ..BUDGET }).unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert!(result.output.is_none() && result.output_context.is_none());
    assert_eq!(result.refused_candidate.as_deref(), Some("ab"));
    assert!(!result.source_examined(SourceText::MastodonWarning));
    assert_eq!(
        result.refused_candidate_context,
        Some(OutputContext::MastodonStatus {
            warning: None,
            quote: true
        })
    );

    let profile = Profile::named("youtube-tags").unwrap();
    let text = format!("{}xy", "a".repeat(501));
    let ranges = [0..501, 501..503];
    let draft = ProfileInput::from(text.as_str()).with_context(Context::YouTubeTagRanges(&ranges));
    let result = profile
        .apply(
            draft,
            Budget {
                work: 1_010,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert!(!result.source_examined(SourceText::Input));
    assert!(result.output.is_none());
    assert!(result.output_context.is_none());
    assert!(result.refused_candidate.is_none());
    assert!(result.refused_candidate_context.is_none());
}

#[test]
fn zulip_preflights_truncation_and_reports_character_ranges_in_the_original() {
    // https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/message.py#L213-L238
    // https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/string_validation.py#L8-L27
    let message = Profile::named("zulip-message@2026-12").unwrap();
    let draft = format!("\n{}\t", "😀".repeat(10_001));
    let result = message.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(
        result.destination_length,
        Some((Length::Unit(Unit::Scalars), 10_001))
    );
    assert_eq!(
        result.exceeded_limits.first().unwrap().last_boundary,
        40_001
    );
    assert_eq!(result.refused_candidate.as_deref(), Some(draft.as_str()));
    let result = message.apply("\n😀\0 ", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(5..6));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));
    let topic = Profile::named("zulip-topic@2026-12").unwrap();
    let draft = format!("{}   b", "a".repeat(60));
    let result = topic.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(result.exceeded_limits.first().unwrap().last_boundary, 63);
    assert_eq!(
        topic.apply(&draft[..63], BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    let result = topic.apply(" \t😀\u{FFFF}", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(6..9));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));
}

#[test]
fn wiki_title_limit_is_byte_based_and_forbids_ambiguous_path_components() {
    // https://github.com/wikimedia/mediawiki/blob/63da3569472b40c3be833d392b7ce1843a5cbf62/includes/Title/TitleParser.php#L303-L349
    let profile = Profile::named("mediawiki-title@2026-12").unwrap();
    let exact = format!("{}xyz", "😀".repeat(63));
    assert_eq!(
        profile.apply(exact.as_str(), BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    let too_long = "😀".repeat(64);
    let result = profile.apply(too_long.as_str(), BUDGET).unwrap();
    assert_eq!(result.exceeded_limits.first().unwrap().last_boundary, 252);
    // https://github.com/wikimedia/mediawiki/blob/63da3569472b40c3be833d392b7ce1843a5cbf62/includes/Title/TitleParser.php#L192-L203
    // https://github.com/wikimedia/mediawiki/blob/63da3569472b40c3be833d392b7ce1843a5cbf62/includes/MainConfigSchema.php#L6337-L6341
    assert_eq!(
        profile.apply("\u{0085}", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    assert!(matches!(
        profile.apply("", BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));
    let result = profile.apply("Page/../other", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(5..7));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));
    // https://github.com/wikimedia/mediawiki/blob/63da3569472b40c3be833d392b7ce1843a5cbf62/tests/phpunit/includes/Title/TitleParserTest.php#L22-L23
    assert_eq!(
        profile.apply("0:0:0:0:0:0:0:1", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    let result = profile.apply("::1", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(0..1));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));
}

#[test]
fn telegram_uses_literal_cleanup_and_preserves_input() {
    // https://core.telegram.org/bots/api#sendmessage
    // https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/misc.cpp#L80-L152
    let profile = Profile::named("telegram-message@2026-12").unwrap();
    let result = profile.apply(" a\tb\r\nc\u{030A} ", BUDGET).unwrap();
    assert_eq!(result.destination_length, Some((Length::TelegramText, 5)));
    assert_eq!(result.output, Some(Cow::Borrowed(" a\tb\r\nc\u{030A} ")));
    assert_eq!(result.verdict, Verdict::Pass);
    let draft = format!("{}  x", "😀".repeat(4096));
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    let exceeded = result.exceeded_limits.first().unwrap();
    assert_eq!((exceeded.last_boundary, exceeded.over_by), (16_386, 3));
    assert_eq!(
        profile
            .apply(draft.get(..exceeded.last_boundary).unwrap(), BUDGET)
            .unwrap()
            .verdict,
        Verdict::Pass
    );
    // https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L4658-L4666
    // https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageContent.cpp#L5868-L5873
    let caption = Profile::named("telegram-caption@2026-12").unwrap();
    let draft = "\u{00A0}".repeat(1025);
    let result = caption.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(
        result.destination_length,
        Some((Length::TelegramText, 1025))
    );
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(result.exceeded_limits.first().unwrap().last_boundary, 2048);
    assert_eq!(
        caption.apply(&draft[..2048], BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    assert!(matches!(
        profile.apply(draft.as_str(), BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::DestinationMinimum { actual: 0, .. })
    ));

    let draft = format!("{}{}", "\r".repeat(32_768), "a".repeat(4_097));
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(result.exceeded_limits.len(), 2);
    let bytes = result.exceeded_limits.first().unwrap();
    let telegram = result.exceeded_limits.last().unwrap();
    assert_eq!(result.fitting_boundary(bytes), None);
    assert!(!result.fitting_boundary_unavailable(bytes));
    assert_eq!(result.fitting_boundary(telegram), Some(32_768 + 4_096));
}

#[test]
fn youtube_tag_list_budget_counts_spaces_and_gaps_before_filtering() {
    // https://developers.google.com/youtube/data/reference/rest/v3/videos#snippet.tags
    let tags = Profile::named("youtube-tags@2026-12").unwrap();
    let result = tags.apply("night sky\nstars\n", BUDGET).unwrap();
    assert_eq!(result.destination_length, Some((Length::YouTubeTags, 17)));
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.youtube_tags_preserve_lf_boundaries(), Some(true));
    let prefix = format!("{}\n", "z".repeat(99)).repeat(5);
    let draft = format!("{prefix}x");
    let result = tags.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(result.destination_length, Some((Length::YouTubeTags, 501)));
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    let limit = result.exceeded_limits.first().unwrap();
    assert_eq!(result.fitting_tags(limit), Some(5));
    assert_eq!(result.fitting_boundary(limit), Some(prefix.len()));
    let result = tags.apply("longer\né", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(0..2));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::YouTubeTag(1),
            ..
        })
    ));
    let draft = ProfileInput::from("a\nb");
    let single = tags
        .apply(
            draft.with_context(Context::YouTubeTagRanges(std::slice::from_ref(&(0..3)))),
            BUDGET,
        )
        .unwrap();
    assert_eq!(single.verdict, Verdict::Pass);
    assert_eq!(single.destination_length, Some((Length::YouTubeTags, 3)));
    assert_eq!(single.youtube_tags_preserve_lf_boundaries(), Some(false));
    let ranges = [0..1, 1..2];
    for pair in [
        draft,
        ProfileInput::from("ab").with_context(Context::YouTubeTagRanges(&ranges)),
    ] {
        let result = tags.apply(pair, BUDGET).unwrap();
        assert_eq!(result.refusal_source, Some(0..1));
        assert!(matches!(
            result.verdict,
            Verdict::Refuse(Refusal::DestinationText { .. })
        ));
    }
    assert!(matches!(
        tags.apply(
            ProfileInput::from("é")
                .with_context(Context::YouTubeTagRanges(std::slice::from_ref(&(0..1)))),
            Budget { work: 4, ..BUDGET }
        ),
        Err(Error::InvalidTagRanges)
    ));
    let result = tags.apply("dup\ndup", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(0..3));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText {
            text: SourceText::YouTubeTag(1),
            ..
        })
    ));
}

#[test]
fn youtube_title_requires_text_without_a_whitespace_rule() {
    // https://developers.google.com/youtube/terms/required-minimum-functionality#uploading_videos
    // https://developers.google.com/youtube/data/reference/rest/v3/videos#snippet.title
    let profile = Profile::named("youtube-title@2026-12").unwrap();
    assert!(matches!(
        profile.apply("", BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::DestinationMinimum {
            min: 1,
            actual: 0,
            ..
        })
    ));
    assert_eq!(
        profile.apply(" \u{2003}", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    let result = profile.apply("a<b", BUDGET).unwrap();
    assert_eq!(result.refusal_source, Some(1..2));
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { .. })
    ));
}

#[test]
fn youtube_description_uses_the_upload_contract_byte_limit() {
    // https://developers.google.com/youtube/terms/required-minimum-functionality#uploading_videos
    let profile = Profile::named("youtube-description@2026-12").unwrap();
    let mut draft = "é".repeat(2_500);
    assert_eq!(
        profile.apply(draft.as_str(), BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    draft.push('a');
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    let limit = result.exceeded_limits.first().unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(
        (limit.length, limit.max, limit.over_by, limit.last_boundary),
        (Length::Unit(Unit::Bytes), 5_000, 1, 5_000)
    );
}

#[test]
fn github_string_fields_do_not_infer_a_nonblank_requirement() {
    // https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L90660-L90673
    // https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L96060-L96108
    // https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L97044-L97110
    for id in [
        "github-comment@2026-12",
        "github-review-comment@2026-12",
        "github-pr-title@2026-12",
    ] {
        let profile = Profile::named(id).unwrap();
        for text in ["", " ", "body"] {
            assert_eq!(profile.apply(text, BUDGET).unwrap().verdict, Verdict::Pass);
        }
    }
}

#[test]
fn github_rest_issue_edit_checks_the_empirical_byte_boundary() {
    // https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L89078-L89099
    // https://github.com/sluiceway/sluiceway/issues/17#issuecomment-5756767650
    let profile = Profile::named("github-issue-edit-body@2026-12").unwrap();
    let max = 262_144;
    for atom in ['a', 'é'] {
        let mut draft = atom.to_string().repeat(max / atom.len_utf8());
        assert_eq!(
            profile.apply(draft.as_str(), BUDGET).unwrap().verdict,
            Verdict::Pass
        );
        draft.push('a');
        let result = profile.apply(draft.as_str(), BUDGET).unwrap();
        let limit = result.exceeded_limits.first().unwrap();
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        assert_eq!(
            (limit.length, limit.max, limit.over_by, limit.last_boundary),
            (Length::Unit(Unit::Bytes), max, 1, max)
        );
    }
}

#[test]
fn empirical_budgets_are_distinct_from_unmeasured_fields() {
    // https://news.ycombinator.com/item?id=47404056
    // https://learn.microsoft.com/en-us/linkedin/compliance/integrations/shares/ugc-post-api#create-ugc-posts
    // https://github.com/dead-claudia/github-limits/blob/99e6a1929a3b369b436e81051c4af049e0455064/README.md#issue-title
    for (alias, unit, max, atom) in [
        ("hacker-news-title@2026-12", Unit::Utf16Units, 80, "😀"),
        ("linkedin-post@2026-12", Unit::Utf16Units, 3000, "😀"),
        ("github-issue-title@2026-12", Unit::Bytes, 256, "é"),
    ] {
        let text = atom.repeat(max / 2 + 1);
        let result = Profile::named(alias)
            .unwrap()
            .apply(text.as_str(), BUDGET)
            .unwrap();
        let limit = result.exceeded_limits.first().unwrap();
        assert_eq!(
            (limit.length, limit.max, limit.over_by),
            (Length::Unit(unit), max, 2)
        );
    }
    for alias in [
        "hacker-news-comment@2026-12",
        "hacker-news-about@2026-12",
        "hacker-news-url@2026-12",
        "linkedin-comment@2026-12",
    ] {
        let text = "😀".repeat(4001);
        assert_eq!(
            Profile::named(alias)
                .unwrap()
                .apply(text.as_str(), BUDGET)
                .unwrap()
                .verdict,
            Verdict::Pass
        );
    }
}
