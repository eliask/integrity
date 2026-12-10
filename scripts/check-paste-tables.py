"""Generate paste comparisons and keep the upstream report index in sync."""

import argparse
import json
import re
import sys
import tomllib
from collections import Counter, defaultdict
from difflib import unified_diff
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


def markdown_table(headers, rows, numeric=()):
    for row in [headers, *rows]:
        if any(re.search(r"[\x00-\x1f\x7f-\x9f|]", cell) for cell in row):
            raise ValueError(f"table cells must be single lines without raw controls or pipes: {row}")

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
               render_results=prose_results):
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
    rendered = markdown_table(headers, rows, numeric)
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
# (case, entry point, column): pastes sent through the host terminal, or the multiplexer's own paste command.
FAULT_COLUMNS = (
    ("canonical", "host", "Canonical editing"), ("flow", "host", "Flow control"),
    ("transformations", "host", "Input mappings"), ("keybindings", "host", "Editor bindings"),
    ("framing", "host", "Host framing"), ("framing", "native", "Native framing"),
    ("queue", "host", "Queue"), ("output", "host", "Output"),
)


def json_rows(path):
    with path.open(encoding="utf-8") as file:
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
    return markdown_table(["Terminal", *PASTE_ACTIONS.values(), "Filtering setting"], rows)


def conformance_cells(paths, runs):
    chosen = {}
    for path in paths:
        groups = defaultdict(list)
        for row in json_rows(path):
            if row["route"] == "direct":
                continue
            key = (row["route"], row["case"], row["entry"], row["shell"])
            groups[key].append(row)
        for key, group in groups.items():
            if sorted(row["run"] for row in group) != list(range(1, runs + 1)):
                raise ValueError(f"{path.name}: incomplete or duplicate attempts for {key}")
            if {row["status"] for row in group} - {"pass", "fail", "invalid"}:
                raise ValueError(f"{path.name}: unexpected verdict for {key}")
        # A follow-up replaces the entire cell, never individual trials.
        chosen.update(groups)
    return chosen


def conformance_outcome(attempts):
    counts = Counter(row["status"] for row in attempts)
    if counts["fail"]:
        valid = counts["pass"] + counts["fail"]
        return f"Fail ({counts['pass']}/{valid} pass)" if counts["pass"] else "Fail"
    if counts["invalid"]:
        if counts["pass"]:
            return f"Invalid ({counts['invalid']}/{len(attempts)})"
        return "Invalid"
    return "Pass" if attempts else "—"


def zellij_rates(attempts, remap):
    groups = {"prompt": [], "cat": []}
    for row in attempts:
        # host_bp records the mode advertised by the client, even when the
        # sender deliberately omits markers for the unmarked comparison.
        if (row.get("invalid") or row["label"].endswith("host sends no paste markers")
                or row["control"] in {"pct", "G"}):
            continue
        groups["prompt" if row["kind"] == "prompt" else "cat"].append(row)
    groups["cat"].extend(
        row for row in remap if row["control"] == "G" and not row.get("invalid")
    )
    rates = {}
    for target, rows in groups.items():
        ran = [row["ran"] if row.get("accepted_later") is None else row["accepted_later"] for row in rows]
        if any(type(value) is not bool for value in ran):
            raise ValueError(f"Zellij {target}: missing later-line outcome")
        rates[target] = trial_rate({"ran": sum(ran), "valid": len(ran)}, f"Zellij {target}")
    return rates


def tmux_rates(path):
    # The races record preserves these trials as Markdown counts.
    record = path.read_text(encoding="utf-8")
    prompt = record.split("### First tmux trials\n", 1)[1].split("\n### ", 1)[0]
    rates = dict(re.findall(r"^\| (Plain|Contains `\^.+?`) \| (\d+/\d+) \|$", prompt, re.MULTILINE))
    controls = [rates[f"Contains `^{key}`"] for key in ("C", "\\", "Z")]
    control_rate = (f"{controls[0]} per control" if len(set(controls)) == 1
                    else ", ".join(f"{rate} {key}" for rate, key in zip(controls, SIGNAL_KEYS.values())))
    cat = record.split("### Bash and zsh in the pane\n", 1)[1]
    matches = re.findall(r"^\| N = 16000 \| (\d+/\d+) \| (\d+/\d+) \|$", cat, re.MULTILINE)
    (bash, zsh), = matches
    target = f"../evidence/{path.relative_to(EVIDENCE).as_posix()}"
    return (f"[{control_rate}, {rates['Plain']} plain]({target}#first-tmux-trials) at the Bash prompt. "
            f"[{bash} Bash, {zsh} zsh]({target}#bash-and-zsh-in-the-pane) in guarded `cat` (16,000 B padding).")


def screen_queue_note(attempts):
    losses = []
    for row in attempts:
        observed = row["observed"]
        largest = observed["sizes"][-1]
        expected = largest["body_bytes"] + (sum(map(len, FRAME)) if observed["pane_framing"] else 0)
        losses.extend(expected - read["bytes"] for read in (largest["input"], observed["ready_reader"]))
    short_reads = [loss for loss in losses if loss > 0]
    return (f"Lost {min(short_reads)}–{max(short_reads)} bytes in {len(short_reads)}/{len(losses)} large reads."
            if short_reads else "All large reads delivered the expected byte count.")


def multiplexer_faults(table):
    attempts = conformance_cells([EVIDENCE / path for path in table["attempts"]], table["runs"])
    rows = []
    for record in table["rows"]:
        route = record["route"]
        cases = {}
        for case, entry, column in FAULT_COLUMNS:
            cases[column] = [
                row for shell in ("bash", "zsh") for row in attempts.get((route, case, entry, shell), [])
            ]
            expected = 0 if entry == "native" and not record["native"] else 2 * table["runs"]
            if len(cases[column]) != expected:
                raise ValueError(f"{route} {column}: expected {expected} attempts, found {len(cases[column])}")
        later = "—"
        if route == "tmux":
            later = tmux_rates(EVIDENCE / table["races"])
        elif "later" in record:
            results = list(json_rows(EVIDENCE / record["later"]))
            remap = list(json_rows(EVIDENCE / record["remap"])) if "remap" in record else results
            rates = zellij_rates(results, remap)
            later = f"[{rates['prompt']} prompt, {rates['cat']} `cat`][zellij-trials]"
        note = screen_queue_note(cases["Queue"]) if route == "screen" else record["note"]
        verdicts = [f"[{conformance_outcome(group)}][conformance]" for group in cases.values()]
        rows.append([record["subject"], *verdicts, later, f"[{note}][{record['note_source']}]"])
    return markdown_table(["Multiplexer", *(column for *_, column in FAULT_COLUMNS), "Later line ran", "Note"], rows)


def terminal_tables():
    data = load("terminals")
    return {
        "terminal-defaults": terminal_gestures(data["terminal_defaults"]),
        "multiplexer-faults": multiplexer_faults(data["multiplexer_faults"]),
        "terminals": comparison(
            data["terminals"], [("Terminal and revision", subject_revision)],
            {"bracketed_on": "Bracketed on", "bracketed_off": "Bracketed off"},
            discussion=True, sources=True,
        ),
        "multiplexers": comparison(
            data["multiplexers"], [("Multiplexer and revision", with_configuration)],
            {"bracketed_on": "Pane bracketed on", "bracketed_off": "Pane bracketed off"},
            discussion=True, sources=True,
        ),
        "terminal-tests": comparison(
            data["tests"], [("Version and test method", with_configuration)], {"result": "Result"},
            render_results=measured_results,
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
        ),
    }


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
        pages = {
            "paste/comparisons/terminals.md": terminal_tables(),
            "paste/comparisons/shells.md": shell_tables(),
            "paste/comparisons/text-extraction.md": extraction_tables(),
            "paste/reports/README.md": reports,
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
    comparison_count = sum(len(tables) for tables in pages.values()) - len(reports)
    print(f"{comparison_count} comparison tables and {report_count} report statuses match the Markdown.")


if __name__ == "__main__":
    main()
