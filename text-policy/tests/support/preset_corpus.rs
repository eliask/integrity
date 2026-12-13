#![allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]

use std::ops::Range;

use super::{Budget, Context, Profile, ProfileInput};

pub(super) const SHORT_URL: &str = "https://a.cyou";
pub(super) const LONG_URL: &str = "https://news.example.cyou:8443/path?q=rust#top";
pub(super) const DUPLICATE_TAG_RANGES: [Range<usize>; 2] = [0..7, 7..14];

pub(super) const BUDGET: Budget = Budget {
    input_bytes: 4096,
    work: 8192,
    findings: 100,
    output_bytes: 4096,
};

pub(super) fn corpus(mut record: impl FnMut(&Profile, ProfileInput<'_>, Budget, &str)) {
    let mut preset = |id, name, input| {
        record(&Profile::named(id).unwrap(), input, BUDGET, name);
    };
    let draft = "Draft🐦\n";
    for (id, input) in [
        ("x-post@2026-12", SHORT_URL.into()),
        (
            "bluesky-post@2026-12",
            ProfileInput::from("aé👍").with_context(Context::BlueskyFacets(&[1..3, 3..7])),
        ),
        ("mastodon-status@2026-12", SHORT_URL.into()),
        ("mastodon-content-warning@2026-12", " \r a\u{301} ".into()),
        ("discourse-topic-title@2026-12", "short title".into()),
        ("discourse-pm-title@2026-12", "private title".into()),
        (
            "discourse-first-post@2026-12",
            "Hi :wave:.. <!--hidden--> short".into(),
        ),
        (
            "discourse-reply@2026-12",
            "Hi :wave:t3:.. <!--hidden--> long enough reply".into(),
        ),
        ("discourse-pm-body@2026-12", "Hi :wave:\télaine".into()),
        ("zulip-message@2026-12", "\nhello\0 world ".into()),
        ("zulip-topic@2026-12", "hello\tworld".into()),
        ("mediawiki-title@2026-12", "Bad[title".into()),
        ("telegram-message@2026-12", "\r\u{200B}".into()),
        ("telegram-caption@2026-12", "🌠\r\u{030A}".into()),
        ("youtube-title@2026-12", "a < b".into()),
        ("youtube-description@2026-12", "星です\n".into()),
        ("youtube-tags@2026-12", "night sky\nstars\n".into()),
        ("github-issue-title@2026-12", " \t ".into()),
        ("github-issue-body@2026-12", draft.into()),
        ("github-issue-edit-body@2026-12", draft.into()),
        ("github-pr-title@2026-12", draft.into()),
        ("github-pr-body@2026-12", draft.into()),
        ("github-comment@2026-12", draft.into()),
        ("github-review-comment@2026-12", draft.into()),
        ("hacker-news-title@2026-12", "Show HN: Demo\nTitle".into()),
        ("hacker-news-show-body@2026-12", draft.into()),
        ("hacker-news-ask-body@2026-12", draft.into()),
        ("hacker-news-tell-body@2026-12", draft.into()),
        ("hacker-news-comment@2026-12", draft.into()),
        ("hacker-news-about@2026-12", draft.into()),
        ("hacker-news-url@2026-12", LONG_URL.into()),
        ("linkedin-post@2026-12", draft.into()),
        ("linkedin-comment@2026-12", draft.into()),
    ] {
        preset(id, id, input);
    }
    for (id, name, input) in [
        ("x-post@2026-12", "X long URL", LONG_URL.into()),
        (
            "x-post@2026-12",
            "X bare URL",
            "a.com中.com:90/t?q=y".into(),
        ),
        ("x-post@2026-12", "X Unicode suffix", "https://a.ϵλ".into()),
        ("x-post@2026-12", "X Unicode label", "https://é.cyou".into()),
        (
            "x-post@2026-12",
            "X overlong first label",
            concat!(
                "https://",
                "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijkl",
                ".example.cyou"
            )
            .into(),
        ),
        (
            "x-post@2026-12",
            "X earlier suffix",
            "https://a.com.zzinvalid".into(),
        ),
        (
            "x-post@2026-12",
            "X invalid scalar after NFC",
            "e\u{301}\u{FEFF}".into(),
        ),
        (
            "mastodon-status@2026-12",
            "Mastodon long URL",
            LONG_URL.into(),
        ),
        (
            "mastodon-status@2026-12",
            "Mastodon mention with warning",
            ProfileInput::from("hello @user@example.social!").with_context(
                Context::MastodonStatus {
                    warning: Some("CW"),
                    quote: false,
                },
            ),
        ),
        (
            "bluesky-post@2026-12",
            "Bluesky facet splitting a scalar",
            ProfileInput::from("aé👍").with_context(Context::BlueskyFacets(&[1..2])),
        ),
        (
            "youtube-tags@2026-12",
            "YouTube tag range splitting a scalar",
            ProfileInput::from("é").with_context(Context::YouTubeTagRanges(&[0..1])),
        ),
        (
            "youtube-tags@2026-12",
            "YouTube duplicate explicit tags",
            ProfileInput::from("étoileétoile")
                .with_context(Context::YouTubeTagRanges(&DUPLICATE_TAG_RANGES)),
        ),
        (
            "discourse-topic-title@2026-12",
            "Accepted topic title",
            "A longer topic title".into(),
        ),
        (
            "discourse-first-post@2026-12",
            "Accepted first post",
            "Hello :wave: and welcome to the forum".into(),
        ),
        (
            "zulip-message@2026-12",
            "Accepted Zulip message",
            "Hello!\n".into(),
        ),
        (
            "zulip-topic@2026-12",
            "Accepted Zulip topic",
            "general chat".into(),
        ),
        (
            "mediawiki-title@2026-12",
            "Accepted MediaWiki title",
            "Café".into(),
        ),
        (
            "telegram-message@2026-12",
            "Accepted Telegram message",
            "🌠\r\u{030A}".into(),
        ),
        (
            "youtube-title@2026-12",
            "Accepted YouTube title",
            "星です".into(),
        ),
        (
            "github-issue-title@2026-12",
            "Accepted GitHub issue title",
            "Café".into(),
        ),
    ] {
        preset(id, name, input);
    }

    let x = Profile::named("x-post@2026-12").unwrap();
    let draft = format!("{}https://example.com", "a ".repeat(130));
    record(
        &x,
        draft.as_str().into(),
        Budget {
            // The spaces all yield the same observation at different offsets.
            findings: 1,
            ..BUDGET
        },
        "X overlength draft with a recounted prefix",
    );
}
