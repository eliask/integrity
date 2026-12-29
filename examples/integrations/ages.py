"""Check that every package the prototypes' lockfiles resolve, transitive ones included, was
published on or before the cutoff, `exclude-newer` in python/pyproject.toml, and that the cutoff
is at least seven days old: no freshly published version enters any of the three trees.

    python -I ages.py fetch REPO META   # with the network: record each package's publication time
    python -I ages.py check REPO META   # offline: check the lockfiles against what fetch recorded

PyPI's times come from uv.lock itself (`upload-time`); npm's and crates.io's from their registries.
"""

from __future__ import annotations

import json
import sys
import tomllib
import urllib.parse
import urllib.request
from datetime import UTC, datetime, timedelta
from pathlib import Path

AGENT = {"User-Agent": "text-policy-integrations-age-check"}


def lockfiles(repo: Path) -> dict[str, list[tuple[str, str]]]:
    """Each ecosystem's resolved (name, version) pairs."""
    here = repo / "examples/integrations"
    npm = json.loads((here / "js/package-lock.json").read_text(encoding="utf-8"))
    cargo = tomllib.loads((here / "rust/Cargo.lock").read_text(encoding="utf-8"))
    return {
        "npm": sorted(
            (path.rpartition("node_modules/")[2], entry["version"])
            for path, entry in npm["packages"].items()
            if path
        ),
        "crates": sorted(
            (package["name"], package["version"])
            for package in cargo["package"]
            if package.get("source", "").startswith("registry+")
        ),
    }


def pypi_times(repo: Path) -> dict[str, str]:
    lock = tomllib.loads((repo / "examples/integrations/python/uv.lock").read_text(encoding="utf-8"))
    times = {}
    for package in lock["package"]:
        if "registry" not in package.get("source", {}):
            continue
        uploads = [wheel["upload-time"] for wheel in package.get("wheels", [])]
        times[f"{package['name']}@{package['version']}"] = max(uploads)
    return times


def get(url: str) -> dict:
    with urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=60) as response:
        return json.load(response)


def fetch(repo: Path, meta: Path) -> None:
    times: dict[str, dict[str, str]] = {"npm": {}, "crates": {}}
    resolved = lockfiles(repo)
    for name in sorted({name for name, _ in resolved["npm"]}):
        published = get(f"https://registry.npmjs.org/{urllib.parse.quote(name, safe='@')}")["time"]
        for other, version in resolved["npm"]:
            if other == name:
                times["npm"][f"{name}@{version}"] = published[version]
    for name, version in resolved["crates"]:
        times["crates"][f"{name}@{version}"] = get(f"https://crates.io/api/v1/crates/{name}/{version}")["version"]["created_at"]
    (meta / "published.json").write_text(json.dumps(times, indent=1, sort_keys=True) + "\n", encoding="utf-8")


def when(stamp: str) -> datetime:
    return datetime.fromisoformat(stamp.replace("Z", "+00:00"))


def check(repo: Path, meta: Path) -> int:
    pyproject = tomllib.loads((repo / "examples/integrations/python/pyproject.toml").read_text(encoding="utf-8"))
    cutoff = when(pyproject["tool"]["uv"]["exclude-newer"])
    recorded = json.loads((meta / "published.json").read_text(encoding="utf-8"))
    times = {"pypi": pypi_times(repo)}
    problems = []
    for ecosystem, pairs in lockfiles(repo).items():
        times[ecosystem] = {}
        for name, version in pairs:
            key = f"{name}@{version}"
            if key not in recorded[ecosystem]:
                problems.append(f"{ecosystem}: {key}: no publication time recorded; run run.sh fetch")
                continue
            times[ecosystem][key] = recorded[ecosystem][key]
    for ecosystem, entries in times.items():
        for key, stamp in sorted(entries.items()):
            if when(stamp) > cutoff:
                problems.append(f"{ecosystem}: {key}: published {stamp}, after the cutoff {cutoff:%Y-%m-%d}")
    if cutoff > datetime.now(UTC) - timedelta(days=7):
        problems.append(f"the cutoff {cutoff:%Y-%m-%d} is less than seven days ago")
    for problem in problems:
        print(problem, file=sys.stderr)
    counts = ", ".join(f"{len(entries)} {ecosystem}" for ecosystem, entries in times.items())
    print(f"package ages: {counts}; {'all' if not problems else 'not all'} published by {cutoff:%Y-%m-%d}")
    return 1 if problems else 0


if __name__ == "__main__":
    command, repo, meta = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    if command == "fetch":
        fetch(repo, meta)
    else:
        sys.exit(check(repo, meta))
