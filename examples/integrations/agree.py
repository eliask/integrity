"""Check that every library prototype reported the same thing for every case of the shared field
table, and that it is what the table expects: the accepted text of a pass, and each violation's
ID, line, column and byte range of a refusal.

    python -I agree.py REPO RESULTS
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

MESSAGE = re.compile(r"(?:(\d+):(\d+) \(bytes (\d+)-(\d+)\): )?.* \[([^\]]+)\]")


def summary(path: list[int], message: str) -> str:
    """`ID LINE:COLUMN START-END`, `ID`, or either after `INDEX: ` for a list item."""
    found = MESSAGE.fullmatch(message)
    if found is None:
        return f"unreadable message: {message!r}"
    line, column, start, end, rule = found.groups()
    text = rule if line is None else f"{rule} {line}:{column} {start}-{end}"
    return "".join(f"{index}: " for index in path) + text


def main(repo: Path, results: Path) -> int:
    cases = json.loads((repo / "examples/integrations/fields/cases.json").read_text(encoding="utf-8"))
    ids = [f"{case['field']}/{case['case']}" for case in cases]
    reports = {
        path.stem: [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        for path in sorted(results.glob("*.jsonl"))
    }
    problems = []
    if not reports:
        problems.append(f"no results in {results}")
    reference_name, reference = next(iter(reports.items()), ("", []))
    for name, lines in reports.items():
        if [line["case"] for line in lines] != ids:
            problems.append(f"{name}: the cases differ from the table's")
            continue
        for mine, theirs in zip(lines, reference):
            if mine != theirs:
                problems.append(f"{name} and {reference_name} differ on {mine['case']}:\n  {mine}\n  {theirs}")
    for case, line in zip(cases, reference):
        label = f"{case['field']}/{case['case']}"
        if case["outcome"] != line["outcome"]:
            problems.append(f"{label}: expected {case['outcome']}, got {line}")
        elif case["outcome"] == "pass" and line["value"] != case["text"]:
            problems.append(f"{label}: expected {case['text']!r}, got {line['value']!r}")
        elif case["outcome"] == "refuse":
            got = [summary(error["path"], message) for error in line["errors"] for message in error["messages"]]
            if got != case["violations"]:
                problems.append(f"{label}: expected {case['violations']}, got {got}")
        if case["field"] == "password" and line["outcome"] == "pass" and line["value"] != case["input"]:
            problems.append(f"{label}: a password was changed")
    for problem in problems:
        print(problem, file=sys.stderr)
    passes = sum(line["outcome"] == "pass" for line in reference)
    verdict = "the same in every library and as the table expects" if not problems else f"{len(problems)} problem{'s' if len(problems) > 1 else ''}"
    print(f"agreement: {len(ids)} cases ({passes} passes, {len(ids) - passes} refusals) in {len(reports)} libraries ({', '.join(reports)}): {verdict}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]), Path(sys.argv[2])))
