# Inspect a text file

Run `text-inspect --detail copied.txt` to see unusual characters and the original source order in printable ASCII. Use `--field prose@1 --unrestricted` (or `--field prose@1 --allow latin@1` for pack-restricted checking) to check a multiline field, `--field label@1 --unrestricted` for a display name, `--policy policy.txt` to load a policy file, or `--policy-string` to select a policy by its one-line `tp1:` string. Use `compare` to see whether two files have the same bytes.

From the repository root with Rust 1.95 and a system linker, run the following command with the path to your copy in place of `copied.txt`.

```sh
cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt
```

If the file contains `é` followed by a RIGHT-TO-LEFT OVERRIDE and `x`, its report reads as follows.

```text
inspect: valid UTF-8 | 6 bytes, 3 scalars, 3 UTF-16 units, 3 grapheme clusters | edition u18.0.0-e18.0-cldr49-r1
  at source 1 bytes 2..5  RIGHT-TO-LEFT OVERRIDE (U+202E, Cf, Bidi_Control, Default_Ignorable_Code_Point)
  Source "copied.txt"  \u{00E9}\u{202E}x
```

The control starts at byte 2 and ends before byte 5. The source line doubles a literal backslash, shows nonprinting and non-ASCII characters as escapes such as `\u{202E}`, and shows malformed bytes as escapes such as `\xFF`. When strict UTF-8 decoding fails on `inspect`, the inspector continues with a bounded raw-byte diagnostic recovery pass in the CLI so bytes after the first invalid sequence can still be escaped and observed. The [Rust API guide](design.md#choose-a-count) defines the four counting units.

## Choose an operation

Replace `--detail copied.txt` in the Cargo command with the arguments below. Use `-` for standard input. Bare `text-inspect` also reads standard input.

For `compare` or `--policy`, use `-` for at most one input. For example, `compare - saved.txt` reads the first input from standard input and the second from `saved.txt`.

| Arguments | Result |
| --- | --- |
| `FILE` | UTF-8 validity, counts, and scalar observations |
| `measure FILE` | Strict UTF-8 validity and the four counts without diagnostic recovery |
| `--policy POLICY_FILE FILE` | Evaluate against the `tp1:` string in a policy file |
| `--policy-string STRING FILE` | Evaluate against a `tp1:` policy string or a short form |
| `--print-policy-string --policy POLICY_FILE` | Print the policy's `tp1:` string. Works with any policy selector in place of `--policy`. |
| `--field prose@1 --unrestricted FILE` | Check unrestricted multiline prose |
| `--field label@1 --unrestricted FILE` | Check an unrestricted display name or single-line label |
| `--field prose@1 --allow latin@1 FILE` | Check multiline prose restricted to `latin@1` and report coalesced paste repairs |
| `--field label@1 --allow latin@1 FILE` | Check a single-line title or label restricted to `latin@1` |
| `--allow latin@1 FILE` | Check the Latin repertoire on its own |
| `--field prose@1 --allow cjk-limited@1 --allow latin@1 FILE` | Check prose that uses CJK and Latin. Repeat `--allow` for additional packs. |
| `--reject tag-payloads@1 FILE` | Refuse an unexplained Unicode tag payload |
| `--repair non-nfc@1 --limit bytes=4096 --write FILE > normalized.txt` | Write accepted normalized UTF-8 bytes if they pass |
| `compare BEFORE AFTER` | Byte equality or the first differing offset, including for malformed UTF-8 |
| `target code-bidi FILE` | Refusal for literal controls that affect text direction. ASCII escape spellings pass. |
| `target terminal FILE` | Possible effects of pasting the bytes into a terminal |
| `facts FILE` | Counts of every category, script, rule match and exemption, as JSON. Experimental. |

Repeat `--reject ID` or `--repair ID` to select rules. Repeat `--allow PACK` to allow a union of writing-system packs (when `--field` is omitted, omitted `--allow` selects an unrestricted repertoire). Field profiles (`prose@1`, `label@1`) accept either `--allow PACK` or `--unrestricted` (not both, and `--unrestricted` requires `--field`). `--policy FILE` cannot be combined with `--field`, `--allow`, `--unrestricted`, `--reject`, `--repair`, or `--limit`, and `--policy-string` cannot be combined with any of them or with `--policy`. The inspector checks rejected rules before NFC and requires the output to pass every selected rule. Set `--limit UNIT=MAX` using `bytes`, `scalars`, `utf16`, or `graphemes`. Run `text-inspect --help` for rule IDs and repair order. [Field profiles and rules](policies.md)

Every report names the Unicode edition whose data it used, such as `edition u18.0.0-e18.0-cldr49-r1`. Character names, categories, scripts and grapheme counts all come from that edition. `--edition ID` selects it for `inspect`, `measure`, `anatomy`, `facts`, `target` and a policy built from `--field`, `--allow`, `--reject`, `--repair` or `--limit`; without it, `text-inspect` uses the newest edition the build installs. A policy file or `tp1:` string names its own edition, so `--edition` cannot be combined with `--policy` or `--policy-string`. An edition the build does not install is refused with exit status 2.

## Count what texts contain

`facts` counts what a text contains under one edition, independently of any policy, so a statistical tool or a corpus study can use the counts without running or parsing a policy. A match is a fact, not a refusal: `facts` exits 0 whenever counting completes, 1 for malformed UTF-8 and 3 when a budget runs out. The format is experimental, and every result and summary names it in `format`.

```sh
text-inspect facts copied.txt
text-inspect facts --samples samples.jsonl --by language --results results.jsonl > summary.json
text-inspect facts --merge part-1.json part-2.json > summary.json
text-inspect facts --manifest
```

- **Features.** Each feature has an ID such as `prop/gc/Cf@1` (General_Category), `script/scx/Thai@1` (Script_Extensions membership), `rule/invisibles@1` (every completed match of that rule against the original text, without repairs), `repertoire/latin@1` (what that one pack refuses) or `exempt/invisibles@1/word-break-zwsp` (a zero-width space that `invisibles@1` passes between Thai words). `--manifest` lists them in order with their counting unit. Every result carries `feature_digest`, the SHA-256 of that manifest, so counts from different vocabularies cannot be mixed by mistake.
- **One text.** A result gives the lengths, the nonzero counts, up to `--spans` byte spans per feature (default 4) and two flags. `counts_complete` is false only when counting stopped. `detail_complete` is false when spans were left out, which never changes a count.
- **Samples.** `--samples` reads JSON Lines records with a string `id` and a string `text`, inspects each text on its own, and prints a summary per value of the `--by` field. The summary holds integer counts as decimal strings, the SHA-256 of each samples file, and up to `--witnesses` spans per feature (default 5). It keeps the spans with the lowest hash of sample, feature and span, so `--merge` of summaries over disjoint samples gives the same summary as one run. Merging the same samples file twice fails.
- **Scalar inventory.** `--inventory` inspects every Unicode scalar value alone, and `--ranges ID` lists one population. [Coverage audit](../coverage/u18.0.0-e18.0-cldr49-r1/audit.md)

## Policy strings

A `tp1:` string is one exact policy: its Unicode edition, repertoire, the action of every rule it uses, its length limits and byte-order-mark handling, ending in a checksum. It fits in one shell argument, a URL fragment, a config file or a ticket. Get one from any policy selector or from the Policy string card of the text policy debugger, whose page link carries the same string, then pass it to `--policy-string` to check files with exactly that policy, in this build or any later one that supports its edition. A build that cannot reproduce the policy refuses the string. A policy file holds the string, optionally followed by one newline, which is what `--print-policy-string` writes.

```sh
text-inspect --print-policy-string --field prose@1 --allow latin@1 > prose-latin.txt
text-inspect --policy prose-latin.txt copied.txt
```

The string spells out every rule, so `prose@1` with `latin@1` is 396 bytes: `tp1:u18.0.0-e18.0-cldr49-r1:latin@1:bidi-controls@1=reject,…,unassigned@1=reject:2cac4230670e2171`. Reports label a policy `prose@1` or `label@1` when its rules are exactly that preset's, whatever its repertoire and limits, and `Custom` otherwise.

You can also type a short form, which leaves out `tp1:`, the edition and the checksum, and can start from a preset, such as `prose@1:latin@1:emoji@1=reject` for `prose@1` that also refuses emoji, or `any:invisibles@1=reject` for one rule alone. `RULE=permit` removes one of the preset's rules. A short form uses the newest edition in this build, so `text-inspect` writes the `tp1:` string it expanded to on standard error, starting `policy: tp1:u18.0.0-e18.0-cldr49-r1:latin@1:`. Keep that string, because the same short form can mean a different policy after an edition upgrade. Policy reports from `--json` include the `tp1:` string as `policy.policy_string`.

`text-inspect` accepts only the canonical spelling: packs and settings in ASCII order, and in a short form no setting that repeats what the preset already does. A string starting with `tp1:` must be exact. An invalid string exits 2 and names the defect and the bytes that show it. [Policy string specification](../spec/policy-string-1.md)

## Exit codes

| Code | Outcome |
| --- | --- |
| 0 | Valid UTF-8, passing policy, equal bytes, or clear terminal check |
| 1 | Malformed UTF-8, policy refusal, byte difference, or terminal check that needs review |
| 2 | Usage, I/O, or internal failure |
| 3 | Incomplete work because a budget ran out |

`compare` returns 0 for equal bytes, including identical malformed UTF-8. `--write` puts accepted `Outcome::Pass` output bytes on standard output and sends a status headline to standard error. Redirect it to a separate file to keep your draft available. `--write` never emits a refused candidate; if accepted output bytes exceed remaining work or `--output-bytes`, `--write` exits 3 with standard output empty.

## JSON

Add `--json` to write one report object. For raw profile output, use `--write` by itself, since `--json` and `--detail` use standard output for the report.

Check the exit code and standard output before parsing. If the report exceeds `--output-bytes`, the inspector keeps the exit code and emits a shorter object with the schema version (`5`), `operation`, `outcome`, and any `exhaustion` limit. It tries to include the `reason`, `deciding_refusal`, `attribution` (or `first_difference` for comparisons), then notices about incomplete findings (`findings_complete: false`), unavailable detail (`detail_unavailable: true`), and `limits` entries. A short rule refusal gives the rule ID in `reason` and omits `attribution` if only the reason and deciding tuple fit. If even the compact object exceeds the cap, it writes the headline to standard error.

Each object has `schema` set to `5`, an `operation` such as `inspect`, `measure`, `prose@1`, `label@1`, `Custom`, `code-bidi`, `terminal`, or `compare`, and an `outcome` (`pass`, `refuse`, or `incomplete`).

- `incomplete` includes `exhaustion` (`input_bytes`, `work`, `output_bytes`, `working_storage`, `allocation_failed`, or `internal`). Reports omit detailed source strings (`source`, `before_source`, `after_source`, `output`, `refused_candidate`) when incomplete.
- `inspect` and `measure` include `edition`, `edition_digest`, `unicode`, `emoji`, `cldr`, `sources`, `sections` (`counts`, `observations`), `counts`, `consumed_signature`, `omitted_observations`, and `observations`. On invalid UTF-8 `inspect` falls back to bounded raw-byte `observations` with `scanned` so observations after the invalid sequence remain inspectable. `terminal` includes `edition`.
- Each `sections` entry is `complete` (everything found is listed), `truncated` (the list stops at `--findings` and `omitted_findings` or `omitted_observations` counts the rest), `{"incomplete": EXHAUSTION}` (a budget ran out first) or `omitted` (not computed). Any truncated or incomplete list adds `findings_complete: false`.
- Policy evaluations (`prose@1`, `label@1`, `Custom`, `code-bidi`) include `policy` (`semantics: "core@1"`, edition metadata, `label`, `policy_string`, `repertoire`, `rules`, `limits`, and `bom`), `sources`, `sections` (`counts`, `findings`, `observations`, `edit_map`), `input_counts`, `candidate_counts`, `output_counts`, `consumed_signature`, `omitted_findings`, `findings`, `omitted_observations`, `observations`, `repairs`, and `limits`.
- Refusals include `reason`, `deciding_refusal` (`class`, `target`, `source`), and `attribution`. Every retained `findings` entry gives `matcher`, `kind`, `name`, optional `scalar`/`classes`/`decomposition_tag`, and `attribution`. Every `repairs` entry gives `rule`, `impact`, `pass_input_range`, `replacement`, `attribution`, and `final_span`. Every `limits` entry gives `unit`, `min`, `max`, `actual`, and `fit_boundary` (`fits_through` with `offset`, `no_fit`, or `unavailable`). With `--detail`, passing evaluations can include `output` and refusals can include `refused_candidate` when candidate text is available within budgets. [Report fixtures](../tests/fixtures/inspector)

## Budgets

| Flag | Default | Scope |
| --- | ---: | --- |
| `--input-bytes` | 131,072 | Input bytes per invocation, shared by both files in a comparison |
| `--work` | 8,388,608 | Processing across all passes, including detail rendering and `--write` copy allowance |
| `--findings` | 100 | Retained findings and observations, with the same verdict at any cap. Use `--detail` to show all retained findings in the text report. |
| `--output-bytes` | 2,097,152 | Report or profile output bytes |
