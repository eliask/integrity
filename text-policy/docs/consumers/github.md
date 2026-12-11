# Check GitHub titles, descriptions and comments

```rust
use text_policy::{Profile, Verdict};

let result = Profile::preset("github-issue-title@2026-12")?.apply(title, budget)?;
if result.verdict == Verdict::Pass {
    // Use the checked title in the issue request.
}
```

Choose the preset for the operation you will use. The pull request title and comment presets check UTF-8 and report counts because the REST schema leaves their content limits unspecified. Issue and pull request budgets that depend on reports are empirical. [Preset IDs](../policies.md#destination-presets) · [PR create schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L96060-L96108) · [Conversation comment schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L90660-L90673) · [Review comment schema](https://github.com/github/rest-api-description/blob/601d38e6d1ede5c41c063b66321f0fc997f75c3d/descriptions/api.github.com/api.github.com.json#L97044-L97110)

Keep issue titles on one line and use 256 UTF-8 bytes as a conservative budget while the service's counting unit is unknown. Select **Preview** in the composer to check descriptions and comments before submitting. Show control characters as escapes, for example `a\x03b` for Ctrl+C between `a` and `b`, even inside code. [Issue-title boundary](https://github.com/dead-claudia/github-limits/blob/99e6a1929a3b369b436e81051c4af049e0455064/README.md#issue-title)

## Check the surface and operation

Measure the submitted source and keep the count's unit. For example, `😀` occupies four UTF-8 bytes, one Unicode scalar and two 16-bit UTF-16 units. GitHub.com results differ across operations.

| Surface | Boundary to account for |
| --- | --- |
| Issue title, create | Reported ceiling of 256 characters. Counting unit and edit behavior are unknown. [Issue-title boundary](https://github.com/dead-claudia/github-limits/blob/99e6a1929a3b369b436e81051c4af049e0455064/README.md#issue-title) |
| Pull request title, create | The API requires a title unless converting an issue. Its length limit and counting unit are unknown. [REST pull request creation](https://docs.github.com/en/rest/pulls/pulls#create-a-pull-request) |
| Issue description, create | 65,536 two-byte characters (131,072 bytes) succeeded. 65,537 ASCII characters failed. GraphQL returned a 65,536-character limit. [Issue create boundary](https://github.com/sluiceway/sluiceway/issues/17#issuecomment-5756767650) · [GraphQL create error](https://go.googlesource.com/build/+/823a5f284329c82522056e701c5b21cce25cc411%5E!/) |
| Issue description, REST edit | 262,144 bytes were stored. At 262,145 bytes the response echoed the change but a fresh read still returned the old text. [REST `PATCH` and readback](https://github.com/sluiceway/sluiceway/issues/17#issuecomment-5756767650) |
| Pull request description | A REST create error names 65,536 characters. A REST edit report gives 65,536 Unicode code points and a web edit failed at 262,145 characters. Exact edit boundaries are unknown. [REST create error](https://github.com/orgs/community/discussions/27190) · [REST and web edit reports](https://github.com/dead-claudia/github-limits/blob/99e6a1929a3b369b436e81051c4af049e0455064/README.md#pr-body) |
| Conversation comment, create | REST accepted 131,072 ASCII characters and refused 262,144 despite an error naming 65,536 characters. The exact boundary is unresolved. [Comment boundary and error](https://github.com/orgs/community/discussions/27190) |
| Conversation comment edit or diff review comment | The API takes a `body` string. The limits and overflow behavior are unspecified. [REST conversation comment edit](https://docs.github.com/en/rest/issues/comments#update-an-issue-comment) · [REST review comments](https://docs.github.com/en/rest/pulls/comments) |

## Preview Markdown and verify stored text

For an API preview, send `POST https://api.github.com/markdown` with the draft Markdown as `text` and `mode` set to `gfm` for GitHub Flavored Markdown. Set `context` to `OWNER/REPO` to resolve references such as `#42`. [Markdown rendering API](https://docs.github.com/en/rest/markdown/markdown#render-a-markdown-document)

The Markdown API has returned U+FFFD, the replacement character, for U+0003 in prose, inline code and fenced code. To check the bytes of a plain-text file, use **Raw**. [GitHub API and local Markdown parser comparison](github-markdown-evidence.md) · [Plain-text file with U+0003](../../../paste/try/demo.txt)

For issue bodies and conversation comments, request the REST media type `application/vnd.github.full+json`. Compare `body` (Markdown), `body_text` (plain text) and `body_html` (rendered HTML). Read the field again after a large edit to verify what was stored. [REST issue bodies](https://docs.github.com/en/rest/issues/issues#get-an-issue) · [REST conversation comments](https://docs.github.com/en/rest/issues/comments#get-an-issue-comment) · [REST `PATCH` and readback](https://github.com/sluiceway/sluiceway/issues/17#issuecomment-5756767650)

GitHub can remove HTML elements and attributes during rendering. A single line break in an issue or pull request conversation displays as a break. A browser's single-line title input strips CR and LF without inserting spaces. The title API's handling of line breaks is unspecified. A control spelled as a JSON escape arrives as the decoded control for field validation. [GitHub HTML pipeline](https://github.com/github/markup#github-markup) · [GitHub line breaks](https://docs.github.com/en/get-started/writing-on-github/getting-started-with-writing-and-formatting-on-github/basic-writing-and-formatting-syntax#line-breaks) · [HTML text input](https://html.spec.whatwg.org/multipage/input.html#text-(type=text)-state-and-search-state-(type=search)) · [JSON strings, RFC 8259 §7](https://www.rfc-editor.org/rfc/rfc8259#section-7)
