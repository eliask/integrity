"""Fetch the pinned fonts of the rendering measurements and lay them out for render.mjs.

Run from the repository root on a connected machine:
    uv run --no-project python -I text-policy/tools/residual/prepare.py [--seed DIR]

Each download in fonts.toml is cached as target/residual/sha256/<sha256> and verified; fonts
inside an archive are extracted and verified against their own digest. The fonts end up in
target/residual/fonts/ as <id>.<ttf|otf>, with fonts.json naming each file and digest.
--seed DIR first copies into the cache any file of DIR whose digest a pin names, so a local copy
can stand in for the download; it is used only once it verifies.
"""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import sys
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "text-policy/tools/lookalike"))
import fetch  # noqa: E402  (the lookalike measurements' verified fetcher)

PINS = Path(__file__).resolve().with_name("fonts.toml")
CACHE = ROOT / "target/residual/sha256"
FONTS = ROOT / "target/residual/fonts"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def seed(directory, wanted):
    for path in sorted(Path(directory).rglob("*")):
        if not path.is_file():
            continue
        size, sha = fetch.file_digest(path)
        if wanted.get(sha) == size and not (CACHE / sha).exists():
            shutil.copyfile(path, CACHE / sha)
            print(f"seeded {sha[:12]} from {path.name}")


def main():
    parser = argparse.ArgumentParser(description="Fetch and lay out the pinned fonts.")
    parser.add_argument("--seed", type=Path, help="a directory of local copies to try first")
    args = parser.parse_args()
    with open(PINS, "rb") as file:
        pins = tomllib.load(file)
    archives = {a["id"]: a for a in pins.get("archive", [])}
    downloads = list(archives.values()) + [f for f in pins["font"] if "urls" in f]
    CACHE.mkdir(parents=True, exist_ok=True)
    FONTS.mkdir(parents=True, exist_ok=True)
    if args.seed:
        seed(args.seed, {d["sha256"]: d["size"] for d in downloads})
    for d in downloads:
        fetch.fetch(CACHE, d, False)
    index = {}
    for font in pins["font"]:
        if "archive" in font:
            with tarfile.open(CACHE / archives[font["archive"]]["sha256"]) as tar:
                data = tar.extractfile(font["member"]).read()
            name = Path(font["member"]).name
        else:
            data = (CACHE / font["sha256"]).read_bytes()
            name = font["urls"][0].rsplit("/", 1)[1]
        if (len(data), digest(data)) != (font["size"], font["sha256"]):
            raise SystemExit(f"{font['id']}: {len(data)} bytes, SHA-256 {digest(data)}; fonts.toml "
                             f"pins {font['size']} bytes, {font['sha256']}")
        file = f"{font['id']}{Path(name).suffix.lower()}"
        (FONTS / file).write_bytes(data)
        index[font["id"]] = {"file": file, "sha256": font["sha256"]}
    (FONTS / "fonts.json").write_text(json.dumps({"fonts": index, **pins["configurations"]}, indent=1) + "\n")
    print(f"{len(index)} fonts in {FONTS.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
