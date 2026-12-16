# Policy document schema 1

Use the expanded policy document to store, exchange or identify an effective single-field policy. Compile it against the named edition and verify its edition digest before evaluation. A compact request names a catalogue field and resolves to that expanded document. A `tp1:` policy string spells the same document on one line. [Evaluation semantics](core-1.md) · [Policy string 1](policy-string-1.md)

## JSON and canonical form

A document is one UTF-8 JSON object with no byte-order mark (BOM). JSON whitespace and JSON string escapes are accepted on input. Decode an escaped high surrogate immediately followed by an escaped low surrogate as one Unicode scalar. For example, `\uD83D\uDE00` decodes to U+1F600, which JCS writes as the four UTF-8 bytes `F0 9F 98 80`. An escaped surrogate outside such a pair gives `InvalidString`. Compare members and values after decoding escapes. Reject duplicate object keys everywhere, including spellings that differ only by escaping. Member names and enumerated values are case-sensitive. Unknown members are errors at every depth.

Every numeric token must be a decimal integer matching `uint` below, with value from 0 through 9,007,199,254,740,991 inclusive. Reject signs (including `-0`), decimal points and exponents. Parse within bounds before converting to a machine integer. Validate semantic members and normalize the effective value before applying the JSON Canonicalization Scheme (JCS).

The canonical encoding is RFC 8785 with the numeric restriction above. Sort every object's decoded property names lexicographically by their sequences of unsigned 16-bit UTF-16 values. Emit no insignificant whitespace, BOM or terminal newline. Preserve the order of arrays after schema normalization. Escape quotation mark and backslash. Use `\b`, `\t`, `\n`, `\f` and `\r` for those controls and lowercase `\u00xx` for other C0 controls. Emit every other scalar directly in UTF-8, including non-ASCII and slash. Preserve string contents without Unicode normalization. [RFC 8785, sections 3.1–3.2](https://www.rfc-editor.org/rfc/rfc8785.html#section-3)

## Document members

Presence of `rules` selects the expanded form, including when its value is an empty array. Absence of `rules` selects the compact form. Types and defaults below apply to the decoded JSON. Duplicate keys always fail before applying defaults. Arrays explicitly identified as sets accept duplicates and normalize by equality of decoded values.

| Member | Compact | Expanded input | Canonical output and validation |
| --- | --- | --- | --- |
| `schema` | Required | Required | Integer `1`. Always emitted. Any other valid integer gives `UnsupportedSchema`. |
| `semantics` | Optional, defaults to `"core@1"` | Required | String matching `semantics-id`. Always emitted. Schema 1 in 1.0 supports `core@1`. A well-formed unsupported value gives `UnsupportedSemantics`. |
| `edition` | Required edition ID string | Required edition ID string | Always emitted. The string must match `edition-id`. |
| `edition_digest` | Optional digest string, filled from the installed edition if absent | Required digest string | Always emitted. A string that fails `sha256-hex` gives `InvalidDigest`. A syntactically valid string that differs from the installed digest gives `EditionDigestMismatch`. |
| `field` | Required field ID string. `null` gives `WrongType`. | Required field ID string or `null` | Always emitted, including explicit `null` for an unnamed policy. Resolve a string as a catalogue assertion and validate the resolved rules and actions. `prose@1` and `label@1` accept packs or `"unrestricted"`. |
| `ingress` | Optional object, each absent member defaults independently | Required object, both members required | Always emit both members. Accept only the modes below. |
| `repertoire` | Required object | Required object | Always emitted. Explicitly select packs or unrestricted. Normalize the pack set as specified below. |
| `rules` | Absent | Required array of rule objects, including `[]` | Always emitted. Sort by decoded ID in ASCII order. A repeated Rule ID gives `DuplicateRule` regardless of action or exceptions. |
| `limits` | Optional object, default empty | Optional object, default empty | Keys are `bytes`, `scalars`, `utf16` and `graphemes`. Each value is an object allowing `min` and `max`. Each bound is a `uint`. An absent bound is unbounded on that side. Preserve explicit zero, including `"min":0`. Accept and omit empty unit objects. Omit `limits` if it is empty after those omissions. Reject `min > max` with `ConflictingLimits`. |
| `patterns` | Optional reserved array, default `[]` | Optional reserved array, default `[]` | Always omitted when empty. A nonempty array gives `UnsupportedExtension` in 1.0. |

### Ingress members

| Member | Compact default | Accepted strings |
| --- | --- | --- |
| `mode` | `"strict"` | `"strict"` only. Check the encoding before converting and refuse malformed input. |
| `bom` | `"text"` | `"text"` preserves a leading U+FEFF. `"strip-encoded-signature"` consumes the initial encoded signature when the explicit raw byte input protocol defines one. |

An absent compact `ingress` supplies both defaults. For example, `{"bom":"strip-encoded-signature"}` also gets `"mode":"strict"`. In an expanded `ingress` object, either absent member gives `MissingMember`.

Where the raw input protocol defines a signature, its bytes are `EF BB BF` for UTF-8, `FF FE` for UTF-16LE and `FE FF` for UTF-16BE. With `"strip-encoded-signature"`, consume only the exact signature at byte offset zero for the protocol's declared encoding. Record its original byte range separately from repairs. A second signature spelling is text. Decode the opposite UTF-16 byte order's signature spelling as U+FFFE in the declared encoding. A Rust `str`, a native UTF-16 unit slice or any other decoded text always presents U+FEFF as text. The raw protocol supplies encoding and byte order. [Ingress and source coordinates](core-1.md#ingress-and-source-coordinates) · [RFC 3629, section 6](https://www.rfc-editor.org/rfc/rfc3629.html#section-6)

### Repertoire members

| Member | Requiredness and type | Canonical output and validation |
| --- | --- | --- |
| `mode` | Required string | Always emitted. One of `"packs"` or `"unrestricted"`. |
| `packs` | Required array in packs mode, absent in unrestricted mode | Each string is a catalogue Pack ID. Sort ascending by ASCII and discard duplicates. An empty set gives `EmptyPacks`. Emit only in packs mode. Presence in unrestricted mode gives `ConflictingRepertoire`, even when empty. |
| `additions` | Optional reserved array, default `[]` | Omit if empty. A nonempty array gives `UnsupportedExtension` in 1.0. |
| `exclusions` | Optional reserved array, default `[]` | Omit if empty. A nonempty array gives `UnsupportedExtension` in 1.0. |

Pack union is order independent. A selector pack uses the selected edition's tables. A catalogue list pack has fixed membership across editions. An absent `repertoire` gives `MissingRepertoire`. An explicit `null` gives `WrongType`. An unrestricted selection leaves all other predicates in effect.

### Rule members

| Member | Requiredness and type | Canonical output and validation |
| --- | --- | --- |
| `id` | Required string | Always emitted. A catalogue Rule ID. The legacy `repertoire@1` token has no Rule ID in schema 1. |
| `action` | Required string | Always emitted. Exactly `"reject"` or `"repair"`. Other strings give `InvalidValue`. Reject a repair without a 1.0 edit definition with `NoRepair`, including `emoji@1`. |
| `stages` | Required array of strings | Always emitted. Dedupe as a set. Require equality to the action's stage set below. Emit in the listed order. An incorrect stage set or unknown stage string gives `InvalidStages`. |
| `exceptions` | Optional reserved array, default `[]` | Omit if empty. A nonempty array gives `UnsupportedExtension` in 1.0. |

| Action | Exact canonical `stages` array |
| --- | --- |
| `reject` | `["candidate-rejection","output-rejection"]` |
| `repair` | `["repair-input","output-postcondition"]` |

The top-level repertoire has the candidate and output rejection predicates in both forms. Its stages follow `core@1` directly. The reserved extension members occupy only the positions defined above. Always omit an absent or empty extension member from canonical output. Apply the member table's own defaults and emission rules to core members, including `"field":null` for an unnamed policy. Schema 1.0 defines only the empty extension values. A later implementation of an extension must define nonempty values, their duplicate and ordering rules and validation before writing them.

`core@1` derives repair order and refusal precedence from the selected rules and their fixed catalogue priorities. The repertoire has its own matcher priority immediately before `mixed-script-words@1`. The order of the `rules` array serves canonical encoding. [Matcher order](core-1.md#matcher-order) · [Repair priority](core-1.md#repair-priority)

### Resolution and errors

First validate UTF-8 and JSON, decoded-key uniqueness, integer tokens and ranges. Report `InvalidJson` for invalid UTF-8, invalid JSON syntax or a leading UTF-8 BOM. Document parsing is independent of the policy's field-ingress settings. Report `InvalidString` for an escaped unpaired surrogate, `DuplicateKey` for duplicate keys, `InvalidInteger` for a JSON number outside the integer grammar, and `IntegerOutOfRange` for a larger integer. A valid top-level array, string, number, boolean or `null` gives `WrongType`. Validate member types, allowed and required members, and lexical forms with `WrongType`, `UnknownMember`, `MissingMember`, `InvalidId`, `InvalidDigest` and `InvalidValue` as applicable. Member-specific errors take priority over a generic error for the same defect.

Resolve the edition against the intersection of editions supported by both crates in the build. An uninstalled edition ID gives `UnsupportedEdition` at resolution. For an installed ID, compare any supplied `edition_digest` to the installed manifest digest and give `EditionDigestMismatch` if they differ. Use `UnknownId` for a well-formed Rule, Pack or Field ID absent from its catalogue. Use `DuplicateRule` for repeated IDs in `rules`. A known definition incompatible with the selected edition or configuration gives `IncompatiblePolicy`. A required feature omitted from the build gives `FeatureDisabled`. Normalize set arrays and resolve catalogue definitions, then validate actions, limits and the field assertion. An implementation may choose any applicable error when a document contains multiple independent defects.

Compact requests supply a concrete edition ID. Resolution fills in `edition_digest` if absent, expands the named field's rules and fills in stages. Repertoire, limits and ingress are field parameters. Both `prose@1` and `label@1` accept `"unrestricted"` as well as packs. An expanded document whose normalized rules or actions differ from the asserted field's gives `FieldRuleMismatch`. A valid expanded assertion retains its field. An unnamed policy stays unnamed even if it matches a catalogue field.

Canonical expanded bytes round-trip byte for byte through parse, resolution and writing against a compatible catalogue. Valid requests may differ in JSON whitespace, object member order, string escaping, pack order and duplicates, rule order, stage order and duplicates, empty extensions, empty `limits` or unit objects, and use of compact form and its defaults. The original request bytes are a separate value. Policy identity records the schema and semantics through the document, the asserted field if present, the edition ID and digest, and the digest of the expanded policy. Applications that need to reload a policy store the expanded document.

`Edition::LATEST` is an explicit API request for the newest edition in the supported intersection of both crates in the build, the same intersection the catalogue exposes. The API resolves it before writing and it has no wire spelling.

New editions and definitions arrive in minor releases. Editions, definition IDs and schema readers stay supported throughout the major series in which they ship. They may be removed only in a major release, at least three years after their successor ships and with at least twelve months' notice. Reducing the set of policies a default build can load also requires a major release. Corrections to defects name affected builds and contracts. A change to the contract requires a new definition ID, semantics version or edition, according to what changed.

### Derived builders

`into_builder()` inherits the profile's repertoire, ingress and each limit bound as defaults. On any builder, each of these parameters can be set once, with minimum and maximum counted separately for each unit. On a derived builder, the first assignment replaces the inherited default. A second assignment to the same parameter is a build error, even if it repeats the same value.

A derived builder retains the field ID if its resolved rules and actions match the field definition and its resolved parameters satisfy that definition. Removing a base rule and restoring it with the same action preserves this match. Removing a rule outside the base gives `NotInBase`. An otherwise valid policy that fails to satisfy the field definition builds as an unnamed custom policy with `"field":null`. For example, dropping a base rule drops the `prose@1` identity on a derived builder, whereas switching between packs and `"unrestricted"` retains it. Direct field construction via `Profile::field` with incompatible parameters gives `IncompatiblePolicy`.

## Identifier grammars

The productions match the entire decoded string. Literal letters are ASCII and case-sensitive. `ALPHA` and `DIGIT` are the ABNF core rules for ASCII letters and digits, respectively. A policy identifier that fails its production gives `InvalidId`. A syntactically valid ID still needs catalogue resolution. There are no aliases on the wire. [RFC 5234, Appendix B.1](https://www.rfc-editor.org/rfc/rfc5234.html#appendix-B.1) · [Case-sensitive ABNF strings](https://www.rfc-editor.org/rfc/rfc7405.html)

```abnf
lower              = %x61-7A
nonzero            = %x31-39
uint               = "0" / positive
positive           = nonzero *DIGIT
name               = lower *(lower / DIGIT) *("-" 1*(lower / DIGIT))
definition-id      = name "@" positive
rule-id            = definition-id
pack-id            = definition-id
field-id           = definition-id
semantics-id       = %s"core@" positive
unicode-version    = uint "." uint "." uint
emoji-version      = uint "." uint
cldr-version       = uint ["." uint ["." uint]]
edition-id         = %s"u" unicode-version %s"-e" emoji-version
                     %s"-cldr" cldr-version %s"-r" positive
hex-lower          = DIGIT / %x61-66
sha256-hex         = 64hex-lower
input-file         = 1*(ALPHA / DIGIT / "-" / "_") "." 1*(ALPHA / DIGIT)
algorithm-standard = name
tailoring-id       = definition-id

; Non-core: the adapter envelope owns destination IDs.
year               = "000" nonzero / "00" nonzero DIGIT
                     / "0" nonzero 2DIGIT / nonzero 3DIGIT
month              = "0" %x31-39 / "1" %x30-32
later-revision     = %x32-39 / nonzero 1*DIGIT
destination-id     = name "@" year "-" month [%s"-r" later-revision]
```

An edition revision is positive, starting at `r1`. Version components and revision numbers have no leading zero except the value `0`. A destination year is `0001` through `9999`. In the proposed adapter convention, use `x-post@2026-12` for the first revision in a month and `x-post@2026-12-r2` for the second. Resolve aliases before writing the adapter envelope. The core rejects destination members. [Existing destination IDs](../docs/destinations.md#preset-ids)

## Edition manifest

Each supported edition has one immutable manifest. Version 1 has exactly the members below. Values have the same JCS and integer constraints as a policy document.

| Member | Type and semantics |
| --- | --- |
| `manifest_schema` | Integer `1`. |
| `id` | Edition ID. |
| `unicode`, `emoji`, `cldr` | Version strings. Each must equal the corresponding component of `id`. |
| `algorithms` | Object with four keys `grapheme`, `normalization`, `script_extensions` and `emoji_sequences`. Each value has exactly `standard` (an `algorithm-standard` string), `revision` (positive integer) and `tailorings` (an array of distinct `tailoring-id` strings sorted in ASCII order). An empty tailoring set is an explicit `[]`. The edition fixes the standard, revision and tailorings for each key. |
| `files` | Object mapping each upstream snapshot's `input-file` filename to its lowercase `sha256-hex` content digest. Use pinned snapshot filenames, case preserved, without directory prefixes. Each name is unique. Canonical filename order follows JCS object key order. |

Hash the manifest's canonical UTF-8 bytes after the ASCII domain `text-policy-edition-manifest-v1` and one NUL byte (`00`). The domain is outside the JSON. Encode the digest as 64 lowercase hex characters. A Unicode data, algorithm revision or tailoring change requires a new edition. Generated tables, representation details, budgets and policy catalogue entries are outside this manifest.

The `u18.0.0-e18.0-cldr49-r1` manifest uses all 24 entries of the pinned `SHA256SUMS`, including the bundled upstream test corpora and Unicode notice. It uses each listed file's raw-byte hash. The whitespace, ordering and hash of the `SHA256SUMS` container are outside the digest preimage. [Pinned input list](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

| Algorithm key | Standard and revision | Profile of the standard and tailorings |
| --- | --- | --- |
| `grapheme` | `uax-29` revision 49 | Default extended grapheme boundaries, including Indic conjunct and emoji rules. No tailoring. [UAX #29](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries) |
| `normalization` | `uax-15` revision 58 | Canonical decomposition, ordering and composition, including Hangul. No tailoring. `non-nfc@1` separately defines its ledger segments. [UAX #15](https://www.unicode.org/reports/tr15/tr15-58.html) |
| `script_extensions` | `uax-24` revision 41 | Use the explicit `Script_Extensions` set where listed. Else use the singleton `Script` value, including the data's `Unknown` default. No tailoring. Script filtering by a rule or pack belongs to that definition. [UAX #24](https://www.unicode.org/reports/tr24/tr24-41.html) |
| `emoji_sequences` | `uts-51` revision 31 | Use Emoji 18.0 RGI membership, variation sequences and qualification data. Apply `cldr-annex-c@1` for valid flag tag sequence membership below. The `emoji@1` matcher decides which facts count as matches and how to bound them. [UTS #51](https://www.unicode.org/reports/tr51/tr51-31.html) |

`cldr-annex-c@1` selects CLDR `subdivision.xml` subdivision IDs and `region.xml` three-digit region IDs whose `idStatus` is `regular`, `deprecated` or `macroregion`. Expand compact XML range tokens by enumerating their inclusive final-character range with the preceding prefix fixed. Form each sequence from U+1F3F4, each ID ASCII character plus U+E0000, and U+E007F. These supplement the RGI data as a separate membership fact. [UTS #51 Annex C](https://www.unicode.org/reports/tr51/tr51-31.html#valid-emoji-tag-sequences) · [`annex_c` and `emoji_tables`](../../bounded-unicode/tools/generate_properties.py)

The edition digest is `6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded`. The complete manifest and its exact canonical string are in the edition vector. [Independent vectors](vectors/vectors.json)

## Policy digest

Compute `SHA-256(ASCII("text-policy-canonical-v1") || 0x00 || JCS(expanded_policy))`. The separator is a NUL byte. `JCS` here returns the UTF-8 bytes of the normalized expanded document. The policy digest uses a different domain from the edition digest. Render it as 64 lowercase hex characters. The digest identifies a document, while the document remains the input to resolution.

## Worked expansions

The expanded examples below are formatted for reading. The vector's `canonical` string gives the exact bytes after UTF-8 encoding and supplies the digest preimage after its domain prefix. The generator verifies each pinned file hash before constructing the edition vector. [Generator](vectors/make_vectors.py) · [Independent vectors](vectors/vectors.json)

See the commands to regenerate and independently cross-check the vectors. [Run the vector tools](README.md#run-the-vector-tools)

### `prose@1`

Compact request

```json
{
  "edition": "u18.0.0-e18.0-cldr49-r1",
  "field": "prose@1",
  "repertoire": {
    "mode": "packs",
    "packs": [
      "latin@1"
    ]
  },
  "schema": 1
}
```

Expanded document

```json
{
  "edition": "u18.0.0-e18.0-cldr49-r1",
  "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
  "field": "prose@1",
  "ingress": {"bom":"text","mode":"strict"},
  "repertoire": {"mode":"packs","packs":["latin@1"]},
  "rules": [
    {"action":"reject","id":"bidi-controls@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"controls-except-lf@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"cr@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"detached-marks@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"excessive-marks@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"hyphen-variants@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"invisibles@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"line-end-whitespace@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"mixed-script-words@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"non-nfc@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"nonstandard-separators@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"paste-debris@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"private-use@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"space-variants@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"styled-alphanumerics@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"tag-payloads@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"unassigned@1","stages":["candidate-rejection","output-rejection"]}
  ],
  "schema": 1,
  "semantics": "core@1"
}
```

Policy digest `4b4c804777481acd27c747aa00b4a7d4af2b0abf491c2d716c9b7d742c8ae726`.

### `label@1`

Compact request

```json
{
  "edition": "u18.0.0-e18.0-cldr49-r1",
  "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
  "field": "label@1",
  "limits": {
    "graphemes": {
      "max": 80
    }
  },
  "repertoire": {
    "mode": "packs",
    "packs": [
      "latin@1",
      "greek-limited@1"
    ]
  },
  "schema": 1
}
```

Expanded document

```json
{
  "edition": "u18.0.0-e18.0-cldr49-r1",
  "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
  "field": "label@1",
  "ingress": {"bom":"text","mode":"strict"},
  "limits": {"graphemes":{"max":80}},
  "repertoire": {"mode":"packs","packs":["greek-limited@1","latin@1"]},
  "rules": [
    {"action":"reject","id":"bidi-controls@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"blank@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"controls-except-lf@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"cr@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"detached-marks@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"excessive-marks@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"hyphen-variants@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"invisibles@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"line-breaks@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"mixed-script-words@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"non-nfc@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"nonstandard-separators@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"outer-whitespace@1","stages":["repair-input","output-postcondition"]},
    {"action":"repair","id":"paste-debris@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"private-use@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"repeated-spaces@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"space-variants@1","stages":["repair-input","output-postcondition"]},
    {"action":"reject","id":"styled-alphanumerics@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"tag-payloads@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"unassigned@1","stages":["candidate-rejection","output-rejection"]}
  ],
  "schema": 1,
  "semantics": "core@1"
}
```

Policy digest `aa37a523e2713c1c29586f93f06077c8a7775dae75de95c96d38f4ec1ef6cbc4`.

### Custom builder

Builder selections, in any call order. This example starts without a field.
A custom builder has no compact wire request.

```text
edition u18.0.0-e18.0-cldr49-r1
repertoire unrestricted
reject controls@1
reject bidi-controls@1
repair non-nfc@1
bytes max 96
graphemes min 1
```

Expanded document

```json
{
  "edition": "u18.0.0-e18.0-cldr49-r1",
  "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
  "field": null,
  "ingress": {"bom":"text","mode":"strict"},
  "limits": {"bytes":{"max":96},"graphemes":{"min":1}},
  "repertoire": {"mode":"unrestricted"},
  "rules": [
    {"action":"reject","id":"bidi-controls@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"reject","id":"controls@1","stages":["candidate-rejection","output-rejection"]},
    {"action":"repair","id":"non-nfc@1","stages":["repair-input","output-postcondition"]}
  ],
  "schema": 1,
  "semantics": "core@1"
}
```

Policy digest `fb8cf5d99ebf8183684b4c47ff4b661481c0e51ac684f35baec33ac24bcd75fe`.

### Derived builder vectors

Each example starts from `prose@1` with `latin@1` and a grapheme maximum of 100. In `derived_builders`, `base` is the compact request for the profile passed to `into_builder()`. Each entry in `set` assigns one parameter. The successful cases give the resolved expanded document, its canonical bytes as a string and its digest. [Derived builder vectors](vectors/vectors.json)

| Assignments | Result |
| --- | --- |
| Replace the repertoire with the `greek-limited@1` pack. | `prose@1` with the Greek pack and a grapheme maximum of 100. |
| Replace the repertoire with the `greek-limited@1` pack and set the grapheme maximum to 80. | `prose@1` with the Greek pack and a grapheme maximum of 80. |
| Set the repertoire to unrestricted. | `prose@1` with an unrestricted repertoire and a grapheme maximum of 100. |
| Set the grapheme maximum to 80 twice. | `DuplicateLimit` for the grapheme maximum. |

## Malformed documents

These examples assume the UCD 18 catalogue above is installed and the UCD 19 edition is absent. Each row is a complete JSON text, including invalid JSON where applicable.

| Document | Error |
| --- | --- |
| `{"schema":1,"sch\u0065ma":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `DuplicateKey` for `schema`. |
| `{"schema":1.0,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `InvalidInteger`. |
| `{"schema":2,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `UnsupportedSchema`. |
| `{"schema":1,"semantics":"core@2","edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `UnsupportedSemantics`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `InvalidId` for the edition. |
| `{"schema":1,"edition":"u19.0.0-e19.0-cldr50-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `UnsupportedEdition`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"0000000000000000000000000000000000000000000000000000000000000000","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `EditionDigestMismatch`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@01"]}}` | `InvalidId` for the pack. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@999","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `UnknownId` for the field. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1"}` | `MissingRepertoire`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":[]}}` | `EmptyPacks`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"limits":{"bytes":{"min":2,"max":1}}}` | `ConflictingLimits` for bytes. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"limits":{"bytes":{"max":9007199254740992}}}` | `IntegerOutOfRange`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"patterns":[{}]}` | `UnsupportedExtension`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]},"decision_precedence":["bidi-controls@1"]}` | `UnknownMember` for `decision_precedence`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"destination":"x-post@2026-12"}` | `UnknownMember` for `destination`. |
| `{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"\ud800","repertoire":{"mode":"packs","packs":["latin@1"]}}` | `InvalidString`. |

For the following malformed expanded documents, start with the listed worked expansion and apply only the stated mutation. All other bytes can use any valid JSON whitespace.

| Base | Mutation | Error |
| --- | --- | --- |
| Custom | Set `edition_digest` to `"0"`. | `InvalidDigest`. |
| Custom | Set `edition_digest` to 64 consecutive ASCII zeroes. | `EditionDigestMismatch`. |
| Custom | Delete `edition_digest`. | `MissingMember` for `edition_digest`. |
| Custom | Set `edition` to `{}`. | `WrongType` for `edition`. |
| Custom | Delete `field`. | `MissingMember` for `field`. |
| Custom | Delete `ingress.bom`. | `MissingMember` for `bom`. |
| Custom | Set `limits.bytes.max` to `"96"` including the quotation marks. | `WrongType`. |
| Custom | Add `"packs":[]` to its unrestricted repertoire. | `ConflictingRepertoire`. |
| Custom | Give `non-nfc@1` the two rejection stages. | `InvalidStages`. |
| Custom | Duplicate the `bidi-controls@1` rule object. | `DuplicateRule`. |
| Custom | Change the repair's `id` in `rules` to `emoji@1`. | `NoRepair`. |
| Prose | Remove `bidi-controls@1` from `rules`. | `FieldRuleMismatch`. |
