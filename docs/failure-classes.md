<!-- Generated from comparisons/classes.toml by scripts/check-catalogue.py. -->

# Text integrity failure classes

Choose a configuration for your field and renderer, then use the failure classes to find the failure you need to prevent or reproduce. [What terminal paste must guarantee](../paste/docs/model.md)

## Choose a configuration

1. Use `prose` for multiline body text, `label` for compact single-line labels and display names, and `source` for literal source code and configuration files.
2. Choose a repertoire. A policy allows any writing system unless it selects writing-system packs (`PackSet`, such as `latin-text`, which includes the Hawaiian ʻokina). Use a separate identifier policy, such as the UTS #39 identifier profile, for account identifiers, and inspect legal name records without repairs to preserve their exact spelling.
3. Match the renderer. Use plain `prose` for multiline text shown as plain text, where LF makes a line break and interior spacing is visible, and permit `line-end-whitespace` for CommonMark bodies. `label` assumes trimmed edges and one visible space between words; for a required name, add a minimum of one grapheme.
4. When the receiving platform counts length its own way, set limits in its `Unit` (`bytes`, `scalars`, `utf16`, or `graphemes`) and check the accepted text before anything shortens it. [Adapter guidance](../text-policy/docs/destinations.md) · [Destination results](../destinations/README.md)
5. Set input, output and storage caps with `Options`.

[Field profiles and rules](../text-policy/docs/policies.md) · [Caps](../text-policy/docs/inspector.md#caps) · [Adapter guidance](../text-policy/docs/destinations.md)

A **gate-tested** configuration has a regression test in the repository gate. **Evidence-only** points to recorded trials or fixtures. **Unsupported** marks an open handling gap. The checker guards against rot by confirming that each cited test exists and mentions the rules and examples specified in its citation, while review checks whether the test supports the claim.

NFC (Unicode Normalization Form C) gives canonically equivalent spellings one form. NFKC (Form KC) also folds forms such as full-width letters. A grapheme is a text unit such as a letter with its combining marks.

## Normalization

Comparison candidates include `unicode-normalization`, ICU4X, ICU4C, Go `x/text`, Python `unicodedata`.

### Canonical-equivalence laundering

A refused spelling becomes an allowed one under NFC. Example: `\u{037E} → ;`

- **Consequence.** Normalizing first can admit a character the field meant to refuse. [setuptools sdist exclusion bypass (CVE-2026-59890)](<https://github.com/pypa/setuptools/security/advisories/GHSA-h35f-9h28-mq5c>) (The advisory establishes the NFC/NFD mismatch on macOS and lists no fixed version.)
- **Configuration.** With text-policy, `prose` or `label` with a pack checks `repertoire` before `non-nfc` repair.
- **Reproducer.** Gate-tested: [repairs_<wbr>run_<wbr>before_<wbr>the_<wbr>repertoire_<wbr>guard_<wbr>and_<wbr>nfc_<wbr>runs_<wbr>after_<wbr>it in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** A check on already normalized input cannot recover its original spelling. The pack guard can also refuse the Greek question mark in legitimate Greek text.

### Compatibility folding

Compatibility normalization can introduce punctuation with a new meaning. Example: `\u{FF1A} → : under NFKC`

- **Consequence.** A parser can see different field boundaries after folding. [CPython URL authority parsing (CVE-2019-9636)](<https://github.com/python/cpython/issues/80397>)
- **Configuration.** No general NFKC or parsed-component guard. NFC leaves this colon distinct.
- **Reproducer.** Gate-tested: [whole_<wbr>and_<wbr>segmented_<wbr>nfc_<wbr>follow_<wbr>all_<wbr>five_<wbr>corpus_<wbr>columns in normalization_conformance.rs](../text-policy/src/profile/tests/normalization_conformance.rs)
- **Limits.** The test checks NFC semantics. Apply any NFKC checks at the parser boundary.

### Changed context after NFC

Composition or mark reordering changes a context check. Example: `\u{0915}\u{0301}\u{094D}\u{200D}\u{0937}`

- **Consequence.** A joiner can become prohibited or appear justified only after normalization.
- **Configuration.** With text-policy, repair `non-nfc` and reject `invisibles` to check both spellings.
- **Reproducer.** Gate-tested: [nfc_<wbr>can_<wbr>create_<wbr>or_<wbr>remove_<wbr>an_<wbr>invisibles_<wbr>match in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Only selected rejection rules are enforced.

### NFC output expansion

A canonical decomposition can increase UTF-8 size. Example: `\u{0344} → \u{0308}\u{0301}`

- **Consequence.** The normalized value exceeds the caller’s output allowance.
- **Configuration.** With text-policy, repair `non-nfc` under an output cap. An over-cap result is an output capacity error with no text.
- **Reproducer.** Gate-tested: [lossless_<wbr>recovery_<wbr>and_<wbr>budgets_<wbr>at_<wbr>every_<wbr>input_<wbr>boundary in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** Output size and normalizer working memory are separate limits.

## Contextual invisibles

Comparison candidates include PRECIS implementations such as Go `x/text/secure/precis`, rustc bidi lints, and GitHub warnings if a reproducible implementation can be pinned.

### Bidi controls

Overrides, embeddings, isolates and marks modify display order. Example: `\u{202E}, \u{202B}, \u{2067}, \u{200F}`

- **Consequence.** Readers can see a different order from the underlying text. [Trojan Source (CVE-2021-42574)](<https://www.usenix.org/conference/usenixsecurity23/presentation/boucher>)
- **Configuration.** `text-inspect FILE` warns on an override, embedding or isolate, and on a direction mark between two letters or digits. For source text, run `text-inspect --policy source FILE`, which also refuses hidden characters and terminal controls, or `text-inspect --reject direction-overrides --reject direction-isolates --reject direction-embeddings FILE` for direction controls alone.
- **Reproducer.** Gate-tested
  - [rejecting_<wbr>direction_<wbr>isolates_<wbr>refuses_<wbr>balanced_<wbr>isolates in inspector_cli.rs](../text-policy/tests/inspector_cli.rs)
  - [class_<wbr>1_<wbr>direction_<wbr>formatting_<wbr>escape_<wbr>and_<wbr>controls in review.rs](../text-policy/tests/review.rs)
  - [a_<wbr>direction_<wbr>mark_<wbr>between_<wbr>letters_<wbr>or_<wbr>digits_<wbr>warns in review.rs](../text-policy/tests/review.rs)
- **Limits.** Isolates and embeddings that translations use are refused by default; a repository path line permits direction-embeddings for legacy translations alone. Direction marks have a rule of their own, which source refuses. Renderers still own bidi isolation.

### Default ignorables

Some scalars can remain in text while displaying nothing. Example: `\u{3164}`

- **Consequence.** A visually blank field may contain data. [JavaScript blank-identifier demonstration](<https://certitude.consulting/blog/en/invisible-backdoor/>)
- **Configuration.** With text-policy, reject `invisibles` for format and default-ignorable characters outside its exceptions.
- **Reproducer.** Gate-tested: [invisibles_<wbr>respect_<wbr>complete_<wbr>emoji_<wbr>and_<wbr>joining_<wbr>context in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** The rule checks Unicode properties and contexts. Visible prepended concatenation marks such as Arabic number signs (U+0600) pass invisibles and all presets; specialist format controls such as interlinear annotation anchors (U+FFF9–U+FFFB) remain refused.

### Zero-width characters

Break hints and byte-order marks may survive copying. Example: `a\u{200B}b`

- **Consequence.** Identical-looking values can compare unequal.
- **Configuration.** With text-policy, reject `invisibles` or use `paste-debris` repair; both preserve a single U+200B in Southeast Asian and Japanese kana word-break contexts and between two Hangul compatibility jamo.
- **Reproducer.** Gate-tested
  - [copy_<wbr>paste_<wbr>repairs_<wbr>are_<wbr>opt_<wbr>in_<wbr>and_<wbr>keep_<wbr>original_<wbr>ranges in core_rules.rs](../text-policy/tests/core_rules.rs)
  - [multilingual_<wbr>display_<wbr>name_<wbr>and_<wbr>prose_<wbr>corpus in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Thai, Khmer, Lao, Myanmar and Japanese kana word breaks, and Hangul compatibility jamo separation, keep one U+200B in context.

### Tag payloads

Unicode tags can carry normally invisible text. Example: `Tag-encoded “secret” without a flag or language introducer`

- **Consequence.** Reviewers can miss stored content. [Microsoft phishing campaign observations](<https://www.microsoft.com/en-us/security/blog/2026/09/03/ascii-smuggling-crosses-over-from-ai-prompt-injection-to-phishing-evasion/>)
- **Configuration.** With text-policy, `tag-payloads` rejects every payload run outside a valid flag sequence, a payload after a language tag included. `invisibles` also rejects language tags.
- **Reproducer.** Gate-tested
  - [complete_<wbr>flag_<wbr>contexts_<wbr>and_<wbr>every_<wbr>other_<wbr>tag_<wbr>payload in conformance.rs](../text-policy/tests/conformance.rs)
  - [invisibles_<wbr>respect_<wbr>complete_<wbr>emoji_<wbr>and_<wbr>joining_<wbr>context in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Valid flag sequences pass both rules.

### Variation selectors

A selector can be attached without a registered presentation pair. Example: `A\u{FE0E}`

- **Consequence.** The extra scalar can stay invisible through copying. [Butler’s variation-selector demonstration](<https://paulbutler.org/2025/smuggling-arbitrary-data-through-an-emoji/>) (The demonstration establishes survival through copying on the tested path. Wider tokenizer and UI coverage is unverified.)
- **Configuration.** With text-policy, reject `invisibles`. Registered emoji presentation pairs, one U+FE0E or U+FE0F ending a cluster after any Emoji character, and registered standardized and ideographic variation sequences pass.
- **Reproducer.** Gate-tested: [invisibles_<wbr>respect_<wbr>complete_<wbr>emoji_<wbr>and_<wbr>joining_<wbr>context in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Unregistered variation selectors and selector runs are refused. Writing-system packs still admit only pack-defined spellings, so a pack can refuse a registered non-emoji variation sequence.

### Unexplained joiners

Joiners can occur outside an allowed writing context. Example: `a\u{200C}b`

- **Consequence.** The text may keep a hidden distinction or change shaping.
- **Configuration.** With text-policy, reject `invisibles`. Exceptions cover virama marks that suppress a vowel and non-joiners between letters of a cursive script such as Arabic.
- **Reproducer.** Gate-tested: [invisibles_<wbr>respect_<wbr>complete_<wbr>emoji_<wbr>and_<wbr>joining_<wbr>context in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Repertoire packs impose additional restrictions. Orthographies outside these contexts need their own policy.

### Malformed emoji sequences

An unlisted joiner chain can contain an invisible format character. Example: `\u{1F469}\u{200D}\u{1F34F}`

- **Consequence.** Renderers can disagree on the display of the sequence.
- **Configuration.** With text-policy, reject `invisibles` for unlisted chains with prohibited invisibles.
- **Reproducer.** Gate-tested: [invisibles_<wbr>respect_<wbr>complete_<wbr>emoji_<wbr>and_<wbr>joining_<wbr>context in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** A sequence without a matched invisible can pass. The rule uses pinned Emoji 18 data.

## Resource exhaustion

Comparison candidates include `unicode-normalization`, ICU4X, ICU4C, Go `x/text`, Python `unicodedata`; `unicode-segmentation` and ICU4X for cluster handling.

### Starterless mark floods

Long runs of combining marks can start without a base. Example: `\u{0301} × 100000`

- **Consequence.** NFC scans, orders and compares a large run.
- **Configuration.** With text-policy, rejecting or repairing `non-nfc` normalizes the run in working storage, checked against the storage cap at each allocation. The default caps for the run’s length admit it.
- **Reproducer.** Gate-tested: [nfc_<wbr>reject_<wbr>and_<wbr>repair_<wbr>fit_<wbr>a_<wbr>long_<wbr>combining_<wbr>run_<wbr>in_<wbr>default_<wbr>storage in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Normalization scratch grows up to the storage cap, and the worst-case suites check its growth up to the input cap. There is no fixed-cap streaming normalizer.

### Alternating combining classes

In NFC, different canonical combining classes determine the order of marks. Example: `(\u{0315}\u{0300}) × 1024`

- **Consequence.** Ordering the run consumes work before a verdict is available. [Related incident in Django URLField (CVE-2026-25673)](<https://www.djangoproject.com/weblog/2026/mar/03/security-releases/>) (The advisory documents slow NFKC on Windows.)
- **Configuration.** With `non-nfc` repair, the storage cap bounds the ordering scratch. One byte below the smallest cap that completes, the fixture gives a storage capacity error with no result; at that cap it gives the canonically ordered output.
- **Reproducer.** Gate-tested: [normalization_<wbr>budgets_<wbr>cover_<wbr>alternating_<wbr>classes_<wbr>and_<wbr>decomposition in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** The test measures the storage the whole repair needs. Individual normalization steps have no separate measurement.

### Decomposition expansion

One source scalar can produce multiple intermediate scalars. Example: `\u{0344} × 1024`

- **Consequence.** Normalization scratch can exceed the source scalar count.
- **Configuration.** With `non-nfc` repair, the storage cap bounds the decomposition scratch and the output cap bounds the decomposed text. An output cap one byte below its length gives an output capacity error with no text.
- **Reproducer.** Gate-tested: [normalization_<wbr>budgets_<wbr>cover_<wbr>alternating_<wbr>classes_<wbr>and_<wbr>decomposition in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** The caps bound the whole repair. Individual normalization steps have no separate cap.

### Very long clusters

A single grapheme can contain many scalars, even with combining class zero. Example: `\u{1100} × 4096`

- **Consequence.** A grapheme-only limit can admit a large value. [Ash grapheme length limit (CVE-2026-82752)](<https://cna.erlef.org/cves/CVE-2026-82752.html>)
- **Configuration.** With text-policy, pair the grapheme limit with a byte limit. The input cap bounds the whole call.
- **Reproducer.** Gate-tested: [a_<wbr>single_<wbr>cluster_<wbr>passes_<wbr>a_<wbr>grapheme_<wbr>limit_<wbr>but_<wbr>not_<wbr>a_<wbr>byte_<wbr>limit in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** No per-cluster maximum or fixed-cap streaming guarantee.

### Finding amplification

Overlapping checks can produce many diagnostics. Example: `One \xFF followed by 100000 NULs`

- **Consequence.** Retaining every finding can dominate memory or report size.
- **Configuration.** With text-policy, a refusal keeps its first 64 violations with exact counts per rule, limit and `repertoire`, so its size does not grow with the input, and a malformed prefix refuses without storage.
- **Reproducer.** Gate-tested
  - [finding_<wbr>amplification_<wbr>refuses_<wbr>malformed_<wbr>bytes_<wbr>and_<wbr>caps_<wbr>retained_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
  - [lossless_<wbr>recovery_<wbr>and_<wbr>budgets_<wbr>at_<wbr>every_<wbr>input_<wbr>boundary in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** A refusal's 64 kept violations are not a complete inventory; inspection gives complete counts, with its own bounded detail.

### Repair output growth

A replacement or assembled result can exceed the remaining output allowance. Example: `NFC of \u{0344} × 50000`

- **Consequence.** Materializing a large replacement can exceed the caller’s budget.
- **Configuration.** With text-policy, set the output cap. Repairs check it before materializing a replacement, and a result over it gives an output capacity error with no text.
- **Reproducer.** Gate-tested: [repairs_<wbr>preflight_<wbr>output_<wbr>capacity_<wbr>before_<wbr>materialization in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** This checks materialization through the profile. It does not characterize allocator overhead.

### Stalled streaming

A stream stops providing or accepting chunks mid-operation. Example: `One input byte, then no progress`

- **Consequence.** A caller can hold state indefinitely.
- **Configuration.** No streaming normalization API or stream deadline. text-policy caps the supplied input before decoding it.
- **Reproducer.** Unsupported
- **Limits.** Fixed-cap streaming and progress under backpressure remain open.

## Paste delivery

Comparison candidates include [Bash and zsh](../paste/comparisons/shells.md) and the [terminal and multiplexer builds](../paste/comparisons/terminals.md).

### Framing injection

Payload can be mistaken for part of its paste frame. Example: `A literal bracketed-paste end marker`

- **Consequence.** Trailing text can be interpreted as typing. [Related incident in PuTTY 0.72 (CVE-2019-17068)](<https://www.chiark.greenend.org.uk/~sgtatham/putty/wishlist/vuln-bracketed-paste-data-outside-brackets.html>) (PuTTY could emit paste data after both framing markers.)
- **Configuration.** A host paste containing its own end marker failed on every tested route. Native paste commands passed in tmux master, Zellij and TUIOS. tmux 3.6 failed.
- **Reproducer.** Evidence-only: [Framing probe and results](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass)
- **Limits.** No receiver can tell where a host paste ends if its text can forge the end marker. That needs framing the content cannot forge.

### Stale mode

A receiver changes its paste mode before delivery. Example: `The mode-off sequence \x1B[?2004l arrives across two PTY reads`

- **Consequence.** A forwarder can use an obsolete framing decision.
- **Configuration.** The experimental broker waits for a complete bracketed-paste mode sequence before updating its mode.
- **Reproducer.** Gate-tested: [BrokerTests.test_<wbr>mode_<wbr>change_<wbr>at_<wbr>every_<wbr>split in test-recipient-bound-broker.py](../scripts/test-recipient-bound-broker.py)
- **Limits.** The mode can still change after the broker checks it and before it writes.

### Recipient transition

The foreground reader exits normally before consuming the paste. Example: `head -n1 exits after line 1`

- **Consequence.** Unread text can reach the returning shell. [Flatpak Linux virtual-console handoff (CVE-2023-28100)](<https://github.com/flatpak/flatpak/security/advisories/GHSA-7qpw-3vjv-xrqp>)
- **Configuration.** For full-line exits, the Linux broker’s `gated+proc` mode leaked a later line in 0/320 live attempts.
- **Reproducer.** Evidence-only: [gated+proc live trials](../paste/evidence/2026-12-11-recipient-bound.md#what-reached-the-next-reader)
- **Limits.** The rest of a partly read line still ran in 13/20 Bash and 12/20 zsh trials. A process group can survive reader replacement.

### Cancellation

Canceling at one layer leaves fragments pending elsewhere. Example: `User cancels before the final fragment`

- **Consequence.** A later fragment can reach an editor after cancellation. [Vim Ctrl+C paste exit, patch 9.0.2069](<https://github.com/vim/vim/issues/13398>)
- **Configuration.** End-to-end cancellation remains unsupported. With the earlier prompt guard, the later line ran in 0/20 attempts per shell, embedded control, split point and delay.
- **Reproducer.** Unsupported: [Historical split-paste prompt trials](../paste/evidence/2026-12-10-races.md#a-paste-in-two-parts-at-the-prompt)
- **Limits.** The control came from the paste itself. Independent user cancellation remains untested.

### Interleaving

Typed keys and paste fragments share input queues. Example: `Fresh key between two fragments`

- **Consequence.** Keys can be lost, reordered or attributed to a paste.
- **Configuration.** Origin-preserving delivery remains unsupported. At the zsh prompt with the earlier guard and flush, at least one key was lost in 20/20 trials when typing began immediately after the paste.
- **Reproducer.** Unsupported: [Historical typeahead trials](../paste/evidence/2026-12-10-guard-configurations.md#keys-typed-around-a-discard)
- **Limits.** The keys followed the paste. Their delivery between fragments remains untested.

### Queue exhaustion

A stalled reader fills the paste path’s input queue. Example: `A large paste into a stalled pane`

- **Consequence.** Text can be truncated or bleed into later input.
- **Configuration.** After a stalled reader's tty input queue filled, every tested route but GNU Screen delivered the paste whole, with the next key separate. GNU Screen lost 3–11 bytes of each large paste.
- **Reproducer.** Evidence-only: [Queue probe and results](../paste/evidence/2026-12-14-conformance.md#routes)
- **Limits.** The routes under test supplied no sender byte-count report. Reporting partial delivery remains unverified.

### Inconsistent entry points

Clipboard, selection, text drop and native paste can follow separate paths. Example: `Clipboard paste versus text drop`

- **Consequence.** Filtering on one route can be bypassed through another. [Related incident in Ghostty (CVE-2026-26982)](<https://github.com/ghostty-org/ghostty/security/advisories/GHSA-4jxv-xgrp-5m3r>) (The advisory documents handling of control characters in both paste and drop.)
- **Configuration.** Check each gesture. In Xfce Terminal 1.1.4, clipboard and middle-click pastes replaced three signal bytes with visible symbols. Text drops kept all three and arrived unmarked.
- **Reproducer.** Evidence-only: [Gesture trials](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action)
- **Limits.** Stored-buffer and API routes need separate checks.

## Visual deception

Comparison candidates include ICU SpoofChecker and `unicode-security`.

### Mixed-script homoglyphs

A word mixes visually similar letters from different scripts. Example: `p\u{0430}ypal`

- **Consequence.** A lookalike label may be taken for a trusted name. [Firefox mixed-script IDN display (CVE-2017-7764)](<https://www.mozilla.org/en-US/security/advisories/mfsa2017-15/#CVE-2017-7764>)
- **Configuration.** With text-policy, `label` refuses `mixed-script-words`; add the rule to `prose` and other fields where a lookalike word would deceive.
- **Reproducer.** Gate-tested: [mixed_<wbr>script_<wbr>checks_<wbr>letter_<wbr>and_<wbr>mark_<wbr>words in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** The rule allows reviewed script combinations and does not compute visual similarity. A Thai, Lao, Khmer or Myanmar lookalike at the very start or end of a Latin word passes, because a word ends where those scripts meet another. Only writing-system packs close this today; UTS #39 confusable data could close it later.

### Whole-script substitution

A string written wholly in one script resembles one written in another. Example: `A wholly Cyrillic domain label that resembles a Latin name`

- **Consequence.** A single-script lookalike can pass a mixed-script check. [Zheng’s whole-script Cyrillic IDN demonstration](<https://www.xudongz.com/blog/2017/idn-phishing/>) (The fixed Chrome version remains unverified here.)
- **Configuration.** No cross-script confusable skeleton or name-collision check.
- **Reproducer.** Unsupported
- **Limits.** A mixed-script rule only checks which scripts occur together.

### Same-script confusables

Different characters within a script can look alike. Example: `Latin lowercase l and uppercase I`

- **Consequence.** A visually similar identifier can pass script restrictions.
- **Configuration.** No confusable skeleton or name-collision check.
- **Reproducer.** Unsupported
- **Limits.** A writing-system pack can admit both lookalikes.

### Styled alphanumerics

Some letter and digit styles have distinct code points. Example: `\u{1D400}, \u{2460}`

- **Consequence.** Literal matching can miss a decorated spelling. [Inboxfuscation Exchange rule experiment](<https://permiso.io/blog/inboxfuscation-because-rules-are-meant-to-be-broken>)
- **Configuration.** With text-policy, `label` refuses `styled-alphanumerics`; add the rule to `prose` and other fields that can give up styled characters.
- **Reproducer.** Gate-tested: [styled_<wbr>alphanumerics_<wbr>preserve_<wbr>scalar_<wbr>and_<wbr>decomposition_<wbr>tag in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Mathematical and phonetic text may need the styles. The rule covers selected decomposition tags.

### Full-width and compatibility forms

Width or other compatibility forms can differ from an expected literal. Example: `\u{FF21}, \u{FF71}`

- **Consequence.** A comparison or parser may disagree with what a reader sees. [Node.js TLS and full-width IPv4 digits (CVE-2026-105483)](<https://nodejs.org/en/blog/vulnerability/october-2026-security-releases>)
- **Configuration.** With text-policy, `width-forms` refuses the wide and narrow forms in a field that selects it, such as an identifier-like field, and `latin-text` excludes them. `east-asian-text` admits fullwidth ASCII forms and halfwidth katakana, which Japanese text uses.
- **Reproducer.** Gate-tested: [object_<wbr>replacements_<wbr>width_<wbr>forms_<wbr>and_<wbr>source_<wbr>controls_<wbr>match_<wbr>their_<wbr>scalars in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** No preset selects width-forms. Some compatibility letters are allowed by design. This is a field policy and does not validate hosts or URLs.

### Misleading combining marks

Marks can obscure or visually modify a base. Example: `\u{00E9}\u{0301}`

- **Consequence.** Distinct spellings can resemble the same text.
- **Configuration.** With text-policy, `repertoire` limits stacks to admitted spellings in the selected pack, and `prose` and label enforce `excessive-marks` (refusing 7 or more consecutive NFD marks) even when Unrestricted.
- **Reproducer.** Gate-tested
  - [latin_<wbr>mark_<wbr>runs_<wbr>use_<wbr>admitted_<wbr>spellings_<wbr>and_<wbr>report_<wbr>original_<wbr>byte_<wbr>ranges in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [multilingual_<wbr>display_<wbr>name_<wbr>and_<wbr>prose_<wbr>corpus in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** A field that selects packs can refuse legitimate marks outside their spellings, and up to six marks can still alter appearance when unrestricted.

## Repertoire

Comparison candidates include PRECIS including Go `x/text/secure/precis`, ICU SpoofChecker, and `unicode-security`.

### Unsupported scripts and spellings

A field encounters letters outside its selected pack. Example: `Latin pack with \u{0430}`

- **Consequence.** A spelling can fall outside the field contract.
- **Configuration.** With text-policy, configure `repertoire` with the packs the field accepts (`latin-text` admits Hawaiian ʻokina), or use `prose` or `label` with Unrestricted for multilingual names.
- **Reproducer.** Gate-tested
  - [frozen_<wbr>profile_<wbr>boundaries_<wbr>and_<wbr>refusals in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [packs_<wbr>refuse_<wbr>characters_<wbr>outside_<wbr>their_<wbr>spelling_<wbr>and_<wbr>space_<wbr>rules in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [multilingual_<wbr>display_<wbr>name_<wbr>and_<wbr>prose_<wbr>corpus in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** The packs omit rare characters such as the Japanese name character 𠮷 and the spellings of languages CLDR has no locale for, such as Navajo; use an unrestricted field where needed.

### Invalid mark combinations

A detached mark or an unlisted stack has no admitted spelling. Example: `a\n\u{0301}x or x\u{0301}\u{0300}`

- **Consequence.** A field can contain ambiguous or unsupported letter spellings.
- **Configuration.** With text-policy, `repertoire` checks source scalars and canonical spellings in packs, and `prose` and label reject `detached-marks` even when Unrestricted.
- **Reproducer.** Gate-tested
  - [latin_<wbr>mark_<wbr>runs_<wbr>use_<wbr>admitted_<wbr>spellings_<wbr>and_<wbr>report_<wbr>original_<wbr>byte_<wbr>ranges in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [hard_<wbr>breaks_<wbr>detach_<wbr>mark_<wbr>runs_<wbr>and_<wbr>the_<wbr>first_<wbr>mark_<wbr>proves_<wbr>refusal in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [multilingual_<wbr>display_<wbr>name_<wbr>and_<wbr>prose_<wbr>corpus in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Stand-alone marks and some valid scholarly spellings outside base+mark structure need a custom policy.

### Private-use scalars

A character’s meaning depends on a font or private agreement. Example: `\u{E000}`

- **Consequence.** The same text can render as different glyphs elsewhere.
- **Configuration.** With text-policy, reject `private-use`.
- **Reproducer.** Gate-tested: [scalar_<wbr>rules_<wbr>report_<wbr>distinct_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Private agreements and specialist fonts can legitimately use these scalars.

### Unassigned scalars

A scalar has no character assignment in the pinned data. Example: `\u{0378}`

- **Consequence.** Readers can see a missing glyph or disagree across Unicode versions.
- **Configuration.** With text-policy, reject `unassigned`.
- **Reproducer.** Gate-tested: [scalar_<wbr>rules_<wbr>report_<wbr>distinct_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Unicode upgrades can assign previously unassigned scalars.

### Noncharacters

A reserved scalar reaches a field used for interchange. Example: `\u{FDD0}`

- **Consequence.** A downstream consumer can refuse it or interpret it as a sentinel.
- **Configuration.** With text-policy, reject `unassigned`. Inspection names the noncharacter separately.
- **Reproducer.** Gate-tested: [scalar_<wbr>rules_<wbr>report_<wbr>distinct_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Protocols that use noncharacters internally need their own boundary.

## Encoding

Comparison candidates include Rust standard library, Go `unicode/utf8`, and Python codecs.

### Malformed UTF-8

Invalid byte sequences are supplied as text. Example: `\xC0\xAF`

- **Consequence.** Permissive decoders can disagree with validators. [protobufjs minimal decoder overlong UTF-8 (CVE-2026-44288)](<https://github.com/protobufjs/protobuf.js/security/advisories/GHSA-q6x5-8v7m-xcrf>)
- **Configuration.** With text-policy, inspect the original bytes or apply a Profile to refuse malformed UTF-8.
- **Reproducer.** Gate-tested: [lossless_<wbr>recovery_<wbr>and_<wbr>budgets_<wbr>at_<wbr>every_<wbr>input_<wbr>boundary in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** Call before converting from bytes with a lossy decoder.

### Truncated or split UTF-8

A read or byte budget can stop inside a scalar. Example: `The first UTF-8 byte of \u{00E9} at EOF or at an input budget boundary`

- **Consequence.** A broken value can be mistaken for a valid prefix.
- **Configuration.** With text-policy, inspection reports malformed EOF as invalid encoding and does not decode an input longer than the input cap, so it never inspects a cut prefix.
- **Reproducer.** Gate-tested: [lossless_<wbr>recovery_<wbr>and_<wbr>budgets_<wbr>at_<wbr>every_<wbr>input_<wbr>boundary in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** No chunk-resuming decoder API.

### Encoded surrogates

A UTF-8 byte sequence encodes a surrogate rather than a scalar. Example: `\xED\xA0\x80`

- **Consequence.** UTF-8 consumers can disagree about validity.
- **Configuration.** With text-policy, apply a Profile to the original bytes for strict UTF-8 validation.
- **Reproducer.** Gate-tested: [surrogate_<wbr>encodings_<wbr>are_<wbr>invalid_<wbr>utf8 in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** A WTF-8 or CESU-8 interface needs its own contract.

### Isolated UTF-16 surrogates

A lone surrogate code unit arrives from a UTF-16 interface. Example: `UTF-16 0xD800`

- **Consequence.** A lossy conversion can erase the original error.
- **Configuration.** With text-policy, pass UTF-16 bytes (`Input::utf16_le_bytes`, `utf16_be_bytes`) or code units (`Input::utf16_units`) for strict surrogate rejection.
- **Reproducer.** Gate-tested: [core1_<wbr>malformed_<wbr>utf16_<wbr>examples in ingress.rs](../text-policy/tests/ingress.rs)
- **Limits.** A WTF-16 interface needs its own contract.

### Embedded NUL

A valid Unicode scalar may terminate a downstream string. Example: `a\u{0000}b`

- **Consequence.** A consumer can see only the prefix.
- **Configuration.** With text-policy, reject `controls`.
- **Reproducer.** Gate-tested: [scalar_<wbr>rules_<wbr>report_<wbr>distinct_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** An accepted profile must match the downstream interface. Binary consumers can allow NUL.

### Lossy decoding

Decoding inserts a replacement character for bad bytes. Example: `\xFF → \u{FFFD}`

- **Consequence.** Different inputs can collapse to the same spelling and lose original spans.
- **Configuration.** With text-policy, inspect bytes and use escaped output for reversible diagnostics.
- **Reproducer.** Gate-tested: [lossless_<wbr>recovery_<wbr>and_<wbr>budgets_<wbr>at_<wbr>every_<wbr>input_<wbr>boundary in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** If a caller already decoded lossily, inspection cannot reconstruct the original bytes.

## Controls and layout

Comparison candidates include PRECIS including Go `x/text/secure/precis`, DOMPurify, ammonia, and pinned browser rendering fixtures.

### C0, C1 and DEL

Control characters occur in a field intended as text. Example: `\u{0003}, \u{0085}, \u{007F}`

- **Consequence.** A transport or renderer can treat a scalar as an action.
- **Configuration.** With text-policy, reject `controls`, or `controls-except-tab-lf` where TAB, LF and CRLF are allowed.
- **Reproducer.** Gate-tested: [scalar_<wbr>rules_<wbr>report_<wbr>distinct_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Controls may be intentional in protocols. Terminal receivers can also assign actions to printable bytes.

### Terminal escapes

A text field contains terminal control syntax. Example: `\x1B[31m`

- **Consequence.** Displaying the text can act on the terminal. [Active Record log escaping (CVE-2025-55193)](<https://discuss.rubyonrails.org/t/cve-2025-55193-ansi-escape-injection-in-active-record-logging/89669>)
- **Configuration.** Reject `controls` at intake. To display the original bytes as text, run `text-inspect --format json --full-source -`.
- **Reproducer.** Gate-tested
  - [scalar_<wbr>rules_<wbr>report_<wbr>distinct_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
  - [malformed_<wbr>input_<wbr>to_<wbr>inspect_<wbr>keeps_<wbr>the_<wbr>escaped_<wbr>source in inspector_cli.rs](../text-policy/tests/inspector_cli.rs)
- **Limits.** This does not escape other display paths or change how a terminal interprets its own output stream.

### Unexpected hard breaks

A single-line field contains an internal line break. Example: `a\u{2028}b`

- **Consequence.** One record or label can display as multiple lines.
- **Configuration.** With text-policy, use `label` or reject `line-breaks`.
- **Reproducer.** Gate-tested
  - [nfc_<wbr>lines_<wbr>and_<wbr>count_<wbr>units in conformance.rs](../text-policy/tests/conformance.rs)
  - [frozen_<wbr>profile_<wbr>boundaries_<wbr>and_<wbr>refusals in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Multiline fields need a different policy. Edge whitespace repair can remove edge breaks.

### CR and CRLF ambiguity

A line ending has more than one spelling. Example: `\r\n\r`

- **Consequence.** Consumers can disagree about line counts and positions.
- **Configuration.** With text-policy, repair `cr` to one LF per CR or CRLF.
- **Reproducer.** Gate-tested: [nfc_<wbr>lines_<wbr>and_<wbr>count_<wbr>units in conformance.rs](../text-policy/tests/conformance.rs)
- **Limits.** Choose this only when CR does not carry a distinct meaning.

### Tabs

A tab can expand or collapse depending on the renderer. Example: `a\tb`

- **Consequence.** The visible spacing can differ from the stored text.
- **Configuration.** With text-policy, `prose` keeps tabs, which indentation and tables in messages need, and `label` writes one space for each, as a one-line display shows it (`controls-except-lf` repairs tabs and refuses the other controls); `controls-except-lf=reject` refuses them in any field.
- **Reproducer.** Gate-tested
  - [frozen_<wbr>profile_<wbr>boundaries_<wbr>and_<wbr>refusals in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [multilingual_<wbr>display_<wbr>name_<wbr>and_<wbr>prose_<wbr>corpus in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** A field that compares tabs with spaces, or shows them in columns, sets its own control rule.

### Nonbreaking spaces

A space controls where a renderer can break a line. Example: `10\u{00A0}000`

- **Consequence.** Text can wrap differently from an ordinary-space spelling.
- **Configuration.** With text-policy, `prose` keeps no-break spaces in displayed text, and label repairs `space-variants` for compact labels. Fold a comparison copy where the application treats them as ordinary spaces.
- **Reproducer.** Gate-tested: [line_<wbr>breaking_<wbr>characters_<wbr>follow_<wbr>the_<wbr>field_<wbr>and_<wbr>their_<wbr>own_<wbr>rules in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** text-policy does not build the comparison copy.

### Hyphen variants

Hyphen spellings can differ in line-breaking behavior. Example: `a\u{2011}b versus a-b`

- **Consequence.** Lookalike values can compare unequal or wrap differently.
- **Configuration.** With text-policy, `prose` keeps U+2010 and U+2011 in displayed text, and label repairs `hyphen-variants`. Fold a comparison copy where an ASCII hyphen is equivalent.
- **Reproducer.** Gate-tested: [line_<wbr>breaking_<wbr>characters_<wbr>follow_<wbr>the_<wbr>field_<wbr>and_<wbr>their_<wbr>own_<wbr>rules in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Folding removes the nonbreaking behavior of U+2011.

### Paste debris

Formatting hints remain when text is copied into a plain field. Example: `\u{FEFF}word, a\u{2060}b or a\u{200B}b`

- **Consequence.** A hidden scalar can propagate into storage or comparison.
- **Configuration.** With text-policy, repair `paste-debris` to delete a leading BOM (U+FEFF at the start of the text), word joiners outside word-joining context (which includes the thin-space bracket U+2060 U+2009 U+2060) and not between two Hangul compatibility jamo, U+200B outside Southeast Asian and Japanese kana word breaks, Hangul compatibility jamo separation, or a virama-to-letter boundary (a run in a word-break or jamo context keeps one), and U+200C beside a space, punctuation or text end with no combining mark after it (except unresolved spellings). Select `word-joiners` and `soft-hyphens` separately where a word joiner between two characters or a discretionary break is unwanted.
- **Reproducer.** Gate-tested
  - [copy_<wbr>paste_<wbr>repairs_<wbr>are_<wbr>opt_<wbr>in_<wbr>and_<wbr>keep_<wbr>original_<wbr>ranges in core_rules.rs](../text-policy/tests/core_rules.rs)
  - [a_<wbr>non_<wbr>joiner_<wbr>beside_<wbr>a_<wbr>space_<wbr>punctuation_<wbr>or_<wbr>text_<wbr>end_<wbr>is_<wbr>paste_<wbr>debris in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Deletion can remove deliberate break hints or word-joining behavior.

## Hidden whitespace

Comparison candidates include DOMPurify, ammonia, and pinned browser rendering fixtures.

### Repetition

An interior run can contain multiple horizontal spaces. Example: `a\u{0020}\u{0020}b`

- **Consequence.** A compact renderer may hide distinctions between values.
- **Configuration.** With text-policy, `label` folds selected space variants, then writes one space for each run that is left (`repeated-spaces` repairs it); `repeated-spaces=reject` refuses the run instead.
- **Reproducer.** Gate-tested
  - [a_<wbr>run_<wbr>refusal_<wbr>is_<wbr>the_<wbr>same_<wbr>beside_<wbr>a_<wbr>later_<wbr>matcher in core_rules.rs](../text-policy/tests/core_rules.rs)
  - [frozen_<wbr>profile_<wbr>boundaries_<wbr>and_<wbr>refusals in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** prose keeps interior spacing for renderers that show it.

### Trailing whitespace

Spaces are present before a break or at field end. Example: `a\u{0020}\u{0020}\nb`

- **Consequence.** An invisible suffix can carry data or alter display. [Sucuri analysis of trailing tabs and spaces](<https://blog.sucuri.net/2021/02/whitespace-steganography-conceals-web-shell-in-php-malware.html>)
- **Configuration.** With text-policy, `prose` repairs `line-end-whitespace` in plain fields whose renderer discards it. Permit `line-end-whitespace` in CommonMark source, where two trailing spaces can make a hard line break.
- **Reproducer.** Gate-tested
  - [line_<wbr>end_<wbr>whitespace_<wbr>matches_<wbr>every_<wbr>hard_<wbr>break_<wbr>and_<wbr>field_<wbr>end in core_rules.rs](../text-policy/tests/core_rules.rs)
  - [frozen_<wbr>profile_<wbr>boundaries_<wbr>and_<wbr>refusals in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Permitted trailing spaces stay in the stored source, where they can carry data. HTML may keep some spacing visible.

### Outer whitespace

A label has padding before or after its visible content. Example: `\u{0020}label\u{0020}`

- **Consequence.** Values can differ even when displayed identically.
- **Configuration.** With text-policy, `label` repairs `outer-whitespace`.
- **Reproducer.** Gate-tested: [frozen_<wbr>profile_<wbr>boundaries_<wbr>and_<wbr>refusals in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Trimming can remove deliberate padding and can leave an empty value.

### Interchangeable space variants

Different space characters can look alike in one renderer. Example: `a\u{2009}b versus a\u{0020}b`

- **Consequence.** The spelling can carry extra data or compare unequal. [TREND’s Unicode space experiment](<https://arxiv.org/html/2502.12710v1>)
- **Configuration.** With text-policy, `prose` keeps the variants in displayed text. Repair `space-variants` for the enumerated variants in labels or in a comparison copy.
- **Reproducer.** Gate-tested: [copy_<wbr>paste_<wbr>repairs_<wbr>are_<wbr>opt_<wbr>in_<wbr>and_<wbr>keep_<wbr>original_<wbr>ranges in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Folding loses some width and line-break distinctions. U+3000 has a separate policy.

### Renderer-dependent collapse

Rendering can collapse spaces, tabs or line breaks. Example: `a\u{0020}\u{0020}b in default HTML flow`

- **Consequence.** Different stored text can display the same way.
- **Configuration.** With text-policy, use `label` for compact single-line labels with the documented whitespace assumptions.
- **Reproducer.** Gate-tested: [frozen_<wbr>profile_<wbr>boundaries_<wbr>and_<wbr>refusals in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** The test checks field behavior and does not measure renderer equivalence or hidden capacity.

### Inappropriate ideographic spaces

A full-width space appears without its required CJK context. Example: `Latin\u{3000}text`

- **Consequence.** A field can retain an unexpected alternate space spelling.
- **Configuration.** With text-policy, `east-asian-text` requires an immediate CJK pack letter or listed punctuation next to U+3000; `prose` and source refuse U+3000 outside CJK context under `ideographic-space` even when Unrestricted, while `label` replaces it with U+0020 and still refuses U+1680, U+2028 and U+2029 under `nonstandard-separators`. A field whose writers type it beside Latin words permits `ideographic-space` alone.
- **Reproducer.** Gate-tested
  - [packs_<wbr>refuse_<wbr>characters_<wbr>outside_<wbr>their_<wbr>spelling_<wbr>and_<wbr>space_<wbr>rules in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [cjk_<wbr>labels_<wbr>accept_<wbr>japanese_<wbr>marks_<wbr>and_<wbr>name_<wbr>spellings in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [multilingual_<wbr>display_<wbr>name_<wbr>and_<wbr>prose_<wbr>corpus in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Japanese indent use is supported in context. Deliberate full-width space in mixed text can be refused.

### Blank-only fields

A field contains only whitespace and blank pattern characters such as Braille Pattern Blank. Example: `\u{2800}`

- **Consequence.** An apparently empty label can pass non-empty display checks.
- **Configuration.** With text-policy, `label` rejects `blank`, non-empty text that only looks blank, after trimming outer whitespace. For a required label add `.limit(Unit::Graphemes, LimitBounds { min: Some(1), max: None })`.
- **Reproducer.** Gate-tested
  - [multilingual_<wbr>display_<wbr>name_<wbr>and_<wbr>prose_<wbr>corpus in field_profiles.rs](../text-policy/tests/field_profiles.rs)
  - [a_<wbr>minimum_<wbr>and_<wbr>a_<wbr>utf16_<wbr>maximum_<wbr>compose_<wbr>and_<wbr>round_<wbr>trip in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** The empty string does not match blank, so a required field needs the minimum.

## Length and boundaries

Comparison candidates include `unicode-segmentation`, ICU4X, `Intl.Segmenter`, and destination reference implementations.

### Counting unit mismatch

Bytes, Unicode scalars, UTF-16 units and graphemes can differ. Example: `\u{1F469}\u{200D}\u{1F52C} → 11, 3, 5, 1`

- **Consequence.** A value accepted by one unit can exceed another limit. [WordPress comment truncation at database byte capacity (CVE-2015-3440)](<https://klikki.fi/wordpress-4-2-core-stored-xss/>)
- **Configuration.** With text-policy, set the limit in the destination’s unit and check the accepted candidate before anything shortens it, such as `utf16=..5` before an HTML `maxlength="5"` field.
- **Reproducer.** Gate-tested
  - [nfc_<wbr>lines_<wbr>and_<wbr>count_<wbr>units in conformance.rs](../text-policy/tests/conformance.rs)
  - [a_<wbr>minimum_<wbr>and_<wbr>a_<wbr>utf16_<wbr>maximum_<wbr>compose_<wbr>and_<wbr>round_<wbr>trip in field_profiles.rs](../text-policy/tests/field_profiles.rs)
- **Limits.** Grapheme counts do not measure display width, and byte limits do not establish storage behavior.

### Weighted destination counts

Recognized entities can count differently from their literal length. Example: `Recognized X URL → weight 23`

- **Consequence.** A local length check can disagree with submission rules.
- **Configuration.** Destination-specific weighted counts and entity parsers are outside text-policy; measure units and enforce caller limits in the adapter.
- **Reproducer.** Unsupported
- **Limits.** Weighted URL and entity counting must be implemented by the host or destination adapter.

### Splitting a cluster

A scalar-safe cutoff can split one grapheme. Example: `Cut between e and \u{0301}`

- **Consequence.** A visible unit changes when text is shortened.
- **Configuration.** Use a grapheme limit (`Unit::Graphemes`) when whole clusters must fit, cut a value only at a cluster boundary in your own code, and recheck the shortened value.
- **Reproducer.** Gate-tested: [counts_<wbr>and_<wbr>limits_<wbr>apply_<wbr>to_<wbr>output_<wbr>and_<wbr>use_<wbr>complete_<wbr>boundaries in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** A generic byte limit stops at scalar boundaries and can split a cluster; use a grapheme limit when whole-cluster boundaries are required.

### Splitting a URL or structured field

A cutoff can bisect a recognized entity or a destination field. Example: `Cut inside an X URL or YouTube tag`

- **Consequence.** The shortened value can parse or count differently.
- **Configuration.** URL-aware and structured-field boundary detection are outside text-policy; apply ordinary unit boundaries and resolve structured field limits in the adapter.
- **Reproducer.** Unsupported
- **Limits.** Structured-field and URL-aware cutoffs require caller or adapter logic outside core.

### Invalidated offsets after repair

Existing byte offsets may shift or become invalid after editing. Example: `Facet for #sky after deleting \u{200B} and normalizing e\u{0301}`

- **Consequence.** A facet can refer to the wrong bytes.
- **Configuration.** text-policy does not move caller ranges. Its repair ledger lists each edit's range in that pass's input and its replacement, in repair order, so the adapter can carry facet offsets through the repairs.
- **Reproducer.** Unsupported
- **Limits.** No gate test maps caller ranges through a ledger.

## Repair integrity

Comparison candidates include `unicode-normalization`, ICU4X, and `unicode-segmentation` for the underlying operations; destination reference implementations for destination-specific ranges.

### Partial-cluster deletion

An edit can match only part of a grapheme. Example: `Leading space with \u{0301} before a`

- **Consequence.** Deletion can strand a mark or change the remaining text.
- **Configuration.** With text-policy, deletion repairs refuse edits that split or alter surrounding grapheme segmentation.
- **Reproducer.** Gate-tested: [repair_<wbr>conflicts_<wbr>preserve_<wbr>boundaries_<wbr>at_<wbr>gaps_<wbr>and_<wbr>field_<wbr>edges in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Applications implementing their own edits need a boundary check.

### Joining formerly separate clusters

Deleting a separator can merge graphemes. Example: `e\u{200B}\u{0301}`

- **Consequence.** A mark can attach to a different base.
- **Configuration.** With text-policy, `paste-debris` repair refuses changes to grapheme segmentation outside the edit.
- **Reproducer.** Gate-tested: [repair_<wbr>conflicts_<wbr>preserve_<wbr>boundaries_<wbr>at_<wbr>gaps_<wbr>and_<wbr>field_<wbr>edges in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Boundary checks do not establish preservation of all rendering behavior.

### Regional-indicator re-pairing

Deletion can let previously separated regional indicators pair. Example: `\u{1F1EB}\u{1F600}\u{1F1EE}`

- **Consequence.** The edit can create a flag or change adjacent pairs.
- **Configuration.** Emoji deletion repair is outside `core` (`emoji` is reject-only).
- **Reproducer.** Unsupported
- **Limits.** Host adapters performing emoji deletion must enforce grapheme-segmentation preservation.

### Changed joiner context

Removing or reordering characters can change which characters surround a joiner. Example: `क\u{0301}\u{094D}\u{200D}ष normalized by non-nfc`

- **Consequence.** A repaired field may gain or lose an allowed joining context.
- **Configuration.** With text-policy, pair `non-nfc` repair with `invisibles` rejection so both the pre-NFC candidate and post-NFC output are checked.
- **Reproducer.** Gate-tested: [nfc_<wbr>can_<wbr>create_<wbr>or_<wbr>remove_<wbr>an_<wbr>invisibles_<wbr>match in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** Early repairs deliberately run before the guard. Use inspection when the original context also matters.

### Newly exposed violations

An edit can make a later rule match. Example: `a\u{0020}\u{200B}\u{0020}b after deleting U+200B`

- **Consequence.** A candidate can violate the field even when individual edits are permitted.
- **Configuration.** With text-policy, `label` deletes U+200B and then writes one space for the newly adjacent spaces under `repeated-spaces`; with `repeated-spaces=reject` the final check refuses them.
- **Reproducer.** Gate-tested: [deleting_<wbr>zero_<wbr>width_<wbr>space_<wbr>exposes_<wbr>a_<wbr>repeated_<wbr>space_<wbr>run in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** The final check enforces the rules selected for the field.

### Inaccurate source spans

Editing shifts the byte positions of later findings. Example: `Two spaces after CRLF → LF`

- **Consequence.** A reviewer can highlight or fix the wrong bytes.
- **Configuration.** With text-policy, use the original input ranges recorded for repairs and rule findings after the edit.
- **Reproducer.** Gate-tested: [multipass_<wbr>repairs_<wbr>and_<wbr>refusals_<wbr>attribute_<wbr>to_<wbr>original_<wbr>input in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** A violation inside text that normalization reordered, or one in more than 16 pieces, is located by a covering range rather than its exact bytes.

## Extraction

Comparison candidates include pdf.js, Poppler, Ghostscript, MuPDF, and other [PDF extractors](../paste/comparisons/text-extraction.md).

### Missing or partial PDF mappings

A font’s ToUnicode map from drawing codes to text is absent or incomplete. Example: `CMEX10 delimiter without a map entry`

- **Consequence.** Extractors can return a different scalar or have no known spelling.
- **Configuration.** The PDF reproduction documents producer-side glyph mappings and extractor fallback for unmapped glyphs. No extractor ships here.
- **Reproducer.** Evidence-only: [No-map and partial-map fixtures](../paste/comparisons/text-extraction.md#extracted-text)
- **Limits.** Package-specific glyph names still need mappings.

### Font codes mistaken for characters

A font drawing code is used as a Unicode value. Example: `Font code 3 for ] becomes \u{0003}`

- **Consequence.** Pasted text can contain a control where the page shows punctuation.
- **Configuration.** With text-policy, reject `controls` at intake. Fix the mapping at the PDF producer or extractor.
- **Reproducer.** Gate-tested
  - [scalar_<wbr>rules_<wbr>report_<wbr>distinct_<wbr>findings in core_rules.rs](../text-policy/tests/core_rules.rs)
  - [PDF fixes and extraction results](../paste/comparisons/text-extraction.md#choose-the-fix)
- **Limits.** The gate checks refusal of controls. It cannot infer the intended glyph from extracted bytes.

### Silent omission

An extractor drops an unmapped glyph. Example: `Missing left parenthesis from font code 0`

- **Consequence.** The copied expression appears complete after losing punctuation.
- **Configuration.** No repository check reconstructs omitted glyphs.
- **Reproducer.** Evidence-only: [Delimiter extraction results](../paste/comparisons/text-extraction.md#extracted-text)
- **Limits.** Compare the output against the document or a mapped fixture.

### Silent substitution

An extractor returns a replacement or placeholder in place of a glyph. Example: `] → \u{FFFD} or (cid:3)`

- **Consequence.** The text can differ from what the reader selected.
- **Configuration.** The PDF comparison documents routing unresolved glyphs to visible U+FFFD. No repository check recovers the glyph.
- **Reproducer.** Evidence-only: [Extractor output by configuration](../paste/comparisons/text-extraction.md#extracted-text)
- **Limits.** A replacement marks an unresolved mapping and leaves the intended character unknown.

## Terminal input

Comparison candidates include [Bash and zsh](../paste/comparisons/shells.md) and the [terminal and multiplexer builds](../paste/comparisons/terminals.md).

### Signals and reassigned characters

The tty can treat a pasted byte as interrupt, quit or suspend. Example: `\x03 with default interrupt, or a reassigned printable byte`

- **Consequence.** An interrupted program can leave paste queued for its successor. [Related incident in Ghostty (CVE-2026-26982)](<https://github.com/ghostty-org/ghostty/security/advisories/GHSA-4jxv-xgrp-5m3r>) (The advisory documents handling of pasted and dropped control characters.)
- **Configuration.** The experimental Zellij filter requires recognized paste framing. With unmarked Ctrl+C into cat, the later line ran in 20/20 attempts per shell.
- **Reproducer.** Evidence-only: [Filtering and reassignment trials](../paste/evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line)
- **Limits.** eliask/zellij checked the tty bindings and refused marked pastes in the tested printable reassignment. Its byte filter alone leaves printable bytes in the paste.

### End of input

A byte at line start can trigger the tty’s EOF action. Example: `EOF byte at the start of a line`

- **Consequence.** A program can exit before it sees the remaining text.
- **Configuration.** The experimental Zellij filter covered the configured EOF byte in the recognized paste trials.
- **Reproducer.** Evidence-only: [Filtering trials](../paste/evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line)
- **Limits.** Application-specific EOF bindings need a separate check.

### Canonical editing

The tty can apply editing before a program reads the line. Example: `Configured erase key inside a line`

- **Consequence.** Queued text or the next keystroke can change.
- **Configuration.** Zellij since #6155, tmux master and TUIOS kept typed text intact when the configured erase character was pasted. Direct input, GNU Screen, dvtm and herdr did not.
- **Reproducer.** Evidence-only: [Canonical editing by route](../paste/evidence/2026-12-14-conformance.md#routes)
- **Limits.** Other tty editing bindings need separate checks.

### Flow control

The tty can act on its start or stop character. Example: `Configured stop key inside a paste`

- **Consequence.** Terminal output can pause during delivery.
- **Configuration.** Zellij since #6155, tmux master and TUIOS passed the configured stop-character probe. Direct input, GNU Screen, dvtm and herdr failed.
- **Reproducer.** Evidence-only: [Flow control by route](../paste/evidence/2026-12-14-conformance.md#routes)
- **Limits.** Application shortcuts can still intercept the same keys.

### Input transformations

A tty or sender can map bytes before delivery. Example: `Input CR mapped to LF`

- **Consequence.** Delivered text can differ from the selected text.
- **Configuration.** The paste conformance suite checks configured CR mappings and UTF-8 preservation. No general byte-preserving transport.
- **Reproducer.** Evidence-only: [Input mapping probes](../paste/evidence/2026-12-14-conformance.md#routes)
- **Limits.** Other forwarders can apply their own mappings.

### Application shortcuts

The editor can interpret pasted bytes as keybindings. Example: `Editor motion key inside unmarked input`

- **Consequence.** The editor can move, edit or submit instead of inserting text.
- **Configuration.** The paste model assigns literal insertion to the receiving editor. Every tested route passed the prompt probe except dvtm, which forwards pastes without markers.
- **Reproducer.** Evidence-only: [Editor probes](../paste/evidence/2026-12-14-conformance.md#routes)
- **Limits.** The result depends on the active editor bindings and terminal input handling.

## Fidelity and display

Comparison candidates include pinned browser rendering fixtures, the [terminal and multiplexer builds](../paste/comparisons/terminals.md), and [Bash and zsh](../paste/comparisons/shells.md).

### Silent mutation

A component changes text without showing the edit. Example: `a\u{200B}b → ab`

- **Consequence.** A saved or pasted value can differ from the selection.
- **Configuration.** With text-policy, opt into `paste-debris` repair and inspect its original-range edit record.
- **Reproducer.** Gate-tested: [copy_<wbr>paste_<wbr>repairs_<wbr>are_<wbr>opt_<wbr>in_<wbr>and_<wbr>keep_<wbr>original_<wbr>ranges in core_rules.rs](../text-policy/tests/core_rules.rs)
- **Limits.** A paste sender can still mutate elsewhere in the route. No end-to-end change disclosure.

### Misleading previews

A preview omits controls or shows another clipboard representation. Example: `A preview omits \u{202E} present in the copied text`

- **Consequence.** A user may approve bytes they never saw. [Webpage copy-event substitution demonstration](<https://github.com/dxa4481/Pastejacking>)
- **Configuration.** Inspect the actual source bytes with `text-inspect --format json --full-source -`.
- **Reproducer.** Gate-tested: [inspect_<wbr>reviews_<wbr>what_<wbr>deserves_<wbr>attention_<wbr>with_<wbr>original_<wbr>ranges in inspector_cli.rs](../text-policy/tests/inspector_cli.rs)
- **Limits.** A confirmation UI must show the exact value it will send.

### Unintended submission

Pasted input can submit a line without a separate user action. Example: `Line ending in an unmarked paste`

- **Consequence.** Text can be executed before the user reviews it.
- **Configuration.** The Bash and zsh guards mitigate some post-interrupt prompt cases. The paste model requires separate submission.
- **Reproducer.** Evidence-only: [Shell guard trial results](../paste/evidence/2026-12-10-default-guard.md#short-pastes-and-two-controls)
- **Limits.** The guards cover specific prompt states.

### Output-side interpretation

A display path interprets text as terminal control data. Example: `\x1B in text displayed by a terminal app`

- **Consequence.** The display can alter terminal state or generate input. [iTerm2 and Mintty terminal-response injection (CVE-2022-45872 and CVE-2022-47583)](<https://dgl.cx/2023/09/ansi-terminal-security>)
- **Configuration.** To show such text on a terminal, pipe it through `text-inspect filter terminal-output`, which writes what a terminal would act on as escaped text. Report on it with the inspector’s escaped JSON detailed output. In the archived display probes, the conformance reader also rendered controls as text.
- **Reproducer.** Gate-tested
  - [a_<wbr>replacement_<wbr>exits_<wbr>1_<wbr>with_<wbr>a_<wbr>summary_<wbr>by_<wbr>kind in filter_cli.rs](../text-policy/tests/filter_cli.rs)
  - [malformed_<wbr>input_<wbr>to_<wbr>inspect_<wbr>keeps_<wbr>the_<wbr>escaped_<wbr>source in inspector_cli.rs](../text-policy/tests/inspector_cli.rs)
  - [Display probes](../paste/evidence/2026-12-14-conformance.md#routes)
- **Limits.** These renderers cover their own output. The host terminal and every other output path need separate checks.

## Gaps

- Pick a pack or unrestricted field profile (`prose` or `label`) for the writing and renderer you support. Packs can refuse legitimate text, such as Navajo spellings and rare Japanese name characters; keep the default unrestricted repertoire for multilingual display names and prose.
- Set input, output and storage caps for untrusted text. Fixed-cap streaming, display width and visual uniqueness are outside the current checks.
- Paste guards and the experimental broker cover particular paths. Recipient binding across forwarders, cancellation and fresh keystrokes need end-to-end checks.
