"""Deterministic static site & offline archive assembler for the Integrity Debugger.

Usage:
  uv run --offline --no-project python -I scripts/build-debugger.py \\
    [--out target/debugger-site] \\
    [--wasm target/wasm32-unknown-unknown/release/integrity_debugger_wasm.wasm] \\
    [--zip target/integrity-debugger-offline.zip] \\
    [--serve [--port 0]]
"""

from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import functools
import gzip
import hashlib
import http.server
import json
import os
import re
import shutil
import socketserver
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

PROTOCOL_VERSION = "0.1"
FORMAT_VERSION = 1
FIXED_ZIP_TIME = (2026, 1, 1, 0, 0, 0)

MIME_MAP = {
    ".html": "text/html; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".mjs": "text/javascript; charset=utf-8",
    ".js": "text/javascript; charset=utf-8",
    ".json": "application/json; charset=utf-8",
    ".wasm": "application/wasm",
    ".txt": "text/plain; charset=utf-8",
    ".md": "text/markdown; charset=utf-8",
}

SERVE_PY_TEMPLATE = '''#!/usr/bin/env python3
"""Offline loopback server for the assembled Integrity Debugger site."""

import argparse
import functools
import http.server
import socketserver
from pathlib import Path

MIME_MAP = {
    ".html": "text/html; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".mjs": "text/javascript; charset=utf-8",
    ".js": "text/javascript; charset=utf-8",
    ".json": "application/json; charset=utf-8",
    ".wasm": "application/wasm",
    ".txt": "text/plain; charset=utf-8",
    ".md": "text/markdown; charset=utf-8",
}


class DebuggerHandler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, **MIME_MAP}

    def guess_type(self, path):
        suffix = Path(str(path).split("?", 1)[0]).suffix.lower()
        return MIME_MAP.get(suffix, super().guess_type(path))

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        super().end_headers()


class ReusableLoopbackServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def main():
    parser = argparse.ArgumentParser(description="Serve Integrity Debugger locally over 127.0.0.1")
    parser.add_argument("--port", type=int, default=8080, help="Port to bind (0 for ephemeral)")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    handler = functools.partial(DebuggerHandler, directory=str(root))
    with ReusableLoopbackServer(("127.0.0.1", args.port), handler) as httpd:
        port = httpd.server_address[1]
        print(f"Serving Integrity Debugger at http://127.0.0.1:{port}/text-policy/", flush=True)
        print(f"Paste Evidence Explorer: http://127.0.0.1:{port}/paste/", flush=True)
        print(f"Landing page: http://127.0.0.1:{port}/", flush=True)
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
'''


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> tuple[int, str]:
    h = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            total += len(chunk)
            h.update(chunk)
    return total, h.hexdigest()


def read_edition_constants(repo_root: Path) -> tuple[str, str]:
    gen_props = repo_root / "bounded-unicode" / "src" / "generated_properties.rs"
    text = gen_props.read_text(encoding="utf-8")
    m_id = re.search(r'pub const EDITION_ID:\s*&str\s*=\s*"([^"]+)";', text)
    m_dig = re.search(r'pub const EDITION_DIGEST:\s*&str\s*=\s*"([0-9a-f]{64})";', text)
    if not m_id or not m_dig:
        raise RuntimeError(f"Could not extract EDITION_ID/EDITION_DIGEST from {gen_props}")
    return m_id.group(1), m_dig.group(1)


def read_git_state(repo_root: Path) -> tuple[str, bool]:
    rev = subprocess.run(
        ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    status = subprocess.run(
        ["git", "-C", str(repo_root), "status", "--porcelain"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    return rev, bool(status)


def collect_assets(site_dir: Path, exclude_rel: set[str] | None = None) -> dict[str, dict[str, object]]:
    exclude = exclude_rel or set()
    entries: dict[str, dict[str, object]] = {}
    for file_path in sorted(p for p in site_dir.rglob("*") if p.is_file()):
        rel = file_path.relative_to(site_dir).as_posix()
        if rel in exclude:
            continue
        size, digest = sha256_file(file_path)
        entries[rel] = {"bytes": size, "sha256": digest}
    return entries


def canonical_json_bytes(obj: object) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")


def write_deterministic_json(path: Path, obj: object) -> None:
    text = json.dumps(obj, sort_keys=True, indent=2, ensure_ascii=True) + "\n"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8"))


PASTE_ACTIONS = {"clipboard": "Clipboard", "primary": "Middle-click", "drop": "Text drop"}
PASTE_SIGNAL_KEYS = {3: "Ctrl+C", 28: "Ctrl+backslash", 26: "Ctrl+Z"}
PASTE_FRAME = (b"\x1b[200~", b"\x1b[201~")
EDIT_LINE_SAMPLES = {
    (0x61,): "a",
    (0x65E5,): "日",
    (0xE9,): "é",
    (0x65, 0x301): "e + U+0301",
    (0x1F1EB, 0x1F1EE): "Flag",
    (0x1F468, 0x200D, 0x1F469, 0x200D, 0x1F467): "ZWJ family",
    (0x26F9, 0x1F3FB, 0x200D, 0x2640, 0xFE0F): "ZWJ with skin tone",
    (0x2764, 0xFE0F): "VS16 heart",
    (0x2764, 0xFE0E): "VS15 heart",
    (0x30, 0xFE00): "0 + U+FE00",
    (0x31, 0xFE0F, 0x20E3): "Keycap",
    (0x1F44D, 0x1F3FB): "Skin tone",
    (0x200B,): "ZWSP",
    (0x1100, 0x1161): "Hangul jamo",
    (0x915, 0x94D, 0x937, 0x93F): "Devanagari",
    "planted": "Planted width",
}
EDIT_LINE_ROUTES = {
    "tmux:rel36": "tmux 3.6",
    "tmux:current": "tmux master",
    "zellij:0.45.1": "Zellij 0.45.1",
    "zellij:U": "Zellij main",
    "zellij:F": "eliask/zellij",
    "screen": "Screen 5.0.3",
    "dvtm": "dvtm 0.15",
    "herdr": "herdr",
    "tuios": "TUIOS",
}
EDIT_LINE_LABELS = {
    "conformant": "Pass",
    "violated": "Fail",
    "invalid": "Invalid",
    "inconclusive": "Inconclusive",
}
VALID_MATRIX_ROW_STATUSES = {"pass", "fail", "refused", "inconclusive", "invalid", "n/a"}


def _read_paste_toml(repo_root: Path, rel_path: str, read_sources: set[Path]) -> dict[str, object]:
    target = repo_root / rel_path
    read_sources.add(target)
    with target.open("rb") as fh:
        return tomllib.load(fh)


def _iter_paste_jsonl(repo_root: Path, rel_path: str, read_sources: set[Path]):
    target = repo_root / rel_path
    read_sources.add(target)
    opener = gzip.open if target.suffix == ".gz" else open
    with opener(target, "rt", encoding="utf-8") as fh:
        for line in fh:
            stripped = line.strip()
            if stripped:
                yield json.loads(stripped)


def _format_measured_prose(spec: dict[str, object]) -> tuple[str, list[dict[str, int]]]:
    text = str(spec["text"])
    trials = [{"ran": int(t["ran"]), "valid": int(t["valid"])} for t in spec["trials"]]
    parts = text.split("{}")
    if len(parts) != len(trials) + 1:
        raise ValueError(f"Placeholder count mismatch in measured prose: {text!r}")
    rates = [f"{t['ran']}/{t['valid']}" for t in trials]
    rendered = "".join(part + rate for part, rate in zip(parts[:-1], rates)) + parts[-1]
    return rendered, trials


def _matrix_cell_outcome_and_status(rows: list[dict[str, object]]) -> tuple[str, str, dict[str, int]]:
    for r in rows:
        st = str(r.get("status", ""))
        if st not in VALID_MATRIX_ROW_STATUSES:
            raise ValueError(f"Unsupported matrix row status: {st!r}")
    counts = Counter(str(r["status"]) for r in rows)
    pass_c = counts["pass"]
    fail_c = counts["fail"]
    refused_c = counts["refused"]
    inconclusive_c = counts["inconclusive"]
    invalid_c = counts["invalid"]
    na_c = counts["n/a"]
    total = len(rows)
    judged = pass_c + fail_c + refused_c + inconclusive_c

    if total == 0:
        outcome = "—"
        status = "unmeasured"
    elif na_c == total:
        outcome = "n/a"
        status = "na"
    else:
        if fail_c:
            outcome = f"Fail ({pass_c}/{judged} pass)" if pass_c else "Fail"
        elif inconclusive_c:
            outcome = "Inconclusive"
        elif refused_c:
            outcome = "Refused" if not pass_c else f"Refused ({refused_c}/{judged})"
        elif pass_c:
            outcome = "Pass"
        else:
            outcome = "Invalid"
        if invalid_c and outcome != "Invalid":
            outcome += f", {invalid_c} invalid"

        if judged == 0:
            status = "invalid"
        else:
            nonzero_verdicts = sum(1 for v in (pass_c, fail_c, refused_c, inconclusive_c) if v > 0)
            if nonzero_verdicts > 1:
                status = "mixed"
            elif fail_c:
                status = "fail"
            elif inconclusive_c:
                status = "inconclusive"
            elif refused_c:
                status = "refused"
            else:
                status = "pass"

    return outcome, status, {
        "pass_count": pass_c,
        "fail_count": fail_c,
        "refused_count": refused_c,
        "inconclusive_count": inconclusive_c,
        "invalid_count": invalid_c,
        "na_count": na_c,
        "judged_total": judged,
        "total_attempts": total,
    }


def _extract_conformance(
    repo_root: Path,
    read_sources: set[Path],
) -> dict[str, object]:
    conf = _read_paste_toml(repo_root, "paste/data/conformance.toml", read_sources)

    # 1. Requirements
    req_rows: dict[str, dict[str, object]] = {}
    req_scopes: dict[str, dict[str, object]] = {}
    for rel in conf["requirements"]["attempts"]:
        rel_path = f"paste/evidence/{rel}"
        for row in _iter_paste_jsonl(repo_root, rel_path, read_sources):
            case = str(row["case"])
            if case not in req_rows:
                req_rows[case] = row
                req_scopes[case] = {
                    "assumes": row.get("assumes"),
                    "routes": set(),
                    "entries": set(),
                    "shells": set(),
                    "total_rows": 0,
                }
            scope = req_scopes[case]
            scope["routes"].add(str(row["route"]))
            scope["entries"].add(str(row["entry"]))
            scope["shells"].add(str(row["shell"]))
            scope["total_rows"] += 1

    requirements = []
    for case, row in req_rows.items():
        scope = req_scopes[case]
        requirements.append({
            "case": case,
            "kind": str(row["kind"]),
            "strength": str(row.get("strength", "required")),
            "source": str(row.get("source", "—")),
            "requirement": str(row.get("requirement", "—")),
            "recorded_scope": {
                "assumes": scope["assumes"],
                "routes": sorted(scope["routes"]),
                "entries": sorted(scope["entries"]),
                "shells": sorted(scope["shells"]),
                "total_rows": scope["total_rows"],
            },
        })

    # 2. Conformance matrices (with exact rerun cell replacement)
    matrices = []
    for table in conf["matrix"]:
        order: list[str] = []
        cells: dict[tuple[str, str], list[dict[str, object]]] = defaultdict(list)
        cell_sources: dict[tuple[str, str], set[str]] = defaultdict(set)

        for rel in table["attempts"]:
            rel_path = f"paste/evidence/{rel}"
            for row in _iter_paste_jsonl(repo_root, rel_path, read_sources):
                case = str(row["case"])
                route = str(row["route"])
                if case not in order:
                    order.append(case)
                key = (case, route)
                cells[key].append(row)
                cell_sources[key].add(rel_path)

        routes_in_matrix = {route for _, route in cells}
        replaced_by: dict[tuple[str, str], str] = {}
        for rel in table.get("reruns", ()):
            rel_path = f"paste/evidence/{rel}"
            rerun_cells: dict[tuple[str, str], list[dict[str, object]]] = defaultdict(list)
            for row in _iter_paste_jsonl(repo_root, rel_path, read_sources):
                rerun_cells[(str(row["case"]), str(row["route"]))].append(row)
            taken = 0
            for key, rows in rerun_cells.items():
                if key[1] not in routes_in_matrix:
                    continue
                if key not in cells:
                    raise ValueError(f"{rel_path}: {key[0]} {key[1]} is a rerun missing from main run")
                if key in replaced_by:
                    raise ValueError(f"{rel_path}: {key[0]} {key[1]} already replaced by {replaced_by[key]}")
                attempts_sig = lambda items: {(r["entry"], r["shell"]) for r in items}
                if attempts_sig(rows) != attempts_sig(cells[key]):
                    raise ValueError(f"{rel_path}: {key[0]} {key[1]} attempt signature mismatch")
                cells[key] = rows
                replaced_by[key] = rel_path
                cell_sources[key] = {rel_path}
                taken += 1
            if not taken:
                raise ValueError(f"{rel_path}: no cell of matrix {table['name']}")

        columns = [{"route": str(c["route"]), "label": str(c["label"])} for c in table["columns"]]
        cases = [str(c) for c in table.get("cases", order)]
        matrix_rows_out = []
        for case in cases:
            row_cells: dict[str, dict[str, object]] = {}
            for col in columns:
                route = col["route"]
                key = (case, route)
                found = cells.get(key, [])
                outcome, status, counts = _matrix_cell_outcome_and_status(found)
                row_cells[route] = {
                    "outcome": outcome,
                    "status": status,
                    **counts,
                    "rerun_file": replaced_by.get(key),
                    "source_files": sorted(cell_sources.get(key, set())),
                }
            matrix_rows_out.append({"case": case, "cells": row_cells})

        matrices.append({
            "name": str(table["name"]),
            "link": str(table.get("link", "")),
            "columns": columns,
            "cases": cases,
            "rows": matrix_rows_out,
        })

    # 3. Edit-line matrices (2026-12-15-edit-line)
    edit_dir = repo_root / "paste" / "evidence" / "conformance" / "2026-12-15-edit-line"
    el_counts: dict[tuple[str, str, str], Counter] = defaultdict(Counter)
    direct_counts = Counter()
    for gz_path in sorted(edit_dir.glob("*.jsonl.gz")):
        rel_path = gz_path.relative_to(repo_root).as_posix()
        for row in _iter_paste_jsonl(repo_root, rel_path, read_sources):
            observed = row["observed"]
            sample_key = "planted" if observed.get("columns") else tuple(ord(ch) for ch in observed["sample"])
            sample_label = EDIT_LINE_SAMPLES[sample_key]
            verdict = row["verdicts"]["display"] if row["status"] != "invalid" else "invalid"
            if row["route"] == "direct":
                if verdict != "inconclusive":
                    raise ValueError(f"edit-line direct row has verdict {verdict!r}, expected inconclusive")
                direct_counts[str(row["shell"])] += 1
                continue
            if str(verdict) not in EDIT_LINE_LABELS:
                raise ValueError(f"Unsupported edit-line display verdict: {verdict!r}")
            el_counts[(str(row["shell"]), str(row["route"]), sample_label)][str(verdict)] += 1

    def build_edit_line_shell(shell_name: str) -> list[dict[str, object]]:
        items = []
        for route, route_label in EDIT_LINE_ROUTES.items():
            for sample_label in EDIT_LINE_SAMPLES.values():
                c = el_counts.pop((shell_name, route, sample_label), Counter())
                pass_c = c["conformant"]
                fail_c = c["violated"]
                invalid_c = c["invalid"]
                inconc_c = c["inconclusive"]
                total = pass_c + fail_c + invalid_c + inconc_c
                parts = []
                for k, label in EDIT_LINE_LABELS.items():
                    if c[k]:
                        parts.append((label, c[k]))
                if total == 0:
                    summary_str = "—"
                    status_str = "unmeasured"
                elif len(parts) == 1:
                    summary_str = parts[0][0]
                    status_str = {
                        "Pass": "pass",
                        "Fail": "fail",
                        "Invalid": "invalid",
                        "Inconclusive": "inconclusive",
                    }[summary_str]
                else:
                    summary_str = " ".join(
                        f"{label} {n}/{total}" for label, n in sorted(parts, key=lambda x: x[0])
                    )
                    status_str = "mixed"
                items.append({
                    "route": route,
                    "route_label": route_label,
                    "sample": sample_label,
                    "status": status_str,
                    "summary": summary_str,
                    "counts": {
                        "pass": pass_c,
                        "fail": fail_c,
                        "invalid": invalid_c,
                        "inconclusive": inconc_c,
                    },
                    "total_attempts": total,
                })
        return items

    edit_line_bash = build_edit_line_shell("bash")
    edit_line_zsh = build_edit_line_shell("zsh")
    if el_counts:
        raise ValueError(f"Unconsumed edit-line cells: {sorted(el_counts)}")

    direct_total = sum(direct_counts.values())
    edit_line = {
        "routes": [{"route": r, "label": lbl} for r, lbl in EDIT_LINE_ROUTES.items()],
        "samples": list(EDIT_LINE_SAMPLES.values()),
        "bash": edit_line_bash,
        "zsh": edit_line_zsh,
        "direct_counts": {
            "bash": direct_counts["bash"],
            "zsh": direct_counts["zsh"],
            "total": direct_total,
            "status": "inconclusive",
        },
        "direct_note": (
            f"The direct route (a shell on a plain PTY with no multiplexer) has no grid to read, "
            f"so all {direct_total} recorded rows (bash: {direct_counts['bash']}, zsh: {direct_counts['zsh']}) "
            f"are inconclusive and omitted from the route comparison tables."
        ),
    }

    return {
        "requirements": requirements,
        "matrices": matrices,
        "edit_line": edit_line,
    }


def _signal_changes_from_capture(capture: dict[str, object]) -> tuple[str, ...] | None:
    delivered = bytes.fromhex(str(capture["delivered_hex"]))
    if delivered in (b"", b"".join(PASTE_FRAME)):
        return None
    outcomes = []
    for code in PASTE_SIGNAL_KEYS:
        tag = f"c{code:02x}".encode()
        match = re.search(b"<" + tag + b">(.*?)</" + tag + b">", delivered, re.DOTALL)
        if not match:
            raise ValueError(f"{capture['terminal']} {capture['action']}: missing tag {tag.decode()}")
        outcomes.append({
            bytes([code]): "Passed through",
            b" ": "Spaces",
            b"": "Removed",
            chr(0x2400 + code).encode(): "Visible symbols",
        }[match[1]])
    return tuple(outcomes)


def _gesture_outcome(captures: dict[tuple[str, str, str, str], set], key: tuple[str, str, str, str]) -> str:
    outcomes = captures[key] - {None}
    if not outcomes:
        return "No text delivered"
    if len(outcomes) != 1:
        raise ValueError(f"Different delivered signal bytes for {key}: {outcomes}")
    changes, = outcomes
    if len(set(changes)) == 1:
        return changes[0]
    by_change: dict[str, list[str]] = defaultdict(list)
    for label, change in zip(PASTE_SIGNAL_KEYS.values(), changes):
        by_change[change].append(label)
    return ", ".join(f"{' and '.join(keys)} {change.lower()}" for change, keys in by_change.items())


def _extract_terminals(
    repo_root: Path,
    read_sources: set[Path],
    available_reports: set[str],
) -> dict[str, object]:
    data = _read_paste_toml(repo_root, "paste/data/terminals.toml", read_sources)
    td = data["terminal_defaults"]
    matrix_rel = f"paste/evidence/{td['matrix']}"
    settings_rel = f"paste/evidence/{td['settings']}"

    matrix_cells: dict[tuple[str, str, str, str], set] = defaultdict(set)
    recorded_versions: dict[str, set[str]] = defaultdict(set)
    for row in _iter_paste_jsonl(repo_root, matrix_rel, read_sources):
        t = str(row["terminal"])
        v = str(row["package_version"])
        recorded_versions[t].add(v)
        matrix_cells[(t, v, str(row["action"]), str(row["bracketed_paste_mode"]))].add(
            _signal_changes_from_capture(row)
        )

    settings_cells: dict[tuple[str, str, str, str], set] = defaultdict(set)
    for row in _iter_paste_jsonl(repo_root, settings_rel, read_sources):
        settings_cells[(
            str(row["terminal"]),
            str(row["setting"]),
            str(row["action"]),
            str(row["bracketed_paste_mode"]),
        )].add(_signal_changes_from_capture(row))

    report_by_key = {
        "alacritty": "alacritty.md",
        "kitty": "kitty.md",
        "stterm": "st.md",
        "wezterm": "wezterm.md",
        "ghostty-web": "ghostty-web.md",
        "xterm.js": "xtermjs.md",
        "tmux": "tmux.md",
        "Zellij": "zellij.md",
    }

    defaults = []
    for record in td["rows"]:
        if "terminal" not in record:
            defaults.append({
                "terminal": None,
                "subject": str(record["subject"]),
                "version": None,
                "measured": False,
                "clipboard": str(record["result"]),
                "primary": str(record["result"]),
                "drop": str(record["result"]),
                "setting": str(record["setting"]),
                "filter_setting": None,
                "prompt": None,
                "settings_section": None,
                "mitigation_link": None,
                "report_path": None,
            })
            continue
        term_id = str(record["terminal"])
        version, = recorded_versions[term_id]
        filtered: dict[str, str] = {}
        profile = record.get("filter_setting")
        if profile:
            for action in PASTE_ACTIONS:
                off = _gesture_outcome(settings_cells, (term_id, str(profile), action, "off"))
                on = _gesture_outcome(settings_cells, (term_id, str(profile), action, "on"))
                if off == on and off in {"Spaces", "Visible symbols", "Removed"}:
                    filtered[action] = off.lower()
            scope = (
                "all three gestures"
                if len(filtered) == 3
                else " and ".join(PASTE_ACTIONS[a].lower() for a in filtered)
            )
            setting_text = f"{record.get('setting', 'Yes')}, {scope}"
        else:
            setting_text = str(record["setting"])

        action_outcomes: dict[str, str] = {}
        prompts = record.get("prompt", {})
        for action in PASTE_ACTIONS:
            off = _gesture_outcome(matrix_cells, (term_id, version, action, "off"))
            on = _gesture_outcome(matrix_cells, (term_id, version, action, "on"))
            result = off if off == on else f"Off: {off.lower()}. On: {on}."
            if action in prompts:
                result = str(prompts[action]).format(delivery=result.lower(), filtered=filtered.get(action))
            action_outcomes[action] = result

        report_page = report_by_key.get(term_id)
        report_path = f"paste/reports/{report_page}" if report_page and report_page in available_reports else None
        defaults.append({
            "terminal": term_id,
            "subject": str(record["subject"]),
            "version": version,
            "measured": True,
            "clipboard": action_outcomes["clipboard"],
            "primary": action_outcomes["primary"],
            "drop": action_outcomes["drop"],
            "setting": setting_text,
            "filter_setting": str(profile) if profile else None,
            "prompt": {str(k): str(v) for k, v in prompts.items()} if prompts else None,
            "settings_section": str(record["settings_section"]),
            "mitigation_link": f"paste/mitigations/terminals.md#{record['settings_section']}",
            "report_path": report_path,
        })

    terminal_comparisons = []
    shared_term_cfg = str(data["terminals"].get("configuration", ""))
    for row in data["terminals"]["rows"]:
        subj = str(row["subject"])
        report_page = report_by_key.get(subj)
        terminal_comparisons.append({
            "subject": subj,
            "revision": str(row["revision"]),
            "configuration": str(row.get("configuration", shared_term_cfg)),
            "bracketed_on": str(row["results"]["bracketed_on"]),
            "bracketed_off": str(row["results"]["bracketed_off"]),
            "evidence": str(row["evidence"]),
            "report_path": f"paste/reports/{report_page}" if report_page and report_page in available_reports else None,
        })

    multiplexer_comparisons = []
    for row in data["multiplexers"]["rows"]:
        subj = str(row["subject"])
        report_page = report_by_key.get(subj)
        multiplexer_comparisons.append({
            "subject": subj,
            "revision": str(row["revision"]),
            "configuration": str(row["configuration"]),
            "bracketed_on": str(row["results"]["bracketed_on"]),
            "bracketed_off": str(row["results"]["bracketed_off"]),
            "evidence": str(row["evidence"]),
            "report_path": f"paste/reports/{report_page}" if report_page and report_page in available_reports else None,
        })

    trials = []
    for row in data["tests"]["rows"]:
        rendered, trial_list = _format_measured_prose(row["results"]["result"])
        subj = str(row["subject"])
        report_page = report_by_key.get(subj)
        trials.append({
            "subject": subj,
            "revision": str(row["revision"]),
            "configuration": str(row["configuration"]),
            "evidence": str(row["evidence"]),
            "rendered_result": rendered,
            "trials": trial_list,
            "report_path": f"paste/reports/{report_page}" if report_page and report_page in available_reports else None,
        })

    return {
        "provenance": {
            "matrix_captures": matrix_rel,
            "settings_captures": settings_rel,
        },
        "defaults": defaults,
        "terminal_comparisons": terminal_comparisons,
        "multiplexer_comparisons": multiplexer_comparisons,
        "trials": trials,
    }


def _extract_shells(repo_root: Path, read_sources: set[Path]) -> dict[str, object]:
    data = _read_paste_toml(repo_root, "paste/data/shells.toml", read_sources)

    ed_cfg = str(data["editors"]["configuration"])
    editors = [
        {
            "subject": str(row["subject"]),
            "revision": str(row["revision"]),
            "configuration": str(row.get("configuration", ed_cfg)),
            "settings": str(row["results"]["settings"]),
            "evidence": str(row["evidence"]),
        }
        for row in data["editors"]["rows"]
    ]

    sig_meta = data["signals"]
    signals = [
        {
            "subject": str(sig_meta["subject"]),
            "revision": str(sig_meta["revision"]),
            "configuration": str(row["configuration"]),
            "evidence": str(sig_meta["evidence"]),
            "results": {
                k: {"ran": int(v["ran"]), "valid": int(v["valid"])}
                for k, v in row["results"].items()
            },
        }
        for row in sig_meta["rows"]
    ]

    guard_meta = data["guards"]
    guards = [
        {
            "subject": str(guard_meta["subject"]),
            "revision": str(guard_meta["revision"]),
            "configuration": str(row["configuration"]),
            "evidence": str(guard_meta["evidence"]),
            "runs": int(row["results"]["runs"]),
            "prompt": {"ran": int(row["results"]["prompt"]["ran"]), "valid": int(row["results"]["prompt"]["valid"])},
            "cat": {"ran": int(row["results"]["cat"]["ran"]), "valid": int(row["results"]["cat"]["valid"])},
        }
        for row in guard_meta["rows"]
    ]

    timing_meta = data["timing"]
    timing = []
    for row in timing_meta["rows"]:
        rendered, trial_list = _format_measured_prose(row["results"]["ran"])
        timing.append({
            "subject": str(timing_meta["subject"]),
            "revision": str(timing_meta["revision"]),
            "configuration": str(row["configuration"]),
            "case": str(row["case"]),
            "evidence": str(timing_meta["evidence"]),
            "rendered_result": rendered,
            "trials": trial_list,
        })

    return {
        "editors": editors,
        "signals": signals,
        "guards": guards,
        "timing": timing,
    }


def _extract_reports(repo_root: Path, read_sources: set[Path]) -> tuple[list[dict[str, str]], set[str]]:
    data = _read_paste_toml(repo_root, "paste/data/reports.toml", read_sources)
    reports = []
    pages: set[str] = set()
    for row in data["reports"]:
        page = str(row["page"])
        report_file = repo_root / "paste" / "reports" / page
        if not report_file.is_file():
            raise FileNotFoundError(f"Report referenced in reports.toml not found: {report_file}")
        pages.add(page)
        reports.append({
            "page": page,
            "component": str(row["component"]),
            "status": str(row["status"]),
            "next": str(row["next"]),
            "report_path": f"paste/reports/{page}",
        })
    return reports, pages


def validate_precomputed_paste_summary(repo_root: Path, obj: object) -> dict[str, object]:
    if not isinstance(obj, dict) or obj.get("schema") != "paste-evidence-summary@1":
        raise ValueError("Precomputed paste/data/summary.json must have schema='paste-evidence-summary@1'")
    for key in ("generated_from", "conformance", "terminals", "shells", "reports"):
        if key not in obj:
            raise ValueError(f"Precomputed paste/data/summary.json missing key: {key}")

    gen_from = obj["generated_from"]
    if not isinstance(gen_from, list) or not gen_from:
        raise ValueError("Precomputed paste/data/summary.json generated_from must be a non-empty list")
    repo_resolved = repo_root.resolve()
    for i, item in enumerate(gen_from):
        if not isinstance(item, dict):
            raise ValueError(f"generated_from[{i}] must be an object")
        rel = item.get("path")
        expected_bytes = item.get("bytes")
        expected_sha = item.get("sha256")
        if (
            not isinstance(rel, str)
            or not rel
            or ".." in Path(rel).parts
            or type(expected_bytes) is not int
            or expected_bytes < 0
            or not isinstance(expected_sha, str)
            or not re.fullmatch(r"[0-9a-f]{64}", expected_sha)
        ):
            raise ValueError(f"Invalid generated_from[{i}] provenance entry")
        target = (repo_root / rel).resolve()
        if not target.is_relative_to(repo_resolved) or not target.is_file():
            raise ValueError(f"generated_from[{i}] missing source file: {rel}")
        actual_bytes, actual_sha = sha256_file(target)
        if actual_bytes != expected_bytes or actual_sha != expected_sha:
            raise ValueError(
                f"generated_from[{i}] provenance mismatch for {rel}: "
                f"expected ({expected_bytes}, {expected_sha}), got ({actual_bytes}, {actual_sha})"
            )

    conformance = obj["conformance"]
    if not isinstance(conformance, dict) or not isinstance(conformance.get("matrices"), list) or not conformance["matrices"]:
        raise ValueError("Precomputed paste/data/summary.json conformance.matrices must be non-empty")
    valid_cell_statuses = {"pass", "fail", "mixed", "refused", "inconclusive", "unmeasured", "na", "invalid"}
    count_keys = (
        "pass_count",
        "fail_count",
        "refused_count",
        "inconclusive_count",
        "invalid_count",
        "na_count",
    )
    for m in conformance["matrices"]:
        if not isinstance(m, dict) or not isinstance(m.get("rows"), list):
            raise ValueError("Invalid conformance matrix entry in precomputed summary.json")
        for row in m["rows"]:
            if not isinstance(row, dict) or not isinstance(row.get("cells"), dict):
                raise ValueError("Invalid matrix row in precomputed summary.json")
            for cell in row["cells"].values():
                if not isinstance(cell, dict) or cell.get("status") not in valid_cell_statuses:
                    raise ValueError("Invalid matrix cell status in precomputed summary.json")
                if any(type(cell.get(k)) is not int or cell[k] < 0 for k in (*count_keys, "total_attempts", "judged_total")):
                    raise ValueError("Invalid matrix cell counts in precomputed summary.json")
                if sum(cell[k] for k in count_keys) != cell["total_attempts"]:
                    raise ValueError("Matrix cell count sum does not match total_attempts")
                if cell["pass_count"] + cell["fail_count"] + cell["refused_count"] + cell["inconclusive_count"] != cell["judged_total"]:
                    raise ValueError("Matrix cell judged_total mismatch in precomputed summary.json")

    if not isinstance(obj["terminals"], dict) or not isinstance(obj["shells"], dict) or not isinstance(obj["reports"], list):
        raise ValueError("Precomputed summary.json terminals/shells/reports have invalid types")
    return obj


def build_paste_summary(repo_root: Path) -> dict[str, object]:
    read_sources: set[Path] = set()
    reports, available_reports = _extract_reports(repo_root, read_sources)
    conformance = _extract_conformance(repo_root, read_sources)
    terminals = _extract_terminals(repo_root, read_sources, available_reports)
    shells = _extract_shells(repo_root, read_sources)

    generated_from = []
    for src in sorted(read_sources, key=lambda p: p.relative_to(repo_root).as_posix()):
        size, digest = sha256_file(src)
        generated_from.append({
            "path": src.relative_to(repo_root).as_posix(),
            "bytes": size,
            "sha256": digest,
        })

    return {
        "schema": "paste-evidence-summary@1",
        "generated_from": generated_from,
        "conformance": conformance,
        "terminals": terminals,
        "shells": shells,
        "reports": reports,
    }


def copy_notices(repo_root: Path, notices_dir: Path) -> None:
    notices_dir.mkdir(parents=True, exist_ok=True)
    candidates: list[tuple[Path, str]] = [
        (repo_root / "LICENSE", "LICENSE"),
        (repo_root / "bounded-unicode" / "src" / "normalization" / "LICENSES.md", "normalization-LICENSES.md"),
        (repo_root / "text-policy" / "src" / "profile" / "x" / "licenses" / "twitter-text.txt", "twitter-text.txt"),
        (repo_root / "text-policy" / "src" / "profile" / "x" / "licenses" / "twemoji-parser.txt", "twemoji-parser.txt"),
    ]
    ucd_licenses = sorted((repo_root / "bounded-unicode" / "tools").glob("ucd-*/UNICODE-LICENSE.txt"))
    for ucd_lic in ucd_licenses:
        candidates.append((ucd_lic, "UNICODE-LICENSE.txt"))

    for src, dst_name in candidates:
        if src.is_file():
            shutil.copyfile(src, notices_dir / dst_name)


def assemble_site(repo_root: Path, out_dir: Path, wasm_path: Path) -> dict[str, object]:
    if not wasm_path.is_file():
        raise FileNotFoundError(f"WASM binary not found: {wasm_path}")

    web_dir = repo_root / "web"
    shared_src = web_dir / "shared"
    debugger_src = web_dir / "debugger"
    paste_src = web_dir / "paste"
    landing_src = web_dir / "index.html"

    for required in (landing_src, shared_src, debugger_src, paste_src):
        if not required.exists():
            raise FileNotFoundError(f"Required web source missing: {required}")

    stage_dir = out_dir.parent / f".{out_dir.name}.staging.{os.getpid()}"
    if stage_dir.exists():
        shutil.rmtree(stage_dir)
    stage_dir.mkdir(parents=True, exist_ok=True)

    try:
        # 1. Landing page (/integrity/)
        shutil.copyfile(landing_src, stage_dir / "index.html")

        # 2. Shared ESM modules (/integrity/shared/*.mjs -> resolves ../shared/*.mjs cleanly)
        shared_dst = stage_dir / "shared"
        shared_dst.mkdir(parents=True, exist_ok=True)
        for mjs in sorted(shared_src.glob("*.mjs")):
            shutil.copyfile(mjs, shared_dst / mjs.name)

        # 3. Debugger workbench (/integrity/text-policy/*)
        tp_dst = stage_dir / "text-policy"
        tp_dst.mkdir(parents=True, exist_ok=True)
        for name in ("index.html", "styles.css"):
            shutil.copyfile(debugger_src / name, tp_dst / name)
        for mjs in sorted(debugger_src.glob("*.mjs")):
            shutil.copyfile(mjs, tp_dst / mjs.name)

        # 4. Packaged WASM binary
        wasm_dst_dir = tp_dst / "wasm"
        wasm_dst_dir.mkdir(parents=True, exist_ok=True)
        wasm_dst = wasm_dst_dir / "integrity_debugger_wasm.wasm"
        shutil.copyfile(wasm_path, wasm_dst)

        # 5. License notices
        copy_notices(repo_root, tp_dst / "notices")

        # 5b. Paste Evidence Explorer (/integrity/paste/*)
        paste_dst = stage_dir / "paste"
        paste_dst.mkdir(parents=True, exist_ok=True)
        for name in ("index.html", "styles.css"):
            shutil.copyfile(paste_src / name, paste_dst / name)
        for mjs in sorted(paste_src.glob("*.mjs")):
            shutil.copyfile(mjs, paste_dst / mjs.name)

        paste_data_dst = paste_dst / "data"
        paste_data_dst.mkdir(parents=True, exist_ok=True)
        precomputed_summary = repo_root / "paste" / "data" / "summary.json"
        if precomputed_summary.is_file():
            raw_summary = precomputed_summary.read_bytes()
            summary_obj = validate_precomputed_paste_summary(
                repo_root, json.loads(raw_summary.decode("utf-8"))
            )
            write_deterministic_json(paste_data_dst / "summary.json", summary_obj)
        else:
            summary_obj = build_paste_summary(repo_root)
            write_deterministic_json(paste_data_dst / "summary.json", summary_obj)

        # 6. Deterministic build metadata & manifest (zero wall-clock timestamps)
        edition_id, edition_digest = read_edition_constants(repo_root)
        git_revision, git_dirty = read_git_state(repo_root)
        wasm_bytes, wasm_sha256 = sha256_file(wasm_dst)

        core_assets = collect_assets(stage_dir)
        build_id_payload = {
            "core_assets": core_assets,
            "edition_digest": edition_digest,
            "edition_id": edition_id,
            "format_version": FORMAT_VERSION,
            "git_dirty": git_dirty,
            "git_revision": git_revision,
            "protocol_version": PROTOCOL_VERSION,
            "wasm_sha256": wasm_sha256,
        }
        build_id = sha256_bytes(b"integrity-debugger:build:v1\0" + canonical_json_bytes(build_id_payload))

        build_meta = {
            "build_id": build_id,
            "edition_digest": edition_digest,
            "edition_id": edition_id,
            "format_version": FORMAT_VERSION,
            "git_dirty": git_dirty,
            "git_revision": git_revision,
            "protocol_version": PROTOCOL_VERSION,
            "wasm_bytes": wasm_bytes,
            "wasm_path": "./wasm/integrity_debugger_wasm.wasm",
            "wasm_sha256": wasm_sha256,
        }
        write_deterministic_json(tp_dst / "build-meta.json", build_meta)

        final_assets = collect_assets(stage_dir, exclude_rel={"manifest.json", "text-policy/manifest.json"})
        manifest = {
            "assets": final_assets,
            "build_id": build_id,
            "edition_digest": edition_digest,
            "edition_id": edition_id,
            "format_version": FORMAT_VERSION,
            "git_dirty": git_dirty,
            "git_revision": git_revision,
            "protocol_version": PROTOCOL_VERSION,
            "wasm": {
                "bytes": wasm_bytes,
                "path": "text-policy/wasm/integrity_debugger_wasm.wasm",
                "sha256": wasm_sha256,
            },
        }
        write_deterministic_json(stage_dir / "manifest.json", manifest)
        write_deterministic_json(tp_dst / "manifest.json", manifest)

        if out_dir.exists():
            shutil.rmtree(out_dir)
        out_dir.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(stage_dir), str(out_dir))
        return manifest
    finally:
        if stage_dir.exists():
            shutil.rmtree(stage_dir, ignore_errors=True)


def write_deterministic_zip(site_dir: Path, zip_path: Path) -> None:
    zip_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_zip = zip_path.parent / f".{zip_path.name}.tmp.{os.getpid()}"
    try:
        with zipfile.ZipFile(tmp_zip, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
            # Include offline loopback server at archive root
            srv_info = zipfile.ZipInfo("serve.py", date_time=FIXED_ZIP_TIME)
            srv_info.compress_type = zipfile.ZIP_DEFLATED
            srv_info.external_attr = 0o100755 << 16
            zf.writestr(srv_info, SERVE_PY_TEMPLATE.encode("utf-8"))

            for file_path in sorted(p for p in site_dir.rglob("*") if p.is_file()):
                rel = file_path.relative_to(site_dir).as_posix()
                info = zipfile.ZipInfo(rel, date_time=FIXED_ZIP_TIME)
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = 0o100644 << 16
                zf.writestr(info, file_path.read_bytes())
        tmp_zip.replace(zip_path)
    finally:
        if tmp_zip.exists():
            tmp_zip.unlink(missing_ok=True)


class DebuggerHttpHandler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, **MIME_MAP}

    def guess_type(self, path: str) -> str:
        suffix = Path(str(path).split("?", 1)[0]).suffix.lower()
        return MIME_MAP.get(suffix, super().guess_type(path))

    def end_headers(self) -> None:
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        super().end_headers()


class ReusableLoopbackServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def serve_site(site_dir: Path, port: int) -> None:
    handler = functools.partial(DebuggerHttpHandler, directory=str(site_dir))
    with ReusableLoopbackServer(("127.0.0.1", port), handler) as httpd:
        bound_port = httpd.server_address[1]
        print(f"Serving Integrity Debugger at http://127.0.0.1:{bound_port}/text-policy/", flush=True)
        print(f"Paste Evidence Explorer: http://127.0.0.1:{bound_port}/paste/", flush=True)
        print(f"Landing page: http://127.0.0.1:{bound_port}/", flush=True)
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            pass


def main(argv: list[str] | None = None) -> int:
    repo_root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description="Assemble deterministic Integrity Debugger static site")
    parser.add_argument(
        "--out",
        type=Path,
        default=repo_root / "target" / "debugger-site",
        help="Output site directory (default: target/debugger-site)",
    )
    parser.add_argument(
        "--wasm",
        type=Path,
        default=repo_root / "target" / "wasm32-unknown-unknown" / "release" / "integrity_debugger_wasm.wasm",
        help="Path to compiled integrity_debugger_wasm.wasm",
    )
    parser.add_argument(
        "--zip",
        type=Path,
        default=None,
        help="Optional output path for deterministic offline ZIP archive",
    )
    parser.add_argument(
        "--serve",
        action="store_true",
        help="Start a 127.0.0.1 loopback HTTP server after assembling",
    )
    parser.add_argument(
        "--port",
        type=int,
        default=0,
        help="Loopback HTTP port when --serve is set (default: 0 ephemeral)",
    )

    args = parser.parse_args(argv)
    out_dir = args.out if args.out.is_absolute() else (repo_root / args.out)
    wasm_path = args.wasm if args.wasm.is_absolute() else (repo_root / args.wasm)

    manifest = assemble_site(repo_root, out_dir, wasm_path)
    print(
        f"Assembled {len(manifest['assets'])} assets -> {out_dir} "
        f"(build_id={manifest['build_id'][:12]}, wasm={manifest['wasm']['bytes']} bytes)",
        flush=True,
    )

    if args.zip is not None:
        zip_path = args.zip if args.zip.is_absolute() else (repo_root / args.zip)
        write_deterministic_zip(out_dir, zip_path)
        z_size, z_sha = sha256_file(zip_path)
        print(f"Wrote offline ZIP -> {zip_path} ({z_size} bytes, sha256={z_sha})", flush=True)

    if args.serve:
        serve_site(out_dir, args.port)

    return 0


if __name__ == "__main__":
    sys.exit(main())
