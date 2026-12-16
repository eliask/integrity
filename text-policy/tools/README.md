# Verify and regenerate the Unicode tables

Run `./scripts/gate.sh` from the repository root to verify the pinned data and reproduce the Rust tables offline. For a release upgrade, update the data paths and reported versions together before regenerating.

## Prepare the offline gate

Run these commands from the repository root on a connected machine. Put `uv`, local Python 3.11 or newer, `sha256sum`, Node.js 22 or newer, Chromium, `gcc` and `g++` on `PATH`. The gate stops at the start if any is missing. The gate keeps its caches under `target/gate/`.

```sh
rustup toolchain install 1.95.0 --profile minimal --component rustfmt,clippy --target wasm32-unknown-unknown --no-self-update
CARGO_HOME="$PWD/target/gate/cargo" cargo fetch --locked
```

Run `./scripts/gate.sh` after preparation. It checks every commit's work, and CI runs it on each push to master.

`./scripts/gate.sh --full` adds the slow checks: RustSec advisories through cargo-deny 0.20.2, the ICU4X comparison below, the behaviour digests of every assigned scalar in context, and worst-case growth up to the input caps. Run it after regenerating the Unicode tables, after changing how the engine matches, repairs or allocates, and before a release; CI runs it for release tags and manual runs. Prepare it with cargo-deny on `PATH` (a release binary or `cargo install --locked --version 0.20.2 cargo-deny`) and:

```sh
CARGO_HOME="$PWD/target/gate/cargo" cargo fetch --locked --manifest-path text-policy/tools/unicode-oracle/Cargo.toml
cargo deny --locked fetch db
```

For an offline machine, copy `target/gate/` from a checkout prepared with the same lockfiles and, for `--full`, a current advisory database.

## Verify the pinned inputs

`SHA256SUMS` pins the Unicode 18.0.0 and Emoji 18.0 files, the CLDR 49 locale data, the variation registry and the Unicode notice. `SHA256SUMS.sha256` pins the manifest itself. The gate checks both before building. The local `DerivedJoiningType.txt` comes from the UCD release's `extracted/` directory. [Input manifest](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS) · [Unicode 18 data](https://www.unicode.org/Public/18.0.0/) · [CLDR 49](https://cldr.unicode.org/downloads/cldr-49)

The writing-system tables use `Scripts.txt` for primary scripts and `ScriptExtensions.txt` for the scripts that can use a character. `PropertyValueAliases.txt` maps the long and short script names. `UnicodeData.txt` provides letter and mark categories and decompositions, and `DerivedCoreProperties.txt` provides default ignorables. The independent repertoire test also reads the ASCII whitespace property from `PropList.txt`. [Scripts.txt](../../bounded-unicode/tools/ucd-18.0.0/Scripts.txt) · [ScriptExtensions.txt](../../bounded-unicode/tools/ucd-18.0.0/ScriptExtensions.txt) · [PropertyValueAliases.txt](../../bounded-unicode/tools/ucd-18.0.0/PropertyValueAliases.txt) · [Unicode 18 source for script aliases](https://www.unicode.org/Public/18.0.0/ucd/PropertyValueAliases.txt) · [Repertoire test](../src/profile/tests/repertoire.rs)

The limited packs use `IdentifierStatus.txt` for the default letter rule. The generator reports each character added or removed relative to that rule, with counts per pack. The baseline uses `L*` letters marked `Allowed` and applies the decomposition exclusions. The report covers the Han letter number rule, the Unihan selector and the reviewed orthography additions. The file identifies itself as UTS #39 18.0.0. It came from Unicode Security's `latest/` directory on 2026-12-12 because the versioned 18.0.0 path returned HTTP 404. [Pack policy](../docs/policies.md#writing-system-packs) · [Unicode Security download](https://www.unicode.org/Public/security/latest/) · [IdentifierStatus.txt](../../bounded-unicode/tools/ucd-18.0.0/IdentifierStatus.txt)

The Han repertoire supplements `Allowed` unified ideographs with unified ideographs listed in `kUnihanCore2020` or `kJIS0213` in the compact extract `Unihan_Selected.txt`. The extract was produced deterministically by `extract_unihan.py` from `Unihan_DictionaryLikeData.txt` (SHA-256 `cce221e3d4719c9fa7f0068d2a86bd0d8f3bf5725a21a77d00fc4f784d5520ed`) and `Unihan_OtherMappings.txt` (SHA-256 `fc7bbb8f923fa1e922a4d421aa15387d1c68250cc5e7619bdf81f575ab38472b`), both from Unicode 18.0.0 `Unihan.zip` whose SHA-256 is `4c93ea9c1f636451729a840978f1667a53886af37ba854fdcce109721c63d43e`. The input manifest pins `Unihan_Selected.txt`. `PropList.txt` identifies unified ideographs. [Unicode 18.0.0 Unihan.zip](https://www.unicode.org/Public/18.0.0/ucd/Unihan.zip) · [Unihan extractor](../../bounded-unicode/tools/extract_unihan.py) · [Unihan_Selected.txt](../../bounded-unicode/tools/ucd-18.0.0/Unihan_Selected.txt) · [PropList.txt](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt) · [Input manifest](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

From the repository root, set `ucd` from `UNICODE_VERSION` and verify the inputs. Keep the same shell for the commands below.

```sh
unicode_version=$(awk -F '"' '/^pub const UNICODE_VERSION: / { print $2 }' bounded-unicode/src/lib.rs)
ucd="bounded-unicode/tools/ucd-$unicode_version"
(cd "$ucd" && sha256sum --strict -c SHA256SUMS.sha256 && sha256sum --strict -c SHA256SUMS)
```

## Change the pinned inputs

For a correction within the pinned release, verify each replacement against that upstream release and keep it in the current input directory.

For a release upgrade, verify the new files against their upstream releases and put them in a matching `bounded-unicode/tools/ucd-<version>/` directory. Update the following together.

- Set `UNICODE_VERSION`, `EMOJI_VERSION` and `CLDR_VERSION` to match the inputs. Update the normalizer generator's version strings, including the headers it writes into `combining_class.rs`, `decomposition.rs` and `composition.rs`. Update the Unicode source note in `tables.rs`. [Version constants in lib.rs](../../bounded-unicode/src/lib.rs) · [`write_tables` in generate.rs](../../bounded-unicode/src/normalization/generate.rs) · [Normalizer tables](../../bounded-unicode/src/normalization/tables.rs)
- Update the gate's checksum directory, the reproducibility tests' input directories, and the conformance, normalization and grapheme corpus paths. Update versioned test names and module comments there. Keep the `unicode-normalization` test dependency on the same Unicode release. [Unicode input checksums in gate.sh](../../scripts/gate.sh) · [Regeneration tests in generated_reproducibility.rs](../tests/generated_reproducibility.rs) · [`data!` and `nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs) · [`whole_and_segmented_nfc_follow_all_five_corpus_columns` in normalization_conformance.rs](../src/profile/tests/normalization_conformance.rs) · [`checks_every_boundary_in_the_unicode_corpus` in grapheme.rs](../../bounded-unicode/src/grapheme.rs) · [Test dependency](../Cargo.toml)
- Update the version labels and data links here, in the policy guide and in the license map. Include `UNICODE-LICENSE.txt` in the input directory. The release workflow reads `UNICODE_VERSION` to locate the notice when it creates and extracts the archive, then compares the extracted notice with the input. [Policy guide](../docs/policies.md) · [License map](../../bounded-unicode/src/normalization/LICENSES.md) · [Package and verify the archive in release.yml](../../.github/workflows/release.yml)
- The inspector reads the version constants when it renders reports. Refresh the versions in `arabic.json` and `bidi.json` and update any expected results that change. Keep rule and pack IDs whose definitions are unchanged, since their behaviour under the new data belongs to the new edition; assign a new ID only where the upgrade changes a definition's algorithm, parameters or lists. Use ICU4X data for the same Unicode release in the independent comparison. [`render.rs`](../src/bin/inspector/render.rs) · [Inspector fixtures](../tests/fixtures/inspector) · [Policy IDs](../docs/policies.md) · [Oracle dependencies](unicode-oracle/Cargo.toml)

When a dependency pin changes, update its lockfile from the repository root on a connected machine. Run the first command for `unicode-normalization` and the second for `icu_properties`.

```sh
cargo update -p unicode-normalization
cargo update --manifest-path text-policy/tools/unicode-oracle/Cargo.toml -p icu_properties
```

Run the locked fetch for each updated lockfile before going offline. [Offline gate fetches](#prepare-the-offline-gate)

After changing inputs, reset `ucd` from the version constant and rebuild both manifests. Add any new input file types to the first `sha256sum` command. Then rerun the checksum verification above.

```sh
unicode_version=$(awk -F '"' '/^pub const UNICODE_VERSION: / { print $2 }' bounded-unicode/src/lib.rs)
ucd="bounded-unicode/tools/ucd-$unicode_version"
(
  set -e
  cd "$ucd"
  export LC_ALL=C
  sha256sum -- *.txt *.xml > SHA256SUMS
  sha256sum SHA256SUMS > SHA256SUMS.sha256
)
```

## Regenerate the tables

After the checksums pass, regenerate from the repository root with the same `ucd` value and run the gate.

```sh
mkdir -p target
(
  set -e
  scratch=$(mktemp -d target/unicode-tables.XXXXXXXX)
  trap 'rm -rf -- "$scratch"' EXIT
  uv run --offline --no-project python -I bounded-unicode/tools/generate_properties.py \
    "$ucd" bounded-unicode/src/generated_properties.rs bounded-unicode/src/generated_scalar_names.rs
  uv run --offline --no-project python -I text-policy/tools/generate_policy.py \
    "$ucd" text-policy/src/generated_properties.rs
  rustc --edition 2024 -O -D warnings bounded-unicode/src/normalization/generate.rs -o "$scratch/generate-normalization"
  "$scratch/generate-normalization" "$ucd" bounded-unicode/src/normalization
  ./scripts/gate.sh
)
```

The gate compares all six regenerated files byte for byte, including the inspector's Unicode names. It checks pack membership for every Unicode scalar, checks normalization and grapheme boundaries against the pinned test data, and exercises field profiles, line breaks and counts through the public API.

## Independent property comparison

`./scripts/gate.sh --full` builds and runs the comparison offline and fails if the build or the comparison fails. Fetch its separately locked dependencies during gate preparation. [Offline gate fetches](#prepare-the-offline-gate)

To run just the comparison from the repository root with the prepared cache, use the data bundled in ICU4X.

```sh
CARGO_HOME="$PWD/target/gate/cargo" CARGO_TARGET_DIR="$PWD/target" \
  cargo run --release --locked --offline --manifest-path text-policy/tools/unicode-oracle/Cargo.toml
```

For every Unicode scalar, the oracle compares four general-category classifications (`Cc`, `Cf`, `Co` and `Cn`) and six binary properties against ICU4X. It excludes the crate's `Tag_Payload`, `Language_Tag` and `Cancel_Tag` flags from the comparison. [`main` in main.rs](unicode-oracle/src/main.rs)
