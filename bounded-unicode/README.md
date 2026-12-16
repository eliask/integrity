# bounded-unicode

`bounded-unicode` is a zero-dependency, `#![forbid(unsafe_code)]` Rust crate for edition-pinned Unicode properties, extended grapheme segmentation, metered NFC normalization, and emoji sequence facts. It decouples text processing from the Rust compiler's own Unicode tables so upgrades stay explicit and bounded work limits hold on untrusted input.

All Unicode queries and algorithms in this workspace crate dispatch through `Edition` handles, with bounded operations charged through a dyn-compatible `Meter` trait and a provided `WorkBudget`.

## Capabilities

- **Edition handles and manifests (`Edition::U18_0_2026`):** Pins Unicode 18.0.0, Emoji 18.0, and CLDR 49 with a canonical JSON edition manifest and domain-separated SHA-256 digest verified over [the pinned input checksums](tools/ucd-18.0.0/SHA256SUMS). Every lookup and algorithm, including grapheme rules and script anatomy, dispatches through a per-edition backend, so several editions can coexist in one binary. Script IDs are local to their edition. The crate offers no newest or default edition: callers name one, and text-policy chooses among the editions a build installs.
- **Properties and opaque sets (`Edition::scalar_classes`, `ScalarClasses`, `Edition::is_mark`, `Edition::joining_type`, `Edition::letter_scripts`, `Script`, `ScriptSet`):** Provides general-category and binary flags, Arabic/Syriac joining types, CLDR Annex C flag-tag checks, and opaque property/script set operations without exposing generated bit layouts across crate boundaries.
- **Grapheme segmentation (`Edition::grapheme_boundaries`, `Edition::grapheme_clusters`):** Default extended grapheme cluster boundaries per UAX #29 revision 49.
- **Metered canonical normalization (`Edition::normalization_changes`, `Edition::normalization_changes_with_scratch`, `Edition::nfc_scalars`, `Edition::nfc_scalars_into`, `NormalizationScratch`):** Segment-by-segment UAX #15 revision 58 NFC normalization and decomposition helpers with caller-owned bounded scratch storage and work charging through `Meter`.
- **Emoji sequence facts (`Edition::emoji_cursor`, `EmojiCursor`, `emoji::SequenceFacts`):** RGI, variation, qualification, and CLDR Annex C flag-tag sequence facts per UTS #51 revision 31.

## Table reproducibility and verification

Committed lookup tables are regenerated directly from the pinned upstream data in `tools/ucd-18.0.0/`, whose `edition.json` names the edition, its versions and algorithm revisions, without external runtime dependencies:

- Property, script, grapheme, emoji, and manifest tables: [`tools/generate_properties.py`](tools/generate_properties.py)
- Normalization tables: [`src/normalization/generate.rs`](src/normalization/generate.rs)

[The repository gate](../scripts/gate.sh) checks every vendored UCD SHA-256 digest, verifies byte-for-byte regeneration of all generated Rust modules, and compares scalar property tables across all 1,112,064 scalars against ICU4X via the workspace oracle.

## Licensing and specifications

Project Rust code is dual-licensed (`MIT AND Unicode-3.0`); see [the repository license](../LICENSE) and [the Unicode redistribution notices](src/normalization/LICENSES.md). Normative contracts for edition manifests and `core@1` evaluation live in [the specification index](../text-policy/spec/README.md).
