# bounded-unicode

`bounded-unicode` is a zero-dependency, `#![forbid(unsafe_code)]` Rust crate for edition-pinned Unicode properties, extended grapheme segmentation, metered NFC normalization, and emoji sequence facts. It decouples text processing from the Rust compiler's own Unicode tables so upgrades stay explicit and bounded work limits hold on untrusted input.

This unpublished workspace crate is still stabilizing its public API ahead of a 1.0 release (including replacing the current `Accounting` trait with a narrower `Meter` interface and separating core and allocation-backed APIs).

## Capabilities

- **Edition handles and manifests (`Edition::U18_0_2026`, `Edition::LATEST`):** Pins Unicode 18.0.0, Emoji 18.0, and CLDR 49 with a canonical JSON edition manifest and domain-separated SHA-256 digest verified over [the pinned input checksums](tools/ucd-18.0.0/SHA256SUMS). Lookups and algorithms dispatch through per-edition backends so multiple editions can coexist in one binary.
- **Properties and opaque script sets (`scalar_classes`, `is_mark`, `joining_type`, `letter_scripts`, `Script`, `ScriptSet`):** Provides general-category and binary flags, Arabic/Syriac joining types, CLDR Annex C flag-tag checks, and opaque `ScriptSet` membership/intersection operations without exposing generated bit layouts across crate boundaries.
- **Grapheme segmentation (`grapheme::Boundaries`):** Default extended grapheme cluster boundaries per UAX #29 revision 49.
- **Metered canonical normalization (`normalization`):** Segment-by-segment UAX #15 revision 58 NFC normalization and decomposition helpers charged through caller-supplied `Accounting`.
- **Emoji sequence facts (`emoji`):** RGI, variation, qualification, and CLDR Annex C flag-tag sequence facts per UTS #51 revision 31.

## Table reproducibility and verification

Committed lookup tables are regenerated directly from the pinned upstream data in `tools/ucd-18.0.0/` without external runtime dependencies:

- Property, script, grapheme, emoji, and manifest tables: [`tools/generate_properties.py`](tools/generate_properties.py)
- Normalization tables: [`src/normalization/generate.rs`](src/normalization/generate.rs)

[The repository gate](../scripts/gate.sh) checks every vendored UCD SHA-256 digest, verifies byte-for-byte regeneration of all generated Rust modules, and compares scalar property tables across all 1,112,064 scalars against ICU4X via the workspace oracle.

## Licensing and specifications

Project Rust code is dual-licensed (`MIT AND Unicode-3.0`); see [the repository license](../LICENSE) and [the Unicode redistribution notices](src/normalization/LICENSES.md). Normative contracts for edition manifests and `core@1` evaluation live in [the specification index](../text-policy/spec/README.md).
