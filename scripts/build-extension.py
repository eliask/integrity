"""Assemble the Firefox extension in browser-extension/ into a loadable package.

Usage:
  uv run --offline --no-project python -I scripts/build-extension.py [--skip-cargo]

Writes target/extension/ (load its manifest.json from about:debugging), the same
files zipped as target/extension.zip, and target/extension.SHA256SUMS, one line per
packaged file. The package holds the extension sources, the text-policy JS binding, the
text-policy WebAssembly module with only the extension's pinned Unicode edition, and the license
notices its code and Unicode data need.

The module is built with WebAssembly SIMD (+simd128) and has no baseline twin: the manifest's
minimum Firefox version (128) is far past the 89 that added SIMD, so a fallback could never run.
The extension passes the module's bytes to the binding, which then loads them as given.

The WebAssembly module is built in its own target directory with build paths
remapped and its custom sections (debug info, names) removed, so the module bytes
do not depend on where the repository or the Rust toolchain is installed.
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "browser-extension"
OUT = ROOT / "target/extension"
ZIP = ROOT / "target/extension.zip"
SUMS = ROOT / "target/extension.SHA256SUMS"
CARGO_TARGET = ROOT / "target/extension-cargo"
WASM = CARGO_TARGET / "wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm"
BINDING = ROOT / "text-policy-ffi/bindings/js/text-policy.mjs"
SIMD_PROBE = ROOT / "web/shared/wasm-simd.mjs"
NAMES_DECODER = ROOT / "web/shared/scalar-names.mjs"
NAMES_GEN = ROOT / "scripts/scalar_names_asset.py"
UCD_DIR = ROOT / "bounded-unicode/tools/ucd-18.0.0"
EDITION_ID = "u18.0r1"

# The Cargo features of the extension engine: one pinned Unicode edition and the experimental
# tier, without compiled scalar names (loaded lazily from engine/scalar-names-<edition>.bin).
EDITION_FEATURES = "edition-u18,experimental"

# Files copied from browser-extension/ into the package, relative to that directory.
PACKAGED = ("manifest.json", "icons", "src")
# The notices the engine's code and Unicode data need, at the package root as in the library packages.
NOTICES = {
    "LICENSE": ROOT / "LICENSE",
    "LICENSES.md": ROOT / "bounded-unicode/src/normalization/LICENSES.md",
    "UNICODE-LICENSE.txt": UCD_DIR / "UNICODE-LICENSE.txt",
}
FIXED_ZIP_TIME = (2026, 1, 1, 0, 0, 0)


def build_wasm() -> None:
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], cwd=ROOT, text=True).strip()
    cargo_home = os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))
    remaps = [(sysroot, "/rust"), (str(ROOT), "/integrity"), (cargo_home, "/cargo")]
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(CARGO_TARGET)
    env["RUSTFLAGS"] = " ".join(
        [*(f"--remap-path-prefix={src}={dst}" for src, dst in remaps), "-Ctarget-feature=+simd128"]
    )
    subprocess.run(
        [
            "cargo", "build", "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown",
            "--profile", "wasm-size", "--locked", "--offline", "--no-default-features",
            "--features", EDITION_FEATURES,
        ],
        cwd=ROOT,
        env=env,
        check=True,
    )


def read_leb128(data: bytes, pos: int) -> tuple[int, int]:
    value = shift = 0
    while True:
        byte = data[pos]
        pos += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            return value, pos


def strip_custom_sections(data: bytes) -> bytes:
    """Drop custom sections (id 0): DWARF, names and producers. Code and data stay byte-identical."""
    if data[:8] != b"\0asm\x01\0\0\0":
        raise SystemExit(f"{WASM} is not a version 1 WebAssembly module")
    out = bytearray(data[:8])
    pos = 8
    while pos < len(data):
        size, body = read_leb128(data, pos + 1)
        end = body + size
        if data[pos] != 0:
            out += data[pos:end]
        pos = end
    return bytes(out)


def generate_names_asset() -> bytes:
    spec = importlib.util.spec_from_file_location("scalar_names_asset", NAMES_GEN)
    if spec is None or spec.loader is None:
        raise SystemExit(f"cannot load {NAMES_GEN}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.encode_scalar_names_asset(UCD_DIR)


def assemble() -> dict[str, bytes]:
    files: dict[str, bytes] = {}
    for name in PACKAGED:
        path = SOURCE / name
        if path.is_dir():
            for file in sorted(path.rglob("*")):
                if file.is_file():
                    files[file.relative_to(SOURCE).as_posix()] = file.read_bytes()
        else:
            files[name] = path.read_bytes()
    files["engine/text-policy.mjs"] = BINDING.read_bytes()
    files["engine/wasm-simd.mjs"] = SIMD_PROBE.read_bytes()
    files["engine/text_policy_ffi.wasm"] = strip_custom_sections(WASM.read_bytes())
    files["engine/scalar-names.mjs"] = NAMES_DECODER.read_bytes()
    files[f"engine/scalar-names-{EDITION_ID}.bin"] = generate_names_asset()
    files.update({name: path.read_bytes() for name, path in NOTICES.items()})
    return files


def write_outputs(files: dict[str, bytes]) -> None:
    if OUT.exists():
        shutil.rmtree(OUT)
    for rel, data in files.items():
        path = OUT / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)

    with zipfile.ZipFile(ZIP, "w") as archive:
        for rel in sorted(files):
            info = zipfile.ZipInfo(rel, FIXED_ZIP_TIME)
            info.create_system = 3
            info.external_attr = 0o644 << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, files[rel], compresslevel=9)

    lines = [f"{hashlib.sha256(files[rel]).hexdigest()}  {rel}\n" for rel in sorted(files)]
    SUMS.write_text("".join(lines), encoding="utf-8")


def self_test() -> None:
    try:
        strip_custom_sections(b"bad")
    except SystemExit as err:
        if "not a version 1 WebAssembly module" not in str(err):
            raise SystemExit(f"self-test: unexpected error {err!r}") from None
    else:
        raise SystemExit("self-test: bad wasm header did not fail")
    custom = bytes([0, 3, 1, ord("a"), 0])
    type_sec = bytes([1, 1, 0])
    minimal = b"\0asm\x01\0\0\0" + custom + type_sec
    got = strip_custom_sections(minimal)
    if got != b"\0asm\x01\0\0\0" + type_sec:
        raise SystemExit(f"self-test: expected stripped wasm, got {got!r}")
    print("build-extension.py self-test passed.")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--self-test", action="store_true", help="check WASM header refusal and stripping")
    parser.add_argument("--skip-cargo", action="store_true", help="reuse the WebAssembly module from the last build")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.skip_cargo:
        build_wasm()
    files = assemble()
    write_outputs(files)
    total = sum(len(data) for data in files.values())
    print(f"Wrote {len(files)} files ({total} bytes) to {OUT.relative_to(ROOT)}, {ZIP.relative_to(ROOT)}")
    print(f"Package digest list: {SUMS.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
