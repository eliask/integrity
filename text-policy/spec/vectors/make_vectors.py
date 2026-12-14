"""Generate schema-1 digest vectors using only the Python standard library."""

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
POLICY_DOMAIN = b"text-policy-canonical-v1\0"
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
    """Return canonical JSON text for the integer-only schema-1 subset."""
    if value is None:
        return "null"
    if type(value) is bool:
        return "true" if value else "false"
    if type(value) is int:
        if not 0 <= value <= MAX_INTEGER:
            raise ValueError("integer outside schema-1 range")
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


def edition_manifest():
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


def rule_entries(reject, repair):
    rules = [
        {"id": rule, "action": "reject", "stages": ["candidate-rejection", "output-rejection"]}
        for rule in reject
    ]
    rules.extend(
        {"id": rule, "action": "repair", "stages": ["repair-input", "output-postcondition"]}
        for rule in repair
    )
    return sorted(rules, key=lambda rule: rule["id"])


def policy_examples(edition_sha256):
    field_rejects = [
        "tag-payloads@1", "bidi-controls@1", "invisibles@1",
        "controls-except-lf@1", "nonstandard-separators@1",
        "styled-alphanumerics@1", "private-use@1", "unassigned@1",
        "excessive-marks@1", "detached-marks@1", "mixed-script-words@1",
    ]
    paste_repairs = ["cr@1", "paste-debris@1", "space-variants@1", "hyphen-variants@1"]
    for field in ("prose@1", "label@1", None):
        compact = {"schema": 1, "edition": EDITION_ID}
        if field == "prose@1":
            compact.update(field=field, repertoire={"mode": "packs", "packs": ["latin@1"]})
            reject = field_rejects
            repair = [*paste_repairs, "line-end-whitespace@1", "non-nfc@1"]
        elif field == "label@1":
            compact.update(
                field=field,
                edition_digest=edition_sha256,
                repertoire={"mode": "packs", "packs": ["latin@1", "greek-limited@1"]},
                limits={"graphemes": {"max": 80}},
            )
            reject = [
                *field_rejects[:-1],
                "line-breaks@1",
                "repeated-spaces@1",
                "blank@1",
                field_rejects[-1],
            ]
            repair = [*paste_repairs, "outer-whitespace@1", "non-nfc@1"]
        else:
            compact = None
            reject = ["bidi-controls@1", "controls@1"]
            repair = ["non-nfc@1"]

        if compact is None:
            repertoire = {"mode": "unrestricted"}
            limits = {"bytes": {"max": 96}, "graphemes": {"min": 1}}
        elif compact["repertoire"]["mode"] == "unrestricted":
            repertoire = {"mode": "unrestricted"}
            limits = compact.get("limits", {})
        else:
            repertoire = {"mode": "packs", "packs": sorted(set(compact["repertoire"]["packs"]))}
            limits = compact.get("limits", {})
        expanded = {
            "schema": 1,
            "semantics": "core@1",
            "edition": EDITION_ID,
            "edition_digest": edition_sha256,
            "field": field,
            "ingress": {"mode": "strict", "bom": "text"},
            "repertoire": repertoire,
            "rules": rule_entries(reject, repair),
        }
        if limits:
            expanded["limits"] = limits
        vector = {"expanded": expanded, **digest_vector(POLICY_DOMAIN, expanded)}
        if compact is not None:
            vector["compact"] = compact
        else:
            vector["builder"] = {
                "edition": EDITION_ID,
                "repertoire": "unrestricted",
                "reject": ["controls@1", "bidi-controls@1"],
                "repair": ["non-nfc@1"],
                "limits": limits,
            }
        yield field or "custom", vector


def derived_builder_examples(prose):
    base = {**prose["compact"], "limits": {"graphemes": {"max": 100}}}
    greek = {"repertoire": {"mode": "packs", "packs": ["greek-limited@1"]}}
    max_80 = {"limits": {"graphemes": {"max": 80}}}
    unrestricted = {"repertoire": {"mode": "unrestricted"}}
    cases = (
        ("greek-packs", [greek], greek),
        ("greek-packs-max-80", [greek, max_80], {**greek, **max_80}),
        ("unrestricted", [unrestricted], unrestricted),
    )
    for name, assignments, resolved in cases:
        expanded = {**prose["expanded"], "limits": base["limits"], **resolved}
        yield name, {
            "base": base,
            "set": assignments,
            "expanded": expanded,
            **digest_vector(POLICY_DOMAIN, expanded),
        }
    yield "duplicate-graphemes-max", {
        "base": base,
        "set": [max_80, max_80],
        "error": "DuplicateLimit",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", nargs="?", type=Path, default=HERE / "vectors.json")
    args = parser.parse_args()
    manifest = edition_manifest()
    edition = {"manifest": manifest, **digest_vector(EDITION_DOMAIN, manifest)}
    policies = dict(policy_examples(edition["sha256"]))
    vectors = {
        "edition": edition,
        "policies": policies,
        "derived_builders": dict(derived_builder_examples(policies["prose@1"])),
    }
    payload = json.dumps(vectors, ensure_ascii=False, sort_keys=True, indent=2)
    args.output.write_bytes((payload + "\n").encode("utf-8"))


if __name__ == "__main__":
    main()
