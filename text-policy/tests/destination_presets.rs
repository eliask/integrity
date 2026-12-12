#![allow(clippy::unwrap_used)]

use std::borrow::Cow;

use text_policy::{
    Action, Assurance, Budget, Error, Length, LimitExceeded, Profile, ProfileInput, Refusal,
    Resource, Rule, Unit, Verdict,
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
            ProfileInput::from(input).bluesky_facets(&[5..9, 4..5]),
            BUDGET,
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some(" #tag"));
    let result = bluesky
        .apply(
            ProfileInput::from(input).bluesky_facets(&[0..4, 5..9]),
            BUDGET,
        )
        .unwrap();
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (0..4)
    ));

    let youtube = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    let input = "Cafe\u{301}stars";
    let result = youtube
        .apply(
            ProfileInput::from(input).youtube_tag_ranges(&[0..6, 6..11]),
            BUDGET,
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.output.as_deref(), Some("Caféstars"));
    assert_eq!(result.destination_length, Some((Length::YouTubeTags, 10)));
    let result = youtube
        .apply(
            ProfileInput::from(input).youtube_tag_ranges(&[0..4, 4..11]),
            BUDGET,
        )
        .unwrap();
    assert!(matches!(
        result.verdict,
        Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (0..4)
    ));

    let zulip = Profile::builder()
        .destination("zulip-message")
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    assert!(matches!(
        zulip.apply("😀a\0b", BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (5..6)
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
    let input = ProfileInput::from(body).mastodon_warning(&warning);
    let result = preset.apply(input, BUDGET).unwrap();
    assert_eq!(result.output, Some(Cow::Borrowed(body)));
    assert_eq!(
        result.destination_length,
        Some((Length::MastodonWeighted, 499))
    );
    assert_eq!(result.verdict, Verdict::Pass);

    let warning = "a".repeat(471);
    let input = ProfileInput::from(body).mastodon_warning(&warning);
    let result = preset.apply(input, BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    let limit = result.exceeded_limits.first().unwrap();
    assert_eq!((limit.max, limit.over_by), (500, 1));
    let prefix = body.get(..limit.last_boundary).unwrap();
    assert_eq!(
        preset
            .apply(
                ProfileInput::from(prefix).mastodon_warning(&warning),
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
    let input = ProfileInput::from("").mastodon_warning(&warning);
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(
        result.destination_length,
        Some((Length::MastodonWeighted, 23))
    );
    assert_eq!(result.output.as_deref(), Some(""));
    let quote = profile.apply(input.mastodon_quote(), BUDGET).unwrap();
    assert_eq!(
        quote.destination_length,
        Some((Length::MastodonWeighted, 502))
    );
    let limit = quote.exceeded_limits.first().unwrap();
    assert_eq!(limit.last_boundary, 0);
    assert_eq!(quote.fitting_boundary(limit), None);

    let input = ProfileInput::from("body").mastodon_warning(&warning);
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(
        result.fitting_boundary(result.exceeded_limits.first().unwrap()),
        Some(0)
    );

    let warning = "a".repeat(501);
    let input = ProfileInput::from("body").mastodon_warning(&warning);
    let result = profile.apply(input, BUDGET).unwrap();
    assert_eq!(
        result.fitting_boundary(result.exceeded_limits.first().unwrap()),
        None
    );

    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/lib/extractor.rb#L30-L39
    let draft = format!("{} https://co.uk/example", "a".repeat(477));
    let result = profile.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(
        result.preset.unwrap().assurance,
        Assurance::ReferenceApproximation
    );
    assert_eq!(
        result.destination_length,
        Some((Length::MastodonWeighted, 501))
    );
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
                Some(warning) => input.mastodon_warning(warning),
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
    assert_eq!(result.output.as_deref(), Some(draft.as_str()));
    assert!(matches!(message.apply("\n😀\0 ", BUDGET).unwrap().verdict,
                     Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (5..6)));
    let topic = Profile::named("zulip-topic@2026-12").unwrap();
    let draft = format!("{}   b", "a".repeat(60));
    let result = topic.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(result.exceeded_limits.first().unwrap().last_boundary, 63);
    assert_eq!(
        topic.apply(&draft[..63], BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    assert!(
        matches!(topic.apply(" \t😀\u{FFFF}", BUDGET).unwrap().verdict,
                     Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (6..9))
    );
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
    assert!(
        matches!(profile.apply("Page/../other", BUDGET).unwrap().verdict,
                     Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (5..7))
    );
    // https://github.com/wikimedia/mediawiki/blob/63da3569472b40c3be833d392b7ce1843a5cbf62/tests/phpunit/includes/Title/TitleParserTest.php#L22-L23
    assert_eq!(
        profile.apply("0:0:0:0:0:0:0:1", BUDGET).unwrap().verdict,
        Verdict::Pass
    );
    assert!(matches!(profile.apply("::1", BUDGET).unwrap().verdict,
                     Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (0..1)));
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
}

#[test]
fn youtube_tag_list_budget_counts_spaces_and_gaps_before_filtering() {
    // https://developers.google.com/youtube/data/reference/rest/v3/videos#snippet.tags
    let tags = Profile::named("youtube-tags@2026-12").unwrap();
    let result = tags.apply("night sky\nstars\n", BUDGET).unwrap();
    assert_eq!(result.destination_length, Some((Length::YouTubeTags, 17)));
    assert_eq!(result.verdict, Verdict::Pass);
    let draft = format!("{}x", format!("{}\n", "z".repeat(99)).repeat(5));
    let result = tags.apply(draft.as_str(), BUDGET).unwrap();
    assert_eq!(result.destination_length, Some((Length::YouTubeTags, 501)));
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert!(matches!(tags.apply("longer\né", BUDGET).unwrap().verdict,
                     Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (7..9)));
    let draft = ProfileInput::from("a\nb");
    let single = tags
        .apply(
            draft.youtube_tag_ranges(std::slice::from_ref(&(0..3))),
            BUDGET,
        )
        .unwrap();
    assert_eq!(single.verdict, Verdict::Pass);
    assert_eq!(single.destination_length, Some((Length::YouTubeTags, 3)));
    let ranges = [0..1, 1..2];
    for pair in [draft, ProfileInput::from("ab").youtube_tag_ranges(&ranges)] {
        assert!(matches!(tags.apply(pair, BUDGET).unwrap().verdict,
            Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (0..1)));
    }
    assert!(matches!(
        tags.apply(
            ProfileInput::from("é").youtube_tag_ranges(std::slice::from_ref(&(0..1))),
            Budget { work: 4, ..BUDGET }
        ),
        Err(Error::InvalidTagRanges)
    ));
    assert!(matches!(tags.apply("dup\ndup", BUDGET).unwrap().verdict,
        Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (4..7)));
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
    assert!(matches!(profile.apply("a<b", BUDGET).unwrap().verdict,
                     Verdict::Refuse(Refusal::DestinationText { source, .. }) if source == (1..2)));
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
