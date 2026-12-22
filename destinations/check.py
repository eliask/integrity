"""Recompute the destination verdicts from saved observations and regenerate the results tables.

The evidence holds observations only. This checker decides every verdict from them and the
cases' requirements, refuses an incomplete or inconsistent run, requires every case to fail on
the broken component it names, and compares the tables in destinations/README.md with the ones
it generates.

Usage: uv run --offline --no-project python -I destinations/check.py [--write]
"""

import argparse
import importlib.util
import json
import re
import sys
import tomllib
import unicodedata
from collections import Counter
from difflib import unified_diff
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SUITE = ROOT / "destinations"
COMMAND = "uv run --offline --no-project python -I destinations/check.py"

VERDICTS = ("pass", "fail", "refused", "inconclusive", "invalid")
# The verdicts each refusal contract accepts. A required refusal succeeds only as a refusal, and
# an unacceptable one only as a delivery.
ACCEPTABLE = {"required": {"refused"}, "permitted": {"pass", "refused"}, "unacceptable": {"pass"}}
ROLES = ("ordinary", "discriminating", "neighbour")
# What each expectation needs observed, and which contexts can observe it.
EXPECTATIONS = {
    "structure": {"observers": ("markdown-it-py", "pandoc")},
    "lines": {"observers": ("chromium",)},
    "narrow": {"observers": ("chromium",)},
    "together": {"observers": ("chromium",)},
    "name": {"observers": ("chromium",)},
    "withheld": {"observers": ()},
}
LAYOUT_EXPECTATIONS = ("lines", "narrow", "together")
# What a reader sees where the layout draws these characters: a no-break space as a space, a
# nonbreaking hyphen as a hyphen, and a soft hyphen, which is drawn only at a line break, as a hyphen.
SHOWN_AS = str.maketrans({"\u00a0": " ", "\u2011": "-", "\u00ad": "-"})
# direct: the component checks the value as sent. form: the browser checks and sends the field,
# then the component checks what it sent. client: the component checks the value before it
# enters the field, then the browser checks and sends the field.
ROUTES = ("direct", "form", "client")
COMPONENT_KINDS = ("baseline", "text-policy", "broken")
RULE_ID = re.compile(r"[a-z][a-z0-9-]*@[0-9]")
# Characters escaped in tables because a reader cannot see them or tell them from another.
LOOK_ALIKE = {0x115F, 0x1160, 0x2010, 0x2011, 0x2800, 0x3164, 0xFFA0}


class SuiteError(ValueError):
    pass


def paste_tables():
    spec = importlib.util.spec_from_file_location("paste_tables", ROOT / "scripts/check-paste-tables.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# ---------------------------------------------------------------------------------------------
# The suite: observers, contexts, components and cases


def load_suite(directory=SUITE):
    with (directory / "suite.toml").open("rb") as file:
        suite = tomllib.load(file)
    experiments = []
    for path in sorted((directory / "cases").glob("*.toml")):
        raw = path.read_bytes()
        if not raw.isascii():
            raise SuiteError(f"{path.name}: write characters outside ASCII as escapes")
        text = raw.decode("ascii")
        if RULE_ID.search(text) or "text-policy" in text.lower():
            raise SuiteError(f"{path.name}: a case states what the reader needs and names no rule or library")
        experiments.append(tomllib.loads(text))
    validate(suite, experiments)
    return suite, experiments


def nonempty(value, where):
    if not isinstance(value, str) or not value.strip():
        raise SuiteError(f"{where} must be nonempty text")
    return value


def validate(suite, experiments):
    components, contexts, observers = suite["component"], suite["context"], suite["observer"]
    for name, component in components.items():
        if component.get("kind") not in COMPONENT_KINDS:
            raise SuiteError(f"component {name}: kind must be one of {COMPONENT_KINDS}")
        nonempty(component.get("label"), f"component {name} label")
        nonempty(component.get("does"), f"component {name} does")
        if component["kind"] == "text-policy":
            if not component.get("args") or not nonempty(component.get("policy"), f"component {name} policy").startswith("tp1:"):
                raise SuiteError(f"component {name}: a text-policy component needs its arguments and pinned tp1: policy")
    for name, context in contexts.items():
        if context.get("route") not in ROUTES:
            raise SuiteError(f"context {name}: route must be one of {ROUTES}")
        for observer in context.get("observers", ()):
            if observer not in observers:
                raise SuiteError(f"context {name}: unknown observer {observer}")
        for component in context.get("components", ()):
            if component not in components:
                raise SuiteError(f"context {name}: unknown component {component}")
    seen = set()
    for experiment in experiments:
        number = nonempty(experiment.get("experiment"), "experiment number")
        nonempty(experiment.get("title"), f"experiment {number} title")
        nonempty(experiment.get("question"), f"experiment {number} question")
        roles = {}
        for case in experiment.get("case", ()):
            case_id = nonempty(case.get("id"), f"experiment {number} case id")
            where = f"case {case_id}"
            if case_id in seen:
                raise SuiteError(f"{where}: duplicate id")
            seen.add(case_id)
            if case.get("role") not in ROLES:
                raise SuiteError(f"{where}: role must be one of {ROLES}")
            nonempty(case.get("intent"), f"{where} intent")
            if not isinstance(case.get("source"), str):
                raise SuiteError(f"{where}: source must be text")
            if case.get("refusal") not in ACCEPTABLE:
                raise SuiteError(f"{where}: refusal must be one of {sorted(ACCEPTABLE)}")
            nonempty(case.get("refusal_because"), f"{where} refusal_because")
            if not case.get("contexts"):
                raise SuiteError(f"{where}: no contexts")
            expect = case.get("expect") or {}
            if not expect:
                raise SuiteError(f"{where}: no expected result")
            for context in case["contexts"]:
                if context not in contexts:
                    raise SuiteError(f"{where}: unknown context {context}")
                for key in expect:
                    if key not in EXPECTATIONS:
                        raise SuiteError(f"{where}: unknown expectation {key}")
                    widths = contexts[context].get("widths")
                    if key in LAYOUT_EXPECTATIONS and not widths:
                        raise SuiteError(f"{where}: {context} has no widths for {key}")
                    if key == "narrow" and contexts[context].get("narrow") not in widths:
                        raise SuiteError(f"{where}: {context} has no narrow width among its widths")
                    missing = set(EXPECTATIONS[key]["observers"]) - set(contexts[context]["observers"])
                    if missing:
                        raise SuiteError(f"{where}: {context} has no observer {sorted(missing)} for {key}")
                roles.setdefault(context, set()).add(case["role"])
            if ("withheld" in expect) != (case["refusal"] == "required") or expect.get("withheld", True) is not True:
                raise SuiteError(f"{where}: a required refusal and expect.withheld = true go together")
            cited = set()
            for cite in case.get("cite", ()):
                if cite.get("for") not in expect:
                    raise SuiteError(f"{where}: citation for {cite.get('for')!r}, which the case does not expect")
                nonempty(cite.get("source"), f"{where} citation source")
                if "url" in cite:
                    nonempty(cite.get("says"), f"{where} citation of {cite['url']}")
                elif cite.get("reviewed") is not False or not cite["source"].startswith("Reader judgement: "):
                    raise SuiteError(f"{where}: a citation without a URL is a reader judgement with reviewed = false until reviewed")
                cited.add(cite["for"])
            if uncited := set(expect) - cited:
                raise SuiteError(f"{where}: no source for {sorted(uncited)}")
            known_bad = case.get("known_bad") or {}
            if known_bad.get("context") not in case["contexts"]:
                raise SuiteError(f"{where}: the known-bad configuration must use one of the case's contexts")
            if components.get(known_bad.get("component"), {}).get("kind") not in ("baseline", "broken"):
                raise SuiteError(f"{where}: the known-bad component must be a baseline or a broken component")
        for context, found in roles.items():
            if "ordinary" not in found or not found - {"ordinary"}:
                raise SuiteError(f"experiment {number}, {context}: needs an ordinary case and a discriminating or neighbour case")


def cases_of(experiments):
    return [case for experiment in experiments for case in experiment["case"]]


def plan(suite, experiments):
    """Every attempt a complete run holds: each case in each of its contexts under each of the
    context's components, plus the case's known-bad configuration."""
    keys = []
    for case in cases_of(experiments):
        for context in case["contexts"]:
            components = list(suite["context"][context]["components"])
            if case["known_bad"]["context"] == context and case["known_bad"]["component"] not in components:
                components.append(case["known_bad"]["component"])
            keys.extend((case["id"], context, component) for component in components)
    return keys


# ---------------------------------------------------------------------------------------------
# Evidence


def read_evidence(path, keys):
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines:
        raise SuiteError(f"{path.name}: empty")
    header = json.loads(lines[0])
    if header.get("kind") != "run":
        raise SuiteError(f"{path.name}: the first line must describe the run")
    attempts = {}
    for number, line in enumerate(lines[1:], 2):
        row = json.loads(line)
        key = (row.get("case"), row.get("context"), row.get("component"))
        if key in attempts:
            raise SuiteError(f"{path.name}:{number}: duplicate attempt {key}")
        attempts[key] = row
    wanted = set(keys)
    if unknown := set(attempts) - wanted:
        raise SuiteError(f"{path.name}: attempts the suite does not plan: {sorted(unknown)}")
    if missing := wanted - set(attempts):
        raise SuiteError(f"{path.name}: planned attempts missing: {sorted(missing)}")
    return header, attempts


def observer_problems(suite, header):
    """Why each observer's results from this run cannot be used, or None when they can."""
    found = header.get("observers", {})
    problems = {}
    for name, pins in suite["observer"].items():
        seen = found.get(name)
        if not isinstance(seen, dict):
            problems[name] = "the run does not identify it"
            continue
        wrong = [key for key in pins if key not in ("label", "about", "observes") and seen.get(key) != pins[key]]
        if wrong:
            problems[name] = "differs from its pin in " + ", ".join(wrong)
        elif name == "chromium" and not (seen.get("dejavu_sans_loaded") and seen.get("ink_check") == {"letter": True, "empty": False}):
            problems[name] = "its font or ink check failed"
        else:
            problems[name] = None
    return problems


# ---------------------------------------------------------------------------------------------
# Verdicts


def structure_holds(expected, attempt, observers):
    """True when every parser shows the expected structure, False when a parser shows another
    and none shows the expected one, and None when a parser is missing or they disagree."""
    seen = [attempt.get(observer, {}).get("structure") for observer in observers]
    if all(value == expected for value in seen):
        return True
    if any(value is not None and value != expected for value in seen) and expected not in seen:
        return False
    return None


def layout(chromium, width):
    """The lines a reader saw at one width, or None when that width was not observed."""
    for entry in (chromium or {}).get("layouts", ()):
        if entry.get("width") == width:
            return [line.translate(SHOWN_AS) for line in entry["lines"]]
    return None


def split_widths(ctx, chromium, tokens):
    """The widths at which one of the tokens is not on a single line, or None when a width was
    not observed."""
    split = []
    for width in ctx["widths"]:
        lines = layout(chromium, width)
        if lines is None:
            return None
        if not all(any(token in line for line in lines) for token in tokens):
            split.append(width)
    return split


def nfc(text):
    """Canonically equivalent spellings look the same to a reader."""
    return None if text is None else unicodedata.normalize("NFC", text)


def requirement_results(suite, case, context, attempt, published):
    expect, ctx = case["expect"], suite["context"][context]
    chromium = attempt.get("chromium")
    results = {}
    for key, expected in expect.items():
        if key == "withheld":
            results[key] = False
        elif key == "structure":
            results[key] = structure_holds(expected, attempt, EXPECTATIONS["structure"]["observers"])
        elif key in ("lines", "narrow"):
            lines = layout(chromium, max(ctx["widths"]) if key == "lines" else ctx["narrow"])
            results[key] = None if lines is None else lines == expected
        elif key == "together":
            split = split_widths(ctx, chromium, expected)
            results[key] = None if split is None else not split
        elif key == "name":
            results[key] = None if chromium is None else (
                [nfc(line) for line in chromium.get("lines", [])] == [nfc(expected)] and chromium.get("ink") is True
                and nfc(chromium.get("accessible_name")) == nfc(expected))
    resave = attempt.get("resave")
    results["reopen"] = None if resave is None else (resave.get("outcome") == "pass" and resave.get("output") == published)
    return results


def adjudicate(suite, case, context, attempt, problems):
    """The verdict of one attempt, why, and whether the component saw the value."""
    ctx = suite["context"][context]
    broken = [f"{name} {problems[name]}" for name in ctx["observers"] if problems.get(name)]
    if broken:
        return "invalid", "; ".join(broken), False
    component = suite["component"][attempt["component"]]
    run = attempt.get("run")
    if (component["kind"] == "text-policy" and isinstance(run, dict) and run.get("outcome") in ("pass", "refuse")
            and run.get("policy") != component["policy"]):
        return "invalid", "the inspector did not report the pinned policy", False
    form = attempt.get("form")

    def browser_sent():
        """None when the browser sent the field, else the verdict when it did not."""
        if not isinstance(form, dict) or "submitted" not in form:
            return "inconclusive", "no form observation"
        if not form["submitted"]:
            if form.get("value_missing") is True:
                return "refused", "the browser refused the empty field"
            return "inconclusive", "the browser neither sent nor flagged the field"
        return None

    if ctx["route"] == "form" and (stopped := browser_sent()):
        return *stopped, False
    if not isinstance(run, dict):
        return "inconclusive", "no component result", False
    if run.get("outcome") == "refuse":
        return "refused", "refused: " + ", ".join(run.get("refused_by", ["no reason given"])), True
    if run.get("outcome") != "pass" or not isinstance(run.get("output"), str):
        return "inconclusive", f"the component ended with {run.get('outcome')!r}", True
    published = run["output"]
    if ctx["route"] == "client":
        if stopped := browser_sent():
            return *stopped, True
        published = form["value"]
    results = requirement_results(suite, case, context, attempt, published)
    failed = sorted(key for key, value in results.items() if value is False)
    unknown = sorted(key for key, value in results.items() if value is None)
    if failed:
        return "fail", "failed: " + ", ".join(failed), True
    if unknown:
        return "inconclusive", "not observed: " + ", ".join(unknown), True
    return "pass", "met: " + ", ".join(sorted(results)), True


def contribution(case, verdict, reached, reference):
    """What the component changed compared with pass-through on the same case and context."""
    if {verdict, reference} & {"inconclusive", "invalid"}:
        return "unknown"
    if not reached:
        return "not reached"
    ok, ok_reference = verdict in ACCEPTABLE[case["refusal"]], reference in ACCEPTABLE[case["refusal"]]
    if ok and not ok_reference:
        return "fixed"
    if ok_reference and not ok:
        return "broke"
    if not ok:
        return "not fixed"
    return "none" if verdict == reference else "changed"


def judge(suite, experiments, header, attempts):
    problems = observer_problems(suite, header)
    cases = {case["id"]: case for case in cases_of(experiments)}
    judged = {}
    for key, attempt in attempts.items():
        case_id, context, _ = key
        verdict, why, reached = adjudicate(suite, cases[case_id], context, attempt, problems)
        judged[key] = {"verdict": verdict, "why": why, "reached": reached}
    for key, result in judged.items():
        case_id, context, component = key
        reference = judged[(case_id, context, "pass-through")]["verdict"]
        result["contribution"] = "reference" if component == "pass-through" else contribution(
            cases[case_id], result["verdict"], result["reached"], reference)
    return judged, problems


def check_witnesses(experiments, judged):
    """Every case must fail, or refuse when refusal is unacceptable, on its known-bad
    configuration, so the case is shown able to tell a wrong delivery from a right one."""
    for case in cases_of(experiments):
        bad = case["known_bad"]
        result = judged[(case["id"], bad["context"], bad["component"])]
        if result["verdict"] in ACCEPTABLE[case["refusal"]] or result["verdict"] in ("inconclusive", "invalid"):
            raise SuiteError(f"case {case['id']}: its known-bad configuration {bad['component']} in "
                             f"{bad['context']} got {result['verdict']}, so the case does not discriminate")


# ---------------------------------------------------------------------------------------------
# Tables


def visible(text):
    """Text for a table cell, in the inspector's notation: a space a reader cannot see as the
    symbol for space, a line feed as the return symbol, a backslash doubled, and invisible,
    look-alike and combining characters and those outside the Basic Multilingual Plane, such as
    emoji, whose display varies, as escapes such as \\u{00A0}."""
    out = []
    for index, char in enumerate(text):
        code = ord(char)
        if char == " ":
            inner = 0 < index < len(text) - 1 and text[index - 1] not in " \n" and text[index + 1] not in " \n"
            out.append(" " if inner else "␠")
        elif char == "\n":
            out.append("⏎")
        elif char == "\\":
            out.append("\\\\")
        elif (unicodedata.category(char)[0] in "LNPS" and code not in LOOK_ALIKE and code < 0x10000
              and char not in "|`" and (code > 0x7f or char.isprintable())):
            out.append(char)
        else:
            out.append(f"\\u{{{code:04X}}}")
    return "".join(out)


def code(text):
    return f"`{visible(text)}`" if text else "(empty)"


def reached_reader(suite, case, context, attempt, result):
    """What a reader of the destination got, in a few words."""
    verdict = result["verdict"]
    if verdict == "invalid":
        return "invalid"
    if verdict == "refused":
        return "refused by the browser" if not result["reached"] else "refused"
    chromium = attempt.get("chromium")
    if chromium is None:
        return "not observed"
    if "ink" in chromium:
        if not chromium.get("ink"):
            name = chromium.get("accessible_name")
            told = "empty accessible name" if not name else f"accessible name {code(name)}"
            return f"blank entry, {told}"
        text = code(" ".join(chromium.get("lines", [])))
        name = chromium.get("accessible_name")
        return text if name == " ".join(chromium.get("lines", [])) else f"{text}, accessible name {code(name or '')}"
    ctx = suite["context"][context]

    def shown(width):
        lines = layout(chromium, width)
        return "not observed" if lines is None else " / ".join(code(line) for line in lines) or "nothing shown"

    if "together" in case["expect"]:
        split = split_widths(ctx, chromium, case["expect"]["together"])
        if split:
            return f"split at {len(split)} of {len(ctx['widths'])} widths, as at {max(split)} px: {shown(max(split))}"
    if "narrow" in case["expect"]:
        width = ctx["narrow"]
        overflow = any(entry["width"] == width and entry["overflow"] for entry in chromium.get("layouts", ()))
        return f"at {width} px: {shown(width)}" + (", wider than the column" if overflow else "")
    return shown(max(ctx["widths"]))


VERDICT_WORD = {"pass": "Pass", "fail": "Fail", "refused": "Refused", "inconclusive": "Inconclusive", "invalid": "Invalid"}


def results_table(suite, experiments, context, attempts, judged, markdown_table):
    components = suite["context"][context]["components"]
    headers = ["Result for each case", "Source", *(suite["component"][name]["label"] for name in components)]
    rows = []
    for case in cases_of(experiments):
        if context not in case["contexts"]:
            continue
        cells = []
        for component in components:
            key = (case["id"], context, component)
            result = judged[key]
            shown = reached_reader(suite, case, context, attempts[key], result)
            word = VERDICT_WORD[result["verdict"]]
            if result["verdict"] == "refused":
                refused = {"required": "Refused as required", "permitted": "Refused",
                           "unacceptable": "Refused, unnecessary"}[case["refusal"]]
                cells.append(f"**{refused}**" + ("" if result["reached"] else " by the browser"))
            else:
                cells.append(f"**{word}**: {shown}")
        rows.append([f"`{case['id']}`", code(case["source"]), *cells])
    return markdown_table(headers, rows)


def summary_table(suite, experiments, context, judged, markdown_table):
    cases = [case for case in cases_of(experiments) if context in case["contexts"]]
    headers = [f"Cases out of {len(cases)}", "Right: delivered", "Right: refused", "Wrong: refused",
               "Wrong: delivered", "Unknown", "Changed from pass-through"]
    rows = []
    for component in suite["context"][context]["components"]:
        counts, changes = Counter(), Counter()
        for case in cases:
            result = judged[(case["id"], context, component)]
            verdict = result["verdict"]
            if verdict == "pass":
                counts["pass"] += 1
            elif verdict == "refused":
                counts["unnecessary" if case["refusal"] == "unacceptable" else "refused"] += 1
            elif verdict == "fail":
                counts["fail"] += 1
            else:
                counts["unknown"] += 1
            changes[result["contribution"]] += 1
        if component == "pass-through":
            compared = "reference"
        else:
            parts = [f"fixed {changes['fixed']}", f"broke {changes['broke']}"]
            if changes["not reached"]:
                parts.append(f"not reached {changes['not reached']}")
            compared = ", ".join(parts)
        rows.append([suite["component"][component]["label"], str(counts["pass"]), str(counts["refused"]),
                     str(counts["unnecessary"]), str(counts["fail"]), str(counts["unknown"]), compared])
    return markdown_table(headers, rows, numeric=headers[1:6])


def witness_table(suite, experiments, attempts, judged, markdown_table):
    rows = []
    for case in cases_of(experiments):
        bad = case["known_bad"]
        key = (case["id"], bad["context"], bad["component"])
        result = judged[key]
        rows.append([f"`{case['id']}`", suite["context"][bad["context"]]["label"],
                     suite["component"][bad["component"]]["label"],
                     f"**{VERDICT_WORD[result['verdict']]}**: {reached_reader(suite, case, bad['context'], attempts[key], result)}"])
    return markdown_table(["Case", "Destination", "Broken component", "Result, which must be wrong"], rows)


def expectation_text(case):
    parts = []
    for key, value in case["expect"].items():
        if key == "structure":
            parts.append("parsed as " + "; ".join(f"`{block}`" for block in value))
        elif key == "lines":
            parts.append("shown as " + " / ".join(code(line) for line in value))
        elif key == "narrow":
            parts.append("in a narrow column shown as " + " / ".join(code(line) for line in value))
        elif key == "together":
            parts.append(" and ".join(code(token) for token in value) + " on one line at every width")
        elif key == "name":
            parts.append(f"shown and announced as {code(value)}")
        elif key == "withheld":
            parts.append("no entry published")
    return "; ".join(parts)


def cases_table(experiment, markdown_table):
    rows = []
    for case in experiment["case"]:
        sources = []
        for cite in case["cite"]:
            if "url" in cite:
                sources.append(f"[{cite['source']}]({cite['url']})")
            else:
                sources.append(cite["source"].removeprefix("Reader judgement: ").rstrip(".") + " (reader judgement, not yet reviewed)")
        rows.append([f"`{case['id']}`", case["role"], case["intent"], expectation_text(case),
                     case["refusal"], " · ".join(dict.fromkeys(sources))])
    return markdown_table(["Case", "Role", "Intent", "The reader needs", "A refusal is", "Sources"], rows)


def components_table(suite, markdown_table):
    rows = [[component["label"], f"`{component['does']}`" if component["kind"] == "text-policy" else component["does"]]
            for component in suite["component"].values()]
    return markdown_table(["Component", "What it does"], rows)


def observers_list(suite, problems):
    lines = []
    for name, observer in suite["observer"].items():
        state = "" if problems[name] is None else f" Its results from this run are invalid: {problems[name]}."
        lines.append(f"- [{observer['label']}]({observer['about']}) {observer['observes']}.{state}")
    return "\n".join(lines)


def tables(suite, experiments, header, attempts, judged, problems):
    module = paste_tables()
    table = module.markdown_table
    # In page order: each destination's counts, then what reached its readers.
    out = {}
    for context in ("markdown", "plain", "narrow-prose", "label-form", "label-api", "maxlength-server", "maxlength-client"):
        out[f"summary-{context}"] = summary_table(suite, experiments, context, judged, table)
        out[f"results-{context}"] = results_table(suite, experiments, context, attempts, judged, table)
    by_id = {experiment["experiment"]: experiment for experiment in experiments}
    out["cases-markdown"] = cases_table(by_id["markdown-line-breaks"], table)
    out["cases-nonbreaking"] = cases_table(by_id["nonbreaking-characters"], table)
    out["cases-labels"] = cases_table(by_id["required-names"], table)
    out["cases-length"] = cases_table(by_id["field-length"], table)
    out["witnesses"] = witness_table(suite, experiments, attempts, judged, table)
    out["components"] = components_table(suite, table)
    out["observers"] = observers_list(suite, problems)
    return out, module.replace_tables


def main(argv=None):
    parser = argparse.ArgumentParser(description="Check the destination results against their evidence.",
                                     epilog=f"Refresh the tables with: {COMMAND} --write")
    parser.add_argument("--write", action="store_true", help="regenerate the tables in destinations/README.md")
    args = parser.parse_args(argv)
    page = "destinations/README.md"
    try:
        suite, experiments = load_suite()
        keys = plan(suite, experiments)
        header, attempts = read_evidence(SUITE / suite["evidence"], keys)
        judged, problems = judge(suite, experiments, header, attempts)
        check_witnesses(experiments, judged)
        generated, replace_tables = tables(suite, experiments, header, attempts, judged, problems)
        original = (ROOT / page).read_text(encoding="utf-8")
        rendered = replace_tables(page, original, generated)
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f"Destination results: {error}")
    if rendered != original:
        if args.write:
            (ROOT / page).write_text(rendered, encoding="utf-8")
            print(f"Updated {page}")
        else:
            sys.stderr.writelines(unified_diff(original.splitlines(keepends=True), rendered.splitlines(keepends=True),
                                               fromfile=page, tofile=f"{page} (from the evidence)", n=0))
            sys.exit(f"Review the table differences, then run {COMMAND} --write to regenerate.")
    counts = Counter(result["verdict"] for result in judged.values())
    print(f"{len(judged)} attempts in {len(cases_of(experiments))} cases match the tables: "
          + ", ".join(f"{counts[verdict]} {verdict}" for verdict in VERDICTS)
          + f". Every case failed on its known-bad configuration.")


if __name__ == "__main__":
    main()
