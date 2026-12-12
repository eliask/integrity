# Inspect a text file

Run `text-inspect --detail copied.txt` to see unusual characters and the original source order in printable ASCII. Use `--dest bluesky` or `--dest x` to check a post before publishing. Use `compare` to see whether two files have the same bytes.

From the repository root with Rust 1.95 and a system linker, run the following command with the path to your copy in place of `copied.txt`.

```sh
cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt
```

If the file contains `é` followed by a RIGHT-TO-LEFT OVERRIDE and `x`, its report reads as follows.

```text
inspect: valid UTF-8 | 6 bytes, 3 scalars, 3 UTF-16 units, 3 grapheme clusters
  bytes 2..5  RIGHT-TO-LEFT OVERRIDE (U+202E, Cf, Bidi_Control, Default_Ignorable_Code_Point)
  Source "copied.txt"  \u{00E9}\u{202E}x
```

The control starts at byte 2 and ends before byte 5. The source line doubles a literal backslash, shows nonprinting and non-ASCII characters as escapes such as `\u{202E}`, and shows malformed bytes as escapes such as `\xFF`. The [Rust API guide](design.md#choose-a-count) defines the four counting units.

## Choose an operation

Replace `--detail copied.txt` in the Cargo command with the arguments below. Use `-` for standard input. Bare `text-inspect` also reads standard input.

For `compare`, use `-` for at most one side. For example, `compare - saved.txt` reads the first input from standard input and the second from `saved.txt`.

| Arguments | Result |
| --- | --- |
| `FILE` | UTF-8 validity, counts and findings |
| `--field prose@1 --allow latin@1 FILE` | Check multiline prose and report paste repairs |
| `--field label@1 --allow latin@1 FILE` | Check a single-line name or title |
| `--allow latin@1 FILE` | Check the Latin repertoire on its own |
| `--field prose@1 --allow cjk-limited@1 --allow latin@1 FILE` | Check prose that uses CJK and Latin. Repeat `--allow` for additional packs. |
| `--dest bluesky FILE` | Check a Bluesky post's byte and grapheme limits |
| `--dest mastodon --content-warning 'Spoilers' FILE` | Check the combined length of a status body and its warning. Add `--mastodon-quote` for quote posts. |
| `--dest youtube-tags FILE` | Check a list with one tag per LF-delimited line |
| `--dest x --reject bidi-controls@1 FILE` | Refuse direction controls before NFC and check the normalized X draft |
| `--reject tag-payloads@1 FILE` | Refuse an unexplained Unicode tag payload |
| `--repair non-nfc@1 --limit bytes=4096 --write FILE > normalized.txt` | Write normalized text if it fits |
| `compare BEFORE AFTER` | Byte equality or the first differing offset, including for malformed UTF-8 |
| `target code-bidi FILE` | Refusal for literal controls that affect text direction. ASCII escape spellings pass. |
| `target terminal FILE` | Possible effects of pasting the bytes into a terminal |
| `target hn title FILE` | Changes or uncertainties to review before posting a Hacker News title |

Repeat `--reject ID` or `--repair ID` to select rules, with or without a destination. Repeat `--allow PACK` to allow a union of writing-system packs. Field profiles require at least one pack selection and allow length limits. The inspector checks rejected rules before NFC and requires the output to pass every selected rule. Set `--limit UNIT=MAX` using `bytes`, `scalars`, `utf16` or `graphemes`. Pass a dated ID such as `--dest x-post@2026-12` to keep that preset across upgrades. Run `text-inspect --help` for rule IDs, repair order and destination aliases. [Rules and presets](policies.md)

Added rules check both Mastodon fields and each YouTube tag. A refusal names the content warning or tag when the match is there. Its byte range starts at the beginning of that field.

## Exit codes

| Code | Outcome |
| --- | --- |
| 0 | Valid UTF-8, passing profile, equal bytes or clear destination result |
| 1 | Malformed UTF-8, a refusal, a byte difference or a destination result that needs review |
| 2 | Usage, I/O or internal failure |
| 3 | Incomplete work because a budget ran out |

`compare` returns 0 for equal bytes, including identical malformed UTF-8. `--write` puts passing profile output on standard output and sends status to standard error. Redirect it to a separate file to keep your draft available. `--write` exits 2 and leaves standard output empty if a Mastodon warning was repaired or if reading the exact YouTube candidate bytes as LF-delimited lines would yield a different tag list. Use `--detail` to see the repaired warning or individual tags.

## JSON

Add `--json` to write one report object. For raw profile output, use `--write` by itself, since `--json` and `--detail` use standard output for the report.

Check the exit code and standard output before parsing. If the report exceeds `--output-bytes`, the inspector keeps the exit code and emits a shorter object with the schema version, operation, status and any exhausted limit. It tries to include the reason, the deciding field and its spans, then any notices about incomplete findings or unavailable detail and limit information. A short rule refusal gives the rule ID in `reason` and can give `spans: null` if only the field fits. A comparison keeps the differing offset when it fits. If even the status object exceeds the cap, read the status on standard error.

Each object has `schema_version` set to `3`, an `operation` such as `inspect`, `profile`, `prose@1`, `x-post@2026-12`, `hn/title` or `compare`, and a `status`. Use `operation` to identify the report and `status` to decide which fields to read.

- `incomplete` gives `limit` as `input_bytes`, `work` or `output_bytes`. Inspection, profile and destination reports keep available findings and their `scanned` range, which is empty if no bytes were examined. A comparison gives the `before` and `after` paths. Detailed source strings require a completed operation.
- `pass`, `invalid_utf8`, `refused`, `attention`, `unknown` and `different` give the operation's decision. `different` gives `first_difference`, the zero-based byte offset. With `--detail`, inspection, profile and destination reports can include `source` for the scanned range, and comparisons can include `before_source` and `after_source`. The report gives `detail_unavailable: true` if the requested text was unexamined or the remaining work could not cover rendering it.

Inspection, profile and destination reports include `scanned` as a half-open byte range in the main input, `counts` or `null`, `findings` and `omitted_findings`. Reports include `findings_complete: false` if processing budgets interrupted the collection of findings. In inspection and profile reports, each finding gives `source` as a half-open byte range relative to its `text`. The text is `input`, `mastodon_warning` or `youtube_tag`. In the last case, `tag_index` is the zero-based tag index. The `rule` field gives the matching rule ID or `null` for an inspection fact. When an ideographic space fails its context check, the finding includes `kind: "ideographic space without CJK context"`. Decode a detailed JSON source string to get the printable source view shown above. [Report fixtures](../tests/fixtures/inspector)

A full report gives the deciding rule or explanation in `reason` even with `--findings 0`. A refusal for a single character includes its Unicode name or category label and code point. When the decision identifies a source field, `refusal_location` gives its `text` and `spans`, an array of half-open byte ranges or `null` if a range is unavailable. A malformed UTF-8 report points to the first malformed sequence.

The `rules` array lists each selected `id` and its `action` (`reject` or `repair`). A repertoire report includes `packs` with the selected versioned IDs in sorted order. Each `repairs` entry gives a rule ID and the original location using the same fields as a finding. Each `exceeded_limits` entry gives `unit`, `max`, `over_by` and `last_boundary`, an exclusive byte offset into the candidate or `null` when a fitting prefix is absent. If the candidate was withheld or the work budget ran out during the prefix calculation, the entry includes `fitting_boundary_unavailable: true`. If work stopped after crossing a limit but before its count finished, `unavailable_limit_count` gives the `unit` and `max`. The `youtube-tags` limit gives `fitting_tags` when available, since empty tags can share a byte offset.

Preset reports include the dated `preset` ID and its `destination_assurance`. X, Mastodon, Zulip, Telegram and YouTube tag reports include a `destination_length` with its unit and count when the preset completes a separate measurement. The X count uses unit `x-weighted`. The main candidate's `output_counts` is `null` until candidate counting completes.

With `--detail`, changed candidates appear as escaped `output` or `warning_output` strings. A warning appears as `warning_source` when its check completes. The inspector shows the YouTube tag list source once all its tags have been examined. For repaired YouTube tags, `output_tag_ranges` gives each tag's half-open byte range in the underlying output before escaping, including any empty tags.

## Budgets

| Flag | Default | Scope |
| --- | ---: | --- |
| `--input-bytes` | 131,072 | Input bytes per invocation, shared by both files in a comparison or both Mastodon fields |
| `--work` | 8,388,608 | Processing across all passes, including one unit per source or candidate byte rendered by `--detail` or copied by `--write` |
| `--findings` | 100 | Retained findings, with the same verdict at any cap. Use `--detail` to show all retained findings in the text report. |
| `--output-bytes` | 2,097,152 | Report or profile output bytes |

If the output budget cannot fit the text report, the inspector prints the verdict and uses the same priorities as the shorter JSON report. If the verdict alone exceeds the cap, it prints the headline to standard error. Refusal reports with `--write` also go to standard error. If work runs out before `--write` can copy the candidate, it exits 3 with standard output empty.

## Destination references

Choose a preset by field. The guides explain the input each rule expects. [Preset table](policies.md#destination-presets)

- Posts on [Bluesky](consumers/bluesky.md), [LinkedIn](consumers/linkedin.md), [Mastodon](consumers/mastodon.md) and [X](consumers/x.md).
- Messages on [Telegram](consumers/telegram.md) and [Zulip](consumers/zulip.md).
- [Discourse topic titles and post bodies](consumers/discourse.md).
- [GitHub titles, descriptions and comments](consumers/github.md).
- [Hacker News fields and posting checks](consumers/hacker-news.md).
- [MediaWiki page titles](consumers/mediawiki.md).
- [YouTube video titles, descriptions and tags](consumers/youtube.md).
