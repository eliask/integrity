"""Check rules, packs and presets against threats, ordinary usage and the recorded outcomes at once.

Offline, outside CI. Run from the repository root after preparing the corpus with
text-policy/tools/corpus/prepare.py:

    uv run --offline --no-project python -I text-policy/tools/battery/run.py [--write] [--corpus PATH]

Every case is admitted by the engine of this checkout (the battery_runner example). Three
checks run together, so a change cannot fix one side and silently break another:

- threats: each sample with a `refuse` list must not pass unchanged under those presets;
- usage: each sample or name with a `pass` list must pass under those presets;
- expected outcomes: every outcome must equal expected.json. A difference prints each case that
  flipped, its old and new outcome, and the counts per language with their denominators.

--write records the current outcomes in expected.json, but only when the threat and usage checks
pass. Exit status: 0 all checks pass, 1 outcomes differ from expected.json, 2 a threat or usage
check fails.
"""

import argparse
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
CASES = HERE / "cases.json"
EXPECTED = HERE / "expected.json"
CORPUS = ROOT / "target/corpus/flores200/prepared/multilingual-1.jsonl"
# The prepared stream that prepare.py writes from the archive sources.toml pins.
CORPUS_SHA256 = "e6b9efbf076b72998de161ea3b01586601cc51510b9e8ae2cc070621318ad883"
RUNNER = ROOT / "target/release/examples/battery_runner"

# Preset names used in cases.json, and the policy each stands for.
PRESETS = {
    "prose": "prose@1:any",
    "label": "label@1:any",
    "source": "source@1:any",
    # source@1 for right-to-left text, as policies.md recommends: direction marks pass.
    "source-rtl": "source@1:any:direction-marks@1=permit",
    "label-latin": "label@1:latin-text@1",
}
# The packs a field for each language selects, where packs cover the language.
LANGUAGE_PACKS = {
    "eng": "latin-text@1",
    "fra": "latin-text@1",
    "vie": "latin-text@1",
    "yor": "latin-text@1",
    "rus": "cyrillic-text@1",
    "ell": "greek-text@1",
    "jpn": "east-asian-text@1+latin-text@1",
    "kor": "east-asian-text@1+latin-text@1",
}


def scalars(item):
    """The case's bytes, from U+XXXX scalars or hex bytes."""
    if "bytes" in item:
        return bytes.fromhex(item["bytes"])
    if not item["text"]:
        return b""
    return "".join(chr(int(cp[2:], 16)) for cp in item["text"].split(" ")).encode("utf-8")


def load_corpus(path):
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if digest != CORPUS_SHA256:
        raise SystemExit(f"{path}: SHA-256 {digest}; the battery pins {CORPUS_SHA256}")
    return [json.loads(line) for line in data.decode("ascii").splitlines()]


def plan(cases, corpus):
    """Every (set, policy, group, id, bytes) the battery admits, in a fixed order."""
    runs = []
    for record in corpus:
        lang, text = record["language"], record["text"].encode("utf-8")
        policies = ["prose@1:any", "source@1:any"]
        if lang in LANGUAGE_PACKS:
            policies.append("prose@1:" + LANGUAGE_PACKS[lang])
        for policy in policies:
            runs.append(("corpus", policy, lang, record["id"], text))
    for name in cases["names"]:
        policies = ["label@1:any"]
        if name["lang"] in LANGUAGE_PACKS:
            policies.append("label@1:" + LANGUAGE_PACKS[name["lang"]])
        if "label-latin" in name.get("refuse", []) + name.get("pass", []):
            policies.append(PRESETS["label-latin"])
        for policy in policies:
            runs.append(("names", policy, name["lang"], name["id"], scalars(name)))
    for item in cases["japanese"]:
        preset = "label@1" if item["kind"] == "label" else "prose@1"
        for packs in ("any", LANGUAGE_PACKS["jpn"]):
            runs.append(("japanese", f"{preset}:{packs}", item["kind"], item["id"], scalars(item)))
    for sample in cases["samples"]:
        for preset, policy in PRESETS.items():
            runs.append(("samples", policy, "samples", sample["id"], scalars(sample)))
    return runs


def evaluate(runs):
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--offline", "-p", "text-policy",
         "--example", "battery_runner"],
        cwd=ROOT, check=True,
    )
    stdin = "".join(f"{policy}\t{data.hex()}\n" for _, policy, _, _, data in runs)
    result = subprocess.run([RUNNER], input=stdin, capture_output=True, text=True, check=True)
    outcomes = result.stdout.splitlines()
    if len(outcomes) != len(runs):
        raise SystemExit(f"battery_runner gave {len(outcomes)} outcomes for {len(runs)} cases")
    return outcomes


def requirement_failures(cases, table):
    failures = []
    for collection in ("samples", "names", "japanese"):
        for item in cases[collection]:
            for preset in item.get("refuse", []):
                outcome = table[(collection, PRESETS[preset], item["id"])]
                if outcome == "pass" or outcome.startswith("error"):
                    failures.append(f"threat passed unchanged: {item['id']} under {preset}: {outcome}")
            for preset in item.get("pass", []):
                outcome = table[(collection, PRESETS[preset], item["id"])]
                if not outcome.startswith("pass"):
                    failures.append(f"usage refused: {item['id']} under {preset}: {outcome}")
    return failures


def summary(runs, outcomes):
    counts = defaultdict(Counter)
    for (collection, policy, group, _, _), outcome in zip(runs, outcomes):
        key = (collection, policy, group)
        counts[key]["cases"] += 1
        counts[key][outcome.split("\t")[0]] += 1
        if outcome.startswith("pass\t"):
            counts[key]["repaired"] += 1
    return counts


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--write", action="store_true", help="record the outcomes in expected.json")
    parser.add_argument("--corpus", type=Path, default=CORPUS, help="the prepared FLORES stream")
    args = parser.parse_args()

    cases = json.loads(CASES.read_text(encoding="ascii"))
    runs = plan(cases, load_corpus(args.corpus))
    outcomes = evaluate(runs)
    table = {(c, p, i): o for (c, p, _, i, _), o in zip(runs, outcomes)}

    counts = summary(runs, outcomes)
    print("set, policy, group: refused / repaired / cases")
    for (collection, policy, group), count in sorted(counts.items()):
        extra = f", {count['error']} errors" if count["error"] else ""
        print(f"  {collection}, {policy}, {group}: {count['refuse']} / {count['repaired']} / "
              f"{count['cases']}{extra}")

    failures = requirement_failures(cases, table)
    for failure in failures:
        print(failure)

    current = defaultdict(dict)
    for (collection, policy, _, case_id, _), outcome in zip(runs, outcomes):
        if outcome != "pass":
            current[f"{collection} {policy}"][case_id] = outcome
    current = {key: dict(sorted(value.items())) for key, value in sorted(current.items())}
    recorded = json.loads(EXPECTED.read_text(encoding="ascii")) if EXPECTED.exists() else {}
    flips = []
    for (collection, policy, group, case_id, _), outcome in zip(runs, outcomes):
        key = f"{collection} {policy}"
        before = recorded.get("outcomes", {}).get(key, {}).get(case_id, "pass")
        if before != outcome:
            flips.append(f"  {key} [{group}] {case_id}: {before} -> {outcome}")
    stale = [f"{key} {case_id}" for key, items in recorded.get("outcomes", {}).items()
             for case_id in items if case_id not in {i for (c, p, i) in table if f"{c} {p}" == key}]
    if flips or stale:
        print(f"{len(flips)} outcomes differ from expected.json:")
        print("\n".join(flips))
        for entry in stale:
            print(f"  no longer run: {entry}")

    if failures:
        print(f"{len(failures)} threat or usage checks failed")
        return 2
    if args.write:
        EXPECTED.write_text(
            json.dumps({"corpus_sha256": CORPUS_SHA256, "outcomes": current},
                       indent=1, ensure_ascii=True) + "\n",
            encoding="ascii",
        )
        print(f"wrote {EXPECTED.relative_to(ROOT)}")
        return 0
    return 1 if flips or stale else 0


if __name__ == "__main__":
    sys.exit(main())
