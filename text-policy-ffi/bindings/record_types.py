"""One source for the record types of the Python and JavaScript bindings, and their check.

The Python binding declares the admission and inspection records as TypedDicts. This script
writes the JavaScript declarations of the same records into text-policy.d.ts, between its
generated markers, and checks records that C, Python and JavaScript return against the types:

    python record_types.py write          # rewrite the generated part of text-policy.d.ts
    python record_types.py check          # exit 1 if text-policy.d.ts is out of date
    python record_types.py records FILE   # check a JSON list of {"shape": ..., "record": ...}

A record is checked strictly: every required member present, no member the type lacks, and each
value of its declared type, a bool never standing in for an int. The binding tests run the check
on records from every binding.
"""

from __future__ import annotations

import json
import sys
import types
import typing
from pathlib import Path
from typing import Any, Literal, Union

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "python"))
import text_policy as tp  # noqa: E402

DTS = HERE / "js/text-policy.d.ts"
BEGIN = "// BEGIN RECORDS: written by record_types.py from text_policy.py; do not edit by hand.\n"
END = "// END RECORDS\n"

# The records, in the order the declarations list them. Every TypedDict and alias the binding
# exports is here (`names_cover_the_binding` checks it), so a new record cannot be left out.
RECORDS = [
    "Unit",
    "Counts",
    "Ingress",
    "ExactLocation",
    "DisjointLocation",
    "CoveringLocation",
    "WholeFieldLocation",
    "Location",
    "Source",
    "Repair",
    "Match",
    "RuleReason",
    "RepertoireReason",
    "RepairConflictReason",
    "LimitReason",
    "InvalidEncodingReason",
    "Reason",
    "CheckStage",
    "RepairStage",
    "Stage",
    "RuleSubject",
    "RepertoireSubject",
    "LimitSubject",
    "EncodingSubject",
    "Subject",
    "SubjectCount",
    "Violation",
    "Diagnostic",
    "Feature",
    "Occurrence",
    "Character",
    "ScalarFact",
    "Script",
    "ScriptSet",
    "KeptOccurrences",
    "KeptCharacters",
    "KeptScalars",
    "ReviewScalar",
    "KeptReviewScalars",
    "ReviewLetter",
    "KeptReviewLetters",
    "ReviewWord",
    "ReviewCodePageReadings",
    "ReviewPossibleBytes",
    "ReviewTags",
    "ReviewLocation",
    "KeptReviewLocations",
    "ReviewClass",
    "ReviewReason",
    "ReviewLayoutDeparture",
    "KeptReviewLayoutDepartures",
    "ReviewLayoutConvention",
    "ReviewRule",
    "Bounds",
    "PolicySettings",
    "FindingReason",
    "EditedCharacter",
    "Finding",
    "Findings",
    "Change",
    "CheckMessage",
    "FieldViolation",
    "TransformEdit",
    "TransformStep",
    "TransformHistory",
    "CatalogueCheck",
    "CatalogueEdition",
    "CataloguePack",
    "CataloguePreset",
    "CatalogueReason",
    "CatalogueReviewReason",
    "CatalogueRule",
    "CatalogueUnit",
    "Catalogue",
]


def is_typed_dict(value: object) -> bool:
    return isinstance(value, type) and typing.is_typeddict(value)


def is_union(value: object) -> bool:
    return typing.get_origin(value) in (Union, types.UnionType)


def names_cover_the_binding() -> list[str]:
    """The binding's exported TypedDicts and aliases that RECORDS leaves out."""
    exported = [
        name
        for name in tp.__all__
        if is_typed_dict(getattr(tp, name))
        or is_union(getattr(tp, name))
        or typing.get_origin(getattr(tp, name)) is Literal
    ]
    return sorted(set(exported) - set(RECORDS))


def aliases() -> dict[object, str]:
    """Each alias's type, by which a resolved annotation is written back as the alias's name."""
    return {getattr(tp, name): name for name in RECORDS if not is_typed_dict(getattr(tp, name))}


# JavaScript declarations ---------------------------------------------------------------------


def ts(annotation: object, named: dict[object, str], top: object = None) -> str:
    """`annotation` in TypeScript, with every record and alias by its name."""
    if annotation is not top and annotation in named:
        return named[annotation]
    if is_typed_dict(annotation):
        return annotation.__name__  # type: ignore[union-attr]
    if annotation is str:
        return "string"
    if annotation is int:
        return "number"
    if annotation is bool:
        return "boolean"
    if annotation is type(None):
        return "null"
    origin, args = typing.get_origin(annotation), typing.get_args(annotation)
    if origin is Literal:
        return " | ".join(json.dumps(arg) for arg in args)
    if is_union(annotation):
        return " | ".join(ts(arg, named) for arg in args)
    if origin is list:
        (item,) = args
        inner = ts(item, named)
        return f"({inner})[]" if " | " in inner else f"{inner}[]"
    if origin is dict:
        key, value = args
        if key is str:
            return f"Record<string, {ts(value, named)}>"
        return f"Partial<Record<{ts(key, named)}, {ts(value, named)}>>"
    raise TypeError(f"no TypeScript spelling for {annotation!r}")


def first_line(doc: str | None) -> str:
    return " ".join((doc or "").strip().split("\n\n")[0].split())


def declarations() -> str:
    """The generated part of text-policy.d.ts."""
    named = aliases()
    out = [BEGIN]
    for name in RECORDS:
        value = getattr(tp, name)
        if is_typed_dict(value):
            doc = first_line(value.__doc__)
            if doc:
                out.append(f"/** {doc} */\n")
            out.append(f"export interface {name} {{\n")
            hints = typing.get_type_hints(value)
            for member in sorted(hints):
                optional = "?" if member in value.__optional_keys__ else ""
                out.append(f"  {member}{optional}: {ts(hints[member], named)};\n")
            out.append("}\n")
        else:
            out.append(f"export type {name} = {ts(value, named, top=value)};\n")
    out.append(END)
    return "".join(out)


def updated(text: str) -> str:
    """`text`, the declarations file, with its generated part written again."""
    start, end = text.index(BEGIN), text.index(END) + len(END)
    return text[:start] + declarations() + text[end:]


# Checking records ----------------------------------------------------------------------------


def errors(value: object, annotation: object, path: str = "$") -> list[str]:
    """Where `value` is not of type `annotation`, strictly."""
    if is_typed_dict(annotation):
        if not isinstance(value, dict):
            return [f"{path}: {annotation.__name__} must be an object, got {value!r}"]  # type: ignore[union-attr]
        hints = typing.get_type_hints(annotation)
        found = [f"{path}: unknown member {key!r}" for key in value if key not in hints]
        found += [f"{path}: missing {key!r}" for key in annotation.__required_keys__ if key not in value]  # type: ignore[union-attr]
        for key, member in hints.items():
            if key in value:
                found += errors(value[key], member, f"{path}.{key}")
        return found
    if annotation is bool:
        return [] if isinstance(value, bool) else [f"{path}: expected a boolean, got {value!r}"]
    if annotation is int:
        ok = isinstance(value, int) and not isinstance(value, bool)
        return [] if ok else [f"{path}: expected an integer, got {value!r}"]
    if annotation is str:
        return [] if isinstance(value, str) else [f"{path}: expected a string, got {value!r}"]
    if annotation is type(None):
        return [] if value is None else [f"{path}: expected null, got {value!r}"]
    origin, args = typing.get_origin(annotation), typing.get_args(annotation)
    if origin is Literal:
        return [] if value in args and isinstance(value, str) else [f"{path}: {value!r} is not one of {args}"]
    if is_union(annotation):
        each = [errors(value, arg, path) for arg in args]
        if any(not found for found in each):
            return []
        # Report against the variant whose `kind` or `stage` matches, when one does.
        for arg, found in zip(args, each):
            if is_typed_dict(arg) and isinstance(value, dict):
                hints = typing.get_type_hints(arg)
                tags = [key for key in ("kind", "stage") if typing.get_origin(hints.get(key)) is Literal]
                if tags and all(value.get(key) in typing.get_args(hints[key]) for key in tags):
                    return found
        return [f"{path}: {value!r} matches none of {annotation}"]
    if origin is list:
        if not isinstance(value, list):
            return [f"{path}: expected an array, got {value!r}"]
        return [error for i, item in enumerate(value) for error in errors(item, args[0], f"{path}[{i}]")]
    if origin is dict:
        if not isinstance(value, dict):
            return [f"{path}: expected an object, got {value!r}"]
        return [
            error
            for key, item in value.items()
            for error in errors(key, args[0], f"{path} key") + errors(item, args[1], f"{path}.{key}")
        ]
    raise TypeError(f"cannot check {annotation!r}")


def kept(item: object) -> type:
    """The JSON form of a kept list of `item`: `{"items": [...], "total": N, "truncated": B}`."""
    return typing.TypedDict(f"Kept{getattr(item, '__name__', 'Item')}", {"items": list[item], "total": int, "truncated": bool})  # type: ignore[valid-type,operator]


# The records each call returns, in their JSON form: what `tp_admission_json`,
# `tp_inspection_json` and `tp_cleaning_json` write, `dataclasses.asdict` of a Python result less
# `text`, `proposed` and `admission`, and `JSON.stringify` of a JavaScript result less `outcome`,
# `text`, `proposed` and `admission`. A cleaning's admission is checked as a pass or a refusal. A
# refusal's `diagnostic` is absent from the C record unless asked for, and None or null in the
# bindings when not kept; its `descriptions` come only from the bindings.
SHAPES: dict[str, type] = {
    "pass": typing.TypedDict("Pass", {"counts": tp.Counts, "ingress": tp.Ingress, "repairs": list[tp.Repair]}),
    "refusal": typing.TypedDict(
        "Refusal",
        {
            "at": tp.Stage,
            "counts": list[tp.SubjectCount],
            "diagnostic": typing.NotRequired[tp.Diagnostic | None],
            "findings": typing.NotRequired[tp.Findings | None],
            "descriptions": typing.NotRequired[list[str] | None],
            "ingress": tp.Ingress,
            "violations": kept(tp.Violation),
        },
    ),
    "inspection": typing.TypedDict(
        "Inspected",
        {
            "characters": tp.KeptCharacters,
            "counts": tp.Counts,
            "features": list[tp.Feature],
            "format": str,
            "ingress": tp.Ingress,
            "occurrences": tp.KeptOccurrences,
            "scalars": tp.KeptScalars | None,
            "scripts": list[tp.ScriptSet],
        },
    ),
    "invalid_encoding": typing.TypedDict(
        "Malformed",
        {
            "error": tp.InvalidEncodingReason.__annotations__["error"],
            "format": str,
            "ingress": tp.Ingress,
            "location": tp.ExactLocation,
        },
    ),
    "cleaning": typing.TypedDict(
        "Cleaning", {"changes": list[tp.Change] | None, "history": tp.TransformHistory, "ingress": tp.Ingress}
    ),
    "malformed_input": typing.TypedDict(
        "MalformedInput",
        {"error": tp.InvalidEncodingReason.__annotations__["error"], "ingress": tp.Ingress, "location": tp.ExactLocation},
    ),
    "settings": tp.PolicySettings,
    "findings": tp.Findings,
    "catalogue": tp.Catalogue,
}


def check_records(entries: list[dict[str, Any]]) -> list[str]:
    """The errors of each `{"shape": ..., "record": ...}` entry, labelled with its index."""
    return [f"record {i} ({entry['shape']}): {error}" for i, entry in enumerate(entries) for error in errors(entry["record"], SHAPES[entry["shape"]])]


def self_test() -> None:
    def require_error(errs: list[str], needle: str, case: str) -> None:
        if not any(needle in err for err in errs):
            raise SystemExit(f"self-test: {case}: expected error containing {needle!r}, got {errs!r}")

    ok = errors({"bytes": 1, "scalars": 1, "utf16_units": 1, "graphemes": 1}, tp.Counts)
    if ok:
        raise SystemExit(f"self-test: valid Counts failed: {ok!r}")
    require_error(
        errors({"bytes": True, "scalars": 1, "utf16_units": 1, "graphemes": 1}, tp.Counts),
        "expected an integer",
        "bool as int",
    )
    require_error(
        errors({"bytes": 1, "scalars": 1, "utf16_units": 1}, tp.Counts),
        "missing 'graphemes'",
        "missing field",
    )
    require_error(
        errors({"bytes": 1, "scalars": 1, "utf16_units": 1, "graphemes": 1, "extra": 0}, tp.Counts),
        "unknown member 'extra'",
        "unknown field",
    )
    current = DTS.read_text(encoding="utf-8")
    tampered = current.replace(BEGIN, BEGIN + "export interface Bogus { x: number; }\n", 1)
    if updated(tampered) == tampered:
        raise SystemExit("self-test: updated() did not detect tampered declarations")
    print("record_types.py self-test passed.")


def main(argv: list[str]) -> int:
    match argv:
        case ["--self-test"]:
            self_test()
            return 0
        case ["write"]:
            DTS.write_text(updated(DTS.read_text(encoding="utf-8")), encoding="utf-8")
            return 0
        case ["check"]:
            left_out = names_cover_the_binding()
            stale = DTS.read_text(encoding="utf-8") != updated(DTS.read_text(encoding="utf-8"))
            if left_out:
                print(f"record_types.py RECORDS leaves out {left_out}", file=sys.stderr)
            if stale:
                print("text-policy.d.ts is out of date: run record_types.py write", file=sys.stderr)
            return int(bool(left_out or stale))
        case ["records", path]:
            found = check_records(json.loads(Path(path).read_text(encoding="utf-8")))
            for error in found[:20]:
                print(error, file=sys.stderr)
            return int(bool(found))
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
