"""Fetch the pinned corpus archive into the hash-keyed cache and verify it.

Run from the repository root:
    uv run --no-project python -I text-policy/tools/corpus/fetch.py [--verify]

The cache holds the archive as target/corpus/sha256/<lowercase hex SHA-256>.
A file supplied there under its digest is used once it verifies. --verify
checks the cache without using the network.
"""

import argparse
import hashlib
import http.client
import os
from pathlib import Path
import re
import sys
import tempfile
import tomllib
import urllib.request

ROOT = Path(__file__).resolve().parents[3]
SOURCES = Path(__file__).resolve().with_name("sources.toml")
CACHE = ROOT / "target/corpus/sha256"
CHUNK = 1 << 20


def file_digest(path):
    digest = hashlib.sha256()
    size = 0
    with open(path, "rb") as file:
        while chunk := file.read(CHUNK):
            digest.update(chunk)
            size += len(chunk)
    return size, digest.hexdigest()


def cached(path, size, sha):
    """Return whether the cache holds the pinned bytes; exit if it holds others."""
    if not path.exists():
        return False
    got_size, got_sha = file_digest(path)
    if (got_size, got_sha) != (size, sha):
        raise SystemExit(
            f"{path}: {got_size} bytes, SHA-256 {got_sha}; sources.toml pins {size} bytes. "
            "Refusing to use or replace it."
        )
    return True


def download(url, size, sha):
    """Stream url into a temporary cache file; return its path if the bytes match."""
    part = tempfile.NamedTemporaryFile(dir=CACHE, prefix=".fetch-", delete=False)
    digest = hashlib.sha256()
    got = 0
    try:
        with part, urllib.request.urlopen(url, timeout=60) as response:
            while chunk := response.read(CHUNK):
                got += len(chunk)
                if got > size:
                    raise ValueError(f"more than the pinned {size} bytes")
                digest.update(chunk)
                part.write(chunk)
        if (got, digest.hexdigest()) != (size, sha):
            raise ValueError(f"got {got} bytes, SHA-256 {digest.hexdigest()}")
    except (OSError, ValueError, http.client.HTTPException) as error:
        os.unlink(part.name)
        print(f"{url}: {error}", file=sys.stderr)
        return None
    return part.name


def main():
    parser = argparse.ArgumentParser(description="Fetch and verify the pinned corpus archive.")
    parser.add_argument("--verify", action="store_true", help="check the cache without using the network")
    args = parser.parse_args()

    with open(SOURCES, "rb") as file:
        source = tomllib.load(file)["source"]
    size, sha, urls = source["size"], source["sha256"], source["urls"]
    if not re.fullmatch("[0-9a-f]{64}", sha):
        raise SystemExit(f"{SOURCES}: sha256 must be 64 lowercase hex digits")
    for url in urls:
        if not url.startswith("https://"):
            raise SystemExit(f"{SOURCES}: refusing non-HTTPS URL {url}")
    target = CACHE / sha
    shown = target.relative_to(ROOT)

    if cached(target, size, sha):
        print(f"{shown}: verified, {size} bytes")
        return
    if args.verify:
        raise SystemExit(f"{shown}: missing")

    CACHE.mkdir(parents=True, exist_ok=True)
    for url in urls:
        part = download(url, size, sha)
        if part is None:
            continue
        try:
            os.link(part, target)
        except FileExistsError:
            # Supplied while downloading: keep it only if it verifies.
            cached(target, size, sha)
        finally:
            os.unlink(part)
        print(f"{shown}: fetched from {url} and verified, {size} bytes")
        return
    raise SystemExit(f"no location supplied {size} bytes with SHA-256 {sha}")


if __name__ == "__main__":
    main()
