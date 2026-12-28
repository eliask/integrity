# Edition manifest 1

An edition ID names one immutable set of Unicode, Emoji and CLDR data and algorithm revisions; its manifest lists them, and the manifest's digest identifies them. A build installs an edition only when its tables carry that ID and digest and provide every capability the build enables, and anything that names another edition is refused, never evaluated with substitute data. This release supports one edition, `u18.0r1`, with digest `89a772f732d54cee75484d0534adf822bf7bac1f7a8fbeddde61163a6c9f86de`. [Policy string 1](policy-string-1.md) · [Evaluation semantics](core-1.md)

## Edition registry

- **`u18.0r1`**
  - **Manifest digest.** `89a772f732d54cee75484d0534adf822bf7bac1f7a8fbeddde61163a6c9f86de`
  - **Required capabilities.** Core property, segmentation, script and normalization tables in every build; emoji, scalar-name and anatomy tables in builds that enable `emoji-data`, `scalar-names` and `anatomy`
  - **Definitions available.** Every rule, pack and preset of the first release's catalogue: 33 rules, 5 packs, 3 presets
  - **Introduced.** First release
  - **Status.** Supported, newest
  - **Earliest removal.** Three years after its successor ships
  - **Final supporting release.** None yet

The registry lists editions oldest first, and that order, not a comparison of version numbers, decides which installed edition is newest and how floating edition selectors resolve. Typed selectors (`text-inspect --edition`, `Edition::resolve`, debugger drafts) accept `u<major>` (the latest installed edition with that major), `u<major>.<minor>` (the latest installed revision of that major and minor) or an exact `u<major>.<minor>r<rev>`. Omitting the edition selects the latest installed edition. In this release every catalogue definition is available under the installed edition; a later edition's row says which definitions it supports. [Policy catalogue](../docs/policies.md)

## Installation checks

A build pairs each edition's Unicode tables with text-policy's tables generated from the same inputs, and the build does not compile unless every pairing passes these checks:

- both sets of tables carry the same edition ID and the same manifest digest;
- every script name in text-policy's generated tables is a script of that edition;
- each enabled capability has the edition's tables: `emoji-data` its emoji tables, which `emoji` and `invisibles` need; `ivd-data` its ideographic variation tables, which `invisibles` needs; `scalar-names` its character names, which explanations use; `anatomy` its anatomy tables, which the inspector's `anatomy` command uses.

An edition that fails a check is never installed, so no build contains an incomplete or inconsistent edition, and every `Edition` value comes from the installed set. A policy, inspection or count runs with exactly its edition's data and explains its results with that edition's names, categories and scripts. Without `scalar-names`, explanations show `U+XXXX` instead of a name; the decision is the same.

To check an installation from outside, list its editions (`Edition::installed`, or `tp_editions_json` in C, which gives each edition's ID and digest), compare each digest with the registry, and recompute it from the build's canonical manifest (`Edition::manifest_json`) as [Canonical form and digest](#canonical-form-and-digest) describes. [C header](../../text-policy-ffi/include/text_policy.h)

## Unavailable editions

An edition is unavailable to a build when the build does not install it: it was never built in, its Cargo feature is off, or it has been retired. An edition whose tables fail an installation check cannot be built in at all. Every entry point refuses an unavailable edition, and none substitutes another.

- Reading a `tp1:` string (`Policy::parse`, `tp_policy_parse`, Python and JavaScript `Policy.parse`, policy files)
  - **Result for an unavailable edition.** `UnsupportedEdition` over the edition ID, or `FeatureDisabled` when the build knows the edition but leaves out its feature; in C, Python and JavaScript, the policy error status with that kind. Either means the pin is unavailable, not invalid. [Unavailable or invalid](policy-string-1.md#unavailable-or-invalid)
- `Edition::from_id`
  - **Result for an unavailable edition.** `None`
- Starting a C, Python or JavaScript builder, or inspecting, under an edition ID
  - **Result for an unavailable edition.** The unsupported status (`TP_STATUS_UNSUPPORTED` in C)
- `text-inspect --edition ID`, `--policy` or `--policy-string`
  - **Result for an unavailable edition.** Exit status 4, naming the installed editions or the policy string error; a JSON error document under `--format json`
- Debugger links
  - **Result for an unavailable edition.** An `unsupported-edition` error; the link does not open under another edition

A short form names no edition, and `text-inspect` and debugger links expand it under the newest installed one, so installing a newer edition can change what a newly typed short form means. It never changes what a stored `tp1:` string means. [Short forms](policy-string-1.md#short-forms)

## Support and retirement

Each edition stays supported for at least three years after its successor ships, and its removal is announced at least twelve months ahead. Rule, pack and preset IDs have the same terms. A major release is one that Cargo's SemVer rule treats as breaking: before 1.0.0, one that changes the leftmost non-zero component of the version, such as 0.1.4 to 0.2.0; from 1.0.0, one that changes the first. Every other release is a minor release. An edition or definition is supported for the whole major release series it ships in and is removed only in a major release, after these commitments expire. New editions and definitions arrive in minor releases. Moving a supported edition or definition behind a non-default feature also needs a major release, since it reduces what a default build can load. [Cargo's SemVer compatibility](https://doc.rust-lang.org/1.95.0/cargo/reference/semver.html)

A defect against the written contract is corrected with a published notice naming the affected contracts and builds. Changing the contract itself needs a new definition ID, semantics version or edition.

### Adding an edition

1. Pin the upstream files, each with its SHA-256, in a new snapshot directory.
2. Write the manifest and compute its digest. A new edition gets a new exact ID of the form `u<major>.<minor>r<rev>`: bump `<minor>` for a new Unicode minor release (starting at `r1`), or bump `<rev>` (starting at `r2`) when any data, file, algorithm revision or tailoring changes under the same Unicode release. An ID is never reused.
3. Generate both crates' tables for every definition from the pinned files, install the edition under its own Cargo feature, and add it to the registry after the existing editions.
4. Build the new edition alone and together with each existing edition. Pins of an existing edition must give byte-identical results in the combined build and in its own build: decisions, ledgers, explanations and retained detail. The new edition must differ only where its data changed; explain every difference.
5. Publish the registry row, the differences, and the package-size cost of the combined build. The new edition's arrival starts its predecessor's three-year clock, so publish the predecessor's earliest removal date at the same time.

### Notice

At least twelve months before a removal, publish a notice that names the edition or definition, the stored pins it affects (every `tp1:` string whose edition, repertoire or settings section names it), the last releases and artifacts that support it, its supported successor, the migration steps below and the removal date.

### Migration

1. **Inventory** every stored `tp1:` string that names the retiring edition. The edition is the string's second `:`-separated section, so the inventory is exact.
2. **Construct** each successor policy explicitly: the same repertoire, rule actions, limits and BOM mode under the successor edition. In Rust, call `policy.with_edition(successor)` (or start `PolicyBuilder::new(successor)` and set the old policy's components); any writer of [Policy string 1](policy-string-1.md) gives the same string by replacing the edition section and recomputing the checksum.
3. **Compare** decisions and evidence on the original inputs you retained, in a build that installs both editions: outcome, accepted text, repair ledger and violations under the old and the new pin.
4. **Review** every difference before adopting the successor.
5. **Store** the new pins deliberately, for new evaluations.
6. **Keep** the old pins with the records they decided, so each historical decision stays explained by the policy that made it.

### Removal

Exclude the retired edition from new builds. Reject its pins explicitly with `UnsupportedEdition`, and run negative interoperability tests that every binding does so. Never reassign its ID, and never evaluate its pins under a newer edition's tables.

### Reproduction

Archive the final supporting release's source, manifests and pinned upstream file hashes, build instructions and conformance vectors, so that anyone can rebuild it and re-evaluate an old pin exactly. Reproducibility is not maintenance: an archived release gets no fixes or security support.

### Definition retirement

Rule, pack and preset IDs follow the same notice, migration and removal steps. A retired ID is never reused, and a build without the definition refuses strings that name it with `UnknownId`. Edition identity alone does not establish that a definition is available, because the manifest digest does not cover catalogue definitions: check each ID. [Unavailable or invalid](policy-string-1.md#unavailable-or-invalid)

## Members

Version 1 has exactly the members below.

- **`manifest_schema`**: Integer `1`.
- **`id`**: Edition ID.
- **`unicode`, `emoji`, `cldr`**: Version strings describing the edition's upstream data releases. They live in the manifest rather than being encoded into `id`.
- **`algorithms`**: Object with four keys `grapheme`, `normalization`, `script_extensions` and `emoji_sequences`. Each value has exactly `standard` (an `algorithm-standard` string), `revision` (positive integer) and `tailorings` (an array of distinct `tailoring-id` strings sorted in ASCII order). An empty tailoring set is an explicit `[]`. The edition fixes the standard, revision and tailorings for each key.
- **`files`**: Object mapping each upstream snapshot's `input-file` filename to its lowercase `sha256-hex` content digest. Use pinned snapshot filenames, case preserved, without directory prefixes. Each name is unique. Canonical filename order follows JSON Canonicalization Scheme (JCS) object key order.

## Identifier grammars

The productions match the entire string. Literal letters are ASCII and case-sensitive. `ALPHA` and `DIGIT` are the ABNF core rules for ASCII letters and digits. Version components and revision numbers have no leading zero except the value `0`. [RFC 5234, Appendix B.1](https://www.rfc-editor.org/rfc/rfc5234.html#appendix-B.1) · [Case-sensitive ABNF strings](https://www.rfc-editor.org/rfc/rfc7405.html)

```abnf
lower              = %x61-7A
nonzero            = %x31-39
uint               = "0" / positive
positive           = nonzero *DIGIT
name               = lower *(lower / DIGIT) *("-" 1*(lower / DIGIT))
definition-id      = name "@" positive
unicode-version    = uint "." uint "." uint
emoji-version      = uint "." uint
cldr-version       = uint ["." uint ["." uint]]
edition-id         = %s"u" positive "." uint %s"r" positive
edition-selector   = %s"u" positive ["." uint [%s"r" positive]]
hex-lower          = DIGIT / %x61-66
sha256-hex         = 64hex-lower
input-file         = 1*(ALPHA / DIGIT / "-" / "_") "." 1*(ALPHA / DIGIT)
algorithm-standard = name
tailoring-id       = name ["@" version-gt-1]
version-gt-1       = (%x32-39 *DIGIT) / (%s"1" 1*DIGIT)
```

Every stored, compared or machine-read edition ID uses the exact `edition-id` grammar (`u<major>.<minor>r<rev>`), and every stored rule, pack or preset ID uses `definition-id` (`name@positive`). Short edition forms (`u18`, `u18.0`) match `edition-selector` and are accepted only where people type an edition, such as `--edition`; they resolve to the latest matching edition in the registry's order (newest last). A new CLDR, IVD, UTS #39 or derived-data change under Unicode 18.0 is `u18.0r2`; Unicode 18.1 is `u18.1r1`.

## Canonical form and digest

The canonical manifest is one UTF-8 JSON object written with the JSON Canonicalization Scheme (JCS). Every integer is a decimal `uint` from 0 through 9,007,199,254,740,991. Sort every object's property names lexicographically by their sequences of unsigned 16-bit UTF-16 values. Emit no insignificant whitespace, byte-order mark or terminal newline. Escape quotation mark and backslash, use `\b`, `\t`, `\n`, `\f` and `\r` for those controls and lowercase `\u00xx` for other C0 controls, and emit every other scalar directly in UTF-8. [RFC 8785, sections 3.1–3.2](https://www.rfc-editor.org/rfc/rfc8785.html#section-3)

Hash the manifest's canonical UTF-8 bytes after the ASCII domain `text-policy-edition-manifest-v1` and one NUL byte (`00`). The domain is outside the JSON. Encode the digest as 64 lowercase hex characters. A Unicode data, algorithm revision or tailoring change requires a new edition. Generated tables, representation details, budgets and policy catalogue entries are outside this manifest, so the catalogue's definitions carry their own permanence promise. [Permanence](policy-string-1.md#permanence)

## `u18.0r1`

The manifest uses all 24 entries of the pinned `SHA256SUMS`, including the bundled upstream test corpora and Unicode notice. It uses each listed file's raw-byte hash. The whitespace, ordering and hash of the `SHA256SUMS` container are outside the digest preimage. [Pinned input list](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

- **`grapheme` (`uax-29` revision 49):** Default extended grapheme boundaries, including Indic conjunct and emoji rules. No tailoring. [UAX #29](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)
- **`normalization` (`uax-15` revision 58):** Canonical decomposition, ordering and composition, including Hangul. No tailoring. `non-nfc` separately defines its ledger segments. [UAX #15](https://www.unicode.org/reports/tr15/tr15-58.html) · [NFC records](core-1.md#nfc-records)
- **`script_extensions` (`uax-24` revision 41):** Use the explicit `Script_Extensions` set where listed. Else use the singleton `Script` value, including the data's `Unknown` default. No tailoring. Script filtering by a rule or pack belongs to that definition. [UAX #24](https://www.unicode.org/reports/tr24/tr24-41.html)
- **`emoji_sequences` (`uts-51` revision 31):** Use Emoji 18.0 RGI membership, variation sequences and qualification data. Apply `cldr-annex-c` for valid flag tag sequence membership below. The `emoji` matcher decides which facts count as matches and how to bound them. [UTS #51](https://www.unicode.org/reports/tr51/tr51-31.html)

`cldr-annex-c` selects CLDR `subdivision.xml` subdivision IDs and `region.xml` three-digit region IDs whose `idStatus` is `regular`, `deprecated` or `macroregion`. Expand compact XML range tokens by enumerating their inclusive final-character range with the preceding prefix fixed. Form each sequence from U+1F3F4, each ID ASCII character plus U+E0000, and U+E007F. These supplement the RGI data as a separate membership fact. [UTS #51 Annex C](https://www.unicode.org/reports/tr51/tr51-31.html#valid-emoji-tag-sequences)

The complete manifest and its exact canonical string are in the edition vector. [Edition vector](vectors/vectors.json)
