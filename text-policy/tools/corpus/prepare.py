"""Frame the pinned FLORES-200 dev members as one JSON record per sentence.

Offline. Reads the archive from the hash-keyed cache that fetch.py fills, checks
every pinned digest, and writes
target/corpus/flores200/prepared/multilingual-1.jsonl with its manifest.
Run from the repository root:
    uv run --offline --no-project python -I text-policy/tools/corpus/prepare.py

The text of each line is kept exactly: only the "\\n" terminator is removed. The
script decodes UTF-8 strictly and otherwise does no Unicode processing.
"""

import hashlib
import json
import os
from pathlib import Path
import re
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[3]
SOURCES = Path(__file__).resolve().with_name("sources.toml")
CACHE = ROOT / "target/corpus/sha256"
PREPARED_DIR = ROOT / "target/corpus/flores200/prepared"
STREAM = "multilingual-1.jsonl"
MANIFEST = "multilingual-1.manifest.json"
FRAMING = "flores200-sentence-1"
CHUNK = 1 << 20


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def verify_archive(path, source):
    if not path.exists():
        raise SystemExit(f"{path} is missing; run fetch.py first")
    digest = hashlib.sha256()
    size = 0
    with open(path, "rb") as file:
        while chunk := file.read(CHUNK):
            digest.update(chunk)
            size += len(chunk)
    if (size, digest.hexdigest()) != (source["size"], source["sha256"]):
        raise SystemExit(
            f"{path}: {size} bytes, SHA-256 {digest.hexdigest()}; sources.toml pins "
            f"{source['size']} bytes, SHA-256 {source['sha256']}"
        )


def read_members(path, members):
    """Return the bytes of each pinned member, read by exact name without extraction."""
    wanted = {member["path"]: member for member in members}
    found = {}
    with tarfile.open(path, "r:gz") as archive:
        for info in archive:
            member = wanted.get(info.name)
            if member is None:
                continue
            if info.name in found:
                raise SystemExit(f"{path}: {info.name} occurs more than once")
            if not info.isreg():
                raise SystemExit(f"{path}: {info.name} is not a regular file")
            data = archive.extractfile(info).read()
            if (len(data), sha256(data)) != (member["size"], member["sha256"]):
                raise SystemExit(
                    f"{info.name}: {len(data)} bytes, SHA-256 {sha256(data)}; sources.toml "
                    f"pins {member['size']} bytes, SHA-256 {member['sha256']}"
                )
            found[info.name] = data
    missing = [name for name in wanted if name not in found]
    if missing:
        raise SystemExit(f"{path}: missing {', '.join(missing)}")
    return found


def lines(name, data, expected):
    """Split on "\\n" only, refusing a carriage return or a missing final terminator."""
    carriage_returns = data.count(b"\r")
    if carriage_returns:
        raise SystemExit(f"{name}: {carriage_returns} carriage returns; expected none")
    if not data.endswith(b"\n"):
        raise SystemExit(f"{name}: last line has no \\n terminator")
    raw = data[:-1].split(b"\n")
    if len(raw) != expected:
        raise SystemExit(f"{name}: {len(raw)} lines; sources.toml pins {expected}")
    texts = []
    for number, line in enumerate(raw, 1):
        try:
            texts.append(line.decode("utf-8", errors="strict"))
        except UnicodeDecodeError as error:
            raise SystemExit(f"{name}: line {number} is not UTF-8 at byte {error.start}")
    return texts


def main():
    sources_bytes = SOURCES.read_bytes()
    sources = tomllib.loads(sources_bytes.decode("utf-8"))
    source = sources["source"]
    if not re.fullmatch("[0-9a-f]{64}", source["sha256"]):
        raise SystemExit("sources.toml: sha256 must be 64 lowercase hex digits")
    archive = CACHE / source["sha256"]
    verify_archive(archive, source)

    members = sources["member"]
    for member in members:
        variety = member["variety"]
        if not re.fullmatch("[a-z]{3}_[A-Z][a-z]{3}", variety):
            raise SystemExit(f"sources.toml: unexpected variety code {variety!r}")
        if member["path"] != f"./flores200_dataset/dev/{variety}.dev":
            raise SystemExit(f"sources.toml: {variety} is not paired with its dev file")
        if member["lines"] > 9999:
            raise SystemExit(f"sources.toml: {variety} has more lines than NNNN can number")
    data = read_members(archive, members)

    stream = bytearray()
    counts = []
    for member in members:
        variety = member["variety"]
        language, script = variety.split("_")
        texts = lines(member["path"], data[member["path"]], member["lines"])
        for number, text in enumerate(texts, 1):
            record = {
                "id": f"flores200/dev/{variety}/{number:04d}",
                "source": source["id"],
                "source_record": str(number),
                "group": f"flores200/dev/{number:04d}",
                "variety": variety,
                "language": language,
                "declared_script": script,
                "use": "prose",
                "frame": "sentence",
                "split": "measurement",
                "text": text,
            }
            line = json.dumps(record, ensure_ascii=True, sort_keys=True, separators=(",", ":"))
            stream += line.encode("ascii") + b"\n"
        counts.append({"variety": variety, "records": len(texts)})

    manifest = {
        "source": source["id"],
        "archive_sha256": source["sha256"],
        "sources_toml_sha256": sha256(sources_bytes),
        "prepare_sha256": sha256(Path(__file__).read_bytes()),
        "framing": FRAMING,
        "records": counts,
        "records_total": sum(count["records"] for count in counts),
        "prepared": {"file": STREAM, "sha256": sha256(stream), "bytes": len(stream)},
    }
    manifest_bytes = (json.dumps(manifest, ensure_ascii=True, sort_keys=True, indent=2) + "\n").encode("ascii")

    PREPARED_DIR.mkdir(parents=True, exist_ok=True)
    for name, content in ((STREAM, stream), (MANIFEST, manifest_bytes)):
        partial = PREPARED_DIR / f".{name}.part"
        partial.write_bytes(content)
        os.replace(partial, PREPARED_DIR / name)

    for count in counts:
        print(f"{count['variety']}: {count['records']} records")
    print(f"{(PREPARED_DIR / STREAM).relative_to(ROOT)}: {manifest['records_total']} records, "
          f"{len(stream)} bytes, SHA-256 {manifest['prepared']['sha256']}")


if __name__ == "__main__":
    main()
