#!/usr/bin/env python3
"""Enumerate valid Cargo feature combinations from `text-policy/Cargo.toml` and run the
soundness and parity tests (`admission::surface_parity`, `review_surface_parity`, and
`feature_flags` when `edition-u18` is disabled) across them.

Occasional verification script (NOT wired into `scripts/gate.sh`).

Usage:
    uv run --offline --no-project python -I scripts/check-feature-combinations.py --self-test
    uv run --offline --no-project python -I scripts/check-feature-combinations.py --mode sample
    uv run --offline --no-project python -I scripts/check-feature-combinations.py --mode all
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import itertools
import os
import queue
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "text-policy/Cargo.toml"


def load_features(manifest: Path = MANIFEST) -> tuple[list[str], dict[str, set[str]], list[str]]:
    """Parse `[features]` into (optional_features, implies_map, default_features)."""
    data = tomllib.loads(manifest.read_text(encoding="utf-8"))
    raw = data.get("features", {})
    defaults = list(raw.get("default", []))
    optional = sorted(k for k in raw if k != "default")
    implies: dict[str, set[str]] = {}
    for feat in optional:
        deps = {d for d in raw[feat] if isinstance(d, str) and d in raw and d != "default"}
        implies[feat] = deps
    return optional, implies, defaults


def close_features(selected: set[str], implies: dict[str, set[str]]) -> tuple[str, ...]:
    """Compute transitive closure of a feature set within `text-policy`."""
    closure = set(selected)
    stack = list(selected)
    while stack:
        cur = stack.pop()
        for dep in implies.get(cur, ()):
            if dep not in closure:
                closure.add(dep)
                stack.append(dep)
    return tuple(sorted(closure))


def enumerate_all(optional: list[str], implies: dict[str, set[str]]) -> list[tuple[str, ...]]:
    seen: set[tuple[str, ...]] = set()
    for mask in range(1 << len(optional)):
        raw = {optional[i] for i in range(len(optional)) if mask & (1 << i)}
        seen.add(close_features(raw, implies))
    return sorted(seen, key=lambda t: (len(t), t))


def build_covering_sample(optional: list[str], implies: dict[str, set[str]]) -> list[tuple[str, ...]]:
    """Deterministic covering set:
      - empty (`--no-default-features`)
      - `edition-u18` alone
      - `edition-u18` + each single optional feature
      - all features, and leave-one-out for each feature whose removal stays valid
      - all corners of (emoji-data, ivd-data) x (anatomy, scalar-names) with edition-u18
      - unstable-retained-heap on/off with default-like sets
      - greedy pairwise covering array over all remaining 2-way feature pairs
    """
    chosen: set[tuple[str, ...]] = set()
    add = lambda s: chosen.add(close_features(set(s), implies))

    add(())
    if "edition-u18" in optional:
        add(("edition-u18",))
        for feat in optional:
            if feat != "edition-u18":
                add(("edition-u18", feat))

    all_set = set(optional)
    add(all_set)
    for feat in optional:
        add(all_set - {feat})

    # Key parity/soundness corners.
    core = [f for f in ("emoji-data", "ivd-data", "anatomy", "scalar-names") if f in optional]
    for bits in itertools.product((False, True), repeat=len(core)):
        s = {"edition-u18"} if "edition-u18" in optional else set()
        for f, on in zip(core, bits):
            if on:
                s.add(f)
        add(s)

    if "unstable-retained-heap" in optional:
        add(all_set - {"unstable-retained-heap"})

    # Ensure every 2-way pair (f1, on1, f2, on2) is covered at least once.
    covered_pairs: set[tuple[str, bool, str, bool]] = set()
    def record(combo: tuple[str, ...]) -> None:
        cset = set(combo)
        for i, f1 in enumerate(optional):
            b1 = f1 in cset
            for f2 in optional[i + 1 :]:
                covered_pairs.add((f1, b1, f2, f2 in cset))

    for combo in chosen:
        record(combo)

    all_pairs = {
        (f1, b1, f2, b2)
        for i, f1 in enumerate(optional)
        for f2 in optional[i + 1 :]
        for b1 in (False, True)
        for b2 in (False, True)
    }
    missing = all_pairs - covered_pairs
    # Keep greedy filling deterministic and compact.
    while missing:
        f1, b1, f2, b2 = sorted(missing)[0]
        base = {"edition-u18"} if "edition-u18" in optional and (f1 != "edition-u18" or b1) and (f2 != "edition-u18" or b2) else set()
        if b1:
            base.add(f1)
        if b2:
            base.add(f2)
        closed = close_features(base, implies)
        if closed in chosen:
            # Forced by implication (e.g. pack-east-asian-text -> ivd-data); drop unreachable pair.
            missing.discard((f1, b1, f2, b2))
            continue
        chosen.add(closed)
        before = len(missing)
        record(closed)
        missing = all_pairs - covered_pairs
        if len(missing) == before:
            missing.discard((f1, b1, f2, b2))

    return sorted(chosen, key=lambda t: (len(t), t))


def run_combination(
    combo: tuple[str, ...],
    opt_level: str,
    target_dir: Path | None = None,
) -> tuple[bool, str]:
    feat_str = ",".join(combo)
    env = dict(os.environ)
    env["CARGO_PROFILE_TEST_OPT_LEVEL"] = opt_level
    env["RUSTFLAGS"] = (env.get("RUSTFLAGS", "") + " -D warnings").strip()
    env.setdefault("CARGO_HOME", str(ROOT / "target/gate/cargo"))
    env.setdefault("CARGO_NET_OFFLINE", "true")
    if target_dir is not None:
        env["CARGO_TARGET_DIR"] = str(target_dir)

    has_u18 = "edition-u18" in combo
    if has_u18:
        cmd = [
            "cargo", "test", "-p", "text-policy", "--locked", "--offline",
            "--no-default-features", "--features", feat_str,
            "--lib", "--", "admission::surface_parity", "review_surface_parity",
        ]
    else:
        cmd = [
            "cargo", "test", "-p", "text-policy", "--locked", "--offline",
            "--no-default-features",
            *(("--features", feat_str) if feat_str else ()),
            "--lib", "--test", "feature_flags",
        ]
    res = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, check=False)
    if res.returncode != 0:
        return False, f"EXIT {res.returncode}\n{res.stdout[-1500:]}\n{res.stderr[-1500:]}"
    return True, res.stdout.strip().splitlines()[-1] if res.stdout.strip() else "ok"


def self_test() -> int:
    optional, implies, _ = load_features(MANIFEST)
    assert "edition-u18" in optional
    assert "ivd-data" in implies.get("pack-east-asian-text", set())
    closed = close_features({"pack-east-asian-text"}, implies)
    assert "ivd-data" in closed

    all_combos = enumerate_all(optional, implies)
    sample = build_covering_sample(optional, implies)
    assert len(sample) > 0 and len(sample) <= len(all_combos)
    assert () in sample and ("edition-u18",) in sample
    assert tuple(sorted(optional)) in sample

    # Seeded failure: running an invalid feature name must return ok=False.
    ok, detail = run_combination(("nonexistent-feature-seeded",), "2")
    assert not ok, f"expected seeded invalid feature failure, got ok ({detail})"
    print(f"check-feature-combinations.py self-test passed ({len(optional)} features, {len(all_combos)} valid combos, {len(sample)} in sample).")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--mode", choices=("sample", "all"), default="sample")
    parser.add_argument("--opt-level", default="2")
    parser.add_argument("--jobs", type=int, default=2, help="Parallel worker count (each gets its own target dir; 2 avoids libtest oversubscription).")
    parser.add_argument("--keep-target", action="store_true", help="Keep target/feature-combos worker dirs after completion.")
    parser.add_argument("--max-combos", type=int, default=0, help="Optional cap for quick trials (0 = no cap).")
    parser.add_argument("--dry-run", action="store_true", help="Print enumerated combinations without building.")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    optional, implies, _ = load_features(MANIFEST)
    all_combos = enumerate_all(optional, implies)
    combos = all_combos if args.mode == "all" else build_covering_sample(optional, implies)
    if args.max_combos > 0:
        combos = combos[: args.max_combos]

    jobs = max(1, min(args.jobs, len(combos) or 1))
    print(f"text-policy features: {len(optional)} optional, {len(all_combos)} unique valid combinations; running {len(combos)} ({args.mode}) with {jobs} worker(s), opt-level={args.opt_level}.")
    if args.dry_run:
        for i, c in enumerate(combos, 1):
            print(f"  {i:3d}: {','.join(c) or '(none)'}")
        return 0

    work_root = ROOT / "target/feature-combos"
    work_root.mkdir(parents=True, exist_ok=True)
    worker_slots: queue.Queue[Path] = queue.Queue()
    for w in range(jobs):
        worker_slots.put(work_root / f"w{w}")

    def run_with_slot(index: int, combo: tuple[str, ...]) -> tuple[int, str, bool, str]:
        slot = worker_slots.get()
        try:
            ok, detail = run_combination(combo, args.opt_level, target_dir=slot)
            return index, ",".join(combo) or "(none)", ok, detail
        finally:
            worker_slots.put(slot)

    failures: list[tuple[str, str]] = []
    done = 0
    try:
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            futs = [pool.submit(run_with_slot, i, combo) for i, combo in enumerate(combos, 1)]
            for fut in as_completed(futs):
                _, label, ok, detail = fut.result()
                done += 1
                status = "ok  " if ok else "FAIL"
                print(f"[{done:3d}/{len(combos)}] {status} {label}", flush=True)
                if not ok:
                    failures.append((label, detail))
                    print(detail, file=sys.stderr, flush=True)
    finally:
        if not args.keep_target:
            shutil.rmtree(work_root, ignore_errors=True)

    print(f"Summary: {len(combos) - len(failures)}/{len(combos)} passed, {len(failures)} failed.")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
