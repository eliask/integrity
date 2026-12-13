# Verify and regenerate the Unicode tables

Run `./scripts/gate.sh` from the repository root to verify the pinned data and reproduce the Rust tables offline. For a release upgrade, update the data paths and reported versions together before regenerating.

## Prepare the offline gate

Run these commands from the repository root on a connected machine. Put `uv`, local Python 3.11 or newer, and `sha256sum` on `PATH`. The gate keeps its caches under `target/gate/`, where cargo-deny and cargo-audit share one RustSec advisory database.

```sh
rustup toolchain install 1.95.0 --profile minimal --component rustfmt,clippy --no-self-update
cargo install --locked --version 0.20.2 cargo-deny
cargo install --locked --version 0.10.2 cargo-vet
cargo install --locked --version 0.22.2 cargo-audit
CARGO_HOME="$PWD/target/gate/cargo" cargo fetch --locked
CARGO_HOME="$PWD/target/gate/cargo" cargo fetch --locked --manifest-path text-policy/tools/unicode-oracle/Cargo.toml
cargo deny --locked fetch db
mkdir -p target/gate/cargo-vet
```

The cargo-vet cache can start empty because the gate uses the checked-in audits and imports in locked mode. Refresh the advisory database with `cargo deny --locked fetch db` while connected. [Audit imports](../../supply-chain/imports.lock)

For an offline machine, copy `target/gate/` from a checkout prepared with the same workspace and oracle lockfiles and a current advisory database. Put the same tools on `PATH`.

Run `./scripts/gate.sh` after preparation.

## Verify the pinned inputs

`SHA256SUMS` pins the Unicode 18.0.0 and Emoji 18.0 files, the CLDR 49 locale data, the variation registry and the Unicode notice. `SHA256SUMS.sha256` pins the manifest itself. The gate checks both before building. The local `DerivedJoiningType.txt` comes from the UCD release's `extracted/` directory. [Input manifest](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS) · [Unicode 18 data](https://www.unicode.org/Public/18.0.0/) · [CLDR 49](https://cldr.unicode.org/downloads/cldr-49)

The writing-system tables use `Scripts.txt` for primary scripts and `ScriptExtensions.txt` for the scripts that can use a character. `PropertyValueAliases.txt` maps the long and short script names. `UnicodeData.txt` provides letter and mark categories and decompositions, and `DerivedCoreProperties.txt` provides default ignorables. The independent repertoire test also reads the ASCII whitespace property from `PropList.txt`. [Scripts.txt](../../bounded-unicode/tools/ucd-18.0.0/Scripts.txt) · [ScriptExtensions.txt](../../bounded-unicode/tools/ucd-18.0.0/ScriptExtensions.txt) · [PropertyValueAliases.txt](../../bounded-unicode/tools/ucd-18.0.0/PropertyValueAliases.txt) · [Unicode 18 source for script aliases](https://www.unicode.org/Public/18.0.0/ucd/PropertyValueAliases.txt) · [Repertoire test](../src/profile/tests/repertoire.rs)

The limited packs use `IdentifierStatus.txt` for the default letter rule. The generator reports each character added or removed relative to that rule, with counts per pack. The baseline uses `L*` letters marked `Allowed` and applies the decomposition exclusions. The report covers the Han letter number rule, the Unihan selector and the reviewed orthography additions. The file identifies itself as UTS #39 18.0.0. It came from Unicode Security's `latest/` directory on 2026-12-12 because the versioned 18.0.0 path returned HTTP 404. [Pack policy](../docs/policies.md#writing-system-packs) · [Unicode Security download](https://www.unicode.org/Public/security/latest/) · [IdentifierStatus.txt](../../bounded-unicode/tools/ucd-18.0.0/IdentifierStatus.txt)

The Han repertoire supplements `Allowed` unified ideographs with unified ideographs listed in `kUnihanCore2020` from `Unihan_DictionaryLikeData.txt` or `kJIS0213` from `Unihan_OtherMappings.txt`. Both files were extracted from Unicode 18.0.0 `Unihan.zip`, whose SHA-256 is `4c93ea9c1f636451729a840978f1667a53886af37ba854fdcce109721c63d43e`. The input manifest pins both files. `PropList.txt` identifies unified ideographs. [Unicode 18.0.0 Unihan.zip](https://www.unicode.org/Public/18.0.0/ucd/Unihan.zip) · [Unihan_DictionaryLikeData.txt](../../bounded-unicode/tools/ucd-18.0.0/Unihan_DictionaryLikeData.txt) · [Unihan_OtherMappings.txt](../../bounded-unicode/tools/ucd-18.0.0/Unihan_OtherMappings.txt) · [PropList.txt](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt) · [Input manifest](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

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
- The inspector reads the version constants when it renders reports. Refresh the versions in `arabic.json`, `bidi.json` and `tags.json` and update any expected results that change. Assign new IDs for rules whose match or edit behavior changes. Use ICU4X data for the same Unicode release in the independent comparison. [`scan` and `target` in render.rs](../src/bin/inspector/render.rs) · [Inspector fixtures](../tests/fixtures/inspector) · [Policy IDs](../docs/policies.md) · [Oracle dependencies](unicode-oracle/Cargo.toml)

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
    "$ucd" bounded-unicode/src/generated_properties.rs
  uv run --offline --no-project python -I text-policy/tools/generate_policy.py \
    "$ucd" text-policy/src/generated_properties.rs text-policy/src/bin/inspector/generated_names.rs
  rustc --edition 2024 -O -D warnings bounded-unicode/src/normalization/generate.rs -o "$scratch/generate-normalization"
  "$scratch/generate-normalization" "$ucd" bounded-unicode/src/normalization
  ./scripts/gate.sh
)
```

The gate compares all six regenerated files byte for byte, including the inspector's Unicode names. It checks pack membership for every Unicode scalar, checks normalization and grapheme boundaries against the pinned test data, and exercises field profiles, line breaks and counts through the public API.

## Compare destination presets

From the repository root, run the comparisons with `uv`, local Python 3.11 or newer, Ruby 4.0.10 with RubyGems and YAML support, and the pinned Rust toolchain. Prepare the Cargo build cache first. The runner needs network access to fetch checksum-verified source snapshots and vectors. It checks dated preset IDs locally and removes its downloads from `target/` when done. [Offline gate preparation](#prepare-the-offline-gate) · [Preset rules and results](../docs/destinations.md#destination-conformance)

```sh
UV_NO_CACHE=1 uv run --offline --no-project python -I text-policy/tools/conformance/check.py
```

Append destination names such as `mastodon x` to run a subset. The runner reports each comparison count and exits nonzero for disagreements or missing inputs. A full run exits 1 because the Mastodon count differs in the recorded cases. The GitHub comparison checks the published request schema, including issue edits. Hacker News and LinkedIn have no locally runnable oracle for their modern write limits. The repository gate runs the hand-written preset tests.

## Verify the X runtime tables

Download the two pinned npm archives to scratch under `target/` and run the generator. It verifies both SHA-256 digests before reading either archive. Compare its output with `data.rs`. A counting change requires a new preset ID. [X tables in data.rs](../src/profile/x/data.rs)

```sh
(
  set -e
  mkdir -p target
  scratch=$(mktemp -d target/x-data.XXXXXXXX)
  trap 'rm -rf -- "$scratch"' EXIT
  curl -fsSL https://registry.npmjs.org/twitter-text/-/twitter-text-3.1.0.tgz -o "$scratch/twitter-text.tgz"
  curl -fsSL https://registry.npmjs.org/twemoji-parser/-/twemoji-parser-11.0.2.tgz -o "$scratch/twemoji-parser.tgz"
  uv run --offline --no-project python -I text-policy/tools/generate_x_data.py \
    "$scratch/twitter-text.tgz" "$scratch/twemoji-parser.tgz" "$scratch/data.rs"
  cmp "$scratch/data.rs" text-policy/src/profile/x/data.rs
)
```

## Independent property comparison

The gate builds and runs the comparison offline when its Cargo cache contains the locked `icu_properties` crate. If that crate is absent, the gate prints that the comparison was skipped. If the crate is present and the build or comparison fails, the gate fails. Fetch the separately locked dependencies during gate preparation. [Offline gate fetches](#prepare-the-offline-gate)

To run just the comparison from the repository root with the prepared cache, use the data bundled in ICU4X.

```sh
CARGO_HOME="$PWD/target/gate/cargo" CARGO_TARGET_DIR="$PWD/target" \
  cargo run --release --locked --offline --manifest-path text-policy/tools/unicode-oracle/Cargo.toml
```

For every Unicode scalar, the oracle compares four general-category classifications (`Cc`, `Cf`, `Co` and `Cn`) and six binary properties against ICU4X. It excludes the crate's `Tag_Payload`, `Language_Tag` and `Cancel_Tag` flags from the comparison. [`main` in main.rs](unicode-oracle/src/main.rs)
