# Check a Mastodon status against your instance's limit

Fetch the posting server's limits and count the body together with its content warning. Stock Mastodon 5.0.1 allows 500 weighted characters and charges 23 for each recognized web URL in the body. A recognized remote mention such as `@alice@example.com` counts as `@alice`, or six characters. [Instance settings](https://docs.joinmastodon.org/entities/Instance/#statuses) · [5.0.1 validator](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb)

Check the body and warning together against the stock 500-grapheme limit. Confirm close calls on the target instance because grapheme and entity parsing differences can change the verdict. Use `mastodon-content-warning@2026-12` to count a warning in isolation. Set `quote: true` for a quote post. Added rules check both texts and the destination counts the repaired fields. [5.0.1 validator](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb#L3-L43) · [Preset comparisons](../destinations.md#destination-conformance)

```rust
use text_policy::{Context, OutputContext, Profile, ProfileInput, Verdict};

let draft = ProfileInput::from(body).with_context(Context::MastodonStatus {
    warning: Some(warning),
    quote: false,
});
let result = Profile::named("mastodon-status@2026-12")?.apply(draft, budget)?;
if result.verdict == Verdict::Pass
    && let Some(OutputContext::MastodonStatus { warning, .. }) = &result.output_context
{
    // Check the target instance, then submit result.output and warning.
}
```

## Count the body and content warning

Read `configuration.statuses.max_characters` and `configuration.statuses.characters_reserved_per_url` from `GET /api/v2/instance`. Submit the plain-text fields as `status` and `spoiler_text` to `POST /api/v1/statuses`. Use the 5.0.1 server validator and its span extraction rules when reproducing that release's count. [Instance API](https://docs.joinmastodon.org/methods/instance/#v2) · [Post API](https://docs.joinmastodon.org/methods/statuses/#create) · [5.0.1 extractor](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/lib/extractor.rb)

1. Before trimming, the posting service moves a nonblank warning into a blank body for a post without a quote. Empty text and text made entirely of Unicode whitespace are blank. A post with media or a quote can have a blank body. [Posting service](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/services/post_status_service.rb)
2. The model strips U+0000, U+0009–U+000D and U+0020 from both field edges. [Status model](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/models/status.rb)
3. The validator treats a blank body as empty. In the counting copy of the body, replace each extracted HTTP(S) URL with its fixed weight and retain the local `@name` from each recognized remote mention. Append the rewritten body directly to the ordinary warning text and count Unicode 17 extended grapheme clusters, groups such as a base letter plus its accents. A leading combining mark in the body can join the warning's last character. `:party_parrot:` counts as 14 graphemes in isolation in either field. The limit is inclusive. Overflow returns HTTP 422 and leaves the submitted text untruncated. [5.0.1 validator](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb) · [API validation response](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/controllers/concerns/api/error_handling.rb)

Bare domains count as typed. The stock extractor caps URL spans at 4,096 Unicode scalars, or individual character values, and mention domains at 253. Resolved addresses can be rewritten before validation, and even an unresolved mention can receive the syntax-based discount. [5.0.1 extractor](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/lib/extractor.rb) · [Mention resolution](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/services/process_mentions_service.rb)

The web counter is an estimate. For example, the 5.0.1 web counter leaves `@arnt@invalid` at 13, while the server's syntax counts it as `@arnt`, or five. The web counter hard-codes the URL weight to 23. [Web counter](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/javascript/mastodon/features/compose/util/counter.ts) · [Validator tests](https://github.com/mastodon/mastodon/blob/v5.0.1/spec/validators/status_length_validator_spec.rb)

## Check the published result

Mastodon escapes local body markup, formats line breaks and turns recognized entities into links. A single internal line break becomes `<br />`. Two or more start a paragraph. A displayed URL can shorten while keeping its full target. The formatter can link `xmpp:` and `magnet:` text at ordinary weight. A resolved mention normally displays as `@name`, with the domain shown if names collide. [Local formatter](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/lib/text_formatter.rb) · [5.0.1 extractor](https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/lib/extractor.rb)

Use `GET /api/v1/custom_emojis` for enabled local emoji marked visible in the picker. Typed shortcodes can also match enabled emoji hidden from that list. `Status.content` contains rendered HTML with the shortcodes as text. `Status.emojis` carries the shortcode and image URLs clients use for those shortcodes, and `spoiler_text` stays plain text. Read the status source when comparing editable text with the rendered body. [Custom emoji API](https://docs.joinmastodon.org/methods/instance/custom_emojis/) · [Status fields](https://docs.joinmastodon.org/entities/Status/) · [Status source API](https://docs.joinmastodon.org/methods/statuses/#source)
