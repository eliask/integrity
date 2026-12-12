# Text field profiles, rules and destination presets

Use `prose@1` for multiline body text and `label@1` for single-line titles and names. Select the writing-system packs your field needs. Use a dated preset when a destination defines its own submission requirements. [Rust API](design.md) · [Inspector commands](inspector.md#choose-an-operation)

## Field profiles

Resolve a field with `Profile::field("prose@1", Pack::Latin)` or `Profile::field("label@1", Pack::Latin)`. Pass a non-empty set of packs. To cap length at runtime, call `profile.limit(unit, max)`. The field keeps its frozen ID and the lowest cap for each unit applies. Calling `into_builder()` gives an ad hoc profile builder with the selected rules, packs and limits.

`prose@1` assumes each LF produces a line break and intra-line spacing and indentation are visible. `label@1` assumes compact single-line rendering that trims edges and displays one space between words. Choose a profile for the renderer that displays the field. [Hidden channels in whitespace](#hidden-channels-in-whitespace)

| Rule | Action and reason for inclusion |
| --- | --- |
| `cr@1` | Both repair CRLF and lone CR to LF so a copied line ending has one spelling. |
| `paste-debris@1` | Both remove four enumerated paste artifacts whose formatting effects these fields give up. |
| `space-variants@1` | Both use ordinary spaces where variable widths and non-breaking spacing are dispensable. |
| `hyphen-variants@1` | Both use ASCII hyphens where retaining non-breaking hyphens is unnecessary. |
| `non-nfc@1` | Both normalize after the guard so canonically equivalent allowed spellings give the same output. |
| `repertoire@1` | Both reject characters and mark sequences beyond the selected writing systems. |
| `bidi-controls@1` | Both reject author-supplied direction overrides, isolates and marks. Direction handling belongs to the renderer. |
| `invisibles@1` | Both reject invisible format and default-ignorable characters outside the rule's reviewed contexts. |
| `controls-except-tab-lf@1` | Both reject other C0 and C1 control functions after line-ending repair. The repertoire rejects any remaining TAB. |
| `tag-payloads@1` | Both reject unexplained invisible tag runs and identify the payload as a unit. |
| `private-use@1` | Both reject glyph assignments whose meaning depends on a local font or agreement. |
| `unassigned@1` | Both reject unassigned scalars and reserved noncharacters, since their use as text is undefined. |
| `styled-alphanumerics@1` | Both reject encoded typographic styles where ordinary letter and digit spellings suffice. |
| `line-end-whitespace@1` | Prose trims whitespace at line ends where the renderer discards it. Leading indentation and interior spacing remain available. Markdown uses trailing spaces as syntax and needs a separate policy. |
| `outer-whitespace@1` | Labels trim edge whitespace, including edge line breaks, where the renderer discards the padding. |
| `line-breaks@1` | Labels reject remaining hard breaks because the field occupies one line. |
| `repeated-spaces@1` | Labels reject repeated interior spaces where collapsing them would hide additional spellings. |

## Writing-system packs

`repertoire@1` rejects text outside the union of the selected packs. Use `Profile::builder().allow(Pack::Latin)` for a custom profile or pass a `PackSet` union. Repeating a pack has no effect. Pack IDs are reported in sorted order. The guard checks after enumerated repairs and before NFC, then the candidate must pass the same rule.

| Shared by every pack | Reason |
| --- | --- |
| ASCII space and digits | Ordinary word spacing and decimal numbers. |
| ASCII punctuation and symbols | Basic punctuation, operators and literal syntax. |
| LF | One spelling for a multiline break. |
| Curly quotes `‘ ’ ‚ “ ” „` and guillemets `« » ‹ ›` | Quotation and apostrophe conventions across languages. |
| En and em dash and ellipsis `…` | Ranges, interruptions and omitted text. |
| Inverted `¿ ¡` | Opening marks in Spanish. |
| `€ £ ° § ·` | Currency, degrees, section references and middle-dot orthography. |

TAB is outside the shared set because HTML collapses it like a space. CR is outside the shared set because `cr@1` repairs CRLF and lone CR to LF. Other digits, emoji and additional Common symbols are candidates for later packs. [Hidden channels in whitespace](#hidden-channels-in-whitespace)

| Additional members of `latin@1` | Reason |
| --- | --- |
| Unicode letters (`L*`) with primary script Latin | Covers Latin orthographies while keeping Common and Inherited closed by default. |
| Ordinals `ª º` | Keep the letters used in conventional ordinal abbreviations. |
| Ordinary compatibility letters such as Dutch `Ĳ` | Preserve orthographic letters with established uses. |
| Generated base-and-mark spellings | Admit accents and stacks that are the canonical decompositions of admitted letters. |

The letter set excludes default ignorables and letters tagged `<font>`, `<super>`, `<sub>`, `<circle>`, `<square>`, `<wide>` or `<narrow>`, with the ordinal exceptions above. Hawaiian ʻokina (U+02BB, Script=Common) is a known gap. [UnicodeData.txt](../tools/ucd-18.0.0/UnicodeData.txt) · [Scripts.txt](../tools/ucd-18.0.0/Scripts.txt) · [DerivedCoreProperties.txt](../tools/ucd-18.0.0/DerivedCoreProperties.txt)

An admitted base followed by marks in the same grapheme cluster must match a generated spelling in canonical decomposition (NFD). Each mark must have a script compatible with the base, using `Script_Extensions` where present. Common and Inherited marks without explicit extensions still require an exact generated spelling. Both `é` and `e\u{0301}` pass. An invalid stack is reported over the base and its entire mark run. A detached run, such as marks immediately after a line break, is refused at the first mark and reported over the marks when the full range is available. An outside scalar is reported at its own byte range. [ScriptExtensions.txt](../tools/ucd-18.0.0/ScriptExtensions.txt)

## Destination presets

Use `Profile::named(id)` with a dated ID to keep the preset fixed. An alias follows the latest preset. Destination assurance describes the source for the destination checks. Use the field guide for settings, formatting and write-path limits. [Run destination conformance](../tools/README.md#compare-destination-presets)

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

### Destination conformance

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

## First-principles rules

Choose one action per rule. Repeating the same action has no effect, and overlapping rules can each report a finding. Use `limit(Unit, max)` to set a length limit. Build errors identify conflicting actions, rules without repairs, duplicate limits and invalid destination selections. Select at most one known destination ID. [`build` in profile.rs](../src/profile.rs)

After bounding the input, the profile runs selected repairs in order from `cr@1` through `paste-debris@1`, `space-variants@1`, `hyphen-variants@1`, `emoji@1`, `line-end-whitespace@1` and `outer-whitespace@1`. This handles line endings and paste variants before emoji removal and lets trimming see any whitespace exposed by deletion. The guard checks every rejected rule on that text before NFC. The output must pass every rule. [Pipeline and result](design.md)

At each check, the first matching rule in the table supplies the deciding finding. Control, invisible and line-break rules precede the paste rules. Paste character matches take precedence over layout so a specific character can explain the refusal. Line-end whitespace comes before outer whitespace so a trailing run is identified by its line position. Both come before repeated spaces so a run to trim is identified first. Repertoire comes last so a more specific rule can explain the refusal.

CLDR is Unicode's Common Locale Data Repository. Its region and subdivision codes validate flag tag sequences.

| Rule | Matches | Repair | Data |
| --- | --- | --- | --- |
| `tag-payloads@1` | Unexplained tag payloads | | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `emoji@1` | Emoji spellings defined below | Remove matched grapheme clusters | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `bidi-controls@1` | Unicode direction controls | | Unicode 18.0.0 |
| `invisibles@1` | Format and default-ignorable characters outside the allowed contexts below | | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `controls@1` | All Unicode control characters (`Cc`) | | Unicode 18.0.0 |
| `controls-except-tab-lf@1` | Unicode control characters other than TAB, LF and CRLF | | Unicode 18.0.0 |
| `styled-alphanumerics@1` | Letters and digits encoded using selected compatibility styles | | Unicode 18.0.0 |
| `private-use@1` | Private-use scalars (`Co`) | | Unicode 18.0.0 |
| `unassigned@1` | Unassigned scalars (`Cn`), including noncharacters | | Unicode 18.0.0 |
| `non-nfc@1` | Text that differs from its Unicode Normalization Form C (NFC) spelling | Normalize to NFC | Unicode 18.0.0 |
| `cr@1` | Carriage return (CR), alone or followed by line feed (LF) | Replace with one LF | Fixed scalar set |
| `line-breaks@1` | Hard line breaks | | Fixed scalar set |
| `paste-debris@1` | U+00AD, U+200B, U+2060 and U+FEFF | Delete each match | Fixed scalar set |
| `space-variants@1` | U+00A0, U+2000–U+200A, U+202F and U+205F | Replace each with U+0020 SPACE | Fixed scalar set |
| `hyphen-variants@1` | U+2010 and U+2011 | Replace each with `-` (U+002D) | Fixed scalar set |
| `line-end-whitespace@1` | Horizontal whitespace immediately before a hard line break or at field end | Delete each run | Unicode 18.0.0 |
| `outer-whitespace@1` | Leading and trailing `White_Space` | Trim each edge run | Unicode 18.0.0 |
| `repeated-spaces@1` | A run of two or more horizontal whitespace characters | | Unicode 18.0.0 |
| `repertoire@1` | Scalars and combining sequences outside the selected pack union | | [Writing-system packs](#writing-system-packs) |

A change to accepted spellings, finding boundaries or repaired output requires a new rule ID. [Unicode input digests](../tools/ucd-18.0.0/SHA256SUMS)

## Hidden tag payloads

Unicode tag characters encode ASCII and usually stay invisible. A payload is a maximal run of U+E0020–U+E007E. `tag-payloads@1` refuses the run at its original byte range except in two contexts.

- A black flag U+1F3F4 immediately followed by the payload and U+E007F CANCEL TAG. Subtract U+E0000 from each payload scalar to get ASCII. The result must be a lowercase subdivision ID such as `usca` or a three-digit region code with CLDR status `regular`, `deprecated` or `macroregion`. The sequence has at most 32 scalars including its base and terminator. [Emoji Annex C](https://www.unicode.org/reports/tr51/tr51-31.html#valid-emoji-tag-sequences)
- U+E0001 LANGUAGE TAG immediately before a payload whose entire ASCII spelling matches `[A-Za-z]{1,8}(-[A-Za-z0-9]{1,8})*`. For example, a legacy tag spelling `ja-JP` can precede Japanese text. [Unicode 18 `23.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

The language and cancellation markers themselves pass. So do controls that affect text direction or join letters, variation selectors that choose a glyph form, and other format characters such as zero-width break hints and byte-order marks. Use inspection when the supplied text is a fragment or deliberately quotes a bare payload. [Directional formatting](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters) · [Special characters](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

## Emoji matching and removal

`emoji@1` matches the Unicode repertoire recommended for general interchange (RGI), valid flag tag sequences, registered emoji-presentation pairs, and multi-scalar minimally qualified or unqualified entries in the Emoji 18 test data. Both keycap spellings and standalone skin-tone or hair components from `Basic_Emoji` count. Plain digits, bare © and a lone regional indicator pass. [Emoji definitions](https://www.unicode.org/reports/tr51/tr51-31.html#Definitions) · [Emoji 18 spellings](../tools/ucd-18.0.0/emoji-test.txt)

Matching is bounded by the grapheme cluster, the group of characters Unicode treats as one text unit. A cluster of recognized elements separated by U+200D ZERO WIDTH JOINER can match in full. Otherwise, the check takes the longest match starting at each position and skips both scalars of every registered text-presentation pair ending in U+FE0E. [Presentation pairs](../tools/ucd-18.0.0/emoji-variation-sequences.txt) · [Grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

Repairing `emoji@1` deletes a cluster only if one match covers it in full. An attached combining mark can leave a partial match and cause `SplitsGrapheme`. [`matches` in emoji.rs](../src/emoji.rs)

## Copy-paste repairs and spacing

`paste-debris@1` matches each U+00AD SOFT HYPHEN, U+200B ZERO WIDTH SPACE, U+2060 WORD JOINER and U+FEFF ZERO WIDTH NO-BREAK SPACE, also used as a byte-order mark. Enable deletion for fields where these characters are paste debris. Soft hyphens carry hyphenation points, zero-width space marks word breaks in Thai and Khmer, and word joiner prevents a line break. A pasted byte-order mark can occur at the start of the field.

`space-variants@1` folds each U+00A0, U+2000–U+200A, U+202F and U+205F to U+0020 SPACE. Enable it when the field can give up spacing widths and non-breaking behavior, including the no-break space in `10\u{00A0}000`. U+3000 IDEOGRAPHIC SPACE keeps its full width under this rule.

`hyphen-variants@1` folds each U+2010 HYPHEN and U+2011 NON-BREAKING HYPHEN to `-`. Enable it when the field accepts ASCII hyphens and can give up the non-breaking behavior of U+2011, as in some pasted phone numbers.

Horizontal whitespace is Unicode `White_Space` excluding LF, VT, FF, CR, U+0085, U+2028 and U+2029. It includes tabs and U+3000 IDEOGRAPHIC SPACE. [Unicode 18.0.0 `White_Space`](../tools/ucd-18.0.0/PropList.txt)

`line-end-whitespace@1` matches each horizontal whitespace run immediately before a hard line break or at the end of the field. Repair suits renderers that show each line break as a break and discard the whitespace before it, such as plain text. It preserves leading indentation such as Japanese U+3000 paragraph indents. Normal HTML flow renders a line break as a space and keeps U+3000 and U+00A0, so there repair narrows a visible gap. In CommonMark prose, two or more trailing spaces can create a hard line break. Reject `line-end-whitespace@1` for Markdown fields so the author can decide how to preserve the break. [CommonMark 0.31.2 hard line breaks](https://spec.commonmark.org/0.31.2/#hard-line-breaks)

`outer-whitespace@1` suits single-line labels. It matches leading and trailing runs of Unicode `White_Space`, including U+3000. A field made entirely of whitespace has one match.

`repeated-spaces@1` rejects runs of two or more horizontal whitespace characters, including mixed runs such as `" \u{3000}"`. Enable it for single-spaced fields such as compact labels.

A repair gives `ChangesGraphemeSegmentation` if it changes grapheme boundaries outside the repaired span. This can happen when deleting the zero-width space from `e\u{200B}\u{0301}`, attempting to trim the space with an attached accent in `"a \u{0301}\n"`, or removing 😀 from `🇫😀🇮`. The conflict gives the original byte ranges involved. [`check_segmentation` in rewrite.rs](../src/profile/rewrite.rs)

### Hidden channels in whitespace

A few-bit bound on hidden choices requires field limits and a profile that rules out spellings the target renderer shows identically. Default HTML collapses tabs and repeated spaces and can render a line break as a space. Use a repertoire that refuses TAB and match the profile to the field's whitespace rendering. Visible choices such as wording or a wider U+3000 can still carry information. [CSS white-space processing](https://www.w3.org/TR/2016/WD-CSS22-20160412/text.html#white-space-model)

## Bidirectional controls

`bidi-controls@1` refuses each Unicode `Bidi_Control`, including directional marks, embeddings, overrides and isolates. Arabic and Hebrew letters pass. A renderer can supply isolation around the field. [Unicode property list](../tools/ucd-18.0.0/PropList.txt) · [Directional formatting](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters)

## Invisibles and format characters

`invisibles@1` refuses characters in the Unicode format category (`General_Category=Cf`) or with the `Default_Ignorable_Code_Point` property, except in the contexts below. Examples include zero-width space, soft hyphen, byte-order marks and combining grapheme joiner. The format category also covers visible signs such as the Arabic number signs. [Unicode character data](../tools/ucd-18.0.0/UnicodeData.txt) · [Derived properties](../tools/ucd-18.0.0/DerivedCoreProperties.txt)

- Listed Emoji 18 spellings, registered emoji variation pairs (including text presentation) and valid flag tag sequences must each cover the whole grapheme cluster to qualify. The check refuses bare selectors, unlisted emoji chains and legacy language tags. Each refused tag payload has one finding over its full run. [Emoji test data](../tools/ucd-18.0.0/emoji-test.txt) · [Variation pairs](../tools/ucd-18.0.0/emoji-variation-sequences.txt) · [Flag criteria](#hidden-tag-payloads)
- U+200C ZERO WIDTH NON-JOINER (ZWNJ) and U+200D ZERO WIDTH JOINER (ZWJ) pass immediately after a character with `Canonical_Combining_Class=Virama` (9). Virama marks suppress an implicit vowel. ZWNJ also passes between a left- or dual-joining character and a right- or dual-joining character, skipping characters of joining type `Transparent`, such as Arabic vowel marks, on either side. For example, Persian `می\u{200C}خواهم` passes. [RFC 5892, Appendix A.1 and A.2](https://www.rfc-editor.org/rfc/rfc5892.html#appendix-A.1) · [Unicode joining types](../tools/ucd-18.0.0/DerivedJoiningType.txt)

Reject `emoji@1` if the field also refuses emoji.

## Control characters

`controls@1` refuses every scalar in Unicode category `Cc`, including TAB, LF, CR, DEL and the C1 controls. Use `controls-except-tab-lf@1` when the field needs tabs and line breaks. It allows TAB and LF, plus CR immediately before LF. A lone CR is refused at its own byte range. [Unicode character data](../tools/ucd-18.0.0/UnicodeData.txt)

Use `cr@1` with `controls-except-tab-lf@1` to require LF line endings. Repairing `cr@1` converts CR and CRLF before the control rule checks the candidate.

## Styled alphanumerics

`styled-alphanumerics@1` refuses a scalar if its Unicode compatibility decomposition has a `<font>`, `<super>`, `<sub>`, `<circle>` or `<square>` tag and contains a letter or decimal digit. Findings give the scalar and tag. This catches spellings such as 𝐀 and ①. Ordinals ª and º, trademark ™ and information sign ℹ are allowed. Use this check for fields that can give up styled characters used in mathematics or phonetic text. [Unicode character data](../tools/ucd-18.0.0/UnicodeData.txt)

## Private-use and unassigned scalars

`private-use@1` matches private-use scalars (`Co`). `unassigned@1` matches category `Cn`, including reserved noncharacters. Inspection names the two categories and identifies noncharacters separately. [Unicode character data](../tools/ucd-18.0.0/UnicodeData.txt) · [Noncharacter property](../tools/ucd-18.0.0/PropList.txt)

## Normalization and lines

NFC gives canonically equivalent spellings the same representation. A `non-nfc@1` finding covers the original segment whose NFC differs. Segments split before a scalar with combining class zero and `NFC_Quick_Check=Yes`. The repair performs canonical decomposition, ordering and composition, including Hangul. Reordering or composing marks can change which character precedes a joiner. The guard and the final check preserve the `invisibles@1` requirement on both spellings. [Unicode normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

`cr@1` reports a CR followed by an LF (CRLF) or a lone CR as one span. The repair replaces each with a single LF. `line-breaks@1` matches CRLF once and also matches LF, vertical tab, form feed, CR, NEXT LINE (U+0085), line separator and paragraph separator. Decide how to join lines in the caller. [Unicode line-break data](../tools/ucd-18.0.0/LineBreak.txt)
