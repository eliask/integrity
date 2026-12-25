"""Check text_policy.h on one release target: it compiles as C11 and C++17 with warnings as
errors, and layout.c, built and run for the target, prints the layout text-policy-ffi/abi/
layout.txt records. release.yml and ci.yml run it on each target's runner; the gate checks the
same tables against the built library on Linux through check_abi.py, whose comparison this uses.

    python3 -I packaging/check-layout.py TARGET

The C compiler is cc, or clang on Windows, where it compiles with the MSVC ABI. The Intel macOS
probe is built for x86_64 on the arm64 runner and runs under Rosetta 2.
"""

from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ABI = ROOT / "text-policy-ffi/abi"
INCLUDE = ROOT / "text-policy-ffi/include"
WARNINGS = ["-Wall", "-Wextra", "-Werror", "-pedantic"]


def load_check_abi():
    spec = importlib.util.spec_from_file_location("check_abi", ABI / "check_abi.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules["check_abi"] = module  # its dataclasses look themselves up here
    spec.loader.exec_module(module)
    return module


def run(command: list[str]) -> str:
    print("+", " ".join(command), flush=True)
    done = subprocess.run(command, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"{command[0]} failed ({done.returncode}):\n{done.stdout}{done.stderr}")
    return done.stdout


def compilers(target: str) -> tuple[list[str], list[str]]:
    """The C and C++ compiler commands for `target` on its release runner."""
    if target.endswith("-windows-msvc"):
        return ["clang"], ["clang++"]
    if target == "x86_64-apple-darwin":
        return ["cc", "-arch", "x86_64"], ["c++", "-arch", "x86_64"]
    return ["cc"], ["c++"]


def compare_layout(check_abi, observed: dict[str, tuple[int, int]]) -> list[str]:
    tables = check_abi.load_tables()
    header = (INCLUDE / "text_policy.h").read_text(encoding="utf-8")
    version = check_abi.header_version(header)
    # Only the layout is measured here: the exported symbols count as the recorded ones, and the
    # declarations are the header's, as check_abi.py's self-test builds them.
    declared, functions, members = check_abi.declarations(header)
    exported = {name for name, since in tables.symbols.items() if not check_abi.is_tier(since)}
    return check_abi.compare(
        tables, check_abi.Observed(exported, declared, functions, members, observed), version
    )


def self_test() -> None:
    check_abi = load_check_abi()
    tables = check_abi.load_tables()
    clean = {key: (offset, size) for key, (offset, size, _) in tables.layout.items() if " sizeof " not in key}
    clean |= {f"{key.split()[0]} sizeof": (0, size) for key, (_, size, _) in tables.layout.items() if " sizeof " in key}
    if errs := compare_layout(check_abi, clean):
        raise SystemExit(f"self-test: clean layout failed: {errs!r}")

    shifted = {**clean, "tp_options_t.input_bytes": (clean["tp_options_t.input_bytes"][0] + 8, 8)}
    errs = compare_layout(check_abi, shifted)
    if not any("layout.txt has" in e for e in errs):
        raise SystemExit(f"self-test: shifted offset: expected 'layout.txt has', got {errs!r}")

    dropped = {k: v for k, v in clean.items() if k != "tp_options_t.input_bytes"}
    errs = compare_layout(check_abi, dropped)
    if not any("is gone from the header" in e for e in errs):
        raise SystemExit(f"self-test: missing member: expected 'is gone from the header', got {errs!r}")

    assert compilers("x86_64-unknown-linux-gnu") == (["cc"], ["c++"])
    assert compilers("x86_64-pc-windows-msvc") == (["clang"], ["clang++"])
    assert compilers("x86_64-apple-darwin") == (["cc", "-arch", "x86_64"], ["c++", "-arch", "x86_64"])
    assert compilers("aarch64-apple-darwin") == (["cc"], ["c++"])
    print("check-layout.py self-test passed.")


def main(target: str) -> None:
    check_abi = load_check_abi()
    cc, cxx = compilers(target)
    with tempfile.TemporaryDirectory() as scratch:
        work = Path(scratch)
        header = work / "header.c"
        header.write_text('#include <string.h>\n#include "text_policy.h"\n', encoding="utf-8")
        for command, standard, language in ((cc, "-std=c11", "c"), (cxx, "-std=c++17", "c++")):
            run([*command, standard, *WARNINGS, "-x", language, "-fsyntax-only", f"-I{INCLUDE}", str(header)])
        program = work / ("layout.exe" if target.endswith("-windows-msvc") else "layout")
        run([*cc, "-std=c11", *WARNINGS, f"-I{INCLUDE}", str(ABI / "layout.c"), "-o", str(program)])
        observed = {}
        for line in run([str(program)]).splitlines():
            fields = line.split()
            observed[f"{fields[0]} sizeof" if fields[1] == "sizeof" else fields[0]] = (int(fields[-2]), int(fields[-1]))
    tables = check_abi.load_tables()
    errors = compare_layout(check_abi, observed)
    for error in errors:
        print(f"ABI on {target}: {error}", file=sys.stderr)
    if errors:
        sys.exit(1)
    # Only a struct's current size can be measured. Its sizes from earlier minor versions are
    # checked by compare as the offset the members added later must start at or after.
    latest: dict[str, tuple[int, ...]] = {}
    for key, (_, _, since) in tables.layout.items():
        if " sizeof " in key:
            struct = key.split()[0]
            latest[struct] = max(latest.get(struct, ()), tuple(map(int, since.split("."))))
    earlier = [f"{key.split()[0]} {since}" for key, (_, _, since) in tables.layout.items()
               if " sizeof " in key and tuple(map(int, since.split("."))) != latest[key.split()[0]]]
    print(f"{target}: text_policy.h compiles as C11 and C++17; the {len(observed)} measured layout entries match "
          f"layout.txt, and its earlier struct sizes ({', '.join(earlier)}) hold as the start of later members")


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        self_test()
    elif len(sys.argv) == 2:
        main(sys.argv[1])
    else:
        sys.exit(__doc__)
