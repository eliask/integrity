"""Print Markdown tables from summary.jsonl: tables.py SUMMARY."""
import json
import sys
from collections import defaultdict

rows = [json.loads(line) for line in open(sys.argv[1])]
by = defaultdict(dict)
for r in rows:
    by[(r["experiment"], r["label"])][r["build"]] = r


def n(row, key):
    return f'{row["counts"].get(key, 0)}/{row["valid"]}'


def buffers(row):
    """Non-empty edit buffers afterwards, escaped for a Markdown table."""
    seen = {b: c for b, c in row.get("buffers", {}).items() if b}
    return ", ".join(f'`{b}` {c}/{row["valid"]}' for b, c in seen.items()).replace("|", "\\|")


def labels(experiment):
    return [label for (e, label) in by if e == experiment]


def invalid(experiment):
    return sum(r["invalid"] for (e, _), builds in by.items() if e == experiment
               for r in builds.values())


if labels("leak"):
    print("## leak\n")
    print("| Widget before `sleep 30` | Build | ^Z suspended it | ^\\ quit it "
          "| VSUSP undefined | VQUIT undefined | IXON on |")
    print("| --- | --- | --- | --- | --- | --- | --- |")
    for label in labels("leak"):
        if not label.endswith("^Z"):
            continue
        widget = label.removesuffix(", then ^Z")
        for build, z in by[("leak", label)].items():
            q = by[("leak", widget + ", then ^\\")][build]
            print(f"| {widget} | {build} | {n(z, 'key_worked')} | {n(q, 'key_worked')} "
                  f"| {n(z, 'cmd.susp_undef')} | {n(q, 'cmd.quit_undef')} "
                  f"| {n(z, 'cmd.ixon')} |")
    print(f"\ninvalid trials, retried: {invalid('leak')}\n")

for experiment, title in (("typeahead", "Busy, then typed `echo R\"\"AN` CR and ^C"),
                          ("prompt", "Paste at the prompt"),
                          ("widget-paste", "Paste while a widget runs `sleep 3`")):
    if not labels(experiment):
        continue
    first = by[(experiment, labels(experiment)[0])]
    builds = list(first)
    print(f"## {experiment}\n")
    print(f"| {title} | " + " | ".join(f"{b} ran" for b in builds) + " | Left in the edit buffer |")
    print("| --- | " + " | ".join("---" for _ in builds) + " | --- |")
    for label in labels(experiment):
        cells, left = [], []
        for b in builds:
            row = by[(experiment, label)][b]
            cell = n(row, "ran")
            if row["counts"].get("ran_after_next_key"):
                cell += f", after the next key {n(row, 'ran_after_next_key')}"
            if row["counts"].get("tail_ran"):
                cell += f", without its first letter {n(row, 'tail_ran')}"
            cells.append(cell)
            if buffers(row):
                left.append(f"{b}: {buffers(row)}")
        print(f"| {label} | " + " | ".join(cells) + f" | {'; '.join(left) or 'nothing'} |")
    print(f"\ninvalid trials, retried: {invalid(experiment)}\n")
