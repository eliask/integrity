"""Render incidence tables from a `text-inspect facts` summary, and decision and notification
tables from the output of outcomes.mjs.

Writes the complete aggregate table as TSV and replaces the generated tables in the incidence
page. Rates are exact decimal arithmetic on the summary's integer counts. This script does no
Unicode interpretation; every count comes from the Rust inspection or, for decisions and
headlines, from the engine and extension code that outcomes.mjs runs.

    uv run --offline --no-project python -I text-policy/tools/corpus/report.py \\
        --summary text-policy/docs/evidence/corpus/incidence.summary.json \\
        --fixture-results target/corpus/results/fixtures.results.jsonl \\
        --outcomes target/corpus/results/outcomes.jsonl
"""

import argparse
import hashlib
import json
import re
import tomllib
from decimal import ROUND_HALF_EVEN, Decimal
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SOURCES = ROOT / "text-policy/tools/corpus/sources.toml"
EVIDENCE = ROOT / "text-policy/docs/evidence/corpus"
TABLE = re.compile(r"(<!-- BEGIN TABLE: ([a-z-]+) -->\n).*?(\n<!-- END TABLE: \2 -->)", re.S)
OCCURRENCE_PREFIXES = ("rule/", "exempt/", "repertoire/")


def rate(numerator, denominator, scale, places):
    if denominator == 0:
        return ""
    value = Decimal(numerator) * scale / Decimal(denominator)
    return str(value.quantize(Decimal(1).scaleb(-places), rounding=ROUND_HALF_EVEN))


def feature_rows(summary):
    """(stratum, feature, completed samples, scalars, stats) for every nonzero cell."""
    for stratum in summary["strata"]:
        completed = int(stratum["completed"])
        scalars = int(stratum["length"]["scalars"]["total"])
        for feature in stratum["features"]:
            yield stratum["stratum"], feature, completed, scalars


def write_tsv(summary, path):
    header = [
        "stratum",
        "feature",
        "occurrences",
        "affected_samples",
        "completed_samples",
        "scalars",
        "occurrences_per_million_scalars",
        "affected_samples_per_thousand",
        "max_in_one_sample",
        "max_sample",
    ]
    lines = ["\t".join(header)]
    for stratum, feature, completed, scalars in feature_rows(summary):
        occurrences = int(feature["occurrences"])
        affected = int(feature["samples"])
        lines.append(
            "\t".join(
                [
                    stratum,
                    feature["id"],
                    str(occurrences),
                    str(affected),
                    str(completed),
                    str(scalars),
                    rate(occurrences, scalars, Decimal(1_000_000), 1),
                    rate(affected, completed, Decimal(1000), 1),
                    feature["max"],
                    feature["max_sample"],
                ]
            )
        )
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def flores_columns():
    with open(SOURCES, "rb") as file:
        return [member["variety"] for member in tomllib.load(file)["member"]]


def incidence_table(summary, manifest, per_scalars):
    """Rates by FLORES variety for occurrence features, in vocabulary order.

    Per sample: affected samples per thousand, for every feature. Per scalar: occurrences per
    million scalars, for features with an occurrence in some variety.
    """
    columns = flores_columns()
    strata = {stratum["stratum"]: stratum for stratum in summary["strata"]}
    missing = [column for column in columns if column not in strata]
    if missing:
        raise SystemExit(f"summary lacks strata {missing}")
    cells = {}
    for stratum, feature, completed, scalars in feature_rows(summary):
        if stratum not in columns:
            continue
        if per_scalars:
            value = rate(int(feature["occurrences"]), scalars, Decimal(1_000_000), 0)
        else:
            value = rate(int(feature["samples"]), completed, Decimal(1000), 0)
        cells[(feature["id"], stratum)] = value
    ids = [f["id"] for f in manifest["features"] if f["id"].startswith(OCCURRENCE_PREFIXES)]
    if per_scalars:
        ids = [i for i in ids if any((i, c) in cells for c in columns)]
    out = ["| Feature | " + " | ".join(f"`{c}`" for c in columns) + " |"]
    out.append("| --- |" + " ---: |" * len(columns))
    if per_scalars:
        totals = [strata[c]["length"]["scalars"]["total"] for c in columns]
        out.append("| Scalars | " + " | ".join(totals) + " |")
    else:
        out.append("| Sentences | " + " | ".join(strata[c]["completed"] for c in columns) + " |")
    for feature in ids:
        row = [cells.get((feature, column), "") or "·" for column in columns]
        out.append(f"| `{feature}` | " + " | ".join(row) + " |")
    return "\n".join(out)


def fixture_table(results_path):
    """Each project fixture with the rules and exemptions it shows, in vocabulary order."""
    out = ["| Fixture | Rule matches and exemptions |", "| --- | --- |"]
    with open(results_path, encoding="utf-8") as file:
        for line in file:
            result = json.loads(line)
            counts = result.get("counts", {})
            found = [
                f"`{fid.removeprefix('rule/')}` ({n})" if n > 1 else f"`{fid.removeprefix('rule/')}`"
                for fid, n in counts.items()
                if fid.startswith(("rule/", "exempt/"))
            ]
            name = result["id"].removeprefix("fixtures/attention-1/")
            out.append(f"| `{name}` | {', '.join(found) or 'none'} |")
    return "\n".join(out)


FIELDS = ("prose@1", "label@1")
DECISION_ROWS = (("unchanged", "Passed unchanged"), ("repaired", "Passed with repairs"), ("refused", "Refused"))


def read_outcomes(path):
    with open(path, encoding="utf-8") as file:
        return [json.loads(line) for line in file]


def rule_order(manifest):
    """Rule IDs in vocabulary order, then the repertoire, for ordering rows."""
    rules = [f["id"].removeprefix("rule/") for f in manifest["features"] if f["id"].startswith("rule/")]
    return [*rules, "repertoire@1"]


def ordered(ids, order):
    return sorted(ids, key=lambda i: (order.index(i) if i in order else len(order), i))


def count(value):
    return str(value) if value else "·"


def decision_table(outcomes, manifest, columns, repertoire):
    """Sentences per decision, per FLORES variety, for each field. A repaired sentence counts once
    under each repair it needed, and a refused one once under each rule it violates at the check
    that refused it."""
    order = rule_order(manifest)
    out = ["| Decision | " + " | ".join(f"`{c}`" for c in columns) + " |"]
    out.append("| --- |" + " ---: |" * len(columns))
    out.append("| Sentences | " + " | ".join(count(sum(o["variety"] == c for o in outcomes)) for c in columns) + " |")
    for field in FIELDS:
        key = f"{field} {repertoire}"
        tally = {}
        for o in outcomes:
            if o["variety"] not in columns:
                continue
            result = o["fields"][key]
            details = [result["decision"]]
            details += [("repaired", r) for r in result.get("repairs", [])]
            details += [("refused", rule) for rule in result.get("violated", [])]
            for detail in details:
                tally[(detail, o["variety"])] = tally.get((detail, o["variety"]), 0) + 1
        out.append(f"| **`{field}`** |" + " |" * len(columns))
        for decision, label in DECISION_ROWS:
            out.append(f"| {label} | " + " | ".join(count(tally.get((decision, c), 0)) for c in columns) + " |")
            subs = {d[1] for d, _ in tally if isinstance(d, tuple) and d[0] == decision}
            verb = "Repaired by" if decision == "repaired" else "Violates"
            for rule in ordered(subs, order):
                cells = [count(tally.get(((decision, rule), c), 0)) for c in columns]
                out.append(f"| {verb} `{rule}` | " + " | ".join(cells) + " |")
        incomplete = [tally.get(("incomplete", c), 0) for c in columns]
        if any(incomplete):
            out.append("| Could not finish | " + " | ".join(count(n) for n in incomplete) + " |")
    return "\n".join(out)


SHOWN_ROWS = (
    ("warning", "Warns"),
    ("quiet", "Names ordinary typography, no warning"),
    ("plain", "Names only the writing system"),
    ("incomplete", "Could not finish"),
)


def notification_table(outcomes, columns):
    """Sentences per kind of extension headline, per FLORES variety."""
    out = ["| Headline | " + " | ".join(f"`{c}`" for c in columns) + " |"]
    out.append("| --- |" + " ---: |" * len(columns))
    out.append("| Sentences | " + " | ".join(count(sum(o["variety"] == c for o in outcomes)) for c in columns) + " |")
    for shown, label in SHOWN_ROWS:
        cells = [count(sum(o["variety"] == c and o["extension"]["shown"] == shown for o in outcomes)) for c in columns]
        out.append(f"| {label} | " + " | ".join(cells) + " |")
    return "\n".join(out)


def escaped(text):
    """A headline as ASCII, keeping the extension's separator and ellipsis: each other character as
    <XXXX>, so the page shows no right-to-left or invisible text."""
    return "".join(c if c.isascii() or c in "·…" else f"<{ord(c):04X}>" for c in text)


def headline_table(outcomes, columns):
    """Every warning headline over the FLORES sentences, most frequent first. A quoted word,
    which is sentence text, is shown as an ellipsis."""
    seen = {}
    for o in outcomes:
        extension = o["extension"]
        if o["variety"] in columns and extension["shown"] == "warning":
            headline = extension["headline"]
            if extension["word"] is not None:
                headline = headline.replace(extension["word"], "…", 1)
            by_variety = seen.setdefault(headline, {})
            by_variety[o["variety"]] = by_variety.get(o["variety"], 0) + 1
    out = ["| Warning headline | Sentences |", "| --- | --- |"]
    for headline, by_variety in sorted(seen.items(), key=lambda h: (-sum(h[1].values()), h[0])):
        where = ", ".join(f"`{c}` {by_variety[c]}" for c in columns if c in by_variety)
        out.append(f"| `{escaped(headline)}` | {where} |")
    return "\n".join(out)


def fixture_outcome_table(outcomes):
    """Each project fixture's field decisions, any writing system, and extension headline."""

    def decision(result):
        if result["decision"] == "repaired":
            return "repairs " + ", ".join(f"`{r}`" for r in result["repairs"])
        if result["decision"] == "refused":
            return "refuses: " + ", ".join(f"`{r}`" for r in result["violated"])
        return {"unchanged": "passes", "incomplete": "could not finish"}[result["decision"]]

    shown = {"warning": "warns", "quiet": "names", "plain": "names", "incomplete": "could not finish"}
    out = ["| Fixture | `prose@1` | `label@1` | Extension headline |", "| --- | --- | --- | --- |"]
    for o in outcomes:
        if not o["id"].startswith("fixtures/"):
            continue
        name = o["id"].removeprefix("fixtures/attention-1/")
        cells = [decision(o["fields"][f"{field} any"]) for field in FIELDS]
        extension = o["extension"]
        cells.append(f"{shown[extension['shown']]}: `{escaped(extension['headline'])}`")
        out.append(f"| `{name}` | " + " | ".join(cells) + " |")
    return "\n".join(out)


def replace_tables(page, tables):
    text = page.read_text(encoding="utf-8")

    def substitute(match):
        name = match.group(2)
        if name not in tables:
            raise SystemExit(f"{page}: no generator for table {name}")
        return match.group(1) + tables[name] + match.group(3)

    page.write_text(TABLE.sub(substitute, text), encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--summary", required=True, type=Path)
    parser.add_argument("--manifest", type=Path, default=EVIDENCE / "features.manifest.json")
    parser.add_argument("--fixture-results", required=True, type=Path)
    parser.add_argument("--outcomes", required=True, type=Path, help="output of outcomes.mjs")
    parser.add_argument("--tsv", type=Path, default=EVIDENCE / "incidence.tsv")
    parser.add_argument("--page", type=Path, default=EVIDENCE / "incidence.md")
    args = parser.parse_args()
    summary = json.loads(args.summary.read_text(encoding="utf-8"))
    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
    if summary["format"] != "inspection-summary-experimental-1":
        raise SystemExit("not an inspection summary")
    domain = b"text-policy-inspection-features-experimental-2\0"
    digest = hashlib.sha256(domain + args.manifest.read_bytes().rstrip(b"\n")).hexdigest()
    if digest != summary["feature_digest"]:
        raise SystemExit(f"{args.manifest} is not the vocabulary the summary was counted with")
    outcomes = read_outcomes(args.outcomes)
    columns = flores_columns()
    latin = [c for c in columns if c.endswith("_Latn")]
    write_tsv(summary, args.tsv)
    replace_tables(
        args.page,
        {
            "incidence": incidence_table(summary, manifest, per_scalars=False),
            "prevalence": incidence_table(summary, manifest, per_scalars=True),
            "fixtures": fixture_table(args.fixture_results),
            "decisions": decision_table(outcomes, manifest, columns, "any"),
            "decisions-latin": decision_table(outcomes, manifest, latin, "latin-text@1"),
            "notifications": notification_table(outcomes, columns),
            "warnings": headline_table(outcomes, columns),
            "fixture-outcomes": fixture_outcome_table(outcomes),
        },
    )


if __name__ == "__main__":
    main()
