"""Check the writing-system packs against the CLDR 49 exemplars of the locales they serve.

Run from the repository root, offline, after text-policy/tools/lookalike/fetch.py has cached
the pinned CLDR 49 zip:
    uv run --offline --no-project python -I text-policy/tools/cldr/check.py [--write]

Each locale in common/main/ whose script (its script subtag, else likelySubtags.xml) is Latin,
Greek or Cyrillic is served by latin-text, greek-text or cyrillic-text; ja, ko, zh, zh_Hant,
yue and yue_Hans by east-asian-text. The check has two parts and fails on either:

1. exemplars.txt, the extract generate_policy.py builds the packs from, must equal the one
   regenerated from the zip. --write rewrites it.
2. Every main, punctuation and numbers exemplar and every latn number symbol of each locale,
   in NFC, NFD and upper case, is checked by the text-inspect built from this checkout with
   --policy prose --allow PACK. Each refusal must be one exclusions.toml explains, and each
   exclusion must still be refused.
"""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import re
import subprocess
import sys
import unicodedata
import xml.etree.ElementTree as ET
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE.parent / "lookalike"))
from lib import parse_unicodeset, pinned, source  # noqa: E402
sys.path.insert(0, str(HERE))
from data import EXTRACT, excluded, exclusions  # noqa: E402

INSPECTOR = ROOT / "target/release/text-inspect"
SCRATCH = ROOT / "target/cldr-check"

PACK_OF_SCRIPT = {"Latn": "latin-text", "Grek": "greek-text", "Cyrl": "cyrillic-text"}
EAST_ASIAN_LOCALES = ("ja", "ko", "yue", "yue_Hans", "zh", "zh_Hant")
EXEMPLAR_TYPES = ("main", "numbers", "punctuation")
# Ordinary text around a symbol, so a symbol is checked where a writer puts it.
CONTEXT = {"latin-text": ("a ", " b"), "greek-text": ("α ", " β"),
           "cyrillic-text": ("а ", " б"), "east-asian-text": ("中", "文")}


def hexes(text):
    return " ".join(f"U+{ord(c):04X}" for c in text)


def locale_packs(z):
    """{locale: pack} for every locale file of common/main/ that a pack serves."""
    likely = {}
    for entry in ET.fromstring(z.read("common/supplemental/likelySubtags.xml")).iter("likelySubtag"):
        likely[entry.get("from")] = entry.get("to").split("_")
    packs = {}
    for name in z.namelist():
        match = re.fullmatch(r"common/main/([^/]+)\.xml", name)
        if not match or match[1] == "root":
            continue
        locale = match[1]
        subtags = locale.split("_")
        script = next((s for s in subtags[1:] if len(s) == 4), None)
        if script is None:
            to = likely.get(subtags[0]) or likely.get(f"und_{subtags[0]}")
            script = to[1] if to and len(to) > 1 else None
        if locale in EAST_ASIAN_LOCALES:
            packs[locale] = "east-asian-text"
        elif script in PACK_OF_SCRIPT:
            packs[locale] = PACK_OF_SCRIPT[script]
    return packs


def extract(z):
    """{(pack, kind, item): set of locales}: kind is an exemplar type or symbol."""
    found = defaultdict(set)
    for locale, pack in sorted(locale_packs(z).items()):
        root = ET.fromstring(z.read(f"common/main/{locale}.xml"))
        for exemplars in root.iter("exemplarCharacters"):
            kind = exemplars.get("type") or "main"
            if kind in EXEMPLAR_TYPES and exemplars.text:
                for item in parse_unicodeset(exemplars.text):
                    found[pack, kind, item].add(locale)
        for symbols in root.iter("symbols"):
            if symbols.get("numberSystem", "latn") != "latn":
                continue
            for symbol in symbols:
                if symbol.tag != "alias" and symbol.text:
                    found[pack, "symbol", unicodedata.normalize("NFC", symbol.text)].add(locale)
    return found


def sort_key(entry):
    (pack, kind, item), _ = entry
    return pack, kind, [ord(c) for c in item]


def render(found):
    zip_source = pinned()["cldr-common-49"]
    lines = [
        "# CLDR 49 exemplars and latn number symbols of the locales each pack serves, the data",
        "# text-policy/tools/generate_policy.py builds the packs from. Written by",
        "# text-policy/tools/cldr/check.py --write from",
        f"# {zip_source['urls'][0]}",
        f"# SHA-256 {zip_source['sha256']}; do not edit by hand.",
        "# Columns: pack, kind (main, numbers, punctuation or symbol), the item's scalars,",
        "# how many locales list it and the first of them.",
    ]
    for (pack, kind, item), locales in sorted(found.items(), key=sort_key):
        if (pack, kind) == ("east-asian-text", "main"):
            continue  # The Han, kana and Hangul letters come from the UCD and Unihan.
        names = sorted(locales)
        shown = " ".join(names[:3]) + (" ..." if len(names) > 3 else "")
        lines.append(f"{pack}\t{kind}\t{hexes(item)}\t{len(names)}\t{shown}")
    return "\n".join(lines) + "\n"


def forms(item):
    """The spellings of item a writer's text can hold: NFC, NFD and their upper case."""
    out = {unicodedata.normalize("NFC", item), unicodedata.normalize("NFD", item)}
    for form in list(out):
        out.add(unicodedata.normalize("NFC", form.upper()))
        out.add(unicodedata.normalize("NFD", form.upper()))
    return sorted(out)


def refused(pack, texts):
    """The texts text-inspect refuses under prose with pack, in input order."""
    SCRATCH.mkdir(parents=True, exist_ok=True)
    for old in SCRATCH.glob("item-*"):
        old.unlink()
    paths = []
    for i, text in enumerate(texts):
        path = SCRATCH / f"item-{i:06d}"
        path.write_bytes(text.encode())
        paths.append(path)
    listing = SCRATCH / "list"
    listing.write_text("".join(f"{path}\n" for path in paths))
    result = subprocess.run(
        [INSPECTOR, "--policy", "prose", "--allow", pack, "--format", "jsonl",
         "--files-from", listing], capture_output=True, text=True)
    if result.returncode not in (0, 1):
        raise SystemExit(f"text-inspect exited {result.returncode}: {result.stderr}")
    out = []
    for line in result.stdout.splitlines():
        report = json.loads(line)
        if report["outcome"] == "refuse":
            out.append(texts[int(Path(report["path"]).name[5:])])
    for path in paths:
        path.unlink()
    listing.unlink()
    return out


def check_packs(found):
    entries = exclusions()
    by_pack = defaultdict(dict)
    for (pack, kind, item), locales in found.items():
        for form in forms(item):
            first = unicodedata.category(form[0])
            if first[0] in "LM" and kind != "symbol":
                text = form
            else:
                before, after = CONTEXT[pack]
                text = before + form + after
            by_pack[pack].setdefault(text, (kind, item, locales))
    failures = 0
    used = set()
    for pack, cases in sorted(by_pack.items()):
        texts = list(cases)
        refusals = refused(pack, texts)
        unexplained = []
        for text in refusals:
            kind, item, locales = cases[text]
            entry = excluded(entries, pack, item)
            if entry is None:
                unexplained.append((text, kind, item, locales))
            else:
                used.add(id(entry))
        explained = len(refusals) - len(unexplained)
        print(f"{pack}: {len(texts)} spellings checked, {len(refusals)} refused, "
              f"{explained} as exclusions.toml explains")
        for text, kind, item, locales in unexplained:
            failures += 1
            print(f"  refused: {hexes(text)} ({kind} {hexes(item)} of {' '.join(sorted(locales)[:5])})")
    for entry in entries:
        if id(entry) not in used:
            failures += 1
            print(f"exclusions.toml: {entry['pack']} {entry.get('item') or entry['first']} is no longer refused")
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--write", action="store_true", help="rewrite exemplars.txt from the zip")
    args = parser.parse_args()
    with zipfile.ZipFile(source("cldr-common-49")) as z:
        found = extract(z)
    text = render(found)
    if args.write:
        EXTRACT.write_text(text, encoding="utf-8")
        print(f"wrote {EXTRACT.relative_to(ROOT)}")
    failures = 0
    if EXTRACT.read_text(encoding="utf-8") != text:
        failures += 1
        print(f"{EXTRACT.relative_to(ROOT)} differs from the zip; rerun with --write and regenerate")
    # Build here rather than trust an existing binary: a stale one gives stale verdicts silently.
    subprocess.run(["cargo", "build", "--release", "--locked", "--offline", "-p", "text-policy",
                    "--bin", "text-inspect"], cwd=ROOT, check=True)
    failures += check_packs(found)
    if failures:
        raise SystemExit(f"{failures} unexplained difference(s)")
    print("every refusal is explained")


if __name__ == "__main__":
    main()
