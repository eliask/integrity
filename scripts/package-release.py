"""Build text-policy's release packages for Linux into target/release-packages/, offline, and
prove that each one installs and runs outside the repository.

    uv run --offline --no-project python -I scripts/package-release.py
    python3 -I scripts/package-release.py wheel TARGET LIBRARY OUT_DIR
    python3 -I scripts/package-release.py c TARGET LIBRARY OUT_DIR
    python3 -I scripts/package-release.py js WASM SIMD_WASM ADMIT_WASM ADMIT_SIMD_WASM OUT_DIR

The other forms are the release's, which release.yml runs with the libraries it built:

- wheel, once per target: the Python wheel for PyPI around a shared library built for TARGET,
  tagged as WHEEL_TARGETS says; release.yml checks each tag.
- c, on each Linux CPU, with the glibc 2.17 library: c/ assembled as below, proved on this machine
  as below, and packed as text-policy-c-VERSION-TARGET.tar.gz, with a .sha256 beside it.
- js, once: js/ assembled and proved as below around the four WebAssembly modules (the default and
  the admission-only module, each as a baseline build and as a build with WebAssembly SIMD, the
  `-C target-feature=+simd128` ones), and its .tgz copied to OUT_DIR.

Packages, each directory with a SHA256SUMS of its files:

- c/: the header, the shared library, the licenses and example.c;
- python/: a wheel holding the binding, its py.typed marker and the shared library, tagged for
  this machine only (linux_MACHINE), which uv installs for the proof and PyPI refuses;
- js/: the JavaScript package, with its type declarations, as a directory and as the .tgz npm
  installs;
- crates/: bounded-unicode and text-policy as `cargo package` makes them for crates.io, each
  holding only the files its Cargo.toml `include` names, which CRATE_FILES checks;
- rust-docs/: the text-policy API documentation as HTML, without source pages;
- docs/: the guides, the specification with its vectors and the C header, at their repository
  paths. The vector generator and checker beside the vectors are maintainer tools and stay out.

Every link from a packaged page to a repository file outside its package names the commit the
packages are built from, never a branch, so the tracked files must be committed first.

Only the packaged shared library has a SONAME, libtext_policy_ffi.so.MAJOR with the header's
TP_ABI_VERSION_MAJOR, which this script links in, so a program linked against the package never
loads a library of another major version. A plain `cargo build` gives a library without one, which
links and runs by its own name.

The shared library in c/ and in the local wheel is the release build when the cargo-zigbuild that
packaging/wheel-tools.txt pins is on PATH: linked against glibc 2.17, as the manylinux2014 wheel's
is. Install the pinned tools in a virtual environment and put its bin/ first on PATH for that. The
script then checks that the library needs no newer glibc than the FFI guide's Dependencies states.
Without the tool it builds with this machine's toolchain, which links this machine's glibc, and says
so: it prints the glibc the library needs, and the packaged README's Dependencies opens with a note
that the package is a local build with that higher minimum.

Each proof installs the package in a fresh directory, with no network, runs the FFI guide's
example for that language (text-policy-ffi/README.md) against it and requires the output the
guide shows; the JavaScript proof also parses a policy string the Python package wrote. The Rust
proof points a fresh Cargo home's crates.io at the packaged crates alone, builds the text-policy
README's example as a project depending on `text-policy = "VERSION"`, installs `text-inspect` with
`cargo install text-policy`, and requires its version line to name the commit, its help to run and
each preset to refuse a direction override. The C proof
also requires that the shared library and the programs linked with each library need only the C
runtime the guide names, and runs text-policy-ffi/tests/check_c.py against the packaged library:
the contract, eager binding against later compatible stand-ins, and the guide's example under the
sanitizers with and without experimental tier 7. The guide's
install commands must name the files built here. The version comes from text-policy-ffi's
Cargo.toml. The builds use the gate's offline Cargo cache, so prepare it first
(text-policy/tools/README.md#prepare-the-offline-gate); the packaging also needs readelf, nm,
gcc, g++, node and npm.
"""

from __future__ import annotations

import argparse
import base64
import gzip
import hashlib
import io
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FFI = ROOT / "text-policy-ffi"
README = FFI / "README.md"
RELEASE = ROOT / "target/release-packages"
# Scratch for the proofs' installations, removed when they pass.
WORK = ROOT / "target/release-packages-work"
# The documentation's own Cargo target directory, kept between runs as Cargo's are.
DOC_TARGET = ROOT / "target/release-packages-doc"
CARGO_HOME = ROOT / "target/gate/cargo"
SIMD_RUSTFLAGS = "-Ctarget-feature=+simd128"
VERSION = tomllib.loads((FFI / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
# Release wheels: each target's shared library and platform tags. The Linux libraries link
# glibc 2.17 (cargo-zigbuild) or musl dynamically; release.yml confirms each tag with auditwheel,
# and the macOS minimum with otool.
WHEEL_TARGETS = {
    "x86_64-unknown-linux-gnu": ("libtext_policy_ffi.so", "manylinux_2_17_x86_64.manylinux2014_x86_64"),
    "aarch64-unknown-linux-gnu": ("libtext_policy_ffi.so", "manylinux_2_17_aarch64.manylinux2014_aarch64"),
    "x86_64-unknown-linux-musl": ("libtext_policy_ffi.so", "musllinux_1_2_x86_64"),
    "aarch64-unknown-linux-musl": ("libtext_policy_ffi.so", "musllinux_1_2_aarch64"),
    "x86_64-apple-darwin": ("libtext_policy_ffi.dylib", "macosx_10_12_x86_64"),
    "aarch64-apple-darwin": ("libtext_policy_ffi.dylib", "macosx_11_0_arm64"),
    "x86_64-pc-windows-msvc": ("text_policy_ffi.dll", "win_amd64"),
}
TOOLS = ["cargo", "readelf", "nm", "gcc", "g++", "node", "npm", "uv", "git"]
# The targets the C package is built for, each with its glibc dynamic loader.
C_TARGETS = {"x86_64-unknown-linux-gnu": "ld-linux-x86-64.so.2", "aarch64-unknown-linux-gnu": "ld-linux-aarch64.so.1"}


def release_needs(target: str) -> set[str]:
    """What the release library needs at run time on `target`, exactly as the FFI guide's
    Dependencies says: glibc alone."""
    return {"libc.so.6", "libpthread.so.0", "libdl.so.2", C_TARGETS[target]}


def c_runtime(target: str) -> set[str]:
    """What a local build of the library may also need, the GCC runtime, and a program linked with
    it the C runtime besides; nothing else."""
    return release_needs(target) | {"libgcc_s.so.1", "libm.so.6"}



# The release library's glibc, from the manylinux tag of the wheel built around it, and the tool
# that links it, pinned in WHEEL_TOOLS.
GLIBC_FLOOR = ".".join(re.findall(r"manylinux_(\d+)_(\d+)_", WHEEL_TARGETS["x86_64-unknown-linux-gnu"][1])[0])
WHEEL_TOOLS = ROOT / "packaging/wheel-tools.txt"
# The guide's Python example names the one edition the default build installs.
EDITION_LINE = re.compile(r'^EDITION = "([^"]+)"$', re.M)
SOURCE_URL = "https://github.com/eliask/integrity"
# The release documentation: these tracked files and directories, except anything in the vector
# directory but the vectors themselves.
DOCS = ["text-policy/README.md", "text-policy/docs", "text-policy/spec", "text-policy-ffi/README.md",
        "text-policy-ffi/include/text_policy.h"]
VECTORS = "text-policy/spec/vectors/"
MARKDOWN_LINK = re.compile(r"\[([^\]]+)\]\(([^)\s]+)\)")
SUMMARY = "Admit text under a pinned text policy, with the bundled text-policy library."
# The crates' keywords, which the Python and JavaScript packages share.
KEYWORDS = tomllib.loads((ROOT / "text-policy/Cargo.toml").read_text(encoding="utf-8"))["package"]["keywords"]
ZIP_TIME = (1980, 1, 1, 0, 0, 0)
# The crates for crates.io, in publication order: text-policy depends on bounded-unicode. Each may
# hold only these files; anything else, such as tests, tools or evidence, is a packaging defect.
CRATES = ["bounded-unicode", "text-policy"]
CRATE_FILES = {
    "bounded-unicode": re.compile(
        r"\.cargo_vcs_info\.json|Cargo\.(toml|toml\.orig|lock)|README\.md|LICENSE"
        r"|tools/ucd-[0-9.]+/UNICODE-LICENSE\.txt|src/normalization/LICENSES\.md|src/[a-z_/]+\.rs"
    ),
    "text-policy": re.compile(
        r"\.cargo_vcs_info\.json|Cargo\.(toml|toml\.orig|lock)|README\.md|LICENSE|LICENSES\.md"
        r"|UNICODE-LICENSE\.txt|build\.rs|catalogue\.toml|src/[a-z0-9_/-]+\.rs"
    ),
}
# crates.io refuses a larger .crate.
CRATE_LIMIT = 10 * 1024 * 1024


def soname() -> str:
    """The packaged library's SONAME, which carries the header's ABI major version."""
    found = re.findall(r"^#define TP_ABI_VERSION_MAJOR UINT32_C\((\d+)\)$",
                       (FFI / "include/text_policy.h").read_text(encoding="utf-8"), re.M)
    if len(found) != 1:
        sys.exit("text_policy.h must define TP_ABI_VERSION_MAJOR once")
    return f"libtext_policy_ffi.so.{found[0]}"


SONAME = soname()


def unicode_license() -> Path:
    """The one Unicode license text the bundled UCD data carries."""
    found = sorted(ROOT.glob("bounded-unicode/tools/ucd-*/UNICODE-LICENSE.txt"))
    if not found or len({path.read_bytes() for path in found}) != 1:
        sys.exit(f"expected one Unicode license text, found {found}")
    return found[0]


LICENSES = {
    "LICENSE": ROOT / "LICENSE",
    "LICENSES.md": ROOT / "bounded-unicode/src/normalization/LICENSES.md",
    "UNICODE-LICENSE.txt": unicode_license(),
}


def run(command: list[str], *, cwd: Path = ROOT, env: dict[str, str] | None = None) -> str:
    print("+", " ".join(command), flush=True)
    done = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"{command[0]} failed ({done.returncode}):\n{done.stdout}\n{done.stderr}")
    return done.stdout


def cargo(*args: str, target_dir: Path = ROOT / "target", rustc_args: tuple[str, ...] = (),
          program: str = "cargo", extra_env: dict[str, str] | None = None) -> None:
    """Cargo as scripts/gate.sh runs it: offline, from the gate's cache. `rustc_args` go to the
    final crate's rustc, as `cargo rustc -- ARGS` passes them. `program` is cargo or a wrapper that
    takes its arguments, such as cargo-zigbuild, with `extra_env`."""
    env = dict(os.environ)
    env.update(
        CARGO_HOME=str(CARGO_HOME),
        CARGO_TARGET_DIR=str(target_dir),
        TMPDIR=str(ROOT / "target/gate/tmp"),
        CARGO_NET_OFFLINE="true",
        RUSTUP_AUTO_INSTALL="0",
        **(extra_env or {}),
    )
    # The packaged libraries name no path of this machine, such as the toolchain under the builder's
    # home in panic locations, and so do not depend on where it is installed.
    remaps = [f"--remap-path-prefix={source}={target}" for source, target in path_remaps()]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(filter(None, [*remaps, env.get("CARGO_ENCODED_RUSTFLAGS", "")]))
    Path(env["TMPDIR"]).mkdir(parents=True, exist_ok=True)
    run([program, *args, "--locked", "--offline", *(["--", *rustc_args] if rustc_args else [])], env=env)


def path_remaps() -> list[tuple[str, str]]:
    """This machine's paths a build could record, each with the fixed name the packages carry."""
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], cwd=ROOT, capture_output=True, text=True,
                             check=True).stdout.strip()
    return [(sysroot, "/rust"), (str(CARGO_HOME), "/cargo"), (str(ROOT), "/integrity")]


def check_no_build_paths(binaries: list[Path], paths: list[str]) -> None:
    """Refuse a packaged binary that records one of this machine's `paths`."""
    found = [f"{binary.name}: {path}" for binary in binaries for path in paths if path.encode() in binary.read_bytes()]
    if found:
        sys.exit("packaged binaries record this machine's paths:\n" + "\n".join(found))


def clean_env() -> dict[str, str]:
    """The environment without anything that points a binding at this repository."""
    env = {key: value for key, value in os.environ.items() if not key.startswith(("PYTHON", "TEXT_POLICY", "NODE_"))}
    env.pop("CARGO_TARGET_DIR", None)
    return env


# README examples ---------------------------------------------------------------------------


def blocks() -> list[tuple[str, str]]:
    """Every fenced block of the README: (language, body)."""
    return re.findall(r"^```(\w*)\n(.*?)^```$", README.read_text(encoding="utf-8"), re.M | re.S)


def example(language: str) -> tuple[str, str]:
    """The README's packaged program in `language` and the `text` block after it, its output.

    The program is the block right after a `<!-- packaged example: LANGUAGE -->` line, so other
    snippets in the same language can be added freely.
    """
    text = README.read_text(encoding="utf-8")
    marker = f"<!-- packaged example: {language} -->\n```{language}\n"
    if text.count(marker) != 1:
        sys.exit(f"README needs exactly one '<!-- packaged example: {language} -->' line right before its {language} program")
    rest = text[text.index(marker) + len(marker) - len(f"```{language}\n"):]
    found = re.findall(r"^```(\w*)\n(.*?)^```$", rest, re.M | re.S)
    if len(found) < 2 or found[0][0] != language or found[1][0] != "text":
        sys.exit(f"README's packaged {language} program must be followed by a text block, its output")
    return found[0][1], found[1][1]


def install_command(tool: str) -> list[str]:
    """The README's install command for `tool`, from its sh blocks."""
    for lang, body in blocks():
        if lang == "sh" and body.startswith(tool + " "):
            return body.split()
    sys.exit(f"README gives no {tool} install command")


def built_commit() -> str:
    """The commit the packages are built from. The tracked files must match it, so that every
    link naming it shows what was packaged."""
    if run(["git", "status", "--porcelain", "--untracked-files=no"]).strip():
        sys.exit("Commit the tracked changes first: the packaged links name the commit they come from.")
    return run(["git", "rev-parse", "HEAD"]).strip()


def pin_links(page: Path, commit: str, packaged: set[str]) -> str:
    """`page` with each link to a repository file outside `packaged`, its package's repository
    paths, made absolute at `commit`. Links within the package, to anchors and to other sites stay
    as they are. Fenced code is left alone."""
    parts = re.split(r"(^```.*?^```$)", page.read_text(encoding="utf-8"), flags=re.M | re.S)

    def pin(match: re.Match[str]) -> str:
        label, target = match.group(1), match.group(2)
        if target.startswith(("http://", "https://", "mailto:", "#")):
            return match.group(0)
        path, _, anchor = target.partition("#")
        resolved = (page.parent / path).resolve().relative_to(ROOT).as_posix()
        if resolved in packaged:
            return match.group(0)
        return f"[{label}]({SOURCE_URL}/blob/{commit}/{resolved}{'#' + anchor if anchor else ''})"

    return "".join(part if part.startswith("```") else MARKDOWN_LINK.sub(pin, part) for part in parts)


def released_readme(commit: str) -> str:
    """The FFI README for a package that holds it alone: every repository link made absolute."""
    return pin_links(README, commit, set())


def expect_output(name: str, got: str, want: str) -> None:
    if got != want:
        sys.exit(f"{name} printed\n{got}\nbut the README shows\n{want}")
    print(f"ok: {name} prints what the README shows", flush=True)


# Packages ----------------------------------------------------------------------------------


def write(path: Path, data: bytes | str, mode: int = 0o644) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data.encode("utf-8") if isinstance(data, str) else data)
    path.chmod(mode)


def sha256sums(directory: Path) -> None:
    lines = [
        f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.relative_to(directory).as_posix()}"
        for path in sorted(directory.rglob("*"))
        if path.is_file() and path.name != "SHA256SUMS"
    ]
    write(directory / "SHA256SUMS", "\n".join(lines) + "\n")


def read_leb128(data: bytes, pos: int) -> tuple[int, int]:
    value = shift = 0
    while True:
        byte = data[pos]
        pos += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if byte < 0x80:
            return value, pos


def strip_custom_sections(data: bytes) -> bytes:
    """Drop custom sections (id 0): DWARF, names and producers. Code and data stay identical."""
    if data[:8] != b"\0asm\x01\0\0\0":
        sys.exit("not a version 1 WebAssembly module")
    out = bytearray(data[:8])
    pos = 8
    while pos < len(data):
        size, body = read_leb128(data, pos + 1)
        if data[pos] != 0:
            out += data[pos : body + size]
        pos = body + size
    return bytes(out)


def glibc_needed(library: Path) -> tuple[int, ...]:
    """The newest glibc symbol version `library` needs."""
    found = re.findall(r"\bName: GLIBC_(\d+(?:\.\d+)+)", run(["readelf", "--version-info", "-W", str(library)]))
    if not found:
        sys.exit(f"{library.name} needs no glibc symbol version: not a glibc build")
    return max(tuple(int(part) for part in version.split(".")) for version in found)


def dotted(version: tuple[int, ...]) -> str:
    return ".".join(map(str, version))


def stated_glibc() -> tuple[int, ...]:
    """The minimum glibc the FFI guide's Dependencies states, which must be the release build's."""
    section = README.read_text(encoding="utf-8").partition("### Dependencies\n")[2].partition("\n## ")[0]
    stated = set(re.findall(r"\bglibc (\d+\.\d+)\b", section))
    if stated != {GLIBC_FLOOR}:
        sys.exit(f"the FFI guide's Dependencies states glibc {sorted(stated)}, not the release build's {GLIBC_FLOOR}")
    return tuple(int(part) for part in GLIBC_FLOOR.split("."))


def local_build_note(glibc: tuple[int, ...], needs: set[str], target: str) -> str:
    """What the packaged README says first under Dependencies when the library is a local build."""
    extra = "".join(f" and `{name}`" for name in sorted(needs - release_needs(target)))
    return (
        f"> **Local build.** This package was built with this machine's toolchain, not as a release: its library "
        f"needs glibc {dotted(glibc)} or newer{extra}, so it does not load on every system named below. The rest of "
        f"this section describes the release library.\n\n"
    )


def check_c_dependencies(
    release_build: bool,
    glibc: tuple[int, ...],
    floor: tuple[int, ...],
    needs: set[str],
    target: str,
) -> None:
    if release_build:
        if glibc > floor:
            sys.exit(f"the release library needs glibc {dotted(glibc)}, newer than the {dotted(floor)} the README states")
        if needs != release_needs(target):
            sys.exit(f"the release library needs {sorted(needs)}, the README states {sorted(release_needs(target))}")
    else:
        if not needs <= c_runtime(target):
            sys.exit(f"the local library needs {sorted(needs)}, more than the C runtime {sorted(c_runtime(target))}")


def package_c(shared: Path, release_build: bool, commit: str, target: str) -> tuple[Path, str | None]:
    """The C package around `shared`, built for `target`, and the check that it needs no newer
    glibc than the README says: the release build must not, and a local build says what it needs in
    its README. Returns the package and, for a local build, what to tell the person who built it."""
    c = RELEASE / "c"
    write(c / "include/text_policy.h", (FFI / "include/text_policy.h").read_bytes())
    # The library under its SONAME, the major-version name programs load, and the name the
    # linker takes as a link to it.
    write(c / f"lib/{SONAME}", shared.read_bytes(), 0o755)
    library = c / f"lib/{SONAME}"
    if f"Library soname: [{SONAME}]" not in run(["readelf", "-d", str(library)]):
        sys.exit(f"the packaged library's SONAME is not {SONAME}")
    (c / "lib/libtext_policy_ffi.so").symlink_to(SONAME)
    readme = released_readme(commit)
    glibc, floor, needs = glibc_needed(library), stated_glibc(), needed(library)
    local = None
    check_c_dependencies(release_build, glibc, floor, needs, target)
    if release_build:
        print(f"ok: the release library needs glibc {dotted(glibc)}, within the {dotted(floor)} the README states, "
              f"and only {sorted(needs)}", flush=True)
    else:
        heading = "### Dependencies\n\n"
        if readme.count(heading) != 1:
            sys.exit("the FFI guide needs one Dependencies section for the local build's note")
        readme = readme.replace(heading, heading + local_build_note(glibc, needs, target))
        local = (f"the C library needs glibc {dotted(glibc)} and {', '.join(sorted(needs))}, not the release "
                 f"library's glibc {dotted(floor)}, and the packaged README says so. For the release library, put "
                 f"the tools {WHEEL_TOOLS.relative_to(ROOT)} pins first on PATH.")
        print(f"LOCAL BUILD: {local}", flush=True)
    write(c / "example.c", example("c")[0])
    write(c / "README.md", readme)
    for name, path in LICENSES.items():
        write(c / name, path.read_bytes())
    sha256sums(c)
    return c, local


def record_hash(data: bytes) -> str:
    return "sha256=" + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode("ascii")


def package_python(shared: Path, tag: str, commit: str, python: Path) -> Path:
    """The wheel in `python` holding `shared` under its own name, tagged `tag`."""
    dist = f"text_policy-{VERSION}.dist-info"
    metadata = "\n".join(
        [
            "Metadata-Version: 2.4",
            "Name: text-policy",
            f"Version: {VERSION}",
            f"Summary: {SUMMARY}",
            "License-Expression: MIT AND Unicode-3.0",
            *[f"License-File: {name}" for name in LICENSES],
            "Requires-Python: >=3.11",
            f"Keywords: {','.join(KEYWORDS)}",
            f"Project-URL: Source, {SOURCE_URL}",
            "Description-Content-Type: text/markdown",
            "",
            released_readme(commit),
        ]
    )
    wheel = "Wheel-Version: 1.0\nGenerator: scripts/package-release.py\nRoot-Is-Purelib: false\n" + "".join(
        f"Tag: py3-none-{one}\n" for one in tag.split(".")
    )
    files: list[tuple[str, bytes, int]] = [
        ("text_policy/__init__.py", (FFI / "bindings/python/text_policy.py").read_bytes(), 0o644),
        ("text_policy/py.typed", (FFI / "bindings/python/py.typed").read_bytes(), 0o644),
        (f"text_policy/{shared.name}", shared.read_bytes(), 0o755),
        *[(f"{dist}/licenses/{name}", path.read_bytes(), 0o644) for name, path in LICENSES.items()],
        (f"{dist}/METADATA", metadata.encode("utf-8"), 0o644),
        (f"{dist}/WHEEL", wheel.encode("utf-8"), 0o644),
    ]
    record = "".join(f"{name},{record_hash(data)},{len(data)}\n" for name, data, _ in files) + f"{dist}/RECORD,,\n"
    files.append((f"{dist}/RECORD", record.encode("utf-8"), 0o644))
    path = python / f"text_policy-{VERSION}-py3-none-{tag}.whl"
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, data, mode in files:
            info = zipfile.ZipInfo(name, ZIP_TIME)
            info.external_attr = (0o100000 | mode) << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)
    return path


def package_js(wasm: Path, simd_wasm: Path, admit_wasm: Path, admit_simd_wasm: Path, commit: str) -> Path:
    js = RELEASE / "js"
    manifest = {
        "name": "text-policy",
        "version": VERSION,
        "description": SUMMARY,
        "type": "module",
        "types": "./text-policy.d.ts",
        "exports": {
            ".": {"types": "./text-policy.d.ts", "default": "./text-policy.mjs"},
            "./admit": {"types": "./text-policy-admit.d.ts", "default": "./text-policy-admit.mjs"},
            "./text_policy_ffi.wasm": "./text_policy_ffi.wasm",
            "./text_policy_ffi_simd.wasm": "./text_policy_ffi_simd.wasm",
            "./text_policy_ffi_admit.wasm": "./text_policy_ffi_admit.wasm",
            "./text_policy_ffi_admit_simd.wasm": "./text_policy_ffi_admit_simd.wasm",
        },
        "files": [
            "text-policy.mjs",
            "text-policy.d.ts",
            "wasm-simd.mjs",
            "text_policy_ffi.wasm",
            "text_policy_ffi_simd.wasm",
            "text-policy-admit.mjs",
            "text-policy-admit.d.ts",
            "text_policy_ffi_admit.wasm",
            "text_policy_ffi_admit_simd.wasm",
            "README.md",
            *LICENSES,
        ],
        "license": "MIT AND Unicode-3.0",
        "keywords": KEYWORDS,
        "repository": {"type": "git", "url": f"git+{SOURCE_URL}.git", "directory": "text-policy-ffi"},
        # The FFI guide's minimum for the JavaScript binding.
        "engines": {"node": ">=18"},
        "sideEffects": False,
    }
    files = {
        "package.json": (json.dumps(manifest, indent=2) + "\n").encode("utf-8"),
        "text-policy.mjs": (FFI / "bindings/js/text-policy.mjs").read_bytes(),
        "text-policy.d.ts": (FFI / "bindings/js/text-policy.d.ts").read_bytes(),
        # The binding's wasm-simd.mjs only re-exports this shared source in a checkout.
        "wasm-simd.mjs": (ROOT / "web/shared/wasm-simd.mjs").read_bytes(),
        "text_policy_ffi.wasm": strip_custom_sections(wasm.read_bytes()),
        "text_policy_ffi_simd.wasm": strip_custom_sections(simd_wasm.read_bytes()),
        "text-policy-admit.mjs": (FFI / "bindings/js/text-policy-admit.mjs").read_bytes(),
        "text-policy-admit.d.ts": (FFI / "bindings/js/text-policy-admit.d.ts").read_bytes(),
        "text_policy_ffi_admit.wasm": strip_custom_sections(admit_wasm.read_bytes()),
        "text_policy_ffi_admit_simd.wasm": strip_custom_sections(admit_simd_wasm.read_bytes()),
        "README.md": released_readme(commit).encode("utf-8"),
        **{name: path.read_bytes() for name, path in LICENSES.items()},
    }
    for name, data in files.items():
        write(js / "text-policy" / name, data)
    tarball = io.BytesIO()
    with tarfile.open(fileobj=tarball, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(f"package/{name}")
            info.size, info.mode, info.mtime = len(data), 0o644, 499162500  # npm's fixed time
            archive.addfile(info, io.BytesIO(data))
    path = js / f"text-policy-{VERSION}.tgz"
    write(path, gzip.compress(tarball.getvalue(), mtime=0))
    sha256sums(js)
    return path


def crate_notices(name: str) -> set[str]:
    """The notices crate `name` must hold: the MIT text, the redistribution notices and the Unicode
    license its tables need."""
    if name == "bounded-unicode":
        return {"LICENSE", "src/normalization/LICENSES.md",
                unicode_license().relative_to(ROOT / name).as_posix()}
    return {"LICENSE", "LICENSES.md", "UNICODE-LICENSE.txt"}


def check_crate(crate: Path, name: str, commit: str | None) -> list[str]:
    """The files of the .crate `crate`, after checking that it holds only what CRATE_FILES allows,
    every notice, and, given `commit`, Cargo's record of that clean commit."""
    if crate.stat().st_size > CRATE_LIMIT:
        sys.exit(f"{crate.name} is {crate.stat().st_size:,} bytes; crates.io takes at most {CRATE_LIMIT:,}")
    prefix = crate.name.removesuffix(".crate") + "/"
    with tarfile.open(crate) as archive:
        members = archive.getmembers()
        files = sorted(member.name.removeprefix(prefix) for member in members if member.isfile())
        info = archive.extractfile(prefix + ".cargo_vcs_info.json") if commit else None
        vcs = json.loads(info.read()) if info else None
    outside = [member.name for member in members if not member.name.startswith(prefix)]
    unexpected = [path for path in files if not CRATE_FILES[name].fullmatch(path)]
    missing = sorted(crate_notices(name) - set(files))
    if outside or unexpected or missing:
        sys.exit(f"{crate.name}: outside its directory {outside}, files its include should not take "
                 f"{unexpected}, missing notices {missing}")
    if commit and vcs != {"git": {"sha1": commit}, "path_in_vcs": name}:
        sys.exit(f"{crate.name} records {vcs}, not the clean commit {commit}")
    return files


def package_crates(commit: str) -> list[Path]:
    """The crates as `cargo package` makes them for crates.io, each built from its packaged files
    alone, in publication order."""
    for name in CRATES:
        version = tomllib.loads((ROOT / name / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
        if version != VERSION:
            sys.exit(f"{name} is version {version}, the release {VERSION}")
    # `cargo package` verifies each crate against the others through a temporary registry. Cargo
    # treats a registry crate of a given version as immutable: it unpacks it into CARGO_HOME once
    # and reuses its compiled library from the target directory, so an earlier run's copy would
    # verify today's crates against yesterday's sources. Only that registry can have put these
    # crates there, since the build is offline: drop their unpacked copies, and package in a
    # target directory of its own, emptied first.
    for unpacked in (CARGO_HOME / "registry/src").glob("*/*"):
        if unpacked.name in {f"{name}-{VERSION}" for name in CRATES} and unpacked.is_dir():
            shutil.rmtree(unpacked)
    package_target = ROOT / "target/gate/package-crates"
    shutil.rmtree(package_target, ignore_errors=True)
    cargo("package", *[argument for name in CRATES for argument in ("-p", name)], target_dir=package_target)
    out = RELEASE / "crates"
    crates = []
    for name in CRATES:
        crate = out / f"{name}-{VERSION}.crate"
        write(crate, (package_target / "package" / crate.name).read_bytes())
        files = check_crate(crate, name, commit)
        print(f"ok: {crate.name} holds {len(files)} files: {', '.join(path for path in files if '/' not in path)} "
              f"and {len([path for path in files if '/' in path])} in subdirectories", flush=True)
        crates.append(crate)
    sha256sums(out)
    return crates


def check_packaged_docs_links(docs: Path, commit: str) -> None:
    repository_links = re.compile(re.escape(SOURCE_URL) + r"/(?:blob|tree)/([^/)]+)/")
    for page in sorted(docs.rglob("*.md")):
        text = page.read_text(encoding="utf-8")
        for ref in repository_links.findall(text):
            if ref != commit:
                sys.exit(f"{page.relative_to(docs)} links the repository at {ref}, not {commit}")
        for _, target in MARKDOWN_LINK.findall(text):
            if target.startswith(("http://", "https://", "mailto:", "#")):
                continue
            if not (page.parent / target.partition("#")[0]).resolve().is_relative_to(docs.resolve()):
                sys.exit(f"{page.relative_to(docs)} links {target} outside the package")
            if not (page.parent / target.partition("#")[0]).exists():
                sys.exit(f"{page.relative_to(docs)} links {target}, which the package lacks")


def package_spec_and_guides(commit: str) -> Path:
    """The release documentation at its repository paths, its links checked: each one stays inside
    the package, leaves the repository, or names `commit`."""
    tracked = run(["git", "ls-files", "-z", "--", *DOCS]).split("\0")
    packaged = {path for path in tracked if path and (not path.startswith(VECTORS) or path.endswith(".json"))}
    if not any(path.startswith(VECTORS) for path in packaged):
        sys.exit("no vectors to package")
    docs = RELEASE / "docs"
    for path in sorted(packaged):
        source = ROOT / path
        write(docs / path, pin_links(source, commit, packaged) if path.endswith(".md") else source.read_bytes())
    check_packaged_docs_links(docs, commit)
    sha256sums(docs)
    print(f"ok: docs has {len(packaged)} files; links outside it name {commit}", flush=True)
    return docs


SOURCE_LINK = re.compile(r'<a class="src(?: rightside)?" href="[^"]*">Source</a>')


def check_no_rustdoc_source(docs: Path) -> None:
    left = [
        f"{path.relative_to(docs)}: {match.group(0)}"
        for path in docs.rglob("*")
        if path.is_file()
        for match in re.finditer(rb".{0,40}(?:src/|src-files|src-script).{0,40}", path.read_bytes())
    ]
    if left or (docs / "src").exists():
        sys.exit("links to source pages remain:\n" + "\n".join(left[:20]))


def package_docs() -> Path:
    cargo("doc", "--no-deps", "-p", "text-policy", "--lib", target_dir=DOC_TARGET)
    docs = RELEASE / "rust-docs"
    shutil.copytree(DOC_TARGET / "doc", docs, ignore=shutil.ignore_patterns(".lock"))
    # Without the source: the source pages, their index and sidebar script, and every link to them.
    shutil.rmtree(docs / "src")
    (docs / "src-files.js").unlink()
    for script in (docs / "static.files").glob("src-script-*.js"):
        script.unlink()
    removed = 0
    for page in docs.rglob("*.html"):
        html = page.read_text(encoding="utf-8")
        html, count = SOURCE_LINK.subn("", html)
        removed += count
        page.write_text(html, encoding="utf-8")
    check_no_rustdoc_source(docs)
    print(f"ok: rust-docs has no source pages; {removed} source links removed", flush=True)
    sha256sums(docs)
    return docs


# Proofs ------------------------------------------------------------------------------------


def needed(path: Path) -> set[str]:
    """The shared libraries `path` names in DT_NEEDED."""
    return set(re.findall(r"\(NEEDED\)\s+Shared library: \[([^\]]+)\]", run(["readelf", "-d", str(path)])))


def prove_c(c: Path, target: str) -> None:
    program, output = example("c")
    library = c / f"lib/{SONAME}"
    with tempfile.TemporaryDirectory(prefix="c-", dir=WORK) as scratch:
        work = Path(scratch)
        shutil.copyfile(c / "example.c", work / "example.c")
        flags = ["gcc", "-std=c11", "-Wall", "-Wextra", "-Werror", f"-I{c / 'include'}", "example.c"]
        run([*flags, str(c / "lib/libtext_policy_ffi.so"), f"-Wl,-rpath,{c / 'lib'}", "-o", "shared"], cwd=work)
        # The program needs the library by its SONAME, never by the linker's name for it.
        if f"Shared library: [{SONAME}]" not in run(["readelf", "-d", "shared"], cwd=work):
            sys.exit(f"the C example linked against the package does not need {SONAME}")
        print(f"ok: the C example needs the packaged library as {SONAME}", flush=True)
        if not needed(work / "shared") <= c_runtime(target) | {SONAME}:
            sys.exit(f"the C example needs {sorted(needed(work / 'shared'))}")
        print(f"ok: the C example needs only the C runtime and {SONAME}", flush=True)
        expect_output("C example", run(["./shared"], cwd=work, env=clean_env()), output)
        run(["g++", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-fsyntax-only", "-x", "c++", f"-I{c / 'include'}",
             str(c / "include/text_policy.h")], cwd=work)
    if (c / "example.c").read_text(encoding="utf-8") != program:
        sys.exit("example.c is not the README's C program")
    print(run([sys.executable, "-I", str(FFI / "tests/check_c.py"), str(library)]), end="", flush=True)


CHECK_PY = """
import sys
from pathlib import Path
import text_policy as tp
module = Path(tp.__file__).resolve()
library = tp._discover_library_path()
assert module.is_relative_to(Path(sys.prefix).resolve()), module
assert library == module.parent / "libtext_policy_ffi.so", library
edition = sys.argv[2]
assert [entry["id"] for entry in tp.editions()] == [edition], tp.editions()
with tp.Policy.build(edition=edition, preset="label", repertoire="any",
                     limits={"graphemes": {"max": 80}}) as policy:
    Path(sys.argv[1]).write_text(policy.policy_string)
print("installed module and bundled library:", module.parent)
"""

CHECK_MJS = """
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { loadTextPolicy } from "text-policy";
import { STATUS_UNSUPPORTED, loadTextPolicy as loadAdmit } from "text-policy/admit";
const tp = await loadTextPolicy();
const editions = tp.editions().map((edition) => edition.id);
if (JSON.stringify(editions) !== JSON.stringify([process.argv[2]])) throw new Error(editions);
// This Node supports WebAssembly SIMD, so the loader took the SIMD module; the baseline module the
// package also holds gives the same answer.
if (tp.wasm.simd !== true) throw new Error("the SIMD module did not load");
const baseline = await loadTextPolicy(undefined, { simd: false });
if (baseline.wasm.simd !== false) throw new Error("the baseline module did not load");
for (const engine of [tp, baseline]) {
  const text = "Alice\u202e " + "x".repeat(40);
  const policy = engine.Policy.build({ edition: process.argv[2], preset: "prose", repertoire: "any" });
  const refusal = JSON.stringify(policy.admit(text, policy.optionsForText(64)));
  policy.dispose();
  if (!refusal.includes("direction-overrides")) throw new Error(refusal);
  engine.answer = refusal;
}
if (tp.answer !== baseline.answer) throw new Error("the two modules disagree");
const resolved = fileURLToPath(import.meta.resolve("text-policy"));
console.log("installed module:", resolved);
const admit = await loadAdmit();
if (admit.wasm.simd !== true || (await loadAdmit(undefined, { simd: false })).wasm.simd !== false) {
  throw new Error("the admit entry point does not pick between its two modules");
}
const admitEditions = admit.editions().map((edition) => edition.id);
if (JSON.stringify(admitEditions) !== JSON.stringify([process.argv[2]])) throw new Error(admitEditions);
if (admit.wasm.exports.tp_experimental_api(7) !== 0) throw new Error("admit module exposes experimental tier");
for (const call of [
  () => admit.catalogue(),
  () => admit.explain("direction-overrides"),
  () => admit.inspect(process.argv[2], "a", admit.Options.forMaxInput(64)),
]) {
  let threw = false;
  try {
    call();
  } catch (err) {
    threw = err.status === STATUS_UNSUPPORTED;
  }
  if (!threw) throw new Error("admit module did not throw STATUS_UNSUPPORTED");
}
if (process.argv[3] !== undefined) {
  const pinned = await readFile(process.argv[3], "utf8");
  const policy = tp.Policy.parse(pinned);
  if (policy.policyString() !== pinned) throw new Error("the Python pin did not round-trip");
  policy.dispose();
  const admitPolicy = admit.Policy.parse(pinned);
  if (admitPolicy.policyString() !== pinned) throw new Error("the admit module pin did not round-trip");
  const accepted = admitPolicy.admit("Alice", admitPolicy.optionsForText(16));
  if (accepted.outcome !== "pass" || accepted.text !== "Alice") throw new Error("admit failed");
  admitPolicy.dispose();
  const arabPolicy = admit.Policy.build({
    edition: process.argv[2],
    preset: "prose",
    repertoire: ["arabic-script", "u0640"],
  });
  const arabAccepted = arabPolicy.admit("\\u0645\\u0640\\u0631\\u062d\\u0628\\u0627", arabPolicy.optionsForText(64));
  if (arabAccepted.outcome !== "pass") throw new Error("admit arabic-script + scalar span failed");
  arabPolicy.dispose();
  console.log("the installed module parses the pin Python made");
}
"""


def prove_python(wheel: Path, edition: str) -> Path:
    """Install the wheel in a new virtual environment and run the guide's example; return the
    file holding the policy string the installed package wrote."""
    program, output = example("python")
    command = install_command("uv")
    if command[:3] != ["uv", "pip", "install"] or Path(command[3]).name != wheel.name:
        sys.exit(f"the README installs {command}, not {wheel.name}")
    venv = WORK / "venv"
    run(["uv", "venv", "--offline", "--no-python-downloads", "--python", ">=3.11", str(venv)])
    run(["uv", "pip", "install", "--offline", "--python", str(venv / "bin/python"), str(wheel)])
    if not list(venv.glob("lib/python*/site-packages/text_policy/py.typed")):
        sys.exit("the installed wheel has no text_policy/py.typed")
    pin = WORK / "python-pin.txt"
    with tempfile.TemporaryDirectory(prefix="python-", dir=WORK) as scratch:
        work = Path(scratch)
        write(work / "example.py", program)
        write(work / "check.py", CHECK_PY)
        python = [str(venv / "bin/python"), "-I"]
        expect_output("Python example", run([*python, "example.py"], cwd=work, env=clean_env()), output)
        print(run([*python, "check.py", str(pin), edition], cwd=work, env=clean_env()), end="", flush=True)
    return pin


def prove_js(tgz: Path, pin: Path | None, edition: str) -> None:
    """Install the package in a fresh directory and run the guide's example; with `pin`, the file
    the Python proof wrote, the installed module must also parse that policy string."""
    program, output = example("js")
    command = install_command("npm")
    if command[:2] != ["npm", "install"] or Path(command[2]).name != tgz.name:
        sys.exit(f"the README installs {command}, not {tgz.name}")
    with tempfile.TemporaryDirectory(prefix="js-", dir=WORK) as scratch:
        work = Path(scratch)
        write(work / "package.json", '{"private": true, "type": "module"}\n')
        run(["npm", "install", "--offline", "--no-audit", "--no-fund", str(tgz)], cwd=work, env=clean_env())
        installed = work / "node_modules/text-policy"
        for name in (
            "text-policy.d.ts",
            "wasm-simd.mjs",
            "text_policy_ffi.wasm",
            "text_policy_ffi_simd.wasm",
            "text-policy-admit.mjs",
            "text-policy-admit.d.ts",
            "text_policy_ffi_admit.wasm",
            "text_policy_ffi_admit_simd.wasm",
        ):
            if not (installed / name).is_file():
                sys.exit(f"the installed JavaScript package has no {name}")
        write(work / "example.mjs", program)
        write(work / "check.mjs", CHECK_MJS)
        expect_output("JavaScript example", run(["node", "example.mjs"], cwd=work, env=clean_env()), output)
        pinned = [] if pin is None else [str(pin)]
        print(run(["node", "check.mjs", edition, *pinned], cwd=work, env=clean_env()), end="", flush=True)


def rust_example() -> str:
    """The text-policy README's Rust example as a program."""
    found = re.findall(r"^```rust\n(.*?)^```$", (ROOT / "text-policy/README.md").read_text(encoding="utf-8"),
                       re.M | re.S)
    if len(found) != 1:
        sys.exit("text-policy/README.md needs exactly one rust block, the example a dependent project runs")
    body = found[0]
    uses, _, statements = body.partition(";\n\n")
    indented = "".join(f"    {line}" if line.strip() else line for line in statements.splitlines(True))
    return f"{uses};\n\nfn main() -> Result<(), Box<dyn std::error::Error>> {{\n{indented}    Ok(())\n}}\n"


def prove_crates(crates: list[Path], commit: str) -> None:
    """Build the README's example against the packaged crates and install text-inspect from them,
    with a fresh Cargo home whose crates.io is the packaged crates alone, so nothing comes from this
    checkout or the gate's cache."""
    registry = WORK / "crates-io"
    for crate in crates:
        with tarfile.open(crate) as archive:
            archive.extractall(registry, filter="data")
        unpacked = registry / crate.name.removesuffix(".crate")
        checksum = {"files": {}, "package": hashlib.sha256(crate.read_bytes()).hexdigest()}
        write(unpacked / ".cargo-checksum.json", json.dumps(checksum))
    home = WORK / "cargo-home"
    write(home / "config.toml", f'[source.crates-io]\nreplace-with = "packaged"\n\n[source.packaged]\n'
                                f'directory = "{registry}"\n')
    env = clean_env()
    env.update(CARGO_HOME=str(home), CARGO_TARGET_DIR=str(WORK / "rust-target"), CARGO_NET_OFFLINE="true",
               RUSTUP_AUTO_INSTALL="0", TMPDIR=str(ROOT / "target/gate/tmp"))
    project = WORK / "rust"
    write(project / "Cargo.toml", f'[package]\nname = "dependent"\nversion = "0.0.0"\nedition = "2024"\n'
                                  f'publish = false\n\n[dependencies]\ntext-policy = "{VERSION}"\n\n[workspace]\n')
    write(project / "src/main.rs", rust_example())
    run(["cargo", "build", "--quiet", "--offline"], cwd=project, env=env)
    done = subprocess.run([WORK / "rust-target/debug/dependent"], capture_output=True, text=True, env=env)
    if done.returncode != 0 or done.stderr:
        sys.exit(f"the text-policy README's Rust example, built against the packaged crates, exited "
                 f"{done.returncode} or refused:\n{done.stderr}")
    print("ok: the text-policy README's Rust example accepts its value against the packaged crates", flush=True)
    run(["cargo", "install", "--quiet", "--offline", "--root", str(WORK / "cargo-bin"), "text-policy",
         "--version", VERSION], cwd=WORK, env=env)
    inspector = str(WORK / "cargo-bin/bin/text-inspect")
    version = run([inspector, "--version"], cwd=WORK, env=env).strip()
    if version != f"text-inspect {VERSION} ({commit})":
        sys.exit(f"the installed text-inspect says {version!r}, not version {VERSION} at {commit}")
    help_text = run([inspector, "--help"], cwd=WORK, env=env)
    section = re.split(r"\n(?=\S)", help_text.partition("\nPresets, for --policy\n")[2], maxsplit=1)[0]
    presets = re.findall(r"^    (\S+) ", section, re.M)
    if not presets:
        sys.exit("the installed text-inspect's help lists no presets")
    for preset in presets:
        done = subprocess.run([inspector, "--policy", preset, "-"], input="Caf\u00e9\u202e\n".encode(),
                              capture_output=True, cwd=WORK, env=env)
        if done.returncode != 1 or b"error[direction-overrides" not in done.stdout:
            sys.exit(f"the installed text-inspect --policy {preset} did not refuse U+202E: "
                     f"{done.returncode}\n{done.stdout.decode(errors='replace')}")
    print(f"ok: cargo install text-policy gives {version}; its help runs; {', '.join(presets)} refuse U+202E",
          flush=True)


def guide_edition() -> str:
    """The edition the guide's Python example names, which each package must install alone."""
    found = EDITION_LINE.findall(example("python")[0])
    if len(found) != 1:
        sys.exit("the README's Python example must set EDITION once")
    return found[0]


def zig_tools() -> dict[str, str] | None:
    """How to run the cargo-zigbuild and zig that WHEEL_TOOLS pins, installed in one virtual
    environment whose bin/ is on PATH: the environment cargo-zigbuild needs, with its caches and
    zig's under target/. None, and the reason printed, when either is missing or another version."""
    pins = dict(re.findall(r"^(cargo-zigbuild|ziglang)==(\S+)", WHEEL_TOOLS.read_text(encoding="utf-8"), re.M))
    if len(pins) != 2:
        sys.exit(f"{WHEEL_TOOLS.relative_to(ROOT)} must pin cargo-zigbuild and ziglang")
    found = shutil.which("cargo-zigbuild")
    # The environment's own Python, which runs its ziglang: uv run puts another Python first on PATH.
    python = Path(found).parent / "python" if found else None
    versions = {
        "cargo-zigbuild": run([found, "--version"]).split()[-1] if found else "none",
        "ziglang": run([str(python), "-I", "-m", "ziglang", "version"]).strip()
        if python is not None and python.exists() else "none",
    }
    if versions != pins:
        print(f"the pinned {pins} are not on PATH ({versions} are): building the C library with this machine's "
              "toolchain", flush=True)
        return None
    cache = ROOT / "target/gate/cache"
    return {"CARGO_ZIGBUILD_PYTHON_PATH": str(python), "CARGO_ZIGBUILD_CACHE_DIR": str(cache / "cargo-zigbuild"),
            "ZIG_GLOBAL_CACHE_DIR": str(cache / "zig")}


def build_shared(zig: dict[str, str] | None) -> Path:
    """The shared library with the packaged SONAME: the release build for glibc GLIBC_FLOOR through
    cargo-zigbuild in the environment `zig`, as release.yml builds the manylinux wheel's, or a local
    build without it."""
    link = ("-C", f"link-arg=-Wl,-soname,{SONAME}")
    build = ("rustc", "-p", "text-policy-ffi", "--release", "--lib", "--crate-type", "cdylib")
    if zig is None:
        cargo(*build, rustc_args=link)
        return ROOT / "target/release/libtext_policy_ffi.so"
    target = f"{platform.machine()}-unknown-linux-gnu"
    cargo(*build, "--target", f"{target}.{GLIBC_FLOOR}", rustc_args=link, program="cargo-zigbuild", extra_env=zig)
    return ROOT / "target" / target / "release/libtext_policy_ffi.so"


def require(tools: list[str]) -> None:
    missing = [tool for tool in tools if shutil.which(tool) is None]
    if missing:
        sys.exit(f"Missing from PATH: {', '.join(missing)}.")


def check_prerequisites() -> None:
    if platform.system() != "Linux":
        sys.exit("The packages are built for Linux: the shared library and the wheel tag name it.")
    require(TOOLS)
    if not (CARGO_HOME / "registry").is_dir():
        sys.exit(
            "The packages build offline from the gate's Cargo cache, target/gate/cargo, which is missing.\n"
            "Fill it once, on a machine with network access, from the repository root:\n"
            '    CARGO_HOME="$PWD/target/gate/cargo" cargo fetch --locked\n'
            "The JavaScript package also needs the WebAssembly target in the pinned toolchain:\n"
            "    rustup toolchain install 1.95.0 --profile minimal --component rustfmt,clippy "
            "--target wasm32-unknown-unknown --no-self-update\n"
            "Then run this script again:\n"
            "    uv run --offline --no-project python -I scripts/package-release.py\n"
            "Every preparation step: text-policy/tools/README.md#prepare-the-offline-gate"
        )


def release_wheel(target: str, library: Path, out: Path) -> None:
    """The PyPI wheel for `target` around `library`, built by release.yml."""
    if target not in WHEEL_TARGETS:
        sys.exit(f"no wheel target {target!r}; expected one of {sorted(WHEEL_TARGETS)}")
    name, tag = WHEEL_TARGETS[target]
    if library.name != name:
        sys.exit(f"the {target} library is {name}, not {library.name}")
    print(package_python(library, tag, built_commit(), out))


def fresh(package: str) -> None:
    """Remove `package`'s directory under RELEASE and the proofs' scratch, and make the scratch."""
    shutil.rmtree(RELEASE / package, ignore_errors=True)
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)


def release_c(target: str, library: Path, out: Path) -> None:
    """The C package for `target` around the release `library`, proved on this machine, packed into
    `out` as text-policy-c-VERSION-TARGET.tar.gz with a .sha256 beside it. Built by release.yml."""
    if target not in C_TARGETS:
        sys.exit(f"no C package for {target!r}; expected one of {sorted(C_TARGETS)}")
    if target.split("-")[0] != platform.machine():
        sys.exit(f"the {target} package is proved by running it, so build it on {target.split('-')[0]}")
    if library.name != "libtext_policy_ffi.so":
        sys.exit(f"the {target} library is libtext_policy_ffi.so, not {library.name}")
    require(["readelf", "gcc", "g++", "git"])
    commit = built_commit()
    fresh("c")
    c, _ = package_c(library, True, commit, target)
    prove_c(c, target)
    shutil.rmtree(WORK)
    print(pack_c(c, target, out))


def pack_c(c: Path, target: str, out: Path) -> Path:
    """`c` as `out`/text-policy-c-VERSION-TARGET.tar.gz, its files and the library's link under a
    directory of that name, byte-reproducible, with a .sha256 beside it in shasum's form."""
    stem = f"text-policy-c-{VERSION}-{target}"
    tarball = io.BytesIO()
    with tarfile.open(fileobj=tarball, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for path in sorted(c.rglob("*")):
            info = tarfile.TarInfo(f"{stem}/{path.relative_to(c).as_posix()}")
            if path.is_symlink():
                info.type, info.linkname, info.mode = tarfile.SYMTYPE, os.readlink(path), 0o777
                archive.addfile(info)
            elif path.is_file():
                data = path.read_bytes()
                info.size, info.mode = len(data), path.stat().st_mode & 0o777
                archive.addfile(info, io.BytesIO(data))
    archive_path = out / f"{stem}.tar.gz"
    write(archive_path, gzip.compress(tarball.getvalue(), mtime=0))
    digest = hashlib.sha256(archive_path.read_bytes()).hexdigest()
    write(out / f"{stem}.tar.gz.sha256", f"{digest}  {archive_path.name}\n")
    return archive_path


def release_js(wasm: Path, simd_wasm: Path, admit_wasm: Path, admit_simd_wasm: Path, out: Path) -> None:
    """The JavaScript package around the release WebAssembly modules `wasm` and `admit_wasm` and
    their builds with WebAssembly SIMD, `simd_wasm` and `admit_simd_wasm`, proved on this machine,
    its .tgz copied into `out`. Built by release.yml."""
    require(["node", "npm", "git"])
    commit = built_commit()
    edition = guide_edition()
    fresh("js")
    tgz = package_js(wasm, simd_wasm, admit_wasm, admit_simd_wasm, commit)
    prove_js(tgz, None, edition)
    shutil.rmtree(WORK)
    out.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(tgz, out / tgz.name)
    print(out / tgz.name)


FORMS = {
    "wheel": ("wheel TARGET LIBRARY OUT_DIR", lambda a: release_wheel(a[0], Path(a[1]), Path(a[2]))),
    "c": ("c TARGET LIBRARY OUT_DIR", lambda a: release_c(a[0], Path(a[1]), Path(a[2]))),
    "js": (
        "js WASM SIMD_WASM ADMIT_WASM ADMIT_SIMD_WASM OUT_DIR",
        lambda a: release_js(Path(a[0]), Path(a[1]), Path(a[2]), Path(a[3]), Path(a[4])),
    ),
}


def self_test() -> None:
    def require_exit(fn, needle: str, case: str) -> None:
        try:
            fn()
        except SystemExit as err:
            if needle in str(err):
                return
            raise SystemExit(f"self-test: {case}: expected {needle!r}, got {err!r}") from None
        raise SystemExit(f"self-test: {case}: expected SystemExit containing {needle!r}")

    require_exit(lambda: strip_custom_sections(b"bad"), "not a version 1 WebAssembly module", "bad wasm header")
    custom = bytes([0, 3, 1, ord("a"), 0])
    type_sec = bytes([1, 1, 0])
    minimal = b"\0asm\x01\0\0\0" + custom + type_sec
    assert strip_custom_sections(minimal) == b"\0asm\x01\0\0\0" + type_sec

    require_exit(lambda: expect_output("demo", "a", "b"), "but the README shows", "output mismatch")

    target = "x86_64-unknown-linux-gnu"
    rel_needs = release_needs(target)
    check_c_dependencies(True, (2, 17), (2, 17), rel_needs, target)
    require_exit(
        lambda: check_c_dependencies(True, (2, 39), (2, 17), rel_needs, target),
        "newer than the",
        "release glibc too new",
    )
    require_exit(
        lambda: check_c_dependencies(True, (2, 17), (2, 17), rel_needs | {"libextra.so.1"}, target),
        "the README states",
        "release extra DT_NEEDED",
    )
    require_exit(
        lambda: check_c_dependencies(False, (2, 39), (2, 17), c_runtime(target) | {"libextra.so.1"}, target),
        "more than the C runtime",
        "local non-runtime DT_NEEDED",
    )

    commit = "a" * 40
    with tempfile.TemporaryDirectory() as scratch:
        docs = Path(scratch) / "docs"
        docs.mkdir()
        (docs / "page.md").write_text(f"[x]({SOURCE_URL}/blob/master/README.md)\n", encoding="utf-8")
        require_exit(lambda: check_packaged_docs_links(docs, commit), f"not {commit}", "unpinned repo link")
        (docs / "page.md").write_text("[x](../outside.md)\n", encoding="utf-8")
        require_exit(lambda: check_packaged_docs_links(docs, commit), "outside the package", "link outside package")
        (docs / "page.md").write_text("[x](missing.md)\n", encoding="utf-8")
        require_exit(lambda: check_packaged_docs_links(docs, commit), "which the package lacks", "missing relative link")

        rustdocs = Path(scratch) / "rust-docs"
        rustdocs.mkdir()
        (rustdocs / "index.html").write_text('<script src="src-files.js"></script>\n', encoding="utf-8")
        require_exit(lambda: check_no_rustdoc_source(rustdocs), "links to source pages remain", "leftover src link")

        def crate(name: str, files: list[str]) -> Path:
            path = Path(scratch) / f"{name}-{VERSION}.crate"
            with tarfile.open(path, "w:gz") as archive:
                for file in files:
                    info = tarfile.TarInfo(f"{name}-{VERSION}/{file}")
                    archive.addfile(info, io.BytesIO(b""))
            return path

        notices = sorted(crate_notices("text-policy"))
        check_crate(crate("text-policy", ["Cargo.toml", "src/lib.rs", *notices]), "text-policy", None)
        require_exit(lambda: check_crate(crate("text-policy", ["src/lib.rs", "tests/data.txt", *notices]),
                                         "text-policy", None), "'tests/data.txt'", "crate file outside include")
        require_exit(lambda: check_crate(crate("text-policy", ["src/lib.rs", "LICENSE"]), "text-policy", None),
                     "missing notices ['LICENSES.md', 'UNICODE-LICENSE.txt']", "crate without notices")

    with tempfile.TemporaryDirectory() as scratch:
        binary = Path(scratch) / "lib.so"
        binary.write_bytes(b"\0/opt/builder/.rustup/toolchains/x/lib.rs\0")
        check_no_build_paths([binary], ["/elsewhere"])
        require_exit(lambda: check_no_build_paths([binary], ["/opt/builder"]), "lib.so: /opt/builder",
                     "recorded build path")

    assert rust_example().startswith("use text_policy::") and "fn main()" in rust_example()
    print("package-release.py self-test passed.")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--self-test", action="store_true", help="check failure paths without building packages")
    parser.add_argument("form", nargs="*", metavar="FORM ARGUMENTS")
    parsed = parser.parse_args()
    if parsed.self_test:
        self_test()
        return
    arguments = parsed.form
    if arguments:
        usage, build = FORMS.get(arguments[0], ("", None))
        if build is None or len(arguments) != len(usage.split()):
            parser.error("give no arguments, or one of: " + "; ".join(form for form, _ in FORMS.values()))
        build(arguments[1:])
        return
    check_prerequisites()
    commit = built_commit()
    edition = guide_edition()
    zig = zig_tools()
    release_build = zig is not None
    shared = build_shared(zig)
    cargo("build", "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown", "--release")
    cargo(
        "build", "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown",
        "--profile", "wasm-size", "--no-default-features", "--features", "edition-u18",
    )
    # The same modules with WebAssembly SIMD, in their own target directory so the flag reaches no
    # other build.
    simd = {"target_dir": ROOT / "target/wasm-simd", "extra_env": {"CARGO_ENCODED_RUSTFLAGS": SIMD_RUSTFLAGS}}
    cargo("build", "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown", "--release", **simd)
    cargo(
        "build", "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown",
        "--profile", "wasm-size", "--no-default-features", "--features", "edition-u18", **simd,
    )
    shutil.rmtree(RELEASE, ignore_errors=True)
    shutil.rmtree(WORK, ignore_errors=True)
    shutil.rmtree(DOC_TARGET / "doc", ignore_errors=True)
    WORK.mkdir(parents=True)
    target = f"{platform.machine()}-unknown-linux-gnu"
    c, local = package_c(shared, release_build, commit, target)
    wheel = package_python(shared, f"linux_{platform.machine()}", commit, RELEASE / "python")
    sha256sums(RELEASE / "python")
    tgz = package_js(
        ROOT / "target/wasm32-unknown-unknown/release/text_policy_ffi.wasm",
        ROOT / "target/wasm-simd/wasm32-unknown-unknown/release/text_policy_ffi.wasm",
        ROOT / "target/wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm",
        ROOT / "target/wasm-simd/wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm",
        commit,
    )
    check_no_build_paths(
        [*c.rglob("*.so*"), *(RELEASE / "js").rglob("*.wasm")],
        [*(source for source, _ in path_remaps()), str(Path.home())],
    )
    print("ok: the packaged library and modules record no path of this machine", flush=True)
    crates = package_crates(commit)
    package_docs()
    package_spec_and_guides(commit)
    prove_crates(crates, commit)
    prove_c(c, target)
    pin = prove_python(wheel, edition)
    prove_js(tgz, pin, edition)
    shutil.rmtree(WORK)
    for path in sorted(RELEASE.iterdir()):
        size = sum(item.stat().st_size for item in path.rglob("*") if item.is_file())
        print(f"{path.relative_to(ROOT)}: {size:,} bytes")
    if local:
        print(f"LOCAL BUILD: {local}")


if __name__ == "__main__":
    main()
