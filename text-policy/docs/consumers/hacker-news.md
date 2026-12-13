# Check text before posting to Hacker News

Use the inspector's `target hn` command to find formatting and characters Hacker News may change, and review the posted wording afterward. [Inspector operations](../inspector.md#choose-an-operation) · [Inspector exit codes](../inspector.md#exit-codes)

Hacker News (HN) limits titles to 80 characters without saying what it counts, so the title preset uses 80 UTF-16 units, the stricter reading. The story body presets stop at 3,800 bytes for review, below a reported 4,000-character limit. The comment, about and URL presets check UTF-8 and report counts, because no limit has been measured for those fields. [Moderator’s 80-character limit](https://news.ycombinator.com/item?id=47404056) · [Reported 4,000-character limit](https://news.ycombinator.com/item?id=29624632) · [Preset IDs](../destinations.md#preset-ids)

```rust
use text_policy::{Profile, Verdict};

let result = Profile::named("hacker-news-title@2026-12")?.apply(title, budget)?;
if result.verdict == Verdict::Pass {
    // Use the checked title in the submission.
}
```

From the repository root, try the title fixture. Expect exit code `1` and the headline `destination behavior uncertain`. [Title fixture](../../tests/fixtures/inspector/title.input)

```sh
cargo run --locked -p text-policy --bin text-inspect -- target hn title text-policy/tests/fixtures/inspector/title.input
```

<a name="hn-title-limit"></a>

Make a copy of the fixture and delete one `a` from the copy to bring the title to 80 UTF-16 units. The original has 80 Unicode scalars, or character values, and 81 UTF-16 units because the final `😀` takes two units. The shortened title still draws a finding about whether the emoji survives posting. [Character filtering](#characters-that-can-change-or-disappear)

| Replace `title` with | What to review |
| --- | --- |
| `title` | [Length and wording](#titles) |
| `comment` | [Paragraphs, code, italics and links](#comments) |
| `show-body`, `ask-body` or `tell-body` | [Story body length and links](#story-bodies) |
| `about` | [Profile formatting](#profile-about) |
| `url` | [Replaced URLs and existing discussions](#story-urls) |

## Titles

<a name="hn-blank-title"></a>
<a name="hn-title-edge-whitespace"></a>

Use a nonblank title and remove whitespace from both ends before submitting. HN's current rules for trimming title whitespace are unknown. [Arc 3.1 title checks](https://github.com/arclanguage/anarki/blob/f01d3f9c661eed05511711a0f3388ca2a1d34fa2/news.arc)

<a name="hn-title-capitalization"></a>
<a name="hn-title-opening-words"></a>
<a name="hn-title-numbers"></a>
<a name="hn-title-exclamation"></a>
<a name="hn-title-wording"></a>
<a name="hn-title-site-suffix"></a>

HN can capitalize the first letter, recase an all-caps word, abbreviate a number such as `1,000,000` to `1M`, or remove a leading number or terminal exclamation mark. It has also removed opening words such as “How” or “Why,” rephrased “the man who” and “the woman who,” and dropped site-name suffixes. Review the posted result and use edit if a rewrite changed the intended wording. [All-caps word](https://news.ycombinator.com/item?id=36728706) · [Comma grouping](https://news.ycombinator.com/item?id=21617907) · [Leading numbers](https://news.ycombinator.com/item?id=28647996) · [Bootstrap title](https://news.ycombinator.com/item?id=23543577) · [How](https://news.ycombinator.com/item?id=19381934) · [Why](https://news.ycombinator.com/item?id=19906306) · [Wording](https://news.ycombinator.com/item?id=24359017) · [Site names](https://news.ycombinator.com/item?id=22013152) · [Editing rewrites](https://news.ycombinator.com/item?id=23206624)

<a name="hn-title-en-dash"></a>
<a name="hn-title-literal-punctuation"></a>

Check spaced separators after posting. Stored titles include `PDF Dino – Extract text into structured data from PDFs` and `98.js - Inspired by Windows 98`. The submitted spellings are unknown. HN can store literal punctuation such as `<canvas>` and `M&A` in a title and escape it in the page's HTML. [Title with en dash](https://news.ycombinator.com/item?id=42759800) · [Title with hyphen](https://news.ycombinator.com/item?id=42751796) · [Stored angle brackets](https://hacker-news.firebaseio.com/v0/item/49270419.json) · [Stored ampersand](https://hacker-news.firebaseio.com/v0/item/49270835.json)

Start a Show HN title with `Show HN`. To submit a question, leave the URL field blank. [Show HN rules](https://news.ycombinator.com/showhn.html) · [HN FAQ](https://news.ycombinator.com/newsfaq.html) · [Submission guidelines](https://news.ycombinator.com/newsguidelines.html)

## Comments

### Whitespace and HTML

<a name="hn-paragraph-breaks"></a>
<a name="hn-html-whitespace-collapse"></a>
<a name="hn-body-trailing-whitespace"></a>
<a name="hn-historical-cr"></a>
<a name="hn-html-escapes"></a>

Use a blank line for a new paragraph. Outside code, several blank lines can become one paragraph break. The browser can display a single line break or a run of spaces as one space. Arc 3.1 removed carriage returns and trimmed trailing ASCII space, tab and line breaks. [Formatting help](https://news.ycombinator.com/formatdoc) · [Stored paragraph break](https://hacker-news.firebaseio.com/v0/item/42759769.json) · [Stored line break](https://hacker-news.firebaseio.com/v0/item/44607995.json) · [Stored run of spaces](https://hacker-news.firebaseio.com/v0/item/42759473.json) · [Arc 3.1 `md-from-form`](https://github.com/arclanguage/anarki/blob/f01d3f9c661eed05511711a0f3388ca2a1d34fa2/app.arc)

The item API gives you a comment's stored HTML in `text`. It can encode `/` as `&#x2F;` and `&` as `&amp;`. Readers still see the slash and ampersand. A greater-than sign starting a line displays as that character. [Hacker News API item fields](https://github.com/HackerNews/API/blob/8a0528f538bca407c2ceeeefc9bee48bdb99c1c8/README.md#items) · [Stored comment 46619966](https://hacker-news.firebaseio.com/v0/item/46619966.json)

### Italics, code and links

<a name="hn-italics"></a>
<a name="hn-asterisk-escape"></a>
<a name="hn-italic-boundaries"></a>
<a name="hn-code-blocks"></a>

Use `*text*` for italics and `\*` for a literal asterisk. Italics can span paragraphs or start inside a word. Exact boundaries around unmatched asterisks and punctuation are uncertain. Indent a code block by at least two spaces after a blank line or at the start of the comment. Code blocks preserve spaces and blank lines and keep URLs and asterisks literal. [Formatting help](https://news.ycombinator.com/formatdoc) · [Italic span](https://hacker-news.firebaseio.com/v0/item/43738048.json) · [Italic inside a word](https://hacker-news.firebaseio.com/v0/item/47005086.json) · [Code indentation example](https://news.ycombinator.com/item?id=42605225)

<a name="hn-comment-links"></a>
<a name="hn-link-boundaries"></a>
<a name="hn-link-labels"></a>

Start a URL with `https://` or `http://` to make it a link. If HN links too much or too little, enclose the URL in angle brackets. The brackets can remain visible. The Arc 3.1 formatter shortened long labels to the first 60 characters plus `...` and kept the full target. [Formatting help](https://news.ycombinator.com/formatdoc) · [Link boundary example](https://news.ycombinator.com/item?id=26975417) · [Arc 3.1 `mdtext`](https://github.com/arclanguage/anarki/blob/f01d3f9c661eed05511711a0f3388ca2a1d34fa2/app.arc)

HN refuses overlong comments. The submission limit and counting unit remain unknown. [Length error](https://news.ycombinator.com/item?id=50810834)

## Story bodies

<a name="hn-story-body-limit"></a>

Review a draft body that reaches 3,800 bytes, scalars or UTF-16 units. This leaves a margin below the reported 4,000-character limit, whose unit is unknown. Count the draft itself. For example, one stored story body has 4,564 HTML bytes and 3,901 scalars in the decoded text. [Reported limit](https://news.ycombinator.com/item?id=29624632) · [Stored story](https://hacker-news.firebaseio.com/v0/item/50043735.json)

<a name="hn-story-body-links"></a>

Expect URLs in a text submission to start as plain text. Moderators can enable links. Use the story URL field when the submission is primarily a link. [HN FAQ](https://news.ycombinator.com/newsfaq.html) · [Moderator explanation](https://news.ycombinator.com/item?id=30373171) · [Ask HN post with a clickable link](https://news.ycombinator.com/item?id=30345201)

## Profile about

<a name="hn-about-urls"></a>

Expect italics and paragraphs, with URLs left as plain text. The length limit and character filter for this field are unknown. [Profile example](https://news.ycombinator.com/user?id=simonw) · [Arc 3.1 `mdtext2`](https://github.com/arclanguage/anarki/blob/f01d3f9c661eed05511711a0f3388ca2a1d34fa2/app.arc)

## Characters that can change or disappear

<a name="hn-character-filter-unknown"></a>
<a name="hn-restored-title-emoji"></a>
<a name="hn-reported-character-removals"></a>
<a name="hn-comment-symbol-survivors"></a>

Check the posted result when a symbol matters. HN filters some character ranges, and the full filter for each field is unknown. A moderator restored a facepalm emoji removed from a title. One stored comment kept `♟` and `♨`, while users reported losing symbols such as U+2736, U+2737, U+262C, U+2609 and U+2764 in other posts. [Range filtering](https://news.ycombinator.com/item?id=40237244) · [Title restoration](https://news.ycombinator.com/item?id=44987514) · [Restored title](https://hacker-news.firebaseio.com/v0/item/36159443.json) · [Stored symbol comment](https://hacker-news.firebaseio.com/v0/item/46380598.json) · [U+2736 and U+2737](https://news.ycombinator.com/item?id=10469395) · [U+262C and U+2609](https://news.ycombinator.com/item?id=13828889) · [U+2764](https://news.ycombinator.com/item?id=16749544)

<a name="hn-title-invisible-survivors"></a>
<a name="hn-comment-nbsp-unknown"></a>
<a name="hn-comment-sequence-survivors"></a>
<a name="hn-zero-width-space"></a>
<a name="hn-decomposed-comment-accents"></a>

Stored titles include a nonbreaking space, a soft hyphen, a nonbreaking hyphen and a left-to-right mark. Stored comments include normally invisible joiners, variation selectors and tags used in emoji sequences. A stored comment also kept `e\u{0301}` with a separate accent. In one report, an invisible zero-width space became an ordinary space. [Nonbreaking space](https://hacker-news.firebaseio.com/v0/item/47003064.json) · [Soft hyphen](https://news.ycombinator.com/item?id=49271398) · [Nonbreaking hyphen](https://news.ycombinator.com/item?id=43737485) · [Left-to-right mark](https://news.ycombinator.com/item?id=48130256) · [Joiners and variation selectors](https://hacker-news.firebaseio.com/v0/item/13831841.json) · [Tags](https://hacker-news.firebaseio.com/v0/item/30105664.json) · [Separate accent](https://hacker-news.firebaseio.com/v0/item/43028492.json) · [Zero-width space report](https://news.ycombinator.com/item?id=20351701)

## Story URLs

<a name="hn-story-url-replacement"></a>
<a name="hn-story-url-duplicate"></a>

Review the posted link for missing query parameters or a fragment. HN follows redirects and can use the page's canonical URL, the address it declares as preferred. A previously popular submission can send you to the existing thread for about a year. [Canonical URLs and redirects](https://news.ycombinator.com/item?id=32821943) · [Lost timestamp](https://news.ycombinator.com/item?id=35222710) · [Duplicate redirect](https://news.ycombinator.com/item?id=32802746)
