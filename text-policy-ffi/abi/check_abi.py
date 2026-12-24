"""Check that the C ABI only grows by addition, offline and with the toolchain the gate has.

    check_abi.py LIBRARY      compare a built shared library and the header with the tables here
    check_abi.py --self-test  show that each check fails on a break and passes an addition

The tables are symbols.txt (each exported function with the version that added it, and each member
of the experimental table), declarations.txt (each function's parameter and return types, each
constant's value, each typedef and each struct member's type, read from the header), layout.txt
(each stable struct's size and members on LP64) and frozen.txt (a digest of the entries of each
frozen version). A removed or changed entry of a stable version, an export or declaration the tables
do not list, an experimental function exported by name, an edited frozen version, or an entry newer
than the header's TP_ABI_VERSION_MINOR fails. A new function, constant or struct member passes when
its entries carry a version above every frozen one and the header's minor version is raised to it.
An experimental entry, marked with the tier it belongs to, may change only with a new tier: a new
table type and its own entries. The header must compile as C11 and C++17 with -Wall -Wextra -Werror
-pedantic. The SONAME, which carries the major version, is set and checked by
scripts/package-release.py, since only the packaged library has one.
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
# The experimental tier the header declares, and where its part of the header starts.
TIER = "experimental-7"
TIER_TABLE = "tp_experimental_v7_t"
TIER_START = "/*\n * Experimental tier 7:"
# Constants whose value is the header's own version, checked against the tables instead.
VERSION_CONSTANTS = {"TP_ABI_VERSION_MAJOR", "TP_ABI_VERSION_MINOR"}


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


def is_tier(version: str) -> bool:
    return version.startswith("experimental-")


@dataclass(frozen=True)
class Tables:
    symbols: dict[str, str]  # function or "TABLE.member" -> "MAJOR.MINOR" or a tier
    declarations: dict[str, str]  # declaration line -> version or tier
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


def check_version(version: str) -> None:
    if not is_tier(version):
        Version.parse(version)


def load_tables(directory: Path = HERE) -> Tables:
    symbols: dict[str, str] = {}
    for row in table_lines(directory / "symbols.txt"):
        name, version = row
        if name in symbols:
            raise ValueError(f"symbols.txt lists {name} twice")
        check_version(version)
        symbols[name] = version
    declarations: dict[str, str] = {}
    for row in table_lines(directory / "declarations.txt"):
        version, declaration = row[0], " ".join(row[1:])
        if declaration in declarations:
            raise ValueError(f"declarations.txt lists {declaration!r} twice")
        check_version(version)
        declarations[declaration] = version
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
    return Tables(symbols, declarations, layout, frozen)


def digest(tables: Tables, version: str) -> str:
    """The digest of every symbol, declaration and layout entry of `version`, in sorted order."""
    lines = sorted(
        [f"symbol {name}" for name, since in tables.symbols.items() if since == version]
        + [f"declaration {text}" for text, since in tables.declarations.items() if since == version]
        + [f"layout {key} {offset} {size}" for key, (offset, size, since) in tables.layout.items() if since == version]
    )
    return hashlib.sha256("\n".join(lines).encode("utf-8")).hexdigest()


def header_version(header: str) -> Version:
    major = re.search(r"#define TP_ABI_VERSION_MAJOR UINT32_C\((\d+)\)", header)
    minor = re.search(r"#define TP_ABI_VERSION_MINOR UINT32_C\((\d+)\)", header)
    if not major or not minor:
        raise ValueError("the header defines no TP_ABI_VERSION_MAJOR or TP_ABI_VERSION_MINOR")
    return Version(int(major[1]), int(minor[1]))


# Reading the header ------------------------------------------------------------------------


def statements(code: str) -> list[str]:
    """The C statements of `code`, without comments, preprocessor lines and inline helpers, split
    at top-level `;` with whitespace collapsed."""
    kept, rest = [], code
    while "static inline " in rest:
        before, after = rest.split("static inline ", 1)
        kept.append(before)
        rest = after.split("\n}\n", 1)[1] if "\n}\n" in after else ""
    kept.append(rest)
    code = re.sub(r"/\*.*?\*/", "", "".join(kept), flags=re.S)
    lines = [line.strip() for line in code.splitlines()]
    lines = [line for line in lines if not line.startswith("#") and line not in ('extern "C" {', "}")]
    found, current, depth = [], "", 0
    for ch in " ".join(lines):
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        elif ch == ";" and depth == 0:
            found.append(" ".join(current.split()))
            current = ""
            continue
        current += ch
    return found


def c_type(text: str) -> str:
    """`const uint8_t * *` as `const uint8_t**`."""
    return re.sub(r"\s*\*\s*", "*", " ".join(text.split())).strip()


def split_name(declaration: str) -> tuple[str, str]:
    """`const uint8_t *str_ptr` as `("const uint8_t*", "str_ptr")`."""
    match = re.fullmatch(r"(.*?[\s*])([A-Za-z_]\w*)", declaration.strip())
    if match is None:
        raise ValueError(f"cannot read the declaration {declaration!r}")
    return c_type(match[1]), match[2]


def signature(head: str, params: str) -> tuple[str, str]:
    """`tp_status_t tp_x` and `const uint8_t *p, size_t n` as `("tp_x", "tp_x(const uint8_t*, size_t) -> tp_status_t")`."""
    returns, name = split_name(head)
    types = [split_name(param)[0] for param in params.split(",") if param.strip() and param.strip() != "void"]
    return name, f"{name}({', '.join(types)}) -> {returns}"


def declarations(header: str) -> tuple[dict[str, str], dict[str, str], list[str]]:
    """What the header declares: each declaration line with "stable" or the tier, each function
    with its kind, and the members of the experimental table."""
    split = header.index(TIER_START)
    found: dict[str, str] = {}
    functions: dict[str, str] = {}
    members: list[str] = []
    for part, kind in ((header[:split], "stable"), (header[split:], TIER)):
        for name, value in re.findall(r"^#define (TP_\w+) UINT32_C\((\w+)\)$", part, re.M):
            if name not in VERSION_CONSTANTS:
                found[f"constant {name} {int(value, 0)}"] = kind
        for statement in statements(part):
            if match := re.fullmatch(r"typedef uint32_t (\w+)", statement):
                found[f"typedef {match[1]} uint32_t"] = kind
            elif match := re.fullmatch(r"typedef struct (\w+) \{(.*)\} \1", statement):
                struct, body = match[1], match[2]
                for member in filter(None, (member.strip() for member in body.split(";"))):
                    if "(*" in member:
                        returns, rest = member.split("(*", 1)
                        member_name, params = rest.split(")(", 1)
                        name, text = signature(f"{returns} {member_name}", params.rstrip(")"))
                        found[f"member {struct}.{text}"] = kind
                        members.append(f"{struct}.{name}")
                    else:
                        member_type, member_name = split_name(member)
                        found[f"member {struct}.{member_name} {member_type}"] = kind
            elif statement.startswith("typedef struct "):
                continue  # an opaque handle
            elif "(" in statement:
                # Every exported function is stable, wherever the header declares it: an
                # experimental call is only ever a table member.
                head, params = statement.split("(", 1)
                name, text = signature(head, params.rstrip(") "))
                found[f"function {text}"] = "stable"
                functions[name] = "stable"
            else:
                raise ValueError(f"the ABI check cannot read the statement {statement!r}")
    return found, functions, members


# Comparing ---------------------------------------------------------------------------------


@dataclass(frozen=True)
class Observed:
    exported: set[str]  # the library's tp_ functions
    declared: dict[str, str]  # the header's declaration lines: "stable" or the tier
    functions: dict[str, str]  # the header's functions: "stable" or the tier
    members: list[str]  # the experimental table's members, "TABLE.member"
    layout: dict[str, tuple[int, int]]  # layout.c's output, keyed "STRUCT.MEMBER", "STRUCT sizeof" or "STRUCT first"


def compare(tables: Tables, observed: Observed, header: Version) -> list[str]:
    """Every way the library and the header break the tables under the header's version."""
    errors = []
    for version, recorded in tables.frozen.items():
        if digest(tables, version) != recorded:
            errors.append(
                f"the entries of frozen ABI {version} changed: a frozen version is released, so add with a new "
                f"minor version instead (frozen.txt records {recorded[:16]}..., the tables give {digest(tables, version)[:16]}...)"
            )
    versions = [since for since in tables.symbols.values() if not is_tier(since)]
    versions += [since for since in tables.declarations.values() if not is_tier(since)]
    versions += [since for _, _, since in tables.layout.values()]
    for since in sorted(set(versions)):
        version = Version.parse(since)
        if version.major != header.major or header < version:
            errors.append(f"an entry is for ABI {since}, but the header is ABI {header}: raise TP_ABI_VERSION_MINOR")

    # Functions: every stable one exported and listed, and no experimental one exported.
    stable = {name for name, since in tables.symbols.items() if not is_tier(since)}
    listed_members = {name for name, since in tables.symbols.items() if is_tier(since)}
    for name in sorted(stable - observed.exported):
        errors.append(f"removed symbol {name} (ABI {tables.symbols[name]}): a removal is a new major version")
    for name in sorted(observed.exported - stable):
        if any(member.split(".", 1)[1] == name.removeprefix("tp_") for member in observed.members):
            errors.append(f"experimental function {name} is exported by name: reach it only through {TIER_TABLE}")
        else:
            errors.append(
                f"new symbol {name} is not in symbols.txt: list it with the minor version that adds it and raise "
                "TP_ABI_VERSION_MINOR"
            )
    header_stable = {name for name, kind in observed.functions.items() if kind == "stable"}
    if header_stable != stable:
        errors.append(f"the header's functions and symbols.txt differ: {sorted(header_stable ^ stable)}")
    for name in sorted(set(observed.members) - listed_members):
        errors.append(f"table member {name} is not in symbols.txt: list it under {TIER}, in a new tier")
    for name in sorted(listed_members - set(observed.members)):
        errors.append(f"table member {name} is gone: a changed table is a new tier with its own entries")

    # Declarations: types, values and members as listed, by version or tier.
    for text in sorted(set(tables.declarations) - set(observed.declared)):
        since = tables.declarations[text]
        if is_tier(since):
            errors.append(f"{since} declaration changed or gone: {text!r}: a changed experimental call is a new tier")
        else:
            errors.append(f"declaration of ABI {since} changed or gone: {text!r}: a changed signature or value is a new major version")
    for text in sorted(set(observed.declared) - set(tables.declarations)):
        kind = observed.declared[text]
        where = f"under {kind}" if kind != "stable" else "with the minor version that adds it"
        errors.append(f"new declaration {text!r} is not in declarations.txt: list it {where}")
    for text, kind in observed.declared.items():
        since = tables.declarations.get(text)
        if since is not None and (kind == "stable") == is_tier(since):
            errors.append(f"{text!r} is {kind} in the header but listed under {since}")

    # Layout of the stable structs.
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
        # The header's published minimum, such as TP_VIOLATION_V1_0_SIZE, is the first size.
        first = observed.layout.get(f"{struct} first")
        if first is not None and first[1] != history[0][1]:
            errors.append(f"{struct}'s first published size is {history[0][1]}, the header gives {first[1]}")
    for key in sorted(set(expected) | {key for key in observed.layout if not key.endswith(" first")}):
        if key not in observed.layout:
            errors.append(f"{key} is gone from the header: a removal is a new major version")
        elif key not in expected:
            errors.append(f"new {key} is not in layout.txt: list it with the minor version that adds it")
        elif observed.layout[key] != expected[key]:
            errors.append(f"{key} is (offset, size) {observed.layout[key]}, layout.txt has {expected[key]}: a changed layout is a new major version")
    return errors


# Running -----------------------------------------------------------------------------------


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
        key = f"{fields[0]} {fields[1]}" if fields[1] in ("sizeof", "first") else fields[0]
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
    declared, functions, members = declarations(header)
    with tempfile.TemporaryDirectory() as scratch:
        check_header_compiles(Path(scratch))
        observed = Observed(exported_symbols(library), declared, functions, members, observed_layout(Path(scratch)))
        errors += compare(load_tables(), observed, version)
    return errors


def self_test() -> None:
    """Each check fails on its break and passes the matching addition, on the committed tables."""
    tables = load_tables()
    header = HEADER.read_text(encoding="utf-8")
    declared, functions, members = declarations(header)
    exported = {name for name, since in tables.symbols.items() if not is_tier(since)}
    layout = {key: (offset, size) for key, (offset, size, _) in tables.layout.items() if " sizeof " not in key}
    layout |= {f"{key.split()[0]} sizeof": (0, size) for key, (_, size, _) in tables.layout.items() if " sizeof " in key}
    observed = Observed(exported, declared, functions, members, layout)
    # The header's version, and the minor version an addition would take next.
    current = header_version(header)
    following = Version(current.major, current.minor + 1)
    later = str(following)
    cases = 0

    def check(errors: list[str], needle: str | None, case: str) -> None:
        nonlocal cases
        if needle is None and errors:
            raise SystemExit(f"self-test: {case}: expected no error, got {errors}")
        if needle is not None and not any(needle in error for error in errors):
            raise SystemExit(f"self-test: {case}: expected an error with {needle!r}, got {errors}")
        cases += 1

    def swap(old: str, new: str, kind: str = "stable") -> Observed:
        if old not in declared:
            raise SystemExit(f"self-test: the header declares no {old!r}")
        return replace(observed, declared={**{t: k for t, k in declared.items() if t != old}, new: kind})

    check(compare(tables, observed, current), None, "the committed tables")
    check(compare(tables, replace(observed, exported=exported - {"tp_admit_bytes"}), current), "removed symbol tp_admit_bytes", "a removed symbol")
    new_call = replace(observed, exported=exported | {"tp_new_call"}, functions={**functions, "tp_new_call": "stable"})
    check(compare(tables, new_call, current), "new symbol tp_new_call", "an unlisted export")
    check(compare(tables, replace(observed, exported=exported | {"tp_inspect_bytes"}), current),
          "experimental function tp_inspect_bytes is exported by name", "an experimental function exported")
    as_frozen = replace(tables, symbols={**tables.symbols, "tp_new_call": "1.0"})
    check(compare(as_frozen, new_call, current), "frozen ABI 1.0 changed", "an addition under a frozen version")
    added = replace(tables, symbols={**tables.symbols, "tp_new_call": later})
    check(compare(added, new_call, current), "raise TP_ABI_VERSION_MINOR", "an addition without a minor bump")
    check(compare(added, new_call, following), None, "an addition with a minor bump")
    parse = "function tp_policy_parse(const uint8_t*, size_t, TpPolicy**, tp_policy_error_t*, tp_diagnostic_t*) -> tp_status_t"
    check(compare(tables, swap(parse, parse.replace("tp_diagnostic_t*", "uint8_t*, size_t, size_t*")), current),
          "a changed signature or value is a new major version", "a changed signature")
    check(compare(tables, swap("constant TP_STATUS_BUFFER_TOO_SMALL 4", "constant TP_STATUS_BUFFER_TOO_SMALL 40"), current),
          "'constant TP_STATUS_BUFFER_TOO_SMALL 4'", "a changed constant")
    check(compare(tables, swap("member tp_violation_t.unit tp_unit_t", "member tp_violation_t.unit uint64_t"), current),
          "'member tp_violation_t.unit tp_unit_t'", "a changed member type")
    with_constant = replace(observed, declared={**declared, "constant TP_NEW_THING 1": "stable"})
    check(compare(tables, with_constant, current), "new declaration 'constant TP_NEW_THING 1'", "an unlisted constant")
    listed_constant = replace(tables, declarations={**tables.declarations, "constant TP_NEW_THING 1": later})
    check(compare(listed_constant, with_constant, following), None, "a listed constant with a minor bump")
    member = next(text for text in declared if text.startswith(f"member {TIER_TABLE}.inspect_bytes("))
    check(compare(tables, swap(member, member.replace("size_t", "uint32_t", 1), TIER), current),
          "a changed experimental call is a new tier", "a changed table member")
    check(compare(tables, replace(observed, members=[m for m in members if not m.endswith(".check_utf16")]), current),
          f"table member {TIER_TABLE}.check_utf16 is gone", "a removed table member")
    moved = {**layout, "tp_options_t.input_bytes": (16, 8)}
    check(compare(tables, replace(observed, layout=moved), current), "tp_options_t.input_bytes is (offset, size) (16, 8)", "a changed offset")
    grown_layout = {**tables.layout, "tp_options_t.later": (32, 8, later), f"tp_options_t sizeof {later}": (0, 40, later)}
    grown = replace(tables, layout=grown_layout)
    grown_observed = replace(observed, layout={**layout, "tp_options_t.later": (32, 8), "tp_options_t sizeof": (0, 40)})
    check(compare(grown, grown_observed, current), "raise TP_ABI_VERSION_MINOR", "growth without a minor bump")
    check(compare(grown, grown_observed, following), None, "growth at the end with a minor bump")
    inserted = replace(tables, layout={**grown_layout, "tp_options_t.later": (4, 4, later)})
    check(compare(inserted, replace(grown_observed, layout={**grown_observed.layout, "tp_options_t.later": (4, 4)}), following),
          "only at the end", "a member inserted before the end")
    check(compare(tables, replace(observed, layout={**layout, "tp_options_t sizeof": (0, 40)}), current), "tp_options_t sizeof", "a member the program does not print")
    check(compare(tables, replace(observed, layout={**layout, "tp_violation_t first": (0, 63)}), current),
          "tp_violation_t's first published size is 64", "a changed minimum prefix")
    print(f"check_abi.py self-test passed: {cases} cases")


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
                print(
                    f"ABI {header_version(HEADER.read_text(encoding='utf-8'))} and {TIER}: {len(tables.symbols)} symbols, "
                    f"{len(tables.declarations)} declarations and {len(tables.layout)} layout entries as listed"
                )
            return int(bool(errors))
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
