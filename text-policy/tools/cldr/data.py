"""The checked-in CLDR extract and its exclusions, as generate_policy.py and check.py read them."""

from pathlib import Path
import tomllib

HERE = Path(__file__).resolve().parent
EXTRACT = HERE / "exemplars.txt"
EXCLUSIONS = HERE / "exclusions.toml"


def unhex(field):
    return "".join(chr(int(token[2:], 16)) for token in field.split())


def items(path=EXTRACT):
    """[(pack, kind, item)] in file order."""
    out = []
    with open(path, encoding="utf-8") as file:
        for line in file:
            if line.startswith("#"):
                continue
            pack, kind, scalars, _count, _locales = line.rstrip("\n").split("\t")
            out.append((pack, kind, unhex(scalars)))
    return out


def exclusions(path=EXCLUSIONS):
    """The [[exclude]] entries: pack, reason, and item (scalars) or first and last."""
    with open(path, "rb") as file:
        entries = tomllib.load(file)["exclude"]
    for entry in entries:
        assert entry.get("reason") and entry.get("pack"), entry
        assert ("item" in entry) != ("first" in entry and "last" in entry), entry
    return entries


def excluded(entries, pack, item):
    """The exclusion that covers item in pack, or None: the same scalars, or one scalar in a
    first..last range."""
    for entry in entries:
        if entry["pack"] != pack:
            continue
        if "item" in entry and unhex(entry["item"]) == item:
            return entry
        if "first" in entry and len(item) == 1 and \
                int(entry["first"][2:], 16) <= ord(item) <= int(entry["last"][2:], 16):
            return entry
    return None
