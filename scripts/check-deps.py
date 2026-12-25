"""Check that workspace members have no runtime/build third-party dependencies and that Cargo.lock
matches ALLOWED_DEPS.toml.

Usage:
    uv run --offline --no-project python -I scripts/check-deps.py
    uv run --offline --no-project python -I scripts/check-deps.py --self-test
"""

from __future__ import annotations

import json
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def check_policy(
    metadata: dict, lock_packages: list[dict], allowed: dict, root: Path | None = None
) -> list[str]:
    errors: list[str] = []
    members = set(metadata["workspace_members"])
    ws_root = Path(metadata["workspace_root"]) if root is None else root
    for package in metadata["packages"]:
        if package["id"] not in members:
            continue
        for dependency in package["dependencies"]:
            name = dependency["name"]
            context = f"{package['name']}: {name}"
            # text-policy delegates general Unicode processing to this workspace member.
            if (
                package["name"] == "text-policy"
                and Path(package["manifest_path"]) == ws_root / "text-policy/Cargo.toml"
                and name == "bounded-unicode"
                and dependency["kind"] is None
                and dependency["source"] is None
                and dependency.get("path") == str(ws_root / "bounded-unicode")
            ):
                continue
            # text-policy-ffi exposes the versioned C ABI and WebAssembly exports over text-policy.
            if (
                package["name"] == "text-policy-ffi"
                and Path(package["manifest_path"]) == ws_root / "text-policy-ffi/Cargo.toml"
                and name == "text-policy"
                and dependency["kind"] is None
                and dependency["source"] is None
                and dependency.get("path") == str(ws_root / "text-policy")
            ):
                continue
            # text-policy-debugger exposes the Protocol 0.5 debugger bridge over bounded-unicode and text-policy.
            if (
                package["name"] == "text-policy-debugger"
                and Path(package["manifest_path"]) == ws_root / "text-policy-debugger/Cargo.toml"
                and name in {"bounded-unicode", "text-policy"}
                and dependency["kind"] is None
                and dependency["source"] is None
                and dependency.get("path") == str(ws_root / name)
            ):
                continue
            if dependency["kind"] != "dev":
                errors.append(f"{context}: all direct dependencies must be test-only")
                continue
            if not allowed.get(name, {}).get("direct"):
                errors.append(f"{context}: missing from ALLOWED_DEPS.toml as a direct dependency")
                continue
            if dependency["source"] != CRATES_IO:
                errors.append(f"{context}: direct dependencies must come from crates.io")

    # Every package outside the workspace, transitive ones included, is listed at its locked version.
    locked: dict[str, str] = {}
    for package in lock_packages:
        if "source" not in package:
            continue  # a workspace path crate
        name = package["name"]
        if package["source"] != CRATES_IO or "checksum" not in package:
            errors.append(f"Cargo.lock: {name} must come from crates.io with a checksum")
            continue
        if name in locked:
            errors.append(f"Cargo.lock: {name} is locked at two versions")
            continue
        locked[name] = package["version"]
    listed = {name: spec["version"] for name, spec in allowed.items()}
    if locked != listed:
        errors.append(
            f"Cargo.lock has {sorted(locked.items())}, ALLOWED_DEPS.toml lists {sorted(listed.items())}"
        )
    return errors


def _assert_error(errors: list[str], needle: str, case: str) -> None:
    if not any(needle in err for err in errors):
        raise SystemExit(f"self-test: {case}: expected error containing {needle!r}, got {errors!r}")


def self_test() -> None:
    ws = Path("/ws")

    def make_metadata(extra_deps: list[dict] | None = None) -> dict:
        return {
            "workspace_root": str(ws),
            "workspace_members": ["tp", "bu", "ffi", "dbg"],
            "packages": [
                {
                    "id": "bu",
                    "name": "bounded-unicode",
                    "manifest_path": str(ws / "bounded-unicode/Cargo.toml"),
                    "dependencies": [],
                },
                {
                    "id": "tp",
                    "name": "text-policy",
                    "manifest_path": str(ws / "text-policy/Cargo.toml"),
                    "dependencies": [
                        {
                            "name": "bounded-unicode",
                            "kind": None,
                            "source": None,
                            "path": str(ws / "bounded-unicode"),
                        },
                        {
                            "name": "oracle-crate",
                            "kind": "dev",
                            "source": CRATES_IO,
                        },
                        *(extra_deps or []),
                    ],
                },
                {
                    "id": "ffi",
                    "name": "text-policy-ffi",
                    "manifest_path": str(ws / "text-policy-ffi/Cargo.toml"),
                    "dependencies": [
                        {
                            "name": "text-policy",
                            "kind": None,
                            "source": None,
                            "path": str(ws / "text-policy"),
                        },
                    ],
                },
                {
                    "id": "dbg",
                    "name": "text-policy-debugger",
                    "manifest_path": str(ws / "text-policy-debugger/Cargo.toml"),
                    "dependencies": [
                        {
                            "name": "bounded-unicode",
                            "kind": None,
                            "source": None,
                            "path": str(ws / "bounded-unicode"),
                        },
                        {
                            "name": "text-policy",
                            "kind": None,
                            "source": None,
                            "path": str(ws / "text-policy"),
                        },
                    ],
                },
            ],
        }

    allowed = {
        "oracle-crate": {"version": "1.0.0", "direct": True},
        "helper-crate": {"version": "2.0.0"},
    }
    lock = [
        {"name": "text-policy", "version": "0.1.0"},
        {"name": "oracle-crate", "version": "1.0.0", "source": CRATES_IO, "checksum": "abc"},
        {"name": "helper-crate", "version": "2.0.0", "source": CRATES_IO, "checksum": "def"},
    ]

    # 1. Valid workspace.
    ok = check_policy(make_metadata(), lock, allowed, root=ws)
    if ok:
        raise SystemExit(f"self-test: valid workspace: expected no errors, got {ok!r}")

    # 2. Non-dev direct crates.io dependency.
    _assert_error(
        check_policy(
            make_metadata([{"name": "bad-rt", "kind": None, "source": CRATES_IO}]),
            lock,
            allowed,
            root=ws,
        ),
        "all direct dependencies must be test-only",
        "non-dev direct dependency",
    )

    # 3. Direct dev dependency missing direct=true in ALLOWED_DEPS.toml.
    _assert_error(
        check_policy(
            make_metadata([{"name": "helper-crate", "kind": "dev", "source": CRATES_IO}]),
            lock,
            allowed,
            root=ws,
        ),
        "missing from ALLOWED_DEPS.toml as a direct dependency",
        "direct dev dep not marked direct",
    )

    # 4. Direct dev dependency from non-crates.io source.
    _assert_error(
        check_policy(
            make_metadata([{"name": "oracle-crate", "kind": "dev", "source": "git+https://example.invalid/repo"}]),
            lock,
            allowed,
            root=ws,
        ),
        "direct dependencies must come from crates.io",
        "non-crates.io direct dev dep",
    )

    # 5. Cargo.lock package missing checksum.
    _assert_error(
        check_policy(
            make_metadata(),
            [
                {"name": "oracle-crate", "version": "1.0.0", "source": CRATES_IO},
                {"name": "helper-crate", "version": "2.0.0", "source": CRATES_IO, "checksum": "def"},
            ],
            allowed,
            root=ws,
        ),
        "must come from crates.io with a checksum",
        "missing checksum",
    )

    # 6. Cargo.lock package locked at two versions.
    _assert_error(
        check_policy(
            make_metadata(),
            [
                *lock,
                {"name": "helper-crate", "version": "2.1.0", "source": CRATES_IO, "checksum": "ghi"},
            ],
            allowed,
            root=ws,
        ),
        "is locked at two versions",
        "duplicate version in Cargo.lock",
    )

    # 7. Cargo.lock version mismatch with ALLOWED_DEPS.toml.
    mismatch_errors = check_policy(
        make_metadata(),
        [
            {"name": "oracle-crate", "version": "1.0.1", "source": CRATES_IO, "checksum": "abc"},
            {"name": "helper-crate", "version": "2.0.0", "source": CRATES_IO, "checksum": "def"},
        ],
        allowed,
        root=ws,
    )
    _assert_error(mismatch_errors, "Cargo.lock has", "version mismatch lock")
    _assert_error(mismatch_errors, "ALLOWED_DEPS.toml lists", "version mismatch allowed")

    print("check-deps.py self-test passed.")


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if args == ["--self-test"]:
        self_test()
        return 0
    if args:
        print(__doc__, file=sys.stderr)
        return 2

    with (ROOT / "ALLOWED_DEPS.toml").open("rb") as file:
        allowed = tomllib.load(file)["allowed"]
    metadata = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--locked",
                "--offline",
                "--all-features",
                "--format-version",
                "1",
            ],
            cwd=ROOT,
        )
    )
    with (ROOT / "Cargo.lock").open("rb") as file:
        packages = tomllib.load(file)["package"]

    errors = check_policy(metadata, packages, allowed)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 1
    print("Dependency allowlist passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
