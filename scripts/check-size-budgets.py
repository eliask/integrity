#!/usr/bin/env python3
"""Check raw and gzip-9 byte size budgets for built WebAssembly, extension, and native artifacts.

Usage:
    uv run --offline --no-project python -I scripts/check-size-budgets.py --self-test
    uv run --offline --no-project python -I scripts/check-size-budgets.py

Each budget is set from the current measured size + 5% margin rounded up to the next KiB. The
modules under target/wasm-simd/ are the ones built with WebAssembly SIMD (the extension's, which
ships only that build, is built in target/extension-cargo/).
Optional artifacts (native release binaries, offline debugger zip) are checked when present.
"""

from __future__ import annotations

import argparse
import gzip
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# (relative path, required, raw budget bytes, gzip-9 budget bytes)
# Measured size + 5% headroom, rounded up to 1 KiB.
BUDGETS: tuple[tuple[str, bool, int, int], ...] = (
    ("target/wasm32-unknown-unknown/release/text_policy_ffi.wasm", True, 1_525_760, 658_432),
    ("target/wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm", True, 661_504, 258_048),
    ("target/wasm-simd/wasm32-unknown-unknown/release/text_policy_ffi.wasm", True, 1_522_688, 657_408),
    ("target/wasm-simd/wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm", True, 659_456, 257_024),
    ("target/extension-cargo/wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm", True, 1_100_800, 418_816),
    ("target/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm", True, 1_304_576, 483_328),
    ("target/wasm-simd/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm", True, 1_296_384, 481_280),
    ("target/extension.zip", True, 612_352, 606_208),
    ("target/extension/engine/scalar-names-u18.0.0-e18.0-cldr49-r1.bin", True, 415_744, 144_384),
    ("target/release/text-inspect", False, 3_471_360, 1_619_968),
    ("target/release/libtext_policy_ffi.so", False, 2_008_064, 978_944),
)


def measure_file(path: Path) -> tuple[int, int]:
    data = path.read_bytes()
    return len(data), len(gzip.compress(data, compresslevel=9, mtime=0))


def check_budgets(root: Path, budgets: tuple[tuple[str, bool, int, int], ...]) -> tuple[list[str], list[str]]:
    lines: list[str] = []
    failures: list[str] = []
    for rel, required, raw_limit, gz_limit in budgets:
        path = root / rel
        if not path.is_file():
            if required:
                failures.append(f"MISSING required artifact: {rel}")
            continue
        raw, gz = measure_file(path)
        raw_pct = 100.0 * raw / raw_limit
        gz_pct = 100.0 * gz / gz_limit
        lines.append(
            f"  {rel}: raw {raw:,} / {raw_limit:,} B ({raw_pct:.1f}%), "
            f"gzip-9 {gz:,} / {gz_limit:,} B ({gz_pct:.1f}%)"
        )
        if raw > raw_limit:
            failures.append(f"{rel}: raw size {raw:,} B exceeds budget {raw_limit:,} B")
        if gz > gz_limit:
            failures.append(f"{rel}: gzip-9 size {gz:,} B exceeds budget {gz_limit:,} B")
    return lines, failures


def self_test() -> int:
    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        good = tmp / "good.bin"
        good.write_bytes(b"a" * 2048)
        lines, fails = check_budgets(tmp, (("good.bin", True, 4096, 1024),))
        assert not fails and lines, f"expected pass, got {fails!r}"

        _, fails = check_budgets(tmp, (("good.bin", True, 1024, 1024),))
        assert any("raw size" in f for f in fails), f"expected raw size failure, got {fails!r}"

        _, fails = check_budgets(tmp, (("missing.bin", True, 4096, 1024),))
        assert any("MISSING" in f for f in fails), f"expected missing failure, got {fails!r}"

        _, fails = check_budgets(tmp, (("missing.bin", False, 4096, 1024),))
        assert not fails, f"optional missing should pass, got {fails!r}"
    print("check-size-budgets.py self-test passed.")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()

    lines, failures = check_budgets(ROOT, BUDGETS)
    print("Artifact size budgets (raw and gzip-9, +5% margin):")
    for line in lines:
        print(line)
    if failures:
        for f in failures:
            print(f"FAIL: {f}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
