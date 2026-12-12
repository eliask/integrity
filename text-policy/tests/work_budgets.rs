#![allow(clippy::unwrap_used, clippy::panic, clippy::single_range_in_vec_init)]

use std::{
    fmt::{self, Write as _},
    ops::Range,
};

use text_policy::{
    Budget, Context, Finding, Kind, Length, Profile, ProfileInput, ProfileResult, Refusal,
    Resource, Rule, SourceText, Verdict,
};

const SHORT_URL: &str = "https://a.cyou";
const LONG_URL: &str = "https://news.example.cyou:8443/path?q=rust#top";
const DUPLICATE_TAG_RANGES: [Range<usize>; 2] = [0..7, 7..14];

const BUDGET: Budget = Budget {
    input_bytes: 4096,
    work: 8192,
    findings: 100,
    output_bytes: 4096,
};

struct FixtureFinding<'a>(&'a Finding);

impl fmt::Debug for FixtureFinding<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Finding {
            source,
            kind,
            rule,
            text,
        } = self.0;
        assert_eq!(*text, SourceText::Input);
        let effect = if rule.is_some() || matches!(kind, Kind::XInvalidCharacter { .. }) {
            "Refusal"
        } else {
            "Observation"
        };
        if matches!(kind, Kind::HardBreak { .. }) {
            return write!(
                out,
                "Finding {{ source: {source:?}, kind: HardBreak, effect: {effect} }}"
            );
        }
        write!(
            out,
            "Finding {{ source: {source:?}, kind: {kind:?}, effect: {effect} }}"
        )
    }
}

// Keep comparing the preset reports in the format recorded at HEAD.
struct FixtureVerdict<'a>(&'a ProfileResult<'a>);

impl fmt::Debug for FixtureVerdict<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let result = self.0;
        match (&result.verdict, &result.refusal_source) {
            (Verdict::Refuse(Refusal::InvalidXCharacter { scalar }), Some(source)) => {
                write!(
                    out,
                    "Refuse(InvalidXCharacter {{ scalar: {scalar:?}, source: {source:?} }})"
                )
            }
            (Verdict::Refuse(Refusal::DestinationText { reason, text, .. }), Some(source)) => {
                let offset = match text {
                    SourceText::Input => 0,
                    SourceText::YouTubeTag(index) => {
                        DUPLICATE_TAG_RANGES.get(*index).unwrap().start
                    }
                    _ => return Err(fmt::Error),
                };
                let source = offset + source.start..offset + source.end;
                write!(
                    out,
                    "Refuse(DestinationText {{ reason: {reason:?}, source: {source:?} }})"
                )
            }
            (verdict, _) => verdict.fmt(out),
        }
    }
}

fn outcome(profile: &Profile, input: ProfileInput<'_>, budget: Budget) -> (bool, String) {
    match profile.apply(input, budget) {
        Ok(result) => (
            result.verdict != Verdict::Incomplete(Resource::Work),
            format!(
                "{:?} {:?}",
                FixtureVerdict(&result),
                result
                    .scan
                    .findings
                    .iter()
                    .map(FixtureFinding)
                    .collect::<Vec<_>>(),
            ),
        ),
        Err(error) => (true, format!("Err({error:?})")),
    }
}

fn sweep(profile: &Profile, input: ProfileInput<'_>, budget: Budget, name: &str) -> String {
    let mut snapshot = name.to_owned();
    let mut previous = String::new();
    for work in 0..=budget.work {
        let (complete, outcome) = outcome(profile, input, Budget { work, ..budget });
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

fn corpus(mut record: impl FnMut(&Profile, ProfileInput<'_>, Budget, &str)) {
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

#[test]
fn existing_presets_match_head_at_each_work_budget() {
    // Compare against the original preset section, including pass thresholds.
    // Checks that now decide earlier still owe the same report at HEAD's budget.
    let (presets, _) = include_str!("fixtures/work-budgets.txt")
        .split_once("\n\nTag followed by text\n")
        .unwrap();
    let mut expected = presets.split("\n\n");
    corpus(|profile, input, budget, name| {
        let expected = expected.next().unwrap();
        let actual = sweep(profile, input, budget, name);
        if matches!(
            name,
            "X invalid scalar after NFC"
                | "X overlength draft with a recounted prefix"
                | "YouTube duplicate explicit tags"
        ) {
            let (prefix, last) = expected.rsplit_once('\n').unwrap();
            let (head_work, head_outcome) = last.split_once(' ').unwrap();
            let (actual_prefix, last) = actual.rsplit_once('\n').unwrap();
            let (first_decision, _) = last.split_once(' ').unwrap();
            let head_work = head_work.parse().unwrap();
            assert!(first_decision.parse::<usize>().unwrap() < head_work);
            assert_eq!(actual_prefix, prefix);
            let (complete, actual_outcome) = outcome(
                profile,
                input,
                Budget {
                    work: head_work,
                    ..budget
                },
            );
            assert!(complete);
            assert_eq!(actual_outcome, head_outcome);
        } else {
            assert_eq!(actual, expected);
        }
    });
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
            let profile = Profile::named(id).unwrap();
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
                Verdict::Incomplete(Resource::Work),
                "{url} at {}",
                minimum - 1,
            );
            result
        });
        assert_eq!(x.destination_length, Some((Length::XWeighted, 23)));
        assert_eq!(
            mastodon.destination_length,
            Some((Length::MastodonWeighted, 23))
        );
    }
}

#[test]
fn youtube_tag_rules_exhaust_the_delimiter_budget_after_source_validation() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    let input = "a".repeat(100_000);
    let result = profile
        .apply(
            input.as_str(),
            Budget {
                input_bytes: input.len(),
                output_bytes: input.len(),
                work: 100_001,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(result.scan.scanned, 0..100_000);
    assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
}

#[test]
fn youtube_work_budget_covers_validation_and_omits_empty_prefixes() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    let ranges = vec![0..0; 1_000_000];
    let draft = ProfileInput::from("").with_context(Context::YouTubeTagRanges(&ranges));
    let result = profile
        .apply(
            draft,
            Budget {
                work: ranges.len() - 1,
                ..BUDGET
            },
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
    assert!(result.destination_length.is_none());
    let draft =
        ProfileInput::from("").with_context(Context::YouTubeTagRanges(ranges.get(..503).unwrap()));
    for work in [1508, 1509, 6519] {
        let result = profile.apply(draft, Budget { work, ..BUDGET }).unwrap();
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        if let Some(limit) = result.exceeded_limits.first() {
            assert!(!result.fitting_boundary_unavailable(limit));
            assert_eq!(result.fitting_boundary(limit), None);
            assert_eq!(result.fitting_tags(limit), None);
        } else {
            assert_eq!(
                result.unavailable_limit_count(),
                Some((Length::YouTubeTags, 500))
            );
        }
    }
}

#[test]
fn youtube_cr_repair_checks_lf_boundaries_within_the_profile_work_budget() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::Cr)
        .build()
        .unwrap();
    let input = "ab\rcd";
    let short = profile.apply(input, Budget { work: 95, ..BUDGET }).unwrap();
    assert_eq!(short.verdict, Verdict::Incomplete(Resource::Work));
    assert!(short.output.is_none());
    let exact = profile.apply(input, Budget { work: 96, ..BUDGET }).unwrap();
    assert_eq!(exact.verdict, Verdict::Pass);
    assert_eq!(exact.output.as_deref(), Some("ab\ncd"));
    assert_eq!(exact.youtube_tags_preserve_lf_boundaries(), Some(false));
    assert!(exact.counts.is_none());
}
