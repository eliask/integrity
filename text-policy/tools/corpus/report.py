"""Render incidence tables from a `text-inspect facts` summary.

Writes the complete aggregate table as TSV and replaces the generated tables in the incidence
page. Rates are exact decimal arithmetic on the summary's integer counts. This script does no
Unicode interpretation; every count comes from the Rust inspection.

    uv run --offline --no-project python -I text-policy/tools/corpus/report.py \\
        --summary text-policy/docs/evidence/corpus/incidence.summary.json \\
        --fixture-results target/corpus/results/fixtures.results.jsonl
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
    parser.add_argument("--tsv", type=Path, default=EVIDENCE / "incidence.tsv")
    parser.add_argument("--page", type=Path, default=EVIDENCE / "incidence.md")
    args = parser.parse_args()
    summary = json.loads(args.summary.read_text(encoding="utf-8"))
    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
    if summary["format"] != "inspection-summary-experimental-1":
        raise SystemExit("not an inspection summary")
    domain = b"text-policy-inspection-features-experimental-1\0"
    digest = hashlib.sha256(domain + args.manifest.read_bytes().rstrip(b"\n")).hexdigest()
    if digest != summary["feature_digest"]:
        raise SystemExit(f"{args.manifest} is not the vocabulary the summary was counted with")
    write_tsv(summary, args.tsv)
    replace_tables(
        args.page,
        {
            "incidence": incidence_table(summary, manifest, per_scalars=False),
            "prevalence": incidence_table(summary, manifest, per_scalars=True),
            "fixtures": fixture_table(args.fixture_results),
        },
    )


if __name__ == "__main__":
    main()
