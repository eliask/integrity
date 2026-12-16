"""Assemble the Firefox extension in browser-extension/ into a loadable package.

Usage:
  uv run --offline --no-project python -I scripts/build-extension.py [--skip-cargo]

Writes target/extension/ (load its manifest.json from about:debugging), the same
files zipped as target/extension.zip, and target/extension.SHA256SUMS, one line per
packaged file. The package holds the extension sources, the text-policy JS binding,
the text-policy WebAssembly module with only the extension's pinned Unicode edition,
and catalogue.json generated from text-policy/catalogue.toml.

The WebAssembly module is built in its own target directory with build paths
remapped and its custom sections (debug info, names) removed, so the module bytes
do not depend on where the repository or the Rust toolchain is installed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "browser-extension"
OUT = ROOT / "target/extension"
ZIP = ROOT / "target/extension.zip"
SUMS = ROOT / "target/extension.SHA256SUMS"
CARGO_TARGET = ROOT / "target/extension-cargo"
WASM = CARGO_TARGET / "wasm32-unknown-unknown/release/text_policy_ffi.wasm"
BINDING = ROOT / "text-policy-ffi/bindings/js/text-policy.mjs"
CATALOGUE = ROOT / "text-policy/catalogue.toml"

# The Cargo feature of the one Unicode edition the extension pins (EDITION in src/inspect.mjs).
# The module compiles no other edition.
EDITION_FEATURE = "edition-u18"

# Files copied from browser-extension/ into the package, relative to that directory.
PACKAGED = ("manifest.json", "icons", "src")
FIXED_ZIP_TIME = (2026, 1, 1, 0, 0, 0)


def build_wasm() -> None:
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], cwd=ROOT, text=True).strip()
    cargo_home = os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))
    remaps = [(sysroot, "/rust"), (str(ROOT), "/integrity"), (cargo_home, "/cargo")]
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(CARGO_TARGET)
    env["RUSTFLAGS"] = " ".join(f"--remap-path-prefix={src}={dst}" for src, dst in remaps)
    subprocess.run(
        [
            "cargo", "build", "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown",
            "--release", "--locked", "--offline", "--no-default-features",
            "--features", EDITION_FEATURE,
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


def generate_catalogue() -> bytes:
    """Reader-facing rule labels and explanations, in catalogue order, which is also refusal
    precedence. A rule without its own content label is named by its title."""
    raw = CATALOGUE.read_bytes()
    catalogue = tomllib.loads(raw.decode("utf-8"))
    document = {
        "source": "text-policy/catalogue.toml",
        "source_sha256": hashlib.sha256(raw).hexdigest(),
        "rules": [
            {
                "id": rule["id"],
                "title": rule["title"],
                "content_label": rule.get("content_label", rule["title"]),
                "summary": rule["summary"],
            }
            for rule in catalogue["rules"]
        ],
    }
    return (json.dumps(document, ensure_ascii=False, indent=1, sort_keys=True) + "\n").encode("utf-8")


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
    files["engine/text_policy_ffi.wasm"] = strip_custom_sections(WASM.read_bytes())
    files["engine/catalogue.json"] = generate_catalogue()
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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--skip-cargo", action="store_true", help="reuse the WebAssembly module from the last build")
    args = parser.parse_args()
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
