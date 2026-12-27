#!/usr/bin/env bash
# Occasional Windows pre-merge test runner: cross-builds every `text-policy` test executable
# (including `text-inspect`'s own unit tests) for `x86_64-pc-windows-gnu` and runs them under
# Wine (directly or inside a podman/docker container).
#
# NOT wired into scripts/gate.sh.
#
# Known Wine artifacts (documented explicitly so real failures stand out):
#   1. `nul.bin`: Wine treats `nul.bin` as the reserved DOS `NUL` device name, causing
#      `inspector_cli` tests that write/read `nul.bin` to behave differently than real Windows
#      or Linux. Pass `--strict-nul` to treat a `nul.bin`-only failure as fatal.
#   2. `wine client error ... recvmsg`: transient Wine IPC error seen occasionally under load.
#      This script retries a failed Wine invocation up to 2 times ONLY when stderr matches
#      `wine client error.*recvmsg`.
#
# Usage:
#   scripts/test-windows-wine.sh [--build-only] [--direct] [--strict-nul] [--image IMAGE] [--self-test]
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

TARGET="x86_64-pc-windows-gnu"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/windows-wine}"
IMAGE="${WINE_IMAGE:-docker.io/tobix/pywine:3.12}"
BUILD_ONLY=false
DIRECT=false
STRICT_NUL=false
SELF_TEST=false
MAX_RECVMSG_RETRIES=2

while [[ $# -gt 0 ]]; do
    case "$1" in
        --build-only) BUILD_ONLY=true; shift ;;
        --direct) DIRECT=true; shift ;;
        --strict-nul) STRICT_NUL=true; shift ;;
        --image) IMAGE="$2"; shift 2 ;;
        --self-test) SELF_TEST=true; shift ;;
        -h|--help)
            sed -n '2,20p' "$0"
            exit 0
            ;;
        *) echo "Unknown option: $1" >&2; exit 2 ;;
    esac
done

classify_wine_failure() {
    local output=$1
    if grep -qE 'wine client error.*recvmsg' <<<"$output"; then
        echo "transient_recvmsg"
    elif grep -q 'nul\.bin' <<<"$output" && ! $STRICT_NUL; then
        echo "known_nul_artifact"
    else
        echo "real_failure"
    fi
}

run_self_test() {
    local got
    got=$(classify_wine_failure "wine client error:1c: recvmsg: Connection reset by peer")
    [[ "$got" == "transient_recvmsg" ]] || { echo "self-test: expected transient_recvmsg, got $got" >&2; exit 1; }

    STRICT_NUL=false
    got=$(classify_wine_failure "test nul_bin ... FAILED: nul.bin: not checked")
    [[ "$got" == "known_nul_artifact" ]] || { echo "self-test: expected known_nul_artifact, got $got" >&2; exit 1; }

    STRICT_NUL=true
    got=$(classify_wine_failure "test nul_bin ... FAILED: nul.bin: not checked")
    [[ "$got" == "real_failure" ]] || { echo "self-test: expected real_failure under --strict-nul, got $got" >&2; exit 1; }
    STRICT_NUL=false

    got=$(classify_wine_failure "test real_assertion ... FAILED: panicked at src/lib.rs:42")
    [[ "$got" == "real_failure" ]] || { echo "self-test: expected real_failure, got $got" >&2; exit 1; }

    # Verify retry logic stops and fails loudly on a real failure while succeeding after transient recvmsg.
    local tmp_dir stub_wine counter_file
    tmp_dir=$(mktemp -d)
    trap 'rm -rf -- "$tmp_dir"' RETURN
    counter_file="$tmp_dir/count"
    echo 0 >"$counter_file"
    stub_wine="$tmp_dir/stub-wine"
    cat >"$stub_wine" <<EOF
#!/usr/bin/env bash
c=\$(cat "$counter_file")
c=\$((c + 1))
echo "\$c" >"$counter_file"
if [[ "\$1" == "flaky.exe" && "\$c" -lt 2 ]]; then
    echo "wine client error:0: recvmsg: Connection reset by peer" >&2
    exit 1
fi
if [[ "\$1" == "fail.exe" ]]; then
    echo "test broken ... FAILED: assertion failed" >&2
    exit 101
fi
echo "test ok ... ok"
exit 0
EOF
    chmod +x "$stub_wine"

    run_one_under_wine "$stub_wine" "flaky.exe" >/dev/null || { echo "self-test: flaky recvmsg retry failed" >&2; exit 1; }
    if run_one_under_wine "$stub_wine" "fail.exe" >/dev/null 2>&1; then
        echo "self-test: expected fail.exe to return non-zero" >&2
        exit 1
    fi
    echo "test-windows-wine.sh self-test passed."
}

run_one_under_wine() {
    local wine_cmd=$1
    local exe=$2
    local attempt=0
    local out rc kind
    while true; do
        set +e
        out=$("$wine_cmd" "$exe" 2>&1)
        rc=$?
        set -e
        if [[ $rc -eq 0 ]]; then
            return 0
        fi
        kind=$(classify_wine_failure "$out")
        if [[ "$kind" == "transient_recvmsg" && $attempt -lt $MAX_RECVMSG_RETRIES ]]; then
            attempt=$((attempt + 1))
            echo "  retry $attempt/$MAX_RECVMSG_RETRIES after transient Wine recvmsg error on $(basename "$exe")" >&2
            continue
        fi
        if [[ "$kind" == "known_nul_artifact" ]]; then
            echo "  WARN known Wine nul.bin artifact in $(basename "$exe") (use --strict-nul to fail)" >&2
            return 0
        fi
        printf '%s\n' "$out" >&2
        return "$rc"
    done
}

if $SELF_TEST; then
    run_self_test
    exit 0
fi

# Cross-build mode in container when --direct and --build-only are not requested.
if ! $DIRECT && ! $BUILD_ONLY; then
    runtime=""
    for tool in podman docker; do
        if command -v "$tool" >/dev/null 2>&1; then
            runtime="$tool"
            break
        fi
    done
    if [[ -z "$runtime" ]]; then
        echo "Neither podman nor docker found. Install one, or pass --direct / --build-only." >&2
        exit 1
    fi
    args=(--direct)
    $STRICT_NUL && args+=(--strict-nul)
    exec "$runtime" run --rm -v "$PWD:/work" -w /work "$IMAGE" ./scripts/test-windows-wine.sh "${args[@]}"
fi

if ! rustup target list --installed | grep -qx "$TARGET"; then
    echo "Rust target $TARGET is not installed. Run: rustup target add $TARGET" >&2
    exit 1
fi
if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
    echo "x86_64-w64-mingw32-gcc is required to link $TARGET tests." >&2
    exit 1
fi

export CARGO_TARGET_DIR
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc

echo "== Cross-building text-policy binaries and all test executables for $TARGET =="
cargo build --locked -p text-policy --bin text-inspect --target "$TARGET"
manifest_json=$(mktemp "${TMPDIR:-/tmp}/win-tests.XXXXXX.json")
trap 'rm -f -- "$manifest_json"' EXIT
cargo test --locked -p text-policy --target "$TARGET" --lib --bins --tests --no-run \
    --message-format=json-render-diagnostics >"$manifest_json"

mapfile -t exes < <(python3 -c '
import json, sys
seen = set()
for line in open(sys.argv[1], encoding="utf-8"):
    if not line.startswith("{\"reason\":"):
        continue
    rec = json.loads(line)
    if rec.get("reason") == "compiler-artifact" and rec.get("profile", {}).get("test") and rec.get("executable"):
        exe = rec["executable"]
        if exe not in seen:
            seen.add(exe)
            print(exe)
' "$manifest_json")

echo "Built ${#exes[@]} Windows test executable(s)."
if $BUILD_ONLY; then
    printf '  %s\n' "${exes[@]}"
    exit 0
fi

wine_cmd=""
for tool in wine64 wine; do
    if command -v "$tool" >/dev/null 2>&1; then
        wine_cmd="$tool"
        break
    fi
done
if [[ -z "$wine_cmd" ]]; then
    echo "wine/wine64 is required for --direct mode." >&2
    exit 1
fi

export WINEPREFIX
WINEPREFIX=$(mktemp -d "${TMPDIR:-/tmp}/integrity-wine.XXXXXX")
export WINEDEBUG=-all
cleanup_wine() {
    command -v wineserver >/dev/null 2>&1 && wineserver -k >/dev/null 2>&1 || true
    rm -rf -- "$WINEPREFIX" "$manifest_json"
}
trap cleanup_wine EXIT

if command -v wineserver >/dev/null 2>&1; then
    wineserver -p >/dev/null 2>&1 || true
fi

failed=0
for exe in "${exes[@]}"; do
    echo "== Wine: $(basename "$exe") =="
    if ! (cd text-policy && run_one_under_wine "$wine_cmd" "$exe"); then
        echo "FAIL: $(basename "$exe")" >&2
        failed=$((failed + 1))
    fi
done

if [[ $failed -ne 0 ]]; then
    echo "Windows/Wine sweep failed: $failed executable(s) failed." >&2
    exit 1
fi
echo "Windows/Wine sweep passed (${#exes[@]} executable(s))."
