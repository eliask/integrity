#!/usr/bin/env bash
# Build the text-policy library packages for one release job into OUT_DIR: the Python wheels, each
# platform tag checked and each wheel this machine can load installed and called, and on Linux the
# C package. release.yml runs it per job:
#
#   packaging/library-packages.sh TARGET OUT_DIR
#
# - Linux jobs (TARGET *-unknown-linux-musl, the CLI's target) make two wheels for their CPU:
#   manylinux2014, linking glibc 2.17 through cargo-zigbuild, and musllinux_1_2, built natively
#   in the pinned pypa musllinux image, where auditwheel bundles libgcc_s, the unwinder the musl
#   build links. auditwheel confirms both tags. The glibc 2.17 library carries the SONAME
#   libtext_policy_ffi.so.MAJOR, and scripts/package-release.py packs the same library as the C
#   package text-policy-c-VERSION-TARGET.tar.gz, after proving it on this CPU.
# - macOS and Windows jobs make one wheel with their own toolchain. The macOS library must need no
#   newer macOS than its tag; the Windows DLL must import no C runtime DLL (RUSTFLAGS links it in).
#
# Needs: RUST_VERSION; PYTHON (python3 or python, 3.11 or newer); on Linux, docker and
# MUSLLINUX_IMAGE and RUSTUP_SHA256 for this CPU.
set -euo pipefail

target=$1
out=$2
: "${PYTHON:?}" "${RUST_VERSION:?}"
mkdir -p -- "$out"
wheel() { "$PYTHON" -I scripts/package-release.py wheel "$@" | tail -n 1; }

# The tag auditwheel reports for a wheel, on one line.
expect_tag() {
    local report=$1 tag=$2
    if ! tr -s ' \n' ' ' <<<"$report" | grep -qF "platform tag: \"$tag\""; then
        printf 'auditwheel does not give %s:\n%s\n' "$tag" "$report" >&2
        exit 1
    fi
}

# Install `wheel` in a fresh virtual environment and list the library's editions through it.
smoke() {
    local venv
    venv=$(mktemp -d)
    "$PYTHON" -m venv "$venv"
    local python="$venv/bin/python"
    [[ -x "$python" ]] || python="$venv/Scripts/python.exe"
    "$python" -m pip install --quiet --no-index "$1"
    (cd "$venv" && "$python" -I -c 'import text_policy as tp; print(tp.editions()[0])')
}

case "$target" in
    *-unknown-linux-musl)
        arch=${target%%-*}
        gnu="$arch-unknown-linux-gnu"
        tools="$RUNNER_TEMP/wheel-tools"
        "$PYTHON" -m venv "$tools"
        "$tools/bin/pip" install --quiet --require-hashes -r packaging/wheel-tools.txt
        rustup target add "$gnu" --toolchain "$RUST_VERSION"
        # The header's ABI major version; package-release.py checks the library carries it.
        major=$(sed -n 's/^#define TP_ABI_VERSION_MAJOR UINT32_C(\([0-9]*\))$/\1/p' text-policy-ffi/include/text_policy.h)
        PATH="$tools/bin:$PATH" cargo-zigbuild rustc --release --locked -p text-policy-ffi --lib \
            --crate-type cdylib --target "$gnu.2.17" -- -C "link-arg=-Wl,-soname,libtext_policy_ffi.so.$major"
        library="target/$gnu/release/libtext_policy_ffi.so"
        manylinux=$(wheel "$gnu" "$library" "$out")
        expect_tag "$("$tools/bin/auditwheel" show "$manylinux")" "manylinux_2_17_$arch"
        smoke "$manylinux"
        "$PYTHON" -I scripts/package-release.py c "$gnu" "$library" "$out"

        musl=$(mktemp -d)
        # The pypa image runs as this user so the runner can move what it writes.
        in_image() {
            docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp/home -v "$PWD:/src:ro" \
                -v "$musl:/work" -e RUSTUP_SHA256 "$MUSLLINUX_IMAGE" sh -euc "$1"
        }
        # shellcheck disable=SC2016 # expanded inside the image
        in_image '
            mkdir -p "$HOME"
            curl -fsSLo /tmp/rustup-init \
                "https://static.rust-lang.org/rustup/archive/1.29.4/$(uname -m)-unknown-linux-musl/rustup-init"
            echo "$RUSTUP_SHA256  /tmp/rustup-init" | sha256sum -c -
            chmod +x /tmp/rustup-init
            /tmp/rustup-init -y -q --no-modify-path --profile minimal --default-toolchain none
            cd /src
            RUSTFLAGS="-C target-feature=-crt-static" CARGO_TARGET_DIR=/tmp/target \
                "$HOME/.cargo/bin/cargo" build --release --locked -p text-policy-ffi --lib
            cp /tmp/target/release/libtext_policy_ffi.so /work/'
        wheel "$arch-unknown-linux-musl" "$musl/libtext_policy_ffi.so" "$musl" >/dev/null
        # shellcheck disable=SC2016 # expanded inside the image
        in_image '
            SOURCE_DATE_EPOCH=315532800 auditwheel repair --plat "musllinux_1_2_$(uname -m)" -w /work/repaired /work/*.whl
            auditwheel show /work/repaired/*.whl > /work/show.txt
            python=/opt/python/cp312-cp312/bin/python
            "$python" -m venv /tmp/venv
            /tmp/venv/bin/pip install --quiet --no-index /work/repaired/*.whl
            cd /tmp && /tmp/venv/bin/python -I -c "import text_policy as tp; print(tp.editions()[0])"'
        expect_tag "$(cat "$musl/show.txt")" "musllinux_1_2_$arch"
        mv -- "$musl"/repaired/*.whl "$out/"
        ;;
    *-apple-darwin)
        cargo "+$RUST_VERSION" build --release --locked -p text-policy-ffi --lib --target "$target"
        library="target/$target/release/libtext_policy_ffi.dylib"
        minos=$(otool -l "$library" | awk '$1 == "minos" { print $2 }')
        case "$target" in
            x86_64-*) test "$minos" = 10.12 ;;
            aarch64-*) test "$minos" = 11.0 ;;
        esac
        macos=$(wheel "$target" "$library" "$out")
        # The runner's Python is arm64, so only the arm64 library loads here.
        if [[ "$target" == aarch64-* ]]; then smoke "$macos"; fi
        ;;
    *-windows-msvc)
        cargo "+$RUST_VERSION" build --release --locked -p text-policy-ffi --lib --target "$target"
        library="target/$target/release/text_policy_ffi.dll"
        readobj="$(rustc "+$RUST_VERSION" --print sysroot)/lib/rustlib/x86_64-pc-windows-msvc/bin/llvm-readobj.exe"
        dlls=$("$readobj" --coff-imports "$library" | sed -n 's/^ *Name: //p')
        printf 'Imports:\n%s\n' "$dlls"
        if grep -Eiq '^(vcruntime|msvcp|ucrtbase|api-ms-win-crt)' <<<"$dlls"; then
            echo "The $target library needs the C runtime DLLs." >&2
            exit 1
        fi
        smoke "$(wheel "$target" "$library" "$out")"
        ;;
    *)
        echo "No library wheel for $target." >&2
        exit 1
        ;;
esac
