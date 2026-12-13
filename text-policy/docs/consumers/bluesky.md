# Check Bluesky post length and facet ranges in Rust

Check that the exact post text fits both **300 extended grapheme clusters and 3,000 UTF-8 bytes**. A grapheme cluster groups characters such as a letter and its combining accents. [Post schema](https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/feed/post.json) · [Lexicon string rules](https://atproto.com/specs/lexicon#string)

Apply `bluesky-post@2026-12` to the exact `app.bsky.feed.post.text` you will submit. The preset preserves the supplied spelling.

```rust
use text_policy::{Profile, Verdict};

let post = Profile::named("bluesky-post@2026-12")?.apply(draft, budget)?;
if post.verdict == Verdict::Pass
    && let Some(text) = post.output.as_deref().filter(|text| !text.is_empty())
{
    // Use text in a text-only post.
}
```

For a text-only post, also require nonempty text. The post schema allows empty text when the post has an embed. [Post schema](https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/feed/post.json)

One family emoji takes one grapheme and 25 UTF-8 bytes. At 120 copies the text reaches exactly 3,000 bytes. At 121 copies it fails even though it has only 121 graphemes. Count the decoded text, including visible link and mention labels. [SDK length examples](https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/packages/sdk/tests/rich-text.test.ts)

## Check the facet ranges

A facet marks the UTF-8 byte range of a link, mention or hashtag. Build ranges after editing or shortening links. For `😀 #tag`, the tag range is `5..9`. Supply the range of each facet, grouping features that share a range into the same facet. The preset checks that ranges are nonempty, lie on UTF-8 character boundaries inside the text and do not overlap. [Facet schema](https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/richtext/facet.json)

```rust
use text_policy::{Context, Profile, ProfileInput};

let ranges = [5..9];
let input = ProfileInput::from("😀 #tag").with_context(Context::BlueskyFacets(&ranges));
let post = Profile::named("bluesky-post@2026-12")?.apply(input, budget)?;
```

Use the ranges in `OutputContext::BlueskyFacets` with the passing output. The profile refuses a facet if a repair removes its text or crosses one of its boundaries.

Use the SDK's rich-text detector if you need candidate spans. Resolve a mention to the account's decentralized identifier (DID), and put the full URI in a link facet even if the display label is shorter. When writing to a Personal Data Server, set `validate: true` in `com.atproto.repo.createRecord` to require schema validation for the full record. The Lexicon leaves the grapheme segmentation version open, so check edge cases involving newly assigned characters against the receiving server. [SDK detector cases](https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/packages/sdk/tests/rich-text-detection.test.ts) · [Create-record API](https://github.com/bluesky-social/atproto/blob/36096fcbe5ff3d7239f1f917827d368b80c8dd01/lexicons/com/atproto/repo/createRecord.json) · [Conformance results](../destinations.md#destination-conformance)
