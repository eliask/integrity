# Verify and regenerate the Unicode tables

Run `./scripts/gate.sh` from the repository root to verify the pinned data and reproduce the Rust tables offline. Each edition has its own input directory and generated tables; a Unicode release arrives as a new edition beside the existing ones.

## Prepare the offline gate

Run these commands from the repository root on a connected machine. Put `uv`, local Python 3.11 or newer, `sha256sum`, Node.js 22 or newer, Chromium, `gcc`, `g++` and `valgrind` on `PATH`. The gate stops at the start if any is missing. The gate keeps its caches under `target/gate/`.

```sh
rustup toolchain install 1.95.0 --profile minimal --component rustfmt,clippy --target wasm32-unknown-unknown --no-self-update
CARGO_HOME="$PWD/target/gate/cargo" cargo fetch --locked
uv run --no-project --with markdown-it-py==4.3.0 --with mdurl==0.1.2 python -I -c ''
```

The last command puts markdown-it-py, which the destination results use to parse Markdown again, in uv's cache. Run `./scripts/gate.sh` after preparation. It checks every commit's work, and CI runs it on each push to master.

`./scripts/gate.sh --full` adds the slow checks: RustSec advisories through cargo-deny 0.20.2, the ICU4X comparison below, the behaviour digests of every assigned scalar in context, worst-case growth up to the input caps, and the edition matrix, which builds every binding with a test-only second edition installed beside, instead of and half beside edition 1 and checks that no pinned policy changes meaning. [Edition matrix](../tests/edition-matrix/run.py) Run it after regenerating the Unicode tables, after changing how the engine matches, repairs or allocates, and before a release; CI runs it for release tags and manual runs. Prepare it with cargo-deny on `PATH` (a release binary or `cargo install --locked --version 0.20.2 cargo-deny`) and:

```sh
CARGO_HOME="$PWD/target/gate/cargo" cargo fetch --locked --manifest-path text-policy/tools/unicode-oracle/Cargo.toml
cargo deny --locked fetch db
```

For an offline machine, copy `target/gate/` from a checkout prepared with the same lockfiles and, for `--full`, a current advisory database.

## Verify the pinned inputs

Each edition's input directory, such as `bounded-unicode/tools/ucd-18.0.0/`, holds the upstream files and `edition.json`, which names the edition and gives its versions, algorithm revisions and the counts the generators check. In that directory, `SHA256SUMS` pins the Unicode 18.0.0 and Emoji 18.0 files, the CLDR 49 locale data, the variation registry and the Unicode notice. `SHA256SUMS.sha256` pins the manifest itself. The gate checks both before building. The local `DerivedJoiningType.txt` comes from the UCD release's `extracted/` directory. [Input manifest](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS) · [Unicode 18 data](https://www.unicode.org/Public/18.0.0/) · [CLDR 49](https://cldr.unicode.org/downloads/cldr-49)

The writing-system tables use `Scripts.txt` for primary scripts and `ScriptExtensions.txt` for the scripts that can use a character. `PropertyValueAliases.txt` maps the long and short script names. `UnicodeData.txt` provides letter and mark categories and decompositions, and `DerivedCoreProperties.txt` provides default ignorables. The independent repertoire test also reads the ASCII whitespace property from `PropList.txt`. [Scripts.txt](../../bounded-unicode/tools/ucd-18.0.0/Scripts.txt) · [ScriptExtensions.txt](../../bounded-unicode/tools/ucd-18.0.0/ScriptExtensions.txt) · [PropertyValueAliases.txt](../../bounded-unicode/tools/ucd-18.0.0/PropertyValueAliases.txt) · [Unicode 18 source for script aliases](https://www.unicode.org/Public/18.0.0/ucd/PropertyValueAliases.txt) · [Repertoire test](../src/profile/tests/repertoire.rs)

The Greek, Cyrillic and East Asian packs use `IdentifierStatus.txt` for the default letter rule. The generator reports each character added or removed relative to that rule, with counts per pack. The baseline uses `L*` letters marked `Allowed` and applies the decomposition exclusions. The report covers the Han letter number rule, the Unihan selector and the reviewed orthography additions. The file identifies itself as UTS #39 18.0.0. It came from Unicode Security's `latest/` directory on 2026-12-12 because the versioned 18.0.0 path returned HTTP 404. [Pack policy](../docs/policies.md#writing-system-packs) · [Unicode Security download](https://www.unicode.org/Public/security/latest/) · [IdentifierStatus.txt](../../bounded-unicode/tools/ucd-18.0.0/IdentifierStatus.txt)

The Han repertoire supplements `Allowed` unified ideographs with unified ideographs listed in `kUnihanCore2020` or `kJIS0213` in the compact extract `Unihan_Selected.txt`. The extract was produced deterministically by `extract_unihan.py` from `Unihan_DictionaryLikeData.txt` (SHA-256 `cce221e3d4719c9fa7f0068d2a86bd0d8f3bf5725a21a77d00fc4f784d5520ed`) and `Unihan_OtherMappings.txt` (SHA-256 `fc7bbb8f923fa1e922a4d421aa15387d1c68250cc5e7619bdf81f575ab38472b`), both from Unicode 18.0.0 `Unihan.zip` whose SHA-256 is `4c93ea9c1f636451729a840978f1667a53886af37ba854fdcce109721c63d43e`. The input manifest pins `Unihan_Selected.txt`. `PropList.txt` identifies unified ideographs. [Unicode 18.0.0 Unihan.zip](https://www.unicode.org/Public/18.0.0/ucd/Unihan.zip) · [Unihan extractor](../../bounded-unicode/tools/extract_unihan.py) · [Unihan_Selected.txt](../../bounded-unicode/tools/ucd-18.0.0/Unihan_Selected.txt) · [PropList.txt](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt) · [Input manifest](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

From the repository root, set `ucd` to the edition's input directory and verify the inputs. Keep the same shell for the commands below.

```sh
ucd=bounded-unicode/tools/ucd-18.0.0
(cd "$ucd" && sha256sum --strict -c SHA256SUMS.sha256 && sha256sum --strict -c SHA256SUMS)
```

## Change the pinned inputs

For a correction within an edition's release, verify each replacement against that upstream release and keep it in the edition's input directory. A correction changes the edition's manifest digest, so it is only possible before the edition ships.

To add an edition, verify the new files against their upstream releases and put them, with `UNICODE-LICENSE.txt`, in a new `bounded-unicode/tools/ucd-<version>/` directory. Then update the following together. The existing editions and their tables stay as they are.

- Write the directory's `edition.json`: the edition ID, the Unicode, Emoji and CLDR versions, the algorithm revisions and the generator counts. A generator stops with the count it found when one differs; check that the change is expected before recording it.
- Generate the edition's tables into new modules, such as `generated_properties_u19.rs`, with the commands under [Regenerate the tables](#regenerate-the-tables). Run the normalization generator into a scratch directory: when its output matches the committed tables, the edition shares them and their feature gate in `tables.rs` widens to include the edition; otherwise the edition needs its own normalization modules. The transform tables in `src/transform/compat/tables.rs` serve edition 1 only, so `nfkc` and `fold-width` need the new edition's own module before they run under it. [Normalizer tables](../../bounded-unicode/src/normalization/tables.rs)
- In bounded-unicode, add an `edition-<name>` Cargo feature, the generated modules, the name and anatomy table statics, a backend static made with `edition_backend!` and an `Edition` constant, following the edition-1 ones. [Backends in lib.rs](../../bounded-unicode/src/lib.rs)
- In text-policy, add a feature that enables bounded-unicode's, the generated module, and an `install!` entry, an `INSTALLED` entry and a `KNOWN` entry in the registry, oldest first. The newest installed edition is the default for short policies and builders. Compilation stops if the policy tables and the Unicode backend are for different editions. [Installed editions](../src/editions.rs)
- Add the feature to `text-policy-ffi` and to the debugger's dependencies. The browser extension keeps its pinned edition until `EDITION` in its inspector and `EDITION_FEATURE` in its build script change together. [FFI features](../../text-policy-ffi/Cargo.toml) · [Extension inspector](../../browser-extension/src/inspect.mjs) · [Extension build](../../scripts/build-extension.py)
- Add the installations the new edition makes possible to the edition matrix, so it checks every supported nonempty combination of editions; keep the fixture edition, which stands for the next one. [cases.json](../tests/edition-matrix/cases.json) · [Fixture edition](../tests/edition-matrix/fixture.py)
- Add reproducibility tests for the new directory, a `coverage/<edition>/` record and conformance and normalization tests on its test data. Vectors and fixtures that rely on the default edition, such as short policies and inspector reports without `--edition`, follow the newest edition and change with it. Keep the `unicode-normalization` test dependency on the release of the edition whose normalization tables it checks. [Regeneration tests in generated_reproducibility.rs](../tests/generated_reproducibility.rs) · [`data!` and `nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs) · [Test dependency](../Cargo.toml)
- Update the version labels and data links here, in the policy guide and in the license map. The release workflow packages every input directory's `UNICODE-LICENSE.txt`. Keep rule and pack IDs whose definitions are unchanged, since their behaviour under the new data belongs to the new edition; assign a new ID only where the edition changes a definition's algorithm, parameters or lists. Use ICU4X data for the same Unicode release in the independent comparison. [Policy guide](../docs/policies.md) · [License map](../../bounded-unicode/src/normalization/LICENSES.md) · [release.yml](../../.github/workflows/release.yml) · [Policy IDs](../docs/policies.md) · [Oracle dependencies](unicode-oracle/Cargo.toml)

When a dependency pin changes, update its lockfile from the repository root on a connected machine. Run the first command for `unicode-normalization` and the second for `icu_properties`.

```sh
cargo update -p unicode-normalization
cargo update --manifest-path text-policy/tools/unicode-oracle/Cargo.toml -p icu_properties
```

Run the locked fetch for each updated lockfile before going offline. [Offline gate fetches](#prepare-the-offline-gate)

After changing inputs, rebuild both manifests of the edition's directory in `ucd`. Add any new input file types to the first `sha256sum` command. Then rerun the checksum verification above.

```sh
(
  set -e
  cd "$ucd"
  export LC_ALL=C
  sha256sum -- *.txt *.xml > SHA256SUMS
  sha256sum SHA256SUMS > SHA256SUMS.sha256
)
```

## Regenerate the tables

After the checksums pass, regenerate from the repository root with the same `ucd` value and run the gate. The commands write edition 1's modules; another edition writes its own module files.

```sh
mkdir -p target
(
  set -e
  scratch=$(mktemp -d target/unicode-tables.XXXXXXXX)
  trap 'rm -rf -- "$scratch"' EXIT
  uv run --offline --no-project python -I bounded-unicode/tools/generate_properties.py \
    "$ucd" bounded-unicode/src/generated_properties.rs bounded-unicode/src/generated_scalar_names.rs \
    bounded-unicode/src/generated_anatomy.rs
  uv run --offline --no-project python -I text-policy/tools/generate_policy.py \
    "$ucd" text-policy/src/generated_properties.rs text-policy/src/transform/compat/tables.rs
  rustc --edition 2024 -O -D warnings bounded-unicode/src/normalization/generate.rs -o "$scratch/generate-normalization"
  "$scratch/generate-normalization" "$ucd" bounded-unicode/src/normalization
  ./scripts/gate.sh
)
```

The gate compares all eight regenerated files byte for byte, including the inspector's Unicode names and the compatibility mappings of the `nfkc` and `fold-width` transforms. It checks pack membership for every Unicode scalar, checks normalization and grapheme boundaries against the pinned test data, and exercises field profiles, line breaks and counts through the public API. [Compatibility tables](../docs/cleaning.md#compatibility-tables)

## Check a rule, pack or preset change against the battery

Run the battery after every change to a rule, pack or preset, and commit its updated outcomes with the change. It admits three kinds of text at once, so a change cannot fix one side and silently break another, and it fails when any outcome differs from the recorded one:

- **Threats:** attack samples and planted CI files, written as U+XXXX in [cases.json](battery/cases.json). Each lists the presets under which it must not pass unchanged.
- **Usage:** the FLORES-200 sentences per language, under `prose` and `source` and under `prose` with the language's packs; the hand-made names per language under `label`, with and without packs; the constructed Japanese labels and posts; and the benign samples, each with the presets it must pass.
- **Expected outcomes:** every refusal and repair, per preset and pack combination, in [expected.json](battery/expected.json). A difference prints each sentence, name or sample that flipped, from what to what, and the counts per language with their denominators.

It runs offline, outside CI, and reads the corpus that `corpus/prepare.py` writes, which it checks against its SHA-256. From the repository root:

```sh
uv run --offline --no-project python -I text-policy/tools/corpus/prepare.py
uv run --offline --no-project python -I text-policy/tools/battery/run.py
```

Exit status 2 means a threat passed unchanged or a usage sample was refused: fix the change. Exit status 1 means outcomes differ from the record: read every flip, and if each is intended, record the new outcomes with `--write`, which refuses while any threat or usage check fails, and give the reasons in the commit message. The battery's evaluator is the `battery_runner` example, built from this checkout. [run.py](battery/run.py) · [runner.rs](battery/runner.rs)

## Check the packs against CLDR

The writing-system packs take the letters, spellings and punctuation of the languages they serve from CLDR 49's exemplars, through the extract [exemplars.txt](cldr/exemplars.txt) that the table generator reads. Run the check after changing a pack, the extract or its [exclusions](cldr/exclusions.toml), and after a CLDR upgrade. It fails when the extract differs from the pinned CLDR 49 zip, when the inspector built from this checkout refuses an exemplar or number symbol, in NFC, NFD or upper case, that no exclusion explains, or when an excluded one passes. It runs offline, outside CI, and reads the zip that the lookalike fetcher caches under its SHA-256. From the repository root:

```sh
uv run --no-project python -I text-policy/tools/lookalike/fetch.py
cargo build --release --locked --offline -p text-policy --bin text-inspect
uv run --offline --no-project python -I text-policy/tools/cldr/check.py
```

After a CLDR upgrade, pin the new zip in [sources.toml](lookalike/sources.toml), rewrite the extract with `check.py --write`, regenerate the tables and read every change to the packs in the generator's report. [check.py](cldr/check.py)

## Measure field policies on real values

Run the fields check after changing a rule, pack or preset that a field uses, and before changing a field's default policy. It checks real values of twelve kinds of field, such as person names, email subjects, Stack Exchange posts, commit messages and chatbot turns, under their policies and the review, and fails while any refused sample or repair class has no disposition in [dispositions.toml](fields/dispositions.toml); read the new samples in `target/fields/work/findings/` and add or correct a disposition. It rewrites the tables of [What field policies do to real values](../docs/evidence/corpus/fields.md) and its summary. It runs outside CI. The first command downloads the sources pinned in [sources.toml](fields/sources.toml) by SHA-256 and installs the locked parquet reader; the last reads them only inside a Podman container with no network. From the repository root:

```sh
uv run --no-project python -I text-policy/tools/fields/fields.py fetch --cache DIR
cargo build --release --locked --offline -p text-policy --bin text-inspect
uv run --offline --no-project python -I text-policy/tools/fields/fields.py run --cache DIR --repo-corpus ROOT
```

`ROOT` is the repo corpus root that [repo_corpus.py](repo-corpus/repo_corpus.py) `run --root` cloned into. Samples and per-sample results stay under `target/fields/work/`, since the Enron and WildChat samples hold personal data. [fields.py](fields/fields.py)

## Independent property comparison

`./scripts/gate.sh --full` builds and runs the comparison offline and fails if the build or the comparison fails. Fetch its separately locked dependencies during gate preparation. [Offline gate fetches](#prepare-the-offline-gate)

To run just the comparison from the repository root with the prepared cache, use the data bundled in ICU4X.

```sh
CARGO_HOME="$PWD/target/gate/cargo" CARGO_TARGET_DIR="$PWD/target" \
  cargo run --release --locked --offline --manifest-path text-policy/tools/unicode-oracle/Cargo.toml
```

For every Unicode scalar, the oracle compares four general-category classifications (`Cc`, `Cf`, `Co` and `Cn`) and six binary properties against ICU4X. It excludes the crate's `Tag_Payload`, `Language_Tag` and `Cancel_Tag` flags from the comparison. [`main` in main.rs](unicode-oracle/src/main.rs)
