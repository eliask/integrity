# Parity with PRECIS and UTS #39

PRECIS and UTS #39 judge an identifier's characters one at a time and leave the hard parts of their own domain to each service: look-alike letters, words that mix scripts, and which Unicode version applies. The libraries that implement PRECIS disagree on the same names, because its registered tables stopped at Unicode 6.3 and each library has picked its own version since. `label@1` and `prose@1` stay their own profiles, and text-policy adds no `precis-*` profiles: almost no software is a PRECIS peer to agree with.

PRECIS is practically dead. Its IETF working group closed in 2017, its registered tables have stayed at Unicode 6.3 since, and drafts to move it to Unicode 12, 13 and 14 expired unadopted. XMPP, the protocol that requires it for addresses, still mostly runs stringprep, its predecessor fixed at Unicode 3.2: of the servers and clients surveyed in July 2026, only one client uses PRECIS. text-policy keeps PRECIS's ideas, character classes derived from Unicode properties and preparation kept apart from comparison, and adds what PRECIS leaves out: context, writing systems, one pinned Unicode version in every client, and refusals that name the character and its place. [PRECIS working group](https://datatracker.ietf.org/wg/precis/about/) · [Unicode 14 draft](https://datatracker.ietf.org/doc/html/draft-nemoto-precis-unicode14-00) · [XMPP address survey](https://op-co.de/blog/posts/emoji_xmpp_address/)

## What the standards leave unsolved

- **Look-alike letters are left to each service.** RFC 8264 section 12.5: PRECIS "does nothing to map similar-looking characters together, nor does it prohibit some characters because they look like others"; instead, an application service "SHOULD define a policy" naming the scripts it allows. PRECIS `Nickname` accepted 1,747 FLORES-200 sentences with a letter of another script inside a Latin word, such as Cyrillic U+0450 in `lag U+0450 e`; `label@1` refuses them. [RFC 8264, section 12.5](https://www.rfc-editor.org/rfc/rfc8264.html#section-12.5)
- **The registered tables stopped at Unicode 6.3.** The IANA "PRECIS Derived Property Value" registry is "based on Unicode 6.3.0" and was last updated on 2017-10-06. RFC 8264 section 13.5 says the normalization questions raised with Unicode 7.0 "have yet to be settled". So each library picks its own version: 6.3.0, about 12 to 13, 15.0.0, 17.0.0, whatever the host has, or three at once inside one Rust crate. Agreement between implementations, the reason PRECIS exists, does not hold: `precis-core` classifies 73,006 code points differently from Unicode 18.0. [IANA registry](https://www.iana.org/assignments/precis-tables/precis-tables.xhtml) · [RFC 8264, section 13.5](https://www.rfc-editor.org/rfc/rfc8264.html#section-13.5)
- **The libraries have bugs in the algorithm itself.** Go applies the bidi rule to left-to-right names and refuses 42 of the 1,657 test names, such as Chinese, Korean and Telugu names that start with a digit or a bracket. Go and Rust lowercase a final Greek sigma wrongly. The Rust crates refuse Bengali U+09DF and Hangul jamo that normalization makes valid. A JavaScript library crashes on ordinary Hebrew. Python's `precis-i18n` differs only by its Unicode version, but its profile named `Nickname` lowercases, which RFC 8266 enforcement does not. [Root causes](#root-causes-of-non-version-precis-bugs)
- **A refusal often cannot say what to fix.** Go returns an error with no character or position; Rust names only the first refused character.
- **The character classes come from domain names.** PRECIS inherits IDNA2008's exceptions and context rules (RFC 5892), written for DNS labels. `Nickname` refuses Arabic tatweel U+0640 (1,089 FLORES-200 sentences), the Greek ano teleia, which normalizes to U+00B7 (159), ZWNJ after a right-joining Arabic letter (78), Bengali ra-phala ZWJ (12) and every emoji ZWJ sequence among the repository values (20 of 20).
- **`Nickname` rewrites what was written.** Its NFKC turns `35 U+2070 W.` into `350 W.`; `label@1` refuses the 205 such sentences instead of changing a number.
- **UTS #39 restriction levels judge whole strings.** A space or punctuation mark makes a string `Unrestricted`, as 97.4% of FLORES-200 sentences are, so the levels mean something only for single-token identifiers. UTS #39 itself is current: Unicode publishes its data with every version, 18.0.0 here.

PRECIS gets the foundation right: character classes derived from Unicode properties rather than a hand list, and preparation, enforcement and comparison kept apart. One of its stricter rules also has a reason: a ZWNJ after a right-joining Arabic letter changes no shape, so two names that differ only by it look the same. `label@1` keeps it because Persian writes plurals and suffixes with it; [Residual choices](../../residual-choices.md) measures what can be hidden there.

## Recommendations at a glance

A profile named `precis-*` would have to conform exactly to RFC 8264, 8265 and 8266, so text-policy adds none while PRECIS has practically no deployments. An adapted profile gets its own name, cites its base, and lists every delta with its measured benefit.

| Mechanism | Recommendation | Base / note |
| --- | --- | --- |
| `IdentifierClass` | Leave to profile (or native internal) | RFC 8264 §4.2; 519 spans vs `text-policy` |
| `FreeformClass` | Leave to profile (or native internal) | RFC 8264 §4.3; 23 spans + CONTEXTJ/O |
| `UsernameCaseMapped` | Leave: practically no peers | RFC 8265 §3.3 |
| `UsernameCasePreserved` | Leave: practically no peers | RFC 8265 §3.4 |
| `OpaqueString` | Leave: practically no peers | RFC 8265 §4.2 |
| `Nickname` | Leave: practically no peers | RFC 8266 §2.1 |
| `label@1` | Keep distinct from `Nickname` | Beats `Nickname` on display text |
| `prose@1` | Keep distinct from `FreeformClass` | Keeps prose marks, breaks, emoji ZWJ |
| UTS #39 restriction levels | Identifier-field rule (opt-in) | Too strict for prose and labels |
| UTS #39 `internalSkeleton` | Feature-gated plain function | 6,712 entries; ~73 KB naive table |
| UTS #39 `bidiSkeleton` | Leave to external libraries | Requires full UAX #9 bidi layout |
| Collision detection | Keep with the namespace | Needs stored name set |

## Rerun the measurements

The test-only evaluators and differential harnesses live in [text-policy/tools/standards](../../../tools/standards/). Running them requires a repository checkout and the built C shared library (`libtext_policy_ffi.so`); packaged documentation does not ship the tools directory.

```sh
cargo build --release --locked -p text-policy-ffi
uv run --offline --no-project python -I text-policy/tools/standards/fetch.py
uv run --offline --no-project python -I text-policy/tools/standards/test_evaluators.py
uv run --offline --no-project python -I text-policy/tools/standards/expressibility.py \
  --lib target/release/libtext_policy_ffi.so \
  --binding text-policy-ffi/bindings/python \
  --out target/standards/expressibility.json
uv run --offline --no-project python -I text-policy/tools/standards/parity.py \
  --lib target/release/libtext_policy_ffi.so \
  --binding text-policy-ffi/bindings/python \
  --out target/standards/parity.json
```

`oracle_diff.py` takes optional `--go-driver`, `--rust-driver`, `--py-driver`, `--py-exe` and `--js-driver` flags for external library comparison binaries. All measurements in this page use `edition = u18.0.0-e18.0-cldr49-r1`, Python 3.12.3, Node 18.19.1, Go 1.27.5, and Rust 1.95.0, evaluated on 2026-12-25.

## Survey of ordinary mechanisms

No language surveyed provides a single, actively maintained, Unicode-18.0.0-pinned library covering both PRECIS (RFC 8264/8265/8266) and UTS #39 without version skew or behavioral bugs.

| Package | Lang | Standard | Version | Unicode | Status |
| --- | --- | --- | --- | --- | --- |
| `golang.org/x/text/secure/precis` | Go | PRECIS | v0.45.0 | 15.0 / 17.0 | Active |
| `go.mau.fi/util/confusable` | Go | UTS #39 skel | v0.12.0 | 17.0.0 | Active |
| `precis-i18n` | Python | PRECIS | 1.1.3 | Host | Active |
| `confusable-homoglyphs` | Python | Mixed/conf | 3.3.1 | Older | Stale |
| `PyICU` | Python | ICU / UTS #39 | 2.17 | Host ICU | Active |
| `precis-core` | Rust | PRECIS base | 0.2.0 | 6.3.0 | Active |
| `precis-profiles` | Rust | PRECIS prof | 0.2.0 | 17.0 / 6.3 / 18.0 | Active |
| `unicode-security` | Rust | UTS #39 | 0.1.3 | 18.0.0 | Active |
| `precis-wasm` | JS | PRECIS | 0.1.0 | 6.3.0 | Active |
| `@tynor/precis` | JS | PRECIS | 0.4.0 | ~12–13 | Stale |
| `precis-js` | JS | RFC 7564 | 0.1.5 | Older | Abandoned |
| `unicode-spoof-checker` | JS | UTS #39 | 1.2.0 | 18.0.0 | Active |
| `unconfusables` | JS | UTS #39 | 0.1.2 | 18.0.0 | Active |
| `namespace-guard` | JS | Font conf | 0.23.0 | Custom | Active |

Details per package:

- **Go `golang.org/x/text/secure/precis` v0.45.0** (tagged 2026-12-09, [pkg.go.dev](https://pkg.go.dev/golang.org/x/text/secure/precis)): covers `IdentifierClass`, `FreeformClass`, `UsernameCaseMapped`, `UsernameCasePreserved`, `OpaqueString` and `Nickname`. Ships both `tables15.0.0.go` (`//go:build !go1.27`) and `tables17.0.0.go` (`//go:build go1.27`), so the same module version changes Unicode data depending on the Go compiler. Refusals return sentinel errors (`errDisallowedRune`, `errContext`, `errEmptyString`, `bidirule.ErrInvalid`) with no code point or byte offset.
- **Go `go.mau.fi/util/confusable` v0.12.0** (tagged 2026-12-16, [pkg.go.dev](https://pkg.go.dev/go.mau.fi/util/confusable)): covers `Skeleton` and `Confusable` only (no restriction levels, no identifier status). Pins `unicodeurls.UnicodeVersion = "17.0.0"`. Its `Skeleton` skips `!unicode.IsGraphic(r) && r != 0xfffd` instead of only `Default_Ignorable_Code_Point`. Returns strings/booleans.
- **Python `precis-i18n` 1.1.3** (2026-12-13, [byllyfish/precis_i18n](https://github.com/byllyfish/precis_i18n)): covers both base classes, `UsernameCaseMapped`, `UsernameCasePreserved`, `OpaqueString`, `NicknameCasePreserved`, `NicknameCaseMapped` and `Nickname` (which aliases `NicknameCaseMapped`, lowercasing on enforce). Pins no Unicode version: it reads the host interpreter's `unicodedata` (15.0.0 on Python 3.12.3 here). Refusals raise `UnicodeEncodeError` naming the first offending character, offset and rule (`DISALLOWED/unassigned`, `bidi_rule`, `empty`, etc.).
- **Python `confusable-homoglyphs` 3.3.1** (2024-01-30, [vhf/confusable_homoglyphs](https://github.com/vhf/confusable_homoglyphs)): checks mixed scripts and confusable lookups from a bundled JSON snapshot lacking Unicode 11–16 probes (`U+1F99C`, `U+1FA70`, `U+1DF25`, `U+1C89`, `U+1C8A`). No skeleton or restriction levels.
- **Python `PyICU` 2.17** (2026-10-23, [PyICU](https://gitlab.pyicu.org/main/pyicu)): wraps the system C/C++ ICU library (`SpoofChecker` implements UTS #39); its Unicode version depends on the host OS `libicu`.
- **Rust `precis-core` 0.2.0** (2026-09-08, [sancane/precis](https://github.com/sancane/precis)): covers `IdentifierClass` and `FreeformClass`. Explicitly pins `UNICODE_VERSION = (6, 3, 0)` to match the [IANA PRECIS registry](https://www.iana.org/assignments/precis-tables/precis-tables.xhtml), which remains at 6.3.0. Refusals return `Error::BadCodepoint(CodepointInfo { cp, position, property })` (first only) or `Error::Invalid`.
- **Rust `precis-profiles` 0.2.0** (2026-09-15, [sancane/precis](https://github.com/sancane/precis)): covers `UsernameCaseMapped`, `UsernameCasePreserved`, `OpaqueString` and `Nickname`. Its `build.rs` sets `UNICODE_VERSION = "17.0.0"`, its resolved `unicode-normalization` 0.1.26 uses Unicode 18.0.0, and every profile delegates `self.0.allows(&s)` to `precis-core` 0.2.0 at Unicode 6.3.0 — three Unicode versions inside one crate.
- **Rust `unicode-security` 0.1.3** (2026-11-02, [unicode-rs/unicode-security](https://github.com/unicode-rs/unicode-security)): covers UTS #39 `GeneralSecurityProfile`, `RestrictionLevelDetection` and `confusable_detection::skeleton` (`internalSkeleton`, without UAX #9). Pins `UNICODE_VERSION = (18, 0, 0)` and uses `unicode-script` 0.5.9 (18.0.0) and `unicode-normalization` 0.1.26 (18.0.0). Returns booleans, enum values and iterators.
- **Rust ICU4X (`icu_properties` 2.4.0)** (2026-10-22, [unicode-org/icu4x](https://github.com/unicode-org/icu4x)): provides normalization and IDNA/UTS #46, but does not implement PRECIS or UTS #39.
- **JS `precis-wasm` 0.1.0** (2026-02-11, [sancane/precis](https://github.com/sancane/precis)): WASM bindings to an earlier `sancane/precis` build (303 KB `.wasm`). Rejects Unicode 9.0.0 characters (`U+08B6`, `U+1C80`) as `Unassigned`, matching `precis-core` 6.3.0. Throws string `Error` messages.
- **JS `@tynor/precis` 0.4.0** (2021-07-12): covers `UsernameCaseMapped`, `UsernameCasePreserved` and `OpaqueString` only (omits `Nickname`). Accepts Unicode 11 (`U+10D00`) and rejects Unicode 14 (`U+1DF00`). Throws `InvalidCodepointError`, `BidiError` or `EmptyStringError` with index.
- **JS `precis-js` 0.1.5** (2015-12-07, [eloquent/precis-js](https://github.com/eloquent/precis-js)): implements superseded RFC 7564, not RFC 8264. Unmaintained for eleven years.
- **JS `unicode-spoof-checker` 1.2.0** (2026-11-27, [avivkeller/unicode-packages](https://github.com/avivkeller/unicode-packages)): covers UTS #39 18.0.0 `bidiSkeleton` (defaults to `direction: "ltr"`), `getRestrictionLevel`, `isMixedScript` and `isAllowedInIdentifier`.
- **JS `unconfusables` 0.1.2** (2026-10-12, [bysages/typography](https://github.com/bysages/typography)): covers UTS #39 18.0.0 `internalSkeleton` and confusable/script helpers.
- **JS `namespace-guard` 0.23.0** (2026-09-26, [paultendo/namespace-guard](https://github.com/paultendo/namespace-guard)): uses font-measured cross-script pairs (`confusable-vision`) rather than strict UTS #39 tables.

## Implementation differential

`oracle_diff.py` ran the same 1,657 deterministic inputs through the UCD 18.0.0 reference evaluator (`precis.py`, `uts39.py`) and every installed library: 512 single-word usernames and 499 multi-word nicknames sampled across all 29 FLORES-200 `dev` scripts, 406 identifier-like tokens extracted from `/corpora/repo-corpus/clones/`, and 240 adversarial and Unicode-version boundary cases.

### PRECIS disagreements against UCD 18.0.0 reference (n = 1,657)

Cells show `total (accept/reject, output)`.

| Profile | Go v0.45 | Rust 0.2.0 | Py 1.1.3 | JS wasm | JS tynor |
| --- | ---: | ---: | ---: | ---: | ---: |
| `UsernameCaseMapped` | 46 (44, 2) | 69 (67, 2) | 17 (17, 0) | 69 (67, 2) | 46 (46, 0) |
| `UsernameCasePreserved` | 44 (44, 0) | 65 (65, 0) | 17 (17, 0) | 65 (65, 0) | 44 (44, 0) |
| `OpaqueString` | 1 (1, 0) | 61 (61, 0) | 19 (19, 0) | 61 (61, 0) | 35 (35, 0) |
| `Nickname` (enforced) | 1 (1, 0) | 61 (61, 0) | 19 (19, 0) | 61 (61, 0) | n/a |

`precis-i18n`'s default alias `get_profile("Nickname")` maps to `NicknameCaseMapped`, which lowercases during enforcement and produced 266 total diffs (247 output, 19 unassigned) against `ucd18-ref` and 265 against Go. The `Py 1.1.3` row above uses `NicknameCasePreserved`, which matches RFC 8266 §2.1 enforcement. Rust `precis-profiles` 0.2.0 and JS `precis-wasm` 0.1.0 agreed with each other on 1,657/1,657 inputs across all four profiles.

Across all 1,112,064 non-surrogate Unicode scalars:

- **`precis-i18n` 1.1.3 (host Unicode 15.0.0) vs UCD 18.0.0:** 23,622 differing scalars — 22,209 `PVALID -> UNASSIGNED` (e.g. `U+05C8`, `U+05C9`, `U+088F`) and 1,413 `FREE_PVAL -> UNASSIGNED` (e.g. `U+0558`, `U+058B`, `U+058C`).
- **`precis-core` 0.2.0 (Unicode 6.3.0) vs UCD 18.0.0:** 73,006 differing scalars — 58,185 `PVALID -> Unassigned` (e.g. `U+037F`, `U+0528`, `U+0529`), 10,320 `FREE_PVAL -> SpecClassPval` (naming difference), 4,475 `FREE_PVAL -> Unassigned` (e.g. `U+0558`, `U+058B`, `U+058C`), and 26 `DISALLOWED -> Unassigned` (e.g. `U+0605`, `U+0890`, `U+0891`).

### Root causes of non-version PRECIS bugs

Every non-version disagreement traces to a verified bug in the external library:

- **Go `golang.org/x/text/secure/precis` v0.45.0 — pure-LTR Bidi Rule (42 diffs):** RFC 8265 §3.3.1(5) and §3.4.1(5) apply RFC 5893 only to strings containing RTL characters (`R`, `AL`, `AN`). Go attaches `BidiRule` unconditionally, rejecting pure-LTR inputs such as `U+FF09 U+5728 U+6BD4 U+8D5B U+4E2D U+628A` (`flores_user_Hans_00`), `11 U+C6D4` (`flores_user_Hang_05`) and `3 U+0C28` (`flores_user_Telu_17`).
- **Go `golang.org/x/text/secure/precis` v0.45.0 — empty string (1 diff):** accepts `""` in username profiles, violating RFC 8265 §3.3. Go's own `enforce_test.go` leaves that test case commented out with a `TODO`.
- **Go & Rust `precis-profiles` — missing `Final_Sigma` (2 diffs each):** both map `U+039F U+0394 U+03A5 U+03A3 U+03A3 U+0395 U+03A5 U+03A3` to ending `U+03C3` instead of `U+03C2`, and `U+0391 U+03A3 U+0301` to `U+03B1 U+03C3 U+0301` instead of `U+03B1 U+03C2 U+0301`, omitting `SpecialCasing.txt`'s `Final_Sigma` condition from Unicode `toLowerCase()`. Python `precis-i18n` and `@tynor/precis` produce `U+03C2`.
- **Rust `precis-profiles` 0.2.0 & `precis-wasm` 0.1.0 — canonical composition exclusions (12–14 diffs):** reject `U+09DF` (`flores_user_Beng_03`) and `U+0A36` (`flores_user_Guru_17`) as `SpecClassDis` even though NFC decomposes them to `U+09AF U+09BC` and `U+0A38 U+0A3C` (`PVALID`).
- **Rust `precis-profiles` 0.2.0 & `precis-wasm` 0.1.0 — Hangul Jamo before NFC (2 diffs):** reject `U+1100 U+1161` and `U+1100 U+1161 U+11A8` as `OldHangulJamo` (`Disallowed`) even though NFC composes them to `U+AC00` and `U+AC01`.
- **Rust `precis-profiles` 0.2.0 & `precis-wasm` 0.1.0 — Persian CONTEXTJ (1 diff):** return `invalid label` on `U+0628 U+064E U+200C U+064E U+0627` (`D + T + ZWNJ + T + R`), which RFC 5892 A.1 explicitly permits.
- **JS `@tynor/precis` 0.4.0 — crash and empty string:** throws `TypeError: Cannot read properties of undefined (reading 'length')` on ordinary Hebrew `U+05D0 U+05B8` (`adv_bidi_rtl_mark_nsm`), and accepts `""` in `OpaqueString`.
- **Python `precis-i18n` 1.1.3:** zero algorithmic diffs against `ucd18-ref` across all four profiles when using `NicknameCasePreserved`; all 17–19 diffs are strictly Unicode 15.0.0 vs 18.0.0 unassigned scalars.

### UTS #39 disagreements against UCD 18.0.0 reference (n = 1,657)

| Library | Unicode | ID Allowed | Restrict Level | Skeleton |
| --- | --- | ---: | ---: | ---: |
| `unicode-security` 0.1.3 | 18.0.0 | 0 | 15 | 0 |
| `unconfusables` 0.1.2 | 18.0.0 | n/a | n/a | 0 |
| `unicode-spoof-checker` 1.2.0 | 18.0.0 | 0 | 4 | 91 (LTR), 293 (RTL) |
| `go.mau.fi/util/confusable` v0.12.0 | 17.0.0 | n/a | n/a | 258 |

- **`unicode-security` 0.1.3 `RestrictionLevel` (15 diffs):** two distinct bugs. First, it checks `IdentifierStatus` on pre-NFC scalars, returning `Unrestricted` on `Kk U+212A` (`repo_go_0009`, NFC is ASCII `KkK`) and `U+09DF` (`flores_user_Beng_03`). Second, it tests `exclude_latin_set.base.len() == 1` instead of whether the intersection *contains* a Recommended script other than Cyrillic or Greek (UTS #39 rev 34 §5.2), misclassifying `foo U+096C U+096A` (`repo_go_0013`) as `MinimallyRestrictive` instead of `Moderately Restrictive`.
- **`unicode-spoof-checker` 1.2.0 `getRestrictionLevel` (4 diffs):** returns `single-script` on `iPhone U+7528` (`adv_mixed_latin_han`) and `a U+30FB b` (`adv_ctxo_katakana_dot_latin`) instead of `highly-restrictive`, and on `L U+01E3 dend` (`repo_mediawiki_0199`) instead of `unrestricted`. Its skeleton diffs (91 LTR, 293 RTL) reflect UTS #39 rev 34 `bidiSkeleton`, which reorders and mirrors via UAX #9 before calling `internalSkeleton`.
- **`go.mau.fi/util/confusable` v0.12.0 (258 diffs):** reflects Unicode 17.0.0 vs 18.0.0 `confusables.txt` changes (for example `%` mapping `U+00B0` vs `U+00BA` in `flores_nick_Arab_01`, and Armenian `U+0575` mapping `j` vs `U+0237` in `flores_user_Armn_05`), plus its non-standard stripping of `!unicode.IsGraphic(r) && r != 0xfffd`.

## Exact conformance and `text-policy` expressibility

The standalone evaluators in `text-policy/tools/standards/` pass:

- **20,171 / 20,171** lines of Unicode 18.0.0 `NormalizationTest.txt` (NFC, NFD, NFKC, NFKD invariants) without calling Python's built-in `unicodedata`.
- **52 / 52** RFC 8265 and RFC 8266 examples (including `Final_Sigma`, width mapping, `U+00A8` -> `U+0308` idempotence in `Nickname`, pure-LTR digit usernames).
- **22 / 22** RFC 5892 CONTEXTJ/CONTEXTO, RFC 5893 Bidi, and noncharacter (`DISALLOWED`) cases.
- **13 / 13** UTS #39 restriction-level and `internalSkeleton` examples.
- **151 / 151** Go `golang.org/x/text/secure/precis/enforce_test.go` vectors (excluding the `UsernameCaseMappedRestricted` custom predicate block).

### Scalar-set expressibility over all 1,112,064 Unicode 18.0.0 scalars

`expressibility.py` compares each PRECIS class and UTS #39's `IdentifierStatus` against the closest `text-policy` rule set (`any` repertoire, zero repairs) using `libtext_policy_ffi.so`:

| Construct | Allowed | Spans | `tp` allows / std denies | Spans | `tp` denies / std allows |
| --- | ---: | ---: | ---: | ---: | ---: |
| `FreeformClass` (vs 11 rules) | 171,979 | 752 | 403 | 23 | 3 |
| `IdentifierClass` (vs 16 rules) | 157,184 | 751 | 11,523 | 519 | 2 |
| `FreeformClass` (vs `label@1`) | 171,979 | 752 | 414 | 29 | 4,567 |
| `FreeformClass` (vs `source@1`) | 171,979 | 752 | 137,874 | 28 | 6 |
| UTS #39 `Allowed` (vs 11 rules) | 33,792 | 1,613 | 138,587 | n/a | 0 |

The adopted REPERTOIRE explicit scalar addition mechanism (`+ uXXXX..uYYYY`, capped at 64 spans) **cannot** express `FreeformClass` (752 spans), `IdentifierClass` (751 spans, or 519 exclusion spans), or UTS #39 `IdentifierStatus` (1,613 spans). Even if the cap were lifted, scalar membership alone cannot express PRECIS.

Every missing mechanism relative to current `master`:

- **`FreeformClass`:** `OldHangulJamo` (355 scalars in 4 spans; 357 total `L/V/T` in `HangulSyllableType.txt`), `Prepended_Concatenation_Mark` (`Cf`, 13 scalars `U+0600..U+0605`, `U+06DD`, etc. that `invisibles@1` intentionally exempts as visible), RFC 5892 Table F `DISALLOWED` (10 scalars: `U+0640`, `U+07FA`, `U+302E..U+302F`, `U+3031..U+3035`, `U+303B`), RFC 5892 `CONTEXTO` (25 scalars), RFC 5892 `CONTEXTJ` (replacing `invisibles@1`'s broader exemptions), and permitting `U+1680`, `U+3000`, `U+FFFC` (plus `U+2800` and `U+1D159` when alone, which `blank@1` refuses).
- **`IdentifierClass`:** everything above plus rejecting `Symbols` (6,539), `HasCompat` (2,549 not already caught by rules; 5,033 total), `OtherLetterDigits` (1,315), `Punctuation` (717), and `Spaces` (`Zs`). Note `U+13441..U+13442` are Egyptian Hieroglyph blank fillers (`Lo`) that `blank@1` refuses alone but `IdentifierClass` allows.
- **`OpaqueString`:** `FreeformClass` plus unconditional `Zs` -> `U+0020` repair (all 17 `Zs` scalars including `U+1680` and `U+3000`), NFC repair, and non-empty check (spaces-only passes).
- **`Nickname`:** `FreeformClass` plus unconditional `Zs` -> `U+0020`, strip outer `U+0020`, collapse repeated `U+0020`, **NFKC** admission repair (not just NFC), idempotence loop, and non-empty check.
- **`UsernameCasePreserved`:** `IdentifierClass` plus `<wide>`/`<narrow>` width-mapping admission repair (226 entries in 8 spans), NFC repair, RFC 5893 Bidi Rule (when `has_rtl`), idempotence check, and non-empty check.
- **`UsernameCaseMapped`:** `UsernameCasePreserved` plus Unicode `toLowerCase()` admission repair (1,508 entries plus `SpecialCasing.txt` `Final_Sigma`).

Estimated pinned-data table sizes (Unicode 18.0.0):

- `width_map` (`<wide>`/`<narrow>`): 226 entries (8 spans).
- `OldHangulJamo` (`L`/`V`/`T`): 357 scalars (4 spans).
- `to_lowercase` (`UnicodeData` + `SpecialCasing`): 1,508 entries.
- `confusables.txt` (UTS #39 `internalSkeleton`): 6,712 entries (2,459 multi-char targets, 19,767 UTF-8 target bytes, ~73,463 B naive uncompressed).

## Parity with `label@1`, `prose@1` and mixed-script review

`parity.py` ran `label@1:any`, `prose@1:any`, `source@1:any` and `review` alongside PRECIS `Nickname`, PRECIS `FreeformClass` and UTS #39 across three corpora: FLORES-200 `dev` (204 varieties, 203,388 sentences), a deterministic sample of 1,769 values extracted from `/corpora/repo-corpus/clones/`, and all 409 valid-UTF-8 cases in `text-policy/tools/battery/cases.json` (193 samples, 155 names, 63 Japanese items).

### FLORES-200 `dev` (n = 203,388): `label@1` vs PRECIS `Nickname`

- **Agree accept:** 196,969 (96.84%). **Agree refuse:** 288 (0.14%).
- **`Nickname` accepts, `label@1` refuses (`repeated-spaces@1`, 2,725):** e.g. `acm_Arab/0002` (double space). Intentional policy choice: `label@1` refuses rather than silently collapsing spaces; `Nickname` collapses them.
- **`Nickname` accepts, `label@1` refuses (`mixed-script-words@1`, 1,747):** e.g. `ace_Latn/0369` (`lag U+0450 e`, Cyrillic letter inside a Latin word). **`label@1` is right**; `Nickname` misses cross-script lookalike corruption.
- **`Nickname` accepts, `label@1` refuses (`styled-alphanumerics@1`, 205):** e.g. `knc_Latn/0045` (`35 U+2070 W.`, superscript zero typo). **`label@1` is right**; `Nickname` applies NFKC and silently rewrites `35 U+2070` to `350`.
- **`Nickname` accepts, `label@1` refuses (`detached-marks@1`, 68):** e.g. `aeb_Arab/0111` (`U+0020 U+0652`, Arabic sukun after a space). **`label@1` is right** for clean labels.
- **`label@1` accepts, `Nickname` refuses (`derived-disallowed`, 1,089):** e.g. `ace_Arab/0104` (`U+0640` Arabic tatweel). **`label@1` is right** for ordinary display text; RFC 5892 Table F bans tatweel for IDNA.
- **`label@1` accepts, `Nickname` refuses (`contexto-middle-dot`, 159):** e.g. `ell_Grek/0856` (Greek ano teleia `U+00B7` after `U+03C2`). **`label@1` is right**; RFC 5892 CONTEXTO A.3 allows `U+00B7` only in Catalan `l U+00B7 l`.
- **`label@1` accepts, `Nickname` refuses (`contextj-zwnj`, 78):** e.g. `ace_Arab/0154` (`U+0631 U+200C U+0633`, ZWNJ after right-joining REH). **`label@1` is right** for Arabic-script orthography.
- **`label@1` accepts, `Nickname` refuses (`contexto-mixed-arabic-digits`, 48):** e.g. `ace_Arab/0007` (`U+0664 U+06F9` in one sentence). A genuine ambiguity: RFC 5892 A.8/A.9 forbids mixing both digit sets, which catches spoofed numbers; `label@1` permits mixed digit styles.
- **`label@1` accepts, `Nickname` refuses (`contextj-zwj`, 12):** e.g. `ben_Beng/0807` (Bengali pre-virama ra-phala ZWJ, TUS 18.0 §12.2). **`label@1` is right**; RFC 5892 A.2 omits pre-virama ZWJ.

### FLORES-200 `dev` (n = 203,388): `prose@1` vs PRECIS `FreeformClass`

- **Agree accept:** 201,626 (99.13%). **Agree refuse:** 205 (0.10%).
- **`prose@1` only (1,469):** `derived-disallowed` (1,160, mostly `U+0640` tatweel and direction marks), `contexto-middle-dot` (159), `contextj-zwnj` (85), `contexto-mixed-arabic-digits` (51), `contextj-zwj` (14). **`prose@1` is right** on prose punctuation, tatweel, Bengali ra-phala and Marathi `U+0905 U+200D U+0945`.
- **`FreeformClass` only (88):** `detached-marks@1` (76, e.g. `acm_Arab/0360`), `nonstandard-separators@1` (12, e.g. `hrv_Latn/0016` with stray `U+3000` in Croatian text). **`prose@1` is right**.

### Repository-corpus values (n = 1,769) and battery (n = 409)

- **Repository values (`label@1` vs `Nickname`):** 1,531 agree accept, 206 agree refuse. `label@1` accepts **20/20** emoji ZWJ sequences (`cldr_0038`, `U+1FAF1 U+1F3FB U+200D U+1FAF2 U+1F3FC`) that `Nickname` and `FreeformClass` reject (`contextj-zwj`). `Nickname` accepts 9 `mixed-script-words@1` values and 3 `repeated-spaces@1` values that `label@1` refuses.
- **Repository values (`prose@1` vs `FreeformClass`):** 1,543 agree accept. `prose@1` accepts 206 multi-line `.po` entries containing `U+000A` that `FreeformClass` rejects as `Cc`, plus the 20 emoji ZWJ sequences.
- **Battery (`label@1` vs `Nickname`, n = 409):** 166 agree accept, 151 agree refuse. `label@1` accepts 53 cases `Nickname` refuses as `derived-disallowed` (including `cyr_apple.txt` whose trailing `U+000A` `label@1` trims before checking, whereas `Nickname` strips only `U+0020`), 8 emoji ZWJ cases (`zwj_emoji.txt`), 7 Persian ZWNJ cases (`persian_zwnj.txt`) and 1 empty string (`planted/empty.md`). `Nickname` accepts 17 `mixed-script-words@1` attacks (`greek_omega_web.txt`), 2 `styled-alphanumerics@1` (`U+1D400 nn`), 1 `blank@1` (`U+2800`), 1 `blank-substitutes@1` (`a U+2800 b`), 1 `object-replacements@1` (`a U+FFFC b`) and 1 `repeated-spaces@1`.

### Mixed-script check vs UTS #39 restriction levels

On all 409 battery cases and 1,769 repository values, `label@1`'s `mixed-script-words@1` and `review`'s `mixed-script-word` agreed closely (differing on 1 repo value refused earlier by another rule). Against UTS #39 `RestrictionLevel`:

- **Why `RestrictionLevel` is unsuitable for prose and labels:** 198,170 of 203,388 FLORES-200 `dev` sentences and 873 of 1,769 repository values fail UTS #39 `IdentifierStatus=Allowed` (usually because of `U+0020` space or punctuation), collapsing them to `Unrestricted`.
- **Where both apply (identifier-like tokens):** `mixed-script-words@1` is stricter than UTS #39 `Moderately Restrictive`. It refuses Latin+Devanagari (`Rahul U+0930 U+093E U+0939 U+0941 U+0932`, 9 battery cases) and Latin+Arabic (`azb_Arab/0121`, 4 FLORES cases, 4 `u39_only`), both rated `Moderately Restrictive` by UTS #39, while passing the same `Highly Restrictive` mixes (`T U+30B7 U+30E3 U+30C4`, `iPhone U+7528`, `K U+D31D`, 5 battery cases) and single-script words (40 battery, 61 repo).

## RFC 5892 CONTEXTJ and joiner contexts

Exact per-occurrence comparison across all **4,870** `U+200C` (ZWNJ) and `U+200D` (ZWJ) occurrences in FLORES-200 `dev` (203,388 sentences), checked against `source@1` and `prose@1` repair spans:

| Context | Count | CONTEXTJ | `source@1` | `prose@1` |
| --- | ---: | --- | --- | --- |
| `D/L + ZWNJ + R/D` (`ace_Arab/0001`) | 1,777 | Allow | Pass | Keep |
| `virama + ZWJ + non-boundary` (`hin_Deva/0053`) | 1,465 | Allow | Pass | Keep |
| `virama + ZWNJ + letter` (`asm_Beng/0046`) | 851 | Allow | Pass | Keep |
| `virama + ZWNJ + letter` (other refuse) | 63 | Allow | Pass | Refuse other |
| `virama + ZWNJ + boundary` (`kan_Knda/0001`) | 179 | Allow | Refuse | Delete |
| `virama + ZWNJ + boundary` (other refuse) | 4 | Allow | Refuse | Refuse other |
| `virama + ZWJ + boundary` (`kan_Knda/0173`) | 119 | Allow | Pass | Keep |
| `virama + ZWJ + ZWNJ` (`kan_Knda/0059`) | 56 | Allow | Refuse | Refuse inv |
| `virama + ZWNJ + ZWJ` (`kan_Knda/0130`) | 1 | Allow | Refuse | Refuse inv |
| `R/U + ZWNJ + letter` (`ace_Arab/0154`) | 12 | Deny | Pass | Keep |
| `U+0905 + ZWJ + U+0945` (`mar_Deva/0024`) | 11 | Deny | Pass | Keep |
| `letter + ZWJ + virama` (`ben_Beng/0807`) | 3 | Deny | Pass | Keep |
| Word-initial Arabic ZWJ (`pbt_Arab/0531`) | 1 | Deny | Pass | Keep |
| `ZWJ + ZWNJ` (`deu_Latn/0666`) | 59 | Deny | Refuse | Refuse inv |
| `chillu + ZWNJ` (`mal_Mlym/0011`) | 40 | Deny | Refuse | Refuse inv |
| `Ol Chiki + ZWNJ` (`sat_Olck/0046`) | 24 | Deny | Refuse | Refuse inv |

RFC 5892 A.1/A.2 omits any following-character check after a virama (`Canonical_Combining_Class=9`). It therefore accepts 183 word-final virama + ZWNJ occurrences, 56 Kannada virama + ZWJ + ZWNJ occurrences and 1 virama + ZWNJ + ZWJ occurrence purely by omission. Conversely, A.1 rejects 12 real Arabic-script ZWNJs after right-joining letters, and A.2 rejects 11 Marathi `U+0905 U+200D U+0945`, 3 Bengali pre-virama ZWJs, 1 Pashto word-initial ZWJ, and 20/20 emoji ZWJs in repository values. RFC 5892 CONTEXTJ is appended to [written-sources.md](../indic/written-sources.md#rfc-5892-contextj-considered) as considered and not establishing a word-end function.

## Where the evidence argues against earlier assumptions

- **`label@1` is not "PRECIS `Nickname` plus named contexts."** `label@1` disagrees with `Nickname` on 6,131 of 203,388 FLORES-200 `dev` sentences and 32 of 1,769 repository values. Its deviations are deliberate improvements for display text, not accidental drift, and rewriting `label@1` to track `Nickname` would silently turn `35 U+2070` into `350`, drop emoji ZWJs, and break Greek `U+00B7` and Arabic `U+0640`.
- **The adopted 64-span repertoire additions do not absorb PRECIS or UTS #39.** `FreeformClass` requires 752 spans, `IdentifierClass` 751 (519 exclusion spans), and UTS #39 `IdentifierStatus` 1,613 — all an order of magnitude past the 64-span limit — plus missing transforms (`<wide>`/`<narrow>`, `toLowerCase()`, NFKC, unconditional `Zs` -> `U+0020`, space collapse, idempotence loop) and rules (`OldHangulJamo`, `CONTEXTO`, `CONTEXTJ`, RFC 5893 Bidi).
- **UTS #39 restriction levels do not belong as a general `label@1` or `prose@1` field rule.** Because they require every character to pass `IdentifierStatus=Allowed`, spaces and ordinary punctuation make 97.4% of FLORES sentences `Unrestricted`. They make sense only as an opt-in rule on identifier fields.
- **Native PRECIS profiles looked worth integrating because external libraries disagree; deployment says otherwise.** PRECIS has almost no peers to agree with (see the top of this page), so the measured disagreement argues against relying on PRECIS, not for adding it. Unlike the naive expectation that users can just pair `text-policy` with a standard PRECIS library, every major ecosystem (Go, Python, Rust, JS) ships conflicting Unicode versions (6.3.0 to 17.0.0, or unpinned host data) and real RFC bugs. Even `precis-core` (6.3.0) and `precis-profiles` (17.0.0) from the same author split across three Unicode versions once `unicode-normalization` (18.0.0) is linked.

## What this will not see and what reverses it

- **What this will not see:** real production username/nickname populations (FLORES sentences and extracted repository values stand in), interactive federation interoperability tests (XMPP/SASL), and host-only checks (C tests, browser tests, destinations recording, extension worst-case — none touched here).
- **Reverses if:** XMPP servers or SASL implementations deploy PRECIS widely, which would make exact `precis-*` profiles worth adding; or the IANA PRECIS registry updates past Unicode 6.3.0 and the Go, Python, Rust and JS libraries converge on a single pinned Unicode version without the Bidi, `Final_Sigma`, empty-string and NFC-ordering bugs documented here — in which case external libraries become viable again. For any profile whose required mechanism cost (e.g. `SpecialCasing` + `Bidi` for `UsernameCaseMapped`, or UAX #9 for `bidiSkeleton`) exceeds consumer demand, leave that profile out rather than shipping an approximate `precis-*` name.
