"""Verify the failure catalogue and regenerate its Markdown with --write."""

# The checker guards against rot by confirming that each cited test exists and mentions
# the rules and examples specified in its citation, while review checks whether the test supports the claim.

import argparse
import ast
import json
import os
import re
import subprocess
import sys
import tomllib
import unicodedata
from difflib import unified_diff
from functools import cache
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
CATALOGUE = ROOT / "comparisons/classes.toml"
APPROVALS = ROOT / "comparisons/verified-sources.md"
SOURCE_REVIEW = ROOT / "notes_internal/catalogue/verified-sources.md"
PAGE = ROOT / "docs/failure-classes.md"
COMMAND = "uv run --offline --no-project python -I scripts/check-catalogue.py"
TICK = chr(96)
FIELDS = {"family", "class", "description", "example", "consequence", "handling",
          "status", "incidents", "gaps"}
STATUSES = {"gate-tested", "evidence-only", "unsupported"}
# The paste comparison pages also contain recorded results.
EVIDENCE_LINK = re.compile(r"\[[^\[\]]+\]\(\.\./(paste/(?:evidence|comparisons)/[\w./-]+)(?:#[\w-]+)?\)")
URL = r"<(https://[^<>\s]+)>"
APPROVAL = re.compile(rf"^- (verified|partly) {URL}$", re.MULTILINE)
REVIEW_ROW = re.compile(r"^\|[^|\n]*\|([^|\n]+)\|\s*(verified|partly)\s*\|", re.MULTILINE)
RUST_SUITE = re.compile(r"\s*Running (?:unittests )?\S+ \((.+)\)")
RUST_PASSED = re.compile(r"test (\w+(?:::\w+)*) \.\.\. ok")
PYTHON_SUITE = re.compile(r"== (scripts/test-[\w-]+\.py) ==")
PYTHON_PASSED = re.compile(r"(test_\w+) \(__main__\.(\w+)\.\1\) \.\.\. ok")
def _policy_id_pattern():
    data = tomllib.loads((ROOT / "text-policy/catalogue.toml").read_text(encoding="utf-8"))
    ids = {
        entry["id"].split("@", 1)[0]
        for section in ("rules", "packs", "fields")
        for entry in data.get(section, [])
        if "-" in entry["id"]
    }
    bare = "|".join(re.escape(item) for item in sorted(ids, key=len, reverse=True))
    return re.compile(rf"`[^`]+`|(?<![\w@-])(?:[a-z][a-z0-9-]*@\d+(?:-\d{{2}})?|{bare})(?![\w@-])")


CODE_SPAN_OR_POLICY_ID = _policy_id_pattern()
CLI_CHECK_KEYS = {"args", "input", "outcome", "rule", "repaired_by", "accepted"}
CLI_CHECK_OUTCOMES = {"pass", "refuse", "clear", "attention", "invalid"}
CLI_ESCAPE = re.compile(r"\\(?:u\{([0-9a-fA-F]{1,6})\}|x([0-9a-fA-F]{2})|([nrt\\]))")
RUST_TEST = re.compile(
    r"^[ \t]*#\[test\]\s*(?:#\[[^\n]*\]\s*)*fn (\w+)\(\)\s*(?:->\s*[^{};]+?)?\s*\{",
    re.M,
)
RUST_SCOPE = re.compile(r"\bmod\s+(\w+)\s*\{|[{}]")
RUST_LITERAL_OR_COMMENT = re.compile(
    r'''(?P<comment>//[^\n]*|/\*)|\b(?:b|c)?r(?P<hashes>\#*)".*?"(?P=hashes)'''
    r'''|"(?:\\.|[^"\\])*"|'(?:\\u\{[0-9a-fA-F_]+\}|\\x[0-9a-fA-F]{2}|\\.|[^'\\\n])' ''',
    re.S | re.X,
)
BLOCK_COMMENT = re.compile(r"/\*|\*/")

# NormalizationTest.txt has an FF1A row. This test checks every row in the corpus.
EXPECTATION_EXCEPTIONS = {
    (
        "text-policy/src/profile/tests/normalization_conformance.rs::"
        "whole_and_segmented_nfc_follow_all_five_corpus_columns",
        "scalar",
        "U+FF1A",
    ): "NormalizationTest.txt",
}


def approvals():
    rows = APPROVAL.findall(APPROVALS.read_text(encoding="utf-8"))
    allowed = {url: status for status, url in rows}
    if not allowed or len(allowed) != len(rows):
        raise ValueError(f"{APPROVALS.name} needs unique reviewed URLs")
    # CI has the public citation list. Where the source review is available,
    # require the same URL and status there before accepting a citation.
    if SOURCE_REVIEW.is_file():
        reviewed = {
            (url, status)
            for links, status in REVIEW_ROW.findall(SOURCE_REVIEW.read_text(encoding="utf-8"))
            for url in re.findall(URL, links)
        }
        for item in allowed.items():
            if item not in reviewed:
                raise ValueError(f"URL or review status absent from {SOURCE_REVIEW.name}: {item}")
    return allowed


def text(value):
    if not isinstance(value, str) or not value.strip() or any(
        char in "|\u2028\u2029" or unicodedata.category(char) in {"Cc", "Cf", "Cs"}
        for char in value
    ):
        raise ValueError(f"expected nonempty single-line text without raw controls or pipes: {value!r}")
    return value


def passing_tests(results):
    """Use Cargo's executable paths to disambiguate suites with the same name."""
    artifacts = {}
    rust, python = set(), set()
    suite = None
    for line in results.splitlines():
        if line.startswith('{"reason":'):
            record = json.loads(line)
            if (record["reason"] == "compiler-artifact" and record["profile"]["test"]
                    and record["executable"]):
                artifacts[Path(record["executable"]).resolve()] = Path(record["target"]["src_path"])
        elif match := RUST_SUITE.fullmatch(line):
            suite = artifacts[Path(match[1]).resolve()]
        elif match := PYTHON_SUITE.fullmatch(line):
            suite = ROOT / match[1]
        elif line.lstrip().startswith("Doc-tests "):
            suite = None
        elif suite is not None:
            if suite.suffix == ".rs" and (match := RUST_PASSED.fullmatch(line)):
                rust.add((suite, match[1]))
            if suite.suffix == ".py" and (match := PYTHON_PASSED.fullmatch(line)):
                python.add((suite, f"{match[2]}.{match[1]}"))
    return rust | python


def rust_source(source):
    """Mask literals for brace matching and strip comments from expectation checks."""
    structure, uncommented = list(source), list(source)
    at = 0
    while match := RUST_LITERAL_OR_COMMENT.search(source, at):
        start, at = match.span()
        if match["comment"] == "/*":
            depth = 1
            while depth:
                closing = BLOCK_COMMENT.search(source, at)
                if closing is None:
                    raise ValueError("unclosed Rust block comment")
                depth += 1 if closing[0] == "/*" else -1
                at = closing.end()
        blank = ["\n" if char == "\n" else " " for char in source[start:at]]
        structure[start:at] = blank
        if match["comment"]:
            uncommented[start:at] = blank
    return "".join(structure), "".join(uncommented)


@cache
def rust_tests(source):
    structure, uncommented = rust_source(source.read_text(encoding="utf-8"))
    scopes = []
    headers = {match.end(): match[1] for match in RUST_TEST.finditer(structure)}
    tests = {}
    for match in RUST_SCOPE.finditer(structure):
        if match[0] != "}":
            scopes.append((match[1], match.end()))
            continue
        _, start = scopes.pop()
        if name := headers.get(start):
            modules = [module for module, _ in scopes if module]
            tests.setdefault(name, []).append((modules, uncommented[start:match.start()]))
    return tests


def rust_test(source, name):
    package, directory, *parts = source.relative_to(ROOT).parts
    if directory == "tests" and len(parts) == 1:
        crate, modules = source, []
    elif directory == "src" and parts[0] != "bin":
        crate = ROOT / package / "src/lib.rs"
        stem = source.stem
        modules = parts[:-1] + ([] if stem in {"lib", "mod"} else [stem])
    else:
        raise ValueError("cite a library module or a workspace integration test")
    functions = rust_tests(source).get(name, [])
    if len(functions) != 1:
        raise ValueError(f"expected one #[test] function named {name}")
    inline_modules, body = functions[0]
    return (crate, "::".join([*modules, *inline_modules, name])), body


def python_test(source, name):
    owner, _, method = name.partition(".")
    module = ast.parse(source.read_text(encoding="utf-8"), filename=source.name)
    functions = [
        function
        for node in module.body
        if isinstance(node, ast.ClassDef) and node.name == owner
        and any(ast.unparse(base) in {"unittest.TestCase", "TestCase"} for base in node.bases)
        for function in node.body
        if isinstance(function, ast.FunctionDef) and function.name == method and method.startswith("test_")
    ]
    if len(functions) != 1:
        raise ValueError(f"expected one unittest method named {name}")
    return (source, name), ast.unparse(ast.Module(body=functions[0].body, type_ignores=[]))


def parse_rule_id_constants(source):
    if "pub const ALL: &'static [Self] = &[" not in source:
        raise ValueError("missing RuleId::ALL in ids.rs")
    all_block = source.split("pub const ALL: &'static [Self] = &[", 1)[1].split("];", 1)[0]
    all_consts = re.findall(r"Self::(\w+)", all_block)
    const_to_inner = dict(
        re.findall(r"pub const (\w+): Self = Self\(RuleIdInner::(\w+)\);", source)
    )
    inner_to_id = dict(
        re.findall(
            r'RuleIdInner::(\w+)\s*=>\s*&RuleDescriptor\s*\{\s*id:\s*"([^"\n]+)"',
            source,
        )
    )
    if not all_consts or len(all_consts) != len(inner_to_id):
        raise ValueError("RuleId::ALL and RuleId::descriptor in ids.rs do not match")
    mapping = {}
    for const in all_consts:
        inner = const_to_inner.get(const)
        rule_id = inner_to_id.get(inner) if inner else None
        if not rule_id:
            raise ValueError(f"missing RuleDescriptor id for RuleId::{const}")
        mapping[rule_id] = const
    return mapping


@cache
def rule_id_constants():
    source = (ROOT / "text-policy/src/ids.rs").read_text(encoding="utf-8")
    return parse_rule_id_constants(source)


@cache
def rule_variants():
    source = (ROOT / "text-policy/src/lib.rs").read_text(encoding="utf-8")
    if "choices!(Rule {" not in source:
        return {}
    choices = source.split("choices!(Rule {", 1)[1].split("});", 1)[0]
    return {rule: variant for variant, rule in re.findall(r'(\w+) => "([^"\n]+)"', choices)}


def has_expectation(kind, value, body):
    value = text(value)
    if kind == "rule":
        constants = rule_id_constants()
        variants = rule_variants()
        if value == "repertoire":
            return (
                has_expectation("id", value, body)
                or re.search(r"\b(?:PolicyMatcher::Repertoire|Subject::Repertoire|Reason::OutsideRepertoire)\b", body)
                or (value in variants and re.search(rf"\bRule::{variants[value]}\b", body))
            )
        if value in constants:
            const = constants[value]
            return (
                has_expectation("id", value, body)
                or re.search(rf"\bRuleId::{const}\b", body)
                or (value in variants and re.search(rf"\bRule::{variants[value]}\b", body))
            )
    if kind == "id" and re.fullmatch(r"[a-z][a-z0-9-]*(?:@\d+(?:-\d{2})?)?", value):
        # The ID as a whole token inside a string literal, such as "candidate: label [0,3)".
        token = rf"(?<![\w@-]){re.escape(value)}(?![\w@-])"
        return bool(re.search(rf'"[^"\n]*{token}[^"\n]*"', body)) or f"'{value}'" in body
    if kind == "scalar" and re.fullmatch(r"U\+[0-9A-F]{4,6}", value):
        scalar = chr(int(value[2:], 16))
        if unicodedata.category(scalar) == "Cs":
            raise ValueError(f"not a Unicode scalar: {value}")
        code = f"{ord(scalar):X}"
        return (ord(scalar) > 0x7F and scalar in body) or re.search(
            rf"(?i)\\u\{{0*{code}\}}|\b0x0*{code}\b", body
        )
    if kind == "bytes" and re.fullmatch(r"(?:\\x[0-9A-F]{2})+", value):
        return value.lower() in body.lower() or (len(value) == 4 and re.search(
            rf"(?i)\b0x{value[2:]}\b", body
        ))
    raise ValueError(f"invalid test expectation {kind}={value!r}")


def test_link(test, passed):
    if not isinstance(test, dict) or not test.keys() & {"rule", "id", "scalar", "bytes"}:
        raise ValueError("each gate test needs a rule, configuration ID, scalar or byte expectation")
    reference = text(test["test"])
    path, _, name = reference.partition("::")
    source = ROOT / path
    if (not path or Path(path).is_absolute() or not source.is_file()
            or source.resolve() != source or not source.is_relative_to(ROOT)):
        raise ValueError(f"test file must be a repository-relative path: {path}")
    if source.suffix == ".rs" and Path(path).parts[:2] in {
        ("bounded-unicode", "src"), ("bounded-unicode", "tests"),
        ("text-policy", "src"), ("text-policy", "tests"),
    } and re.fullmatch(r"[a-zA-Z_]\w*", name):
        identity, body = rust_test(source, name)
    elif source.parent == ROOT / "scripts" and source.match("test-*.py") and re.fullmatch(r"\w+\.test_\w+", name):
        identity, body = python_test(source, name)
    else:
        raise ValueError(f"test must name a workspace Rust function or a Python unittest method: {reference}")
    if passed is not None and identity not in passed:
        raise ValueError(f"test did not run and pass in the gate: {reference}")
    for kind, value in test.items():
        if kind != "test" and not has_expectation(kind, value, body):
            corpus = EXPECTATION_EXCEPTIONS.get((reference, kind, value))
            if corpus is None or corpus not in body:
                raise ValueError(f"{reference} body does not contain {kind}={value!r}")
    label = name.replace("_", "_<wbr>")
    return f"[{label} in {source.name}](../{path})"


def incident_link(incident, allowed):
    if set(incident) - {"label", "url", "limitation"}:
        raise ValueError(f"unknown citation field: {incident}")
    url = text(incident["url"])
    if url not in allowed:
        raise ValueError(f"URL absent from verified-sources.md: {url}")
    citation = f"[{text(incident['label'])}](<{url}>)"
    if allowed[url] == "partly" or "limitation" in incident:
        citation += f" ({text(incident.get('limitation'))})"
    return citation


def decode_cli_bytes(value, field):
    if not isinstance(value, str) or any(
        char in "\u2028\u2029" or unicodedata.category(char) in {"Cc", "Cf", "Cs"}
        for char in value
    ):
        raise ValueError(f"CLI check {field} must be a string without raw controls: {value!r}")
    out = bytearray()
    at = 0
    while at < len(value):
        if value[at] != "\\":
            out.extend(value[at].encode("utf-8"))
            at += 1
            continue
        match = CLI_ESCAPE.match(value, at)
        if match is None:
            raise ValueError(f"unsupported escape in CLI check {field}: {value[at:]!r}")
        if match[1] is not None:
            code = int(match[1], 16)
            if code > 0x10FFFF or 0xD800 <= code <= 0xDFFF:
                raise ValueError(f"invalid Unicode scalar in CLI check {field}: {match[0]}")
            out.extend(chr(code).encode("utf-8"))
        elif match[2] is not None:
            out.append(int(match[2], 16))
        else:
            out.extend({"n": b"\n", "r": b"\r", "t": b"\t", "\\": b"\\"}[match[3]])
        at = match.end()
    return bytes(out)


def validate_cli_check(check):
    if not isinstance(check, dict) or not {"args", "input", "outcome"} <= check.keys():
        raise ValueError("CLI check requires args, input and outcome")
    if extra := check.keys() - CLI_CHECK_KEYS:
        raise ValueError(f"unknown CLI check field(s): {sorted(extra)}")
    args = check["args"]
    if not isinstance(args, list) or not all(isinstance(arg, str) and arg for arg in args):
        raise ValueError("CLI check args must be a list of nonempty strings")
    for arg in args:
        text(arg)
    outcome = text(check["outcome"])
    if outcome not in CLI_CHECK_OUTCOMES:
        raise ValueError(f"unknown CLI check outcome: {outcome!r}")
    payload = decode_cli_bytes(check["input"], "input")
    accepted = decode_cli_bytes(check["accepted"], "accepted") if "accepted" in check else None
    if accepted is not None and outcome != "pass":
        raise ValueError("CLI check accepted requires outcome = 'pass'")
    rule = text(check["rule"]) if "rule" in check else None
    if rule is not None and outcome != "refuse":
        raise ValueError("CLI check rule requires outcome = 'refuse'")
    repaired_by = text(check["repaired_by"]) if "repaired_by" in check else None
    if repaired_by is not None and outcome != "pass":
        raise ValueError("CLI check repaired_by requires outcome = 'pass'")
    return args, payload, outcome, rule, repaired_by, accepted


def default_text_inspect():
    """The debug build the gate makes before it runs this script, if it exists."""
    candidate = ROOT / "target/debug/text-inspect"
    return candidate if candidate.is_file() and os.access(candidate, os.X_OK) else None


def verify_cli_checks(catalogue, binary):
    for row in catalogue["classes"]:
        checks = row.get("checks", [])
        if not checks:
            continue
        family, name = text(row["family"]), text(row["class"])
        for index, check in enumerate(checks, 1):
            args, payload, outcome, rule, repaired_by, accepted = validate_cli_check(check)
            where = f"{family} / {name} CLI check #{index} ({' '.join(args)})"
            proc = subprocess.run(
                [str(binary), "--format", "json", *args, "-"],
                input=payload,
                capture_output=True,
                check=False,
            )
            try:
                report = json.loads(proc.stdout.decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError) as error:
                raise ValueError(f"{where}: invalid JSON output (exit {proc.returncode}): {error}") from error
            if report.get("outcome") != outcome or report.get("exit") != proc.returncode:
                raise ValueError(
                    f"{where}: expected outcome={outcome!r}, got outcome={report.get('outcome')!r} "
                    f"(exit {proc.returncode}, report exit {report.get('exit')!r})"
                )
            if rule is not None:
                subjects = [entry.get("subject", {}) for entry in report.get("refusal", {}).get("counts", [])]
                matched = any(
                    (subject.get("kind") == "repertoire" if rule == "repertoire"
                     else subject.get("kind") == "rule" and subject.get("rule") == rule)
                    for subject in subjects
                )
                if not matched:
                    raise ValueError(f"{where}: refusal counts missing {rule!r}: {subjects!r}")
            if repaired_by is not None:
                repairs = [entry.get("rule") for entry in report.get("accepted", {}).get("repairs", [])]
                if repaired_by not in repairs:
                    raise ValueError(f"{where}: accepted repairs missing {repaired_by!r}: {repairs!r}")
            if accepted is not None:
                write_proc = subprocess.run(
                    [str(binary), "--write", "--quiet", *args, "-"],
                    input=payload,
                    capture_output=True,
                    check=False,
                )
                if write_proc.returncode != 0 or write_proc.stdout != accepted:
                    raise ValueError(
                        f"{where}: expected accepted={accepted!r}, got exit {write_proc.returncode} "
                        f"stdout={write_proc.stdout!r}"
                    )


def render_row(row, allowed, passed):
    if not FIELDS <= row.keys() or row.keys() - FIELDS - {"reproducer", "tests", "checks"}:
        raise ValueError("unexpected class fields")
    status = text(row["status"])
    if status not in STATUSES:
        raise ValueError(f"unknown handling status: {status}")
    references = row.get("tests", [])
    checks = row.get("checks", [])
    if not isinstance(references, list) or not isinstance(row["incidents"], list) or not isinstance(checks, list):
        raise ValueError("tests, incidents and checks must be arrays")
    for check in checks:
        validate_cli_check(check)
    if (status == "gate-tested") != bool(references):
        raise ValueError("gate-tested rows require tests; other rows cite evidence in reproducer")
    reproducer = text(row["reproducer"]) if "reproducer" in row else ""
    if status == "evidence-only":
        link = EVIDENCE_LINK.fullmatch(reproducer)
        source = ROOT / link[1] if link else None
        if source is None or source.resolve() != source or not source.is_file():
            raise ValueError("evidence-only rows require a reproducer link to recorded repository evidence")
    example = text(row["example"])
    if TICK in example:
        raise ValueError("escape backticks in examples as U+0060")
    description = f"{text(row['description'])} Example: {TICK}{example}{TICK}"
    consequence = text(row["consequence"])
    for incident in row["incidents"]:
        consequence += " " + incident_link(incident, allowed)
    handling = CODE_SPAN_OR_POLICY_ID.sub(
        lambda match: match[0] if match[0].startswith(TICK) else f"{TICK}{match[0]}{TICK}",
        text(row["handling"]),
    )
    links = list(dict.fromkeys(test_link(ref, passed) for ref in references))
    if reproducer:
        links.append(reproducer)
    # A table would give each of these prose cells a narrow strip, so each class is a heading and a list.
    tests = f"**Reproducer.** {status.capitalize()}"
    if len(links) == 1:
        tests += f": {links[0]}"
    else:
        tests += "".join(f"\n  - {link}" for link in links)
    return "\n".join([
        f"### {text(row['class'])}",
        "",
        description,
        "",
        f"- **Consequence.** {consequence}",
        f"- **Configuration.** {handling}",
        f"- {tests}",
        f"- **Limits.** {text(row['gaps'])}",
    ])


def render(catalogue, allowed, passed):
    candidates = catalogue["candidates"]
    tables = {}
    seen = set()
    for row in catalogue["classes"]:
        family, name = text(row["family"]), text(row["class"])
        if family not in candidates or name in seen:
            raise ValueError(f"unknown family or duplicate class: {family} / {name}")
        seen.add(name)
        try:
            tables.setdefault(family, []).append(render_row(row, allowed, passed))
        except (ValueError, KeyError) as error:
            raise ValueError(f"{family} / {name}: {error}") from error

    if tables.keys() != candidates.keys():
        raise ValueError("each family with comparison candidates needs at least one class")
    sections = [
        "<!-- Generated from comparisons/classes.toml by scripts/check-catalogue.py. -->",
        "# Text integrity failure classes",
        "Choose a configuration for your field and renderer, then use the failure classes to find "
        "the failure you need to prevent or reproduce. [What terminal paste must guarantee](../paste/docs/model.md)",
        "## Choose a configuration",
        "1. Use `prose` for multiline body text, `label` for compact single-line labels and display names, "
        "and `source` for literal source code and configuration files.\n"
        "2. Choose a repertoire. A policy allows any writing system unless it selects writing-system packs "
        "(`PackSet`, such as `latin-text`, which includes the Hawaiian ʻokina). "
        "Use a separate identifier policy, such as the UTS #39 identifier profile, for account identifiers, and inspect legal name records "
        "without repairs to preserve their exact spelling.\n"
        "3. Match the renderer. Use plain `prose` for multiline text shown as plain text, where LF makes a "
        "line break and interior spacing is visible, and permit `line-end-whitespace` for CommonMark bodies. "
        "`label` assumes trimmed edges and one visible space between words; for a required name, add a "
        "minimum of one grapheme.\n"
        "4. When the receiving platform counts length its own way, set limits in its `Unit` "
        "(`bytes`, `scalars`, `utf16`, or `graphemes`) and check the accepted text before anything shortens it. "
        "[Adapter guidance](../text-policy/docs/destinations.md) · "
        "[Destination results](../destinations/README.md)\n"
        "5. Set input, output and storage caps with `Options`.",
        "[Field profiles and rules](../text-policy/docs/policies.md) · "
        "[Caps](../text-policy/docs/inspector.md#caps) · "
        "[Adapter guidance](../text-policy/docs/destinations.md)",
        "A **gate-tested** configuration has a regression test in the repository gate. "
        "**Evidence-only** points to recorded trials or fixtures. **Unsupported** marks an open handling gap. "
        "The checker guards against rot by confirming that each cited test exists and mentions the rules "
        "and examples specified in its citation, while review checks whether the test supports the claim.",
        "NFC (Unicode Normalization Form C) gives canonically equivalent spellings one form. "
        "NFKC (Form KC) also folds forms such as full-width letters. A grapheme is a text unit such as a letter "
        "with its combining marks.",
    ]
    for family, rows in tables.items():
        sections.extend([
            f"## {family}",
            f"Comparison candidates include {text(candidates[family])}",
            *rows,
        ])
    sections.extend(["## Gaps", "\n".join(f"- {text(gap)}" for gap in catalogue["gaps"])])
    return "\n\n".join(sections) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=f"Regenerate with {COMMAND} --write.")
    parser.add_argument("--write", action="store_true", help="regenerate the Markdown")
    parser.add_argument("--test-results", type=Path, help="verify passing Rust and Python tests from the gate")
    parser.add_argument("--text-inspect", type=Path, help="run CLI claim checks with this text-inspect binary")
    args = parser.parse_args()
    try:
        passed = None
        if args.test_results:
            passed = passing_tests(args.test_results.read_text(encoding="utf-8"))
        if args.text_inspect is not None:
            binary = args.text_inspect
            if not binary.is_file() or not os.access(binary, os.X_OK):
                raise ValueError(f"--text-inspect is not an executable file: {binary}")
        else:
            binary = default_text_inspect()
            if args.test_results and binary is None:
                raise ValueError("no text-inspect binary found in target/debug")
        with CATALOGUE.open("rb") as file:
            catalogue = tomllib.load(file)
        if binary is not None:
            verify_cli_checks(catalogue, binary)
        rendered = render(catalogue, approvals(), passed).encode()
        if args.write:
            PAGE.write_bytes(rendered)
            return
        current = PAGE.read_bytes() if PAGE.is_file() else b""
        if current == rendered:
            return
        sys.stderr.writelines(unified_diff(
            current.decode().splitlines(keepends=True),
            rendered.decode().splitlines(keepends=True),
            fromfile=str(PAGE.relative_to(ROOT)),
            tofile="generated",
        ))
        sys.exit(f"Review the differences, then regenerate with {COMMAND} --write.")
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f"check-catalogue: {error}")


if __name__ == "__main__":
    main()
