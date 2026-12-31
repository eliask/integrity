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
EDITION_ID = "u18.0r1"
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
                "tailorings": ["cldr-annex-c"],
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


# The catalogue, as policy-string-1.md and policies.md describe it: every exact rule ID (@1) with
# whether it has a repair, every exact pack ID (@1) and the three presets.
REPAIRABLE = {
    "apostrophe-variants@1": True, "blank-substitutes@1": False, "blank@1": False,
    "controls-except-lf@1": True, "controls-except-tab-lf@1": False, "controls@1": False, "cr@1": True,
    "detached-marks@1": False, "direction-embeddings@1": False, "direction-isolates@1": False,
    "direction-marks@1": True, "direction-overrides@1": False, "emoji@1": False,
    "excessive-marks@1": False, "hyphen-variants@1": True, "ideographic-space@1": True, "invisibles@1": False,
    "latin-ligatures@1": True, "line-breaks@1": False, "line-end-whitespace@1": True, "mixed-script-words@1": False,
    "non-nfc@1": True, "nonstandard-separators@1": False, "object-replacements@1": False,
    "outer-whitespace@1": True, "paste-debris@1": True, "private-use@1": False,
    "repeated-spaces@1": True, "replacement-characters@1": False, "soft-hyphens@1": True, "source-controls@1": False, "space-variants@1": True,
    "styled-alphanumerics@1": False, "tag-payloads@1": False, "unassigned@1": False,
    "width-forms@1": False, "word-joiners@1": True,
}
PACKS = ["arabic-script@1", "cyrillic-text@1", "east-asian-text@1", "greek-text@1", "latin-text@1"]
SCALAR_HEX_RE = re.compile(r"^u([0-9a-f]{4}|[1-9a-f][0-9a-f]{4,5})$")
MAX_REPERTOIRE_SPANS = 64


def exact_id(name):
    return name if "@" in name else f"{name}@1"


def family_name(name):
    return name.split("@", 1)[0]


def parse_scalar_span(token):
    parts = token.split("..")
    assert len(parts) in (1, 2), token
    cps = []
    for part in parts:
        m = SCALAR_HEX_RE.fullmatch(part)
        assert m is not None, token
        cp = int(m.group(1), 16)
        assert 0 <= cp <= 0x10FFFF and not (0xD800 <= cp <= 0xDFFF), token
        cps.append(cp)
    lo, hi = cps[0], cps[-1]
    assert lo <= hi and not (lo <= 0xD7FF and hi >= 0xE000), token
    return (lo, hi)


def format_scalar_span(lo, hi):
    return f"u{lo:04x}" if lo == hi else f"u{lo:04x}..u{hi:04x}"


def canonicalize_spans(spans):
    ordered = sorted(spans)
    merged = []
    for lo, hi in ordered:
        if merged and merged[-1][1] != 0xD7FF and merged[-1][1] + 1 >= lo:
            merged[-1] = (merged[-1][0], max(merged[-1][1], hi))
        else:
            merged.append((lo, hi))
    assert len(merged) <= MAX_REPERTOIRE_SPANS, len(merged)
    return [format_scalar_span(lo, hi) for lo, hi in merged]


def looks_like_scalar_span(item):
    return ".." in item or (item.startswith("u") and len(item) > 1 and all(c in "0123456789abcdef" for c in item[1:]))


def split_repertoire(items):
    packs, spans = [], []
    for item in items:
        if looks_like_scalar_span(item):
            spans.append(parse_scalar_span(item))
        else:
            packs.append(item)
    return ascii_sorted(set(packs)) + canonicalize_spans(spans)
UNITS = ["bytes", "scalars", "utf16", "graphemes"]
COMMON_REJECTS = [
    "tag-payloads@1", "direction-overrides@1", "direction-isolates@1", "direction-embeddings@1",
    "invisibles@1",
    "nonstandard-separators@1", "private-use@1", "unassigned@1", "excessive-marks@1",
    "detached-marks@1", "object-replacements@1", "replacement-characters@1",
]
# prose keeps the author's tabs, spaces, hyphens and soft hyphens; label folds them.
PASTE_REPAIRS = ["cr@1", "paste-debris@1"]
FOLDS = ["soft-hyphens@1", "space-variants@1", "hyphen-variants@1"]
PRESETS = {
    "prose": {
        **dict.fromkeys([*COMMON_REJECTS, "controls-except-tab-lf@1", "ideographic-space@1"], "reject"),
        **dict.fromkeys([*PASTE_REPAIRS, "line-end-whitespace@1", "non-nfc@1"], "repair"),
    },
    "label": {
        **dict.fromkeys(
            [
                *COMMON_REJECTS, "line-breaks@1", "blank@1",
                "styled-alphanumerics@1", "mixed-script-words@1", "blank-substitutes@1",
                "direction-marks@1",
            ],
            "reject",
        ),
        **dict.fromkeys(
            [
                *PASTE_REPAIRS, *FOLDS, "ideographic-space@1", "outer-whitespace@1", "latin-ligatures@1",
                "apostrophe-variants@1",
                "non-nfc@1", "word-joiners@1", "controls-except-lf@1", "repeated-spaces@1",
            ],
            "repair",
        ),
    },
    # Literal source text: rejects the hidden characters no writing system explains, repairs
    # nothing.
    "source": dict.fromkeys(
        [
            "blank-substitutes@1", "direction-embeddings@1", "direction-isolates@1",
            "direction-marks@1", "direction-overrides@1", "ideographic-space@1",
            "invisibles@1", "nonstandard-separators@1", "object-replacements@1", "soft-hyphens@1",
            "source-controls@1", "tag-payloads@1", "unassigned@1", "word-joiners@1",
        ],
        "reject",
    ),
}
# source checks files, so it reads an initial encoding signature as the file's encoding.
PRESET_BOM = {"prose": "text", "label": "text", "source": "strip"}


def ascii_sorted(keys):
    return sorted(keys, key=lambda key: key.encode("ascii"))


def bounds_text(bounds):
    low = "" if bounds.get("min") is None else str(bounds["min"])
    high = "" if bounds.get("max") is None else str(bounds["max"])
    return f"{low}..{high}"


def body(policy):
    """Everything before the checksum of the pinned string of `policy`."""
    repertoire = policy["repertoire"]
    packs = "any" if repertoire == "any" else "+".join(repertoire)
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
        "repertoire": repertoire if repertoire == "any" else split_repertoire(repertoire),
        "rules": {rule: rules[rule] for rule in ascii_sorted(rules)},
        "limits": {unit: limits[unit] for unit in UNITS if unit in limits},
        "bom": bom,
    }


def expand_short(text):
    """The policy a short form `[PRESET:][REPERTOIRE][:SETTINGS]` stands for under the edition:
    packs and settings in any order, bare names resolving to v1, and explicit @1 accepted."""
    sections = text.split(":")
    if len(sections) == 3:
        preset, repertoire, settings = sections
    elif len(sections) == 2 and "=" in sections[1] and family_name(sections[0]) in PRESETS:
        preset, repertoire, settings = sections[0], "any", sections[1]
    elif len(sections) == 2 and "=" in sections[1]:
        preset, (repertoire, settings) = None, sections
    elif len(sections) == 2:
        (preset, repertoire), settings = sections, ""
    elif family_name(sections[0]) in PRESETS:
        preset, repertoire, settings = sections[0], "any", ""
    else:
        preset, repertoire, settings = None, sections[0], ""
    preset_key = family_name(preset) if preset else None
    rules = dict(PRESETS[preset_key]) if preset_key else {}
    limits, bom = {}, PRESET_BOM[preset_key] if preset_key else "text"
    for setting in filter(None, settings.split(",")):
        key, value = setting.split("=")
        if key == "bom":
            bom = value
        elif key in UNITS:
            low, high = value.split("..")
            limits[key] = {"min": int(low) if low else None, "max": int(high) if high else None}
        elif value == "permit":
            del rules[exact_id(key)]
        else:
            rules[exact_id(key)] = value
    if repertoire == "any":
        packs = "any"
    else:
        packs = [
            item if looks_like_scalar_span(item) else exact_id(item)
            for item in repertoire.split("+")
        ]
    return policy(packs, rules, limits, bom)


def valid_examples():
    prose, label = PRESETS["prose"], PRESETS["label"]
    every_rule = {rule: "reject" for rule in REPAIRABLE}
    yield "prose-any", policy("any", prose)
    yield "prose-latin", policy(["latin-text@1"], prose)
    yield "label-any", policy("any", label)
    yield "label-latin-greek-max-80", policy(
        ["latin-text@1", "greek-text@1"], label, {"graphemes": {"max": 80}},
    )
    yield "label-all-packs", policy(PACKS, label)
    yield "arabic-script", policy(["arabic-script@1"], prose)
    yield "prose-latin-math", policy(["latin-text@1", "u2212", "u00b3", "u00b2", "u03bc"], {**prose, "mixed-script-words@1": "reject"})
    yield "bare-scalar-list", policy(["u2212"])
    yield "lawvm-east-asian-legal", policy(
        ["east-asian-text@1", "latin-text@1", "u2160..u216f", "u2460..u2473", "u25cb"],
        {k: v for k, v in label.items() if k != "styled-alphanumerics@1"},
    )
    yield "lawvm-arabic-latin", policy(["arabic-script@1", "latin-text@1"], {**prose, "mixed-script-words@1": "reject"})
    yield "lawvm-latin-sup", policy(
        ["latin-text@1", "u00b2..u00b3", "u00b9"],
        {k: v for k, v in label.items() if k != "styled-alphanumerics@1"},
    )
    yield "source-any", policy("any", PRESETS["source"], bom="strip")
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
        "any", {"blank@1": "reject"},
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
        "any", {"blank@1": "reject", "controls@1": "reject"}, bom="strip",
    )


def short_examples():
    """Short forms with the pinned strings they expand to under the newest edition."""
    for text in [
        "prose:any",
        "label:any",
        "source:any",
        "any",
        "latin-text",
        "any:invisibles=reject",
        "east-asian-text+latin-text:bytes=0..,emoji=reject",
        "prose:latin-text:emoji=reject",
        "prose:any:mixed-script-words=reject",
        "prose:any:bytes=..65535,line-end-whitespace=reject",
        "prose:any:line-end-whitespace=permit",
        "label:any:bom=strip,outer-whitespace=permit",
        "label:greek-text+latin-text:graphemes=..80",
        # Any order, canonicalized, and a preset alone.
        "label:latin-text+greek-text",
        "any:emoji=reject,direction-overrides=reject",
        "label:any:outer-whitespace=permit,bom=strip",
        "prose",
        "source",
        "prose:mixed-script-words=reject",
        # Explicit @1 is accepted in short forms and resolves identically to the bare latest v1.
        "prose@1",
        "prose@1:any",
        "prose:emoji@1=reject",
        "label:latin-text@1",
        "latin-text@1",
        "any:emoji@1=reject",
        # bom=text undoes the signature handling source sets.
        "source:any:bom=text",
        # Explicit scalar additions in any order, coalesced and sorted after packs.
        "prose:latin-text+u2212+u00b3+u00b2+u03bc:mixed-script-words=reject",
        "label:east-asian-text+latin-text+u2160..u216f+u2460..u2473+u25cb:styled-alphanumerics=permit",
        "prose:arabic-script+latin-text:mixed-script-words=reject",
        "label:latin-text+u00b2..u00b3+u00b9:styled-alphanumerics=permit",
        "latin-text+u2212..u2212",
        "arabic-script+u0640",
        "u2214+u2212+u2213",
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
    yield "unknown-edition-edited", f"tp1:u19.0r1:any:{check(head + 'any')}", "ChecksumMismatch"
    # Version and edition
    yield "unsupported-version", "tp2" + good[3:], "UnsupportedVersion"
    yield "unsupported-version-other-bytes", "tp2:Prose_1~Any", "UnsupportedVersion"
    yield "uppercase-marker", "TP1" + good[3:], "InvalidSyntax"
    yield "edition-missing", sealed("tp1:latin-text@1"), "InvalidSyntax"
    yield "edition-malformed", sealed("tp1:u18.0r0:latin-text@1"), "InvalidSyntax"
    yield "edition-short-major", sealed("tp1:u18:any"), "InvalidSyntax"
    yield "edition-short-minor", sealed("tp1:u18.0:any"), "InvalidSyntax"
    yield "edition-short-rev", sealed("tp1:u18r1:any"), "InvalidSyntax"
    yield "edition-unsupported", sealed("tp1:u19.0r1:latin-text@1"), "UnsupportedEdition"
    # Old profile sections, presets and short forms
    yield "preset-section", sealed(f"{head}prose@1:latin-text@1"), "InvalidSyntax"
    yield "custom-section", sealed(f"{head}custom@1:any"), "UnknownId"
    yield "custom-base-section", sealed(f"{head}custom@1+prose@1:latin-text@1:emoji@1=reject"), "InvalidSyntax"
    yield "short-form", "prose:latin-text", "InvalidSyntax"
    yield "short-form-repertoire", "any", "InvalidSyntax"
    yield "short-form-with-checksum", f"prose:latin-text:{check(prose_body)}", "InvalidSyntax"
    yield "permit", sealed(f"{head}latin-text@1:emoji@1=permit"), "InvalidSyntax"
    yield "off", sealed(f"{head}any:emoji@1=off"), "InvalidSyntax"
    # Noncanonical spellings with a correct checksum
    yield "pack-order", sealed(label_body.replace("greek-text@1+latin-text@1", "latin-text@1+greek-text@1")), "Noncanonical"
    yield "setting-order", sealed(
        every_unit_body.replace("blank@1=reject,bytes=..96", "bytes=..96,blank@1=reject")
    ), "Noncanonical"
    yield "leading-zero", sealed(label_body.replace("graphemes=..80", "graphemes=..080")), "InvalidSyntax"
    yield "redundant-bom", sealed(f"{head}any:bom=text"), "RedundantSetting"
    yield "bom-value", sealed(f"{head}any:bom=signature"), "InvalidSyntax"
    yield "duplicate-pack", sealed(f"{head}latin-text@1+latin-text@1"), "Duplicate"
    yield "duplicate-rule", sealed(f"{head}any:direction-overrides@1=reject,direction-overrides@1=reject"), "Duplicate"
    yield "duplicate-limit", sealed(f"{head}any:graphemes=..80,graphemes=1.."), "Duplicate"
    yield "empty-settings-section", sealed(f"{head}latin-text@1:"), "InvalidSyntax"
    yield "empty-repertoire", sealed(f"{head}:emoji@1=reject"), "InvalidSyntax"
    # Unknown or unavailable definitions
    yield "unknown-pack", sealed(f"{head}latin@2"), "UnknownId"
    yield "unknown-rule", sealed(f"{head}any:emoji@2=reject"), "UnknownId"
    yield "no-repair", sealed(f"{head}any:emoji@1=repair"), "NoRepair"
    yield "invalid-action", sealed(f"{head}any:emoji@1=block"), "InvalidSyntax"
    yield "reserved-member", sealed(f"{head}any:patterns@1=x"), "InvalidSyntax"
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
    # Explicit scalar spans: syntax, canonicalization, duplicates, cap, and Gate 4 eligibility.
    yield "scalar-before-pack", sealed(f"{head}u2212+latin-text@1"), "Noncanonical"
    yield "scalar-uppercase", f"{head}latin-text@1+U2212:{check(head + 'latin-text@1+U2212')}", "InvalidSyntax"
    yield "scalar-leading-zero", sealed(f"{head}latin-text@1+u02212"), "InvalidSyntax"
    yield "scalar-singleton-range", sealed(f"{head}latin-text@1+u2212..u2212"), "Noncanonical"
    yield "scalar-reversed-range", sealed(f"{head}latin-text@1+u2213..u2212"), "InvalidSyntax"
    yield "scalar-surrogate", sealed(f"{head}latin-text@1+ud800"), "InvalidSyntax"
    yield "scalar-cross-surrogate", sealed(f"{head}latin-text@1+ud7ff..ue000"), "InvalidSyntax"
    yield "scalar-out-of-range", sealed(f"{head}latin-text@1+u110000"), "InvalidSyntax"
    yield "scalar-duplicate", sealed(f"{head}latin-text@1+u2212+u2212"), "Duplicate"
    yield "scalar-overlap", sealed(f"{head}latin-text@1+u2212..u2214+u2213"), "Duplicate"
    yield "scalar-unsorted", sealed(f"{head}latin-text@1+u2214+u2212"), "Noncanonical"
    yield "scalar-adjacent", sealed(f"{head}latin-text@1+u2212+u2213"), "Noncanonical"
    yield "scalar-too-many-spans", sealed(f"{head}" + "+".join(f"u{0x2200 + 2 * i:04x}" for i in range(65))), "InvalidSyntax"
    yield "scalar-ineligible-cc", sealed(f"{head}latin-text@1+u0009"), "InvalidRepertoireScalar"
    yield "scalar-ineligible-ws", sealed(f"{head}latin-text@1+u00a0"), "InvalidRepertoireScalar"
    yield "scalar-ineligible-cf", sealed(f"{head}latin-text@1+u200b"), "InvalidRepertoireScalar"
    yield "scalar-ineligible-mark", sealed(f"{head}latin-text@1+u0301"), "InvalidRepertoireScalar"
    yield "scalar-ineligible-co", sealed(f"{head}latin-text@1+ue000"), "InvalidRepertoireScalar"
    yield "scalar-ineligible-cn", sealed(f"{head}latin-text@1+u0378"), "InvalidRepertoireScalar"
    yield "scalar-ineligible-nonchar", sealed(f"{head}latin-text@1+ufdd0"), "InvalidRepertoireScalar"
    yield "scalar-ineligible-nfc-no", sealed(f"{head}latin-text@1+u212b"), "InvalidRepertoireScalar"
    yield "edition-old-long-form", sealed("tp1:u18.0.0-e18.0-cldr49-r1:any"), "InvalidSyntax"
    yield "edition-leading-zero", sealed("tp1:u018.0r1:any"), "InvalidSyntax"
    yield "edition-unsupported-minor", sealed("tp1:u18.1r1:any"), "UnsupportedEdition"
    yield "edition-unsupported-rev", sealed("tp1:u18.0r2:any"), "UnsupportedEdition"
    yield "bare-pack", sealed(f"{head}latin-text"), "InvalidSyntax"
    yield "bare-rule", sealed(f"{head}any:emoji=reject"), "InvalidSyntax"
    yield "bare-rule-bad-value", sealed(f"{head}any:emoji=permit"), "InvalidSyntax"
    yield "zero-version-rule", sealed(f"{head}any:emoji@0=reject"), "InvalidSyntax"
    yield "leading-zero-version-rule", sealed(f"{head}any:emoji@01=reject"), "InvalidSyntax"
    yield "empty-version-rule", sealed(f"{head}any:emoji@=reject"), "InvalidSyntax"
    yield "duplicate-rule-family", sealed(f"{head}any:emoji@1=reject,emoji@2=reject"), "Duplicate"
    yield "duplicate-rule-family-nonadjacent", sealed(f"{head}any:blank-substitutes@1=reject,blank@1=reject,blank@2=reject"), "Duplicate"
    yield "reserved-rule-bom", sealed(f"{head}any:bom@1=reject"), "InvalidSyntax"
    yield "reserved-rule-any", sealed(f"{head}any:any@1=reject"), "InvalidSyntax"
    yield "reserved-rule-tp2", sealed(f"{head}any:tp2@1=reject"), "InvalidSyntax"
    yield "reserved-rule-scalar", sealed(f"{head}any:u2212@1=reject"), "InvalidSyntax"
    yield "scalar-ineligible-nfc-maybe", sealed(f"{head}latin-text@1+u1161"), "InvalidRepertoireScalar"


def short_invalid_examples():
    """Short forms that the short reader refuses, with their errors."""
    yield "with-checksum", f"prose:latin-text:{check('x')}", "UnexpectedChecksum"
    yield "settings-with-checksum", f"any:emoji=reject:{check('x')}", "UnexpectedChecksum"
    yield "same-action-as-preset", "prose:any:cr=repair", "RedundantSetting"
    yield "permit-for-absent-rule", "prose:any:emoji=permit", "RedundantSetting"
    yield "permit-without-preset", "any:emoji=permit", "RedundantSetting"
    yield "bom-text", "prose:any:bom=text", "RedundantSetting"
    yield "source-bom-strip", "source:any:bom=strip", "RedundantSetting"
    yield "off", "prose:any:paste-debris=off", "InvalidSyntax"
    yield "custom", "custom:any", "UnknownId"
    yield "custom-base", "custom+prose:latin-text:emoji=reject", "InvalidSyntax"
    yield "duplicate-setting", "any:emoji=reject,emoji=reject", "Duplicate"
    yield "contradictory-setting", "any:emoji=reject,direction-overrides=reject,emoji=permit", "Duplicate"
    yield "duplicate-pack", "latin-text+east-asian-text+latin-text", "Duplicate"
    yield "duplicate-pack-family", "latin-text+latin-text@1", "Duplicate"
    yield "unknown-preset", "prose@9:any", "UnknownId"
    yield "unknown-preset-v2", "prose@2", "UnknownId"
    yield "unknown-pack-v2", "latin-text@2", "UnknownId"
    yield "unknown-rule-v2", "any:emoji@2=reject", "UnknownId"
    yield "with-edition", f"{EDITION_ID}:prose:latin-text", "InvalidSyntax"
    yield "too-many-sections", "prose:any:emoji=reject:bom=strip", "InvalidSyntax"
    yield "duplicate-rule-family-v1", "any:emoji=reject,emoji@1=reject", "Duplicate"
    yield "duplicate-rule-family", "any:emoji=reject,emoji@2=reject", "Duplicate"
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
