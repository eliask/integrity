# Inspect a text file

Run `text-inspect --detail copied.txt` to see unusual characters and the original source order in printable ASCII. Use `--field prose@1 --unrestricted` (or `--field prose@1 --allow latin@1` for pack-restricted checking) to check a multiline field, `--field label@1 --unrestricted` for a display name, `--policy policy.txt` to load a policy file, or `--policy-string` to select a policy by its one-line `tp1:` string. Use `compare` to see whether two files have the same bytes.

From the repository root with Rust 1.95 and a system linker, run the following command with the path to your copy in place of `copied.txt`.

```sh
cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt
```

If the file contains `é` followed by a RIGHT-TO-LEFT OVERRIDE (U+202E) and `x`, its report reads as follows.

```text
inspect: valid UTF-8 | 6 bytes, 3 scalars, 3 UTF-16 units, 3 grapheme clusters | edition u18.0.0-e18.0-cldr49-r1
  bytes 2..5  RIGHT-TO-LEFT OVERRIDE (U+202E, Cf, Bidi_Control, Default_Ignorable_Code_Point)
  Source "copied.txt"  \u{00E9}\u{202E}x
```

The control starts at byte 2 and ends before byte 5. The report lists every character with a property worth a look, such as a control, a format character or unusual white space, but not plain spaces and line feeds; without `--detail` it lists the first. The source line doubles a literal backslash, shows nonprinting and non-ASCII characters as escapes such as `\u{202E}`, and shows malformed bytes as escapes such as `\xFF`. Input that is not valid UTF-8 is reported as malformed with the place decoding failed; `--detail` still shows the whole source escaped, and `anatomy` lists the scalars before the failure. The [Rust API guide](design.md#choose-a-count) defines the four counting units.

## Read a refusal

A policy refuses a text at the first check that fails: decoding, a repair, the candidate before NFC, or the output. The headline names the first violation in source order; the next line names the check and counts every violation there, per rule, limit or repertoire.

```text
prose@1: refused (controls-except-lf@1 matched END OF TEXT (U+0003) at bytes 9..10) | edition u18.0.0-e18.0-cldr49-r1
  Refused at the candidate check: 2 violations (controls-except-lf@1 1, repertoire@1 1)
```

`--detail` lists the violations kept (the first 64, within `--findings`), the refused value at the failing check and the source. The refused value is what the check saw, after any repairs before it, never output.

```text
  bytes 9..10  controls-except-lf@1 matched END OF TEXT (U+0003)
  bytes 9..10  repertoire@1 matched END OF TEXT (U+0003) outside the selected repertoire
  Refused value at the candidate check  Total: 12\u{0003} EUR\u{000A}
  Source "draft.txt"  Total: 12\u{0003} EUR\u{000A}
```

A pass gives the counts of the accepted text, the number of repairs and each repair with its original bytes, its replacement and what it changes. `--detail` adds the source and the output.

```text
prose@1: pass | 11 bytes, 10 scalars, 10 UTF-16 units, 10 grapheme clusters | 4 repairs | edition u18.0.0-e18.0-cldr49-r1
  bytes 7..9  cr@1 -> "\u{000A}" (spelling)
  bytes 13..15  cr@1 -> "\u{000A}" (spelling)
  bytes 6..7  line-end-whitespace@1 -> "" (discarded_whitespace)
  bytes 3..6  non-nfc@1 -> "\u{00E9}" (spelling)
```

`explain` shows the same admission with the original bytes in hex behind each violation and repair, each repair's ranges in the original input, its pass and the output, and `--range START..END` to mark and filter them.

## Choose an operation

Replace `--detail copied.txt` in the Cargo command with the arguments below. Use `-` for standard input. Bare `text-inspect` also reads standard input.

For `compare` or `--policy`, use `-` for at most one input. For example, `compare - saved.txt` reads the first input from standard input and the second from `saved.txt`.

| Arguments | Result |
| --- | --- |
| `FILE` | UTF-8 validity, counts, and unusual characters |
| `measure FILE` | UTF-8 validity and the four counts |
| `--policy POLICY_FILE FILE` | Check against the `tp1:` string in a policy file |
| `--policy-string STRING FILE` | Check against a `tp1:` policy string or a short form |
| `--print-policy-string --policy POLICY_FILE` | Print the policy's `tp1:` string. Works with any policy selector in place of `--policy`. |
| `--field prose@1 --unrestricted FILE` | Check unrestricted multiline prose |
| `--field label@1 --unrestricted FILE` | Check an unrestricted display name or single-line label |
| `--field prose@1 --allow latin@1 FILE` | Check multiline prose restricted to `latin@1` and report coalesced paste repairs |
| `--field label@1 --allow latin@1 FILE` | Check a single-line title or label restricted to `latin@1` |
| `--allow latin@1 FILE` | Check the Latin repertoire on its own |
| `--field prose@1 --allow cjk-limited@1 --allow latin@1 FILE` | Check prose that uses CJK and Latin. Repeat `--allow` for additional packs. |
| `--reject tag-payloads@1 FILE` | Refuse an unexplained Unicode tag payload |
| `--repair non-nfc@1 --limit bytes=4096 --write FILE > normalized.txt` | Write accepted normalized UTF-8 bytes if they pass |
| `explain --field prose@1 --allow latin@1 FILE` | The same check with the bytes and provenance behind each violation and repair |
| `anatomy FILE` | Every scalar with its bytes, UTF-16 units, properties and grapheme cluster |
| `compare BEFORE AFTER` | Byte equality or the first differing offset, including for malformed UTF-8 |
| `target code-bidi FILE` | Refusal for literal controls that affect text direction. ASCII escape spellings pass. |
| `target terminal FILE` | Possible effects of pasting the bytes into a terminal |
| `facts FILE` | Counts of every category, script, rule match and exemption, as JSON. Experimental. |

Repeat `--reject ID` or `--repair ID` to select rules. Repeat `--allow PACK` to allow a union of writing-system packs (when `--field` is omitted, omitted `--allow` selects an unrestricted repertoire). Field profiles (`prose@1`, `label@1`) accept either `--allow PACK` or `--unrestricted` (not both, and `--unrestricted` requires `--field`). `--policy FILE` cannot be combined with `--field`, `--allow`, `--unrestricted`, `--reject`, `--repair`, or `--limit`, and `--policy-string` cannot be combined with any of them or with `--policy`. The inspector checks rejected rules before NFC and requires the output to pass every selected rule. Set `--limit UNIT=MAX` using `bytes`, `scalars`, `utf16`, or `graphemes`. Run `text-inspect --help` for rule IDs and repair order. [Field profiles and rules](policies.md)

Every report names the Unicode edition whose data it used, such as `edition u18.0.0-e18.0-cldr49-r1`. Character names, categories, scripts and grapheme counts all come from that edition. `--edition ID` selects it for `inspect`, `measure`, `anatomy`, `facts`, `target` and a policy built from `--field`, `--allow`, `--reject`, `--repair` or `--limit`; without it, `text-inspect` uses the newest edition the build installs. A policy file or `tp1:` string names its own edition, so `--edition` cannot be combined with `--policy` or `--policy-string`. An edition the build does not install is refused with exit status 2.

## Count what texts contain

`facts` counts what a text contains under one edition, independently of any policy, so a statistical tool or a corpus study can use the counts without running or parsing a policy. A match is a fact, not a refusal: `facts` exits 0 whenever counting completes, 1 for malformed UTF-8 and 3 when a text is longer than `--input-bytes` or needs more working storage than `--storage-bytes`. The format is experimental, and every result and summary names it in `format`.

```sh
text-inspect facts copied.txt
text-inspect facts --samples samples.jsonl --by language --results results.jsonl > summary.json
text-inspect facts --merge part-1.json part-2.json > summary.json
text-inspect facts --manifest
```

- **Features.** Each feature has an ID such as `prop/gc/Cf@1` (General_Category), `script/scx/Thai@1` (Script_Extensions membership), `rule/invisibles@1` (every completed match of that rule against the original text, without repairs), `repertoire/latin@1` (what that one pack refuses) or `exempt/invisibles@1/word-break-zwsp` (a zero-width space that `invisibles@1` passes between Thai words). `--manifest` lists them in order with their counting unit. Every result carries `feature_digest`, the SHA-256 of that manifest, so counts from different vocabularies cannot be mixed by mistake.
- **One text.** A result gives the lengths, the nonzero counts, up to `--spans` byte spans per feature (default 4) and two flags. `counts_complete` is false only when counting stopped. `detail_complete` is false when spans were left out, which never changes a count.
- **Samples.** `--samples` reads JSON Lines records with a string `id` and a string `text`, inspects each text on its own, and prints a summary per value of the `--by` field. The summary holds integer counts as decimal strings, the SHA-256 of each samples file, and up to `--witnesses` spans per feature (default 5). It keeps the spans with the lowest hash of sample, feature and span, so `--merge` of summaries over disjoint samples gives the same summary as one run. Merging the same samples file twice fails.
- **Bounds.** A samples run keeps every sample ID to refuse duplicates, and a summary keeps one entry per stratum. `--max-ids` (default 1,000,000), `--max-id-bytes` (default 67,108,864) and `--max-strata` (default 4,096, also checked when merging) bound them. Exceeding one exits 2 with a message naming the bound.
- **Scalar inventory.** `--inventory` inspects every Unicode scalar value alone, and `--ranges ID` lists one population. [Coverage audit](../coverage/u18.0.0-e18.0-cldr49-r1/audit.md)

## Policy strings

A `tp1:` string is one exact policy: its Unicode edition, repertoire, the action of every rule it uses, its length limits and byte-order-mark handling, ending in a checksum. It fits in one shell argument, a URL fragment, a config file or a ticket. Get one from any policy selector or from the Policy string card of the text policy debugger, whose page link carries the same string, then pass it to `--policy-string` to check files with exactly that policy, in this build or any later one that supports its edition. A build that cannot reproduce the policy refuses the string. A policy file holds the string, optionally followed by one newline, which is what `--print-policy-string` writes.

```sh
text-inspect --print-policy-string --field prose@1 --allow latin@1 > prose-latin.txt
text-inspect --policy prose-latin.txt copied.txt
```

The string spells out every rule, so `prose@1` with `latin@1` is 347 bytes: `tp1:u18.0.0-e18.0-cldr49-r1:latin@1:bidi-controls@1=reject,…,unassigned@1=reject:884a6cef731c30a4`. Reports label a policy `prose@1` or `label@1` when its rules are exactly that preset's, whatever its repertoire and limits, and `Custom` otherwise.

You can also type a short form, which leaves out `tp1:`, the edition and the checksum, and can start from a preset, such as `prose@1:latin@1:emoji@1=reject` for `prose@1` that also refuses emoji, or `any:invisibles@1=reject` for one rule alone. `RULE=permit` removes one of the preset's rules. A short form uses the newest edition in this build, so `text-inspect` writes the `tp1:` string it expanded to on standard error, starting `policy: tp1:u18.0.0-e18.0-cldr49-r1:latin@1:`. Keep that string, because the same short form can mean a different policy after an edition upgrade. Policy reports from `--json` include the `tp1:` string as `policy.policy_string`.

`text-inspect` accepts only the canonical spelling: packs and settings in ASCII order, and in a short form no setting that repeats what the preset already does. A string starting with `tp1:` must be exact. An invalid string exits 2 and names the defect and the bytes that show it. [Policy string specification](../spec/policy-string-1.md)

## Outcomes and exit codes

Each conclusion has its own outcome, which `--json` gives as `outcome` and the human headline as its verdict.

| Outcome | Exit | Meaning |
| --- | --- | --- |
| `pass` | 0 | Valid UTF-8, an accepted text, identical bytes, or nothing for the terminal check to flag |
| `refuse` | 1 | The policy refuses the text, including malformed input it refuses at decoding |
| `invalid` | 1 | `inspect`, `measure`, `anatomy` or `target terminal` read malformed input |
| `different` | 1 | `compare` found a differing byte |
| `attention` | 1 | `target terminal` found bytes that can act on a terminal or the program reading it |
| `not-evaluated` | 3 | An input is longer than `--input-bytes` |
| `stopped` | 3 | The operation or its report needs more output or storage than its cap, or an allocation failed |

Usage, I/O and internal errors exit 2. `compare` returns 0 for equal bytes, including identical malformed UTF-8. `--write` puts the accepted bytes on standard output and a status headline on standard error. Redirect it to a separate file to keep your draft available. `--write` never writes refused text; if the accepted bytes exceed `--output-bytes`, `--write` exits 3 with standard output empty.

## JSON

Add `--json` to write one report object. For raw output, use `--write` by itself, since `--json` and `--detail` use standard output for the report. Check the exit code and standard output before parsing.

Every report starts with `schema` (`6`), `operation` (`inspect`, `measure`, `anatomy`, `explain`, `admit` for a policy check, `compare` or `target`), `label` for a policy check or target (the preset the policy equals, `Custom`, or the target such as `code-bidi` or `terminal`), and `outcome`. A report with no result adds `error` (`output_capacity`, `storage_capacity`, `allocation_failed` or `internal`; none for `not-evaluated`) and `limit`, then names only the input `path` (`before` and `after` for `compare`).

- A policy check, `explain` and `target code-bidi` give `path`, `policy` (`edition`, `policy_string`, then `semantics`, the edition's digest and versions, `repertoire`, `rules`, `limits` and `bom`) and either a pass or a refusal. A pass gives `repair_count` and `accepted`: its `counts`, `ingress` (encoding, offset unit and any byte-order mark removed) and `repairs`. A refusal gives `ingress` and `refusal`: `at` (the check that failed), `counts` (the exact number of violations per rule, limit, repertoire or encoding), `violations` (`items` in order, `total` and `truncated`) and, when `--detail` asked for it, `diagnostic`, the refused value at that check. With `--detail` a pass adds `output`, the accepted text; `explain` always does. `explain` adds `encoding`, `range` and `range_excerpt`.
- `inspect` gives `path`, `edition` and its digest and versions, and `inspection`: `counts`, `characters` (`items`, `total`, `truncated`), `features` (nonzero counts of categories, properties and scripts), `scripts`, `ingress` and `occurrences`. `measure` gives `counts` alone. Malformed input gives `failure` (`location` and `reason`) instead.
- Locations count bytes of the original input, half-open: `{"kind":"exact","span":[2,5]}`, `disjoint` with `spans`, `covering`, or `whole_field` for a length limit. A repair gives `source` (in the original input), `before` (UTF-8 bytes of the text its pass read) and `surviving` (UTF-8 bytes of the accepted text, or `null` when no single range survives).
- `--detail` adds `source`, the input bytes in the escaped notation of the human report. `compare` gives `first_difference`, and with `--detail` `before_source` and `after_source`. `anatomy` and `target terminal` give their scalars, clusters or findings with the number left out. [Report fixtures](../tests/fixtures/inspector)

A report longer than `--output-bytes` keeps its outcome, `operation`, `label`, paths, the policy string and edition, a refusal's `at`, `counts`, total and first violation, a pass's counts and `repair_count`, and `inspect` or `measure` counts. It leaves out optional detail first (texts, the decoded policy, edition versions), then list entries beyond those, and adds `"cut":true`; a human report ends with `(report cut to the N-byte output cap)`. A list cut short reads `truncated: true` beside its `total`. When even the parts it keeps do not fit, the report is the output capacity error: outcome `stopped`, `error` `output_capacity`, exit 3. When that does not fit either, its headline goes to standard error.

## Caps

| Flag | Default | Scope |
| --- | ---: | --- |
| `--input-bytes` | 131,072 | Bytes of each input, shared by both files in a comparison. A longer input is not evaluated; the inspector reads at most one byte past the cap. |
| `--output-bytes` | 2,097,152 | Text an operation produces, such as repaired output, and the bytes of the report or of `--write` output. A refused value longer than the cap is left out. |
| `--storage-bytes` | Set from `--input-bytes`; `--help` prints it | Working storage an operation holds at once |
| `--findings` | 100 | Entries listed per list: violations, repairs, characters, terminal findings, scalars and grapheme clusters. A refusal always lists its first violation. Counts and verdicts never depend on it. |

An operation that needs more output or storage than its cap stops with exit status 3 and reports no result. A report longer than `--output-bytes` is cut as [JSON](#json) describes.
