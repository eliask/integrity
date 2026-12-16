# The `core@1` evaluation contract

Use this specification to implement single-field admission and to compare decisions and repair ledgers across implementations. Read the policy from its pinned `tp1` string, which names its edition, and take the Unicode data and algorithms from that edition. Consult the policy catalogue for matcher definitions, match boundaries and selector behaviour. [Policy string 1](policy-string-1.md) · [Policy catalogue](../docs/policies.md)

## Evaluation stages

Let `x` be the strictly decoded original text, `c` the candidate after preliminary repairs, and `y` the final output after NFC if authorized. Internal text is UTF-8. Pass requires all predicates and limits to hold, all changes to have ledger records, and mandatory evaluation to complete within budget.

| Stage | What applies | Effect of a match |
| --- | --- | --- |
| Input to an authorized repair pass | The one rule selected for repair at this pass | Authorizes the rule's defined replacement at that match. The pass must satisfy its structural checks. |
| Candidate `c` | Every rejected rule and the selected repertoire | Refusal. Skip NFC and later semantic checks if a candidate predicate fails. |
| Output `y` | Every rejected rule and the selected repertoire | Refusal. |
| Output `y` | Every repaired rule, including NFC | Failed postcondition (`StillMatches`). The two output rows share one matcher order. |
| Output `y` | Every configured field limit | Refusal if a count falls outside its inclusive bounds. |

An unrestricted repertoire supplies a predicate that always succeeds. The source `x` has no rule guard. For example, label edge trimming removes a leading TAB before the candidate repertoire check. With `repair(non-nfc@1)` alone, `"e\u{0301}"` reaches NFC and passes as `"\u{00E9}"`. With the Latin repertoire also selected, `"\u{212A}"` fails on the candidate even though its NFC is `"K"`. Candidate guards therefore constrain source spellings after authorized preliminary changes.

An implementation may reuse successful candidate checks for byte-identical output. It may establish a postcondition by construction, as the current engine does for CR and NFC. These shortcuts must preserve the outcome, deciding tuple and required ledger. [`run_core` and `check_matchers`](../src/evaluation.rs) · [`CompiledPlan`](../src/profile.rs)

## Deciding refusal

The tuple is `(refusal class, matcher or limit, source)`. The source is the identity of the original text value in this evaluation. For single-field core evaluation it is the input, including for whole-field limits and malformed encoding.

| Class | Second element |
| --- | --- |
| `Rule` | `Rule(id)` or `Repertoire`. |
| `RepairConflict(cause)` | `Rule(id)` of the failed repair. The catalogue's repairs can give `ChangesGraphemeSegmentation` or `StillMatches`. `SplitsGrapheme` is reserved for a partial-cluster repair conflict. |
| `MaxLimitExceeded` or `MinLimitNotMet` | The unit and configured bound. The class identifies the direction. |
| `InvalidEncoding` | Absent. The source carries its encoding and offset unit. |

Match kind and position, offending scalar or malformed bytes, exact or approximate source ranges, counts, overage, fitting boundary, additional findings, and diagnostic candidates are evidence. The first chosen match supplies evidence for the tuple. A budget increase may refine that evidence. It must preserve every proven verdict and tuple and every proven passing output. Exhaustion before a mandatory result is established yields `Incomplete`. Failing to complete the mandatory ledger for a would-be pass also yields `Incomplete`. The findings cap applies to optional findings. A report section that finds more entries than its cap keeps the first ones, counts the rest and is `Truncated`; only a section that lists everything it found is `Complete`.

### Matcher order

Read the table from highest to lowest priority. Each rule's catalogue descriptor fixes its matcher priority. At the candidate, activate rejected rules and the repertoire. At the output, also activate the postconditions of repaired rules. Each active matcher uses its own frozen match boundaries. Repertoire has its own place in the order and is displayed as `repertoire@1` by the current inspector.

| Priority | Matcher |
| --- | --- |
| 1 | `tag-payloads@1` |
| 2 | `emoji@1` |
| 3 | `bidi-controls@1` |
| 4 | `invisibles@1` |
| 5 | `controls@1` |
| 6 | `controls-except-tab-lf@1` |
| 7 | `controls-except-lf@1` |
| 8 | `styled-alphanumerics@1` |
| 9 | `private-use@1` |
| 10 | `unassigned@1` |
| 11 | `non-nfc@1` |
| 12 | `cr@1` |
| 13 | `line-breaks@1` |
| 14 | `paste-debris@1` |
| 15 | `space-variants@1` |
| 16 | `hyphen-variants@1` |
| 17 | `nonstandard-separators@1` |
| 18 | `line-end-whitespace@1` |
| 19 | `outer-whitespace@1` |
| 20 | `repeated-spaces@1` |
| 21 | `detached-marks@1` |
| 22 | `excessive-marks@1` |
| 23 | `blank@1` |
| 24 | Repertoire |
| 25 | `mixed-script-words@1` |

`core@1` derives the order at each decision stage by taking the active matchers in this fixed order. For `nonstandard-separators@1`, contiguous runs of U+3000 adjacent to a CJK script letter (`Hani`, `Hira`, `Kana`, `Hang`, `Bopo`), listed CJK punctuation, or U+3007 are admitted (while `cjk-limited@1` under Repertoire checks single-scalar U+3000 adjacency). For `invisibles@1` and `detached-marks@1`, registered two-scalar non-emoji variation sequences from `StandardizedVariants.txt` and `IVD_Sequences.txt` are admitted alongside emoji sequences (while restricted packs still admit only pack-defined spellings). [`RuleId::ALL` and `PolicyMatcher`](../src/ids.rs) · [`CompiledPlan` in profile.rs](../src/profile.rs) · [`check_matchers` in evaluation.rs](../src/evaluation.rs)

### Tie-break table

Take the first applicable refusal in evaluation order.

| Competing failures | Deciding rule | Current source |
| --- | --- | --- |
| Invalid encoding and any text violation | A proven encoding error comes first. The first malformed subsequence in source order supplies evidence. A valid scalar prefix truncated solely by a budget boundary requires more intake to decide. | `evaluate_one_shot` and `evaluate_shared` invoke `decode_ingress_tracked` before evaluation. `decode_ingress_impl` emits the first `EncodingFailure` and excludes budget cuts (`Incomplete`). [evaluation.rs](../src/evaluation.rs) · [ingress.rs](../src/ingress.rs) |
| Conflicts in preliminary repair passes, or one such conflict and any later rule violation | Use the first failing repair pass. For line-end trimming, its mark preflight comes before boundary comparison. Passes that compare boundaries use the first mismatch in unchanged runs in input order. | `run_core` returns `CoreOutcome::Refuse` at the failing pass. `rewrite::apply_repair` checks `check_line_end_marks` before constructing the output and `check_segmentation` stops at the first mismatch. [evaluation.rs](../src/evaluation.rs) · [rewrite.rs](../src/profile/rewrite.rs) |
| Two matchers at one stage, one with an earlier text position | Higher-priority matcher wins anywhere in the field. For the selected matcher, take its first match in left-to-right matcher order. A proven prefix of a match may decide before its complete evidence is available. | `CompiledPlan` iterates `ALL_MATCHERS` in priority order. `check_matchers` keeps the first `MatchControl::Decided` match (retaining any earlier provisional kind). `scan::run_rule` and `repertoire::matches` provide match order, including provisional (`None`-span) match events. [profile.rs](../src/profile.rs) · [evaluation.rs](../src/evaluation.rs) · [scan.rs](../src/scan.rs) · [repertoire.rs](../src/profile/repertoire.rs) |
| Repertoire and `mixed-script-words@1` | Repertoire wins at either stage, even when the mixed-script word starts earlier. | `ALL_MATCHERS` places `PolicyMatcher::Repertoire` immediately before `RuleId::MIXED_SCRIPT_WORDS_V1`. `check_matchers` invokes `repertoire::matches` at that priority. [profile.rs](../src/profile.rs) · [evaluation.rs](../src/evaluation.rs) |
| Candidate rejection and any output rejection, repair postcondition or limit | Candidate rejection wins. Evaluation does not enter the NFC pass. | `run_core` returns `CoreOutcome::Refuse` when the pre-NFC `check_matchers` pass over `candidate_matchers` reports a match. [evaluation.rs](../src/evaluation.rs) |
| Output rejection and failed repair postcondition | Higher-priority matcher wins in the common matcher list. The winning action determines the class. | `CompiledPlan` adds repair postconditions to `output_matchers_after_nfc` and `postcondition_matchers`. `check_matchers` and `run_core` select `RefusalDetail::Rule` or `RefusalDetail::RepairConflict` (`StillMatches`) inside the same loop. CR and NFC postconditions are established by construction. [profile.rs](../src/profile.rs) · [evaluation.rs](../src/evaluation.rs) |
| Output rule failure and field limit | The output matcher wins. | `run_core` returns `CoreOutcome::Refuse` before calling `OutputMeter::evaluate_limits` if the output `check_matchers` pass has decided a refusal. [evaluation.rs](../src/evaluation.rs) |
| Several exceeded maxima | For both unchanged and repaired output, take the first exceeded maximum in final-output unit order `bytes`, `scalars`, `utf16`, `graphemes`. | Both unchanged and repaired evaluation select the first exceeded maximum in `Unit::ALL` order (`bytes`, `scalars`, `utf16`, `graphemes`) in `OutputMeter::evaluate_limits`, deferring lower-priority units during streaming recount while a higher-priority unit can still exceed. The deciding tuple is `(RefusalClass::MaxLimitExceeded, DecidingTarget::MaxLimit { unit, bound }, source)`, verified against `core-1-baseline.json`. [`OutputMeter` and `OutputMeter::evaluate_limits`](../src/evaluation.rs) · [`core-1-baseline.json`](vectors/core-1-baseline.json) |
| Several unmet minima | Take the first unmet minimum in final-output unit order `bytes`, `scalars`, `utf16`, `graphemes`. | Minima configured via `PolicyBuilder::limit` are checked in `Unit::ALL` order in `OutputMeter::evaluate_limits` and decide `(RefusalClass::MinLimitNotMet, DecidingTarget::MinLimit { unit, bound }, source)`. [`OutputMeter::evaluate_limits`](../src/evaluation.rs) · [`PolicyBuilder::limit`](../src/policy.rs) |
| Maximum and minimum violated in different units | Exceeded maxima take priority over unmet minima. | `OutputMeter::evaluate_limits` checks exceeded maxima (`first_exceeded.or(deciding)`) and returns `LimitOutcome::RefuseMax` before checking `min_limits`. [`OutputMeter::evaluate_limits`](../src/evaluation.rs) |

An evaluator may decide early once it can prove the winning violation and rule out violations of all higher-priority bounds. Final counts use the number of UTF-8 bytes, Unicode scalar values, 16-bit UTF-16 units, or default extended grapheme clusters in `y`. Minima and maxima are independent across units. A limit's fitting prefix is evidence.

With an unrestricted repertoire and no rules, `"a"` with minima of two scalars and two graphemes decides `(MinLimitNotMet, (scalars, 2), input)`. The same input with a byte minimum of two and a grapheme maximum of zero decides `(MaxLimitExceeded, (graphemes, 0), input)`.

### Ingress and source coordinates

Each source states its stage, encoding and offset unit. Raw UTF-8, UTF-16LE and UTF-16BE input use `bytes` from the start of the supplied buffer. Native UTF-16 slices use `utf16-units`, counting 16-bit units from the start of the slice. Decoded `x` and the later internal text values use UTF-8 byte offsets. The ingress map projects from decoded `x` back to the original input. Report a consumed signature separately at its original byte range `[0,3)` for UTF-8 or `[0,2)` for UTF-16LE or UTF-16BE. Subsequent ingress offsets still count from byte zero. [`bom=strip`](policy-string-1.md#meaning)

Decode strictly and report the first encoding error in source order. For UTF-8, report the first maximal subpart of an ill-formed sequence. For native UTF-16, report the first unpaired surrogate as `[i,i+1)` in `utf16-units`. For raw UTF-16LE or UTF-16BE, read full two-byte units in the declared byte order after any consumed signature. An unpaired high or low surrogate starting at byte `i` has span `[i,i+2)`. If a high surrogate is followed by only one final byte, report the high surrogate's two-byte span. If every preceding unit decoded successfully, an odd trailing byte has span `[len-1,len)`, where `len` is the supplied buffer length in bytes. A budget cutoff that could still complete a valid sequence does not establish an encoding error. [Unicode 18, encoding forms and maximal subparts](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-3/)

With signature stripping enabled, the UTF-16LE bytes `FF FE 61 00 62` report the consumed signature at `[0,2)` and the encoding error at `[4,5)`. The UTF-16BE bytes `FE FF D8 00 DC` report the consumed signature at `[0,2)` and the unpaired high surrogate at `[2,4)`.

### Executed refusal examples

Each row was run with the current inspector, UTF-8 ingress, default budgets and the pinned UCD 18 tables. `P` is `--field prose@1 --allow latin@1`. `L` is `--field label@1 --allow latin@1`. In the options column `-R` expands to `--reject`, `-E` to `--repair`, `-A` to `--allow` and `-M` to `--limit`. Every rule or pack name in that column has suffix `@1`. Input spells bytes using Bash `printf '%b'` escapes in a UTF-8 locale, with `\uXXXX` and `\UXXXXXXXX` for scalars. A bare matcher ID in a tuple means `Rule(id)`. The final column is the current inspector's original byte evidence, half-open.

The guard annotations in rows 12, 17 and 18 give the normative evaluation stage. On row 12, the schema-5 inspector reports `deciding_refusal.source: 1` (referencing source `1`, `"stage":"original"`) and `attribution: {"kind":"exact","source":1,"span":[0,3]}` because `[0,3)` is in the original input. The candidate guard decides the refusal, and the tuple's source is `input`.

| # | Input | Options | Deciding class, matcher or limit, source | Current byte evidence |
| --- | --- | --- | --- | --- |
| 1 | `\x03a\u202e` | `-R controls -R bidi-controls` | `(Rule, bidi-controls@1, input)` | `[2,5)` |
| 2 | `\u202ea\U000e0061` | `-R bidi-controls -R tag-payloads` | `(Rule, tag-payloads@1, input)` | `[4,8)` |
| 3 | `\u202ea\U0001f600` | `-R bidi-controls -R emoji` | `(Rule, emoji@1, input)` | `[4,8)` |
| 4 | `x\u202e\u2066` | `-R bidi-controls` | `(Rule, bidi-controls@1, input)` | `[1,4)` |
| 5 | `\u200ba\r` | `-R paste-debris -R cr` | `(Rule, cr@1, input)` | `[4,5)` |
| 6 | `\ta\r\n` | `-R controls-except-tab-lf -R line-breaks` | `(Rule, line-breaks@1, input)` | `[2,4)`, CRLF |
| 7 | `\ue000a\U0001d400` | `-R private-use -R styled-alphanumerics` | `(Rule, styled-alphanumerics@1, input)` | `[4,8)` |
| 8 | `\ufdd0a\ue000` | `-R private-use -R unassigned` | `(Rule, private-use@1, input)` | `[4,7)` |
| 9 | `p\u0430ypal` | `P` | `(Rule, Repertoire, input)` | `[1,3)` |
| 10 | `p\u0430ypal` | `L -A cyrillic-limited` | `(Rule, mixed-script-words@1, input)` | `[0,7)` |
| 11 | `\u0301a` | `P` | `(Rule, detached-marks@1, input)` | `[0,2)` |
| 12 | `\u212a` | `P` | `(Rule, Repertoire, input)` | `[0,3)`, candidate |
| 13 | `a  b\nc` | `L` | `(Rule, line-breaks@1, input)` | `[4,5)` |
| 14 | `a \u0301` | `P` | `(RepairConflict(ChangesGraphemeSegmentation), line-end-whitespace@1, input)` | `[0,1)` and `[2,4)` |
| 15 | `\u202e\U0001f600\u0301` | `-R bidi-controls -E emoji` | `(RepairConflict(SplitsGrapheme), emoji@1, input)` in pre-1.0 baseline (`tp1` and the current crate reject `emoji@1=repair` with `NoRepair`) | `[3,9)` |
| 16 | `\u202ea\u200b\u0301` | `-R bidi-controls -E paste-debris` | `(RepairConflict(ChangesGraphemeSegmentation), paste-debris@1, input)` | `[3,4)` and `[7,9)` |
| 17 | `\u0915\u0301\u094d\u200d` | `-R invisibles -E non-nfc` | `(Rule, invisibles@1, input)` | `[8,11)`, output guard after NFC reorders the virama |
| 18 | `\u0915\u094d\u0334\u200d` | `-R invisibles -E non-nfc` | `(Rule, invisibles@1, input)` | `[8,11)`, candidate guard before NFC could put the virama last |
| 19 | `\x03\xff\xfe` | `-R controls -M bytes=0` | `(InvalidEncoding, absent, input)` | `[1,2)` |
| 20 | `a\xe2\x82` | `-R controls` | `(InvalidEncoding, absent, input)` | `[1,3)` |
| 21 | `a\u202e` | `-R bidi-controls -M bytes=0` | `(Rule, bidi-controls@1, input)` | `[1,4)` |
| 22 | `\u00e9` | `-M bytes=1` | `(MaxLimitExceeded, (bytes, 1), input)` | No match span. Only the byte maximum is configured. |
| 23 | `\U0001f600` | `-M utf16=1` | `(MaxLimitExceeded, (utf16, 1), input)` | No match span. Only the UTF-16 maximum is configured. |
| 24 | `e\u0301` | `-M scalars=1` | `(MaxLimitExceeded, (scalars, 1), input)` | No match span. Only the scalar maximum is configured. |
| 25 | `ab` | `-M graphemes=1` | `(MaxLimitExceeded, (graphemes, 1), input)` | No match span. Only the grapheme maximum is configured. |

The command used was the following build and inspector invocation (with current rule names and expanded options). Substitute the input and expanded options from the table; the example runs row 1. In schema-5 JSON output, the inspector emits `"class":"invalid_encoding"` (`reason: "invalid UTF-8 at ..."`) for encoding refusals and `"class":"max_limit_exceeded"` (`target: {"kind":"max_limit",...}` with `"limits":[...]`) for every maximum. Rows 22–25 identify the limit through the single configured bound and the reported overage. Row 15 records the pre-1.0 emoji repair conflict, which `tp1` and the current crate reject with `NoRepair` (checked in `refusal_examples` in [`core1_baseline.rs`](../tests/core1_baseline.rs)).

```sh
cargo build --locked --offline -p text-policy --bin text-inspect
printf '%b' '\x03a\u202e' |
  target/debug/text-inspect --json --detail --reject controls@1 --reject bidi-controls@1 -
```

### Known change from pre-1.0 behaviour

With `repair(cr@1)` and maxima `scalars=2` and `utf16=0`, `"ab\r"` and `"ab\n"` both have `"ab\n"` as their measured output. `core@1` decides `(MaxLimitExceeded, (scalars, 2), input)` for both at sufficient budget, since scalars precede UTF-16 in final-output unit order. In the pre-1.0 baseline, `"ab\r"` decided the UTF-16 maximum when the repaired recount reached `a`, while unchanged `"ab\n"` decided the scalar maximum; at `--work 12`, the pre-1.0 inspector reported `unavailable_limit_count: {"unit":"utf16","max":0}` (and `{"unit":"scalars","max":0}` with `scalars=0`), whereas the current `core@1` inspector returns `"outcome":"incomplete","exhaustion":"work"` at `--work 12` and decides `(MaxLimitExceeded, (scalars, 2), input)` once enough work is available.

```sh
printf '%b' 'ab\r' | target/debug/text-inspect --json --detail --findings 0 --work 12 \
  --repair cr@1 --limit scalars=2 --limit utf16=0 -
printf '%b' 'ab\n' | target/debug/text-inspect --json --detail \
  --repair cr@1 --limit scalars=2 --limit utf16=0 -
```

The `a_repaired_rule_matching_the_final_candidate_refuses_even_without_retained_findings` test exercises `StillMatches` directly, and `CompiledPlan` with `check_matchers` establishes its priority relative to a rejection. [`a_repaired_rule_matching_the_final_candidate_refuses_even_without_retained_findings` and `CompiledPlan` in profile.rs](../src/profile.rs) · [`check_matchers` in evaluation.rs](../src/evaluation.rs)

## Repair replay

Replay reconstructs the output from decoded UTF-8 `x`, the selected policy and its ledger. Read the records in the order supplied. Each rule occupies a single consecutive group and the groups must be in repair priority order. A rule with no edits has no group. Reject records for rules the policy did not select for repair. Require strictly ascending ranges within each group. Reject a range that is out of bounds, divides a UTF-8 scalar, is empty, or overlaps or is adjacent to the previous range. Adjacent edits in the same pass belong in one record. All ranges for a rule refer to the same pass input, the text left by the preceding passes. Copy the gaps and apply the replacements in range order to obtain that pass's output.

Decoded `x` is sufficient to reconstruct `y` by replay. To verify a claimed successful evaluation and its complete ledger, independently evaluate under the same policy and edition with sufficient budget. Use the original encoded input and its ingress protocol, or use decoded `x` with a separately verified ingress map and its original source metadata. Require a pass with the claimed `y` and an identical complete ledger, including original attribution. This verifies that every applied edit was authorized and recorded, and that the structural checks and guards passed.

For `repair(non-nfc@1)`, decoded `"e\u{0301}"` has the pass-input byte range `[0,3)` and the replacement `"\u{00E9}"` in all three cases. Its original attribution is `[0,3)` bytes for UTF-8, `[0,2)` units for native UTF-16, and `[2,6)` bytes for UTF-16LE after a consumed byte-order mark. [Ingress and source coordinates](#ingress-and-source-coordinates)

### Repair priority

The catalogue descriptor for each repairable rule fixes its repair priority. Read the table from first to last and run one pass for each rule the policy selects for repair. The rule ID identifies the pass. A pass with zero edits contributes zero records. Run the candidate guards after the selected preliminary passes. Run the NFC pass if selected and the candidate passes its guards.

Hard-break scalars are U+000A–U+000D (LF through CR), U+0085, U+2028 and U+2029. Horizontal whitespace is `White_Space` in the selected edition excluding those scalars. [`is_line_break` and `line_end_whitespace`](../src/scan.rs)

| Rule | Elementary replacement |
| --- | --- |
| `cr@1` | One LF per original CRLF pair or lone CR in the pass input. |
| `paste-debris@1` | Delete U+00AD, U+2060, U+FEFF, and U+200B outside Southeast Asian letter/mark-to-letter context (`Thai`, `Khmr`, `Laoo`, `Mymr`), skipping U+00AD, U+2060, and U+FEFF (not U+200B) on both sides when testing U+200B neighbors. Delete U+200C where, skipping combining marks, U+00AD, U+2060, U+FEFF, U+200B and U+200C, the nearest scalar on either side is `White_Space` or punctuation (`P*`) or the pass input ends. |
| `space-variants@1` | One U+0020 per matched scalar. |
| `hyphen-variants@1` | One U+002D per matched scalar. |
| `line-end-whitespace@1` | Delete each maximal horizontal whitespace run immediately before a hard-break scalar or the end of the pass input. |
| `outer-whitespace@1` | Delete the initial and final `White_Space` runs. An all-whitespace input is one run. |
| `non-nfc@1` | NFC of each changed normalization segment. |

### Boundaries and structural checks

Find all elementary edits against the immutable input of the pass. Apply in ascending input range order. Copy untouched text between replacements and after the last edit. Coalesce each maximal chain of edits of the same rule whose ranges are adjacent in that pass's input. The record spans the whole chain and its replacement is the concatenation in input order. Structural validation and the correspondence map use the elementary matches before coalescing.

For NFC, start a segment at the first scalar and before every subsequent scalar whose `Canonical_Combining_Class` is 0 and whose `NFC_Quick_Check` is `Yes` in the edition. End at the next segment start or end of text. Empty input has zero segments. Apply canonical decomposition, stable canonical ordering and canonical composition, including algorithmic Hangul, to each segment. Emit a changed segment's entire pass-input range and entire NFC replacement, including unchanged edges. Zero-class `Maybe` scalars such as Hangul V and T jamo do not split a segment. A leading non-starter run belongs to the first segment. [`changes_for_edition` and `visit_segment`](../../bounded-unicode/src/normalization/mod.rs) · [`Rewrite::normalize`](../src/profile/rewrite.rs) · [UAX #15 revision 58](https://www.unicode.org/reports/tr15/tr15-58.html)

For paste, variant and whitespace repairs, require default extended grapheme boundary status to agree at every scalar boundary of each nonempty unchanged run, including both edges. At a deletion both unchanged edges can map to the same output position. A deletion whose first scalar is a grapheme extender (`Extend` or `SpacingMark`) shortens the cluster before it, so at the end of the run before such a deletion a boundary in the output also agrees with no boundary in the input. The run after the deletion is compared as usual. Compare in ascending input order. The first mismatch gives `ChangesGraphemeSegmentation`. CRLF and CR are already whole line-break clusters. NFC preserves grapheme boundaries under canonical equivalence. Both passes are exempt from the run comparison. [`check_segmentation`](../src/profile/rewrite.rs) · [UAX #29 revision 49](https://www.unicode.org/reports/tr29/tr29-49.html)

`SplitsGrapheme` is unreachable in 1.0. The pre-1.0 emoji repair raised it when the matched emoji occupied only part of its enclosing grapheme cluster. `tp1` has no emoji repair, and the supported repairs use the structural rules above and the line-end preflight below. [`apply_repair`](../src/profile/rewrite.rs)

Line-end trimming first examines each line's final grapheme cluster for an attached non-whitespace scalar after a horizontal run that began at a grapheme boundary. Such a final cluster gives `ChangesGraphemeSegmentation` even if the run alone would escape the line-end matcher. Test each run with the segmentation state from before its first whitespace scalar. If the following scalar joins the previous cluster under that state, the current evidence includes that preceding cluster and the suffix from the attached scalar. Otherwise the evidence starts at the final cluster. A subsequent cluster start clears the pending preflight conflict, and a hard break or end of field finalizes it. [`check_line_end_marks`](../src/profile/rewrite.rs)

### Provenance and surviving spans

A record contains its rule ID, half-open UTF-8 byte range in that rule's pass input, exact replacement text, original attribution, and an optional final UTF-8 output span. The source of a range is always the text value whose units it counts. Preserve each correspondence step independently of the coalesced log.

The rule determines the record's impact. CR and NFC repairs have spelling impact. Paste debris, space variants and hyphen variants have layout impact. Line-end and outer whitespace repairs have discarded-whitespace impact.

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

Two complete ledgers for the same evaluation must agree on every record, including attribution class and surviving span. Attribution is mandatory for each repair and the deciding refusal. Optional findings carry attribution when available and may report `Unavailable`, including after optional reporting resources are exhausted. The current engine maintains exact per-pass `EditPass` correspondence and `IngressMap` chains in `Provenance`, computing `Exact`, `Disjoint`, `Covering`, or `Inserted` attributions via `attribute_pass_span` and `attribute_pass_ranges`, while `ConflictSources` and `visit_sources` collect disjoint conflict evidence in `rewrite.rs`. [`Provenance`, `attribute_pass_span`, and `attribute_pass_ranges` in evaluation.rs](../src/evaluation.rs) · [`EditPass` and `IngressMap` in location.rs](../src/location.rs) · [`source_edge` and `visit_sources` in rewrite.rs](../src/profile/rewrite.rs)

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

**`P`, `"a\u{00A0}\u{200B}\u{2009}\r"` → `"a\n"`.** The source gap came from the paste deletion. The preceding conversion makes both spaces available to line-end trimming in one run.

| Rule | Input bytes | Replacement | Original | Final bytes |
| --- | --- | --- | --- | --- |
| `cr@1` | `[9,10)` | `"\n"` | E `[9,10)` | `[1,2)` |
| `paste-debris@1` | `[3,6)` | `""` | E `[3,6)` | — |
| `space-variants@1` | `[1,6)` | `"  "` | D `[1,3)`, `[6,9)` | — |
| `line-end-whitespace@1` | `[1,3)` | `""` | D `[1,3)`, `[6,9)` | — |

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
| `space-variants@1` | `[1,3)` | `" "` | E `[1,3)` | — |
| `space-variants@1` | `[5,8)` | `" "` | E `[5,8)` | — |
| `line-end-whitespace@1` | `[1,2)` | `""` | E `[1,3)` | — |
| `line-end-whitespace@1` | `[3,5)` | `""` | E `[4,8)` | — |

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

Only the preset rule maps (`prose@1`, `label@1`) guarantee idempotence, with any repertoire, limits and BOM mode. Given a fresh, sufficient budget, re-entering their accepted output as decoded text under the same policy passes with identical output and an empty repair ledger.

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

In each body identify U+00AD, U+2060, and U+FEFF with the empty spelling, and identify U+200B with the empty spelling except when — skipping any adjacent U+00AD, U+2060, and U+FEFF scalars on either side (without skipping U+200B itself) — it sits directly between a preceding Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark and a following Southeast Asian letter. Equivalently, first strip U+00AD, U+2060, and U+FEFF, then delete U+200B unless immediately preceded by a Southeast Asian letter/mark and immediately followed by a Southeast Asian letter. Identify U+200C with the empty spelling when, looking past combining marks (`Mn`, `Mc`, `Me`), U+00AD, U+2060, U+FEFF, U+200B and U+200C, the nearest scalar before it or the nearest scalar after it is `White_Space` or punctuation (`P*`), or no such scalar remains in the body. Decide each U+200C on the body before any identification; a body edge stands for a break token or the end of the text, both of which the repair treats as whitespace. Identify each of U+00A0, U+2000–U+200A, U+202F and U+205F with U+0020 SPACE, and each of U+2010 and U+2011 with U+002D. Apply the profile's renderer equation below to the parsed structure after those substitutions. Compare the remaining structure by break type and compare corresponding bodies by Unicode canonical equivalence, meaning equality of their canonical decompositions in the edition. This definition uses neither admission decisions nor repaired output.

- **`prose@1`.** The trailing run of horizontal whitespace in every body is equivalent to empty. Leading whitespace in a body that contains later non-whitespace, interior whitespace, and all break tokens remain significant. U+200B in Southeast Asian letter/mark-to-letter context (`Thai`, `Khmr`, `Laoo`, `Mymr`, modulo U+00AD/U+2060/U+FEFF), and U+200C that the rule above keeps, stay distinct from empty.
- **`label@1`.** A maximal initial or final run of `White_Space` in the whole structure is equivalent to empty. Every parsed break token counts as whitespace at an edge. An all-whitespace label is equivalent to the empty label. An interior break or run of two or more horizontal whitespace scalars is grounds for refusal. The equivalence has no interior space-collapse equation. U+200B in Southeast Asian letter/mark-to-letter context (modulo U+00AD/U+2060/U+FEFF), and U+200C that the rule above keeps, stay distinct from empty.

| Field | Pair | Equivalent? |
| --- | --- | --- |
| Both | `"a\u{200B}b"` and `"ab"` | Yes. U+200B is declared paste debris. |
| Both | `"a\u{200C} b"` and `"a b"` | Yes. U+200C beside a space is declared paste debris. |
| Both | `"\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}"` and the same text without U+200C | No. Between two Arabic-script letters U+200C changes shaping. Both pass with an unrestricted repertoire. |
| Both | `"caf\u{00E9}"` and `"cafe\u{0301}"` | Yes. Canonically equivalent. Both pass with `latin@1`. |
| Both | `"a\u{2011}b"` and `"a-b"` | Yes. The listed hyphen spells a hyphen-minus. |
| Prose | `"a\r \nb"` and `"a\n\nb"` | Yes. The middle body loses its trailing SPACE and two breaks remain. |
| Prose | `"a\r \nb"` and `"a\r\nb"` | No. The second spelling has one CRLF token. |
| Prose | `"a\r\u{200B}\nb"` and `"a\n\nb"` | Yes. Deleting the body between two breaks leaves two breaks. |
| Prose | `" a"` and `"a"` | No. Indentation stays significant. |
| Prose | `"a  b"` and `"a b"` | No. Interior spacing stays significant. |
| Label | `"\t a\u{00A0}b\r\n"` and `"a b"` | Yes. Edge whitespace is discarded and the interior spelling is SPACE. |
| Label | `"a b"` and `"ab"` | No. Interior SPACE stays significant. |
| Label | `"a  b"` and `"a b"` | No. The double-space spelling also fails label admission. |

The accepted-domain restriction matters. For example `"\u{212A}"` and `"K"` are canonically equivalent, but the Latin source-spelling guard rejects the former. Structural conflicts can also exclude a spelling, as with `"a\u{200B}\u{0301}"` and `"a\u{0301}"`. [Field rendering assumptions and rules](../docs/policies.md)

The table pairs were checked with the current inspector and `latin@1`, using `--write` to compare accepted output bytes. The last label row returned a `repeated-spaces@1` refusal for the first input.

The policy string vectors spell `prose@1` and `label@1` with unrestricted and pack repertoires, alongside edited presets and policies built rule by rule, all in the edition with digest `6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded`. [Independent vectors](vectors/vectors.json)
