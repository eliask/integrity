#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

# --full adds the slow checks: RustSec advisories, which change when advisories are published, the
# ICU4X comparison, which matters when Unicode data changes, the behaviour digests of every assigned
# scalar in context, worst-case growth up to the 512 KiB and 524,288-unit caps, and the edition
# matrix, which builds every binding with a test-only second edition beside, instead of and half
# beside edition 1.
full=false
case "${1:-}" in
    "") ;;
    --full) full=true ;;
    *) echo "Usage: $0 [--full]" >&2; exit 2 ;;
esac

export CARGO_HOME="$PWD/target/gate/cargo"
export CARGO_TARGET_DIR="$PWD/target"
export TMPDIR="$PWD/target/gate/tmp"
export CARGO_NET_OFFLINE=true
export RUSTUP_AUTO_INSTALL=0
mkdir -p -- "$TMPDIR"

# cargo-deny 0.20.2 uses this directory name for the default RustSec URL.
advisory_db=target/gate/advisory-dbs/advisory-db-3157b0e258782691

if [[ ! -d "$CARGO_HOME/registry" ]] || { $full && [[ ! -d "$advisory_db/.git" ]]; }; then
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

if $full; then
    require_tool deny 0.20.2 cargo-deny
fi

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
# The destination results rerun their CommonMark parse with the pinned markdown-it-py, which comes
# from uv's cache.
run_destinations=(uv run --offline --no-project --no-python-downloads --python '>=3.11'
    --with markdown-it-py==4.3.0 --with mdurl==0.1.2 python -I)
if ! "${run_destinations[@]}" -c 'import markdown_it' 2>/dev/null; then
    echo "markdown-it-py 4.3.0 is missing from uv's cache. While connected, run:" >&2
    echo "  uv run --no-project --with markdown-it-py==4.3.0 --with mdurl==0.1.2 python -I -c ''" >&2
    exit 1
fi

# The JavaScript bindings, the browser extension and the debugger are built for WebAssembly and
# tested under Node.js. The debugger's browser tests drive headless Chromium through the
# WebSocket client that Node.js 22 made built in.
if ! command -v node >/dev/null; then
    echo "node is required for the policy vector cross-check and the WebAssembly and debugger tests." >&2
    exit 1
fi
if ! node -e 'process.exit(typeof WebSocket === "function" ? 0 : 1)'; then
    printf 'Node.js 22 or newer is required for the debugger browser tests (found %s).\n' "$(node --version)" >&2
    exit 1
fi
if ! node --input-type=module -e '
    import { requireChromiumBinary } from "./web/tests/chromium.mjs";
    try { requireChromiumBinary(); } catch (error) { console.error(error.message); process.exit(1); }
'; then
    exit 1
fi
if ! { command -v rustup >/dev/null && rustup target list --installed | grep -qx wasm32-unknown-unknown; }; then
    echo "The wasm32-unknown-unknown Rust target is required: rustup target add wasm32-unknown-unknown" >&2
    exit 1
fi
for compiler in gcc g++; do
    if ! command -v "$compiler" >/dev/null; then
        echo "$compiler is required for the C11 and C++17 FFI smoke tests." >&2
        exit 1
    fi
done

echo "== Paste conformance self-test =="
"${run_python[@]}" paste/tests/conformance.py --self-test

echo "== Unicode input checksums =="
if ! command -v sha256sum >/dev/null; then
    echo "sha256sum is required to verify the Unicode inputs and paste evidence." >&2
    exit 1
fi
# One input directory per edition.
for ucd in bounded-unicode/tools/ucd-*/; do
    (
        cd "$ucd"
        sha256sum --strict -c SHA256SUMS.sha256
        sha256sum --strict -c SHA256SUMS
    )
done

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

echo "== Edition manifest and policy string vectors =="
(
    generated=$(mktemp "$TMPDIR/policy-vectors.XXXXXX")
    trap 'rm -f -- "$generated"' EXIT
    "${run_python[@]}" text-policy/spec/vectors/make_vectors.py "$generated"
    if ! cmp -s -- text-policy/spec/vectors/vectors.json "$generated"; then
        echo "Edition manifest and policy string vectors differ. See text-policy/spec/README.md to regenerate them." >&2
        exit 1
    fi
)
# An independent Node.js reader and writer checks the edition digest and the policy string vectors.
node text-policy/spec/vectors/verify_vectors.mjs

echo "== Dependency policy =="
"${run_python[@]}" - <<'PY'
import json
import subprocess
import tomllib
from pathlib import Path

CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
with open("ALLOWED_DEPS.toml", "rb") as file:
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
        # text-policy-debugger exposes the Protocol 0.5 debugger bridge over bounded-unicode and text-policy.
        if (
            package["name"] == "text-policy-debugger"
            and Path(package["manifest_path"]) == root / "text-policy-debugger/Cargo.toml"
            and name in {"bounded-unicode", "text-policy"}
            and dependency["kind"] is None
            and dependency["source"] is None
            and dependency.get("path") == str(root / name)
        ):
            continue
        if dependency["kind"] != "dev":
            raise SystemExit(f"{context}: all direct dependencies must be test-only")
        if not allowed.get(name, {}).get("direct"):
            raise SystemExit(f"{context}: missing from ALLOWED_DEPS.toml as a direct dependency")
        if dependency["source"] != CRATES_IO:
            raise SystemExit(f"{context}: direct dependencies must come from crates.io")

# Every package outside the workspace, transitive ones included, is listed at its locked version.
with open("Cargo.lock", "rb") as file:
    packages = tomllib.load(file)["package"]
locked = {}
for package in packages:
    if "source" not in package:
        continue  # a workspace path crate
    name = package["name"]
    if package["source"] != CRATES_IO or "checksum" not in package:
        raise SystemExit(f"Cargo.lock: {name} must come from crates.io with a checksum")
    if name in locked:
        raise SystemExit(f"Cargo.lock: {name} is locked at two versions")
    locked[name] = package["version"]
listed = {name: spec["version"] for name, spec in allowed.items()}
if locked != listed:
    raise SystemExit(f"Cargo.lock has {sorted(locked.items())}, ALLOWED_DEPS.toml lists {sorted(listed.items())}")
PY
echo "Dependency allowlist passed."

if $full; then
    echo "== cargo-deny =="
    cargo deny --locked --offline check
fi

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
# The C ABI only grows by addition: the exported symbols, the struct layouts and the header as C11
# and C++17 against the committed tables. Only the packaged library has a SONAME, which
# scripts/package-release.py sets and checks.
"${run_python[@]}" text-policy-ffi/abi/check_abi.py --self-test
# The per-target layout check that release.yml and ci.yml run on each runner, here on this host,
# so a change to check_abi.py's comparison cannot break it unseen.
"${run_python[@]}" packaging/check-layout.py x86_64-unknown-linux-gnu
if [[ -f target/debug/libtext_policy_ffi.so ]]; then
    "${run_python[@]}" text-policy-ffi/abi/check_abi.py target/debug/libtext_policy_ffi.so
fi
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
# The C contract from C: the text writers, refusal enumeration, eager binding against stand-ins for
# later compatible libraries, and the guide's C example under the sanitizers.
"${run_python[@]}" text-policy-ffi/tests/check_c.py target/debug/libtext_policy_ffi.so
"${run_python[@]}" text-policy-ffi/bindings/python/test_text_policy.py -v

echo "== WebAssembly build and JS/WASM bindings =="
cargo build -p text-policy-ffi --target wasm32-unknown-unknown --release --locked --offline
node --test text-policy-ffi/bindings/js/test.mjs

echo "== Browser extension package and engine tests =="
"${run_python[@]}" scripts/build-extension.py
node --test browser-extension/tests/*.test.mjs

# The release build the Pages workflow deploys; the tests assemble the site from it.
echo "== Debugger WebAssembly build and web tests =="
cargo build -p text-policy-debugger --target wasm32-unknown-unknown --release --locked --offline
for module in web/shared/*.mjs web/debugger/*.mjs web/debugger/parts/*.mjs web/tests/*.mjs; do
    node --check "$module"
done
# Render with CI's fonts (DejaVu Sans) so local layout checks match GitHub's.
FONTCONFIG_FILE="$PWD/web/tests/fonts.conf" node --test web/tests/*.test.mjs

if $full; then
    echo "== ICU4X property comparison =="
    cargo run --release --locked --offline --manifest-path text-policy/tools/unicode-oracle/Cargo.toml

    echo "== Behaviour digests in context and worst-case growth at the cap =="
    cargo test -p text-policy --release --locked --offline --test behaviour_digests --test worst_case \
        -- --ignored --nocapture
    node browser-extension/tests/worst-case.mjs

    # Pinned strings from every binding load with the same meaning in every binding, and adding,
    # combining or half installing an edition changes no pinned string's results.
    echo "== Edition matrix =="
    "${run_python[@]}" text-policy/tests/edition-matrix/run.py

    # The release packages build from this tree, install outside it and print what the FFI README's
    # packaged examples show, so the release path cannot break unnoticed.
    echo "== Release packages =="
    "${run_python[@]}" scripts/package-release.py
fi

echo "== Destination results =="
# The components and the CommonMark parse are deterministic and local, so they run again against
# the saved evidence. The pandoc and Chromium observations are checked as saved.
cargo build -p text-policy --bin text-inspect --locked --offline
"${run_destinations[@]}" destinations/run.py --verify
"${run_python[@]}" destinations/check.py
"${run_python[@]}" destinations/tests/test_check.py

# The command-line tool, the Python and JavaScript bindings and the debugger's engine reach the
# reviewed decision on every case of the reference tables, each located in its own offset units.
echo "== Reference cases in every client =="
"${run_python[@]}" text-policy/tests/client-agreement/run.py

# The wheel and npm packages that ship the release binary hold it unchanged and run it.
echo "== text-inspect packages =="
"${run_python[@]}" packaging/test.py target/debug/text-inspect

echo "== Markdown checks =="
"${run_python[@]}" scripts/check-policy-catalogue.py
"${run_python[@]}" scripts/check-paste-tables.py
"${run_python[@]}" scripts/check-kernel-page.py
"${run_python[@]}" scripts/check-md-links.py
"${run_python[@]}" scripts/check-md-tables.py
"${run_python[@]}" scripts/check-packaged-commands.py
for test_script in scripts/test-*.py; do
    printf '== %s ==\n' "$test_script" | tee -a "$catalogue_tests"
    "${run_python[@]}" "$test_script" -v 2>&1 | tee -a "$catalogue_tests"
done
"${run_python[@]}" scripts/check-catalogue.py --test-results "$catalogue_tests"

echo "Gate passed."
