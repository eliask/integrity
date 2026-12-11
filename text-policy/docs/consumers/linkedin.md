# Encode LinkedIn API posts and comments

```rust
use text_policy::{Profile, Verdict};

let result = Profile::preset("linkedin-post@2026-12")?.apply(commentary, budget)?;
if result.verdict == Verdict::Pass {
    // Use the checked commentary in the post request.
}
```

Use the post preset for a 3,000-UTF-16-unit draft budget on the supplied commentary. Use `linkedin-comment@2026-12` to check UTF-8 and count comment text. Verify limits and non-ASCII mention offsets with the endpoint you use. [Legacy UGC Post API](https://learn.microsoft.com/en-us/linkedin/compliance/integrations/shares/ugc-post-api#create-ugc-posts) · [2026-10 Comments API](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/comments-api?view=li-lms-2026-10#common-creation-errors)

Send post `commentary` in LinkedIn's `little` syntax, which combines text and inline mentions or hashtags. Send comments as plain `message.text` with separate mention attributes. The modern Posts API leaves its exact limit and counting unit unspecified. [Posts API](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-10#mentions-and-hashtags-using-posts-commentary) · [Comments API](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/comments-api?view=li-lms-2026-10#comment-mentioning) · [Post composer](https://www.linkedin.com/help/linkedin/answer/a527226) · [Posts API errors](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-10#api-error-details)

## Escape post commentary

For literal text, prefix each reserved ASCII character with one backslash. The characters are `| { } @ [ ] ( ) < > # \ * _ ~`. Apply the same rule inside mention labels and hashtag template values. Encode the resulting string as JSON afterward. [Published `Text` rule](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/little-text-format?view=li-lms-2026-10#text) · [JSON string syntax, RFC 8259 §7](https://www.rfc-editor.org/rfc/rfc8259.html#section-7)

```text
Text to display   C# (draft) \ notes
little value      C\# \(draft\) \\ notes
JSON body field   "commentary": "C\\# \\(draft\\) \\\\ notes"
```

Write `@[Ada](urn:li:person:abc123)` for a mention. A URN is LinkedIn's identifier for the person or organization. Use adjacent brackets and parentheses. The label is case-sensitive and must match a full organization name or a member's whole name or a whole component of it. If the label fails the match, it stays as text. The display label for an omitted label such as `@(urn:li:organization:1234)` is unspecified. [Published mention grammar](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/little-text-format?view=li-lms-2026-10#mentionelement) · [Organization mention request](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-10#mention-an-organization) · [Posts API name matching](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-10#mentions-and-hashtags-using-posts-commentary)

Use `#Rust` for a simple hashtag. A post sent with a bare tag can return a template on readback. For an ASCII template, use the API example spelling `{hashtag|\#|Rust}`, with the backslash escaped again in JSON. The fullwidth template is `{hashtag|＃|Rust}`. The published grammar leaves bare-word boundaries and malformed-input recovery unspecified. [Published hashtag grammar](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/little-text-format?view=li-lms-2026-10#hashtag-element) · [Hashtag request and response](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-10#hashtag-a-keyword) · [Template grammar](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/little-text-format?view=li-lms-2026-10#hashtagtemplate) · [Template examples](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/little-text-format?view=li-lms-2026-10#example-1)

## Attach comment mentions

Include a mention when UTF-8 byte, Unicode scalar and UTF-16 unit counts agree on both its start and length, or when you have verified which unit the endpoint uses. Otherwise, send the name as plain comment text. For `🚀 Ada`, the three zero-based starts are 5, 2 and 3, so send `🚀 Ada` without a mention attribute unless you know the endpoint's unit.

For an annotation, put `start` and `length` in `message.attributes` and the target URN in `value.person.person` or `value.organization.organization`. LinkedIn's ASCII example uses zero-based indexing. The comment schema leaves span bounds and recovery unspecified. [Comment mention schema and example](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/comments-api?view=li-lms-2026-10#comment-mentioning)

## Check length before sending

The 3,000-character post budget comes from the post composer and legacy UGC Post API. `/rest/posts` documents HTTP 400 `FIELD_LENGTH_TOO_LONG` without specifying a cutoff or whether it counts the encoded `little` field or the text resulting from parsing. The Comments API leaves its size limit unspecified. Show actual counts for the submitted and visible forms when a difference could affect the request, and verify any uncertain boundary with the destination API. [Post composer](https://www.linkedin.com/help/linkedin/answer/a527226) · [UGC Post API](https://learn.microsoft.com/en-us/linkedin/compliance/integrations/shares/ugc-post-api#create-ugc-posts) · [Posts API errors](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-10#api-error-details) · [Comment create errors](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/comments-api?view=li-lms-2026-10#common-creation-errors)
