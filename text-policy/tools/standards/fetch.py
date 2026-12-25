"""Fetch and verify pinned UCD 18.0.0 and UTS #39 18.0.0 files for the standards evaluators.

Run from the repository root:
    uv run --offline --no-project python -I text-policy/tools/standards/fetch.py
"""

import hashlib
from pathlib import Path
import tomllib
import urllib.request

ROOT = Path(__file__).resolve().parents[3]
SOURCES = Path(__file__).resolve().with_name("sources.toml")
CACHE = ROOT / "target/standards/sha256"


def verify(path: Path, entry: dict) -> bool:
    if not path.exists():
        return False
    data = path.read_bytes()
    return len(data) == entry["size"] and hashlib.sha256(data).hexdigest() == entry["sha256"]


def main() -> None:
    CACHE.mkdir(parents=True, exist_ok=True)
    entries = tomllib.loads(SOURCES.read_text(encoding="utf-8"))["source"]
    for entry in entries:
        dest = CACHE / entry["file"]
        if verify(dest, entry):
            print(f"ok (cached): {entry['file']}")
            continue
        url = entry["urls"][0]
        print(f"fetching {url} -> {dest}")
        urllib.request.urlretrieve(url, dest)
        if not verify(dest, entry):
            raise SystemExit(
                f"{dest}: SHA-256 or size mismatch for {entry['id']}"
            )
        print(f"ok (fetched): {entry['file']}")


if __name__ == "__main__":
    main()
