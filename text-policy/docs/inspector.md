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

Repeat `--reject ID` or `--repair ID` to select rules, with or without a destination. The inspector checks rejected rules after CR and emoji repairs and before NFC, then checks every selected rule on the candidate. Set `--limit UNIT=MAX` using `bytes`, `scalars`, `utf16` or `graphemes`. Pass a dated ID such as `--dest x-post@2026-12` to keep that preset across upgrades. Run `text-inspect --help` for rule IDs, repairable rules and destination aliases. [Rules and presets](policies.md)

Added rules on the Mastodon status preset currently apply only to the body. To check the content warning for direction controls, save its text in `warning.txt` and use `--dest mastodon-content-warning --reject bidi-controls@1 warning.txt`.

## Exit codes

| Code | Outcome |
| --- | --- |
| 0 | Valid UTF-8, passing profile, equal bytes or clear destination result |
| 1 | Malformed UTF-8, a refusal, a byte difference or a destination result that needs review |
| 2 | Usage, I/O or internal failure |
| 3 | Incomplete work because a budget ran out |

`compare` returns 0 for equal bytes, including identical malformed UTF-8. `--write` puts passing profile output on standard output and sends status to standard error. Redirect it to a separate file to keep your draft available.

## JSON

Add `--json` to write one report object. For raw profile output, use `--write` by itself, since `--json` and `--detail` use standard output for the report.

Check the exit code and standard output before parsing. With `--json`, exit 2 is an invocation or system error. Exit 3 with empty output means the report exceeded `--output-bytes`. Read the diagnostic on standard error in either case.

Each object has `schema_version` set to `2`, an `operation` such as `inspect`, `profile`, `x-post@2026-12`, `hn/title` or `compare`, and a `status`. Use `operation` to identify the report and `status` to decide which fields to read.

- `incomplete` gives `limit` as `input_bytes`, `work` or `output_bytes`. Inspection, profile and destination reports keep available findings and their `scanned` range, which is empty if no bytes were examined. A comparison gives the `before` and `after` paths. Detailed source strings require a completed operation.
- `pass`, `invalid_utf8`, `refused`, `attention`, `unknown` and `different` mean the operation finished. `different` gives `first_difference`, the zero-based byte offset. With `--detail`, inspection, profile and destination reports include `source`, and comparisons include `before_source` and `after_source`.

Inspection, profile and destination reports include `scanned` as a half-open byte range, `counts` or `null`, `findings` and `omitted_findings`. Findings carry source byte ranges where available. In inspection and profile reports, `rule` gives the matching rule ID or `null` for an inspection fact. In an incomplete report, the ranges and findings cover only the scanned prefix. Decode a detailed JSON source string to get the printable source view shown above. [Report fixtures](../tests/fixtures/inspector)

The `rules` array lists each selected `id` and its `action` (`reject` or `repair`). In profile reports, `output_counts` is `null` until candidate counting completes, even when `--detail` shows a changed candidate as an escaped `output` string. A refusal includes `reason`. Each `repairs` entry gives a rule ID and the original byte range. Each `exceeded_limits` entry gives `unit`, `max`, `over_by` and `last_boundary`, an exclusive byte offset into the candidate or `null` when no prefix fits that limit. Preset reports include the dated `preset` ID and its `assurance` for the destination checks. X reports also give `x_weighted_length` when counting completed. Mastodon, Zulip, Telegram and YouTube tags report a `destination_length` with its unit and count when the preset measures a field differently from `output_counts`.

## Budgets

| Flag | Default | Scope |
| --- | ---: | --- |
| `--input-bytes` | 131,072 | Input bytes per invocation, shared by both files in a comparison or both Mastodon fields |
| `--work` | 8,388,608 | Processing across all passes |
| `--findings` | 100 | Retained findings, with the same verdict at any cap. Use `--detail` to show all retained findings in the text report. |
| `--output-bytes` | 2,097,152 | Report or profile output bytes |

If the output budget cannot fit the report, exit 3 leaves standard output empty and prints an incomplete headline to standard error. This also applies to refusal reports printed to standard error with `--write`.

## Destination references

Choose a preset by field. The guides explain the input each rule expects. [Preset table](policies.md#destination-presets)

- Posts on [Bluesky](consumers/bluesky.md), [LinkedIn](consumers/linkedin.md), [Mastodon](consumers/mastodon.md) and [X](consumers/x.md).
- Messages on [Telegram](consumers/telegram.md) and [Zulip](consumers/zulip.md).
- [Discourse topic titles and post bodies](consumers/discourse.md).
- [GitHub titles, descriptions and comments](consumers/github.md).
- [Hacker News fields and posting checks](consumers/hacker-news.md).
- [MediaWiki page titles](consumers/mediawiki.md).
- [YouTube video titles, descriptions and tags](consumers/youtube.md).
