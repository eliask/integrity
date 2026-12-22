# The `core@1` evaluation contract

Use this specification to implement single-field admission and to compare decisions and repair ledgers across implementations. Read the policy from its pinned `tp1` string, which names its edition, and take the Unicode data and algorithms from that edition. Consult the policy catalogue for matcher definitions, match boundaries and selector behaviour. [Policy string 1](policy-string-1.md) · [Policy catalogue](../docs/policies.md)

## Evaluation stages

Let `x` be the strictly decoded original text, `c` the candidate after preliminary repairs, and `y` the final output after NFC if authorized. Internal text is UTF-8. Pass requires all predicates and limits to hold, all changes to have ledger records, and admission to complete within the operational caps.

| Stage | What applies | Effect of a match |
| --- | --- | --- |
| Input to an authorized repair pass | The one rule selected for repair at this pass | Authorizes the rule's defined replacement at that match. The pass must satisfy its structural checks. |
| Candidate `c` | Every rejected rule and the selected repertoire | Refusal. Skip NFC and later semantic checks if a candidate predicate fails. |
| Output `y` | Every rejected rule and the selected repertoire | Refusal. |
| Output `y` | Every repaired rule, including NFC | Failed postcondition (`StillMatches`). |
| Output `y` | Every configured field limit | Refusal if a count falls outside its inclusive bounds. |

An unrestricted repertoire supplies a predicate that always succeeds. The source `x` has no rule guard. For example, label edge trimming removes a leading TAB before the candidate repertoire check. With `repair(non-nfc@1)` alone, `"e\u{0301}"` reaches NFC and passes as `"\u{00E9}"`. With the Latin repertoire also selected, `"\u{212A}"` fails on the candidate even though its NFC is `"K"`. Candidate guards therefore constrain source spellings after authorized preliminary changes.

An implementation may reuse the candidate results for byte-identical output, so an occurrence is never reported twice, but it still checks the repair postconditions. It may establish a postcondition by construction, as the current engine does for CR and NFC. These shortcuts must preserve the outcome, the violations and the ledger. [`Stages::run` and `check` in admission.rs](../src/admission.rs) · [`CompiledPlan`](../src/profile.rs)

## Refusals

A refusal reports every violation at the first stage that fails, and nothing from a later stage. An evaluator never repairs or normalizes a refused value to look for more.

| Failing stage | Its violations |
| --- | --- |
| Strict ingress | The first malformed subsequence, with its range in the original input. |
| An authorized preliminary repair, in repair priority | Every structural conflict of that pass. No later pass runs. |
| Candidate `c` | Every match of every rejected rule and every repertoire failure. |
| Output `y` | Every match of every rejected rule, every repertoire failure, every failed repair postcondition and every violated length bound, including a maximum and a minimum violated at once. |

A violation is `(checkpoint, reason, location)`. The checkpoint is the failing stage, and for a preliminary repair also its rule.

| Reason | Content |
| --- | --- |
| `Rule` | The rejected rule and its match kind. |
| `OutsideRepertoire` | The match kind. The inspector displays the repertoire as `repertoire@1`. |
| `RepairConflict` | The repaired rule and the cause: `ChangesGraphemeSegmentation` from a structural check, `StillMatches` from a postcondition. |
| `Limit` | The unit, the direction, the configured bound and the actual count of `y`. |
| `InvalidEncoding` | The encoding error. The source carries its encoding and offset unit. |

A location counts in the original input's units. It is one exact span, two or more disjoint exact spans, a conservative covering span, or the whole field for a limit. A location of more than 16 disjoint spans is reported as its covering span. A violation whose correspondence cannot be established covers the whole input.

Order the violations by the start of their location, then its end, then catalogue order, then the order found. Catalogue order is the order in which the policy catalogue lists the rules, with the repertoire immediately before `mixed-script-words@1`. Whole-field limits follow the located violations, maxima before minima, each in unit order `bytes`, `scalars`, `utf16`, `graphemes`. Overlapping violations from different matchers are all kept.

A refusal carries the exact number of violations for each subject (each rule, the repertoire, each limit unit and direction, and the encoding) and the first 64 violations in this order, marked as truncated when there are more. Detail never turns a refusal into a capacity error. A copy of the refused value at the failing stage is optional diagnostic evidence, never accepted text. It is left out when it is longer than the output cap.

### Active matchers

At the candidate, activate rejected rules and the repertoire. At the output, also activate the postconditions of repaired rules. Each active matcher reports every complete occurrence with its own frozen match boundaries, and each occurrence is a violation.

For `nonstandard-separators@1`, contiguous runs of U+3000 adjacent to a CJK script letter (`Hani`, `Hira`, `Kana`, `Hang`, `Bopo`), listed CJK punctuation, or U+3007 are admitted (while `cjk-limited@1` under Repertoire checks single-scalar U+3000 adjacency). For `invisibles@1` and `detached-marks@1`, registered two-scalar non-emoji variation sequences from `StandardizedVariants.txt` and `IVD_Sequences.txt` are admitted alongside emoji sequences (while restricted packs still admit only pack-defined spellings). [`Matcher` and `run` in matchers.rs](../src/matchers.rs) · [`CompiledPlan` in profile.rs](../src/profile.rs) · [`check` in admission.rs](../src/admission.rs)

### Length limits

Final counts use the number of UTF-8 bytes, Unicode scalar values, 16-bit UTF-16 units, or default extended grapheme clusters in `y`. Minima and maxima are independent across units.

With an unrestricted repertoire and no rules, `"a"` with minima of two scalars and two graphemes refuses with two violations: the scalar minimum, then the grapheme minimum, each with bound 2 and actual 1. The same input with a byte minimum of two and a grapheme maximum of zero refuses with the grapheme maximum (bound 0, actual 1), then the byte minimum (bound 2, actual 1).
With an unrestricted repertoire and no rules, `"a"` with minima of two scalars and two graphemes decides `(MinLimitNotMet, (scalars, 2), input)`. The same input with a byte minimum of two and a grapheme maximum of zero decides `(MaxLimitExceeded, (graphemes, 0), input)`.

### Ingress and source coordinates

Each source states its stage, encoding and offset unit. Raw UTF-8, UTF-16LE and UTF-16BE input use `bytes` from the start of the supplied buffer. Native UTF-16 slices use `utf16-units`, counting 16-bit units from the start of the slice. Decoded `x` and the later internal text values use UTF-8 byte offsets. The ingress map projects from decoded `x` back to the original input. Report a consumed signature separately at its original byte range `[0,3)` for UTF-8 or `[0,2)` for UTF-16LE or UTF-16BE. Subsequent ingress offsets still count from byte zero. [`bom=strip`](policy-string-1.md#meaning)

Decode strictly and report the first encoding error in source order. For UTF-8, report the first maximal subpart of an ill-formed sequence. For native UTF-16, report the first unpaired surrogate as `[i,i+1)` in `utf16-units`. For raw UTF-16LE or UTF-16BE, read full two-byte units in the declared byte order after any consumed signature. An unpaired high or low surrogate starting at byte `i` has span `[i,i+2)`. If a high surrogate is followed by only one final byte, report the high surrogate's two-byte span. If every preceding unit decoded successfully, an odd trailing byte has span `[len-1,len)`, where `len` is the supplied buffer length in bytes. A budget cutoff that could still complete a valid sequence does not establish an encoding error. [Unicode 18, encoding forms and maximal subparts](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-3/)

With signature stripping enabled, the UTF-16LE bytes `FF FE 61 00 62` report the consumed signature at `[0,2)` and the encoding error at `[4,5)`. The UTF-16BE bytes `FE FF D8 00 DC` report the consumed signature at `[0,2)` and the unpaired high surrogate at `[2,4)`.

### Executed refusal examples

Each row was run with the current inspector, UTF-8 ingress, default caps and the pinned UCD 18 tables. `P` is `--field prose@1 --allow latin@1`. `L` is `--field label@1 --allow latin@1`. In the options column `-R` expands to `--reject`, `-E` to `--repair`, `-A` to `--allow` and `-M` to `--limit`. Every rule or pack name in that column has suffix `@1`. Input spells bytes using Bash `printf '%b'` escapes in a UTF-8 locale, with `\uXXXX` and `\UXXXXXXXX` for scalars. A bare matcher ID in a tuple means `Rule(id)`. The final column is the current inspector's original byte evidence, half-open.

The failing check is normative. Row 12 fails at the candidate check: `[0,3)` is the Kelvin sign in the original input, which NFC would turn into `K`. Row 17 fails at the output check, after NFC reorders the virama; row 18 at the candidate check, before NFC could put the virama last.

| # | Input | Options | Failing check | Violations in order, with original byte ranges |
| --- | --- | --- | --- | --- |
| 1 | `\x03a\u202e` | `-R controls -R bidi-controls` | Candidate | `controls@1` `[0,1)`; `bidi-controls@1` `[2,5)` |
| 2 | `\u202ea\U000e0061` | `-R bidi-controls -R tag-payloads` | Candidate | `bidi-controls@1` `[0,3)`; `tag-payloads@1` `[4,8)` |
| 3 | `\u202ea\U0001f600` | `-R bidi-controls -R emoji` | Candidate | `bidi-controls@1` `[0,3)`; `emoji@1` `[4,8)` |
| 4 | `x\u202e\u2066` | `-R bidi-controls` | Candidate | `bidi-controls@1` `[1,4)`; `bidi-controls@1` `[4,7)` |
| 5 | `\u200ba\r` | `-R paste-debris -R cr` | Candidate | `paste-debris@1` `[0,3)`; `cr@1` `[4,5)` |
| 6 | `\ta\r\n` | `-R controls-except-tab-lf -R line-breaks` | Candidate | `line-breaks@1` `[2,4)`, CRLF |
| 7 | `\ue000a\U0001d400` | `-R private-use -R styled-alphanumerics` | Candidate | `private-use@1` `[0,3)`; `styled-alphanumerics@1` `[4,8)` |
| 8 | `\ufdd0a\ue000` | `-R private-use -R unassigned` | Candidate | `unassigned@1` `[0,3)`; `private-use@1` `[4,7)` |
| 9 | `p\u0430ypal` | `P` | Candidate | `Repertoire` `[1,3)` |
| 10 | `p\u0430ypal` | `L -A cyrillic-limited` | Candidate | `mixed-script-words@1` `[0,7)` |
| 11 | `\u0301a` | `P` | Candidate | `detached-marks@1` `[0,2)`; `Repertoire` `[0,2)` |
| 12 | `\u212a` | `P` | Candidate | `Repertoire` `[0,3)` |
| 13 | `a  b\nc` | `L` | Candidate | `repeated-spaces@1` `[1,3)`; `line-breaks@1` `[4,5)` |
| 14 | `a \u0301` | `P` | Repair `line-end-whitespace@1` | `RepairConflict(ChangesGraphemeSegmentation)` of `line-end-whitespace@1` at `[0,1)` and `[2,4)` |
| 15 | `\u202e\U0001f600\u0301` | `-R bidi-controls -E emoji` | None: `tp1` and the current crate reject `emoji@1=repair` with `NoRepair` | The pre-1.0 baseline gave `RepairConflict(SplitsGrapheme)` of `emoji@1` at `[3,9)` |
| 16 | `\u202ea\u200b\u0301` | `-R bidi-controls -E paste-debris` | Repair `paste-debris@1` | `RepairConflict(ChangesGraphemeSegmentation)` of `paste-debris@1` at `[3,4)` and `[7,9)` |
| 17 | `\u0915\u0301\u094d\u200d` | `-R invisibles -E non-nfc` | Output | `invisibles@1` `[8,11)` |
| 18 | `\u0915\u094d\u0334\u200d` | `-R invisibles -E non-nfc` | Candidate | `invisibles@1` `[8,11)` |
| 19 | `\x03\xff\xfe` | `-R controls -M bytes=0` | Ingress | `InvalidEncoding` `[1,2)` |
| 20 | `a\xe2\x82` | `-R controls` | Ingress | `InvalidEncoding` `[1,3)` |
| 21 | `a\u202e` | `-R bidi-controls -M bytes=0` | Candidate | `bidi-controls@1` `[1,4)` |
| 22 | `\u00e9` | `-M bytes=1` | Output | Byte maximum 1, actual 2, whole field |
| 23 | `\U0001f600` | `-M utf16=1` | Output | UTF-16 maximum 1, actual 2, whole field |
| 24 | `e\u0301` | `-M scalars=1` | Output | Scalar maximum 1, actual 2, whole field |
| 25 | `ab` | `-M graphemes=1` | Output | Grapheme maximum 1, actual 2, whole field |

The command used was the following build and inspector invocation (with current rule names and expanded options). Substitute the input and expanded options from the table; the example runs row 1. In the JSON report (schema 6), `refusal.at` is the failing check, `refusal.counts` the exact count per subject and `refusal.violations` the violations in order, each with its reason and location; a limit's reason gives its unit, direction, bound and actual count. Row 15 is checked in `refusal_examples` in [`core1_baseline.rs`](../tests/core1_baseline.rs).

```sh
cargo build --locked --offline -p text-policy --bin text-inspect
printf '%b' '\x03a\u202e' |
  target/debug/text-inspect --json --detail --reject controls@1 --reject bidi-controls@1 -
```

### Known change from pre-1.0 behaviour

With `repair(cr@1)` and maxima `scalars=2` and `utf16=0`, `"ab\r"` and `"ab\n"` both have `"ab\n"` as their measured output, and both refuse with the same two violations: the scalar maximum (bound 2, actual 3), then the UTF-16 maximum (bound 0, actual 3). In the pre-1.0 baseline, `"ab\r"` decided the UTF-16 maximum when the repaired recount reached `a`, while unchanged `"ab\n"` decided the scalar maximum.

```sh
printf '%b' 'ab\r' | target/debug/text-inspect --json --detail --findings 0 \
  --repair cr@1 --limit scalars=2 --limit utf16=0 -
printf '%b' 'ab\n' | target/debug/text-inspect --json --detail \
  --repair cr@1 --limit scalars=2 --limit utf16=0 -
```

The `a_repaired_rule_matching_the_output_refuses_with_still_matches` test exercises `StillMatches`: with `paste-debris@1` and `non-nfc@1` repaired, U+200B in `"a\u{0303}\u{200B}\u{0E01}"` survives the paste repair but matches it again after NFC. Repair postconditions run in the same output check as rejected rules. [`a_repaired_rule_matching_the_output_refuses_with_still_matches` and `CompiledPlan` in profile.rs](../src/profile.rs) · [`check` in admission.rs](../src/admission.rs)

## Repair replay

Replay reconstructs the output from decoded UTF-8 `x`, the selected policy and its ledger. Read the records in the order supplied. Each rule occupies a single consecutive group and the groups must be in repair priority order. A rule with no edits has no group. Reject records for rules the policy did not select for repair. Require strictly ascending ranges within each group. Reject a range that is out of bounds, divides a UTF-8 scalar, is empty, or overlaps or is adjacent to the previous range. Adjacent edits in the same pass belong in one record. All ranges for a rule refer to the same pass input, the text left by the preceding passes. Copy the gaps and apply the replacements in range order to obtain that pass's output.

Decoded `x` is sufficient to reconstruct `y` by replay. To verify a claimed successful evaluation and its complete ledger, independently evaluate under the same policy and edition within sufficient caps. Use the original encoded input and its ingress protocol, or use decoded `x` with a separately verified ingress map and its original source metadata. Require a pass with the claimed `y` and an identical complete ledger, including original attribution. This verifies that every applied edit was authorized and recorded, and that the structural checks and guards passed.

For `repair(non-nfc@1)`, decoded `"e\u{0301}"` has the pass-input byte range `[0,3)` and the replacement `"\u{00E9}"` in all three cases. Its original attribution is `[0,3)` bytes for UTF-8, `[0,2)` units for native UTF-16, and `[2,6)` bytes for UTF-16LE after a consumed byte-order mark. [Ingress and source coordinates](#ingress-and-source-coordinates)

### Repair priority

The catalogue descriptor for each repairable rule fixes its repair priority. Read the table from first to last and run one pass for each rule the policy selects for repair. The rule ID identifies the pass. A pass with zero edits contributes zero records. Run the candidate guards after the selected preliminary passes. Run the NFC pass if selected and the candidate passes its guards.

Hard-break scalars are U+000A–U+000D (LF through CR), U+0085, U+2028 and U+2029. Horizontal whitespace is `White_Space` in the selected edition excluding those scalars. [`is_line_break` in context.rs](../src/matchers/context.rs) · [`line_end_whitespace` in whitespace.rs](../src/matchers/whitespace.rs)

| Rule | Elementary replacement |
| --- | --- |
| `cr@1` | One LF per original CRLF pair or lone CR in the pass input. |
| `soft-hyphens@1` | Delete each U+00AD. |
| `paste-debris@1` | Delete U+2060, U+FEFF, and U+200B outside Southeast Asian letter/mark-to-letter context (`Thai`, `Khmr`, `Laoo`, `Mymr`), skipping U+2060 and U+FEFF (not U+200B) on both sides when testing U+200B neighbors. Delete U+200C where, skipping combining marks, U+2060, U+FEFF, U+200B and U+200C, the nearest scalar on either side is `White_Space` or punctuation (`P*`) or the pass input ends. Any other scalar is a neighbor, including a U+00AD that no earlier pass removed. |
| `space-variants@1` | One U+0020 per matched scalar. |
| `hyphen-variants@1` | One U+002D per matched scalar. |
| `line-end-whitespace@1` | Delete each maximal horizontal whitespace run immediately before a hard-break scalar or the end of the pass input. |
| `outer-whitespace@1` | Delete the initial and final `White_Space` runs. An all-whitespace input is one run. |
| `non-nfc@1` | NFC of each changed normalization segment. |

### Boundaries and structural checks

Find all elementary edits against the immutable input of the pass. Apply in ascending input range order. Copy untouched text between replacements and after the last edit. Coalesce each maximal chain of edits of the same rule whose ranges are adjacent in that pass's input. The record spans the whole chain and its replacement is the concatenation in input order. Structural validation and the correspondence map use the elementary matches before coalescing.

For NFC, start a segment at the first scalar and before every subsequent scalar whose `Canonical_Combining_Class` is 0 and whose `NFC_Quick_Check` is `Yes` in the edition. End at the next segment start or end of text. Empty input has zero segments. Apply canonical decomposition, stable canonical ordering and canonical composition, including algorithmic Hangul, to each segment. Emit a changed segment's entire pass-input range and entire NFC replacement, including unchanged edges. Zero-class `Maybe` scalars such as Hangul V and T jamo do not split a segment. A leading non-starter run belongs to the first segment. [`changes_for_edition` and `visit_segment`](../../bounded-unicode/src/normalization/mod.rs) · [`Rewrite::normalize`](../src/profile/rewrite.rs) · [UAX #15 revision 58](https://www.unicode.org/reports/tr15/tr15-58.html)

For paste, variant and whitespace repairs, require default extended grapheme boundary status to agree at every scalar boundary of each nonempty unchanged run, including both edges. At a deletion both unchanged edges can map to the same output position. A deletion whose first scalar is a grapheme extender (`Extend` or `SpacingMark`) shortens the cluster before it, so at the end of the run before such a deletion a boundary in the output also agrees with no boundary in the input. The run after the deletion is compared as usual. Compare in ascending input order. Each mismatch gives a `ChangesGraphemeSegmentation` conflict whose evidence is the input range of the cluster around it: the output cluster mapped back where the input had a boundary, otherwise the input cluster. A mismatch inside the evidence of a conflict already given adds none. CRLF and CR are already whole line-break clusters. NFC preserves grapheme boundaries under canonical equivalence. Both passes are exempt from the run comparison. [`check_segmentation`](../src/profile/rewrite.rs) · [UAX #29 revision 49](https://www.unicode.org/reports/tr29/tr29-49.html)

The pre-1.0 emoji repair had a third cause, `SplitsGrapheme`, for a matched emoji that occupied only part of its enclosing grapheme cluster. `tp1` has no emoji repair, so core@1 has no such cause: the supported repairs use the structural rules above and the line-end preflight below. [`apply_repair`](../src/profile/rewrite.rs)

Line-end trimming first examines each line's final grapheme cluster for an attached non-whitespace scalar after a horizontal run that began at a grapheme boundary. Such a final cluster gives `ChangesGraphemeSegmentation` even if the run alone would escape the line-end matcher. Test each run with the segmentation state from before its first whitespace scalar. If the following scalar joins the previous cluster under that state, the current evidence includes that preceding cluster and the suffix from the attached scalar. Otherwise the evidence starts at the final cluster. A subsequent cluster start clears the pending preflight conflict, and a hard break or end of field finalizes it, so each line gives at most one. When the preflight finds a conflict, the pass's conflicts are those of the preflight and the boundary comparison does not run. [`check_line_end_marks`](../src/profile/rewrite.rs)

### Provenance and surviving spans

A record contains its rule ID, half-open UTF-8 byte range in that rule's pass input, exact replacement text, original attribution, and an optional final UTF-8 output span. The source of a range is always the text value whose units it counts. Preserve each correspondence step independently of the coalesced log.

The rule determines the record's impact. CR and NFC repairs have spelling impact. Soft hyphens, paste debris, space variants and hyphen variants have layout impact. Line-end and outer whitespace repairs have discarded-whitespace impact.

1. Copy scalar correspondence across untouched runs. For each changed NFC segment, first preserve the maximal common scalar prefix, then the maximal common scalar suffix of what remains. Keep these edge bytes in the edit range. The rest of the replacement corresponds to the remaining old segment as one block. In other passes, each replacement corresponds to its elementary edited range as one block. A deletion contributes no output bytes.
2. To attribute an edit to the source, walk its pass-input range backward through the earlier correspondence steps. Intersect with each surviving block. Map a whole block to its whole antecedent and an unchanged scalar to its exact antecedent. If the requested range selects part of a changed block, include its full antecedent and mark the result approximate. A range crossing a prior deletion takes only surviving predecessors. For a nonempty range, a start at a deletion boundary takes the right edge and an end takes the left edge. Map an empty span at that boundary as one `Anchor` with explicit affinity. In the input to the pass that deleted the text, `Left` maps to the beginning of the deleted text and `Right` to its end. If adjacent deletions collapse to one point, use the outermost edges. Project through the ingress map to the original source's offset unit.
3. Union the original spans for the record. Sort them by source offset, merge overlap and adjacency, and retain holes between disjoint spans. If any contributing correspondence was approximate, report the single least covering source range. Ordinary NFC reordering inside a changed block need not provide scalar-by-scalar ancestry.
4. Track marks independently for each record. Carry existing marks along identity correspondence, including untouched runs and common NFC edges. Prior marks on deleted bytes or changed interiors end there. Mark every replacement byte for the current record, including any common NFC edges that also carry earlier marks. For each record, emit a final output span only if its surviving marked bytes form one nonempty contiguous interval. A deletion has no surviving output span.

| Attribution | Meaning and use |
| --- | --- |
| `Exact(span)` | One contiguous source span established by the prescribed correspondence. |
| `Disjoint(spans)` | Two or more exact, ordered, non-overlapping and non-adjacent spans. |
| `Covering(span)` | A conservative interval covering all possible source contributors when a changed block was only partly selected. |
| `Inserted(anchor)` | A source point with left or right affinity for text with no original predecessor. The 1.0 repairs only replace or delete nonempty source-backed ranges, so the complete ledger has no such records. |
| `Unavailable` | Attribution could not be established for an optional finding. |

Two complete ledgers for the same evaluation must agree on every record, including attribution class and surviving span. Every repair and every violation carries attribution. The current engine keeps each repair pass's coalesced records as that pass's exact correspondence, with the elementary edits of a record that joins several, and computes `Exact`, `Disjoint`, `Covering`, or `Inserted` attributions through the passes and the `IngressMap` via `attribute_pass_span` and `attribute_ranges`, while `ConflictSources` and `visit_sources` collect disjoint conflict evidence in `rewrite.rs`. [`attribute_pass_span` and `attribute_ranges` in admission.rs](../src/admission.rs) · [`Pass`, `EditMap` and `IngressMap` in location.rs](../src/location.rs) · [`source_edge` and `visit_sources` in rewrite.rs](../src/profile/rewrite.rs)

With space-variant and NFC repair, `"\u{00A0}\u{0315}\u{0300}"` becomes `" \u{0300}\u{0315}"`. The space replacement survives on the common NFC prefix at `[0,1)`. The NFC record's span is `[0,5)`, so the two records both mark the leading space.

Coalescing keeps the log of a run of 10,000 consecutive CRs to one record. An input of 10,000 repetitions of `"a\r"` needs 10,000 records. Size mandatory working storage for the latter shape at the application's input cap, including replacements and the ancestry map.

### Worked ledgers

The examples use the same `P` and `L` as the refusal table. All ranges count UTF-8 bytes. The rule ID identifies each pass and the input ranges count from the start of that pass's input. `E` means exact and `D` means disjoint. A dash indicates an absent output span. The current inspector's `--json --detail` output confirms the accepted text and rule IDs and original source ranges of elementary edits. The worked records derive pass-relative ranges, coalescing, disjoint attribution and surviving spans from the replay rules.

**`P`, `"a\u{200B}\r \n"` → `"a\n\n"`.** The line-end deletion measures its range after the paste deletion.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `cr@1` | `[4,5)` | `"\n"` | E `[4,5)` | `[1,2)` |
| `paste-debris@1` | `[1,4)` | `""` | E `[1,4)` | — |
| `line-end-whitespace@1` | `[2,3)` | `""` | E `[5,6)` | — |

**`L`, `"\t\u{00A0}a\u{2010}e\u{0301} \r\n"` → `"a-\u{00E9}"`.** Edge trimming consumes the converted space and line break.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `cr@1` | `[11,13)` | `"\n"` | E `[11,13)` | — |
| `space-variants@1` | `[1,3)` | `" "` | E `[1,3)` | — |
| `hyphen-variants@1` | `[3,6)` | `"-"` | E `[4,7)` | `[1,2)` |
| `outer-whitespace@1` | `[0,2)` | `""` | E `[0,3)` | — |
| `outer-whitespace@1` | `[7,9)` | `""` | E `[10,13)` | — |
| `non-nfc@1` | `[2,5)` | `"\u{00E9}"` | E `[7,10)` | `[2,4)` |

**`P`, `"a\u{00A0}\u{200B}\u{2009}\r"` → `"a\n"`.** The source gap came from the paste deletion, which leaves both spaces in one run for line-end trimming.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `cr@1` | `[9,10)` | `"\n"` | E `[9,10)` | `[1,2)` |
| `paste-debris@1` | `[3,6)` | `""` | E `[3,6)` | — |
| `line-end-whitespace@1` | `[1,6)` | `""` | D `[1,3)`, `[6,9)` | — |

**`L`, `"\r\u{200B} \ta\u{00A0}"` → `"a"`.** Both edge runs contain results of earlier edits. The leading run's source attribution excludes the deleted U+200B.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `cr@1` | `[0,1)` | `"\n"` | E `[0,1)` | — |
| `paste-debris@1` | `[1,4)` | `""` | E `[1,4)` | — |
| `space-variants@1` | `[4,6)` | `" "` | E `[7,9)` | — |
| `outer-whitespace@1` | `[0,3)` | `""` | D `[0,1)`, `[4,6)` | — |
| `outer-whitespace@1` | `[4,5)` | `""` | E `[7,9)` | — |

**`P`, `"a\u{00A0}\r \u{202F}\r\n"` → `"a\n\n"`.** Two lines lose their trailing spaces. The two CR matches are separate edits in the CR pass.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `cr@1` | `[3,4)` | `"\n"` | E `[3,4)` | `[1,2)` |
| `cr@1` | `[8,10)` | `"\n"` | E `[8,10)` | `[2,3)` |
| `line-end-whitespace@1` | `[1,3)` | `""` | E `[1,3)` | — |
| `line-end-whitespace@1` | `[4,8)` | `""` | E `[4,8)` | — |

**`-E space-variants -E outer-whitespace`, `"\u{00A0}\u{2009}"` → `""`.** Two adjacent substitutions coalesce. All-whitespace trimming consumes the complete replacement in the later pass.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `space-variants@1` | `[0,5)` | `"  "` | E `[0,5)` | — |
| `outer-whitespace@1` | `[0,2)` | `""` | E `[0,5)` | — |

**`-E non-nfc`, `"q\u{0315}\u{0300}\u{0345}"` → `"q\u{0300}\u{0315}\u{0345}"`.** Canonical combining classes 232 and 230 reorder. The unchanged `q` and U+0345 remain in the record. The correspondence's changed block is `[1,5)`. Querying the output `[1,3)` inside it gives `Covering([1,5))`. The range `[5,7)` maps exactly.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `non-nfc@1` | `[0,7)` | `"q\u{0300}\u{0315}\u{0345}"` | E `[0,7)` | `[0,7)` |

**`P`, `"e\u{0301}e\u{0301}"` → `"\u{00E9}\u{00E9}"`.** Two adjacent changed NFC segments make one record.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `non-nfc@1` | `[0,6)` | `"\u{00E9}\u{00E9}"` | E `[0,6)` | `[0,4)` |

## Idempotence

Only the preset rule maps (`prose@1`, `label@1`) guarantee idempotence, with any repertoire, limits and BOM mode. Within sufficient caps, re-entering their accepted output as decoded text under the same policy passes with identical output and an empty repair ledger.

An unrestricted policy with only `line-end-whitespace@1=repair` accepts `"a \u{0301} \n"` as `"a \u{0301}\n"`. The last space starts a new cluster and clears the pending preflight conflict on the first pass. Trimming it leaves the space with the attached acute accent at the line end. The second pass refuses with `ChangesGraphemeSegmentation`. Unrestricted `prose@1` refuses `"a \u{0301} \n"`—as well as non-mark grapheme extenders after whitespace or start-of-field such as `" \u{0E33}\u{3000}"`, `"a \u{0EB3} \nb"`, `"a \u{FF9E} \n"`, and `"\u{00A0}\u{1F3FB}\u{2009}"`—on the first pass via `detached-marks@1`, preserving idempotence.

Run from the repository root after building `text-inspect` in a UTF-8 locale. The first command shows the accepted bytes in hex. The second feeds those bytes back to the same policy.

```bash
set -o pipefail
printf '%b' 'a \u0301 \n' |
  target/debug/text-inspect --write --repair line-end-whitespace@1 - |
  od -An -tx1
printf '%b' 'a \u0301 \n' |
  target/debug/text-inspect --write --repair line-end-whitespace@1 - 2>/dev/null |
  target/debug/text-inspect --write --repair line-end-whitespace@1 -
printf 'Exit status: %s\n' "$?"
```

```text
Custom: pass | 5 output bytes | edition u18.0.0-e18.0-cldr49-r1
 61 20 cc 81 0a
Custom: refused (line-end-whitespace@1 would change grapheme boundaries outside the repaired span at source bytes 0..1, 2..4) | 5 bytes input | edition u18.0.0-e18.0-cldr49-r1
Exit status: 1
```

## Declared field equivalences

The domain of each guarantee is pairs of accepted texts under one policy whose rule map is exactly the `prose@1` or `label@1` expansion, with any repertoire, limits and BOM mode, however it was built. Both fields promise completeness (equivalent inputs yield identical output bytes) and soundness (identical output bytes imply equivalent accepted inputs). A policy with any other rule map inherits neither equivalence guarantee, even when its rules are similar. These equivalences concern the stated field renderer.

Define the relation on decoded strings as follows. First parse a sequence of line bodies and break tokens, including empty bodies. Scan from left to right. An adjacent CRLF is one token. Each other hard-break scalar is its own token. Identify CRLF, CR and LF as the same break type. Parse once. A later deletion cannot fuse two break tokens.

Each field has a set of *deleted scalars*: U+2060 and U+FEFF for `prose@1`, and U+00AD, U+2060 and U+FEFF for `label@1`. In each body identify every deleted scalar with the empty spelling, and identify U+200B with the empty spelling except when — skipping any adjacent deleted scalars on either side (without skipping U+200B itself) — it sits directly between a preceding Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark and a following Southeast Asian letter. Equivalently, first strip the deleted scalars, then delete U+200B unless immediately preceded by a Southeast Asian letter/mark and immediately followed by a Southeast Asian letter. Identify U+200C with the empty spelling when, looking past combining marks (`Mn`, `Mc`, `Me`), the deleted scalars, U+200B and U+200C, the nearest scalar before it or the nearest scalar after it is `White_Space` or punctuation (`P*`), or no such scalar remains in the body. Decide each U+200C on the body before any identification; a body edge stands for a break token or the end of the text, both of which the repair treats as whitespace. In `label@1` bodies, also identify each of U+00A0, U+2000–U+200A, U+202F and U+205F with U+0020 SPACE, and each of U+2010 and U+2011 with U+002D. Apply the profile's renderer equation below to the parsed structure after those substitutions. Compare the remaining structure by break type and compare corresponding bodies by Unicode canonical equivalence, meaning equality of their canonical decompositions in the edition. This definition uses neither admission decisions nor repaired output.

- **`prose@1`.** The trailing run of horizontal whitespace in every body is equivalent to empty. Leading whitespace in a body that contains later non-whitespace, interior whitespace, and all break tokens remain significant. U+00AD, the space variants and the hyphen variants stay distinct. U+200B in Southeast Asian letter/mark-to-letter context (`Thai`, `Khmr`, `Laoo`, `Mymr`, modulo U+2060/U+FEFF), and U+200C that the rule above keeps, stay distinct from empty.
- **`label@1`.** A maximal initial or final run of `White_Space` in the whole structure is equivalent to empty. Every parsed break token counts as whitespace at an edge. An all-whitespace label is equivalent to the empty label. An interior break or run of two or more horizontal whitespace scalars is grounds for refusal. The equivalence has no interior space-collapse equation. U+200B in Southeast Asian letter/mark-to-letter context (modulo U+00AD/U+2060/U+FEFF), and U+200C that the rule above keeps, stay distinct from empty.

| Field | Pair | Equivalent? |
| --- | --- | --- |
| Both | `"a\u{200B}b"` and `"ab"` | Yes. U+200B is declared paste debris. |
| Both | `"a\u{200C} b"` and `"a b"` | Yes. U+200C beside a space is declared paste debris. |
| Both | `"\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}"` and the same text without U+200C | No. Between two Arabic-script letters U+200C changes shaping. Both pass with an unrestricted repertoire. |
| Both | `"caf\u{00E9}"` and `"cafe\u{0301}"` | Yes. Canonically equivalent. Both pass with `latin@1`. |
| Label | `"a\u{2011}b"` and `"a-b"` | Yes. A label spells the listed hyphen as a hyphen-minus. |
| Prose | `"a\u{2011}b"` and `"a-b"` | No. Prose keeps the nonbreaking hyphen, which `latin@1` refuses. |
| Prose | `"hand\u{00AD}book"` and `"handbook"` | No. Prose keeps the soft hyphen, which `latin@1` refuses. |
| Label | `"hand\u{00AD}book"` and `"handbook"` | Yes. A label removes the soft hyphen. |
| Prose | `"a\r \nb"` and `"a\n\nb"` | Yes. The middle body loses its trailing SPACE and two breaks remain. |
| Prose | `"a\r \nb"` and `"a\r\nb"` | No. The second spelling has one CRLF token. |
| Prose | `"a\r\u{200B}\nb"` and `"a\n\nb"` | Yes. Deleting the body between two breaks leaves two breaks. |
| Prose | `" a"` and `"a"` | No. Indentation stays significant. |
| Prose | `"a  b"` and `"a b"` | No. Interior spacing stays significant. |
| Label | `"\t a\u{00A0}b\r\n"` and `"a b"` | Yes. Edge whitespace is discarded and the interior spelling is SPACE. |
| Label | `"a b"` and `"ab"` | No. Interior SPACE stays significant. |
| Label | `"a  b"` and `"a b"` | No. The double-space spelling also fails label admission. |

The accepted-domain restriction matters. For example `"\u{212A}"` and `"K"` are canonically equivalent, but the Latin source-spelling guard rejects the former. Structural conflicts can also exclude a spelling, as with `"a\u{200B}\u{0301}"` and `"a\u{0301}"`. [Field rendering assumptions and rules](../docs/policies.md)

The table pairs were checked with the current inspector, with `latin@1` and with an unrestricted repertoire, using `--write` to compare accepted output bytes. With `latin@1`, the first input of the two prose rows that keep a character returned a `repertoire@1` refusal, and the last label row returned a `repeated-spaces@1` refusal for the first input.

The policy string vectors spell `prose@1` and `label@1` with unrestricted and pack repertoires, alongside edited presets and policies built rule by rule, all in the edition with digest `6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded`. [Independent vectors](vectors/vectors.json)
