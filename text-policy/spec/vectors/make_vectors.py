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


FIELD_REJECTS = [
    "tag-payloads@1", "bidi-controls@1", "invisibles@1",
    "controls-except-lf@1", "nonstandard-separators@1",
    "private-use@1", "unassigned@1",
    "excessive-marks@1", "detached-marks@1",
]
PASTE_REPAIRS = ["cr@1", "paste-debris@1", "space-variants@1", "hyphen-variants@1"]
FIELD_ACTIONS = {
    "prose@1": (FIELD_REJECTS, [*PASTE_REPAIRS, "line-end-whitespace@1", "non-nfc@1"]),
    "label@1": (
        [
            *FIELD_REJECTS, "line-breaks@1", "repeated-spaces@1", "blank@1",
            "styled-alphanumerics@1", "mixed-script-words@1",
        ],
        [*PASTE_REPAIRS, "outer-whitespace@1", "non-nfc@1"],
    ),
}
FIELD_RULES = {
    field: {**dict.fromkeys(reject, "reject"), **dict.fromkeys(repair, "repair")}
    for field, (reject, repair) in FIELD_ACTIONS.items()
}


def policy_examples(edition_sha256):
    for field in ("prose@1", "label@1", None):
        compact = {"schema": 1, "edition": EDITION_ID}
        if field == "prose@1":
            compact.update(field=field, repertoire={"mode": "packs", "packs": ["latin@1"]})
            reject, repair = FIELD_ACTIONS[field]
        elif field == "label@1":
            compact.update(
                field=field,
                edition_digest=edition_sha256,
                repertoire={"mode": "packs", "packs": ["latin@1", "greek-limited@1"]},
                limits={"graphemes": {"max": 80}},
            )
            reject, repair = FIELD_ACTIONS[field]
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


# tp1 freezes these compression bases and their rule maps. A new base could change the canonical
# string of an existing policy, so the list never grows.
COMPRESSION_BASES = {"custom+label@1": "label@1", "custom+prose@1": "prose@1"}


def expanded_policy(edition_sha256, field, rules, packs=None, limits=None, bom=False):
    """Build a canonical expanded document. `packs=None` selects an unrestricted repertoire."""
    if field is not None:
        rules = FIELD_RULES[field]
    doc = {
        "schema": 1,
        "semantics": "core@1",
        "edition": EDITION_ID,
        "edition_digest": edition_sha256,
        "field": field,
        "ingress": {"mode": "strict", "bom": "strip-encoded-signature" if bom else "text"},
        "repertoire": (
            {"mode": "unrestricted"}
            if packs is None
            else {"mode": "packs", "packs": sorted(set(packs))}
        ),
        "rules": rule_entries(
            [rule for rule, action in rules.items() if action == "reject"],
            [rule for rule, action in rules.items() if action == "repair"],
        ),
    }
    if limits:
        doc["limits"] = limits
    return doc


def policy_string_body(doc):
    """Return the canonical body of a tp1 string: everything after the edition, before the check."""
    rules = {rule["id"]: rule["action"] for rule in doc["rules"]}
    repertoire = doc["repertoire"]
    packs = "any" if repertoire["mode"] == "unrestricted" else "+".join(repertoire["packs"])

    def body(profile, base):
        settings = {
            rule: rules.get(rule, "off")
            for rule in sorted(set(rules) | set(base))
            if rules.get(rule) != base.get(rule)
        }
        for unit, bounds in doc.get("limits", {}).items():
            settings[unit] = f"{bounds.get('min', '')}..{bounds.get('max', '')}"
        if doc["ingress"]["bom"] == "strip-encoded-signature":
            settings["bom"] = "strip"
        keys = sorted(settings, key=lambda key: key.encode("ascii"))
        tail = ",".join(f"{key}={settings[key]}" for key in keys)
        return f"{profile}:{packs}" + (f":{tail}" if tail else "")

    if doc["field"] is not None:
        if rules != FIELD_RULES[doc["field"]]:
            raise ValueError("a named field must have its definition's rules")
        return body(doc["field"], rules)
    candidates = [body("custom", {})]
    candidates += [body(token, FIELD_RULES[field]) for token, field in COMPRESSION_BASES.items()]
    # The shortest complete string wins. Equal lengths go to the first in ASCII order.
    return min(candidates, key=lambda text: (len(text), text.encode("ascii")))


def policy_string_examples(edition_sha256):
    prose, label = FIELD_RULES["prose@1"], FIELD_RULES["label@1"]
    max_int = MAX_INTEGER
    custom_rules = {"bidi-controls@1": "reject", "controls@1": "reject", "non-nfc@1": "repair"}
    prose_without_paste_debris = {
        **{rule: action for rule, action in prose.items() if rule != "paste-debris@1"},
        "emoji@1": "reject",
    }
    tie_label_prose = {
        **prose,
        "line-end-whitespace@1": "reject",
        "blank@1": "reject",
        "mixed-script-words@1": "reject",
        "repeated-spaces@1": "reject",
    }
    tie_prose_empty = {
        rule: prose[rule]
        for rule in (
            "bidi-controls@1", "controls-except-lf@1", "cr@1", "detached-marks@1", "excessive-marks@1",
            "nonstandard-separators@1", "unassigned@1",
        )
    }
    documents = {
        "prose": ("prose@1", None, ["latin@1"], None, False),
        "label": ("label@1", None, ["latin@1", "greek-limited@1"], {"graphemes": {"max": 80}}, False),
        "custom": (None, custom_rules, None, {"bytes": {"max": 96}, "graphemes": {"min": 1}}, False),
        "unnamed-prose": (None, prose, ["latin@1"], None, False),
        "unnamed-label": (None, label, None, None, False),
        "base-prose": (
            None, prose_without_paste_debris, ["latin@1", "greek-limited@1"],
            {"graphemes": {"max": 80}}, False,
        ),
        "base-label": (
            None, {rule: action for rule, action in label.items() if rule != "outer-whitespace@1"},
            ["latin@1"], None, False,
        ),
        "base-empty": (None, {"emoji@1": "reject"}, ["cjk-limited@1"], None, False),
        "tie-label-prose": (None, tie_label_prose, None, None, False),
        "tie-prose-empty": (None, tie_prose_empty, None, None, False),
        "empty-rules": (None, {}, None, None, False),
        "explicit-zero": ("prose@1", None, None, {"bytes": {"min": 0}, "utf16": {"min": 0, "max": 0}}, False),
        "maximum-integers": (
            None, {}, None,
            {"bytes": {"min": max_int, "max": max_int}, "scalars": {"max": max_int}}, False,
        ),
        "bom-strip": ("label@1", None, None, None, True),
        "bom-strip-sorted": (
            None, {"bidi-controls@1": "reject", "controls@1": "reject"}, None, None, True,
        ),
        "all-packs": (
            "label@1", None,
            ["latin@1", "greek-limited@1", "cyrillic-limited@1", "cjk-limited@1"], None, False,
        ),
    }
    valid = {}
    for name, (field, rules, packs, limits, bom) in documents.items():
        doc = expanded_policy(edition_sha256, field, rules, packs, limits, bom)
        digest = digest_vector(POLICY_DOMAIN, doc)
        short = policy_string_body(doc)
        valid[name] = {
            "string": f"tp1:{EDITION_ID}:{short}:{digest['sha256'][:16]}",
            "short": short,
            **digest,
        }

    def pinned(name):
        return valid[name]["string"]

    def check(name):
        return pinned(name).rsplit(":", 1)[1]

    head = f"tp1:{EDITION_ID}:"
    prose_check, label_check, custom_check = check("prose"), check("label"), check("custom")
    unnamed_check = check("unnamed-prose")
    all_prose_rules = ",".join(f"{rule}={prose[rule]}" for rule in sorted(prose))
    custom_body = valid["custom"]["short"]
    invalid = {
        # Checksums
        "checksum-changed": (pinned("prose")[:-1] + "e", "ChecksumMismatch"),
        "checksum-after-truncated-settings": (
            pinned("custom").replace(",non-nfc@1=repair", ""), "ChecksumMismatch",
        ),
        "checksum-of-unnamed-policy": (f"{head}prose@1:latin@1:{unnamed_check}", "ChecksumMismatch"),
        "checksum-uppercase": (pinned("prose")[:-16] + prose_check.upper(), "InvalidSyntax"),
        "checksum-too-short": (pinned("prose")[:-1], "InvalidSyntax"),
        "checksum-missing": (f"{head}prose@1:latin@1", "InvalidSyntax"),
        # Version and edition
        "unsupported-version": (f"tp2:{EDITION_ID}:prose@1:latin@1:{prose_check}", "UnsupportedVersion"),
        "unsupported-version-other-bytes": ("tp2:Prose_1~Any", "UnsupportedVersion"),
        "uppercase-marker": (f"TP1:{EDITION_ID}:prose@1:latin@1:{prose_check}", "InvalidSyntax"),
        "edition-missing": (f"tp1:prose@1:latin@1:{prose_check}", "InvalidSyntax"),
        "edition-malformed": (f"tp1:u18.0.0-e18.0-cldr49:prose@1:latin@1:{prose_check}", "InvalidSyntax"),
        "edition-unsupported": (
            f"tp1:u19.0.0-e19.0-cldr50-r1:prose@1:latin@1:{prose_check}", "UnsupportedEdition",
        ),
        # Noncanonical spellings
        "pack-order": (
            f"{head}label@1:latin@1+greek-limited@1:graphemes=..80:{label_check}", "Noncanonical",
        ),
        "setting-order": (
            head + custom_body.replace(
                "bidi-controls@1=reject,bytes=..96", "bytes=..96,bidi-controls@1=reject",
            ) + f":{custom_check}",
            "Noncanonical",
        ),
        "longer-base": (f"{head}custom:latin@1:{all_prose_rules}:{unnamed_check}", "Noncanonical"),
        "leading-zero": (
            f"{head}label@1:greek-limited@1+latin@1:graphemes=..080:{label_check}", "InvalidSyntax",
        ),
        "redundant-override": (f"{head}custom+prose@1:latin@1:cr@1=repair:{unnamed_check}", "RedundantSetting"),
        "redundant-off": (f"{head}custom:any:emoji@1=off:{check('empty-rules')}", "RedundantSetting"),
        "redundant-bom": (f"{head}prose@1:latin@1:bom=text:{prose_check}", "RedundantSetting"),
        "rule-on-named-field": (f"{head}prose@1:latin@1:emoji@1=reject:{prose_check}", "FieldRuleMismatch"),
        "duplicate-pack": (f"{head}prose@1:latin@1+latin@1:{prose_check}", "Duplicate"),
        "duplicate-rule": (
            head + custom_body.replace(
                "bidi-controls@1=reject", "bidi-controls@1=reject,bidi-controls@1=reject",
            ) + f":{custom_check}",
            "Duplicate",
        ),
        "duplicate-limit": (
            f"{head}label@1:greek-limited@1+latin@1:graphemes=..80,graphemes=1..:{label_check}",
            "Duplicate",
        ),
        "empty-settings-section": (f"{head}prose@1:latin@1::{prose_check}", "InvalidSyntax"),
        # Unknown or unavailable definitions
        "unknown-field": (f"{head}prose@9:latin@1:{prose_check}", "UnknownId"),
        "unknown-pack": (f"{head}prose@1:latin@2:{prose_check}", "UnknownId"),
        "unknown-rule": (f"{head}custom:any:emoji@2=reject:{check('base-empty')}", "UnknownId"),
        "unsupported-base": (f"{head}custom+prose@2:latin@1:{unnamed_check}", "InvalidSyntax"),
        "no-repair": (f"{head}custom:any:emoji@1=repair:{check('empty-rules')}", "NoRepair"),
        "invalid-action": (f"{head}custom:any:emoji@1=block:{check('empty-rules')}", "InvalidSyntax"),
        "reserved-member": (f"{head}custom:any:patterns=x:{check('empty-rules')}", "InvalidSyntax"),
        # Limits
        "conflicting-limits": (f"{head}custom:any:bytes=5..4:{check('empty-rules')}", "ConflictingLimits"),
        "integer-out-of-range": (
            f"{head}custom:any:bytes=..{max_int + 1}:{check('empty-rules')}", "IntegerOutOfRange",
        ),
        "empty-bounds": (f"{head}custom:any:bytes=..:{check('empty-rules')}", "InvalidSyntax"),
        # Bytes that shells, URLs and form decoders change
        "trailing-space": (pinned("prose") + " ", "InvalidSyntax"),
        "percent-encoded": (pinned("prose").replace(":", "%3A", 1), "InvalidSyntax"),
        "plus-decoded-as-space": (pinned("label").replace("+", " "), "InvalidSyntax"),
        # Short policies, read against the build's newest edition
        "short-with-checksum": (f"prose@1:latin@1:{prose_check}", "UnexpectedChecksum"),
        "short-settings-with-checksum": (
            f"{valid['label']['short']}:{label_check}", "UnexpectedChecksum",
        ),
        "short-pack-order": ("label@1:latin@1+greek-limited@1:graphemes=..80", "Noncanonical"),
        "short-setting-order": (
            custom_body.replace("bidi-controls@1=reject,bytes=..96", "bytes=..96,bidi-controls@1=reject"),
            "Noncanonical",
        ),
        "short-longer-base": (f"custom:latin@1:{all_prose_rules}", "Noncanonical"),
        "short-redundant-override": ("custom+prose@1:latin@1:cr@1=repair", "RedundantSetting"),
        "short-with-edition": (f"{EDITION_ID}:prose@1:latin@1", "InvalidSyntax"),
        "short-missing-repertoire": ("prose@1", "InvalidSyntax"),
    }
    prose_compact = (
        f'{{"schema":1,"edition":"{EDITION_ID}","field":"prose@1",'
        '"repertoire":{"mode":"packs","packs":["latin@1"]%s}%s}'
    )
    custom_expanded = valid["custom"]["canonical"]
    unformattable = {
        "patterns": prose_compact % ("", ',"patterns":[{}]'),
        "repertoire-additions": prose_compact % (',"additions":["x"]', ""),
        "repertoire-exclusions": prose_compact % (',"exclusions":["x"]', ""),
        "rule-exceptions": custom_expanded.replace(
            '"id":"bidi-controls@1",', '"exceptions":[{}],"id":"bidi-controls@1",', 1,
        ),
    }
    return {
        "valid": valid,
        "invalid": {name: {"string": text, "error": error} for name, (text, error) in invalid.items()},
        "unformattable": {
            name: {"document": document, "error": "UnsupportedExtension"}
            for name, document in unformattable.items()
        },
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
        "policy_strings": policy_string_examples(edition["sha256"]),
    }
    payload = json.dumps(vectors, ensure_ascii=False, sort_keys=True, indent=2)
    args.output.write_bytes((payload + "\n").encode("utf-8"))


if __name__ == "__main__":
    main()
