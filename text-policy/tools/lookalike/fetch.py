"""Fetch the pinned inputs of the lookalike measurements into a hash-keyed cache and verify them.

Run from the repository root:
    uv run --no-project python -I text-policy/tools/lookalike/fetch.py [--verify] [--cache DIR]

Each source in sources.toml is cached as DIR/<lowercase hex SHA-256>, by default
target/lookalike/sha256/. A file supplied there under its digest is used once it verifies.
--verify checks the cache without using the network.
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
        raise SystemExit(f"{path}: {got_size} bytes, SHA-256 {got_sha}; sources.toml pins "
                         f"{size} bytes, {sha}. Refusing to use or replace it.")
    return True


def download(cache, url, size, sha):
    """Stream url into a temporary cache file; return its path if the bytes match."""
    part = tempfile.NamedTemporaryFile(dir=cache, prefix=".fetch-", delete=False)
    digest = hashlib.sha256()
    got = 0
    try:
        request = urllib.request.Request(url, headers={"User-Agent": "integrity-lookalike-fetch"})
        with part, urllib.request.urlopen(request, timeout=60) as response:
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


def fetch(cache, source, verify_only):
    size, sha, urls = source["size"], source["sha256"], source["urls"]
    if not re.fullmatch("[0-9a-f]{64}", sha):
        raise SystemExit(f"{SOURCES}: {source['id']}: sha256 must be 64 lowercase hex digits")
    target = cache / sha
    if cached(target, size, sha):
        print(f"{source['id']}: verified, {size} bytes")
        return
    if verify_only:
        raise SystemExit(f"{source['id']}: missing from {cache}")
    for url in urls:
        if not url.startswith("https://"):
            raise SystemExit(f"{SOURCES}: refusing non-HTTPS URL {url}")
        part = download(cache, url, size, sha)
        if part is None:
            continue
        try:
            os.link(part, target)
        except FileExistsError:
            cached(target, size, sha)
        finally:
            os.unlink(part)
        print(f"{source['id']}: fetched from {url} and verified, {size} bytes")
        return
    raise SystemExit(f"{source['id']}: no location supplied {size} bytes with SHA-256 {sha}")


def main():
    parser = argparse.ArgumentParser(description="Fetch and verify the pinned lookalike inputs.")
    parser.add_argument("--verify", action="store_true", help="check the cache without using the network")
    parser.add_argument("--cache", type=Path, default=ROOT / "target/lookalike/sha256")
    args = parser.parse_args()
    with open(SOURCES, "rb") as file:
        sources = tomllib.load(file)["source"]
    args.cache.mkdir(parents=True, exist_ok=True)
    for source in sources:
        fetch(args.cache, source, args.verify)


if __name__ == "__main__":
    main()
