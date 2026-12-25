"""Run each case through its components and observe the stored values at their destinations.

--record OUT runs every observer and writes a new evidence file. It needs pandoc, Node.js 22
and Chromium besides markdown-it-py, and the text-inspect binary built from this checkout.
--verify runs the components and the markdown-it-py parse again, which are deterministic and
local, and stops if any differs from the saved evidence. The gate runs it.

Usage, from the repository root:
  uv run --offline --no-project --with markdown-it-py==4.3.0 --with mdurl==0.1.2 \\
      python -I destinations/run.py --verify
"""

import argparse
import datetime
import hashlib
import importlib.metadata
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unicodedata
from pathlib import Path

def _load_markdown_it():
    import markdown_it
    import mdurl
    from markdown_it import MarkdownIt

    return markdown_it, mdurl, MarkdownIt

ROOT = Path(__file__).resolve().parent.parent
SUITE = ROOT / "destinations"
INSPECTOR = ROOT / "target/debug/text-inspect"
FONTS = ROOT / "web/tests/fonts.conf"

# Baselines and broken components, implemented without text-policy.
PYTHON_COMPONENTS = {
    "pass-through": lambda text: text,
    "nfc": lambda text: unicodedata.normalize("NFC", text),
    "lf": lambda text: text.replace("\r\n", "\n").replace("\r", "\n"),
    "strip-line-end-spaces": lambda text: re.sub(r"[ \t]+(?=\n|\Z)", "", text),
    "lf-to-paragraph": lambda text: text.replace("\n", "\n\n"),
    "join-lines": lambda text: text.replace("\n", " "),
    "first-word": lambda text: text.split(" ")[0],
    "drop-non-ascii": lambda text: "".join(char for char in text if char.isascii()),
    "fold-nonbreaking": lambda text: text.replace("\u00a0", " ").replace("\u2011", "-").replace("\u00ad", ""),
}


def load_checker():
    spec = importlib.util.spec_from_file_location("destination_check", SUITE / "check.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def package_digest(module):
    """SHA-256 over the relative path and SHA-256 of every file in an installed package, so the
    digest names the code that ran whichever installer put it there."""
    directory = Path(module.__file__).parent
    lines = []
    for path in sorted(directory.rglob("*")):
        if path.is_file() and "__pycache__" not in path.parts:
            lines.append(f"{path.relative_to(directory).as_posix()} {sha256_file(path)}\n")
    return hashlib.sha256("".join(lines).encode()).hexdigest()


# ---------------------------------------------------------------------------------------------
# Components


def run_component(suite, name, text):
    component = suite["component"][name]
    if component["kind"] != "text-policy":
        return {"outcome": "pass", "output": PYTHON_COMPONENTS[name](text)}
    process = subprocess.run([INSPECTOR, *component["args"], "--format=json", "--detail", "-"],
                             input=text.encode("utf-8"), capture_output=True, check=False)
    if process.returncode not in (0, 1):
        return {"outcome": "error", "exit": process.returncode,
                "stderr": process.stderr.decode("utf-8", "replace")[-400:]}
    report = json.loads(process.stdout)
    result = {"outcome": report["outcome"], "policy": report["policy"]["policy_string"]}
    if report["outcome"] == "pass":
        result["output"] = report["output"]
        result["repairs"] = [
            f"{repair['rule']} at {'..'.join(map(str, repair['source'].get('span', [])))} -> "
            + json.dumps(repair["replacement"], ensure_ascii=True)
            for repair in report["accepted"]["repairs"]
        ]
    elif report["outcome"] == "refuse":
        refusal = report["refusal"]
        result["at"] = refusal["at"]["stage"]
        result["refused_by"] = [
            count["subject"]["rule"] if count["subject"]["kind"] == "rule"
            else f"{count['subject'].get('unit', count['subject']['kind'])} {count['subject'].get('direction', '')}".strip()
            for count in refusal["counts"]
        ]
    return result


def component_runs(suite, case, context, component, form):
    """The component's result on what reached it, the value published, and the component's
    result on that value saved again. On the form route the browser sends the field before the
    component sees it; on the client route the component's output goes into the field."""
    route = suite["context"][context]["route"]
    if route == "form":
        if not form or not form.get("submitted"):
            return None, None, None
        run = run_component(suite, component, form["value"])
    else:
        run = run_component(suite, component, case["source"])
    published = run["output"] if run["outcome"] == "pass" else None
    if route == "client":
        published = form["value"] if published is not None and form and form.get("submitted") else None
    resave = run_component(suite, component, published) if published is not None else None
    return run, resave, published


# ---------------------------------------------------------------------------------------------
# Markdown parsers


def render_structure(blocks):
    def item(value):
        return json.dumps(value, ensure_ascii=True) if isinstance(value, str) else value[0]
    return [f"{kind}(" + ", ".join(item(value) for value in items) + ")" for kind, items in blocks]


def append_text(items, text):
    if items and isinstance(items[-1], str):
        items[-1] += text
    else:
        items.append(text)


MARKDOWN_IT_INLINE = {"softbreak": ("soft-break",), "hardbreak": ("hard-break",)}
MARKDOWN_IT_BLOCKS = {"fence": "code_block"}


def markdown_it_observation(md, text):
    """What markdown-it-py makes of one stored post, with the post it parsed."""
    return {"input": text, "structure": markdown_it_structure(md, text), "html": md.render(text)}


def markdown_it_structure(md, text):
    """Top-level blocks with their inline content, from markdown-it-py's token stream."""
    blocks = []
    for token in md.parse(text):
        if token.level == 0 and token.nesting >= 0:
            kind = token.type.removesuffix("_open")
            blocks.append((MARKDOWN_IT_BLOCKS.get(kind, kind), []))
        elif token.type == "inline" and token.level == 1 and blocks:
            items = blocks[-1][1]
            for child in token.children:
                if child.type == "text":
                    append_text(items, child.content)
                else:
                    items.append(MARKDOWN_IT_INLINE.get(child.type, (child.type,)))
    return render_structure(blocks)


PANDOC_BLOCKS = {"Para": "paragraph", "Plain": "paragraph", "Header": "heading", "BulletList": "bullet_list",
                 "OrderedList": "ordered_list", "BlockQuote": "blockquote", "CodeBlock": "code_block",
                 "HorizontalRule": "hr", "RawBlock": "html_block"}
PANDOC_INLINE = {"SoftBreak": ("soft-break",), "LineBreak": ("hard-break",)}


def pandoc_structure(text):
    process = subprocess.run(["pandoc", "-f", "commonmark", "-t", "json"], input=text.encode("utf-8"),
                             capture_output=True, check=True)
    blocks = []
    for block in json.loads(process.stdout)["blocks"]:
        items = []
        if block["t"] in ("Para", "Plain", "Header"):
            for inline in block["c"] if block["t"] != "Header" else block["c"][2]:
                if inline["t"] == "Str":
                    append_text(items, inline["c"])
                elif inline["t"] == "Space":
                    append_text(items, " ")
                else:
                    items.append(PANDOC_INLINE.get(inline["t"], (inline["t"],)))
        blocks.append((PANDOC_BLOCKS.get(block["t"], block["t"]), items))
    return render_structure(blocks)


# ---------------------------------------------------------------------------------------------
# Chromium


def chromium(pages):
    """Observations of every page in one Chromium session, keyed by page ID."""
    unique = {page["id"]: page for page in pages}
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as scratch:
        job = Path(scratch) / "job.json"
        job.write_text(json.dumps({"pages": list(unique.values())}), encoding="utf-8")
        process = subprocess.run(["node", SUITE / "observers/chromium.mjs", job], capture_output=True, check=False,
                                 env={**os.environ, "FONTCONFIG_FILE": str(FONTS)})
    if process.returncode != 0:
        sys.exit("The Chromium observer failed:\n" + process.stderr.decode("utf-8", "replace"))
    return json.loads(process.stdout)


def page_id(kind, *parts):
    return kind + ":" + hashlib.sha256(json.dumps(parts).encode()).hexdigest()[:16]


def font_digest():
    found = subprocess.run(["fc-match", "-f", "%{file}", "DejaVu Sans"], capture_output=True, check=True,
                           env={**os.environ, "FONTCONFIG_FILE": str(FONTS)}).stdout.decode()
    return sha256_file(found)


# ---------------------------------------------------------------------------------------------
# Recording and verifying


def git(*args):
    return subprocess.run(["git", "-C", ROOT, *args], capture_output=True, check=True, text=True).stdout.strip()


def components_header():
    return {
        "text-inspect": {
            "binary_sha256": sha256_file(INSPECTOR),
            "text_policy_tree": git("rev-parse", "HEAD:text-policy"),
            "bounded_unicode_tree": git("rev-parse", "HEAD:bounded-unicode"),
            "uncommitted_changes": bool(git("status", "--porcelain", "--", "text-policy", "bounded-unicode")),
        },
        "python": {"version": sys.version.split()[0], "unicodedata": unicodedata.unidata_version},
    }


def markdown_it_header():
    markdown_it, mdurl, _ = _load_markdown_it()
    return {"version": markdown_it.__version__, "files_sha256": package_digest(markdown_it),
            "mdurl_version": importlib.metadata.version("mdurl"), "mdurl_files_sha256": package_digest(mdurl)}


def record(out):
    _, _, MarkdownIt = _load_markdown_it()
    checker = load_checker()
    suite, experiments = checker.load_suite()
    cases = {case["id"]: case for case in checker.cases_of(experiments)}
    keys = checker.plan(suite, experiments)
    md = MarkdownIt("commonmark")

    # The form route types the case's source into the field; the client route types what the
    # component accepted.
    form_pages = {}
    for key in keys:
        case_id, context, component = key
        ctx = suite["context"][context]
        value = None
        if ctx["route"] == "form":
            value = cases[case_id]["source"]
        elif ctx["route"] == "client":
            run = run_component(suite, component, cases[case_id]["source"])
            value = run["output"] if run["outcome"] == "pass" else None
        if value is not None:
            limit = ctx.get("maxlength")
            form_pages[key] = {"id": page_id("form", value, limit), "kind": "form", "value": value, "maxlength": limit}
    first = chromium(list(form_pages.values())) if form_pages else None
    forms = first["results"] if first else {}

    rows, pages = [], []
    for key in keys:
        case_id, context, component = key
        case, ctx = cases[case_id], suite["context"][context]
        row = {"case": case_id, "context": context, "component": component}
        if key in form_pages:
            row["form"] = forms.get(form_pages[key]["id"])
        run, resave, output = component_runs(suite, case, context, component, row.get("form"))
        if run is not None:
            row["run"] = run
        if resave is not None:
            row["resave"] = resave
        if output is not None:
            if "markdown-it-py" in ctx["observers"]:
                row["markdown-it-py"] = markdown_it_observation(md, output)
                row["pandoc"] = {"input": output, "structure": pandoc_structure(output)}
                html = row["markdown-it-py"]["html"]
                row["page"] = page_id("html", html, ctx["style"], ctx["widths"])
                pages.append({"id": row["page"], "kind": "html", "html": html, "style": ctx["style"], "widths": ctx["widths"]})
            elif ctx["display"] == "label":
                row["page"] = page_id("label", output)
                pages.append({"id": row["page"], "kind": "label", "text": output})
            else:
                row["page"] = page_id("text", output, ctx["style"], ctx["widths"])
                pages.append({"id": row["page"], "kind": "text", "text": output, "style": ctx["style"], "widths": ctx["widths"]})
        rows.append(row)

    second = chromium(pages)
    for row in rows:
        page = row.pop("page", None)
        if page is None:
            continue
        seen = second["results"].get(page)
        if seen is None:
            continue
        if "layouts" in seen:
            row["chromium"] = {"input": seen["input"], "style": seen["style"],
                               "layouts": [{"width": layout["width"], "overflow": layout["overflow"],
                                            "lines": [line["text"] for line in layout["lines"]]}
                                           for layout in seen["layouts"]]}
        else:
            row["chromium"] = seen

    browser = second if second else first
    header = {
        "kind": "run",
        "date": datetime.date.today().isoformat(),
        "observers": {
            "markdown-it-py": markdown_it_header(),
            "pandoc": {
                "version": subprocess.run(["pandoc", "--version"], capture_output=True, check=True,
                                          text=True).stdout.split()[1],
                "binary_sha256": sha256_file(shutil.which("pandoc")),
            },
            "chromium": {
                "product": browser["browser"]["product"],
                "revision": browser["browser"]["revision"],
                "binary_sha256": browser["binary_sha256"],
                "font_sha256": font_digest(),
                "dejavu_sans_loaded": browser["dejavu_sans_loaded"] and (first is None or first["dejavu_sans_loaded"]),
                "ink_check": browser["ink_check"],
            },
        },
        "components": components_header(),
    }
    with open(out, "w", encoding="utf-8") as file:
        for row in [header, *rows]:
            file.write(json.dumps(row, ensure_ascii=True, sort_keys=True) + "\n")
    print(f"Wrote {len(rows)} attempts to {out}")


def check_markdown_it_pin(installed, pins):
    if any(installed[key] != pins[key] for key in installed):
        sys.exit(f"markdown-it-py here differs from its pin: {installed}")


def verify_attempt(suite, case, context, row, now, checker):
    where = f"{case['id']} in {context} under {row['component']}"
    differences = []
    for field, value in now.items():
        if row.get(field) != value:
            differences.append(f"{where}: {field} was {json.dumps(row.get(field), ensure_ascii=True)}, "
                               f"now {json.dumps(value, ensure_ascii=True)}")
    # The pandoc, Chromium and form observations must be of the values recomputed here.
    result = checker.adjudicate(suite, case, context, row, {})
    if result["verdict"] == "invalid":
        differences.append(f"{where}: {result['why']}")
    return differences


def self_test():
    import copy

    try:
        check_markdown_it_pin({"version": "0.0.0"}, {"version": "4.3.0"})
    except SystemExit as err:
        if "differs from its pin" not in str(err):
            raise SystemExit(f"self-test: pin mismatch: unexpected {err!r}") from None
    else:
        raise SystemExit("self-test: pin mismatch did not exit")

    checker = load_checker()
    suite, experiments = checker.load_suite()
    cases = {case["id"]: case for case in checker.cases_of(experiments)}
    _, attempts = checker.read_evidence(SUITE / suite["evidence"], checker.plan(suite, experiments))
    key, row = next(
        (k, r) for k, r in attempts.items()
        if "run" in r and "markdown-it-py" in r and "chromium" in r
    )
    case_id, context, _ = key
    now = {"run": copy.deepcopy(row["run"]), "resave": copy.deepcopy(row.get("resave")),
           "markdown-it-py": copy.deepcopy(row["markdown-it-py"])}
    ok = verify_attempt(suite, cases[case_id], context, row, now, checker)
    if ok:
        raise SystemExit(f"self-test: matching attempt failed: {ok!r}")

    bad_run = {**now, "run": {"outcome": "refuse"}}
    diffs = verify_attempt(suite, cases[case_id], context, row, bad_run, checker)
    if not any(": run was" in d for d in diffs):
        raise SystemExit(f"self-test: mutated run: expected ': run was', got {diffs!r}")

    bad_md = {**now, "markdown-it-py": {"html": "<p>wrong</p>"}}
    diffs = verify_attempt(suite, cases[case_id], context, row, bad_md, checker)
    if not any(": markdown-it-py was" in d for d in diffs):
        raise SystemExit(f"self-test: mutated markdown-it-py: expected ': markdown-it-py was', got {diffs!r}")

    bad_row = {**copy.deepcopy(row), "chromium": "bad"}
    diffs = verify_attempt(suite, cases[case_id], context, bad_row, now, checker)
    if not any("malformed" in d for d in diffs):
        raise SystemExit(f"self-test: corrupted chromium: expected 'malformed', got {diffs!r}")

    print("destinations/run.py self-test passed.")


def verify():
    _, _, MarkdownIt = _load_markdown_it()
    checker = load_checker()
    suite, experiments = checker.load_suite()
    cases = {case["id"]: case for case in checker.cases_of(experiments)}
    header, attempts = checker.read_evidence(SUITE / suite["evidence"], checker.plan(suite, experiments))
    check_markdown_it_pin(markdown_it_header(), suite["observer"]["markdown-it-py"])
    md = MarkdownIt("commonmark")
    differences = []
    for (case_id, context, component), row in attempts.items():
        run, resave, published = component_runs(suite, cases[case_id], context, component, row.get("form"))
        now = {"run": run, "resave": resave}
        if published is not None and "markdown-it-py" in suite["context"][context]["observers"]:
            now["markdown-it-py"] = markdown_it_observation(md, published)
        differences.extend(verify_attempt(suite, cases[case_id], context, row, now, checker))
    if differences:
        print("\n".join(differences), file=sys.stderr)
        sys.exit(f"{len(differences)} saved observations no longer hold. If the change is intended, record a new run "
                 "with destinations/run.py --record, point suite.toml at it and review the verdicts.")
    print(f"The components and the markdown-it-py parse reproduce all {len(attempts)} saved attempts, "
          "and every saved observation is of its attempt's value.")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--record", metavar="OUT", help="run every observer and write a new evidence file")
    mode.add_argument("--verify", action="store_true", help="rerun the deterministic local parts of the saved evidence")
    mode.add_argument("--self-test", action="store_true", help="check failure paths without markdown-it-py or text-inspect")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return
    if not INSPECTOR.is_file():
        sys.exit("Build the inspector first: cargo build --locked --offline -p text-policy --bin text-inspect")
    if args.record:
        record(args.record)
    else:
        verify()


if __name__ == "__main__":
    main()
