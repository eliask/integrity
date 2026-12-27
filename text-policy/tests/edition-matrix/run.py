"""Check two release promises with a second edition installed beside, instead of or half beside
edition 1: a pinned `tp1:` string written through any binding loads with the same meaning in
every binding, and installing, combining or half installing editions never changes what a pinned
string means. The gate runs this in --full:

  uv run --offline --no-project python -I text-policy/tests/edition-matrix/run.py

The second edition is the test-only fixture that fixture.py derives from edition 1 by a declared
delta. This script builds the installations of cases.json from the same sources:

  r1        edition 1 only: the shipped build, in the gate's own target directory
  fixture   the fixture edition only
  combined  both
  half      edition 1, plus the fixture's Unicode tables without text-policy's: what a half-landed
            edition or the two crates at different versions build. Nothing may reach those tables.
  mismatch  text-policy's fixture tables from another manifest: must fail to compile
  definitions  both editions, without the greek-text@1 pack and the emoji data some rules
            need: a missing definition under an installed edition (command-line tool only, since
            the C library always has every definition)

and checks, printing one line per check and then every failure:

- Producers: the Rust, C11, Python and JavaScript agents build each policy of cases.json under
  each edition with their own constructors. Every producer in every installation with the
  edition writes the same pinned string; every one without it refuses with "unsupported". Each
  lists the installed editions with their manifest digests.
- Consumers: every agent loads every pinned string any producer wrote (the 16 directed pairs in
  each installation) and admits and inspects every input. It must read back the same pinned
  string, and in each installation the four bindings give the same records after their own
  coordinates are converted to UTF-8 bytes.
- Installations: a pinned string whose edition is installed gives a record; any other is refused
  with the error kind cases.json gives, over the edition ID. Each binding's edition-1 replies
  are byte-identical in r1, combined and half, and its fixture replies in fixture and combined.
- Witnesses: the fixture changes the facts of exactly the witness scalars, over all 1,114,112
  code points; it changes exactly the (policy, input) admissions and the input inspections that
  cases.json lists, each as described there; and every other result stays the same.
- Command-line tool: short policies and builder flags expand under the edition cases.json gives;
  its policy reports, inspections, explanations, measures, terminal checks and anatomies are
  byte-identical across installations as above; it refuses an unavailable edition over the
  edition ID and, separately, a definition the build leaves out over that definition's ID.
- Extension: it inspects only under its configured edition whenever the engine installs it, and
  then shows exactly what it shows with edition 1 alone; an engine without that edition stops it.
- Debugger: it lists the installed editions, starts an unlinked page on the newest, loads a link
  pinned to either edition, checks text and shows each character under that edition, keeps the
  edition when the reader edits a rule and in the page link that edit produces, and refuses a
  link to an edition it lacks without checking the text under another.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
WORK = ROOT / "target/edition-matrix"
FIXTURE = WORK / "fixture"
BINDINGS = ("rust", "c", "python", "js")
POLICY_FEATURES = "anatomy,scalar-names,emoji-data,ivd-data,pack-arabic-script,pack-latin-text,pack-greek-text,pack-cyrillic-text,pack-east-asian-text"
# What each installation compiles: its target directory, its cfg flag and whether it keeps the
# crates' default features, which install edition 1.
BUILDS = {
    "r1": (ROOT / "target", None, True),
    "fixture": (WORK / "build/fixture", "edition_fixture", False),
    "combined": (WORK / "build/combined", "edition_fixture", True),
    "half": (WORK / "build/half", "edition_fixture_unicode_only", True),
}
failures: list[str] = []


def check(ok: bool, what: str, detail: object = "") -> bool:
    if not ok:
        failures.append(f"{what}: {detail}" if detail != "" else what)
    return ok


def report(name: str, before: int, summary: str) -> None:
    print(f"{'ok' if len(failures) == before else 'FAILED'} {name}: {summary}", flush=True)


def unique_keys(pairs):
    keys = [key for key, _ in pairs]
    if len(keys) != len(set(keys)):
        raise SystemExit(f"repeated JSON key among {keys}")
    return dict(pairs)


def parse(text: str):
    return json.loads(text, object_pairs_hook=unique_keys)


def witnesses_in(cases: dict, text: str) -> list[str]:
    return [name for name, witness in cases["witnesses"].items() if witness in text]


def load_cases() -> dict:
    cases = parse((HERE / "cases.json").read_text(encoding="utf-8"))
    editions = cases["editions"]
    for name, spec in cases["installations"].items():
        installed = spec["installed"]
        if (
            name not in BUILDS
            or len(installed) != len(set(installed))
            or not set(installed) <= set(editions)
            or set(spec["unavailable"]) != set(editions) - set(installed)
            or spec["unpinned"] not in installed
        ):
            raise SystemExit(f"cases.json: installation {name} must name known editions, each once")
    for name, text in cases["inputs"].items():
        if not isinstance(text, str):
            raise SystemExit(f"cases.json: input {name} must be a string")
    for key, change in cases["changes"].items():
        spec, _, text = key.partition(" ")
        if spec not in cases["specs"] or text not in cases["inputs"] or set(change) != set(editions):
            raise SystemExit(f"cases.json: change {key!r} needs a spec, an input and both summaries")
        if not witnesses_in(cases, cases["inputs"][text]):
            raise SystemExit(f"cases.json: change {key!r} is on an input without a witness")
    for text, change in cases["inspection_changes"].items():
        if text not in cases["inputs"] or not isinstance(change, list):
            raise SystemExit(f"cases.json: inspection change {text!r} needs an input and a list")
    return cases


def run(cmd, env=None, stdin: bytes | None = None, check_status: bool = True) -> subprocess.CompletedProcess:
    result = subprocess.run(cmd, input=stdin, capture_output=True, env=env, cwd=ROOT)
    if check_status and result.returncode != 0:
        sys.stderr.write(result.stderr.decode("utf-8", "replace"))
        raise SystemExit(f"{' '.join(map(str, cmd))} failed with status {result.returncode}")
    return result


def said(result: subprocess.CompletedProcess) -> str:
    """What text-inspect said about an error: its standard error, or under a JSON format the message
    of the error document on standard output."""
    try:
        document = json.loads(result.stdout)
    except ValueError:
        document = None
    if isinstance(document, dict) and document.get("outcome") == "error":
        return document["error"]["message"]
    return result.stderr.decode()


def cargo_env(target: Path, cfg: str | None, fixture: Path = FIXTURE) -> dict[str, str]:
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), EDITION_FIXTURE_DIR=str(fixture))
    env.setdefault("CARGO_HOME", str(ROOT / "target/gate/cargo"))
    env.setdefault("CARGO_NET_OFFLINE", "true")
    for name in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"):
        env.pop(name, None)
    if cfg:
        env["RUSTFLAGS"] = f"--cfg {cfg}"
    if target != ROOT / "target":
        # The matrix's own builds keep no debug information or incremental state, which changes
        # their size and build time but not what they compute.
        env.update(CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_RELEASE_DEBUG="0")
    return env


def build(name: str) -> dict[str, Path]:
    target, cfg, defaults = BUILDS[name]
    env = cargo_env(target, cfg)
    debugger_features = [] if defaults else ["--no-default-features", "--features", "scalar-names"]
    ffi_features = [] if defaults else ["--no-default-features", "--features", "experimental,describe,scalar-names"]
    policy_features = [] if defaults else ["--no-default-features", "--features", POLICY_FEATURES]
    cargo = ["cargo", "build", "--locked", "--offline"]
    run([*cargo, "-p", "text-policy-ffi", *ffi_features], env)
    run([*cargo, "-p", "text-policy", "--bin", "text-inspect", "--example", "edition_matrix_agent", *policy_features], env)
    # Reuse r1's already-built FFI WASM when present; build debugger and non-r1 WASM with dev
    # non-LTO (much faster than release LTO with identical semantics). Do not reuse gate.sh's
    # wasm-size debugger build because it disables `scalar-names`.
    if name == "r1":
        ffi_wasm = target / "wasm32-unknown-unknown/release/text_policy_ffi.wasm"
        if not ffi_wasm.is_file():
            run([*cargo, "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown", "--release", *ffi_features], env)
        debugger_wasm = target / "wasm32-unknown-unknown/debug/text_policy_debugger.wasm"
        run([*cargo, "-p", "text-policy-debugger", "--target", "wasm32-unknown-unknown", *debugger_features], env)
    else:
        ffi_wasm = target / "wasm32-unknown-unknown/debug/text_policy_ffi.wasm"
        debugger_wasm = target / "wasm32-unknown-unknown/debug/text_policy_debugger.wasm"
        run([*cargo, "-p", "text-policy-ffi", "--target", "wasm32-unknown-unknown", *ffi_features], env)
        run([*cargo, "-p", "text-policy-debugger", "--target", "wasm32-unknown-unknown", *debugger_features], env)
    out = WORK / name
    out.mkdir(parents=True, exist_ok=True)
    library = target / "debug/libtext_policy_ffi.so"
    if (target / "debug/libtext_policy_ffi.dylib").is_file():
        library = target / "debug/libtext_policy_ffi.dylib"
    run([
        "gcc", "-std=c11", "-Wall", "-Wextra", "-Werror", f"-I{ROOT / 'text-policy-ffi/include'}",
        str(HERE / "agent.c"), str(library), f"-Wl,-rpath,{library.parent}", "-o", str(out / "agent-c"),
    ])
    site = out / "site"
    # The matrix checks what each binding makes of editions, which the SIMD builds do not touch (they
    # change only the span classifier, and client-agreement and compare_surfaces compare them), so
    # the site's SIMD slot holds the same module and debugger.mjs loads the baseline.
    run(["uv", "run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py",
         "--out", str(site), "--wasm", str(debugger_wasm), "--simd-wasm", str(debugger_wasm)])
    return {
        "library": library,
        "cli": target / "debug/text-inspect",
        "rust": target / "debug/examples/edition_matrix_agent",
        "c": out / "agent-c",
        "wasm": ffi_wasm,
        "site": site,
    }


def ask(artifacts: dict[str, Path], binding: str, requests: list[str]) -> list[str]:
    env = dict(os.environ, TEXT_POLICY_LIB=str(artifacts["library"]))
    cmd = {
        "rust": [str(artifacts["rust"])],
        "c": [str(artifacts["c"])],
        "python": ["uv", "run", "--offline", "--no-project", "python", "-I", str(HERE / "agent.py")],
        "js": ["node", str(HERE / "agent.mjs"), str(artifacts["wasm"])],
    }[binding]
    stdin = "".join(f"{request}\n" for request in requests).encode("utf-8")
    lines = run(cmd, env, stdin).stdout.decode("utf-8").splitlines()
    if len(lines) != len(requests):
        raise SystemExit(f"the {binding} agent answered {len(lines)} of {len(requests)} requests")
    return lines


def build_request(spec: dict, edition: str) -> str:
    return "\t".join(["build", edition, spec["preset"], spec["repertoire"], spec["actions"], spec["limits"], spec["bom"]])


def edition_of(pin: str) -> str:
    return pin.split(":")[1]


def digest_of(path: Path) -> str:
    found = re.findall(r'EDITION_DIGEST: &str =\s*"([0-9a-f]{64})"', path.read_text(encoding="utf-8"))
    if len(found) != 1:
        raise SystemExit(f"{path} gives no single edition digest")
    return found[0]


def to_bytes(text: str, offset: int, unit: str) -> int:
    """The UTF-8 byte offset of `offset` code points or UTF-16 units into `text`."""
    if unit == "code_points":
        if not 0 <= offset <= len(text):
            raise ValueError(f"code point offset {offset} is outside a text of {len(text)}")
        return len(text[:offset].encode("utf-8"))
    units = 0
    for at, char in enumerate(text):
        if units == offset:
            return len(text[:at].encode("utf-8"))
        units += 2 if ord(char) > 0xFFFF else 1
    if units == offset:
        return len(text.encode("utf-8"))
    raise ValueError(f"UTF-16 offset {offset} splits a character or is outside the text")


def normalize(binding: str, line: str) -> dict:
    """A binding's reply with its own coordinates converted to the C library's: repair
    `surviving` ranges in UTF-8 bytes of the accepted text, and a refusal's missing diagnostic
    as null."""
    reply = parse(line)
    record = reply.get("record")
    if record is None:
        return reply
    if "violations" in record:
        record.setdefault("diagnostic", None)
    unit = {"python": "code_points", "js": "utf16_units"}.get(binding)
    if unit and "repairs" in record:
        accepted = bytes.fromhex(reply["accepted"]).decode("utf-8")
        for repair in record["repairs"]:
            if repair["surviving"] is not None:
                repair["surviving"] = [to_bytes(accepted, offset, unit) for offset in repair["surviving"]]
    return reply


def first_difference(a, b, at: str = "") -> str:
    """The path of the first place where two JSON values differ, with both values there."""
    if isinstance(a, dict) and isinstance(b, dict):
        for key in sorted(set(a) | set(b)):
            if a.get(key, "<missing>") != b.get(key, "<missing>"):
                return first_difference(a.get(key, "<missing>"), b.get(key, "<missing>"), f"{at}/{key}")
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for index, (x, y) in enumerate(zip(a, b)):
            if x != y:
                return first_difference(x, y, f"{at}/{index}")
    return f"{at or '/'}: {json.dumps(a, ensure_ascii=True)[:200]} vs {json.dumps(b, ensure_ascii=True)[:200]}"


def location(loc: dict) -> str:
    if loc["kind"] == "whole_field":
        return "field"
    if loc["kind"] == "disjoint":
        return "+".join(f"{start}..{end}" for start, end in loc["spans"])
    start, end = loc["span"]
    return f"{'~' if loc['kind'] == 'covering' else ''}{start}..{end}"


def summary(record: dict) -> str:
    """The outcome, then each repair (rule and source) or each violation: its subject, location
    in input bytes, and for a one-character match the character's name and classes."""
    if "repairs" in record:
        return "; ".join(["pass", *(f"{repair['rule']} {location(repair['source'])}" for repair in record["repairs"])])
    at = record["at"]
    parts = [f"refuse at {at['stage']}{' ' + at['rule'] if 'rule' in at else ''}"]
    for violation in record["violations"]["items"]:
        reason = violation["reason"]
        part = f"{reason.get('rule') or reason['kind']} {location(violation['location'])}"
        match = reason.get("match") or {}
        if "scalar" in match:
            part += f" {match['name']}" + (f" [{','.join(match['classes'])}]" if "classes" in match else "")
        parts.append(part)
    return "; ".join(parts)


def inspection_changes(real: dict, fixture: dict) -> list[str]:
    """How the fixture's inspection of a text differs from edition 1's: each feature count and
    each scalar's facts; "other detail" when only kept occurrences or characters differ."""
    out = []
    counts = [{feature["feature"]: feature["count"] for feature in record["features"]} for record in (real, fixture)]
    for feature in sorted(set(counts[0]) | set(counts[1])):
        before, after = counts[0].get(feature, 0), counts[1].get(feature, 0)
        if before != after:
            out.append(f"{feature} {before}->{after}")

    def facts(record):
        scripts = ["+".join(script["code"] for script in entry["scripts"]) for entry in record["scripts"]]
        return {
            item["scalar"]: f"{item['category']}{' White_Space' if item['white_space'] else ''} "
            f"{scripts[item['script_set']] if item['script_set'] is not None else '-'}"
            for item in record["scalars"]["items"]
        }

    before, after = facts(real), facts(fixture)
    for scalar in sorted(set(before) | set(after)):
        if before.get(scalar) != after.get(scalar):
            out.append(f"U+{scalar:04X} {before.get(scalar)} -> {after.get(scalar)}")
    return out or (["other detail"] if real != fixture else [])


def check_producers(cases, replies) -> dict[tuple[str, str], list[str]]:
    before = len(failures)
    editions = cases["editions"]
    digests = {
        editions["real"]: digest_of(ROOT / "bounded-unicode/src/generated_properties.rs"),
        editions["fixture"]: digest_of(FIXTURE / "bounded-unicode/generated_properties.rs"),
    }
    writers: dict[tuple[str, str], dict[str, list[str]]] = {}
    for name, spec in cases["installations"].items():
        installed = [editions[key] for key in spec["installed"]]
        expected = [{"digest": digests[edition], "id": edition} for edition in installed]
        for binding in BINDINGS:
            lines = replies[name][binding]
            listed = parse(lines[0]).get("editions")
            check(listed == expected, f"{name}/{binding} lists the installed editions and their digests", listed)
            at = 1
            for spec_name in cases["specs"]:
                for key, edition in editions.items():
                    reply = parse(lines[at])
                    at += 1
                    where = f"{name}/{binding} builds {spec_name} under {key}"
                    if edition not in installed:
                        check(reply == {"error": {"status": "unsupported"}}, f"{where}: refused", reply)
                    elif check("pin" in reply and edition_of(reply["pin"]) == edition, f"{where}, naming its edition", reply):
                        writers.setdefault((spec_name, key), {}).setdefault(reply["pin"], []).append(f"{name}/{binding}")
    for (spec_name, key), written in sorted(writers.items()):
        check(len(written) == 1, f"every producer writes one pinned string for {spec_name} under {key}",
              {pin: producers for pin, producers in written.items()})
    report("producers", before, f"{len(BINDINGS)} bindings x {len(cases['installations'])} installations build "
           f"{len(cases['specs'])} policies under each installed edition; {len(writers)} policies, one pinned string each")
    return {key: sorted(written) for key, written in writers.items()}


def consumer_requests(cases, pins) -> list[str]:
    requests = []
    for pin in sorted({pin for written in pins.values() for pin in written}):
        for text in cases["inputs"].values():
            requests.append(f"admit\t{pin}\t{text.encode('utf-8').hex()}")
    for edition in cases["editions"].values():
        for text in cases["inputs"].values():
            requests.append(f"inspect\t{edition}\t{text.encode('utf-8').hex()}")
    return requests


def request_edition(request: str) -> str:
    kind, subject = request.split("\t")[:2]
    return edition_of(subject) if kind == "admit" else subject


def check_consumers(cases, requests, replies) -> None:
    before = len(failures)
    editions = cases["editions"]
    pins = {request.split("\t")[1] for request in requests if request.startswith("admit")}
    for name, spec in cases["installations"].items():
        installed = {editions[key] for key in spec["installed"]}
        unavailable = {editions[key]: kind for key, kind in spec["unavailable"].items()}
        normalized = {binding: [normalize(binding, line) for line in replies[name][binding]] for binding in BINDINGS}
        disagreements = 0
        for at, request in enumerate(requests):
            first = normalized["c"][at]
            for binding in BINDINGS:
                if normalized[binding][at] != first:
                    disagreements += 1
                    check(False, f"{name}: {binding} and c agree on {request[:110]}",
                          first_difference(normalized[binding][at], first))
            kind, subject = request.split("\t")[:2]
            edition = request_edition(request)
            if edition in installed:
                check("record" in first, f"{name}: {request[:110]} gives a record", first)
                if kind == "admit":
                    check(first.get("policy") == subject, f"{name}: {request[:110]} reads back its pinned string",
                          first.get("policy"))
            elif kind == "admit":
                expected = {"error": {"kind": unavailable.get(edition), "span": [4, 4 + len(edition)], "stage": "parse"}}
                check(first == expected, f"{name}: {request[:110]} is refused over its edition", first)
            else:
                check(first == {"error": {"status": "unsupported"}}, f"{name}: {request[:110]} is refused", first)
        kept = sum(1 for reply in normalized["c"] if (reply.get("record") or {}).get("diagnostic"))
        check(name not in ("r1", "combined") or kept > 0, f"{name}: some refusals keep their refused text", kept)
        print(f"  {name}: 4 consumers x {len(pins)} pinned strings (every producer's) x {len(cases['inputs'])} inputs, "
              f"and {len(requests) - len(pins) * len(cases['inputs'])} inspections: {disagreements} disagreements", flush=True)
    report("consumers", before, "every binding reads back every producer's pinned strings and gives the same records")

    before = len(failures)
    pairs = (("real", "r1", ("combined", "half")), ("fixture", "fixture", ("combined",)))
    compared = 0
    for key, reference, others in pairs:
        for at, request in enumerate(requests):
            if request_edition(request) != editions[key]:
                continue
            for binding in BINDINGS:
                for other in others:
                    compared += 1
                    mine, theirs = replies[other][binding][at], replies[reference][binding][at]
                    check(mine == theirs, f"{other}/{binding} answers {request[:100]} as {reference} does",
                          first_difference(parse(mine), parse(theirs)) if mine != theirs else "")
    report("installations", before, f"{compared} replies under an installed edition are byte-identical to the "
           "single-edition build's, explanations and kept detail included")


def check_witnesses(cases, pins, requests, replies, installs) -> None:
    before = len(failures)
    editions = cases["editions"]
    expected = sorted(ord(text) for text in cases["witnesses"].values() if len(text) == 1)
    sweep = parse(ask(installs["combined"], "rust", [f"scalars\t{editions['real']}\t{editions['fixture']}"])[0])
    check(sweep.get("scalars") == expected, "the fixture changes the facts of exactly the witness scalars",
          sweep.get("scalars"))
    lines = dict(zip(requests, (normalize("c", line) for line in replies["combined"]["c"])))
    changed = set()
    for spec_name in cases["specs"]:
        for input_name, text in cases["inputs"].items():
            data = text.encode("utf-8").hex()
            real, fixture = (lines[f"admit\t{pins[(spec_name, key)][0]}\t{data}"].get("record") for key in ("real", "fixture"))
            key = f"{spec_name} {input_name}"
            if not check(real is not None and fixture is not None, f"{key} gives records under both editions"):
                continue
            declared = cases["changes"].get(key)
            if real != fixture:
                changed.add(key)
                got = {"real": summary(real), "fixture": summary(fixture)}
                check(got["real"] != got["fixture"] and declared == got, f"the fixture changes {key} as cases.json says", got)
            else:
                check(declared is None, f"the fixture changes {key}", f"both editions: {summary(real)}")
    inspected = 0
    for input_name, text in cases["inputs"].items():
        data = text.encode("utf-8").hex()
        real, fixture = (lines[f"inspect\t{editions[key]}\t{data}"].get("record") for key in ("real", "fixture"))
        if not check(real is not None and fixture is not None, f"{input_name} is inspected under both editions"):
            continue
        got = inspection_changes(real, fixture)
        inspected += bool(got)
        check(got == cases["inspection_changes"].get(input_name, []),
              f"the fixture changes the inspection of {input_name} as cases.json says", got)
        check(bool(got) == bool(witnesses_in(cases, text)),
              f"the inspection of {input_name} changes exactly when it holds a witness", witnesses_in(cases, text))
    report("witnesses", before, f"the fixture changes the facts of {len(expected)} scalars, {len(changed)} of "
           f"{len(cases['specs']) * len(cases['inputs'])} admissions and {inspected} of {len(cases['inputs'])} inspections, "
           f"all through its witnesses ({', '.join(cases['witnesses'])})")


def check_cli(cases, pins, installs) -> None:
    before = len(failures)
    editions = cases["editions"]
    inputs = WORK / "inputs"
    inputs.mkdir(parents=True, exist_ok=True)
    for name, text in cases["inputs"].items():
        (inputs / f"{name}.txt").write_bytes(text.encode("utf-8"))

    def path(input_name: str) -> str:
        return f"target/edition-matrix/inputs/{input_name}.txt"

    all_pins = sorted({pin for written in pins.values() for pin in written})
    # Each report: its edition, whether the edition comes from a pinned string, and the arguments.
    reports = []
    for pin in all_pins:
        for input_name in cases["inputs"]:
            for args in (["--policy-string", pin, "--detail"], ["--policy-string", pin, "--detail", "--format=json"],
                         ["explain", "--policy-string", pin]):
                reports.append((edition_of(pin), True, (*args, path(input_name))))
    for edition in editions.values():
        for input_name in cases["inputs"]:
            for args in (["--edition", edition, "--detail"], ["--edition", edition, "--detail", "--format=json"],
                         ["anatomy", "--edition", edition], ["measure", "--edition", edition],
                         ["target", "terminal-output", "--edition", edition],
                         ["target", "terminal-paste", "--edition", edition]):
                reports.append((edition, False, (*args, path(input_name))))
    outputs: dict[str, dict[tuple, tuple]] = {}
    for name, spec in cases["installations"].items():
        cli = str(installs[name]["cli"])
        expected = editions[spec["unpinned"]]
        for selector in (["--policy-string", "prose@1:any"], ["--policy", "label@1"]):
            pin = run([cli, "--print-policy-string", *selector]).stdout.decode().strip()
            check(edition_of(pin) == expected, f"{name}: text-inspect {' '.join(selector)} expands under {expected}", pin)
        installed = [editions[key] for key in spec["installed"]]
        seen = outputs[name] = {}
        for edition, pinned, args in reports:
            result = run([cli, *args], check_status=False)
            seen[args] = (result.returncode, result.stdout, result.stderr)
            stderr = said(result)
            if edition in installed:
                check(result.returncode in (0, 1), f"{name}: text-inspect {' '.join(args)[:120]} runs", stderr[:200])
            elif pinned:
                # A build that has never heard of the edition says it is not installed and lists what is;
                # one that knows it but compiled it out names the disabled feature. Both quote the
                # edition and its bytes, and exit 4, the status of an edition this build lacks.
                names_it = f'"{edition}"' in stderr and f"(bytes 4..{4 + len(edition)})" in stderr
                check(result.returncode == 4 and names_it,
                      f"{name}: text-inspect refuses {' '.join(args)[:120]} over its edition", stderr[:200])
            else:
                refusal = f'edition "{edition}" is not installed in this build (installed: {", ".join(installed)})'
                check(result.returncode == 4 and refusal in stderr, f"{name}: text-inspect refuses {' '.join(args)[:120]}",
                      stderr[:200])
    compared = 0
    for key, reference, others in (("real", "r1", ("combined", "half")), ("fixture", "fixture", ("combined",))):
        for edition, _, args in reports:
            if edition != editions[key]:
                continue
            for other in others:
                compared += 1
                check(outputs[other][args] == outputs[reference][args],
                      f"{other}: text-inspect {' '.join(args)[:140]} as in {reference}")

    # A definition the build leaves out is refused over its own ID, with the edition installed.
    target = WORK / "build/definitions"
    env = cargo_env(target, "edition_fixture")
    run(["cargo", "build", "--locked", "--offline", "-p", "text-policy", "--bin", "text-inspect", "--no-default-features",
         "--features", "edition-u18,anatomy,scalar-names,pack-arabic-script,pack-latin-text,pack-cyrillic-text,pack-east-asian-text"], env)
    cli = str(target / "debug/text-inspect")
    left_out = cases["definitions_left_out"]
    refused = 0
    for (spec_name, key), written in sorted(pins.items()):
        for pin in written:
            args = ("--policy-string", pin, "--detail", "--format=json", path("ascii"))
            result = run([cli, *args], check_status=False)
            stderr = said(result)
            sections = pin.split(":")
            ids = sections[2].split("+") + (sections[3].split(",") if len(sections) == 5 else [])
            rep_parts = sections[2].split("+")
            needs_invisibles_tables = sections[2] == "any" or any("@" not in part for part in rep_parts)
            missing = [
                d for d in left_out
                if (d != "invisibles@1" or needs_invisibles_tables)
                and (d in ids or any(i.startswith(f"{d}=") for i in ids))
            ]
            if missing:
                refused += 1
                first = min(missing, key=pin.index)
                start = pin.index(first)
                check(result.returncode == 2 and f'"{first}" (bytes {start}..{start + len(first)})' in stderr,
                      f"definitions: text-inspect refuses {spec_name} under {key} over {first}, not its edition", stderr[:300])
            else:
                # The decision is the full build's, byte for byte once the advisory review note is set
                # aside: a build without a review definition, such as emoji@1, says the review did not
                # finish rather than leaving it out or inventing a finding.
                mine, full = json.loads(result.stdout), json.loads(outputs["combined"][args][1])
                note, _ = mine.pop("review_note", None), full.pop("review_note", None)
                check(mine == full, f"definitions: {spec_name} under {key} checks text as the full build does",
                      stderr[:200])
                check(note is None or set(note) == {"unfinished"},
                      f"definitions: {spec_name} under {key} says only that the review did not finish", note)
    check(0 < refused < len(pins), "definitions: some policies name a left-out definition and some do not", refused)
    report("command line", before, f"short policies expand under the newest installed edition; {compared} reports "
           "are byte-identical across installations; unavailable editions and definitions are refused over their IDs")


def check_extension(cases, installs) -> None:
    before = len(failures)
    texts = json.dumps(cases["inputs"])
    replies = {}
    for name in cases["installations"]:
        out = run(["node", str(HERE / "extension.mjs"), str(installs[name]["wasm"]), texts])
        replies[name] = parse(out.stdout.decode("utf-8"))
    real = cases["editions"]["real"]
    for name, reply in replies.items():
        check(reply["configured"] == real, f"{name}: the extension is configured with {real}", reply["configured"])
        if real in reply["editions"]:
            calls = {edition for text in reply.get("texts", {}).values() for edition in text["calls"]}
            check(calls == {real}, f"{name}: the extension inspects only under {real}", calls)
            for text_name, shown in (reply.get("texts") or {}).items():
                alone = replies["r1"].get("texts", {}).get(text_name)
                check(shown == alone, f"{name}: the extension shows {text_name} as with r1 alone",
                      first_difference(shown, alone) if shown != alone else "")
        else:
            check("texts" not in reply and real in reply.get("startError", ""),
                  f"{name}: the extension refuses to start without {real}", reply.get("startError"))
    report("extension", before, "the extension inspects only under its configured edition and shows the same results "
           "with both editions installed; without that edition it reports the missing edition and does not start")


def check_debugger(cases, pins, installs) -> None:
    before = len(failures)
    editions = cases["editions"]
    links = [pins[("label-any", "real")][0], pins[("label-any", "fixture")][0]]
    request = json.dumps({"text": cases["debugger"]["text"], "links": links, "editRule": cases["debugger"]["edit_rule"]})
    replies = {}
    for name in cases["installations"]:
        out = run(["node", str(HERE / "debugger.mjs"), str(installs[name]["site"]), request])
        replies[name] = parse(out.stdout.decode("utf-8"))
    characters = cases["debugger"]["characters"]
    for name, spec in cases["installations"].items():
        reply = replies[name]
        installed = [editions[key] for key in spec["installed"]]
        check(reply["editions"] == installed, f"{name}: the debugger lists the installed editions", reply["editions"])
        check(reply["plain"]["edition"] == editions[spec["unpinned"]], f"{name}: an unlinked page starts on the newest edition",
              reply["plain"])
        for link in links:
            edition = edition_of(link)
            key = next(k for k, v in editions.items() if v == edition)
            entry = reply["links"][link]
            loaded, edited, reopened = entry["loaded"], entry["edited"], entry["reopened"]
            where = f"{name}: the debugger with a link to {edition}"
            if edition in installed:
                check(loaded["linkError"] is None and loaded["edition"] == edition == loaded["appliedEdition"]
                      and loaded["pageLink"] == link == loaded["pinned"],
                      f"{where} applies that policy and keeps the link", {k: loaded[k] for k in ("linkError", "edition", "pageLink")})
                check(set(loaded["evaluatedPolicies"]) == {link} and edition in loaded["about"],
                      f"{where} checks text under it and names it beside the result", (loaded["evaluatedPolicies"], loaded["about"]))
                got = [[c["scalar"], c["name"], c["category"], c["scripts"]] for c in loaded["characters"]]
                check(all(item in got for item in characters[key]), f"{where} shows its characters with that edition's data", got)
                if not check(edited is not None and reopened is not None, f"{where} lets the reader edit and share it", loaded["linkError"]):
                    continue
                check(edited["edition"] == edition and edited["pinned"] not in (None, link) and edition_of(edited["pinned"]) == edition
                      and edited["pageLink"] == edited["pinned"] and set(edited["evaluatedPolicies"]) == {edited["pinned"]}
                      and edited["characters"] == loaded["characters"] and edition in edited["about"],
                      f"{where} keeps the edition, and checks text under it, when a rule changes",
                      {k: edited[k] for k in ("edition", "pinned", "evaluatedPolicies", "about")})
                check(reopened["linkError"] is None and reopened["edition"] == edition and reopened["pageLink"] == edited["pageLink"]
                      and set(reopened["evaluatedPolicies"]) == {edited["pageLink"]} and reopened["decision"] == edited["decision"],
                      f"{where} gives the same result from the page link an edit produced",
                      {k: reopened[k] for k in ("linkError", "edition", "evaluatedPolicies", "decision")})
            else:
                error = loaded["linkError"] or {}
                check(bool(error.get("message")) and loaded["edition"] != edition and not loaded["evaluatedPolicies"]
                      and edited is None,
                      f"{where} refuses it and checks nothing under another edition",
                      {k: loaded[k] for k in ("linkError", "edition", "evaluatedPolicies")})
                if spec["unavailable"][key] == "unsupported_edition":
                    check(error.get("editions") == installed, f"{where} names the editions it has", error)
    for key, reference, others in (("real", "r1", ("combined", "half")), ("fixture", "fixture", ("combined",))):
        link = pins[("label-any", key)][0]
        for other in others:
            mine, theirs = replies[other]["links"][link], replies[reference]["links"][link]
            check(mine == theirs, f"{other}: the debugger shows the {key} link as {reference} does",
                  first_difference(mine, theirs) if mine != theirs else "")
    report("debugger", before, "links to either edition load, check text under that edition, keep it through an edit "
           "and the page link it produces, and match the single-edition site; links to a missing edition are refused")


def check_mismatch() -> None:
    before = len(failures)
    env = cargo_env(WORK / "build/mismatch", "edition_fixture", FIXTURE / "mismatch")
    result = run(["cargo", "check", "--locked", "--offline", "-p", "text-policy", "--lib"], env, check_status=False)
    stderr = result.stderr.decode()
    check(result.returncode != 0 and "policy tables are for another edition manifest" in stderr,
          "tables from another manifest stop compilation", stderr[-400:])
    report("mismatch", before, "policy tables whose manifest digest differs from the Unicode tables' stop compilation")


def self_test() -> None:
    global failures
    saved = failures
    try:
        cases = load_cases()
        editions = cases["editions"]
        real = editions["real"]
        fixture = editions["fixture"]
        real_digest = digest_of(ROOT / "bounded-unicode/src/generated_properties.rs")
        pin_real = f"tp1:{real}:any:{'0' * 16}"
        pin_real_alt = f"tp1:{real}:any:{'1' * 16}"
        pin_fixture = f"tp1:{fixture}:any:{'2' * 16}"

        small_cases = {
            "editions": {"real": real, "fixture": fixture},
            "specs": {"s1": {}},
            "inputs": {"ascii": "hi"},
            "installations": {
                "r1": {"installed": ["real"], "unavailable": {"fixture": "unsupported_edition"}},
                "fixture": {"installed": ["fixture"], "unavailable": {"real": "unsupported_edition"}},
                "combined": {"installed": ["real", "fixture"], "unavailable": {}},
                "half": {"installed": ["real"], "unavailable": {"fixture": "unsupported_edition"}},
            },
        }
        # Stub producer replies: r1/c fails to refuse uninstalled fixture, and r1/js writes a conflicting pin.
        real_ed = json.dumps({"editions": [{"digest": real_digest, "id": real}]})
        fix_ed = json.dumps({"editions": [{"digest": "a" * 64, "id": fixture}]})
        both_ed = json.dumps({"editions": [{"digest": real_digest, "id": real}, {"digest": "a" * 64, "id": fixture}]})
        unavail = json.dumps({"error": {"status": "unsupported"}})
        prod_replies = {
            "r1": {
                "rust": [real_ed, json.dumps({"pin": pin_real}), unavail],
                "c": [real_ed, json.dumps({"pin": pin_real}), json.dumps({"pin": pin_fixture})],
                "python": [real_ed, json.dumps({"pin": pin_real}), unavail],
                "js": [real_ed, json.dumps({"pin": pin_real_alt}), unavail],
            },
            "fixture": {b: [fix_ed, unavail, json.dumps({"pin": pin_fixture})] for b in BINDINGS},
            "combined": {b: [both_ed, json.dumps({"pin": pin_real}), json.dumps({"pin": pin_fixture})] for b in BINDINGS},
            "half": {b: [real_ed, json.dumps({"pin": pin_real}), unavail] for b in BINDINGS},
        }
        # Only verify producer checks using a temporary fixture digest stub.
        import contextlib
        import io
        import tempfile
        from unittest import mock

        with contextlib.redirect_stdout(io.StringIO()):
            with tempfile.TemporaryDirectory() as scratch:
                fake_fix = Path(scratch) / "bounded-unicode/generated_properties.rs"
                fake_fix.parent.mkdir(parents=True)
                fake_fix.write_text(f'pub const EDITION_DIGEST: &str = "{"a" * 64}";\n', encoding="utf-8")
                failures = []
                with mock.patch.dict(globals(), {"FIXTURE": Path(scratch)}):
                    check_producers(small_cases, prod_replies)
                assert any(": refused" in f for f in failures), f"expected refusal failure, got {failures!r}"
                assert any("one pinned string" in f for f in failures), f"expected pin conflict, got {failures!r}"

            # Consumer checks: binding disagreement + installation drift between combined and r1.
            req = [f"admit\t{pin_real}\t6869"]
            ok_reply = json.dumps({"policy": pin_real, "accepted": "6869", "record": {"repairs": []}})
            bad_reply = json.dumps({"policy": pin_real, "accepted": "6869", "record": {"repairs": [{"rule": "cr@1", "surviving": None}]}})
            drift_reply = json.dumps({"policy": pin_real, "accepted": "6869", "record": {"repairs": [], "diagnostic": {"text": "x"}}})
            cons_replies = {
                "r1": {"rust": [ok_reply], "c": [ok_reply], "python": [bad_reply], "js": [ok_reply]},
                "fixture": {b: [json.dumps({"error": {"kind": "unsupported_edition", "span": [4, 4 + len(real)], "stage": "parse"}})] for b in BINDINGS},
                "combined": {b: [drift_reply] for b in BINDINGS},
                "half": {b: [ok_reply] for b in BINDINGS},
            }
            failures = []
            check_consumers(small_cases, req, cons_replies)
            assert any("and c agree on" in f for f in failures), f"expected binding disagreement, got {failures!r}"
            assert any("answers" in f for f in failures), f"expected installation drift, got {failures!r}"
    finally:
        failures = saved
    print("edition-matrix/run.py self-test passed.")


def main() -> None:
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return
    cases = load_cases()
    run(["uv", "run", "--offline", "--no-project", "python", "-I", str(HERE / "fixture.py"), str(FIXTURE)])
    installs = {name: build(name) for name in cases["installations"]}
    producers = [build_request(spec, edition) for spec in cases["specs"].values() for edition in cases["editions"].values()]
    replies = {name: {b: ask(installs[name], b, ["editions", *producers]) for b in BINDINGS} for name in installs}
    pins = check_producers(cases, replies)
    if len(pins) != len(cases["specs"]) * len(cases["editions"]):
        raise SystemExit("\n".join(["Edition matrix failed: some policy has no pinned string", *failures]))
    requests = consumer_requests(cases, pins)
    replies = {name: {b: ask(installs[name], b, requests) for b in BINDINGS} for name in installs}
    check_consumers(cases, requests, replies)
    check_witnesses(cases, pins, requests, replies, installs)
    check_cli(cases, pins, installs)
    check_extension(cases, installs)
    check_debugger(cases, pins, installs)
    check_mismatch()
    if failures:
        raise SystemExit("\n".join([f"Edition matrix failed ({len(failures)}):", *failures[:200]]))
    print("Edition matrix passed.")


if __name__ == "__main__":
    main()
