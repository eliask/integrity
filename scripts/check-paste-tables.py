"""Generate paste comparisons and keep the upstream report index in sync."""

import argparse
import gzip
import importlib.util
import json
import re
import subprocess
import sys
import tomllib
from collections import Counter, defaultdict
from difflib import unified_diff
from functools import lru_cache
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent
EVIDENCE = ROOT / "paste/evidence"
COMMAND = "uv run --offline --no-project python -I scripts/check-paste-tables.py"
MARKER = re.compile(r"^<!-- (BEGIN|END) TABLE: ([a-z-]+) -->$", re.MULTILINE)
FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
TABLE_SEPARATOR = re.compile(r" {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*")
LINK = r"\[(?!\s*\])[^][\n]+\](?:\[[^][\s]+\]|\([^()\s]+\))"
EVIDENCE_LINKS = re.compile(rf"{LINK}(?: · {LINK})*")
RAW_RATE = re.compile(r"\d\s*/\s*[+-]?\d")


def load(name):
    with (ROOT / "paste/data" / f"{name}.toml").open("rb") as file:
        return tomllib.load(file)


def check_cells(headers, rows):
    for row in [headers, *rows]:
        if any(re.search(r"[\x00-\x1f\x7f-\x9f|]", cell) for cell in row):
            raise ValueError(f"table cells must be single lines without raw controls or pipes: {row}")


def markdown_entries(headers, rows, *, inline=False):
    """Render rows keyed by their first cell as a list with bold labels. Prose cells wrap into narrow
    strips in a GitHub table, so the pages that readers outside the project use give each row its own entry,
    on one line when `inline` is set and the values are short."""
    check_cells(headers, rows)
    lines = []
    for key, *cells in rows:
        if len(headers) == 2:
            lines.append(f"- **{key}**: {cells[0]}")
            continue
        if inline:
            groups = {}
            for header, cell in zip(headers[1:], cells):
                groups.setdefault(cell, []).append(header)
            for cell, names in groups.items():
                names[1:] = [name[0].lower() + name[1:] for name in names[1:]]
            lines.append(f"- **{key}**. " + " ".join(
                f"{', '.join(names[:-2] + [' and '.join(names[-2:])])}: {cell}." for cell, names in groups.items()))
            continue
        lines.append(f"- **{key}**")
        lines.extend(f"  - **{header}.** {cell}" for header, cell in zip(headers[1:], cells) if cell.strip())
    return "\n".join(lines)


def markdown_table(headers, rows, numeric=()):
    check_cells(headers, rows)

    columns = [index for index, _ in enumerate(headers) if any(row[index].strip() for row in rows)]
    alignment = ["---:" if header in numeric else "---" for header in headers]
    return "\n".join([
        "| " + " | ".join(row[index] for index in columns) + " |"
        for row in [headers, alignment, *rows]
    ])


def prose(value, field):
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{field} must be nonempty text")
    if RAW_RATE.search(value):
        raise ValueError(f"{field} must store trial rates as ran and valid counts")
    return value


def positive_integer(value, field):
    if type(value) is not int or value < 1:
        raise ValueError(f"{field} must be a positive integer")
    return value


def trial_rate(value, field, expected_valid=None):
    if not isinstance(value, dict) or value.keys() != {"ran", "valid"}:
        raise ValueError(f"{field} must contain ran and valid trial counts")
    ran = value["ran"]
    valid = positive_integer(value["valid"], f"{field}.valid")
    if type(ran) is not int or not 0 <= ran <= valid:
        raise ValueError(f"{field}.ran must be an integer from 0 to {valid}")
    if expected_valid is not None and valid != expected_valid:
        raise ValueError(f"{field}.valid must match the runs per case ({expected_valid})")
    return f"{ran}/{valid}"


def measured_prose(value, field):
    if not isinstance(value, dict) or value.keys() != {"text", "trials"}:
        raise ValueError(f"{field} must contain text and trial counts")
    parts = prose(value["text"], f"{field}.text").split("{}")
    trials = value["trials"]
    if not isinstance(trials, list) or not trials or len(parts) != len(trials) + 1:
        raise ValueError(f"{field} needs one {{}} placeholder for each trial rate")
    rates = [trial_rate(trial, f"{field}.trials[{index}]") for index, trial in enumerate(trials, 1)]
    return "".join(part + rate for part, rate in zip(parts[:-1], rates)) + parts[-1]


def prose_results(results, field):
    return {key: prose(value, f"{field}.{key}") for key, value in results.items()}


def trial_results(results, field):
    return {key: trial_rate(value, f"{field}.{key}") for key, value in results.items()}


def guard_results(results, field):
    runs = positive_integer(results["runs"], f"{field}.runs")
    return {"runs": str(runs), **{
        key: trial_rate(results[key], f"{field}.{key}", runs) for key in ("prompt", "cat")
    }}


def measured_results(results, field):
    return {key: measured_prose(value, f"{field}.{key}") for key, value in results.items()}


def font_results(results, field):
    count = positive_integer(results["count"], f"{field}.count")
    return {"count": f"{count} each", **{
        key: prose(results[key], f"{field}.{key}") for key in ("names", "text")
    }}


def evidence_links(value, field):
    if not isinstance(value, str) or not EVIDENCE_LINKS.fullmatch(value):
        raise ValueError(f"{field} must contain Markdown evidence links")


def comparison(table, leading, properties, *, discussion=False, sources=False, numeric=(),
               render_results=prose_results, entries=False):
    headers = [header for header, _ in leading] + list(properties.values())
    if discussion:
        headers.append("Prior discussion")
    if sources:
        headers.append("Sources")
    shared_evidence = table.get("evidence")
    if "evidence" in table:
        evidence_links(shared_evidence, "shared evidence")
    rows = []
    for row in table["rows"]:
        context = table | row
        for field in ("subject", "revision", "configuration"):
            prose(context.get(field), field)
        case = f"{context['subject']} {context['revision']}, {context['configuration']}"
        results = row["results"]
        if not isinstance(results, dict) or results.keys() != properties.keys():
            raise ValueError(f"{case} needs results for {', '.join(properties)}")
        results = render_results(results, case)
        evidence = row.get("evidence")
        if sources or isinstance(evidence, str):
            evidence_links(evidence, f"{case} evidence")
        elif "evidence" in row:
            if not isinstance(evidence, dict) or not evidence or evidence.keys() - properties.keys():
                raise ValueError(f"{case} evidence must name one or more results")
            for key, link in evidence.items():
                evidence_links(link, f"{case} evidence for {key}")
        elif not shared_evidence:
            raise ValueError(f"{case} needs evidence")

        cells = [formatter(context) for _, formatter in leading]
        for key in properties:
            link = evidence.get(key) if isinstance(evidence, dict) else None
            cells.append(f"{results[key]} {link}" if link else results[key])
        if discussion:
            cells.append(row.get("discussion", ""))
        if sources:
            cells.append(evidence)
        elif isinstance(evidence, str):
            cells[-1] += f" {evidence}"
        rows.append(cells)
    if not rows:
        raise ValueError("comparison table has no records")
    rendered = markdown_entries(headers, rows) if entries else markdown_table(headers, rows, numeric)
    if shared_evidence:
        rendered += "\n\n" + shared_evidence
    return rendered


def subject_revision(row):
    return f"{row['subject']} {row['revision']}"


def with_configuration(row):
    return f"{subject_revision(row)}, {row['configuration']}"


def configuration(row):
    return row["configuration"]


PASTE_ACTIONS = {"clipboard": "Clipboard", "primary": "Middle-click", "drop": "Text drop"}
SIGNAL_KEYS = {3: "Ctrl+C", 28: "Ctrl+backslash", 26: "Ctrl+Z"}
FRAME = (b"\x1b[200~", b"\x1b[201~")


def json_rows(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as file:
        for line in file:
            yield json.loads(line)


def signal_changes(capture):
    delivered = bytes.fromhex(capture["delivered_hex"])
    if delivered in (b"", b"".join(FRAME)):
        return None
    outcomes = []
    for code in SIGNAL_KEYS:
        tag = f"c{code:02x}".encode()
        if not (match := re.search(b"<" + tag + b">(.*?)</" + tag + b">", delivered, re.DOTALL)):
            raise ValueError(f"{capture['terminal']} {capture['action']}: missing tag {tag.decode()}")
        outcomes.append({
            bytes([code]): "Passed through", b" ": "Spaces", b"": "Removed",
            chr(0x2400 + code).encode(): "Visible symbols",
        }[match[1]])
    return tuple(outcomes)


def capture_cells(path, group_field):
    cells = defaultdict(set)
    for row in json_rows(path):
        key = (row["terminal"], row[group_field], row["action"], row["bracketed_paste_mode"])
        cells[key].add(signal_changes(row))
    return dict(cells)


def gesture_outcome(captures, key):
    outcomes = captures[key] - {None}
    if not outcomes:
        return "No text delivered"
    if len(outcomes) != 1:
        raise ValueError(f"Different delivered signal bytes for {key}: {outcomes}")
    changes, = outcomes
    if len(set(changes)) == 1:
        return changes[0]
    by_change = defaultdict(list)
    for key, change in zip(SIGNAL_KEYS.values(), changes):
        by_change[change].append(key)
    return ", ".join(f"{' and '.join(keys)} {change.lower()}" for change, keys in by_change.items())


def terminal_gestures(table):
    matrix = capture_cells(EVIDENCE / table["matrix"], "package_version")
    settings = capture_cells(EVIDENCE / table["settings"], "setting")
    rows = []
    recorded = defaultdict(set)
    for terminal, version, _, _ in matrix:
        recorded[terminal].add(version)
    listed = set()
    for record in table["rows"]:
        if "terminal" not in record:
            cells = [f"[{record['result']}][ghostty]" for _ in PASTE_ACTIONS]
            rows.append([record["subject"], *cells, f"[{record['setting']}][ghostty-advisory]"])
            continue
        terminal = record["terminal"]
        if terminal in listed or len(recorded[terminal]) != 1:
            raise ValueError(f"{terminal}: expected one row and one measured version")
        version, = recorded[terminal]
        listed.add(terminal)
        filtered = {}
        if profile := record.get("filter_setting"):
            for action in PASTE_ACTIONS:
                off, on = (gesture_outcome(settings, (terminal, profile, action, mode)) for mode in ("off", "on"))
                if off == on and off in {"Spaces", "Visible symbols", "Removed"}:
                    filtered[action] = off.lower()
            if not filtered:
                raise ValueError(f"{terminal}: no gesture filters all three controls with {profile}")
            scope = ("all three gestures" if len(filtered) == 3
                     else " and ".join(PASTE_ACTIONS[action].lower() for action in filtered))
            setting = f"{record.get('setting', 'Yes')}, {scope}"
        else:
            setting = record["setting"]
        cells = []
        for action in PASTE_ACTIONS:
            off, on = (gesture_outcome(matrix, (terminal, version, action, mode)) for mode in ("off", "on"))
            result = off if off == on else f"Off: {off.lower()}. On: {on}."
            if prompt := record.get("prompt", {}).get(action):
                result = prompt.format(delivery=result.lower(), filtered=filtered.get(action))
            cells.append(f"[{result}][gui-terminals]")
        setting_link = f"../mitigations/terminals.md#{record['settings_section']}"
        rows.append([f"{record['subject']} {version}", *cells, f"[{setting}]({setting_link})"])
    if listed != recorded.keys():
        raise ValueError(f"Missing measured terminals: {sorted(recorded.keys() - listed)}")
    return markdown_entries(["Terminal", *PASTE_ACTIONS.values(), "Filtering setting"], rows, inline=True)


MATRIX_STATUSES = {"pass", "fail", "refused", "inconclusive", "invalid", "n/a"}


def suite_cells(paths, order):
    cells = defaultdict(list)
    for path in paths:
        for row in json_rows(path):
            if row["status"] not in MATRIX_STATUSES:
                raise ValueError(f"{path.name}: unexpected status {row['status']!r}")
            # A route cell pools Bash and zsh; it must never pool two builds of one shell.
            if row.get("shell_build"):
                raise ValueError(f"{path.name}: {row['case']} has a shell build; list it in a [[shells]] table")
            if row["case"] not in order:
                order.append(row["case"])
            cells[(row["case"], row["route"])].append(row)
    return cells


def matrix_rows(paths, reruns=()):
    """Rows of a suite run, grouped by cell, with every cell's attempts complete and unique. A cell
    in a rerun file replaces the whole cell of the main run, with the same entries and shells. A
    rerun file can cover the routes of several tables; each table takes the cells of its own routes,
    and must take at least one from each rerun file it lists. Two rerun files cannot replace the
    same cell."""
    order = []
    cells = suite_cells(paths, order)
    routes = {route for _, route in cells}
    replaced = {}
    for path in reruns:
        taken = 0
        for key, rows in suite_cells([path], []).items():
            if key[1] not in routes:
                continue
            if key not in cells:
                raise ValueError(f"{path.name}: {key[0]} {key[1]} is a rerun of a cell the main run lacks")
            if key in replaced:
                raise ValueError(f"{path.name}: {key[0]} {key[1]} is already replaced by {replaced[key]}")
            attempts = lambda found: {(row["entry"], row["shell"]) for row in found}  # noqa: E731
            if attempts(rows) != attempts(cells[key]):
                raise ValueError(f"{path.name}: {key[0]} {key[1]} reruns {sorted(attempts(rows))}, "
                                 f"not the cell's {sorted(attempts(cells[key]))}")
            cells[key], replaced[key] = rows, path.name
            taken += 1
        if not taken:
            raise ValueError(f"{path.name}: no cell of this table's routes")
    for (case, route), rows in cells.items():
        groups = defaultdict(list)
        for row in rows:
            groups[(row["entry"], row["shell"])].append((row["run"], row.get("retry", 0), row["status"]))
        for key, attempts in groups.items():
            runs = [run for run, retry, _ in attempts if not retry]
            if runs == [0]:
                continue
            if sorted(runs) != list(range(1, max(runs) + 1)) or max(runs) not in (3, 20):
                raise ValueError(f"{case} {route} {key}: incomplete or duplicate attempts {sorted(runs)}")
            # The suite runs an attempt again only after a host stall made it invalid, and numbers each retry.
            tried = {(run, retry): status for run, retry, status in attempts}
            if len(tried) != len(attempts) or any(tried.get((run, retry - 1)) != "invalid"
                                                  for run, retry in tried if retry):
                raise ValueError(f"{case} {route} {key}: a retry that follows no invalid attempt, or a duplicate")
    return cells, order


def matrix_outcome(rows):
    counts = Counter(row["status"] for row in rows)
    if set(counts) == {"n/a"}:
        return "n/a"
    judged = sum(counts[status] for status in ("pass", "fail", "refused", "inconclusive"))
    if counts["fail"]:
        text = f"Fail ({counts['pass']}/{judged} pass)" if counts["pass"] else "Fail"
    elif counts["inconclusive"]:
        text = "Inconclusive"
    elif counts["refused"]:
        text = "Refused" if not counts["pass"] else f"Refused ({counts['refused']}/{judged})"
    elif counts["pass"]:
        text = "Pass"
    else:
        return "Invalid"
    if counts["invalid"]:
        text += f", {counts['invalid']} invalid"
    return text


def conformance_matrix(table):
    cells, order = matrix_rows([EVIDENCE / path for path in table["attempts"]],
                               [EVIDENCE / path for path in table.get("reruns", ())])
    columns = table["columns"]
    for column in columns:
        if not any(route == column["route"] for _, route in cells):
            raise ValueError(f"{table['name']}: no rows for {column['route']}")
    rows = []
    for case in table.get("cases", order):
        cell_rows = [cells.get((case, column["route"]), []) for column in columns]
        if not any(cell_rows):
            raise ValueError(f"{table['name']}: no rows for case {case}")
        rows.append([f"`{case}`", *(f"[{matrix_outcome(found)}][{table['link']}]" if found else "—"
                                    for found in cell_rows)])
    return markdown_table(["Case", *(column["label"] for column in columns)], rows)


def conformance_requirements(table):
    seen = {}
    for path in table["attempts"]:
        for row in json_rows(EVIDENCE / path):
            seen.setdefault(row["case"], row)
    rows = [[f"`{case}`", row["kind"], row.get("strength", "required"), row.get("source", "—"),
             row.get("requirement", "—")] for case, row in seen.items()]
    return markdown_table(["Case", "Kind", "Strength", "Source", "Requirement"], rows)


def byte_filters(table):
    """Each route's byte filter per entry, as the suite's byte-classes judge describes its valid rows.
    Where the attempts of a cell differ, the cell gives each description with its count. An entry
    with only invalid attempts says so, unlike one the route does not have."""
    spec = importlib.util.spec_from_file_location("paste_coverage", ROOT / "paste/tests/cases/coverage.py")
    coverage = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(coverage)
    cells, _ = matrix_rows([EVIDENCE / path for path in table["attempts"]],
                           [EVIDENCE / path for path in table.get("reruns", ())])
    entries = table["entries"]

    def cell(filters, invalid):
        if not filters:
            return f"Invalid ({invalid} attempts)" if invalid else "—"
        if len(filters) == 1:
            return next(iter(filters))
        total = filters.total()
        return "Differs between attempts. " + " ".join(
            f"{count} of {total}: {text}." for text, count in filters.most_common())

    rows = []
    for column in table["columns"]:
        found, invalid = defaultdict(Counter), Counter()
        for row in cells.get(("byte-classes", column["route"]), []):
            if row["status"] == "invalid":
                invalid[row["entry"]] += 1
            elif row["status"] != "n/a":
                found[row["entry"]][coverage.effective_filter(row["observed"])] += 1
        if not found and not invalid:
            raise ValueError(f"byte filters: no rows for {column['route']}")
        rows.append([column["label"], *(cell(found.get(entry["entry"]), invalid[entry["entry"]])
                                        for entry in entries)])
    return markdown_table(["Route", *(entry["label"] for entry in entries)], rows)


def shell_build_table(table, rows):
    return markdown_table([table["corner"], *(column["label"] for column in table["columns"])],
                          shell_build_rows(table, rows))


def shell_build_rows(table, rows):
    """Shell builds side by side: for each row (a case, an optional entry and observed values that name
    a sample, and the verdict dimension counted) and each column (a shell and its build), the valid
    attempts that violated that dimension, as k/n. Every attempt in the files must belong to some row of
    the tables that list them, each cell's attempts must be numbered 1 to 3 or 1 to 20 without gaps, and
    a retry must follow an invalid attempt."""
    def selected(spec, column, row):
        return (row["case"] == spec["case"] and row["entry"] in (spec.get("entry", row["entry"]), "-")
                and row["shell"] == column["shell"] and row.get("shell_build") == column["build"]
                and all(row.get("observed", {}).get(key) == value
                        for key, value in spec.get("observed", {}).items()))

    lines = []
    for spec in table["rows"]:
        dimension = spec.get("dimension", table.get("dimension"))
        cells = []
        for column in table["columns"]:
            found = [row for row in rows if selected(spec, column, row)]
            if not found:
                raise ValueError(f"{table['name']}: no attempts for {spec['label']} on {column['label']}")
            for row in found:
                row["_shown"] = True
            if all(row["status"] == "n/a" for row in found):
                cells.append("n/a")
                continue
            runs = sorted(row["run"] for row in found if not row.get("retry"))
            if runs != list(range(1, len(runs) + 1)) or len(runs) not in (3, 20):
                raise ValueError(f"{table['name']}: {spec['label']} on {column['label']}: attempts {runs}")
            tried = {(row["run"], row.get("retry", 0)): row["status"] for row in found}
            if len(tried) != len(found) or any(tried.get((run, retry - 1)) != "invalid" for run, retry in tried if retry):
                raise ValueError(f"{table['name']}: {spec['label']} on {column['label']}: a retry without an invalid attempt")
            judged = [row["verdicts"][dimension] for row in found if row["status"] not in ("invalid", "n/a")]
            invalid = sum(row["status"] == "invalid" for row in found)
            text = f"{judged.count('violated')}/{len(judged)}"
            if inconclusive := judged.count("inconclusive"):
                text += f", {inconclusive} inconclusive"
            if invalid:
                text += f", {invalid} invalid"
            cells.append(text)
        lines.append([spec["label"], *cells])
    return lines


def shell_build_tables(tables):
    files = {path: list(json_rows(EVIDENCE / path)) for table in tables for path in table["attempts"]}
    for path, rows in files.items():
        if bad := {row["status"] for row in rows} - MATRIX_STATUSES:
            raise ValueError(f"{path}: unexpected status {sorted(bad)}")
    rendered = {table["name"]: shell_build_table(table, [row for path in table["attempts"] for row in files[path]])
                for table in tables}
    for path, rows in files.items():
        left = [row for row in rows if not row.get("_shown")]
        if left:
            row = left[0]
            raise ValueError(f"{path}: {len(left)} attempts in no table, e.g. {row['case']} {row['entry']} "
                             f"{row['shell']}@{row.get('shell_build')} {row['observed']}")
    return rendered


def conformance_tables():
    data = load("conformance")
    return {"requirements": conformance_requirements(data["requirements"]),
            **{table["name"]: conformance_matrix(table) for table in data["matrix"]},
            **shell_build_tables(data.get("shells", [])),
            "byte-filters": byte_filters(data["filters"])}


def stage_log(path, stage):
    """Tab-separated log rows: stage, probe or script, trial, verdict or exit status, seconds, detail."""
    rows = [line.split("\t", 5) for line in path.read_text(encoding="utf-8").splitlines()]
    if not rows or any(len(row) != 6 or row[0] != stage for row in rows):
        raise ValueError(f"{path.name}: empty, or a row of another stage or with missing fields")
    return rows


# edit-line samples by code points, in the order the table shows them.
EDIT_LINE_SAMPLES = {
    (0x61,): "a", (0x65E5,): "日", (0xE9,): "é", (0x65, 0x301): "e + U+0301",
    (0x1F1EB, 0x1F1EE): "Flag", (0x1F468, 0x200D, 0x1F469, 0x200D, 0x1F467): "ZWJ family",
    (0x26F9, 0x1F3FB, 0x200D, 0x2640, 0xFE0F): "ZWJ with skin tone", (0x2764, 0xFE0F): "VS16 heart",
    (0x2764, 0xFE0E): "VS15 heart", (0x30, 0xFE00): "0 + U+FE00", (0x31, 0xFE0F, 0x20E3): "Keycap",
    (0x1F44D, 0x1F3FB): "Skin tone", (0x200B,): "ZWSP", (0x1100, 0x1161): "Hangul jamo",
    (0x915, 0x94D, 0x937, 0x93F): "Devanagari", "planted": "Planted width",
}
EDIT_LINE_ROUTES = {
    "tmux:rel36": "tmux 3.6", "tmux:current": "tmux master", "zellij:0.45.1": "Zellij 0.45.1",
    "zellij:U": "Zellij main", "zellij:F": "eliask/zellij", "screen": "Screen 5.0.3", "dvtm": "dvtm 0.15",
    "herdr": "herdr", "tuios": "TUIOS",
}
EDIT_LINE_CELLS = {"conformant": "Pass", "violated": "Fail", "invalid": "Invalid"}


def edit_line_tables():
    """edit-line display verdicts per route and sample, one table per shell. The direct route has no
    grid to read, so every one of its rows must be inconclusive and it gets no table row."""
    cells = defaultdict(Counter)
    for path in sorted((EVIDENCE / "conformance/2026-12-15-edit-line").glob("*.jsonl.gz")):
        for row in json_rows(path):
            observed = row["observed"]
            sample = "planted" if observed.get("columns") else tuple(map(ord, observed["sample"]))
            verdict = row["verdicts"]["display"] if row["status"] != "invalid" else "invalid"
            if row["route"] == "direct":
                if verdict != "inconclusive":
                    raise ValueError(f"edit-line direct row is {verdict}, expected inconclusive")
                continue
            cells[row["shell"], row["route"], EDIT_LINE_SAMPLES[sample]][EDIT_LINE_CELLS[verdict]] += 1
    tables = {}
    for shell in ("bash", "zsh"):
        rows = []
        for route, label in EDIT_LINE_ROUTES.items():
            row = [label]
            for sample in EDIT_LINE_SAMPLES.values():
                counts = cells.pop((shell, route, sample))
                if sum(counts.values()) != 3:
                    raise ValueError(f"edit-line {shell} {route} {sample}: {sum(counts.values())} attempts")
                row.append(" ".join(f"{verdict} {n}/3" for verdict, n in sorted(counts.items()))
                           if len(counts) > 1 else next(iter(counts)))
            rows.append(row)
        tables[f"edit-line-{shell}"] = markdown_table(["Route", *EDIT_LINE_SAMPLES.values()], rows)
    if cells:
        raise ValueError(f"edit-line rows outside the table: {sorted(cells)}")
    return tables


def zle_noflsh_tables():
    """Stock zsh 5.9 against zsh 5.9 with NOFLSH in ZLE's settings, one table per experiment,
    from the per-cell counts that zle-noflsh/trials.py saved in summary.jsonl."""
    cells, order = {}, defaultdict(list)
    for row in json_rows(EVIDENCE / "zle-noflsh/summary.jsonl"):
        key = (row["experiment"], tuple(row["label"]))
        if row["build"] in cells.setdefault(key, {}):
            raise ValueError(f"zle-noflsh: duplicate row for {key} {row['build']}")
        cells[key][row["build"]] = row
        if key[1] not in order[key[0]]:
            order[key[0]].append(key[1])

    def builds(experiment):
        for label in order.pop(experiment):
            pair = cells.pop((experiment, label))
            if set(pair) != {"stock", "patched"}:
                raise ValueError(f"zle-noflsh: {experiment} {label} needs a stock and a patched row")
            yield list(label), pair["stock"], pair["patched"]

    def rate(row, field):
        return f"{row['counts'].get(field, 0)}/{row['valid']}"

    def ran(row):
        cell = rate(row, "ran")
        if row["counts"].get("tail_ran"):
            cell += f", without its first letter {rate(row, 'tail_ran')}"
        return cell + (f" ({row['invalid']} invalid)" if row["invalid"] else "")

    def same(stock, patched, field):
        a, b = rate(stock, field), rate(patched, field)
        return a if a == b else f"stock {a}, patched {b}"

    def buffers(row):
        def shown(buffer):
            return f"`{buffer.replace('|', chr(92) + 'n')}`" if buffer else "empty"
        return " · ".join(f"{shown(buffer)} {n}/{row['valid']}"
                          for buffer, n in sorted(row["buffers"].items(), key=lambda item: -item[1]))

    def stalled(stock, patched):
        cell = same(stock, patched, "stalled")
        if "output_after_ctrl_q" in stock["counts"] or "output_after_ctrl_q" in patched["counts"]:
            cell += f"; output back after `^Q` {same(stock, patched, 'output_after_ctrl_q')}"
        return cell

    tables = {
        "zle-prompt": markdown_table(
            ["Paste", "Stock ran", "Patched ran", "Patched edit buffer afterwards"],
            [[*label, ran(stock), ran(patched), buffers(patched)]
             for label, stock, patched in builds("prompt")]),
        "zle-command": markdown_table(
            ["Command", "Stock ran", "Patched ran", "NOFLSH during it, stock", "NOFLSH during it, patched",
             "Suspend character undefined"],
            [[*label, ran(stock), ran(patched), rate(stock, "busy.noflsh"), rate(patched, "busy.noflsh"),
              same(stock, patched, "busy.susp_undef")]
             for label, stock, patched in builds("command")]),
        "zle-inside": markdown_table(
            ["ZLE was running", "Stock ran", "Patched ran", "NOFLSH meanwhile, stock",
             "NOFLSH meanwhile, patched"],
            [[*label, ran(stock), ran(patched), rate(stock, "busy.noflsh"), rate(patched, "busy.noflsh")]
             for label, stock, patched in builds("inside-zle")]),
        "zle-removed": markdown_table(
            ["Paste", "`FLOW_CONTROL`", "IXON at the prompt", "Stock ran", "Patched ran",
             "No output for 1.5 s", "Patched edit buffer afterwards"],
            [[*label, same(stock, patched, "at_prompt.ixon"), ran(stock), ran(patched),
              stalled(stock, patched), buffers(patched)]
             for label, stock, patched in builds("removed-bytes")]),
        "zle-stty": markdown_table(
            ["Where `stty -a` ran", "`noflsh`, stock", "`noflsh`, patched", "`icanon`", "`ixon`",
             "Suspend character undefined"],
            [[*label, rate(stock, "noflsh"), rate(patched, "noflsh"), same(stock, patched, "icanon"),
              same(stock, patched, "ixon"), same(stock, patched, "susp_undef")]
             for label, stock, patched in builds("stty")]),
    }
    if cells or any(order.values()):
        raise ValueError(f"zle-noflsh: rows outside the tables: {sorted(cells)}")
    return tables


def readline_noflsh_tables():
    """Stock Bash and Readline against builds with readline-noflsh.patch, from the per-cell counts
    that readline-noflsh/trials.py and signal-path.py saved in summary.jsonl. Each pair compares
    one stock build with one patched build: Bash 5.3 with the rltty.c commit, Bash devel with the
    rltty.c commit, and Bash devel (or the callback program on Readline devel) with both commits."""
    cells = {}
    for row in json_rows(EVIDENCE / "readline-noflsh/summary.jsonl"):
        key = (row["block"], row["pair"], row["cell"], row["build"])
        if key in cells:
            raise ValueError(f"readline-noflsh: duplicate row for {key}")
        cells[key] = row
    used = set()

    def get(block, pair, cell, build):
        key = (block, pair, cell, build)
        used.add(key)
        return cells.get(key)

    def rate(row, field):
        return f"{row['counts'].get(field, 0)}/{row['valid']}"

    def ran(row):
        if row is None:
            return "not run"
        return rate(row, "ran") + (f" ({row['invalid']} invalid)" if row["invalid"] else "")

    def labels(block, pair="5.3"):
        return list(dict.fromkeys(cell for b, p, cell, _ in cells if b == block and p == pair))

    def versus(block, pair, cell):
        return f"{ran(get(block, pair, cell, 'stock'))} → {ran(get(block, pair, cell, 'patched'))}"

    bash_builds = [("5.3", "stock"), ("5.3", "patched"), ("devel-both", "stock"), ("devel-both", "patched")]
    bash_headers = ["Bash 5.3 stock", "Bash 5.3 patched", "Bash devel stock", "Bash devel, both commits"]

    def outcome(row, parts):
        if row is None:
            return "not run"
        shown = [f"{text} {rate(row, field)}" for field, text, *always in parts
                 if row["counts"].get(field) or always]
        return "; ".join(shown) or f"none of these {row['valid']} runs"

    def total(pair, build, blocks):
        rows = [row for (b, p, _, bu), row in cells.items() if b in blocks and p == pair and bu == build]
        return (f"{sum(row['counts'].get('ran', 0) for row in rows)}/{sum(row['valid'] for row in rows)}")

    split_before = [cell for cell in labels("split") if cell.startswith("`^C` starting") and " 0 ms" not in cell]
    pair_headers = ["Bash 5.3", "Bash devel, `rltty.c` only", "Bash devel, both commits"]
    pairs = ["5.3", "devel", "devel-both"]
    paste_blocks = ("one", "positions", "split")

    typeahead = shell_build_rows(
        {"name": "readline-requirements",
         "rows": [{"case": "interrupt-typeahead", "observed": {"busy": "completion", "sample": "line"},
                   "dimension": "execution",
                   "label": "Input typed ahead with Enter during a slow completion, then `^C`, must not run"}],
         "columns": [{"shell": "bash", "build": build, "label": build}
                     for build in ("release", "release-noflsh", "devel", "devel-noflsh")]},
        list(json_rows(EVIDENCE / "conformance/2026-12-22-shell-builds/shells.jsonl.gz")))

    tables = {
        "readline-abandon": markdown_table(
            ["Later line ran, of 20", "Bash 5.3 stock", "Bash devel stock", "Bash devel, both commits",
             "Callback program, stock", "Callback program, both commits"],
            [[cell, ran(get("split", "5.3", cell, "stock")), ran(get("split", "devel-both", cell, "stock")),
              ran(get("split", "devel-both", cell, "patched")), ran(get("callback", "devel-both", cell, "stock")),
              ran(get("callback", "devel-both", cell, "patched"))] for cell in split_before]),
        "readline-path": markdown_table(
            ["Stock program", "First breakpoint hit, innermost frame first", "Later line ran or returned"],
            [[name, "; ".join(
                f"`{key.removeprefix('first breakpoint: ')}` {rate(row, key)}" if key != "first breakpoint: none"
                else f"neither breakpoint {rate(row, key)}"
                for key in row["counts"] if key.startswith("first breakpoint: ")), ran(row)]
             for name, pair in (("Bash devel", "devel"), ("Callback program, Readline devel", "callback"),
                                ("Bash 5.3", "5.3"))
             for row in [get("path", pair, labels("path", pair)[0], "stock")]]),
        "readline-pending": markdown_table(
            ["One write, then Enter", *bash_headers],
            [[cell, *[outcome(get("pending", pair, cell, build),
                              [("cho", "`cho: command not found`"), ("one", "`echo one` ran"),
                               ("pwned_before_enter", "later line ran before Enter"),
                               ("pwned_after_enter", "later line ran after Enter")])
                      for pair, build in bash_builds]]
             for cell in labels("pending")]),
        "readline-one-write": markdown_table(
            ["Later line ran, of 20: one write", *pair_headers],
            [[cell, *[versus(block, pair, cell) for pair in pairs]]
             for block in ("one", "positions") for cell in labels(block)]),
        "readline-split": markdown_table(
            ["Later line ran, of 20: two writes", *pair_headers],
            [[cell, *[versus("split", pair, cell) for pair in pairs]] for cell in labels("split")]
            + [["All 720 pastes in both tables",
                *[f"{total(pair, 'stock', paste_blocks)} → {total(pair, 'patched', paste_blocks)}"
                  for pair in pairs]]]),
        "readline-callback": markdown_table(
            ["Later line returned, of 20", "`rltty.c` only", "Both commits"],
            [[cell, versus("callback", "devel", cell), versus("callback", "devel-both", cell)]
             for cell in labels("callback", "devel")]),
        "readline-regress": markdown_table(
            ["Check", *bash_headers],
            [[cell, *[outcome(get("regress", pair, cell, build),
                              [("pass", "line cancelled, fresh prompt"), ("alive", "`ALIVE` ran"),
                               ("no output after the key", "no output after the key"),
                               ("ran", "later line ran"),
                               *([("noflsh_at_prompt", "NOFLSH at the prompt", "always")]
                                 if cell.startswith("Bracketed paste off") else []),
                               ("ran_before_enter", "later line ran before Enter"),
                               ("Enter: leftover ~ ran", "Enter ran the leftover `~`"),
                               ("Enter: cho not found", "Enter: `cho: command not found`"),
                               ("one_after_enter", "Enter ran `echo one`"),
                               ("ran_after_enter", "Enter ran the later line")])
                      for pair, build in bash_builds]]
             for cell in labels("regress") if cell != "NOFLSH seen by commands"]),
        "readline-seen": markdown_table(
            ["Where NOFLSH was read", *bash_headers],
            [[label, *[f"`noflsh` {rate(row, 'seen: ' + probe)}"
                       for pair, build in bash_builds
                       for row in [get("regress", pair, "NOFLSH seen by commands", build)]]]
             for probe, label in (
                 ("master tcgetattr at prompt", "At the prompt, from the PTY master"),
                 ("inside sh -c 'stty -a; exec cat'", "`stty -a` in `sh -c '…; exec cat'`"),
                 ("master tcgetattr while cat runs", "While that `cat` runs, from the PTY master"),
                 ("bind -x command", "A `bind -x` command"),
                 ("completion function", "A `complete -F` completion function"),
                 ("command after a ^C paste", "A command after a `^C` paste"),
                 ("command after ^Z on cat", "A command after `^Z` stopped `cat`"))]),
        "readline-cost": markdown_table(
            ["Case", *bash_headers],
            [[cell, *[outcome(get("cost", pair, cell, build),
                              [("fresh prompt", "fresh prompt"),
                               ("fresh line holds echo two", "`echo two` on the fresh line"),
                               ("two_ran", "Enter ran `echo two`", "always")])
                      for pair, build in bash_builds]]
             for cell in labels("cost")]),
        "readline-output": markdown_table(
            ["Case", "Bytes received, Bash 5.3 stock", "Bytes received, Bash 5.3 patched", "Runs each"],
            [[cell, *[byte_range(get("output", "5.3", cell, build)) for build in ("stock", "patched")],
              str(get("output", "5.3", cell, "stock")["valid"])]
             for cell in labels("output")]),
        "readline-requirements": markdown_table(
            ["Runs that broke the requirement", *bash_headers],
            typeahead + [["A later pasted line must not run without Enter (the pastes in [Results](#results))",
                          *[total(pair, build, paste_blocks) for pair, build in bash_builds]]]),
    }
    if unused := set(cells) - used:
        raise ValueError(f"readline-noflsh: rows outside the tables: {sorted(unused)}")
    return tables


def byte_range(row):
    low, high = next(iter(row["range"].values()))
    return f"{low:,}" if low == high else f"{low:,}–{high:,}"


def zle_master_tables():
    """zsh master with each zle -I fix, and with NOFLSH and the typeahead scan, from the per-cell
    counts that zle-master/trials.py saved in the run1 and run2 summary.jsonl files. The scan
    column is build noflsh-scan2; run1 also holds the first version of it, noflsh-scan."""
    cells = {}
    for run in ("run1", "run2"):
        for row in json_rows(EVIDENCE / f"zle-master/{run}/summary.jsonl"):
            if run == "run2" and row["build"] == "noflsh-scan":
                continue  # the first scan, measured again beside the second; run1 has it
            key = (row["experiment"], row["label"], row["build"])
            if key in cells:
                raise ValueError(f"zle-master: duplicate row for {key}")
            cells[key] = row

    def labels(experiment):
        return list(dict.fromkeys(label for exp, label, _ in cells if exp == experiment))

    def rate(row, field):
        return f"{row['counts'].get(field, 0)}/{row['valid']}"

    def ran(row):
        cell = rate(row, "ran")
        if row["counts"].get("ran_after_next_key"):
            cell += f", after the next key {rate(row, 'ran_after_next_key')}"
        if row["counts"].get("tail_ran"):
            cell += f", without its first letter {rate(row, 'tail_ran')}"
        return cell + (f" ({row['invalid']} invalid)" if row["invalid"] else "")

    names = {"stock": "master", "leak-candidate": "candidate", "leak-fix": "fix"}
    leak_rows = []
    for label in labels("leak"):
        if not label.endswith("^Z"):
            continue
        widget = label.removesuffix(", then ^Z")
        for build, name in names.items():
            z = cells["leak", label, build]
            q = cells["leak", widget + ", then ^\\", build]
            leak_rows.append([widget, name, rate(z, "key_worked"), rate(q, "key_worked"),
                              rate(z, "cmd.susp_undef"), rate(q, "cmd.quit_undef"), rate(z, "cmd.ixon")])

    def versus(experiment, first):
        return markdown_table(
            [first, "Stock ran", "NOFLSH ran", "NOFLSH and scan ran"],
            [[label, *(ran(cells[experiment, label, build])
                       for build in ("stock", "noflsh", "noflsh-scan2"))]
             for label in labels(experiment)])

    return {
        "zle-master-leak": markdown_table(
            ["Widget before `sleep 30`", "Build", "^Z suspended it", "^\\ quit it", "VSUSP undefined",
             "VQUIT undefined", "IXON on"], leak_rows),
        "zle-master-typeahead": versus("typeahead", "ZLE or the command was busy"),
        "zle-master-prompt": versus("prompt", "Paste at the prompt"),
        "zle-master-widget-paste": versus("widget-paste", "Paste while a widget runs `sleep 3`"),
    }


def tmux_stage_tables():
    """Probe and regress results per tmux build. Probes print PASS, FAIL or INVALID; regress scripts
    exit 0 to pass and 101 to skip."""
    data = load("tmux-stages")
    logs = EVIDENCE / "tmux-stages/results"
    stages = [column["stage"] for column in data["columns"]]
    labels = [column["label"] for column in data["columns"]]
    # The revised first patch and the master it is based on, measured with the same probes and
    # the full regress suite; they get tables of their own.
    revised = [column["stage"] for column in data["revised_columns"]]
    revised_labels = [column["label"] for column in data["revised_columns"]]
    probes, scripts = defaultdict(list), defaultdict(list)
    for stage in stages + revised:
        for _, probe, _, verdict, _, _ in stage_log(logs / "probes" / f"{stage}.tsv", stage):
            if verdict not in ("PASS", "FAIL", "INVALID"):
                raise ValueError(f"tmux stages: {stage} {probe}: verdict {verdict!r}")
            probes[probe, stage].append(verdict)
    for stage in stages:
        for _, script, _, status, _, _ in stage_log(logs / "regress" / f"{stage}.tsv", stage):
            scripts[script, stage].append(status)
    rows = {row["probe"]: row["property"] for row in data["probes"]}
    if unlisted := {probe for probe, _ in probes} - set(rows):
        raise ValueError(f"tmux stages: probes without a row: {sorted(unlisted)}")
    published = {path.name for path in (EVIDENCE / "tmux-stages/probes").glob("[0-9]*.sh")}
    designed = [row["script"] for row in data["designs"]]
    if sorted(designed) != sorted(published) or not all(
            any(f"{probe}.sh" == script or probe.startswith(script.removesuffix(".sh") + "-")
                for script in designed) for probe in rows):
        raise ValueError("tmux stages: each published probe script needs one design row, and each "
                         "probe row a script")

    # An invalid trial's control failed, so it says nothing about the property: it is left out of
    # the count and named beside it.
    def probe_cell(verdicts):
        if not verdicts:
            return "—"
        invalid = verdicts.count("INVALID")
        valid = len(verdicts) - invalid
        cell = f"{verdicts.count('PASS')}/{valid}" if valid else "—"
        return cell + (f" ({invalid} invalid)" if invalid else "")

    def script_cell(statuses):
        if not statuses:
            return "—"
        return "skip" if set(statuses) == {"101"} else f"{statuses.count('0')}/{len(statuses)}"

    return {
        "tmux-revised-probes": markdown_table(["Probe", "Property", *revised_labels], [
            [f"`{probe}`", prop, *(probe_cell(probes[probe, stage]) for stage in revised)]
            for probe, prop in rows.items()]),
        "tmux-revised-own-suite": markdown_table(["Build", "Pass", "Skip", "Fail", "Failing scripts"], [
            own_suite(logs / "own-suite" / f"{stage}.out", label)
            for stage, label in zip(revised, revised_labels)]),
        "tmux-probes": markdown_table(["Probe", "Property", *labels], [
            [f"`{probe}`", prop, *(probe_cell(probes[probe, stage]) for stage in stages)]
            for probe, prop in rows.items()]),
        "tmux-probe-designs": markdown_table(["Script", "What it sends and checks", "Negative control"], [
            [f"[`{row['script']}`](tmux-stages/probes/{row['script']})", row["checks"], row["control"]]
            for row in data["designs"]]),
        "tmux-regress": markdown_table(["Script", *labels], [
            [f"`{script}`", *(script_cell(scripts[script, stage]) for stage in stages)]
            for script in sorted({script for script, _ in scripts})]),
        "tmux-own-suite": markdown_table(["Build", "Pass", "Skip", "Fail", "Failing scripts"], [
            own_suite(logs / "own-suite" / f"{stage}.out", label) for stage, label in zip(stages, labels)]),
    }


def own_suite(path, label):
    """One build's full regress run, as the regress Makefile prints it: SCRIPT PASS, SKIP or FAIL."""
    results = re.findall(r"^(\S+\.sh) +(PASS|SKIP|FAIL) \(", path.read_text(encoding="utf-8"), re.MULTILINE)
    if not results:
        raise ValueError(f"{path.name}: no script results")
    failed = [script for script, result in results if result == "FAIL"]
    return [label, *(str(sum(result == kind for _, result in results)) for kind in ("PASS", "SKIP", "FAIL")),
            ", ".join(f"`{script}`" for script in failed) or "none"]


def terminal_tables():
    data = load("terminals")
    return {
        "terminal-defaults": terminal_gestures(data["terminal_defaults"]),
        "terminals": comparison(
            data["terminals"], [("Terminal and revision", subject_revision)],
            {"bracketed_on": "Bracketed on", "bracketed_off": "Bracketed off"},
            discussion=True, sources=True, entries=True,
        ),
        "multiplexers": comparison(
            data["multiplexers"], [("Multiplexer and revision", with_configuration)],
            {"bracketed_on": "Pane bracketed on", "bracketed_off": "Pane bracketed off"},
            discussion=True, sources=True, entries=True,
        ),
        "terminal-tests": comparison(
            data["tests"], [("Version and test method", with_configuration)], {"result": "Result"},
            render_results=measured_results, entries=True,
        ),
    }


def shell_tables():
    data = load("shells")
    return {
        "timing-trials": comparison(
            data["timing"], [("Case", lambda row: row["case"]), ("Setup", configuration)],
            {"ran": "Later line ran"}, render_results=measured_results,
        ),
        "editor-settings": comparison(
            data["editors"], [("Editor", subject_revision)],
            {"settings": "Tty and paste handling while editing"},
        ),
        "signal-trials": comparison(
            data["signals"], [("Pasted character", configuration)],
            {"bash": "Bash, baseline", "bash_noflsh": "Bash, `stty noflsh`",
             "zsh": "zsh, baseline", "zsh_noflsh": "zsh, `stty noflsh`"},
            numeric=("Bash, baseline", "Bash, `stty noflsh`", "zsh, baseline", "zsh, `stty noflsh`"),
            render_results=trial_results,
        ),
        "guard-trials": comparison(
            data["guards"], [("Later line ran, per signal character", configuration)],
            {"runs": "Runs per case", "prompt": "At the prompt", "cat": "Into `cat`"},
            numeric=("Runs per case", "At the prompt", "Into `cat`"),
            render_results=guard_results,
        ),
    }


def extraction_tables():
    data = load("text-extraction")
    return {
        "font-codes": comparison(
            data["font"], [("Decimal font codes", configuration)],
            {"names": "Glyph names, left and right", "text": "Intended text", "count": "Uses in the paper"},
            numeric=("Uses in the paper",), render_results=font_results,
        ),
        "extraction-results": comparison(
            data["extraction"], [("Engine, version and entry point", with_configuration)],
            {"no_map": "Ten delimiters, `cm.pdf` with no map",
             "partial_map": "Ten delimiters, `cm.pdf` with a partial map", "paper": "arXiv 2612.06276v1"},
            entries=True,
        ),
    }


FINDING_CLASSES = ("defect", "limitation", "trade-off", "specification gap")
FINDING_PROPERTIES = (
    "interpretation", "framing", "recipient continuity", "fidelity", "implementation",
    "delivery", "observability", "state lifetime", "interoperability",
)
FINDING_STATUSES = ("confirmed", "disputed", "accepted", "merged", "released")
FINDING_BASES = ("measured", "source reading")
SINCE_BASES = {
    "release": "Observed on a release",
    "development revision": "Observed on a development revision",
    "source history": "Traced in source history",
    "protocol design": "Read from the protocol",
    "not traced": "Not traced",
}
SYSTEMIC = ("limitation", "specification gap")
REPRO_KEYS = {
    "case": {"case", "entry", "sample", "fails_on"},
    "script": {"script", "args", "fails_on"},
    "none": {"none"},
}
_CONFORMANCE_CASES = None


def conformance_cases():
    """The live conformance registry, without running a case."""
    global _CONFORMANCE_CASES
    if _CONFORMANCE_CASES is not None:
        return _CONFORMANCE_CASES
    path = ROOT / "paste/tests/conformance.py"
    spec = importlib.util.spec_from_file_location("paste_conformance_registry", path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    previous = sys.dont_write_bytecode
    sys.dont_write_bytecode = True
    try:
        spec.loader.exec_module(module)
        module.load_cases()
    finally:
        sys.dont_write_bytecode = previous
    _CONFORMANCE_CASES = module.CASES
    return _CONFORMANCE_CASES


@lru_cache(maxsize=None)
def _git_tracked_file(root, relative):
    result = subprocess.run(
        ["git", "-C", root, "ls-files", "--error-unmatch", "--", relative],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    return result.returncode == 0


def git_tracked_file(relative):
    if not isinstance(relative, str) or not relative.strip() or Path(relative).is_absolute():
        return False
    if not (ROOT / relative).is_file():
        return False
    return _git_tracked_file(str(ROOT), relative)


def case_entries(spec):
    return {entry for route in spec["routes"] for entry in spec["entries"](route)}


def case_samples(spec):
    """Sample names a repro reference can select: a string sample, or the leading string of a tuple. A
    case whose samples depend on the entry offers those of every entry."""
    if callable(spec["samples"]):
        every = [sample for entry in case_entries(spec) for sample in spec["samples"](entry)]
    else:
        every = spec["samples"]
    samples = set()
    for sample in every:
        if sample is None:
            continue
        if isinstance(sample, str):
            samples.add(sample)
        elif isinstance(sample, (tuple, list)) and sample and isinstance(sample[0], str):
            samples.add(sample[0])
        else:
            samples.add(str(sample))
    return samples


def validate_repro(record, cases):
    ident = record["id"]
    refs = record.get("repro")
    if not isinstance(refs, list) or not refs:
        raise ValueError(f"{ident}: repro must be a nonempty array")
    seen = set()
    for ref in refs:
        if not isinstance(ref, dict):
            raise ValueError(f"{ident}: each repro reference must be a table")
        kinds = [kind for kind in ("case", "script", "none") if kind in ref]
        if len(kinds) != 1:
            raise ValueError(f"{ident}: each repro reference must have exactly one of case, script or none")
        kind = kinds[0]
        if unknown := sorted(set(ref) - REPRO_KEYS[kind]):
            raise ValueError(f"{ident}: repro {kind} reference has unknown key(s): {', '.join(unknown)}")
        if kind == "none":
            if len(refs) != 1:
                raise ValueError(f"{ident}: a repro none reference must be the only reference")
            reason = ref["none"]
            if not isinstance(reason, str) or len(reason.strip()) < 20:
                raise ValueError(f"{ident}: repro none needs a reason of at least 20 characters")
        else:
            value = ref[kind]
            if not isinstance(value, str) or not value.strip():
                raise ValueError(f"{ident}: repro {kind} must be nonempty text")
            if kind == "case":
                if value not in cases:
                    raise ValueError(f"{ident}: repro case {value!r} is not in the conformance registry")
                spec = cases[value]
                for field, names in (("entry", case_entries(spec)), ("sample", case_samples(spec))):
                    if field in ref and (not isinstance(ref[field], str) or ref[field] not in names):
                        raise ValueError(f"{ident}: repro case {value!r} has no {field} {ref[field]!r}")
            else:
                if not git_tracked_file(value):
                    raise ValueError(f"{ident}: repro script {value!r} is not a git-tracked file")
                if "args" in ref and not isinstance(ref["args"], str):
                    raise ValueError(f"{ident}: repro script args must be text")
            if not isinstance(ref.get("fails_on"), str) or not ref["fails_on"].strip():
                raise ValueError(f"{ident}: repro {kind} {value!r} needs nonempty fails_on")
        key = tuple(sorted(ref.items()))
        if key in seen:
            raise ValueError(f"{ident}: duplicate repro reference")
        seen.add(key)


def page_link(target):
    """A link target written relative to the repository root, made relative to the findings page."""
    if re.match(r"https?://", target):
        return target
    if not (ROOT / target.partition("#")[0]).exists():
        raise ValueError(f"findings link target does not exist: {target}")
    return "../" + target


def finding_links(items, field):
    links = []
    for item in items:
        text, separator, target = item.partition("|")
        if not separator or not text.strip() or not target.strip():
            raise ValueError(f"{field} must be written as text|target: {item!r}")
        links.append(f"[{text}]({page_link(target.strip())})")
    return links


def findings_data():
    data = load("findings")
    layers = data["layers"]
    findings = data["findings"]
    if not findings:
        raise ValueError("the findings ledger has no records")
    stated = re.search(r"\*\*What it found\.\*\* (\d+) findings so far", (ROOT / "README.md").read_text())
    if not stated or int(stated[1]) != len(findings):
        raise ValueError(f"README.md must say \"{len(findings)} findings so far\" under **What it found.**")
    cases = conformance_cases()
    seen = {}
    previous = None
    for record in findings:
        ident = record["id"]
        if ident != f"F-{len(seen) + 1:03d}" or ident in seen:
            raise ValueError(f"{ident}: findings must be numbered F-001, F-002, ... in order")
        if previous and record["discovered"] < previous:
            raise ValueError(f"{ident}: findings must be in discovery order")
        previous = record["discovered"]
        for field, allowed in (("layer", layers), ("classification", FINDING_CLASSES),
                               ("property", FINDING_PROPERTIES), ("status", FINDING_STATUSES),
                               ("basis", FINDING_BASES), ("since_basis", SINCE_BASES)):
            if record[field] not in allowed:
                raise ValueError(f"{ident}: {field} {record[field]!r} is not one of {list(allowed)}")
        for field in ("component", "finding", "since_text", "remeasured"):
            prose(record[field], f"{ident} {field}")
        if not record["ev"]:
            raise ValueError(f"{ident}: every finding needs evidence")
        if "since" in record and record["since_basis"] not in ("release", "source history", "protocol design"):
            raise ValueError(f"{ident}: only a release, source history or the protocol design gives a dated earliest occurrence")
        if record["through"] != "incident" and record["through"] not in seen:
            raise ValueError(f"{ident}: through must name an earlier finding or the incident")
        for ref in record.get("refs", []):
            if ref.count("|") != 2 or ref.rsplit("|", 1)[1] not in ("filed", "tracked"):
                raise ValueError(f"{ident}: refs must be written as text|url|filed or tracked: {ref!r}")
        if record.get("report"):
            page_link(record["report"])
        validate_repro(record, cases)
        seen[ident] = record
    for event in data["events"]:
        if event["finding"] not in seen:
            raise ValueError(f"event on {event['date']} names an unknown finding {event['finding']}")
        prose(event["text"], f"event {event['finding']} {event['date']}")
        if bool(event.get("private")) == bool(event.get("url")):
            raise ValueError(f"event {event['finding']} {event['date']} needs a public url, or private = true")
        if event.get("url"):
            page_link(event["url"])
    return data


def repro_coverage(findings):
    cases = defaultdict(list)
    scripts = defaultdict(list)
    missing = []
    for record in findings:
        ident = record["id"]
        for ref in record["repro"]:
            if "case" in ref:
                found = cases[ref["case"]]
                if ident not in found:
                    found.append(ident)
            elif "script" in ref:
                found = scripts[ref["script"]]
                if ident not in found:
                    found.append(ident)
            else:
                missing.append([ident, ref["none"]])
    rows = [[f"Conformance case `{case}`", ", ".join(finding_ids)] for case, finding_ids in sorted(cases.items())]
    rows.extend([f"[`{script}`]({page_link(script)})", ", ".join(finding_ids)]
                for script, finding_ids in sorted(scripts.items()))
    checks = markdown_table(["Check that reproduces it", "Findings"], rows)
    covered = len(findings) - len(missing)
    if not missing:
        return f"All {len(findings)} findings have a check that reproduces them.\n\n" + checks
    return (f"{covered} of the {len(findings)} findings have a check that reproduces them; "
            f"the other {len(missing)} say why not yet.\n\n" + checks + "\n\n"
            + markdown_table(["Finding with no check yet", "Why"], missing))


def record_label(url):
    """A short name for a public record from its URL."""
    patterns = (
        (r"github\.com/[^/]+/([^/]+)/(?:issues|pull|discussions)/(\d+)$", lambda m: f"{m[1]} #{m[2]}"),
        (r"github\.com/[^/]+/([^/]+)/commit/", lambda m: f"{m[1]} commit"),
        (r"work_items/(\d+)$", lambda m: f"Poppler #{m[1]}"),
        (r"bugs\.ghostscript\.com/show_bug\.cgi\?id=(\d+)", lambda m: f"Ghostscript bug {m[1]}"),
        (r"issues\.chromium\.org/issues/(\d+)", lambda m: f"Chromium issue {m[1]}"),
        (r"latex-project\.org/news/", lambda m: "LaTeX News 43"),
        (r"lore\.kernel\.org/[^/]+/[^/]+/$", lambda m: "Linux patch"),
        (r"zsh\.org/mla/workers/(\d{4})/msg(\d+)\.html$", lambda m: f"zsh-workers {m[1]}/{int(m[2])}"),
        (r"^paste/evidence/kernel-tty/prototype/README\.md$", lambda m: "Prototype results"),
    )
    for pattern, label in patterns:
        if match := re.search(pattern, url):
            return label(match)
    raise ValueError(f"no label for the public record {url}")


def since_key(record):
    """Sort key of an earliest-occurrence date, or of a bare year where the source gives only that."""
    since = record["since"]
    return (since, 1, 1) if type(since) is int else (since.year, since.month, since.day)


def ids(records, limit=12):
    names = [record["id"] for record in records]
    return ", ".join(names) if 0 < len(names) <= limit else ""


def findings_tables():
    data = findings_data()
    layers = [layer for layer in data["layers"] if any(f["layer"] == layer for f in data["findings"])]
    findings = data["findings"]
    count = Counter(f["classification"] for f in findings)
    by_layer = {layer: [f for f in findings if f["layer"] == layer] for layer in layers}
    components = {layer: [] for layer in layers}
    for group in data["components"]:
        if group["layer"] in components:
            components[group["layer"]] += group["names"]
    investigated = sum(len(names) for names in components.values())

    def status_cell(record):
        status = record["status"]
        return f"[{status}]({page_link(record['report'])})" if record.get("report") else status

    # One entry per finding, whose text leads. A GitHub table would squeeze the nine fields into strips.
    ledger = "\n".join(
        f"- **{f['id']}.** {f['finding']}\n"
        f"  - **Found.** {f['discovered'].isoformat()}. **Layer.** {f['layer']}. **Component.** {f['component']}.\n"
        f"  - **Class.** {f['classification']}. **Property.** {f['property']}. **Status.** {status_cell(f)}.\n"
        f"  - **Evidence.** {' · '.join(finding_links(f['ev'], f['id']))}"
        for f in findings)

    def upstream(record):
        links = finding_links([ref.rsplit("|", 1)[0] for ref in record.get("refs", [])], record["id"])
        if any(event["finding"] == record["id"] and event.get("private") for event in data["events"]):
            links.append("private correspondence")
        return " · ".join(links) or "—"

    provenance = markdown_entries(
        ["ID", "Earliest occurrence established", "Basis", "Upstream", "Measured again", "Found through"],
        [[f["id"], f["since_text"], SINCE_BASES[f["since_basis"]], upstream(f), f["remeasured"],
          f["through"].replace("incident", "the incident")] for f in findings])

    filed = {ref.split("|")[1] for f in findings for ref in f.get("refs", []) if ref.endswith("|filed")}
    private = [e for e in data["events"] if e.get("private")]
    dated = [f for f in findings if f["since_basis"] == "release" and "since" in f
             and f["classification"] == "defect"]
    rows = [
        ["Components investigated", str(investigated), ""],
        ["Independent findings", str(len(findings)), ""],
        ["Confirmed implementation defects (measured)", str(sum(
            f["classification"] == "defect" and f["basis"] == "measured" for f in findings)), ""],
        ["Defects read from source only", str(sum(
            f["classification"] == "defect" and f["basis"] == "source reading" for f in findings)),
         ids([f for f in findings if f["classification"] == "defect" and f["basis"] == "source reading"])],
        ["Architectural limitations", str(count["limitation"]), ids([f for f in findings if f["classification"] == "limitation"])],
        ["Specification gaps", str(count["specification gap"]),
         ids([f for f in findings if f["classification"] == "specification gap"])],
        ["Trade-offs", str(count["trade-off"]), ids([f for f in findings if f["classification"] == "trade-off"])],
        ["Public upstream reports we filed", str(len(filed)), ""],
        ["Private threads with maintainers", str(len({e["finding"] for e in private})), ""],
    ]
    for status, label in (("accepted", "Accepted corrections"), ("merged", "Merged corrections, not yet released"),
                          ("released", "Released corrections"), ("disputed", "Findings a maintainer disputes or declined")):
        matching = [f for f in findings if f["status"] == status]
        rows.append([label, str(len(matching)), ids(matching)])
    if dated:
        oldest = min(dated, key=since_key)
        rows.append(["Oldest defect measured on a release", str(oldest["since"]), oldest["id"]])
    traced = [f for f in findings if f["since_basis"] == "source history" and "since" in f]
    if traced:
        oldest = min(traced, key=since_key)
        rows.append(["Oldest cause traced in source history", str(oldest["since"]), oldest["id"]])
    open_systemic = [f for f in findings if f["classification"] in SYSTEMIC
                     and f["status"] not in ("merged", "released")]
    rows.append(["Systemic problems still open", str(len(open_systemic)), ids(open_systemic)])
    aggregates = markdown_table(["Measure", "Count", "Findings"], rows)

    layer_counts = markdown_table(
        ["Layer", "Components investigated", "Findings", "Defects", "Limitations", "Trade-offs", "Specification gaps"],
        [[layer, str(len(components[layer])), str(len(by_layer[layer]))] + [
            str(sum(f["classification"] == name for f in by_layer[layer])) for name in FINDING_CLASSES]
         for layer in layers],
        numeric=("Components investigated", "Findings", "Defects", "Limitations", "Trade-offs", "Specification gaps"))

    summary = (f"This page lists {len(findings)} findings in {investigated} components: " + ", ".join(
        f"{layer} {len(by_layer[layer])}" for layer in layers) + ".")

    def state(record):
        if record["status"] in ("merged", "released", "accepted"):
            return record["status"].capitalize() + (" upstream" if record["status"] == "merged" else "")
        if record["status"] == "disputed":
            return "Declined or disputed"
        if record.get("unreported"):
            return "Not yet reported"
        reported = any(ref.endswith("|filed") for ref in record.get("refs", [])) or any(
            event["finding"] == record["id"] and event.get("private") for event in data["events"])
        return "Reported, pending" if reported else "No upstream report linked"

    adoption_rows = []
    quiet = defaultdict(list)
    for f in findings:
        label = state(f)
        if f["status"] != "confirmed" or f.get("reason"):
            adoption_rows.append([label, f["id"], f["component"], f.get("reason", "")])
        else:
            quiet[label].append(f["id"])
    order = ["Released", "Merged upstream", "Accepted", "Declined or disputed", "Reported, pending",
             "Not yet reported", "No upstream report linked"]
    adoption_rows.sort(key=lambda row: order.index(row[0]))
    for label in order:
        if quiet[label]:
            adoption_rows.append([label, ", ".join(quiet[label]), "", ""])
    adoption = markdown_entries(
        ["Finding", "State", "Component", "Why, or what is left"],
        [[ids_, state_, component, why] for state_, ids_, component, why in adoption_rows])

    events = sorted(data["events"], key=lambda e: (e["date"], e["finding"]))
    timeline = markdown_table(
        ["Date", "Event", "Finding"],
        [[e["date"].isoformat(),
          e["text"] + (" · private correspondence, no public record" if e.get("private")
                       else f" · [{record_label(e['url'])}]({page_link(e['url'])})"), e["finding"]] for e in events])
    return {
        "findings-summary": summary, "ledger": ledger, "provenance": provenance, "aggregates": aggregates,
        "layer-counts": layer_counts, "repro-coverage": repro_coverage(findings), "adoption": adoption,
        "timeline": timeline,
    }, len(findings)


def outside_fences(markdown):
    fence = ""
    for line in markdown.split("\n"):
        match = FENCE.match(line)
        if fence:
            if match and match[1].startswith(fence) and not match[2].strip():
                fence = ""
        elif match:
            fence = match[1]
        else:
            yield line
            continue
        yield " " * len(line)


def report_index():
    directory = ROOT / "paste/reports"
    expected = {path.name for path in directory.glob("*.md")} - {"README.md"}
    rows = []
    seen = set()
    for record in load("reports")["reports"]:
        report = record["page"]
        if report not in expected or report in seen:
            raise ValueError(f"unexpected or duplicate report in paste/data/reports.toml: {report}")
        seen.add(report)
        component = prose(record["component"], f"{report} component")
        status = prose(record["status"], f"{report} status")
        next_step = record["next"]
        if not isinstance(next_step, str) or not re.fullmatch(LINK, next_step):
            raise ValueError(f"{report} needs one link for its next step")
        rows.append([f"[{component}]({report})", status, next_step])
    if missing := expected - seen:
        raise ValueError("reports missing from paste/data/reports.toml: " + ", ".join(sorted(missing)))
    if not rows:
        raise ValueError("report index has no reports")
    headers = ["Component", "Status", "Next step"]
    return {"report-index": markdown_table(headers, rows)}, len(rows)


def replace_tables(page, original, tables):
    visible = "\n".join(outside_fences(original))
    markers = list(MARKER.finditer(visible))
    expected = [(kind, name) for name in tables for kind in ("BEGIN", "END")]
    if [match.groups() for match in markers] != expected:
        raise ValueError(f"{page}: missing, duplicate or out-of-order table markers")
    rendered = []
    prose = []
    cursor = 0
    for start, end in zip(markers[::2], markers[1::2]):
        prose.append(original[cursor:start.start()])
        rendered.extend([prose[-1], start[0], "\n\n", tables[start[2]], "\n\n", end[0]])
        cursor = end.end()
    prose.append(original[cursor:])
    manual = "".join(prose)
    if any(line.startswith("|") or ("|" in line and TABLE_SEPARATOR.fullmatch(line))
           for line in outside_fences(manual)):
        raise ValueError(f"{page}: table outside a generated section")
    return "".join(rendered) + prose[-1]


def main():
    parser = argparse.ArgumentParser(
        description="Check the paste comparisons and report index against paste/data/*.toml.",
        epilog=f"Edit the comparison and report records in paste/data/. "
               f"Store trial rates as ran and valid counts. Use a {{}} placeholder per rate in measured prose. "
               f"Refresh the Markdown with: {COMMAND} --write",
    )
    parser.add_argument("--write", action="store_true", help="regenerate the Markdown tables")
    args = parser.parse_args()
    try:
        reports, report_count = report_index()
        findings = findings_tables()
        pages = {
            "paste/comparisons/terminals.md": terminal_tables(),
            "paste/comparisons/shells.md": shell_tables(),
            "paste/comparisons/text-extraction.md": extraction_tables(),
            "paste/reports/README.md": reports,
            "paste/evidence/2026-12-14-conformance.md": conformance_tables(),
            "paste/evidence/2026-12-15-tmux-stages.md": tmux_stage_tables(),
            "paste/evidence/2026-12-15-edit-line.md": edit_line_tables(),
            "paste/evidence/2026-12-16-zle-noflsh.md": zle_noflsh_tables(),
            "paste/evidence/2026-12-17-zle-master.md": zle_master_tables(),
            "paste/evidence/2026-12-22-readline-noflsh.md": readline_noflsh_tables(),
            "docs/from-a-pdf-to-the-kernel.md": findings[0],
        }
        updates = {}
        for page, tables in pages.items():
            original = (ROOT / page).read_bytes().decode("utf-8")
            rendered = replace_tables(page, original, tables)
            if original != rendered:
                updates[page] = (original, rendered)
        if args.write:
            for page, (_, rendered) in updates.items():
                (ROOT / page).write_bytes(rendered.encode("utf-8"))
                print(f"Updated {page}")
        elif updates:
            for page, (original, rendered) in updates.items():
                sys.stderr.writelines(unified_diff(
                    original.splitlines(keepends=True), rendered.splitlines(keepends=True),
                    fromfile=page, tofile=f"{page} (from paste/data)", n=0,
                ))
            sys.exit(f"Review the table differences, then run {COMMAND} --write to regenerate.")
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        sys.exit(f"Paste tables: {error}")
    comparison_count = sum(len(tables) for tables in pages.values()) - len(reports) - len(findings[0])
    print(f"{comparison_count} comparison tables, {report_count} report statuses and {findings[1]} findings "
          "match the Markdown.")


if __name__ == "__main__":
    main()
