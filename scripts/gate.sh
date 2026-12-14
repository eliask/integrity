#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

export CARGO_HOME="$PWD/target/gate/cargo"
export CARGO_TARGET_DIR="$PWD/target"
export TMPDIR="$PWD/target/gate/tmp"
export CARGO_NET_OFFLINE=true
export RUSTUP_AUTO_INSTALL=0
mkdir -p -- "$TMPDIR"

# cargo-deny 0.20.2 uses this directory name for the default RustSec URL.
advisory_db=target/gate/advisory-dbs/advisory-db-3157b0e258782691

if [[ ! -d "$CARGO_HOME/registry" || ! -d "$advisory_db/.git" ]]; then
    echo "Prepare the offline gate caches as described in text-policy/tools/README.md." >&2
    exit 1
fi

require_tool() {
    local subcommand=$1 version=$2 banner=$3 actual
    if ! actual=$(cargo "$subcommand" --version 2>/dev/null); then
        printf 'cargo-%s %s is required (missing or failed to report its version).\n' "$subcommand" "$version" >&2
        exit 1
    fi
    if [[ "$actual" != "$banner $version" ]]; then
        printf "cargo-%s %s is required (found '%s').\n" "$subcommand" "$version" "${actual//$'\n'/ }" >&2
        exit 1
    fi
}

require_tool deny 0.20.2 cargo-deny
require_tool vet 0.10.2 cargo-vet
# The pinned cargo audit reports its nested subcommand in the banner.
require_tool audit 0.22.2 cargo-audit-audit

# The dependency policy and the Markdown checks run Python through uv. The policy needs
# Python 3.11 or newer for tomllib.
if ! command -v uv >/dev/null; then
    echo "uv is required for the dependency policy and the Markdown checks." >&2
    exit 1
fi
run_python=(uv run --offline --no-cache --no-project --no-python-downloads --python '>=3.11' python -I)
if ! "${run_python[@]}" -c '' 2>/dev/null; then
    echo "uv found no local Python 3.11 or newer, which the dependency policy needs." >&2
    exit 1
fi

echo "== Paste conformance self-test =="
"${run_python[@]}" paste/tests/conformance.py --self-test

echo "== Unicode input checksums =="
if ! command -v sha256sum >/dev/null; then
    echo "sha256sum is required to verify the Unicode inputs and paste evidence." >&2
    exit 1
fi
(
    cd bounded-unicode/tools/ucd-18.0.0
    sha256sum --strict -c SHA256SUMS.sha256
    sha256sum --strict -c SHA256SUMS
)

echo "== Paste evidence checksums =="
# Paste evidence manifests list paths relative to the repository root.
find paste/evidence -type f -name SHA256SUMS -exec sha256sum --strict -c -- {} +

evidence=paste/evidence/2026-12-10-default-guard.md
recorded=$(awk '/^```sha256sum$/ { block=1; next } /^```$/ { block=0 } block' "$evidence")
actual=$(sha256sum -- paste/mitigations/bash/paste-guard.bash paste/mitigations/zsh/paste-guard.zsh)
if [[ $recorded != "$actual" ]]; then
    printf 'Paste guard checksums differ from %s. Update the measurements and their checksums.\n' "$evidence" >&2
    exit 1
fi

echo "== Policy document digest vectors =="
(
    generated=$(mktemp "$TMPDIR/policy-vectors.XXXXXX")
    trap 'rm -f -- "$generated"' EXIT
    "${run_python[@]}" text-policy/spec/vectors/make_vectors.py "$generated"
    if ! cmp -s -- text-policy/spec/vectors/vectors.json "$generated"; then
        echo "Policy document vectors differ. See text-policy/spec/README.md to regenerate them." >&2
        exit 1
    fi
)

echo "== Dependency policy =="
ignored_advisories=$(
    "${run_python[@]}" - <<'PY'
import json
import subprocess
import tomllib
from pathlib import Path

with open("supply-chain/config.toml", "rb") as file:
    if tomllib.load(file).get("exemptions"):
        raise SystemExit("supply-chain/config.toml: cargo-vet exemptions are forbidden")

with open("ALLOWED_DIRECT_DEPS.toml", "rb") as file:
    allowed = tomllib.load(file)["allowed"]

metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--offline", "--all-features",
    "--format-version", "1",
]))
members = set(metadata["workspace_members"])
root = Path(metadata["workspace_root"])
for package in metadata["packages"]:
    if package["id"] not in members:
        continue
    for dependency in package["dependencies"]:
        name = dependency["name"]
        context = f"{package['name']}: {name}"
        # text-policy delegates general Unicode processing to this workspace member.
        if (
            package["name"] == "text-policy"
            and Path(package["manifest_path"]) == root / "text-policy/Cargo.toml"
            and name == "bounded-unicode"
            and dependency["kind"] is None
            and dependency["source"] is None
            and dependency.get("path") == str(root / "bounded-unicode")
        ):
            continue
        # text-policy-ffi exposes the versioned C ABI and WebAssembly exports over text-policy.
        if (
            package["name"] == "text-policy-ffi"
            and Path(package["manifest_path"]) == root / "text-policy-ffi/Cargo.toml"
            and name == "text-policy"
            and dependency["kind"] is None
            and dependency["source"] is None
            and dependency.get("path") == str(root / "text-policy")
        ):
            continue
        if dependency["kind"] != "dev":
            raise SystemExit(f"{context}: all direct dependencies must be test-only")
        if name not in allowed:
            raise SystemExit(f"{context}: missing from ALLOWED_DIRECT_DEPS.toml")
        if dependency["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise SystemExit(f"{context}: direct dependencies must come from crates.io")

with open("deny.toml", "rb") as file:
    for advisory in tomllib.load(file)["advisories"]["ignore"]:
        print(advisory if isinstance(advisory, str) else advisory["id"])
PY
)
echo "Direct dependency allowlist and zero-exemption policy passed."

echo "== cargo-deny =="
cargo deny --locked --offline check

echo "== cargo-vet =="
cargo vet --locked --frozen --no-minimize-exemptions --cache-dir target/gate/cargo-vet

echo "== cargo-audit =="
audit_args=(--db "$advisory_db" --no-fetch --no-yanked)
if [[ -n "$ignored_advisories" ]]; then
    while IFS= read -r advisory; do
        audit_args+=(--ignore "$advisory")
    done <<< "$ignored_advisories"
fi
cargo audit "${audit_args[@]}"

echo "== Formatting =="
cargo fmt --all -- --check

echo "== Clippy =="
cargo clippy --workspace --locked --offline --all-targets --all-features -- -D warnings
cargo clippy --workspace --locked --offline --no-default-features --all-targets -- -D warnings

echo "== Minimal-feature core checks =="
cargo test -p text-policy --locked --offline --no-default-features --features edition-u18 --lib --test feature_flags

echo "== Tests (including byte-for-byte Unicode table regeneration) =="
catalogue_tests=$(mktemp "$TMPDIR/catalogue-tests.XXXXXX")
trap 'rm -f -- "$catalogue_tests"' EXIT
# Keep Cargo's executable-to-source mapping with the test results for the catalogue.
cargo test --workspace --locked --offline --message-format=json-render-diagnostics 2>&1 \
    | tee "$catalogue_tests" | sed -u '/^{"reason":/d'

echo "== FFI native library, C11 smoke, and Python ctypes bindings =="
cargo build -p text-policy-ffi --locked --offline
if command -v gcc >/dev/null; then
    (
        c_smoke_bin=$(mktemp "$TMPDIR/c_smoke.XXXXXX")
        trap 'rm -f -- "$c_smoke_bin"' EXIT
        ffi_lib="target/debug/libtext_policy_ffi.so"
        if [[ -f "target/debug/libtext_policy_ffi.dylib" ]]; then
            ffi_lib="target/debug/libtext_policy_ffi.dylib"
        fi
        gcc -std=c11 -Wall -Wextra -Werror -Itext-policy-ffi/include \
            text-policy-ffi/tests/c_smoke.c "$ffi_lib" \
            -Wl,-rpath,"$PWD/target/debug" -o "$c_smoke_bin"
        "$c_smoke_bin"
    )
else
    echo "Skipped C11 smoke test because gcc is not installed."
fi
if command -v g++ >/dev/null; then
    (
        cpp_smoke_bin=$(mktemp "$TMPDIR/cpp_smoke.XXXXXX")
        trap 'rm -f -- "$cpp_smoke_bin"' EXIT
        ffi_lib="target/debug/libtext_policy_ffi.so"
        if [[ -f "target/debug/libtext_policy_ffi.dylib" ]]; then
            ffi_lib="target/debug/libtext_policy_ffi.dylib"
        fi
        g++ -std=c++17 -Wall -Wextra -Werror -Itext-policy-ffi/include \
            text-policy-ffi/tests/cpp_smoke.cpp "$ffi_lib" \
            -Wl,-rpath,"$PWD/target/debug" -o "$cpp_smoke_bin"
        "$cpp_smoke_bin"
    )
else
    echo "Skipped C++17 smoke test because g++ is not installed."
fi
"${run_python[@]}" text-policy-ffi/bindings/python/test_text_policy.py -v

echo "== WebAssembly build and JS/WASM bindings =="
if command -v rustup >/dev/null && rustup target list --installed | grep -qx 'wasm32-unknown-unknown'; then
    cargo build -p text-policy-ffi --target wasm32-unknown-unknown --release --locked --offline
    if command -v node >/dev/null; then
        node --test text-policy-ffi/bindings/js/test.mjs
    else
        echo "Skipped JS/WASM tests because node is not installed."
    fi
else
    echo "Skipped WASM build and JS/WASM tests because wasm32-unknown-unknown target is not installed."
fi

echo "== ICU4X property comparison =="
oracle=text-policy/tools/unicode-oracle
icu_version=$(sed -n '/^name = "icu_properties"$/{n;s/^version = "\(.*\)"$/\1/p;}' "$oracle/Cargo.lock")
if compgen -G "$CARGO_HOME/registry/cache/*/icu_properties-$icu_version.crate" >/dev/null; then
    cargo run --release --locked --offline --manifest-path "$oracle/Cargo.toml"
else
    echo "Skipped the ICU4X comparison because icu_properties $icu_version is missing from the offline Cargo cache."
fi

echo "== Markdown checks =="
"${run_python[@]}" scripts/check-paste-tables.py
"${run_python[@]}" scripts/check-md-links.py
for test_script in scripts/test-*.py; do
    printf '== %s ==\n' "$test_script" | tee -a "$catalogue_tests"
    "${run_python[@]}" "$test_script" -v 2>&1 | tee -a "$catalogue_tests"
done
"${run_python[@]}" scripts/check-catalogue.py --test-results "$catalogue_tests"

echo "Gate passed."
