"""Check that the C ABI only grows by addition, offline and with the toolchain the gate has.

    check_abi.py LIBRARY      compare a built shared library and the header with the tables here
    check_abi.py --self-test  show that each check fails on a break and passes an addition

The tables are symbols.txt (each exported symbol and the version that added it), layout.txt (each
stable struct's size and members on LP64) and frozen.txt (a digest of the entries of each frozen
version). A removed symbol, a changed offset or size, a member inserted before the end, an export
or member the tables do not list, an edited frozen entry, or an entry newer than the header's
TP_ABI_VERSION_MINOR fails. A new symbol or a struct grown at its end passes when its entries carry
a version above every frozen one and the header's minor version is raised to it. The header must
compile as C11 and C++17 with -Wall -Wextra -Werror -pedantic. The SONAME, which carries the major
version, is set and checked by scripts/package-release.py, since only the packaged library has one.
"""

from __future__ import annotations

import ctypes
import hashlib
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass, replace
from pathlib import Path

HERE = Path(__file__).resolve().parent
HEADER = HERE.parent / "include/text_policy.h"
EXPERIMENTAL = "experimental"


@dataclass(frozen=True)
class Version:
    major: int
    minor: int

    @classmethod
    def parse(cls, text: str) -> Version:
        match = re.fullmatch(r"(\d+)\.(\d+)", text)
        if not match:
            raise ValueError(f"not a MAJOR.MINOR version: {text!r}")
        return cls(int(match[1]), int(match[2]))

    def __str__(self) -> str:
        return f"{self.major}.{self.minor}"

    def __lt__(self, other: Version) -> bool:
        return (self.major, self.minor) < (other.major, other.minor)

    def __le__(self, other: Version) -> bool:
        return (self.major, self.minor) <= (other.major, other.minor)


@dataclass(frozen=True)
class Tables:
    symbols: dict[str, str]  # symbol -> "MAJOR.MINOR" or "experimental"
    layout: dict[str, tuple[int, int, str]]  # "STRUCT.MEMBER" or "STRUCT sizeof VERSION" -> (offset, size, version)
    frozen: dict[str, str]  # version -> digest


def table_lines(path: Path) -> list[list[str]]:
    rows = []
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if line.strip() and not line.startswith("#"):
            rows.append(line.split())
            if len(rows[-1]) < 2:
                raise ValueError(f"{path.name}:{number}: too few fields: {line!r}")
    return rows


def load_tables(directory: Path = HERE) -> Tables:
    symbols: dict[str, str] = {}
    for row in table_lines(directory / "symbols.txt"):
        name, version = row
        if name in symbols:
            raise ValueError(f"symbols.txt lists {name} twice")
        if version != EXPERIMENTAL:
            Version.parse(version)
        symbols[name] = version
    layout: dict[str, tuple[int, int, str]] = {}
    for row in table_lines(directory / "layout.txt"):
        if row[1] == "sizeof":
            struct, _, offset, size, version = row
            key = f"{struct} sizeof {version}"
        else:
            key, offset, size, version = row
        if key in layout:
            raise ValueError(f"layout.txt lists {key} twice")
        Version.parse(version)
        layout[key] = (int(offset), int(size), version)
    frozen = {version: digest for version, digest in table_lines(directory / "frozen.txt")}
    return Tables(symbols, layout, frozen)


def digest(tables: Tables, version: str) -> str:
    """The digest of every symbol and layout entry of `version`, in sorted order."""
    lines = sorted(
        [f"symbol {name}" for name, since in tables.symbols.items() if since == version]
        + [f"layout {key} {offset} {size}" for key, (offset, size, since) in tables.layout.items() if since == version]
    )
    return hashlib.sha256("\n".join(lines).encode("utf-8")).hexdigest()


def header_version(header: str) -> Version:
    major = re.search(r"#define TP_ABI_VERSION_MAJOR UINT32_C\((\d+)\)", header)
    minor = re.search(r"#define TP_ABI_VERSION_MINOR UINT32_C\((\d+)\)", header)
    if not major or not minor:
        raise ValueError("the header defines no TP_ABI_VERSION_MAJOR or TP_ABI_VERSION_MINOR")
    return Version(int(major[1]), int(minor[1]))


def compare(
    tables: Tables, exported: set[str], observed: dict[str, tuple[int, int]], header: Version
) -> list[str]:
    """Every way `exported` (the library's symbols) and `observed` (layout.c's output, keyed
    "STRUCT.MEMBER" or "STRUCT sizeof") break the tables under the header's version `header`."""
    errors = []
    for version, recorded in tables.frozen.items():
        if digest(tables, version) != recorded:
            errors.append(
                f"the entries of frozen ABI {version} changed: a frozen version is released, so add with a new "
                f"minor version instead (frozen.txt records {recorded[:16]}..., the tables give {digest(tables, version)[:16]}...)"
            )
    versions = [since for since in tables.symbols.values() if since != EXPERIMENTAL]
    versions += [since for _, _, since in tables.layout.values()]
    for since in sorted(set(versions)):
        version = Version.parse(since)
        if version.major != header.major or header < version:
            errors.append(f"an entry is for ABI {since}, but the header is ABI {header}: raise TP_ABI_VERSION_MINOR")
    for name in sorted(set(tables.symbols) - exported):
        if tables.symbols[name] == EXPERIMENTAL:
            errors.append(f"experimental symbol {name} is gone: remove it from symbols.txt with a new TP_EXPERIMENTAL_ABI_VERSION")
        else:
            errors.append(f"removed symbol {name} (ABI {tables.symbols[name]}): a removal is a new major version")
    for name in sorted(exported - set(tables.symbols)):
        errors.append(
            f"new symbol {name} is not in symbols.txt: list it with the minor version that adds it and raise "
            "TP_ABI_VERSION_MINOR, or as experimental"
        )
    expected: dict[str, tuple[int, int]] = {}
    sizes: dict[str, list[tuple[Version, int]]] = {}
    for key, (offset, size, since) in tables.layout.items():
        if " sizeof " in key:
            struct = key.split()[0]
            sizes.setdefault(struct, []).append((Version.parse(since), size))
        else:
            expected[key] = (offset, size)
    for struct, history in sizes.items():
        history.sort(key=lambda entry: (entry[0].major, entry[0].minor))
        expected[f"{struct} sizeof"] = (0, history[-1][1])
        for key, (offset, _, since) in tables.layout.items():
            if " sizeof " in key or not key.startswith(f"{struct}."):
                continue
            earlier = [size for version, size in history if version < Version.parse(since)]
            if earlier and offset < earlier[-1]:
                errors.append(
                    f"{key} ({since}) is at offset {offset}, inside the {earlier[-1]} bytes {struct} had before: "
                    "a minor version adds members only at the end"
                )
    for key in sorted(set(expected) | set(observed)):
        if key not in observed:
            errors.append(f"{key} is gone from the header: a removal is a new major version")
        elif key not in expected:
            errors.append(f"new {key} is not in layout.txt: list it with the minor version that adds it")
        elif observed[key] != expected[key]:
            errors.append(f"{key} is (offset, size) {observed[key]}, layout.txt has {expected[key]}: a changed layout is a new major version")
    return errors


def run(command: list[str], **kwargs: object) -> str:
    result = subprocess.run(command, capture_output=True, text=True, check=False, **kwargs)  # type: ignore[call-overload]
    if result.returncode != 0:
        raise SystemExit(f"{' '.join(command)} failed:\n{result.stdout}{result.stderr}")
    return result.stdout


def exported_symbols(library: Path) -> set[str]:
    output = run(["nm", "-D", "--defined-only", str(library)])
    return {fields[2] for fields in (line.split() for line in output.splitlines()) if len(fields) == 3 and fields[1] == "T" and fields[2].startswith("tp_")}


def observed_layout(scratch: Path) -> dict[str, tuple[int, int]]:
    program = scratch / "layout"
    run(["gcc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic", f"-I{HEADER.parent}", str(HERE / "layout.c"), "-o", str(program)])
    observed = {}
    for line in run([str(program)]).splitlines():
        fields = line.split()
        key = f"{fields[0]} sizeof" if fields[1] == "sizeof" else fields[0]
        observed[key] = (int(fields[-2]), int(fields[-1]))
    return observed


def check_header_compiles(scratch: Path) -> None:
    source = scratch / "header.c"
    source.write_text('#include <string.h>\n#include "text_policy.h"\n', encoding="utf-8")
    for compiler, standard, language in (("gcc", "-std=c11", "c"), ("g++", "-std=c++17", "c++")):
        run([compiler, standard, "-Wall", "-Wextra", "-Werror", "-pedantic", "-x", language, "-fsyntax-only", f"-I{HEADER.parent}", str(source)])


def check_library(library: Path) -> list[str]:
    header = HEADER.read_text(encoding="utf-8")
    version = header_version(header)
    errors = []
    lib = ctypes.CDLL(str(library))
    lib.tp_abi_version.restype = ctypes.c_uint32
    reported = lib.tp_abi_version()
    if reported != (version.major << 16 | version.minor):
        errors.append(f"the library reports ABI {reported >> 16}.{reported & 0xFFFF}, the header {version}")
    with tempfile.TemporaryDirectory() as scratch:
        check_header_compiles(Path(scratch))
        errors += compare(load_tables(), exported_symbols(library), observed_layout(Path(scratch)), version)
    return errors


def self_test() -> None:
    """Each check fails on its break and passes the matching addition, on the committed tables."""
    tables = load_tables()
    exported = {name for name in tables.symbols}
    observed = {key: (offset, size) for key, (offset, size, _) in tables.layout.items() if " sizeof " not in key}
    observed |= {f"{key.split()[0]} sizeof": (0, size) for key, (_, size, _) in tables.layout.items() if " sizeof " in key}
    # The header's version, and the minor version an addition would take next.
    current = header_version(HEADER.read_text(encoding="utf-8"))
    following = Version(current.major, current.minor + 1)
    later = str(following)

    def expect(errors: list[str], needle: str | None, case: str) -> None:
        if needle is None and errors:
            raise SystemExit(f"self-test: {case}: expected no error, got {errors}")
        if needle is not None and not any(needle in error for error in errors):
            raise SystemExit(f"self-test: {case}: expected an error with {needle!r}, got {errors}")

    expect(compare(tables, exported, observed, current), None, "the committed tables")
    expect(compare(tables, exported - {"tp_admit_bytes"}, observed, current), "removed symbol tp_admit_bytes", "a removed symbol")
    expect(compare(tables, exported | {"tp_new_call"}, observed, current), "new symbol tp_new_call", "an unlisted export")
    as_frozen = replace(tables, symbols={**tables.symbols, "tp_new_call": "1.0"})
    expect(compare(as_frozen, exported | {"tp_new_call"}, observed, current), "frozen ABI 1.0 changed", "an addition under a frozen version")
    added = replace(tables, symbols={**tables.symbols, "tp_new_call": later})
    expect(compare(added, exported | {"tp_new_call"}, observed, current), "raise TP_ABI_VERSION_MINOR", "an addition without a minor bump")
    expect(compare(added, exported | {"tp_new_call"}, observed, following), None, "an addition with a minor bump")
    moved = {**observed, "tp_options_t.input_bytes": (16, 8)}
    expect(compare(tables, exported, moved, current), "tp_options_t.input_bytes is (offset, size) (16, 8)", "a changed offset")
    grown_layout = {**tables.layout, "tp_options_t.later": (32, 8, later), f"tp_options_t sizeof {later}": (0, 40, later)}
    grown = replace(tables, layout=grown_layout)
    grown_observed = {**observed, "tp_options_t.later": (32, 8), "tp_options_t sizeof": (0, 40)}
    expect(compare(grown, exported, grown_observed, current), "raise TP_ABI_VERSION_MINOR", "growth without a minor bump")
    expect(compare(grown, exported, grown_observed, following), None, "growth at the end with a minor bump")
    inserted = replace(tables, layout={**grown_layout, "tp_options_t.later": (4, 4, later)})
    expect(compare(inserted, exported, {**grown_observed, "tp_options_t.later": (4, 4)}, following), "only at the end", "a member inserted before the end")
    expect(compare(tables, exported, {**observed, "tp_options_t sizeof": (0, 40)}, current), "tp_options_t sizeof", "a member the program does not print")
    print("check_abi.py self-test passed: 11 cases")


def main(argv: list[str]) -> int:
    match argv:
        case ["--self-test"]:
            self_test()
            return 0
        case [library]:
            errors = check_library(Path(library))
            for error in errors:
                print(f"ABI: {error}", file=sys.stderr)
            if not errors:
                tables = load_tables()
                print(f"ABI {header_version(HEADER.read_text(encoding='utf-8'))}: {len(tables.symbols)} symbols and {len(tables.layout)} layout entries as listed")
            return int(bool(errors))
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
