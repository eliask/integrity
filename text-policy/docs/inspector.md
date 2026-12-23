# Inspect a text file

Run `text-inspect copied.txt` to learn what in a file deserves attention: it exits 1 and says "review recommended" when it finds hidden, deceptive or controlling characters, and exits 0 with "no inspection warnings" otherwise. Add a policy, such as `--field prose@1 --unrestricted` for a multiline field or `--field label@1 --unrestricted` for a display name, to check the file as that field would, and add `--json` when a program reads the result.

The release packages do not include the inspector: build it from the source repository. From the root of a checkout, with Rust 1.95 and a system linker, run the following command with the path to your copy in place of `copied.txt`.

```sh
cargo run --locked -p text-policy --bin text-inspect -- copied.txt
```

For a file with a TAB, 150 zero-width spaces and, on line 4, a RIGHT-TO-LEFT OVERRIDE (U+202E), the report reads as follows.

```text
draft.txt: review recommended: 151 warning locations
  Direction override     1  4:4  U+202E RIGHT-TO-LEFT OVERRIDE
  Hidden spacing       150  1:4  U+200B ZERO WIDTH SPACE
  Layout: Tab (1)
  2 of 151 warning locations shown
```

Each line names one kind of warning, how many places have it and the first of them as line:column, counting characters from 1. Warnings come first by kind: direction controls and other control characters, then hidden content (tag characters, unexplained variation selectors, joiners, zero-width spaces), deceptive spelling (mixed-script words, styled lookalikes, U+2800 and U+FFFC, a direction mark between two letters or digits), then other unusual text (detached or excessive combining marks, unassigned characters, nonstandard separators). Typography (direction marks elsewhere, superscripts such as m², emoji, Persian non-joiners, private use, non-NFC) and layout (TAB, CR line endings, repeated, outer and line-end spaces) are described on one line each and never warn. A mixed-script word names its odd letter, such as `U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word`, and hidden tag characters say what they spell. The counts are exact; the last line says how many of the warning locations the report showed. Ordinary text gives `copied.txt: no inspection warnings` and its length, such as `UTF-8, 382 characters, 6 lines`. A leading U+FEFF is read as the file's signature, not as hidden spacing. [The review@1 classes](design.md#inspect-a-text-experimental)

`--detail` lists every location kept, up to `--findings`, with its byte range, what else was found there and the source in printable ASCII:

```text
copied.txt: review recommended: 1 warning location
  1:2  bytes 2..5  Direction override  U+202E RIGHT-TO-LEFT OVERRIDE
  Source "copied.txt"  \u{00E9}\u{202E}x\u{000A}
```

The source line doubles a literal backslash, shows nonprinting and non-ASCII characters as escapes such as `\u{202E}`, and shows malformed bytes as escapes such as `\xFF`. Input that is not valid UTF-8 is reported as malformed with the place decoding failed, such as `invalid UTF-8 at bytes 1..2`, and exits 1; `--detail` still shows the whole source escaped, and `anatomy` lists the scalars before the failure. A file that starts with a UTF-16 byte-order mark adds the hint `looks like UTF-16LE (byte-order mark); use anatomy or explain with --encoding utf16le`, since those two operations decode UTF-16. Inspection never decides whether a field accepts a text; a policy does. [Counting units](design.md#choose-a-count)

## Read a refusal

A policy refuses a text at the first check that fails: decoding, a repair, the candidate before NFC, or the output. The headline names the first violation in source order; the next line names the check and counts every violation there, per rule, limit or repertoire.

```text
prose@1 (latin@1): refused (controls-except-lf@1 matched END OF TEXT (U+0003) at bytes 9..10) | edition u18.0.0-e18.0-cldr49-r1
  Refused at the candidate check: 2 violations (controls-except-lf@1 1; repertoire@1 1)
```

The headline starts with what the policy checks: the preset whose rules it has, with its packs and length limits, such as `prose@1 (latin@1)`; `prose@1, modified (rejects emoji@1)` for a policy at most three rules away from a preset; `Selected checks (rejects bidi-controls@1)` or `Selected checks (5 rules, latin@1)` otherwise; `Writing systems only (latin@1)`; `Length only (1 to 40 graphemes)`; or `No field restrictions`. The label depends on the policy alone, so a pinned string gets the label its rules give it, and the debugger shows the same one.

A length limit counts once, so its entry gives the measured length and the bound instead, such as `graphemes: 31, maximum 20`.

`--detail` lists the violations kept (the first 64, within `--findings`), the refused value at the failing check and the source. When the refusal holds more violations than it keeps, the last line says so, such as `85936 further violations not listed (a refusal keeps its first 64)`. The refused value is what the check saw, after any repairs before it. It is never accepted text.

```text
  bytes 9..10  controls-except-lf@1 matched END OF TEXT (U+0003)
  bytes 9..10  repertoire@1 matched END OF TEXT (U+0003) outside the selected repertoire
  Refused value at the candidate check  Total: 12\u{0003} EUR\u{000A}
  Source "draft.txt"  Total: 12\u{0003} EUR\u{000A}
```

A pass says `requirements met` when the policy changed nothing, `valid UTF-8` for a policy with no field restrictions, and `accepted with N repairs (the output differs)` when it repaired the text, with each repair's original bytes, replacement and what it changes. `--detail` adds the source and the output. For CI checks that must not rewrite the file, add `--require-unchanged`: a text the policy would repair is then refused with outcome `changed` and exit 1.

```text
prose@1: accepted with 4 repairs (the output differs) | output 9 bytes, 8 scalars, 8 UTF-16 units, 8 grapheme clusters | edition u18.0.0-e18.0-cldr49-r1
  bytes 7..9  cr@1 -> "\u{000A}" (spelling)
  bytes 11..13  cr@1 -> "\u{000A}" (spelling)
  bytes 6..7  line-end-whitespace@1 -> "" (discarded_whitespace)
  bytes 3..6  non-nfc@1 -> "\u{00E9}" (spelling)
```

`explain` shows the same admission with the original bytes in hex behind each violation and repair, each repair's ranges in the original input, in its pass and in the output, and takes `--range START..END` to mark and filter them. A range that starts or ends inside a scalar is marked so, in `explain` and in `anatomy`, which lists the scalars it overlaps whole.

## Choose an operation

Replace `copied.txt` in the Cargo command with the arguments below. Use `-` for standard input. Bare `text-inspect` also reads standard input. `text-inspect help OPERATION`, or `--help` after the operation, shows that operation's options with examples, and `text-inspect --help` lists every option, rule, preset and pack. Options take a value as `--option VALUE` or `--option=VALUE`; `-h` is `--help` and `-V` is `--version`.

For `compare` or `--policy`, use `-` for at most one input. For example, `compare - saved.txt` reads the first input from standard input and the second from `saved.txt`.

| Arguments | Result |
| --- | --- |
| `FILE` or `inspect FILE` | What deserves attention, by `review@1`: warnings, typography and layout, with exact counts |
| `measure FILE` | UTF-8 validity and the four counts |
| `--policy POLICY_FILE FILE` | Check against the `tp1:` string in a policy file |
| `--policy-string STRING FILE` | Check against a `tp1:` policy string or a short form |
| `--print-policy-string --policy-string SHORT_FORM` | Print the pinned `tp1:` string to store. Works with any policy selector in place of `--policy-string`. |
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
| `compare BEFORE AFTER` | Byte equality or the first differing offset, including for malformed UTF-8, and which input ended there when one is a prefix of the other |
| `--field source@1 FILE` | Check source code as stored: refuse direction controls, hidden characters, tag text and terminal controls, and change nothing. It cannot tell an identifier from a string or a comment. |
| `--reject bidi-controls@1 FILE` | Refuse literal direction controls alone; ASCII escape spellings such as `\u202E` pass. |
| `target terminal-output FILE` | What the text can do printed to a terminal, as a log is: escape sequences by family (CSI, window title, OSC 8 link, OSC 52 clipboard, unfinished), a CR without LF, backspace and other controls. LF, CRLF and TAB are ordinary. |
| `target terminal-paste FILE` | What the text can do pasted at a prompt: each line break, a final one included, runs a command; Ctrl+C, Ctrl+D, erase keys, TAB, escape sequences and a bracketed-paste end marker change what runs |
| `facts FILE` | Counts of every category, script, rule match and exemption, as JSON. Experimental. |

Repeat `--reject ID` or `--repair ID` to select rules. Repeat `--allow PACK` to allow a union of writing-system packs (when `--field` is omitted, omitted `--allow` selects an unrestricted repertoire). Field profiles (`prose@1`, `label@1`) accept either `--allow PACK` or `--unrestricted` (not both, and `--unrestricted` requires `--field`). `--policy FILE` cannot be combined with `--field`, `--allow`, `--unrestricted`, `--reject`, `--repair`, or `--limit`, and `--policy-string` cannot be combined with any of them or with `--policy`. The inspector checks rejected rules before NFC and requires the output to pass every selected rule. Set `--limit UNIT=MAX`, `UNIT=MIN..MAX`, `UNIT=MIN..` or `UNIT=..MAX` using `bytes`, `scalars`, `utf16`, or `graphemes`, such as `--limit graphemes=1..64` for a required name; limits count the accepted output. Run `text-inspect --help` for rule IDs and repair order. [Field profiles and rules](policies.md)

## Editions

Every report names the Unicode edition whose data it used, such as `edition u18.0.0-e18.0-cldr49-r1`; character names, categories, scripts and grapheme counts all come from that edition. A policy file or `tp1:` string names its own edition. For everything else, `--edition ID` selects one: `inspect`, `measure`, `anatomy`, `facts`, `target` and a policy built from `--field`, `--allow`, `--reject`, `--repair` or `--limit`. Without it, `text-inspect` uses the newest edition the build installs. `--edition` cannot be combined with `--policy` or `--policy-string`.

An edition the build does not install is refused with exit status 2, never replaced by another:

```text
text-inspect: edition "u18.0.0-e18.0-cldr49-r2" is not installed in this build (installed: u18.0.0-e18.0-cldr49-r1)
text-inspect: invalid policy string: edition "u18.0.0-e18.0-cldr49-r2" is not installed in this build (installed: u18.0.0-e18.0-cldr49-r1) (bytes 4..27)
```

The first line answers `--edition u18.0.0-e18.0-cldr49-r2`, the second a `tp1:` string naming that edition. [Unavailable editions](../spec/edition-manifest-1.md#unavailable-editions)

## Policy strings

A `tp1:` string is one exact policy: its Unicode edition, repertoire, the action of every rule it uses, its length limits and byte-order-mark handling, ending in a checksum. It fits in one shell argument, a URL fragment, a config file or a ticket. Get one from any policy selector or from the Policy string card of the text policy debugger, whose page link carries the same string, then pass it to `--policy-string` to check files with exactly that policy in any build that installs its edition. A build that cannot reproduce the policy refuses the string. A policy file holds the string on a line of its own, which is what `--print-policy-string` writes.

`text-inspect` reads a policy file line by line, so the file survives editors and checkouts: the policy line may end in LF, CRLF or nothing, and the file may add blank lines and comment lines whose first character other than spaces and tabs is `#`. Anything else, such as white space around the string, a comment after it or a second policy line, is refused with the line number and the cause. The string itself is parsed as strictly as `--policy-string` parses a `tp1:` string, and the library's `Policy::parse` takes the string alone, without a line ending.

```sh
text-inspect --print-policy-string --field prose@1 --allow latin@1 > prose-latin.txt
text-inspect --policy prose-latin.txt copied.txt
```

The string spells out every rule, so `prose@1` with `latin@1` is 347 bytes: `tp1:u18.0.0-e18.0-cldr49-r1:latin@1:bidi-controls@1=reject,…,unassigned@1=reject:884a6cef731c30a4`. Reports name a policy `prose@1` or `label@1` when its rules are exactly that preset's, adding its packs and limits, and otherwise describe what it checks, as [Read a refusal](#read-a-refusal) shows.

You can also type a short form, which leaves out `tp1:`, the edition and the checksum, and can start from a preset, such as `prose@1:latin@1:emoji@1=reject` for `prose@1` that also refuses emoji, or `any:invisibles@1=reject` for one rule alone. `RULE=permit` removes one of the preset's rules. Only `--policy-string` and debugger links expand short forms, always under the newest edition the build installs; a policy file must hold a pinned string. `text-inspect` writes the `tp1:` string it expanded to on standard error, starting `policy: tp1:u18.0.0-e18.0-cldr49-r1:latin@1:`. Store that string, not the short form, because the same short form names a different policy once a newer edition is installed. Policy reports from `--json` include the pinned string as `policy.policy_string`.

A short form takes packs and settings in any order, each once, and no setting that repeats what the preset already does; a preset alone, such as `prose@1`, selects the unrestricted repertoire. A string starting with `tp1:` must be exact. An invalid string exits 2 and names the defect and the bytes that show it, such as `its checksum "0000000000000000" (bytes 331..347) does not match the rest of the string`, and a string cut short says that it ends without its checksum. [Policy string specification](../spec/policy-string-1.md)

## Ranges and shortened lists

Every range of the input the inspector reports counts bytes of the file, half-open from zero, also when `explain` or `anatomy` decodes it with `--encoding utf16le` or `utf16be`; `anatomy` adds each scalar's UTF-16 code units, as in `[4..6) u16[2..3)`. `explain` counts the accepted output, and gives each repair's range in its pass and in the output, in UTF-8 bytes of the decoded text; for UTF-16 input it says so in a `units` line.

Counts are always exact; lists can be shortened. `--findings` (default 100) bounds every list a report shows, and a refusal keeps at most its first 64 violations. A human report ends a shortened list with a line such as `2 further violations not listed`, adding `(a refusal keeps its first 64)` when that ceiling, not `--findings`, left them out. In JSON, a shortened list has `total` beside its `items` and `"truncated":true`, and a pass lists at most `--findings` repairs, with `repair_count` counting all of them. To check a whole ledger, raise `--findings` until the listed repairs equal `repair_count`.

## Count what texts contain

`facts` counts what a text contains under one edition, independently of any policy, so a statistical tool or a corpus study can use the counts without running or parsing a policy. A match is a fact, not a refusal: `facts` exits 0 whenever counting completes, 1 for malformed UTF-8 and 3 when a text is longer than `--input-bytes` or needs more working storage than `--storage-bytes`. Its output is always JSON in an experimental format that every result and summary names in `format`.

```sh
text-inspect facts copied.txt
text-inspect facts --samples samples.jsonl --by language --results results.jsonl > summary.json
text-inspect facts --merge part-1.json part-2.json > summary.json
text-inspect facts --manifest
```

- **Features.** Each feature has an ID such as `prop/gc/Cf@1` (General_Category), `script/scx/Thai@1` (Script_Extensions membership), `rule/invisibles@1` (every completed match of that rule against the original text, without repairs), `repertoire/latin@1` (what that one pack refuses) or `exempt/invisibles@1/word-break-zwsp` (a zero-width space that `invisibles@1` passes between Thai words). `--manifest` lists them in order with their counting unit, under the inspection format `inspection-experimental-3`. Every result carries `feature_digest`, the SHA-256 of that manifest, so counts from different vocabularies cannot be mixed by mistake.
- **One text.** A result (`"format":"inspection-result-experimental-1"`) gives the lengths, the nonzero counts, up to `--spans` byte spans per feature (default 4) and two flags. `counts_complete` is false only when counting stopped. `detail_complete` is false when spans were left out, which never changes a count.
- **Samples.** `--samples` reads JSON Lines records with a string `id` and a string `text`, inspects each text on its own, and prints a summary (`"format":"inspection-summary-experimental-1"`) per value of the `--by` field. The summary holds integer counts as decimal strings, the SHA-256 of each samples file, and up to `--witnesses` spans per feature (default 5). It keeps the spans with the lowest hash of sample, feature and span, so `--merge` of summaries over disjoint samples gives the same summary as one run. Merging the same samples file twice fails.
- **Bounds.** A samples run keeps every sample ID to refuse duplicates, and a summary keeps one entry per stratum. `--max-ids` (default 1,000,000), `--max-id-bytes` (default 67,108,864) and `--max-strata` (default 4,096, also checked when merging) bound them. Exceeding one exits 2 with a message naming the bound.
- **Scalar inventory.** `--inventory` inspects every Unicode scalar value alone, and `--ranges ID` lists one population. [Coverage audit](../coverage/u18.0.0-e18.0-cldr49-r1/audit.md)

## Outcomes and exit codes

Each conclusion has its own outcome, which `--json` gives as `outcome` and the human headline as its verdict.

| Outcome | Exit | Meaning |
| --- | --- | --- |
| `clear` | 0 | `inspect` found nothing that warns |
| `pass` | 0 | An accepted text, valid UTF-8 for `measure` or `anatomy`, identical bytes, or nothing for a terminal target to flag |
| `attention` | 1 | `inspect` found a warning, or a terminal target found something that can act on a terminal or the program reading it |
| `refuse` | 1 | The policy refuses the text, including malformed input it refuses at decoding |
| `changed` | 1 | With `--require-unchanged`, the policy accepts the text only with repairs |
| `invalid` | 1 | `inspect`, `measure`, `anatomy` or a terminal target read malformed input |
| `different` | 1 | `compare` found a differing byte |
| `not-evaluated` | 3 | An input is longer than `--input-bytes` |
| `stopped` | 3 | The operation or its report needs more output or storage than its cap, or an allocation failed |

Usage, I/O and internal errors exit 2, as does an invalid policy or an edition the build does not install. When the program reading standard output stops early, as `head` does, a report ends quietly with the exit status of its outcome, and `--write` exits 2 quietly, since the accepted bytes were not all delivered. A standard output that cannot be written, such as one opened read-only, is an error. `compare` returns 0 for equal bytes, including identical malformed UTF-8. `--write` puts the accepted bytes on standard output and a status headline on standard error. Redirect it to a separate file to keep your draft available. `--write` never writes refused text; if the accepted bytes exceed `--output-bytes`, `--write` exits 3 with standard output empty.

## Machine-readable output

The human report is for people and can change between releases. For programs, add `--json` to write one report object, and check the exit code and standard output before parsing. For the accepted bytes themselves, use `--write` by itself, since `--json` and `--detail` use standard output for the report. `facts` writes JSON without `--json`.

Every `--json` report starts with `schema` (`8`), `operation` (`inspect`, `measure`, `anatomy`, `explain`, `admit` for a policy check, `compare` or `target`), `label` for a policy check or target (the policy's description, as the human headline gives it, or the target, `terminal-output` or `terminal-paste`), and `outcome`. A report with no result adds `error` (`output_capacity`, `storage_capacity`, `allocation_failed` or `internal`; none for `not-evaluated`) and `limit`, then names only the input `path` (`before` and `after` for `compare`). An input's name is a JSON string; a name that is not UTF-8 has U+FFFD in place of each malformed sequence, and `path_bytes_hex` (`before_bytes_hex`, `after_bytes_hex`) gives its exact bytes in hex.

- A policy check and `explain` give `path`, `policy` (`edition`, `policy_string`, then `semantics`, the edition's digest and versions, `repertoire`, `rules`, `limits` and `bom`) and either a pass or a refusal. A pass gives `repair_count` and `accepted`: its `counts`, `ingress` (encoding, offset unit and any byte-order mark removed) and `repairs`. A refusal gives `ingress` and `refusal`: `at` (the check that failed), `counts` (the exact number of violations per rule, limit, repertoire or encoding), `violations` (`items` in order, `total` and `truncated`) and, when `--detail` asked for it, `diagnostic`, the refused value at that check. With `--detail` a pass adds `output`, the accepted text; `explain` always does. `explain` adds `encoding`, `range` and `range_excerpt`. These are the same admission records the C library writes. [C, Python and WebAssembly](../../text-policy-ffi/README.md)
- `inspect` gives `path` and `review`, the `review@1` record the debugger and the browser extension read too: `classification`, `edition`, `format` (`inspection-experimental-3`), `medium` (`file`), `outcome`, `warnings`, `classes` (locations per class), `reasons` (locations per reason, with its label), `rules` (raw matches per rule), `counts`, `ingress` and `locations` (`items` in rank order, `total`, `truncated`), each with its `class`, `reason`, `secondary` reasons, `rules`, `span`, `line`, `column`, `scalars` and, where they apply, `tags`, `possible_bytes` and `word`. Malformed input gives a `review` with `error` and `location`. The record is experimental: read it only after checking `format`. [The review record](design.md#inspect-a-text-experimental) `measure` gives `edition` and `counts`, or `failure` (`location` and `reason`) for malformed input.
- Locations are half-open byte ranges of the original input: `{"kind":"exact","span":[2,5]}`, `disjoint` with `spans`, `covering`, or `whole_field` for a length limit. A repair gives `rule`, `before` (UTF-8 bytes of the text its pass read), `replacement`, `source` (in the original input) and `surviving` (UTF-8 bytes of the accepted text, or `null` when no single range survives). [Coordinates](design.md#coordinates)
- `--detail` adds `source`, the input bytes in the escaped notation of the human report. `compare` gives `first_difference`, `ended` (`before` or `after`) when that input is a prefix of the other, and with `--detail` `before_source` and `after_source`. `anatomy` gives its scalars and clusters with the number left out. A terminal target gives `total`, `kinds` (each kind found and its count, most serious first) and `findings`, each with its `kind`, `source`, plain `message` and terminal `detail`, and for an escape sequence whether it is `complete` and an escaped `excerpt`. [Report fixtures](../tests/fixtures/inspector)

A report longer than `--output-bytes` leaves out optional detail first (texts, the decoded policy, edition versions), then list entries beyond a refusal's first violation, and adds `"cut":true`; a human report ends with `(report cut to the N-byte output cap)`. Everything else stays: the outcome, `operation`, `label`, paths, the policy string and edition, a refusal's `at`, `counts`, total and first violation, a pass's counts and `repair_count`, and an `inspect` record's counts. When that does not fit, the report is the output capacity error: outcome `stopped`, `error` `output_capacity`, `limit`, exit 3. When even that does not fit, a JSON report is the error alone, `{"schema":8,"operation":"inspect","outcome":"stopped","error":"output_capacity","limit":50}`, whatever its length, so a program always reads a document; a human report's headline goes to standard error.

## Caps

| Flag | Default | Scope |
| --- | ---: | --- |
| `--input-bytes` | 131,072 | Bytes of each input, each file of a comparison on its own. A longer input is not evaluated, and the headline names it and the flag that raises the cap; the inspector reads at most one byte past the cap. |
| `--output-bytes` | 16 per input byte, at least 2,097,152 | Text an operation produces, such as repaired output, and the bytes of the report or of `--write` output. A refused value longer than the cap is left out. The default grows with `--input-bytes`, so a check of a large file that `--input-bytes` admits is not stopped by its own accepted copy. |
| `--storage-bytes` | 72 per input byte plus 65,536: 9,502,720 for the default input cap | Working storage the engine holds at once in `inspect`, `measure`, a policy check and `explain`. A check that copies nothing, such as a pass with no repairs, needs none. `anatomy`, `compare` and the terminal targets use no engine storage, `--input-bytes` and `--findings` bound what they hold, and they refuse the flag. |
| `--findings` | 100 | Entries listed per list: inspection locations, violations, repairs, terminal findings, scalars and grapheme clusters. A refusal always lists its first violation and keeps at most its first 64. Counts and verdicts never depend on it. |

An operation that needs more output or storage than its cap stops with exit status 3 and reports no result. A report longer than `--output-bytes` is cut as [Machine-readable output](#machine-readable-output) describes.
