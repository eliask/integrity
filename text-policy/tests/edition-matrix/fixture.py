"""Derive the test-only second edition from edition 1's inputs and a small declared delta.

Usage: fixture.py OUT_DIR

The fixture edition exists to test what happens when an edition is added, combined with
another or half installed. It does not stand for a Unicode release: it is edition 1's data with
the four changes below, under an ID whose revision is far beyond any real one, so it can never
collide with a released edition ID. Only builds that pass `--cfg edition_fixture` (or
`--cfg edition_fixture_unicode_only`) with `EDITION_FIXTURE_DIR=OUT_DIR` compile it, which is
how run.py builds the edition matrix; no Cargo feature installs it.

The script copies edition 1's input directory, applies the delta (each edit must match exactly
once), rewrites the edition's checksums, and runs the real generators into OUT_DIR:

  OUT_DIR/ucd/                                  the fixture's inputs
  OUT_DIR/bounded-unicode/generated_*.rs        bounded-unicode's tables for the fixture
  OUT_DIR/text-policy/generated_properties.rs   text-policy's tables for the fixture
  OUT_DIR/mismatch/...                          the same, except that text-policy's tables come
                                                from a manifest with one algorithm revision
                                                changed: the inconsistent installation

The fixture shares edition 1's normalization tables, so the script also checks that the
normalization generator writes the committed tables from the fixture's inputs. A file whose
bytes are unchanged is not rewritten, so Cargo does not rebuild the crates that include it.
"""

from __future__ import annotations

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EDITION_1 = ROOT / "bounded-unicode/tools/ucd-18.0.0"
FIXTURE_ID = "u18.0.0-e18.0-cldr49-r99"

# The declared delta: (file, text that must occur exactly once, replacement). Each witness is
# one of the differences the edition matrix checks.
DELTA = (
    # U+0430 CYRILLIC SMALL LETTER A gains Latin in Script_Extensions: mixed-script-words@1
    # no longer finds a Latin word with it mixed, and its script value becomes Cyrillic+Latin.
    (
        "ScriptExtensions.txt",
        "0309          ; Latn Tfng                      # Mn      COMBINING HOOK ABOVE\n",
        "0309          ; Latn Tfng                      # Mn      COMBINING HOOK ABOVE\n"
        "0430          ; Cyrl Latn                      # Ll      CYRILLIC SMALL LETTER A\n",
    ),
    # Unassigned U+A7DE becomes a Latin lowercase letter: unassigned@1 stops matching it, the
    # latin-text@1 pack admits it, and it gets a name, a category and a script.
    (
        "UnicodeData.txt",
        "A7DD;LATIN CAPITAL LETTER CLOSED OMEGA;Lu;0;L;;;;;N;;;;0277;\n",
        "A7DD;LATIN CAPITAL LETTER CLOSED OMEGA;Lu;0;L;;;;;N;;;;0277;\n"
        "A7DE;LATIN SMALL LETTER FIXTURE E;Ll;0;L;;;;;N;;;;;\n",
    ),
    (
        "Scripts.txt",
        "A790..A7DD    ; Latin # L&  [78] LATIN CAPITAL LETTER N WITH DESCENDER..LATIN CAPITAL LETTER CLOSED OMEGA\n",
        "A790..A7DD    ; Latin # L&  [78] LATIN CAPITAL LETTER N WITH DESCENDER..LATIN CAPITAL LETTER CLOSED OMEGA\n"
        "A7DE          ; Latin # Ll       LATIN SMALL LETTER FIXTURE E\n",
    ),
    # Subdivision fi99 becomes valid, so its flag tag sequence is an RGI emoji flag rather than
    # stray tag characters.
    ("subdivision.xml", "\t\t\tfi02~9 fi10~9\n", "\t\t\tfi02~9 fi10~9 fi99\n"),
    (
        "emoji-sequences.txt",
        "1F3F4 E0067 E0062 E0077 E006C E0073 E007F; RGI_Emoji_Tag_Sequence; flag: Wales                                # E5.0   [1] (🏴󠁧󠁢󠁷󠁬󠁳󠁿)\n",
        "1F3F4 E0067 E0062 E0077 E006C E0073 E007F; RGI_Emoji_Tag_Sequence; flag: Wales                                # E5.0   [1] (🏴󠁧󠁢󠁷󠁬󠁳󠁿)\n"
        "1F3F4 E0066 E0069 E0039 E0039 E007F; RGI_Emoji_Tag_Sequence; flag: Fixture                                    # E18.0  [1] (🏴)\n",
    ),
    # U+180E MONGOLIAN VOWEL SEPARATOR gains White_Space (Unicode 6.3 removed it): the scalar
    # table reports it as white space and the whitespace rules match it.
    (
        "PropList.txt",
        "1680          ; White_Space # Zs       OGHAM SPACE MARK\n",
        "1680          ; White_Space # Zs       OGHAM SPACE MARK\n"
        "180E          ; White_Space # Cf       MONGOLIAN VOWEL SEPARATOR\n",
    ),
)

# The generators check each edition's data against these counts; the delta changes them.
CHECKS = {
    "flag_tag_ids": 5685,  # fi99
    "latin_clean_singletons": 1403,  # U+A7DE
    "word_script_states": 15,  # Cyrillic+Latin
}


def replace_once(path: Path, old: str, new: str) -> None:
    text = path.read_text(encoding="utf-8")
    if text.count(old) != 1:
        raise SystemExit(f"{path.name}: expected exactly one {old!r}, found {text.count(old)}")
    path.write_text(text.replace(old, new), encoding="utf-8", newline="")


def write_inputs(ucd: Path, algorithms_change: bool = False) -> None:
    shutil.copytree(EDITION_1, ucd)
    for name, old, new in DELTA:
        replace_once(ucd / name, old, new)
    edition = json.loads((ucd / "edition.json").read_text(encoding="utf-8"))
    edition["id"] = FIXTURE_ID
    for key, value in CHECKS.items():
        if key not in edition["checks"]:
            raise SystemExit(f"edition.json has no check {key}")
        edition["checks"][key] = value
    if algorithms_change:
        edition["algorithms"]["grapheme"]["revision"] += 1
    (ucd / "edition.json").write_text(json.dumps(edition, indent=2) + "\n", encoding="utf-8")
    # The manifests list the same files, with new digests for the edited ones.
    sums = []
    for line in (ucd / "SHA256SUMS").read_text(encoding="ascii").splitlines():
        name = line.split("  ", 1)[1]
        sums.append(f"{hashlib.sha256((ucd / name).read_bytes()).hexdigest()}  {name}\n")
    (ucd / "SHA256SUMS").write_text("".join(sums), encoding="ascii")
    digest = hashlib.sha256((ucd / "SHA256SUMS").read_bytes()).hexdigest()
    (ucd / "SHA256SUMS.sha256").write_text(f"{digest}  SHA256SUMS\n", encoding="ascii")


def python(*args: Path | str, stdout=None) -> None:
    subprocess.run(
        ["uv", "run", "--offline", "--no-project", "python", "-I", *map(str, args)],
        check=True,
        stdout=stdout,
    )


def generate_unicode(ucd: Path, out: Path) -> None:
    out.mkdir(parents=True)
    python(
        ROOT / "bounded-unicode/tools/generate_properties.py",
        ucd,
        out / "generated_properties.rs",
        out / "generated_scalar_names.rs",
        out / "generated_anatomy.rs",
    )


def generate_policy(ucd: Path, out: Path, scratch: Path) -> None:
    out.mkdir(parents=True)
    python(
        ROOT / "text-policy/tools/generate_policy.py",
        ucd,
        out / "generated_properties.rs",
        # The fixture edition never runs nfkc or fold-width, so its transform tables stay in
        # scratch, outside OUT_DIR.
        scratch / "transform_tables.rs",
        stdout=subprocess.DEVNULL,
    )


def check_shared_normalization(ucd: Path, scratch: Path) -> None:
    generator = scratch / "normalization"
    subprocess.run(
        [
            "rustc", "--edition=2024", "-O", "-D", "warnings",
            str(ROOT / "bounded-unicode/src/normalization/generate.rs"), "-o", str(generator),
        ],
        check=True,
    )
    subprocess.run([str(generator), str(ucd), str(scratch / "normalization-out")], check=True)
    for name in ("combining_class.rs", "decomposition.rs", "composition.rs"):
        committed = ROOT / "bounded-unicode/src/normalization" / name
        if (scratch / "normalization-out" / name).read_bytes() != committed.read_bytes():
            raise SystemExit(f"the fixture's {name} differs from edition 1's, which it shares")


def sync(src: Path, dst: Path) -> None:
    """Make `dst` hold exactly `src`'s files, rewriting only files whose bytes differ."""
    wanted = {path.relative_to(src) for path in src.rglob("*") if path.is_file()}
    if dst.exists():
        for path in sorted(dst.rglob("*"), reverse=True):
            rel = path.relative_to(dst)
            if path.is_file() and rel not in wanted:
                path.unlink()
            elif path.is_dir() and not any(path.iterdir()):
                path.rmdir()
    for rel in sorted(wanted):
        target = dst / rel
        data = (src / rel).read_bytes()
        if target.is_file() and target.read_bytes() == data:
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    out = Path(sys.argv[1]).resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        stage = Path(temp) / "stage"
        write_inputs(stage / "ucd")
        generate_unicode(stage / "ucd", stage / "bounded-unicode")
        generate_policy(stage / "ucd", stage / "text-policy", Path(temp))
        check_shared_normalization(stage / "ucd", Path(temp))

        mismatch_inputs = Path(temp) / "mismatch-ucd"
        write_inputs(mismatch_inputs, algorithms_change=True)
        shutil.copytree(stage / "bounded-unicode", stage / "mismatch/bounded-unicode")
        generate_policy(mismatch_inputs, stage / "mismatch/text-policy", Path(temp))
        sync(stage, out)
    print(f"fixture edition {FIXTURE_ID} in {out}")


if __name__ == "__main__":
    main()
