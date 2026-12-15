"""Extract the pinned Unihan properties used by text-policy into Unihan_Selected.txt.

Reads either an extracted Unihan directory containing Unihan_DictionaryLikeData.txt
and Unihan_OtherMappings.txt or the upstream Unicode 18.0.0 Unihan.zip archive,
verifies their pinned SHA-256 digests, and deterministically writes the sorted
kUnihanCore2020 and kJIS0213 entries with provenance metadata.
"""

import argparse
import hashlib
from pathlib import Path
import zipfile


UNICODE_VERSION = "18.0.0"
UNIHAN_ZIP_SHA256 = "4c93ea9c1f636451729a840978f1667a53886af37ba854fdcce109721c63d43e"
SOURCE_FILES = (
    (
        "Unihan_DictionaryLikeData.txt",
        "cce221e3d4719c9fa7f0068d2a86bd0d8f3bf5725a21a77d00fc4f784d5520ed",
        "kUnihanCore2020",
    ),
    (
        "Unihan_OtherMappings.txt",
        "fc7bbb8f923fa1e922a4d421aa15387d1c68250cc5e7619bdf81f575ab38472b",
        "kJIS0213",
    ),
)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def load_source_texts(source: Path) -> dict[str, str]:
    texts: dict[str, str] = {}
    if source.is_file() and source.suffix == ".zip":
        archive_bytes = source.read_bytes()
        actual_zip = sha256_bytes(archive_bytes)
        if actual_zip != UNIHAN_ZIP_SHA256:
            raise ValueError(
                f"{source}: SHA-256 mismatch: expected {UNIHAN_ZIP_SHA256}, got {actual_zip}"
            )
        with zipfile.ZipFile(source) as zf:
            for filename, expected_sha, _ in SOURCE_FILES:
                raw = zf.read(filename)
                actual = sha256_bytes(raw)
                if actual != expected_sha:
                    raise ValueError(
                        f"{filename} inside {source}: SHA-256 mismatch: "
                        f"expected {expected_sha}, got {actual}"
                    )
                texts[filename] = raw.decode("utf-8")
        return texts

    if not source.is_dir():
        raise ValueError(f"source must be a directory or Unihan.zip archive: {source}")
    for filename, expected_sha, _ in SOURCE_FILES:
        raw = (source / filename).read_bytes()
        actual = sha256_bytes(raw)
        if actual != expected_sha:
            raise ValueError(
                f"{source / filename}: SHA-256 mismatch: "
                f"expected {expected_sha}, got {actual}"
            )
        texts[filename] = raw.decode("utf-8")
    return texts


def extract_records(texts: dict[str, str]) -> list[tuple[int, str, str]]:
    records: list[tuple[int, str, str]] = []
    for filename, _, wanted_prop in SOURCE_FILES:
        for line in texts[filename].splitlines():
            if not line.startswith("U+"):
                continue
            parts = line.split("\t")
            if len(parts) != 3:
                raise ValueError(f"{filename}: unexpected Unihan row format: {line!r}")
            code_point, prop, value = parts
            if prop == wanted_prop:
                records.append((int(code_point[2:], 16), prop, value))
    records.sort(key=lambda item: (item[0], item[1], item[2]))
    return records


def format_output(records: list[tuple[int, str, str]]) -> str:
    header = [
        "# Unihan_Selected.txt",
        f"# Unicode Version {UNICODE_VERSION}",
        "# Unicode Character Database (Unihan) compact extract for text-policy",
        "# Terms of use and license: UNICODE-LICENSE.txt (https://www.unicode.org/terms_of_use.html)",
        f"# Upstream archive: Unihan.zip (SHA-256: {UNIHAN_ZIP_SHA256})",
        *(
            f"# Source file: {filename} (SHA-256: {expected_sha}, field: {prop})"
            for filename, expected_sha, prop in SOURCE_FILES
        ),
        "#",
    ]
    lines = [*header, *(f"U+{cp:04X}\t{prop}\t{value}" for cp, prop, value in records)]
    return "\n".join(lines) + "\n"


def main() -> None:
    default_ucd = Path(__file__).resolve().parent / f"ucd-{UNICODE_VERSION}"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "source",
        nargs="?",
        type=Path,
        default=default_ucd,
        help="Directory containing raw Unihan_*.txt files or path to Unihan.zip",
    )
    parser.add_argument(
        "output",
        nargs="?",
        type=Path,
        default=default_ucd / "Unihan_Selected.txt",
        help="Output path for Unihan_Selected.txt",
    )
    args = parser.parse_args()
    texts = load_source_texts(args.source)
    records = extract_records(texts)
    args.output.write_bytes(format_output(records).encode("utf-8"))


if __name__ == "__main__":
    main()
