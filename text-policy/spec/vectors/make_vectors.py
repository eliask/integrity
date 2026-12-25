"""Generate the edition manifest and policy string vectors using only the Python standard library.

This is an independent writer: it spells pinned policy strings from their semantic components and
expands short forms with its own copy of the preset rule maps, without reading any Rust.
"""

import argparse
import hashlib
import json
import re
from pathlib import Path


HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
EDITION_ID = "u18.0.0-e18.0-cldr49-r1"
MAX_INTEGER = (1 << 53) - 1
EDITION_DOMAIN = b"text-policy-edition-manifest-v1\0"
ESCAPES = {
    '"': r'\"',
    "\\": r"\\",
    "\b": r"\b",
    "\t": r"\t",
    "\n": r"\n",
    "\f": r"\f",
    "\r": r"\r",
}


def quote(value):
    parts = ['"']
    for scalar in value:
        code = ord(scalar)
        if 0xD800 <= code <= 0xDFFF:
            raise ValueError("JCS strings must contain Unicode scalar values")
        if scalar in ESCAPES:
            parts.append(ESCAPES[scalar])
        elif code < 0x20:
            parts.append(f"\\u{code:04x}")
        else:
            parts.append(scalar)
    parts.append('"')
    return "".join(parts)


def jcs(value):
    """Return canonical JSON text for the integer-only subset the manifest uses."""
    if value is None:
        return "null"
    if type(value) is bool:
        return "true" if value else "false"
    if type(value) is int:
        if not 0 <= value <= MAX_INTEGER:
            raise ValueError("integer outside the interoperable range")
        return str(value)
    if type(value) is str:
        return quote(value)
    if type(value) is list:
        return "[" + ",".join(jcs(item) for item in value) + "]"
    if type(value) is dict:
        if any(type(key) is not str for key in value):
            raise TypeError("JSON object keys must be strings")
        keys = sorted(value, key=lambda key: key.encode("utf-16-be"))
        members = [quote(key) + ":" + jcs(value[key]) for key in keys]
        return "{" + ",".join(members) + "}"
    raise TypeError(f"unsupported JSON value type: {type(value).__name__}")


def edition_manifest(inputs=None):
    if inputs is None:
        inputs = REPO / "bounded-unicode" / "tools" / "ucd-18.0.0"
    files = {}
    for line in (inputs / "SHA256SUMS").read_text(encoding="ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9_-]+\.[A-Za-z0-9]+)", line)
        if match is None:
            raise ValueError(f"invalid SHA256SUMS entry: {line!r}")
        digest, name = match.groups()
        if name in files:
            raise ValueError(f"duplicate edition file: {name}")
        if hashlib.sha256((inputs / name).read_bytes()).hexdigest() != digest:
            raise ValueError(f"checksum mismatch: {name}")
        files[name] = digest
    return {
        "manifest_schema": 1,
        "id": EDITION_ID,
        "unicode": "18.0.0",
        "emoji": "18.0",
        "cldr": "49",
        "algorithms": {
            "grapheme": {"standard": "uax-29", "revision": 49, "tailorings": []},
            "normalization": {"standard": "uax-15", "revision": 58, "tailorings": []},
            "script_extensions": {"standard": "uax-24", "revision": 41, "tailorings": []},
            "emoji_sequences": {
                "standard": "uts-51",
                "revision": 31,
                "tailorings": ["cldr-annex-c@1"],
            },
        },
        "files": files,
    }


def digest_vector(domain, value):
    canonical = jcs(value)
    return {
        "canonical": canonical,
        "sha256": hashlib.sha256(domain + canonical.encode("utf-8")).hexdigest(),
    }


# The catalogue, as policy-string-1.md and policies.md describe it: every rule with whether it has
# a repair, every pack and the three presets.
REPAIRABLE = {
    "bidi-controls@1": False, "blank-substitutes@1": False, "blank@1": False,
    "controls-except-lf@1": False, "controls-except-tab-lf@1": False, "controls@1": False, "cr@1": True,
    "detached-marks@1": False, "direction-marks@1": True, "emoji@1": False,
    "excessive-marks@1": False, "hyphen-variants@1": True, "invisibles@1": False,
    "latin-ligatures@1": True, "line-breaks@1": False, "line-end-whitespace@1": True, "mixed-script-words@1": False,
    "non-nfc@1": True, "nonstandard-separators@1": False, "object-replacements@1": False,
    "outer-whitespace@1": True, "paste-debris@1": True, "private-use@1": False,
    "repeated-spaces@1": False, "replacement-characters@1": False, "soft-hyphens@1": True, "source-controls@1": False, "space-variants@1": True,
    "styled-alphanumerics@1": False, "tag-payloads@1": False, "unassigned@1": False,
    "width-forms@1": False, "word-joiners@1": True,
}
PACKS = ["cyrillic-text@1", "east-asian-text@1", "greek-text@1", "latin-text@1"]
UNITS = ["bytes", "scalars", "utf16", "graphemes"]
COMMON_REJECTS = [
    "tag-payloads@1", "bidi-controls@1", "invisibles@1", "controls-except-lf@1",
    "nonstandard-separators@1", "private-use@1", "unassigned@1", "excessive-marks@1",
    "detached-marks@1", "object-replacements@1", "replacement-characters@1",
]
# prose@1 keeps the author's spaces, hyphens and soft hyphens; label@1 folds them.
PASTE_REPAIRS = ["cr@1", "paste-debris@1"]
FOLDS = ["soft-hyphens@1", "space-variants@1", "hyphen-variants@1"]
PRESETS = {
    "prose@1": {
        **dict.fromkeys(COMMON_REJECTS, "reject"),
        **dict.fromkeys([*PASTE_REPAIRS, "line-end-whitespace@1", "non-nfc@1"], "repair"),
    },
    "label@1": {
        **dict.fromkeys(
            [
                *COMMON_REJECTS, "line-breaks@1", "repeated-spaces@1", "blank@1",
                "styled-alphanumerics@1", "mixed-script-words@1", "blank-substitutes@1",
                "direction-marks@1",
            ],
            "reject",
        ),
        **dict.fromkeys(
            [
                *PASTE_REPAIRS, *FOLDS, "outer-whitespace@1", "latin-ligatures@1",
                "non-nfc@1", "word-joiners@1",
            ],
            "repair",
        ),
    },
    # Literal source text: rejects the hidden characters no writing system explains, repairs
    # nothing.
    "source@1": dict.fromkeys(
        [
            "bidi-controls@1", "blank-substitutes@1", "direction-marks@1", "invisibles@1",
            "nonstandard-separators@1", "object-replacements@1", "soft-hyphens@1",
            "source-controls@1", "tag-payloads@1", "unassigned@1", "word-joiners@1",
        ],
        "reject",
    ),
}
# source@1 checks files, so it reads an initial encoding signature as the file's encoding.
PRESET_BOM = {"prose@1": "text", "label@1": "text", "source@1": "strip"}


def ascii_sorted(keys):
    return sorted(keys, key=lambda key: key.encode("ascii"))


def bounds_text(bounds):
    low = "" if bounds.get("min") is None else str(bounds["min"])
    high = "" if bounds.get("max") is None else str(bounds["max"])
    return f"{low}..{high}"


def body(policy):
    """Everything before the checksum of the pinned string of `policy`."""
    repertoire = policy["repertoire"]
    packs = "any" if repertoire == "any" else "+".join(ascii_sorted(set(repertoire)))
    settings = {rule: action for rule, action in policy["rules"].items()}
    for unit, bounds in policy["limits"].items():
        settings[unit] = bounds_text(bounds)
    if policy["bom"] == "strip":
        settings["bom"] = "strip"
    tail = ",".join(f"{key}={settings[key]}" for key in ascii_sorted(settings))
    return f"tp1:{policy['edition']}:{packs}" + (f":{tail}" if tail else "")


def check(text):
    return hashlib.sha256(text.encode("ascii")).hexdigest()[:16]


def pinned(policy):
    text = body(policy)
    return f"{text}:{check(text)}"


def policy(repertoire="any", rules=None, limits=None, bom="text", edition=EDITION_ID):
    rules = dict(rules or {})
    for rule, action in rules.items():
        assert action in ("reject", "repair") and (action == "reject" or REPAIRABLE[rule]), rule
    limits = {
        unit: {"min": bounds.get("min"), "max": bounds.get("max")}
        for unit, bounds in (limits or {}).items()
    }
    return {
        "edition": edition,
        "repertoire": repertoire if repertoire == "any" else ascii_sorted(set(repertoire)),
        "rules": {rule: rules[rule] for rule in ascii_sorted(rules)},
        "limits": {unit: limits[unit] for unit in UNITS if unit in limits},
        "bom": bom,
    }


def expand_short(text):
    """The policy a short form `[PRESET:][REPERTOIRE][:SETTINGS]` stands for under the edition:
    packs and settings in any order, and a preset alone selecting the unrestricted repertoire."""
    sections = text.split(":")
    if len(sections) == 3:
        preset, repertoire, settings = sections
    elif len(sections) == 2 and "=" in sections[1] and sections[0] in PRESETS:
        preset, repertoire, settings = sections[0], "any", sections[1]
    elif len(sections) == 2 and "=" in sections[1]:
        preset, (repertoire, settings) = None, sections
    elif len(sections) == 2:
        (preset, repertoire), settings = sections, ""
    elif sections[0] in PRESETS:
        preset, repertoire, settings = sections[0], "any", ""
    else:
        preset, repertoire, settings = None, sections[0], ""
    rules = dict(PRESETS[preset]) if preset else {}
    limits, bom = {}, PRESET_BOM[preset] if preset else "text"
    for setting in filter(None, settings.split(",")):
        key, value = setting.split("=")
        if key == "bom":
            bom = value
        elif key in UNITS:
            low, high = value.split("..")
            limits[key] = {"min": int(low) if low else None, "max": int(high) if high else None}
        elif value == "permit":
            del rules[key]
        else:
            rules[key] = value
    packs = "any" if repertoire == "any" else repertoire.split("+")
    return policy(packs, rules, limits, bom)


def valid_examples():
    prose, label = PRESETS["prose@1"], PRESETS["label@1"]
    every_rule = {rule: "reject" for rule in REPAIRABLE}
    yield "prose-any", policy("any", prose)
    yield "prose-latin", policy(["latin-text@1"], prose)
    yield "label-any", policy("any", label)
    yield "label-latin-greek-max-80", policy(
        ["latin-text@1", "greek-text@1"], label, {"graphemes": {"max": 80}},
    )
    yield "label-all-packs", policy(PACKS, label)
    yield "source-any", policy("any", PRESETS["source@1"], bom="strip")
    yield "markdown-comment", policy(
        "any", {**prose, "line-end-whitespace@1": "reject"}, {"bytes": {"max": 65535}},
    )
    yield "display-name", policy("any", label, {"graphemes": {"max": 64}, "bytes": {"max": 640}})
    yield "post", policy("any", prose, {"graphemes": {"max": 300}, "bytes": {"max": 3000}})
    yield "latin-invisibles-nfc", policy(
        ["latin-text@1"], {"invisibles@1": "reject", "non-nfc@1": "repair"}, {"graphemes": {"max": 80}},
    )
    yield "every-rule-rejects", policy("any", every_rule)
    yield "every-repair", policy(
        "any", {rule: "repair" for rule, repairable in REPAIRABLE.items() if repairable},
    )
    yield "one-pack-no-rules", policy(["east-asian-text@1"])
    yield "no-rules", policy()
    yield "every-unit", policy(
        "any", {"bidi-controls@1": "reject"},
        {
            "bytes": {"max": 96}, "scalars": {"min": 1}, "utf16": {"min": 2, "max": 50},
            "graphemes": {"min": 1, "max": 40},
        },
    )
    yield "explicit-zero", policy(
        "any", prose, {"bytes": {"min": 0}, "utf16": {"min": 0, "max": 0}, "scalars": {"max": 0}},
    )
    yield "maximum-integers", policy(
        "any", {}, {"bytes": {"min": MAX_INTEGER, "max": MAX_INTEGER}, "scalars": {"max": MAX_INTEGER}},
    )
    yield "bom-strip", policy("any", label, bom="strip")
    yield "bom-strip-sorted", policy(
        "any", {"bidi-controls@1": "reject", "controls@1": "reject"}, bom="strip",
    )


def short_examples():
    """Short forms with the pinned strings they expand to under the newest edition."""
    for text in [
        "prose@1:any",
        "label@1:any",
        "source@1:any",
        "any",
        "latin-text@1",
        "any:invisibles@1=reject",
        "east-asian-text@1+latin-text@1:bytes=0..,emoji@1=reject",
        "prose@1:latin-text@1:emoji@1=reject",
        "prose@1:any:mixed-script-words@1=reject",
        "prose@1:any:bytes=..65535,line-end-whitespace@1=reject",
        "prose@1:any:line-end-whitespace@1=permit",
        "label@1:any:bom=strip,outer-whitespace@1=permit",
        "label@1:greek-text@1+latin-text@1:graphemes=..80",
        # Any order, canonicalized, and a preset alone.
        "label@1:latin-text@1+greek-text@1",
        "any:emoji@1=reject,bidi-controls@1=reject",
        "label@1:any:outer-whitespace@1=permit,bom=strip",
        "prose@1",
        "source@1",
        "prose@1:mixed-script-words@1=reject",
        # bom=text undoes the signature handling source@1 sets.
        "source@1:any:bom=text",
    ]:
        yield text, pinned(expand_short(text))


def invalid_examples(valid):
    """Pinned strings that every strict reader refuses, with their errors. A string whose body is
    invalid carries the correct checksum of that body, so the body error must win."""
    head = f"tp1:{EDITION_ID}:"
    prose_latin = valid["prose-latin"]
    prose_body = body(prose_latin)
    label_body = body(valid["label-latin-greek-max-80"])
    every_unit_body = body(valid["every-unit"])

    def sealed(text):
        return f"{text}:{check(text)}"

    good = pinned(prose_latin)
    yield "checksum-changed", good[:-1] + ("e" if good[-1] != "e" else "f"), "ChecksumMismatch"
    yield "checksum-of-other-body", f"{prose_body}:{check(label_body)}", "ChecksumMismatch"
    yield "checksum-after-truncated-settings", (
        every_unit_body.replace(",utf16=2..50", "") + ":" + check(every_unit_body)
    ), "ChecksumMismatch"
    yield "checksum-uppercase", good[:-16] + good[-16:].upper(), "InvalidSyntax"
    yield "checksum-too-short", good[:-1], "InvalidSyntax"
    yield "checksum-missing", prose_body, "InvalidSyntax"
    # The checksum is checked before any edition or ID is resolved: an edited pin is invalid.
    yield "unknown-rule-edited", f"{head}any:emoji@2=reject:{check(head + 'any:emoji@1=reject')}", "ChecksumMismatch"
    yield "unknown-edition-edited", f"tp1:u19.0.0-e19.0-cldr50-r1:any:{check(head + 'any')}", "ChecksumMismatch"
    # Version and edition
    yield "unsupported-version", "tp2" + good[3:], "UnsupportedVersion"
    yield "unsupported-version-other-bytes", "tp2:Prose_1~Any", "UnsupportedVersion"
    yield "uppercase-marker", "TP1" + good[3:], "InvalidSyntax"
    yield "edition-missing", sealed("tp1:latin-text@1"), "InvalidSyntax"
    yield "edition-malformed", sealed("tp1:u18.0.0-e18.0-cldr49:latin-text@1"), "InvalidSyntax"
    yield "edition-unsupported", sealed("tp1:u19.0.0-e19.0-cldr50-r1:latin-text@1"), "UnsupportedEdition"
    # Old profile sections, presets and short forms
    yield "preset-section", sealed(f"{head}prose@1:latin-text@1"), "InvalidSyntax"
    yield "custom-section", sealed(f"{head}custom:any"), "InvalidSyntax"
    yield "custom-base-section", sealed(f"{head}custom+prose@1:latin-text@1:emoji@1=reject"), "InvalidSyntax"
    yield "short-form", "prose@1:latin-text@1", "InvalidSyntax"
    yield "short-form-repertoire", "any", "InvalidSyntax"
    yield "short-form-with-checksum", f"prose@1:latin-text@1:{check(prose_body)}", "InvalidSyntax"
    yield "permit", sealed(f"{head}latin-text@1:emoji@1=permit"), "InvalidSyntax"
    yield "off", sealed(f"{head}any:emoji@1=off"), "InvalidSyntax"
    # Noncanonical spellings with a correct checksum
    yield "pack-order", sealed(label_body.replace("greek-text@1+latin-text@1", "latin-text@1+greek-text@1")), "Noncanonical"
    yield "setting-order", sealed(
        every_unit_body.replace("bidi-controls@1=reject,bytes=..96", "bytes=..96,bidi-controls@1=reject")
    ), "Noncanonical"
    yield "leading-zero", sealed(label_body.replace("graphemes=..80", "graphemes=..080")), "InvalidSyntax"
    yield "redundant-bom", sealed(f"{head}any:bom=text"), "RedundantSetting"
    yield "bom-value", sealed(f"{head}any:bom=signature"), "InvalidSyntax"
    yield "duplicate-pack", sealed(f"{head}latin-text@1+latin-text@1"), "Duplicate"
    yield "duplicate-rule", sealed(f"{head}any:bidi-controls@1=reject,bidi-controls@1=reject"), "Duplicate"
    yield "duplicate-limit", sealed(f"{head}any:graphemes=..80,graphemes=1.."), "Duplicate"
    yield "empty-settings-section", sealed(f"{head}latin-text@1:"), "InvalidSyntax"
    yield "empty-repertoire", sealed(f"{head}:emoji@1=reject"), "InvalidSyntax"
    # Unknown or unavailable definitions
    yield "unknown-pack", sealed(f"{head}latin@2"), "UnknownId"
    yield "unknown-rule", sealed(f"{head}any:emoji@2=reject"), "UnknownId"
    yield "no-repair", sealed(f"{head}any:emoji@1=repair"), "NoRepair"
    yield "invalid-action", sealed(f"{head}any:emoji@1=block"), "InvalidSyntax"
    yield "reserved-member", sealed(f"{head}any:patterns=x"), "InvalidSyntax"
    # Limits
    yield "conflicting-limits", sealed(f"{head}any:bytes=5..4"), "ConflictingLimits"
    yield "integer-out-of-range", sealed(f"{head}any:bytes=..{MAX_INTEGER + 1}"), "IntegerOutOfRange"
    yield "empty-bounds", sealed(f"{head}any:bytes=.."), "InvalidSyntax"
    yield "bounds-without-dots", sealed(f"{head}any:bytes=80"), "InvalidSyntax"
    # Bytes that shells, URLs and form decoders change
    yield "trailing-space", good + " ", "InvalidSyntax"
    yield "trailing-newline", good + "\n", "InvalidSyntax"
    yield "percent-encoded", good.replace(":", "%3A", 1), "InvalidSyntax"
    yield "plus-decoded-as-space", pinned(valid["label-latin-greek-max-80"]).replace("+", " "), "InvalidSyntax"


def short_invalid_examples():
    """Short forms that the short reader refuses, with their errors."""
    yield "with-checksum", f"prose@1:latin-text@1:{check('x')}", "UnexpectedChecksum"
    yield "settings-with-checksum", f"any:emoji@1=reject:{check('x')}", "UnexpectedChecksum"
    yield "same-action-as-preset", "prose@1:any:cr@1=repair", "RedundantSetting"
    yield "permit-for-absent-rule", "prose@1:any:emoji@1=permit", "RedundantSetting"
    yield "permit-without-preset", "any:emoji@1=permit", "RedundantSetting"
    yield "bom-text", "prose@1:any:bom=text", "RedundantSetting"
    yield "source-bom-strip", "source@1:any:bom=strip", "RedundantSetting"
    yield "off", "prose@1:any:paste-debris@1=off", "InvalidSyntax"
    yield "custom", "custom:any", "InvalidSyntax"
    yield "custom-base", "custom+prose@1:latin-text@1:emoji@1=reject", "InvalidSyntax"
    yield "duplicate-setting", "any:emoji@1=reject,emoji@1=reject", "Duplicate"
    yield "contradictory-setting", "any:emoji@1=reject,bidi-controls@1=reject,emoji@1=permit", "Duplicate"
    yield "duplicate-pack", "latin-text@1+east-asian-text@1+latin-text@1", "Duplicate"
    yield "unknown-preset", "prose@9:any", "UnknownId"
    yield "with-edition", f"{EDITION_ID}:prose@1:latin-text@1", "InvalidSyntax"
    yield "too-many-sections", "prose@1:any:emoji@1=reject:bom=strip", "InvalidSyntax"
    yield "many-sections-with-checksum", f"a:b:c:d:e:f:{check('x')}", "UnexpectedChecksum"


def policy_string_examples():
    valid = dict(valid_examples())
    return {
        "valid": {name: {"string": pinned(value), **value} for name, value in valid.items()},
        "invalid": {
            name: {"string": text, "error": error} for name, text, error in invalid_examples(valid)
        },
        "short": {text: {"short": text, "pinned": expanded} for text, expanded in short_examples()},
        "short_invalid": {
            name: {"short": text, "error": error} for name, text, error in short_invalid_examples()
        },
    }


def self_test():
    import tempfile

    def require_raises(fn, needle, case):
        try:
            fn()
        except ValueError as err:
            if needle in str(err):
                return
            raise SystemExit(f"self-test: {case}: expected ValueError containing {needle!r}, got {err!r}") from None
        raise SystemExit(f"self-test: {case}: expected ValueError containing {needle!r}, did not raise")

    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        (tmp / "a.txt").write_bytes(b"actual content\n")
        (tmp / "SHA256SUMS").write_text(f"{'0' * 64}  a.txt\n", encoding="ascii")
        require_raises(lambda: edition_manifest(tmp), "checksum mismatch", "bad SHA256SUMS digest")

    require_raises(lambda: jcs(MAX_INTEGER + 1), "interoperable range", "integer past 2^53-1")
    require_raises(lambda: quote("\ud800"), "Unicode scalar", "lone surrogate in JCS string")
    print("make_vectors.py self-test passed.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="check failure paths without regenerating vectors")
    parser.add_argument("output", nargs="?", type=Path, default=HERE / "vectors.json")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return
    manifest = edition_manifest()
    vectors = {
        "edition": {"manifest": manifest, **digest_vector(EDITION_DOMAIN, manifest)},
        "policy_strings": policy_string_examples(),
    }
    payload = json.dumps(vectors, ensure_ascii=False, sort_keys=True, indent=2)
    args.output.write_bytes((payload + "\n").encode("utf-8"))


if __name__ == "__main__":
    main()
