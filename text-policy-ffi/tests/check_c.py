"""Check the C library from C, as a consumer builds and runs it, offline with gcc.

    check_c.py LIBRARY

LIBRARY is a built libtext_policy_ffi.so: the debug build in scripts/gate.sh, the packaged library
in scripts/package-release.py. Each program is linked against it as libtext_policy_ffi.so.1, the
packaged SONAME, and runs from that name:

- c_contract.c, plain and under AddressSanitizer and UndefinedBehaviorSanitizer: the text writers
  and diagnostics, refusal enumeration, refusal information, batch admission and the struct-size
  rule;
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
REFUSED_IN_WORDS = "refuse: contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE)\n"
REFUSED_STABLY = "refuse: direction-overrides@1 at 1..4 of 1 violations\n"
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


def readme_example(text: str | None = None) -> tuple[str, str, str]:
    """The guide's C program, what it prints, and what it prints without tier 7."""
    if text is None:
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


def check_eager_metadata(dynamic: str, imported: set[str], stable: set[str]) -> None:
    if f"Shared library: [{SONAME}]" not in dynamic or not re.search(r"\(FLAGS(_1)?\).*\bNOW\b", dynamic):
        sys.exit(f"c_eager must need {SONAME} and bind eagerly:\n{dynamic}")
    if not imported or not imported <= stable:
        sys.exit(f"c_eager imports functions that are not stable exports: {sorted(imported - stable)}")


def expect(name: str, got: str, want: str) -> None:
    if got != want:
        sys.exit(f"{name} printed\n{got}\nbut should print\n{want}")
    print(f"ok: {name}", flush=True)


def self_test() -> None:
    def require_exit(fn, needle: str, case: str) -> None:
        try:
            fn()
        except SystemExit as err:
            if needle in str(err):
                return
            raise SystemExit(f"self-test: {case}: expected {needle!r}, got {err!r}") from None
        raise SystemExit(f"self-test: {case}: expected SystemExit containing {needle!r}")

    require_exit(lambda: expect("demo", "wrong\n", "right\n"), "but should print", "expect mismatch")
    good_dyn = f" 0x0000000000000001 (NEEDED) Shared library: [{SONAME}]\n 0x000000006ffffffb (FLAGS_1) Flags: NOW\n"
    check_eager_metadata(good_dyn, {"tp_admit_bytes"}, {"tp_admit_bytes"})
    require_exit(
        lambda: check_eager_metadata(f"Shared library: [{SONAME}]\n", {"tp_admit_bytes"}, {"tp_admit_bytes"}),
        "bind eagerly",
        "missing NOW flag",
    )
    require_exit(
        lambda: check_eager_metadata("FLAGS_1 NOW\n", {"tp_admit_bytes"}, {"tp_admit_bytes"}),
        SONAME,
        "missing SONAME",
    )
    require_exit(
        lambda: check_eager_metadata(good_dyn, {"tp_inspect_bytes"}, {"tp_admit_bytes"}),
        "not stable exports",
        "experimental import",
    )
    require_exit(lambda: readme_example("no markers"), "README needs exactly one", "missing README marker")
    print("check_c.py self-test passed.")


def main(argv: list[str]) -> int:
    if argv == ["--self-test"]:
        self_test()
        return 0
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
    imported = {line.split()[-1] for line in run(["nm", "-D", "--undefined-only", str(eager)], cwd=scratch).splitlines()}
    imported = {name.split("@")[0] for name in imported if name.startswith("tp_")}
    stable = {row.split()[0] for row in (FFI / "abi/symbols.txt").read_text(encoding="utf-8").splitlines()
              if row and not row.startswith("#") and not row.split()[1].startswith("experimental")}
    check_eager_metadata(dynamic, imported, stable)
    print(f"ok: c_eager binds eagerly and imports {len(imported)} stable functions and nothing experimental")
    described = {"library": "the library", "replaced": "ABI 1.1 with tier 8 in place of tier 7",
                 "tierless": "ABI 1.1 with no experimental tier", "odd": "an unknown outcome"}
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
