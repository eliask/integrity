#!/usr/bin/env bash
# Run text-policy's tests as the Windows CI job does, but under Wine on Linux, so a Windows break
# shows before a push. Occasional: scripts/gate.sh does not run it.
#
# It cross-builds every text-policy test executable for x86_64-pc-windows-gnu on this host (the
# library's and text-inspect's unit tests and every integration test), then runs each under Wine
# in a Podman container. The container sees the repository at the same path through an overlay,
# so tests can write under target/ and the checkout stays unchanged.
#
# Usage: scripts/test-windows-wine.sh [--self-test] [TEST-NAME...]
#   With TEST-NAMEs (such as inspector_cli), only those integration tests run.
#
# Needs rustup's x86_64-pc-windows-gnu target, x86_64-w64-mingw32-gcc, uv, podman and an image
# with wine. Environment:
#   WINE_IMAGE        the image (default localhost/wine-run:local). One way to make it:
#       printf '%s\n' 'FROM docker.io/library/ubuntu:24.04' \
#         'RUN dpkg --add-architecture i386 && apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends wine64 wine && rm -rf /var/lib/apt/lists/*' \
#         'ENV WINEDEBUG=-all' | podman build -t localhost/wine-run:local -
#   WINE_PREFIX_DIR   the Wine prefix, kept between runs because creating one takes a minute
#                     (default target/wine-prefix)
#   CARGO_TARGET_DIR  the cross-build directory (default target/windows-wine)
#
# Not run: generated_reproducibility, which runs the table generators through uv; the image has
# no Windows uv, and the Windows CI job runs it.
#
# Known Wine artifacts, reported but not failures:
#   - inspector_cli's skip_binary_skips_and_lists_inputs_that_are_not_text fails because Wine
#     opens nul.bin as the NUL device.
#   - "wine client error ... recvmsg" is a transient Wine error; the executable runs again, up to
#     twice.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

TARGET=x86_64-pc-windows-gnu
KNOWN_WINE_FAILURES=(skip_binary_skips_and_lists_inputs_that_are_not_text)
MAX_RECVMSG_RETRIES=2
WIN_TEMP=/root/.wine/drive_c/users/root/Temp

# How a failed run's output reads: transient_recvmsg, known_artifact or real_failure.
classify_failure() {
    local output=$1 failed name known k
    if grep -qE 'wine client error.*recvmsg' <<<"$output"; then
        echo transient_recvmsg
        return
    fi
    failed=$(sed -nE 's/^test (.+) \.\.\. FAILED$/\1/p' <<<"$output")
    if [[ -z $failed ]]; then
        echo real_failure
        return
    fi
    while IFS= read -r name; do
        known=false
        for k in "${KNOWN_WINE_FAILURES[@]}"; do
            [[ $name == "$k" ]] && known=true
        done
        if ! $known; then
            echo real_failure
            return
        fi
    done <<<"$failed"
    echo known_artifact
}

# Run one test executable under `wine_cmd`, again after a transient recvmsg error. Prints one
# summary line, or the failure's output; returns 0 for a pass or a known artifact only.
run_one() {
    local wine_cmd=$1 exe=$2 attempt=0 out rc kind name
    name=$(basename -- "$exe" .exe)
    name=${name%-*}
    while true; do
        # Tests name scratch directories by process id, and Wine reuses small ids, so files an
        # earlier run left would collide: every run starts with an empty Windows temp folder.
        if [[ -d $WIN_TEMP ]]; then
            find "$WIN_TEMP" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
        fi
        set +e
        out=$(timeout 900 "$wine_cmd" "$exe" --test-threads=4 2>&1)
        rc=$?
        set -e
        if [[ $rc -eq 0 ]]; then
            echo "ok   $name: $(grep '^test result' <<<"$out" | tail -n 1)"
            return 0
        fi
        kind=$(classify_failure "$out")
        if [[ $kind == transient_recvmsg && $attempt -lt $MAX_RECVMSG_RETRIES ]]; then
            attempt=$((attempt + 1))
            echo "     $name: transient Wine recvmsg error, running again ($attempt of $MAX_RECVMSG_RETRIES)"
            continue
        fi
        if [[ $kind == known_artifact ]]; then
            echo "warn $name: only known Wine artifacts failed: $(sed -nE 's/^test (.+) \.\.\. FAILED$/\1/p' <<<"$out" | tr '\n' ' ')"
            return 0
        fi
        echo "FAIL $name (exit $rc):"
        grep -vE '^test .* ok$' <<<"$out" | tail -n 60
        return 1
    done
}

self_test() {
    local got scratch
    got=$(classify_failure "wine client error:1c: recvmsg: Connection reset by peer")
    [[ $got == transient_recvmsg ]] || { echo "self-test: recvmsg read as $got" >&2; exit 1; }
    got=$(classify_failure $'test skip_binary_skips_and_lists_inputs_that_are_not_text ... FAILED\ntest result: FAILED.')
    [[ $got == known_artifact ]] || { echo "self-test: the nul.bin test read as $got" >&2; exit 1; }
    got=$(classify_failure $'test skip_binary_skips_and_lists_inputs_that_are_not_text ... FAILED\ntest other ... FAILED')
    [[ $got == real_failure ]] || { echo "self-test: a second failure beside the nul.bin test read as $got" >&2; exit 1; }
    got=$(classify_failure "a mention of nul.bin in a crash without a test line")
    [[ $got == real_failure ]] || { echo "self-test: a crash read as $got" >&2; exit 1; }

    scratch=$(mktemp -d)
    trap 'rm -rf -- "$scratch"' RETURN
    WIN_TEMP=$scratch/Temp
    mkdir -p -- "$WIN_TEMP"
    cat >"$scratch/wine" <<EOF
#!/usr/bin/env bash
# A stand-in for wine: fails once with recvmsg for flaky, always for fail, and for stale while a
# file is left in the temp folder.
count=\$(cat "$scratch/count" 2>/dev/null || echo 0)
echo \$((count + 1)) >"$scratch/count"
case "\$1" in
    */flaky-0.exe) if [[ \$count -lt 1 ]]; then echo "wine client error:0: recvmsg: Connection reset by peer" >&2; exit 1; fi ;;
    */fail-0.exe) echo "test broken ... FAILED" >&2; exit 101 ;;
    */stale-0.exe) if [[ -e "$WIN_TEMP/left" ]]; then echo "test stale ... FAILED"; exit 101; fi ;;
esac
echo "test result: ok. 1 passed; 0 failed"
EOF
    chmod +x "$scratch/wine"
    run_one "$scratch/wine" "$scratch/flaky-0.exe" >/dev/null || { echo "self-test: no rerun after recvmsg" >&2; exit 1; }
    if run_one "$scratch/wine" "$scratch/fail-0.exe" >/dev/null; then
        echo "self-test: a failing executable passed" >&2
        exit 1
    fi
    touch -- "$WIN_TEMP/left"
    run_one "$scratch/wine" "$scratch/stale-0.exe" >/dev/null || { echo "self-test: a stale temp file survived" >&2; exit 1; }
    echo "test-windows-wine.sh self-test passed."
}

# Inside the container: run every executable listed in $1 from text-policy/, as cargo test does.
run_listed() {
    local list=$1 failed=0 total=0 exe
    cd text-policy
    while IFS= read -r exe; do
        total=$((total + 1))
        run_one wine "$exe" || failed=$((failed + 1))
    done <"$list"
    if [[ $failed -ne 0 ]]; then
        echo "Wine: $failed of $total test executables failed." >&2
        exit 1
    fi
    echo "Wine: all $total test executables passed."
}

names=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --self-test) self_test; exit 0 ;;
        --run-listed) run_listed "$2"; exit 0 ;;
        -h | --help) sed -n '2,30p' "$0"; exit 0 ;;
        -*) echo "Unknown option: $1" >&2; exit 2 ;;
        *) names+=("$1"); shift ;;
    esac
done

image=${WINE_IMAGE:-localhost/wine-run:local}
prefix=${WINE_PREFIX_DIR:-$PWD/target/wine-prefix}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target/windows-wine}
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc

if ! rustup target list --installed | grep -qx "$TARGET"; then
    echo "The Rust target $TARGET is required: rustup target add $TARGET" >&2
    exit 1
fi
for tool in x86_64-w64-mingw32-gcc uv podman; do
    if ! command -v "$tool" >/dev/null; then
        echo "$tool is required." >&2
        exit 1
    fi
done
if ! podman image exists "$image"; then
    echo "The image $image is missing; scripts/test-windows-wine.sh --help shows how to make it." >&2
    exit 1
fi

echo "== Cross-building text-policy's test executables for $TARGET =="
test_args=()
for name in "${names[@]}"; do
    test_args+=(--test "$name")
done
mkdir -p -- "$CARGO_TARGET_DIR" "$prefix"
list=$CARGO_TARGET_DIR/wine-exes.txt
cargo test --locked -p text-policy --target "$TARGET" "${test_args[@]}" --no-run --message-format=json |
    uv run --offline --no-project python -I -c '
import json, sys
seen = set()
for line in sys.stdin:
    if not line.startswith("{"):
        continue
    rec = json.loads(line)
    exe = rec.get("executable")
    # profile.test selects the test harnesses: the unit tests of the library and of text-inspect,
    # and the integration tests, but not the text-inspect binary the integration tests run.
    if rec.get("reason") == "compiler-artifact" and rec.get("profile", {}).get("test") and exe:
        if rec["target"]["name"] == "generated_reproducibility" or exe in seen:
            continue
        seen.add(exe)
        print(exe)
' >"$list"
echo "Built $(wc -l <"$list") test executables; generated_reproducibility is left to the Windows CI job."

echo "== Running them under Wine in $image =="
podman run --rm --cpus 4 \
    -v "$PWD:$PWD:O" \
    -v "$CARGO_TARGET_DIR:$CARGO_TARGET_DIR" \
    -v "$prefix:/root/.wine" \
    "$image" bash "$PWD/scripts/test-windows-wine.sh" --run-listed "$list"
