#!/usr/bin/env python3
"""Compile all workspace tests once and run every test executable in parallel (slowest first),
plus doc-tests, while preserving Cargo's JSON artifact records and non-interleaved output format
expected by `scripts/check-catalogue.py`.

Usage:
    uv run --offline --no-project python -I scripts/run-cargo-tests.py --self-test
    uv run --offline --no-project python -I scripts/run-cargo-tests.py --catalogue-out PATH [--jobs N]
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Known slowest suites scheduled first so the long tail finishes as early as possible.
PRIORITY_SUITES: tuple[str, ...] = (
    "conformance",
    "text_policy",
    "coverage_inventory",
    "stream_review_memory",
    "behaviour_digests",
    "inspector_cli",
    "growth",
    "stream_admit_memory",
    "profile_invariants",
    "generated_reproducibility",
    "utf16_chunk_edges",
    "instruction_budgets",
)


def priority_key(target: dict[str, object]) -> tuple[int, str]:
    name = str(target.get("name", ""))
    try:
        rank = PRIORITY_SUITES.index(name)
    except ValueError:
        rank = len(PRIORITY_SUITES)
    return (rank, name)


def run_one_binary(artifact: dict[str, object]) -> tuple[str, int, str, float]:
    exe = str(artifact["executable"])
    target = artifact["target"]
    assert isinstance(target, dict)
    name = str(target["name"])
    kind = target.get("kind", [])
    manifest = Path(str(artifact["manifest_path"]))
    cwd = manifest.parent
    src_path = Path(str(target["src_path"]))
    try:
        rel_src = src_path.relative_to(cwd).as_posix()
    except ValueError:
        rel_src = src_path.as_posix()
    if isinstance(kind, list) and "lib" in kind:
        header = f"     Running unittests {rel_src} ({exe})"
    else:
        header = f"     Running {rel_src} ({exe})"
    env = dict(os.environ, CARGO_MANIFEST_DIR=str(cwd))
    t0 = time.monotonic()
    res = subprocess.run([exe], cwd=cwd, env=env, capture_output=True, text=True, check=False)
    dt = time.monotonic() - t0
    body = res.stdout
    if res.stderr:
        body = body + res.stderr
    block = f"{header}\n{body}"
    if not block.endswith("\n"):
        block += "\n"
    return (f"{manifest.parent.name}:{name}", res.returncode, block, dt)


def run_doctests() -> tuple[str, int, str, float]:
    t0 = time.monotonic()
    res = subprocess.run(
        ["cargo", "test", "--workspace", "--locked", "--offline", "--doc"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    dt = time.monotonic() - t0
    body = res.stdout + (res.stderr or "")
    if not body.endswith("\n"):
        body += "\n"
    return ("workspace:doc-tests", res.returncode, body, dt)


def self_test() -> int:
    # Verify: (1) failing binary triggers non-zero exit, (2) catalogue parser reads our output.
    check_cat_path = ROOT / "scripts/check-catalogue.py"
    import importlib.util

    spec = importlib.util.spec_from_file_location("check_catalogue", check_cat_path)
    assert spec and spec.loader
    check_cat = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(check_cat)

    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        src = tmp / "fake_suite.rs"
        src.write_text("", encoding="utf-8")
        ok_bin = tmp / "ok_suite.py"
        ok_bin.write_text(
            "#!/usr/bin/env python3\n"
            "print('running 1 test')\n"
            "print('test alpha ... ok')\n"
            "print('test result: ok. 1 passed; 0 failed')\n",
            encoding="utf-8",
        )
        ok_bin.chmod(0o755)
        bad_bin = tmp / "bad_suite.py"
        bad_bin.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "print('test beta ... FAILED')\n"
            "sys.exit(101)\n",
            encoding="utf-8",
        )
        bad_bin.chmod(0o755)

        ok_art: dict[str, object] = {
            "reason": "compiler-artifact",
            "profile": {"test": True},
            "executable": str(ok_bin),
            "manifest_path": str(tmp / "Cargo.toml"),
            "target": {"name": "ok_suite", "kind": ["test"], "src_path": str(src)},
        }
        bad_art: dict[str, object] = {
            "reason": "compiler-artifact",
            "profile": {"test": True},
            "executable": str(bad_bin),
            "manifest_path": str(tmp / "Cargo.toml"),
            "target": {"name": "bad_suite", "kind": ["test"], "src_path": str(src)},
        }
        _, rc_ok, block_ok, _ = run_one_binary(ok_art)
        assert rc_ok == 0, f"expected 0, got {rc_ok}"
        combined = json.dumps(ok_art) + "\n" + block_ok
        parsed = check_cat.passing_tests(combined)
        assert (src, "alpha") in parsed, f"check-catalogue missed test alpha in {parsed!r}"

        _, rc_bad, block_bad, _ = run_one_binary(bad_art)
        assert rc_bad != 0, "expected failing binary to exit non-zero"
        assert "beta ... FAILED" in block_bad

    print("run-cargo-tests.py self-test passed.")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--catalogue-out", type=Path, help="Write JSON artifacts + non-interleaved results here.")
    # The CPUs this process may use (Python 3.13 and later), so a run limited with taskset does not
    # oversubscribe.
    parser.add_argument("--jobs", type=int, default=min(getattr(os, "process_cpu_count", os.cpu_count)() or 4, 8))
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()

    t_build0 = time.monotonic()
    build = subprocess.Popen(
        [
            "cargo", "test", "--workspace", "--locked", "--offline",
            "--no-run", "--message-format=json-render-diagnostics",
        ],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=sys.stderr,
        text=True,
    )
    artifacts: list[dict[str, object]] = []
    seen_exes: set[str] = set()
    json_lines: list[str] = []
    assert build.stdout is not None
    for line in build.stdout:
        if line.startswith('{"reason":'):
            json_lines.append(line)
            try:
                rec = json.loads(line)
            except json.JSONDecodeError:
                continue
            if (
                rec.get("reason") == "compiler-artifact"
                and isinstance(rec.get("profile"), dict)
                and rec["profile"].get("test")
                and rec.get("executable")
            ):
                exe = str(rec["executable"])
                if exe not in seen_exes:
                    seen_exes.add(exe)
                    artifacts.append(rec)
        else:
            sys.stdout.write(line)
            sys.stdout.flush()
    rc_build = build.wait()
    if rc_build != 0:
        return rc_build
    t_build = time.monotonic() - t_build0

    artifacts.sort(key=lambda a: priority_key(a["target"]))  # type: ignore[arg-type]
    print(f"Compiled {len(artifacts)} test binaries in {t_build:.1f}s; running with {args.jobs} workers + doc-tests.", flush=True)

    t_exec0 = time.monotonic()
    lock = threading.Lock()
    out_file = args.catalogue_out.open("w", encoding="utf-8") if args.catalogue_out else None
    failures: list[tuple[str, int, str]] = []
    try:
        if out_file:
            for jl in json_lines:
                out_file.write(jl)
            out_file.flush()

        with ThreadPoolExecutor(max_workers=max(1, args.jobs) + 1) as pool:
            futs = [pool.submit(run_one_binary, art) for art in artifacts]
            futs.append(pool.submit(run_doctests))
            for fut in as_completed(futs):
                label, rc, block, dt = fut.result()
                with lock:
                    if out_file:
                        out_file.write(block)
                        out_file.flush()
                    if rc != 0:
                        failures.append((label, rc, block))
                        print(f"FAIL {label} (exit {rc}, {dt:.2f}s)", flush=True)
                    else:
                        print(f"ok   {label} ({dt:.2f}s)", flush=True)
    finally:
        if out_file:
            out_file.close()

    t_exec = time.monotonic() - t_exec0
    print(f"Executed {len(artifacts)} test binaries + doc-tests in {t_exec:.1f}s (total {t_build + t_exec:.1f}s).", flush=True)
    if failures:
        for label, rc, block in failures:
            sys.stderr.write(f"\n=== FAILURE: {label} (exit {rc}) ===\n{block}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
