"""Wrap a text-inspect release archive into a Python wheel and an npm package, and make the npm
package that picks one of them by platform. Standard library only, so release runners need just
python3; see packaging/README.md.

    python3 -I packaging/build.py platform text-inspect-vVERSION-TARGET.tar.gz OUT_DIR
    python3 -I packaging/build.py main VERSION OUT_DIR

`platform` copies the archive's text-inspect binary and notices unchanged into
text_inspect-VERSION-py3-none-TAGS.whl and SCOPE-text-inspect-OS-CPU-VERSION.tgz, then reads both
back and fails unless the executable inside each is byte-identical to the archive's. `main` writes
text-inspect-VERSION.tgz, whose shim runs the binary from the platform package npm installed.
Both outputs are byte-reproducible.
"""

from __future__ import annotations

import base64
import gzip
import hashlib
import io
import json
import re
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SHIM = ROOT / "packaging/npm/text-inspect.js"
SOURCE_URL = "https://github.com/eliask/integrity"
SUMMARY = "Inspect text for characters that deserve attention, check it against a text policy, or compare two texts."
LICENSE_EXPRESSION = "MIT AND Unicode-3.0"


def platform_license(target: str) -> str:
    """The license of a platform package: the Linux binary also holds statically linked glibc."""
    return f"{LICENSE_EXPRESSION} AND LGPL-2.1-or-later" if "-linux-" in target else LICENSE_EXPRESSION


# The package page on PyPI and npm.
DESCRIPTION = f"""# text-inspect

Shows what in a text deserves attention before you paste, publish or commit it, such as control
characters and direction marks. It also checks text against a pinned text policy, cleans it,
compares two texts byte for byte, and tells what a text can do printed to a terminal or pasted at
a shell prompt.

```sh
text-inspect FILE
text-inspect --help
```

This package holds the same binary as the GitHub release archive for its platform. To check
where it was built, see [Verify a download]({SOURCE_URL}/blob/master/packaging/README.md#verify-a-download).
Source and documentation: <{SOURCE_URL}>.
"""
# Placeholder: the npm scope (or none) for the platform packages is the owner's decision.
NPM_SCOPE = "@placeholder"
ZIP_TIME = (1980, 1, 1, 0, 0, 0)
NPM_TIME = 499162500  # the fixed mtime npm pack writes

# Release target: npm os, npm cpu, wheel platform tags. The Linux binaries are static glibc (no
# interpreter, no shared libraries; release.yml checks), so they run on any glibc or musl system
# with Linux 3.2 or newer.
# The macOS tags are the oldest releases Rust 1.95 supports, 10.12 on Intel and 11.0 on arm64, and
# the Windows binary links the C runtime statically (release.yml checks both).
TARGETS = {
    "x86_64-unknown-linux-gnu": ("linux", "x64",
                                 ["manylinux_2_17_x86_64", "manylinux2014_x86_64", "musllinux_1_1_x86_64"]),
    "aarch64-unknown-linux-gnu": ("linux", "arm64",
                                  ["manylinux_2_17_aarch64", "manylinux2014_aarch64", "musllinux_1_1_aarch64"]),
    "x86_64-apple-darwin": ("darwin", "x64", ["macosx_10_12_x86_64"]),
    "aarch64-apple-darwin": ("darwin", "arm64", ["macosx_11_0_arm64"]),
    "x86_64-pc-windows-msvc": ("win32", "x64", ["win_amd64"]),
}
ARCHIVE_NAME = re.compile(r"text-inspect-v(\d+\.\d+\.\d+)-([a-z0-9_-]+)\.tar\.gz")
VERSION = re.compile(r"\d+\.\d+\.\d+")


def npm_name(os_name: str, cpu: str) -> str:
    return f"{NPM_SCOPE}/text-inspect-{os_name}-{cpu}"


def executable(os_name: str) -> str:
    return "text-inspect.exe" if os_name == "win32" else "text-inspect"


def npm_file(name: str, version: str) -> str:
    """The file name npm pack gives a package."""
    return f"{name.lstrip('@').replace('/', '-')}-{version}.tgz"


def repository() -> dict[str, str]:
    # npm provenance requires the repository to match the repository that built the package.
    return {"type": "git", "url": f"git+{SOURCE_URL}.git"}


def read_archive(archive: Path, program: str) -> tuple[bytes, dict[str, bytes]]:
    """The binary `program` and the notices (by archive path) in a release archive."""
    binary = None
    notices: dict[str, bytes] = {}
    with tarfile.open(archive, "r:gz") as tar:
        for member in tar.getmembers():
            if not member.isfile() or member.name.startswith("/") or ".." in member.name.split("/"):
                sys.exit(f"{archive.name}: unexpected entry {member.name!r}")
            data = tar.extractfile(member).read()
            if member.name == program:
                binary = data
            else:
                notices[member.name] = data
    if binary is None or "LICENSE" not in notices:
        sys.exit(f"{archive.name} must hold {program} and LICENSE")
    return binary, notices


def record_hash(data: bytes) -> str:
    return "sha256=" + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode("ascii")


def write_wheel(out: Path, version: str, tags: list[str], program: str, binary: bytes,
                notices: dict[str, bytes], license_expression: str) -> Path:
    # The binary goes in the wheel's scripts directory, which installers put on PATH as is.
    dist = f"text_inspect-{version}.dist-info"
    metadata = "".join(
        line + "\n"
        for line in [
            "Metadata-Version: 2.4",
            "Name: text-inspect",
            f"Version: {version}",
            f"Summary: {SUMMARY}",
            f"License-Expression: {license_expression}",
            *[f"License-File: {name}" for name in notices],
            f"Project-URL: Source, {SOURCE_URL}",
            "Description-Content-Type: text/markdown",
            "",
        ]
    ) + DESCRIPTION
    wheel = "Wheel-Version: 1.0\nGenerator: packaging/build.py\nRoot-Is-Purelib: false\n" + "".join(
        f"Tag: py3-none-{tag}\n" for tag in tags
    )
    files = [
        (f"text_inspect-{version}.data/scripts/{program}", binary, 0o755),
        *[(f"{dist}/licenses/{name}", data, 0o644) for name, data in notices.items()],
        (f"{dist}/METADATA", metadata.encode("utf-8"), 0o644),
        (f"{dist}/WHEEL", wheel.encode("utf-8"), 0o644),
    ]
    record = "".join(f"{name},{record_hash(data)},{len(data)}\n" for name, data, _ in files) + f"{dist}/RECORD,,\n"
    files.append((f"{dist}/RECORD", record.encode("utf-8"), 0o644))
    path = out / f"text_inspect-{version}-py3-none-{'.'.join(tags)}.whl"
    with zipfile.ZipFile(path, "w") as archive:
        for name, data, mode in files:
            info = zipfile.ZipInfo(name, ZIP_TIME)
            info.external_attr = (0o100000 | mode) << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)
    return path


def write_npm(out: Path, name: str, version: str, files: list[tuple[str, bytes, int]]) -> Path:
    """An npm package tarball as npm pack lays it out, with `files` under package/."""
    tarball = io.BytesIO()
    with tarfile.open(fileobj=tarball, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for path, data, mode in files:
            info = tarfile.TarInfo(f"package/{path}")
            info.size, info.mode, info.mtime = len(data), mode, NPM_TIME
            archive.addfile(info, io.BytesIO(data))
    path = out / npm_file(name, version)
    path.write_bytes(gzip.compress(tarball.getvalue(), compresslevel=6, mtime=0))
    return path


def manifest(fields: dict) -> bytes:
    return (json.dumps(fields, indent=2) + "\n").encode("utf-8")


def platform(archive: Path, out: Path) -> None:
    found = ARCHIVE_NAME.fullmatch(archive.name)
    if not found or found[2] not in TARGETS:
        sys.exit(f"{archive.name}: expected text-inspect-vVERSION-TARGET.tar.gz with TARGET in {sorted(TARGETS)}")
    version, target = found[1], found[2]
    os_name, cpu, tags = TARGETS[target]
    program = executable(os_name)
    binary, notices = read_archive(archive, program)
    name = npm_name(os_name, cpu)
    package = {
        "name": name,
        "version": version,
        "description": f"The text-inspect {version} binary for {target}, used by the text-inspect package.",
        "license": platform_license(target),
        "repository": repository(),
        "os": [os_name],
        "cpu": [cpu],
        "preferUnplugged": True,
    }
    out.mkdir(parents=True, exist_ok=True)
    wheel = write_wheel(out, version, tags, program, binary, notices, platform_license(target))
    npm = write_npm(out, name, version, [
        ("package.json", manifest(package), 0o644),
        (f"bin/{program}", binary, 0o755),
        *[(path, data, 0o644) for path, data in notices.items()],
    ])
    verify_wheel(wheel, f"text_inspect-{version}.data/scripts/{program}", binary)
    verify_npm(npm, f"package/bin/{program}", binary)
    print(f"{wheel}\n{npm}")


def main(version: str, out: Path) -> None:
    if not VERSION.fullmatch(version):
        sys.exit(f"{version!r} is not a version like 1.2.3")
    package = {
        "name": "text-inspect",
        "version": version,
        "description": SUMMARY,
        "license": LICENSE_EXPRESSION,
        "repository": repository(),
        "bin": {"text-inspect": "bin/text-inspect.js"},
        "optionalDependencies": {npm_name(os_name, cpu): version for os_name, cpu, _ in TARGETS.values()},
        "engines": {"node": ">=18"},
    }
    out.mkdir(parents=True, exist_ok=True)
    print(write_npm(out, "text-inspect", version, [
        ("package.json", manifest(package), 0o644),
        ("bin/text-inspect.js", SHIM.read_bytes(), 0o755),
        ("README.md", DESCRIPTION.encode("utf-8"), 0o644),
        ("LICENSE", (ROOT / "LICENSE").read_bytes(), 0o644),
    ]))


def verify_wheel(path: Path, script: str, binary: bytes) -> None:
    """Every file matches its RECORD line, and the executable `script` is the archive's binary."""
    with zipfile.ZipFile(path) as wheel:
        record = wheel.read(next(name for name in wheel.namelist() if name.endswith(".dist-info/RECORD"))).decode("utf-8")
        listed = {}
        for line in record.splitlines():
            name, digest, size = line.rsplit(",", 2)
            listed[name] = (digest, size)
        for info in wheel.infolist():
            data = wheel.read(info)
            if not info.filename.endswith("/RECORD") and listed.get(info.filename) != (record_hash(data), str(len(data))):
                sys.exit(f"{path.name}: {info.filename} does not match its RECORD line")
        if wheel.read(script) != binary or (wheel.getinfo(script).external_attr >> 16) & 0o777 != 0o755:
            sys.exit(f"{path.name}: {script} is not the archive's binary with mode 755")


def verify_npm(path: Path, entry: str, binary: bytes) -> None:
    with tarfile.open(path, "r:gz") as npm:
        member = npm.getmember(entry)
        if npm.extractfile(member).read() != binary or member.mode != 0o755:
            sys.exit(f"{path.name}: {entry} is not the archive's binary with mode 755")


def self_test() -> None:
    import tempfile

    def require_exit(fn, needle: str, case: str) -> None:
        try:
            fn()
        except SystemExit as err:
            if needle in str(err):
                return
            raise SystemExit(f"self-test: {case}: expected {needle!r}, got {err!r}") from None
        raise SystemExit(f"self-test: {case}: expected SystemExit containing {needle!r}")

    with tempfile.TemporaryDirectory() as scratch:
        work = Path(scratch)

        # 1. Path traversal in archive.
        bad_trav = work / "trav.tar.gz"
        with tarfile.open(bad_trav, "w:gz") as tar:
            info = tarfile.TarInfo("../evil")
            data = b"x"
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
        require_exit(lambda: read_archive(bad_trav, "text-inspect"), "unexpected entry", "path traversal")

        # 2. Missing LICENSE.
        no_lic = work / "nolic.tar.gz"
        with tarfile.open(no_lic, "w:gz") as tar:
            info = tarfile.TarInfo("text-inspect")
            data = b"#!/bin/sh\n"
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
        require_exit(lambda: read_archive(no_lic, "text-inspect"), "must hold", "missing LICENSE")

        # 3. Valid synthetic archive -> platform() and main() succeed; verify_wheel/verify_npm catch tampering.
        good_bin = b"#!/bin/sh\necho ok\n"
        good_arc = work / "text-inspect-v1.0.0-x86_64-unknown-linux-gnu.tar.gz"
        with tarfile.open(good_arc, "w:gz") as tar:
            for name, data in (("text-inspect", good_bin), ("LICENSE", b"MIT\n")):
                info = tarfile.TarInfo(name)
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
        out = work / "dist"
        platform(good_arc, out)
        main("1.0.0", out)

        # Only the Linux archive's packages declare the glibc license.
        for target, lgpl in (("x86_64-unknown-linux-gnu", True), ("aarch64-unknown-linux-gnu", True),
                             ("aarch64-apple-darwin", False), ("x86_64-pc-windows-msvc", False)):
            if ("LGPL-2.1-or-later" in platform_license(target)) != lgpl:
                raise SystemExit(f"self-test: wrong license for {target}: {platform_license(target)}")
        linux_wheel = next(out.glob("*.whl"))
        with zipfile.ZipFile(linux_wheel) as z:
            metadata = z.read("text_inspect-1.0.0.dist-info/METADATA").decode()
        if "License-Expression: MIT AND Unicode-3.0 AND LGPL-2.1-or-later\n" not in metadata:
            raise SystemExit("self-test: the Linux wheel lacks the LGPL term")
        with tarfile.open(next(out.glob("*-text-inspect-linux-*.tgz"))) as npm:
            if json.load(npm.extractfile("package/package.json"))["license"] != "MIT AND Unicode-3.0 AND LGPL-2.1-or-later":
                raise SystemExit("self-test: the Linux npm package lacks the LGPL term")
        wheel = next(out.glob("*.whl"))
        script_entry = "text_inspect-1.0.0.data/scripts/text-inspect"

        # Tampered byte in wheel -> RECORD mismatch.
        tampered = work / "tampered.whl"
        with zipfile.ZipFile(wheel, "r") as src, zipfile.ZipFile(tampered, "w") as dst:
            for info in src.infolist():
                data = src.read(info)
                if info.filename == script_entry:
                    data = data + b"!"
                dst.writestr(info, data)
        require_exit(
            lambda: verify_wheel(tampered, script_entry, good_bin),
            "does not match its RECORD line",
            "wheel RECORD mismatch",
        )

        # Valid RECORD for wrong binary -> binary mismatch.
        wrong_bin = work / "wrongbin"
        wrong_bin.mkdir()
        wrong_whl = write_wheel(wrong_bin, "1.0.0", ["manylinux_2_17_x86_64"], "text-inspect", b"wrong", {"LICENSE": b"MIT\n"}, LICENSE_EXPRESSION)
        require_exit(
            lambda: verify_wheel(wrong_whl, script_entry, good_bin),
            "is not the archive's binary with mode 755",
            "wheel binary mismatch",
        )

        # npm tarball with wrong file mode (0644 instead of 0755).
        bad_npm = write_npm(wrong_bin, "bad-pkg", "1.0.0", [("bin/text-inspect", good_bin, 0o644)])
        require_exit(
            lambda: verify_npm(bad_npm, "package/bin/text-inspect", good_bin),
            "is not the archive's binary with mode 755",
            "npm mode mismatch",
        )
    print("packaging/build.py self-test passed.")


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        self_test()
    elif len(sys.argv) == 4 and sys.argv[1] == "platform":
        platform(Path(sys.argv[2]), Path(sys.argv[3]))
    elif len(sys.argv) == 4 and sys.argv[1] == "main":
        main(sys.argv[2], Path(sys.argv[3]))
    else:
        sys.exit(__doc__)
