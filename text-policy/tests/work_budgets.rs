#![allow(clippy::unwrap_used, clippy::panic, clippy::single_range_in_vec_init)]

use std::fmt::Write as _;

use text_policy::{Budget, Edit, Length, Limit, Policy, Profile, ProfileInput, Verdict};

const SHORT_URL: &str = "https://a.cyou";
const LONG_URL: &str = "https://news.example.cyou:8443/path?q=rust#top";

const BUDGET: Budget = Budget {
    input_bytes: 4096,
    work: 8192,
    findings: 100,
    output_bytes: 4096,
};

fn sweep(profile: &Profile, input: ProfileInput<'_>, budget: Budget, name: &str) -> String {
    let mut snapshot = name.to_owned();
    let mut previous = String::new();
    for work in 0..=budget.work {
        let (complete, outcome) = match profile.apply(input, Budget { work, ..budget }) {
            Ok(result) => (
                result.verdict != Verdict::Incomplete(Limit::Work),
                format!("{:?} {:?}", result.verdict, result.scan.findings),
            ),
            Err(error) => (true, format!("Err({error:?})")),
        };
        // A row applies through the budget before the next row.
        if outcome != previous {
            write!(snapshot, "\n{work} {outcome}").unwrap();
            previous = outcome;
        }
        if complete {
            return snapshot;
        }
    }
    panic!("{name} did not complete within {} work", budget.work)
}

fn corpus(mut record: impl FnMut(String)) {
    let mut preset = |id, name, input| {
        record(sweep(&Profile::preset(id).unwrap(), input, BUDGET, name));
    };
    let draft = "Draft🐦\n";
    for (id, input) in [
        ("x-post@2026-12", SHORT_URL.into()),
        (
            "bluesky-post@2026-12",
            ProfileInput::from("aé👍").bluesky_facets(&[1..3, 3..7]),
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
            ProfileInput::from("hello @user@example.social!").mastodon_warning("CW"),
        ),
        (
            "bluesky-post@2026-12",
            "Bluesky facet splitting a scalar",
            ProfileInput::from("aé👍").bluesky_facets(&[1..2]),
        ),
        (
            "youtube-tags@2026-12",
            "YouTube tag range splitting a scalar",
            ProfileInput::from("é").youtube_tag_ranges(&[0..1]),
        ),
        (
            "youtube-tags@2026-12",
            "YouTube duplicate explicit tags",
            ProfileInput::from("étoileétoile").youtube_tag_ranges(&[0..7, 7..14]),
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

    let x = Profile::preset("x-post@2026-12").unwrap();
    let draft = format!("{}https://example.com", "a ".repeat(130));
    record(sweep(
        &x,
        draft.as_str().into(),
        Budget {
            // The spaces all yield the same observation at different offsets.
            findings: 1,
            ..BUDGET
        },
        "X overlength draft with a recounted prefix",
    ));

    for (policy, name, input) in [
        (Policy::HiddenContent, "Tag followed by text", "\u{E0061}x"),
        (
            Policy::HiddenContent,
            "Flag, legacy tag and unexplained payload",
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F} \u{E0001}\u{E0065}\u{E006E} \u{E0061}\u{E0062}!",
        ),
        (
            Policy::NoEmoji,
            "Emoji and text presentation",
            "x😀 ☺\u{FE0E} 👩\u{200D}💻!",
        ),
        (Policy::Nfc, "NFC with Hangul and accents", "가 e\u{301} Ωx"),
        (Policy::Lf, "LF check", "x\r\ny\r\u{2028}"),
        (Policy::SingleLine, "Single-line check", "é\r\n\u{2028}\nx"),
        (
            Policy::HiddenContent,
            "Valid legacy language tag",
            "\u{E0001}\u{E0065}\u{E006E}x",
        ),
        (Policy::NoEmoji, "Text presentation only", "☺\u{FE0E}"),
        (Policy::Nfc, "Already NFC", "é각"),
        (Policy::Lf, "LF only", "é\nx"),
        (Policy::SingleLine, "Single line", "é"),
    ] {
        let profile = Profile::builder().check(policy).build().unwrap();
        record(sweep(&profile, input.into(), BUDGET, name));
    }

    for (name, profile, input) in [
        (
            "Emoji removal would split a grapheme",
            Profile::builder()
                .check(Policy::Nfc)
                .edit(Edit::RemoveEmoji),
            "e😀\u{301}x",
        ),
        (
            "Emoji removal would create an emoji",
            Profile::builder().edit(Edit::RemoveEmoji),
            "🇫😀🇮",
        ),
        (
            "Line and emoji edits followed by NFC",
            Profile::builder()
                .edit(Edit::ToLf)
                .edit(Edit::RemoveEmoji)
                .edit(Edit::ToNfc)
                .check(Policy::HiddenContent),
            "\r\ne😀\u{301}\u{E0061}x",
        ),
    ] {
        record(sweep(&profile.build().unwrap(), input.into(), BUDGET, name));
    }

    let lf = Profile::builder().check(Policy::Lf).build().unwrap();
    record(sweep(
        &lf,
        "\r\n".into(),
        Budget {
            input_bytes: 1,
            ..BUDGET
        },
        "CRLF cut at the input byte limit",
    ));
}

#[test]
fn existing_rules_match_head_at_each_work_budget() {
    // Recorded with this corpus against the previous release of these IDs.
    let mut expected = include_str!("fixtures/work-budgets.txt")
        .trim_end()
        .split("\n\n");
    corpus(|actual| assert_eq!(actual, expected.next().unwrap()));
    assert_eq!(expected.next(), None);
}

#[test]
fn url_presets_pass_at_the_original_minimum_work() {
    for (url, x_work, mastodon_work) in [(SHORT_URL, 99, 52), (LONG_URL, 1211, 181)] {
        let [x, mastodon] = [
            ("x-post@2026-12", x_work),
            ("mastodon-status@2026-12", mastodon_work),
        ]
        .map(|(id, minimum)| {
            let profile = Profile::preset(id).unwrap();
            let result = profile
                .apply(
                    url,
                    Budget {
                        work: minimum,
                        ..BUDGET
                    },
                )
                .unwrap();
            assert_eq!(result.verdict, Verdict::Pass, "{url} at {minimum}");
            assert_eq!(result.output.as_deref(), Some(url));
            assert_eq!(
                profile
                    .apply(
                        url,
                        Budget {
                            work: minimum - 1,
                            ..BUDGET
                        }
                    )
                    .unwrap()
                    .verdict,
                Verdict::Incomplete(Limit::Work),
                "{url} at {}",
                minimum - 1,
            );
            result
        });
        assert_eq!(x.x_weighted_length, Some(23));
        assert_eq!(
            mastodon.destination_length,
            Some((Length::MastodonWeighted, 23))
        );
    }
}
