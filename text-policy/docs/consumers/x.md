# Check a standard X post in Rust

```rust
use text_policy::{Profile, Verdict};

let post = Profile::named("x-post@2026-12")?.apply(draft, budget)?;
if post.verdict == Verdict::Pass {
    let text = post.output.as_deref().expect("passing profile has output");
    // Submit text as the post body.
}
```

Apply `x-post@2026-12` to a standard post draft and submit the returned text on `Pass`. The preset repairs `non-nfc@1` to Unicode Normalization Form C (NFC) and checks the **280 weighted-character** limit using twitter-text 3.1.0 with its v3 configuration. [X character counting](https://docs.x.com/fundamentals/counting-characters) · [v3 configuration](https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/config/v3.json)

Use `--dest x` in the inspector to follow the latest preset. Add `--reject bidi-controls@1` if you also want to refuse direction controls. For a post that is too long, the inspector reports the longest fitting prefix ending at a counted boundary in the output. It rechecks the prefix because cutting can change whether text counts as a URL or emoji. [Inspector commands](../inspector.md#choose-an-operation) · [Rust budgets and results](../design.md)

## Read the weighted length

A recognized URL costs 23, a recognized emoji sequence costs 2, and other characters cost 1 or 2 depending on their Unicode value. For example, `https://example.com.` costs 24 because the final period is outside the URL. The family emoji sequence costs 2. `café` and `cafe\u{0301}` both cost 4 after NFC. [JavaScript parser](https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/parseTweet.js) · [URL extractor](https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/extractUrlsWithIndices.js)

The preset follows the pinned JavaScript validator for empty text and U+FEFF, U+FFFE and U+FFFF. It reports matching rules for a standard post body. For Premium longer posts or server-added reply mentions, use the target composer or the service's response. [Published counting rules](https://docs.x.com/fundamentals/counting-characters#special-cases) · [Create or edit post](https://docs.x.com/x-api/posts/create-post) · [Conformance results](../policies.md#destination-conformance)
