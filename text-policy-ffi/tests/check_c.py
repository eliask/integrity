"""Check the C library from C, as a consumer builds and runs it, offline with gcc.

    check_c.py LIBRARY

LIBRARY is a built libtext_policy_ffi.so: the debug build in scripts/gate.sh, the packaged library
in scripts/package-release.py. Each program is linked against it as libtext_policy_ffi.so.1, the
packaged SONAME, and runs from that name:

- c_contract.c, plain and under AddressSanitizer and UndefinedBehaviorSanitizer: the text writers
  and diagnostics, refusal enumeration, refusal information and the 1.0 struct prefix;
- the eager-binding replacement test: c_eager.c, linked with -Wl,-z,now, imports no experimental
  function and runs unchanged against the library and against tier_stub.c stand-ins with the same
  SONAME, which put a later compatible ABI in front of a copy of the library: a replaced tier, no
  tier, and an unknown outcome. Against each it starts, and passes and refuses through stable
  admission, or reports no decision;
- the FFI guide's C example (README.md), under both sanitizers, against the library and against
  the stand-in with no tier, each printing what the guide shows for it.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

FFI = Path(__file__).resolve().parents[1]
TESTS = FFI / "tests"
INCLUDE = FFI / "include"
README = FFI / "README.md"
SONAME = "libtext_policy_ffi.so.1"
# The copy of the library behind each stand-in, renamed so that the stand-in, not the copy, answers
# to the SONAME: the name has the SONAME's length, so a packaged library's SONAME is rewritten in
# place in the copy's string table.
ENGINE = "libtext_policy_eng.so.1"
CFLAGS = ["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic", f"-I{INCLUDE}"]
SANITIZE = ["-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"]
STUBS = {"replaced": ["-DTIER=8"], "tierless": ["-DTIER=0"], "odd": ["-DTIER=0", "-DODD_OUTCOME"]}
REFUSED_IN_WORDS = "refuse: contains a direction control (U+202E RIGHT-TO-LEFT OVERRIDE)\n"
REFUSED_STABLY = "refuse: bidi-controls@1 at 1..4 of 2 violations\n"
EAGER = {
    "library": "tier 7: yes\naccept 5 bytes\n" + REFUSED_IN_WORDS,
    "replaced": "tier 7: no\naccept 5 bytes\n" + REFUSED_STABLY,
    "tierless": "tier 7: no\naccept 5 bytes\n" + REFUSED_STABLY,
    "odd": "tier 7: no\nno decision: outcome 3\nno decision: outcome 3\n",
}


def run(command: list[str], *, cwd: Path, env: dict[str, str] | None = None) -> str:
    done = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, check=False)
    if done.returncode != 0:
        sys.exit(f"{' '.join(command)} failed ({done.returncode}):\n{done.stdout}{done.stderr}")
    return done.stdout


def readme_example() -> tuple[str, str, str]:
    """The guide's C program, what it prints, and what it prints without tier 7."""
    text = README.read_text(encoding="utf-8")

    def block_after(marker: str, language: str) -> str:
        if text.count(marker) != 1:
            sys.exit(f"README needs exactly one {marker!r}")
        rest = text[text.index(marker) + len(marker):]
        found = re.match(rf"\n```{language}\n(.*?)^```$", rest, re.M | re.S)
        if found is None:
            sys.exit(f"README's {marker!r} must be followed by a {language} block")
        return found[1]

    program = block_after("<!-- packaged example: c -->", "c")
    rest = text[text.index("<!-- packaged example: c -->"):]
    output = re.findall(r"^```text\n(.*?)^```$", rest, re.M | re.S)[0]
    return program, output, block_after("<!-- packaged example output without tier 7: c -->", "text")


def expect(name: str, got: str, want: str) -> None:
    if got != want:
        sys.exit(f"{name} printed\n{got}\nbut should print\n{want}")
    print(f"ok: {name}", flush=True)


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    library = Path(argv[0]).resolve()
    scratch = Path(tempfile.mkdtemp(prefix="check_c-"))
    try:
        check(library, scratch)
    finally:
        shutil.rmtree(scratch)
    return 0


def check(library: Path, scratch: Path) -> None:
    # The library under its SONAME, and each stand-in under the same name in front of a copy.
    places = {"library": scratch / "library"}
    places["library"].mkdir()
    shutil.copyfile(library, places["library"] / SONAME)
    for name, flags in STUBS.items():
        place = places[name] = scratch / name
        place.mkdir()
        (place / ENGINE).write_bytes(library.read_bytes().replace(f"{SONAME}\0".encode(), f"{ENGINE}\0".encode()))
        run(["gcc", "-shared", "-fPIC", "-std=c11", "-Wall", "-Wextra", "-Werror", *flags, str(TESTS / "tier_stub.c"),
             "-o", str(place / SONAME), f"-Wl,-soname,{SONAME}", f"-L{place}", "-Wl,--no-as-needed",
             f"-l:{ENGINE}",
             "-Wl,-rpath,$ORIGIN"], cwd=scratch)
    link = [f"-L{places['library']}", f"-l:{SONAME}"]

    def env(place: str) -> dict[str, str]:
        return {**os.environ, "LD_LIBRARY_PATH": str(places[place])}

    # The contract, plain and sanitized.
    for label, extra in (("plain", []), ("sanitized", SANITIZE)):
        program = scratch / f"contract-{label}"
        run(["gcc", *CFLAGS, *extra, str(TESTS / "c_contract.c"), *link, "-o", str(program)], cwd=scratch)
        expect(f"c_contract.c ({label})", run([str(program)], cwd=scratch, env=env("library")),
               "c_contract: all checks passed\n")

    # Eager binding against the library and every stand-in, with no experimental import.
    eager = scratch / "eager"
    run(["gcc", *CFLAGS, str(TESTS / "c_eager.c"), *link, "-Wl,-z,now", "-o", str(eager)], cwd=scratch)
    dynamic = run(["readelf", "-d", str(eager)], cwd=scratch)
    if f"Shared library: [{SONAME}]" not in dynamic or not re.search(r"\(FLAGS(_1)?\).*\bNOW\b", dynamic):
        sys.exit(f"c_eager must need {SONAME} and bind eagerly:\n{dynamic}")
    imported = {line.split()[-1] for line in run(["nm", "-D", "--undefined-only", str(eager)], cwd=scratch).splitlines()}
    imported = {name.split("@")[0] for name in imported if name.startswith("tp_")}
    stable = {row.split()[0] for row in (FFI / "abi/symbols.txt").read_text(encoding="utf-8").splitlines()
              if row and not row.startswith("#") and not row.split()[1].startswith("experimental")}
    if not imported or not imported <= stable:
        sys.exit(f"c_eager imports functions that are not stable exports: {sorted(imported - stable)}")
    print(f"ok: c_eager binds eagerly and imports {len(imported)} stable functions and nothing experimental")
    described = {"library": "the library", "replaced": "ABI 1.2 with tier 8 in place of tier 7",
                 "tierless": "ABI 1.2 with no experimental tier", "odd": "an unknown outcome"}
    for place, want in EAGER.items():
        expect(f"c_eager against {described[place]}", run([str(eager)], cwd=scratch, env=env(place)), want)

    # The guide's example, sanitized, with and without tier 7.
    program_text, output, tierless = readme_example()
    (scratch / "example.c").write_text(program_text, encoding="utf-8")
    example = scratch / "example"
    run(["gcc", *CFLAGS, *SANITIZE, "example.c", *link, "-o", str(example)], cwd=scratch)
    expect("the guide's C example, sanitized", run([str(example)], cwd=scratch, env=env("library")), output)
    expect("the guide's C example without tier 7, sanitized", run([str(example)], cwd=scratch, env=env("tierless")),
           tierless)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
