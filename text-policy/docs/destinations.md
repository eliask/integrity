# Platform presets

A preset freezes one platform’s documented limits and counting rules under a dated ID. Use a field profile or builder for an ordinary field. [Field profiles and rules](policies.md)

## Field guides

Choose a preset by field. Use the field guide for input, settings, formatting and limits on submission. [Preset table](#preset-ids)

- Posts on [Bluesky](consumers/bluesky.md), [LinkedIn](consumers/linkedin.md), [Mastodon](consumers/mastodon.md) and [X](consumers/x.md).
- Messages on [Telegram](consumers/telegram.md) and [Zulip](consumers/zulip.md).
- [Discourse topic titles and post bodies](consumers/discourse.md).
- [GitHub titles, descriptions and comments](consumers/github.md).
- [Hacker News fields and posting checks](consumers/hacker-news.md).
- [MediaWiki page titles](consumers/mediawiki.md).
- [YouTube video titles, descriptions and tags](consumers/youtube.md).

## Preset IDs

Use `Profile::named(id)` with a dated ID to keep the same rules across releases. A short alias follows the latest preset. Record the returned ID and Unicode version if you need to reproduce a decision. `Preset::destination_assurance` describes the source for the destination checks. Call `into_builder()` to add rules or a repertoire. Select at most one known destination ID.

| Dated ID | Latest alias | Rule | Destination assurance | Source |
| --- | --- | --- | --- | --- |
| `x-post@2026-12` | `x` | `non-nfc@1` repair, 280 weighted characters and the standard post text checks | Pinned reference implementation | [twitter-text 3.1.0 v3](https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/config/v3.json) |
| `bluesky-post@2026-12` | `bluesky` | 3,000 UTF-8 bytes and 300 grapheme clusters. Checks supplied facet ranges | Published specification | [Post lexicon](https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/feed/post.json) |
| `mastodon-status@2026-12` | `mastodon` | Stock 500 weighted graphemes for body plus warning. Uses Unicode 18 with the stock server's promotion rule and approximates body entity parsing. | Reference approximation | [5.0.1 validator](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb#L3-L43) · [5.0.1 extractor](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/lib/extractor.rb#L3-L39) |
| `mastodon-content-warning@2026-12` | `mastodon-content-warning` | Stock 500 graphemes after trimming, using Unicode 18. Use the status preset for the combined count. | Reference approximation | [5.0.1 validator](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb#L3-L43) · [Ruby 4.0.10 Unicode tables](https://github.com/ruby/ruby/tree/v4.0.10/enc/unicode/17.0.0) |
| `discourse-topic-title@2026-12` | `discourse-topic-title` | English default 15–255 scalars on the server-cleaned title for nonadministrators. | Pinned reference implementation | [v2026.11.0 settings](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/config/site_settings.yml#L1386-L1440) · [Title validator](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/topic_title_length_validator.rb#L12-L32) |
| `discourse-pm-title@2026-12` | `discourse-pm-title` | English default 2–255 scalars on the server-cleaned title for nonadministrators. | Pinned reference implementation | [v2026.11.0 settings](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/config/site_settings.yml#L1386-L1440) · [Title validator](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/topic_title_length_validator.rb#L12-L32) |
| `discourse-first-post@2026-12` | `discourse-first-post` | English defaults for an opening post without a featured link. Requires 20 scalars after minimum-length cleanup and allows 32,000 before it. | Pinned reference implementation | [v2026.11.0 settings](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/config/site_settings.yml#L1335-L1370) · [Body validator](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/stripped_length_validator.rb#L4-L33) · [Post validator](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/post_validator.rb#L41-L63) |
| `discourse-reply@2026-12` | `discourse-reply` | English default 20 scalars after minimum-length cleanup and 32,000 scalars before that cleanup | Pinned reference implementation | [v2026.11.0 settings](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/config/site_settings.yml#L1335-L1370) · [Body validator](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/stripped_length_validator.rb#L4-L33) |
| `discourse-pm-body@2026-12` | `discourse-pm-body` | English defaults for messages between people. Requires 10 scalars after minimum-length cleanup and allows 32,000 before it. | Pinned reference implementation | [v2026.11.0 settings](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/config/site_settings.yml#L1335-L1370) · [Body validator](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/stripped_length_validator.rb#L4-L33) · [Post validator](https://github.com/discourse/discourse/blob/d452f325649fb2daae49cdc103180b10a3bd0f14/lib/validators/post_validator.rb#L41-L63) |
| `zulip-message@2026-12` | `zulip-message` | 10,000 scalars after send-API trimming. Requires text and refuses U+0000 | Pinned reference implementation | [13.4 body rules](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/message.py#L213-L225) · [13.4 default](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zproject/default_settings.py#L700-L704) |
| `zulip-topic@2026-12` | `zulip-topic` | 60 scalars after send-API trimming. Refuses controls and noncharacters | Pinned reference implementation | [13.4 topic rules](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/string_validation.py#L8-L27) · [13.4 limit](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/models/constants.py#L1) |
| `mediawiki-title@2026-12` | `mediawiki-title` | 255 UTF-8 bytes and default local-key syntax for an editable page. Resolve colon-leading user keys on the target wiki first. | Pinned reference implementation | [1.46.0 local-key rules](https://github.com/wikimedia/mediawiki/blob/63da3569472b40c3be833d392b7ce1843a5cbf62/includes/Title/TitleParser.php#L303-L349) · [IP title handling](https://github.com/wikimedia/mediawiki/blob/63da3569472b40c3be833d392b7ce1843a5cbf62/includes/Title/TitleParser.php#L363-L379) |
| `telegram-message@2026-12` | `telegram-message` | 32,768 raw UTF-8 bytes and 1–4,096 cleaned scalars for literal text | Authoritative API | [Bot API sendMessage](https://core.telegram.org/bots/api#sendmessage) · [10.5 byte guard](https://github.com/tdlib/telegram-bot-api/blob/5df614c91dab8662cfbb24a501ec89949fdcfebb/telegram-bot-api/Client.cpp#L12550-L12559) · [TDLib default](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/OptionManager.cpp#L218) |
| `telegram-caption@2026-12` | `telegram-caption` | 32,768 raw UTF-8 bytes and 0–1,024 scalars after bot caption cleanup, which retains nonbreaking spaces | Authoritative API | [Bot API sendPhoto](https://core.telegram.org/bots/api#sendphoto) · [10.5 byte guard](https://github.com/tdlib/telegram-bot-api/blob/5df614c91dab8662cfbb24a501ec89949fdcfebb/telegram-bot-api/Client.cpp#L12550-L12559) · [TDLib caption length check](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageContent.cpp#L5868-L5873) · [TDLib default](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/OptionManager.cpp#L112) |
| `youtube-title@2026-12` | `youtube-title` | Nonempty title, up to 100 scalars, without angle brackets. The API leaves the character unit unspecified. | Authoritative API | [Data API v3 title](https://github.com/googleapis/google-api-go-client/blob/f1f1623ae591f34adc95b3f6879f26b44baf761f/youtube/v3/youtube-api.json#L12423) |
| `youtube-description@2026-12` | `youtube-description` | 5,000 UTF-8 bytes without angle brackets, using the upload contract | Authoritative API | [Required upload functionality](https://developers.google.com/youtube/terms/required-minimum-functionality#uploading_videos) · [Data API v3 description](https://github.com/googleapis/google-api-go-client/blob/f1f1623ae591f34adc95b3f6879f26b44baf761f/youtube/v3/youtube-api.json#L12383) |
| `youtube-tags@2026-12` | `youtube-tags` | 500 scalars including separators and quotes for spaces. Refuses documented discard cases it can identify | Authoritative API | [Data API v3 tags](https://github.com/googleapis/google-api-go-client/blob/f1f1623ae591f34adc95b3f6879f26b44baf761f/youtube/v3/youtube-api.json#L12412) |
| `github-issue-title@2026-12` | `github-issue-title` | Nonblank, single line, 256-byte draft budget | Empirical | [Issue create schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L88065-L88085) · [Reported boundary](https://github.com/dead-claudia/github-limits/blob/99e6a1929a3b369b436e81051c4af049e0455064/README.md#issue-title) |
| `github-issue-body@2026-12` | `github-issue-body` | 65,536-scalar create budget | Empirical | [Issue create schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L88065-L88085) · [Create observations](https://github.com/sluiceway/sluiceway/issues/17#issuecomment-5756767650) |
| `github-issue-edit-body@2026-12` | `github-issue-edit-body` | 262,144-byte REST edit budget | Empirical | [Issue edit schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L89078-L89099) · [REST edit observations](https://github.com/sluiceway/sluiceway/issues/17#issuecomment-5756767650) |
| `github-pr-title@2026-12` | `github-pr-title` | UTF-8 and counts only. Schema leaves content limits unspecified | Authoritative API | [PR create schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L96060-L96108) |
| `github-pr-body@2026-12` | `github-pr-body` | 65,536-scalar create budget | Empirical | [PR create schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L96060-L96089) · [Reported create error](https://github.com/orgs/community/discussions/27190) |
| `github-comment@2026-12` | `github-comment` | UTF-8 and counts only. Schema leaves content limits unspecified | Authoritative API | [Conversation comment schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L90660-L90673) |
| `github-review-comment@2026-12` | `github-review-comment` | UTF-8 and counts only. Schema leaves content limits unspecified | Authoritative API | [Review comment schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L97044-L97110) |
| `hacker-news-title@2026-12` | `hn-title` | Nonblank text within an 80-UTF-16-unit draft budget | Empirical | [Moderator’s 80-character limit](https://news.ycombinator.com/item?id=47404056) |
| `hacker-news-show-body@2026-12` | `hn-show-body` | Stops at the 3,800-byte review threshold | Empirical | [Reported 4,000-character limit](https://news.ycombinator.com/item?id=29624632) |
| `hacker-news-ask-body@2026-12` | `hn-ask-body` | Stops at the 3,800-byte review threshold | Empirical | [Reported 4,000-character limit](https://news.ycombinator.com/item?id=29624632) |
| `hacker-news-tell-body@2026-12` | `hn-tell-body` | Stops at the 3,800-byte review threshold | Empirical | [Reported 4,000-character limit](https://news.ycombinator.com/item?id=29624632) |
| `hacker-news-comment@2026-12` | `hn-comment` | UTF-8 and counts only. No measured field boundary | Empirical | [Stored comment](https://hacker-news.firebaseio.com/v0/item/46619966.json) |
| `hacker-news-about@2026-12` | `hn-about` | UTF-8 and counts only. No measured field boundary | Empirical | [Profile example](https://news.ycombinator.com/user?id=simonw) |
| `hacker-news-url@2026-12` | `hn-url` | UTF-8 and counts only. No measured field boundary | Empirical | [Redirect report](https://news.ycombinator.com/item?id=32802746) |
| `linkedin-post@2026-12` | `linkedin-post` | 3,000 UTF-16 units on the supplied draft. Modern Posts API counting is unspecified | Empirical | [Legacy UGC Post API](https://learn.microsoft.com/en-us/linkedin/compliance/integrations/shares/ugc-post-api#create-ugc-posts) · [2026-10 Posts API errors](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-10#api-error-details) |
| `linkedin-comment@2026-12` | `linkedin-comment` | UTF-8 and counts only. Comment length and mention offsets are unspecified | Empirical | [2026-10 Comments API](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/comments-api?view=li-lms-2026-10#common-creation-errors) |

## Check a draft with the inspector

Pass a dated ID such as `--dest x-post@2026-12` to keep that preset across upgrades. Add `--reject ID` or `--repair ID` to select rules and run `text-inspect --help` for destination aliases. [Inspector commands](inspector.md#choose-an-operation)

| Arguments | Result |
| --- | --- |
| `--dest bluesky FILE` | Check a Bluesky post's byte and grapheme limits |
| `--dest mastodon --content-warning 'Spoilers' FILE` | Check the combined length of a status body and its warning. Add `--mastodon-quote` for quote posts. |
| `--dest youtube-tags FILE` | Check a list with one tag per LF-delimited line |

Added rules check both Mastodon fields and each YouTube tag. A refusal names the content warning or tag when the match is there. Its byte range starts at the beginning of that field.

## Supply context and use the output

Use `ProfileInput::with_context` to attach Bluesky facet ranges, a Mastodon warning or quote flag, or explicit YouTube tag ranges. Supplying a context with another preset or with a profile that has no destination returns `Error::ContextMismatch`. [Bluesky](consumers/bluesky.md#check-the-facet-ranges) · [Mastodon](consumers/mastodon.md) · [YouTube](consumers/youtube.md#tags)

The profile validates the input and ranges, fills in the destination’s empty context when omitted, checks each field in destination order, and runs cross-field checks before assembling passing output. The input cap must cover the Mastodon warning and any raw warning bytes must be valid UTF-8 before the body scan starts. [Field profile pipeline](design.md)

The output cap covers the assembled candidate, including the Mastodon warning. Each field has the full `output_bytes` allowance for repair scratch and all fields share the work budget. [Processing budgets](design.md#set-processing-budgets)

`output_context` carries side fields and ranges that go with accepted `output`. `OutputContext::MastodonStatus` carries the warning and quote flag. `OutputContext::BlueskyFacets` carries facet ranges. `OutputContext::YouTubeTagRanges` carries ranges for explicit tag input or a repaired LF-delimited list. Slice `output` at each range to recover the tag array, including empty tags or tags with embedded LF. For an unchanged LF-delimited list, split `output` at LF as you did for the input. On a refusal, `refused_candidate_context` carries available side fields and ranges for diagnostics.

When the destination uses a different measurement, `destination_length` gives its unit and count, such as X’s weighted count or Mastodon’s combined count. Ordinary length limits apply to the main output. `SourceText::YouTubeTag(index)` gives the zero-based tag index and its range starts at byte zero of that tag. [Locate a finding](design.md#locate-a-finding)

A fitting prefix contains text after the destination’s edge trimming. Cutting can change whether a URL is recognized, so a later prefix can also fit. Cuts end at a grapheme boundary when the destination counts graphemes. Destinations can further restrict cuts to boundaries such as the end of a complete X URL or YouTube tag. [Length limit results](design.md#choose-a-count)

## Destination conformance

Comparisons on 2026-12-11 used verified upstream code, test vectors or API documentation. The API comparisons used the documented rules and schema locally.

| Presets | Upstream | Cases | Disagreements |
| --- | --- | ---: | --- |
| Mastodon status and warning | Mastodon 5.0.1, Ruby 4.0.10, uts58 0.2.6, public_suffix 7.1.0, simpleidn 0.3.0 | 794 | 10. Six grapheme counts, including four of 766 Unicode 17 vectors, three URL counts and one mention count differed. Three changed the verdict. |
| Discourse titles and bodies | Discourse v2026.11.0 settings and server length validators | 28 | 0 |
| Zulip message and topic | Zulip 13.4 body normalization, topic character check and truncation | 16 | 0 |
| MediaWiki title | MediaWiki 1.46.0 local-key vectors, including a normalized IPv6 user key | 24 | 0 |
| Telegram message and caption | Bot API 10.5 raw byte guard and TDLib 1.8.71 defaults and bot caption cleanup | 16 | 0 |
| YouTube title, description and tags | Data API v3 discovery revision 20261204 | 14 | 0. Covers the title maximum, angle brackets and tag rules. The hand-written tests cover the upload contract's description byte limit. |
| GitHub titles, bodies and comments | Pinned REST API schema | 15 | 0. Includes the issue edit schema and empty and whitespace-only bodies. The hand-written tests cover the empirical 262,144-byte edit boundary. |
| Hacker News title, bodies, comment, about and URL | Public posts and reports | 0 | No independently runnable publishing oracle. The moderator reported 80 characters on 2026-03-16. A submitter reported cutting a body to about 4,000 characters on 2021-12-20. The preset uses draft thresholds. |
| LinkedIn post and comment | Legacy UGC Post API and 2026-10 Posts and Comments APIs | 0 | No independently runnable publishing oracle. The legacy API published 3,000 characters in 2023. The modern API leaves its counting unit and the comment limit unspecified. |
| X post | twitter-text 3.1.0 v3, 24 weight and validity cases and 108 URL extraction cases | 132 | 0 |
| Bluesky post | Pinned post lexicon, AT Protocol interop records and Bluesky SDK facet vectors | 10 | 0 |

Check close Mastodon results on the target instance. The presets use Unicode 18, while Mastodon 5.0.1 uses Ruby's Unicode 17 segmentation. For example, 251 copies of a Hebrew alef followed by U+05C8 pass locally at 251 and fail on the server at 502. The status preset discounts mentions at the start of the body or after whitespace or known ASCII separators. After an em dash it can refuse a status the server accepts. The preset counts `https://co.uk/example` as 23 and Mastodon counts it as 21. After 477 ASCII letters and a space, that changes the verdict from a local refusal at 501 to a server pass at 499. [Mastodon guide](consumers/mastodon.md)

Reproduce these comparisons with the offline runner. [Run destination conformance](../tools/README.md#compare-destination-presets)
