"""Count, in all of FLORES-200 dev and devtest, how often the invisible-character contexts of
tests/fixtures/invisibles/audit-cases.txt occur. Offline; run from the repository root after
fetch.py has cached the pinned archive:

    uv run --offline --no-project python -I text-policy/tools/corpus/invisibles_incidence.py

It writes text-policy/tests/fixtures/invisibles/incidence.tsv, which the reference page's
generator (tests/generated_tables.rs) reads. Three kinds of rows, each with its denominator:

  variety   VARIETY  SENTENCES
            the sentences of one variety, dev and devtest together;
  feature   VARIETY  FEATURE  SENTENCES  OCCURRENCES
            the sentences of that variety in which text-inspect facts counts FEATURE, an
            exemption of invisibles or one of the rules in FEATURES, the exact implemented
            predicate over the original sentence;
  sequence  CASE  VARIETY  SENTENCES
            the sentences that contain the case's window: its invisible characters with the one
            character before and after them, exactly as the fixture spells them;
  scalar    U+XXXX  SENTENCES  OCCURRENCES
            the sentences containing each invisible character, over every variety.

Pass --archive PATH to read the archive from another place; it must have the pinned digest.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import tarfile
import tomllib
import unicodedata
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SOURCES = Path(__file__).resolve().with_name("sources.toml")
CASES = ROOT / "text-policy/tests/fixtures/invisibles/audit-cases.txt"
OUT = ROOT / "text-policy/tests/fixtures/invisibles/incidence.tsv"
WORK = ROOT / "target/corpus/invisibles"
INSPECT = ROOT / "target/release/text-inspect"
MEMBER = re.compile(r"\./flores200_dataset/(dev|devtest)/([a-z]{3}_[A-Z][a-z]{3})\.(dev|devtest)")
FEATURES = (
    "exempt/invisibles/",
    "rule/word-joiners",
    "rule/soft-hyphens",
    "rule/direction-marks",
    "rule/space-variants",
)
# Default ignorable code points that are not format characters (Cf).
IGNORABLE = {0x034F, 0x115F, 0x1160, 0x17B4, 0x17B5, 0x3164, 0xFFA0}


def invisible(scalar: int) -> bool:
    """A format character, a default ignorable, a selector or a space other than U+0020."""
    category = unicodedata.category(chr(scalar))
    return (
        category == "Cf"
        or scalar in IGNORABLE
        or 0x180B <= scalar <= 0x180F
        or 0xFE00 <= scalar <= 0xFE0F
        or 0xE0100 <= scalar <= 0xE01EF
        or (category == "Zs" and scalar != 0x20)
    )


def windows() -> dict[str, str]:
    """Each case's window: from the character before its first invisible character to the one
    after its last. Cases without one are left out."""
    out = {}
    for line in CASES.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        cols = line.split("|")
        scalars = [int(hex_, 16) for hex_ in cols[6].split()]
        marked = [at for at, scalar in enumerate(scalars) if invisible(scalar)]
        if not marked:
            continue
        start, end = max(0, marked[0] - 1), min(len(scalars), marked[-1] + 2)
        out[cols[0]] = "".join(map(chr, scalars[start:end]))
    return out


def sentences(archive: Path):
    """(variety, id, text) for every sentence of every dev and devtest member."""
    with tarfile.open(archive, "r:gz") as tar:
        for info in tar:
            match = MEMBER.fullmatch(info.name)
            if not match or not info.isreg():
                continue
            split, variety = match.group(1), match.group(2)
            data = tar.extractfile(info).read()
            if b"\r" in data or not data.endswith(b"\n"):
                raise SystemExit(f"{info.name}: expected LF-terminated lines")
            for number, line in enumerate(data[:-1].split(b"\n"), 1):
                yield variety, f"{variety}:{split}:{number}", line.decode("utf-8", errors="strict")


def main() -> None:
    source = tomllib.loads(SOURCES.read_text(encoding="utf-8"))["source"]
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--archive", type=Path, default=ROOT / "target/corpus/sha256" / source["sha256"])
    args = parser.parse_args()
    digest = hashlib.sha256(args.archive.read_bytes()).hexdigest()
    if digest != source["sha256"]:
        raise SystemExit(f"{args.archive}: SHA-256 {digest}; sources.toml pins {source['sha256']}")

    cases = windows()
    per_variety = Counter()
    sequence = defaultdict(Counter)
    scalar_sentences, scalar_occurrences = Counter(), Counter()
    WORK.mkdir(parents=True, exist_ok=True)
    samples = WORK / "flores200-all.jsonl"
    with open(samples, "w", encoding="utf-8") as out:
        for variety, sid, text in sentences(args.archive):
            per_variety[variety] += 1
            for case, window in cases.items():
                if window in text:
                    sequence[case][variety] += 1
            seen = set()
            for char in text:
                if invisible(ord(char)):
                    scalar_occurrences[ord(char)] += 1
                    seen.add(ord(char))
            for scalar in seen:
                scalar_sentences[scalar] += 1
            out.write(json.dumps({"id": sid, "text": text, "variety": variety}, ensure_ascii=True) + "\n")
    if sum(per_variety.values()) != 409_836:
        raise SystemExit(f"read {sum(per_variety.values())} sentences; FLORES-200 dev and devtest have 409,836")

    # Build here rather than trust an existing binary: a stale one gives stale counts silently.
    subprocess.run(["cargo", "build", "--release", "--locked", "--offline", "-p", "text-policy",
                    "--bin", "text-inspect"], cwd=ROOT, check=True)
    summary = json.loads(subprocess.run(
        [str(INSPECT), "facts", "--samples", str(samples), "--by", "variety", "--spans", "0", "--witnesses", "0"],
        check=True, capture_output=True,
    ).stdout)
    rows = [f"# FLORES-200 dev and devtest, archive SHA-256 {source['sha256']}; facts under {summary['edition']}."]
    rows += [f"variety\t{variety}\t{count}" for variety, count in sorted(per_variety.items())]
    for stratum in summary["strata"]:
        if int(stratum["completed"]) != per_variety[stratum["stratum"]]:
            raise SystemExit(f"{stratum['stratum']}: facts completed {stratum['completed']} sentences")
        for feature in stratum["features"]:
            if feature["id"].startswith(FEATURES):
                rows.append(f"feature\t{stratum['stratum']}\t{feature['id']}\t{feature['samples']}\t{feature['occurrences']}")
    for case in sorted(sequence):
        rows += [f"sequence\t{case}\t{variety}\t{count}" for variety, count in sorted(sequence[case].items())]
    rows += [
        f"scalar\tU+{scalar:04X}\t{scalar_sentences[scalar]}\t{scalar_occurrences[scalar]}"
        for scalar in sorted(scalar_sentences)
    ]
    OUT.write_text("\n".join(rows) + "\n", encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)}: {len(rows) - 1} rows")


if __name__ == "__main__":
    main()
