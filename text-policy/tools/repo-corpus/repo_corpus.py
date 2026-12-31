"""Check pinned commits of cloned public repositories with text-inspect.

Every operation reads the clone's object store with git plumbing; nothing is checked out,
built or run from a clone. A blob a partial clone did not fetch is never fetched
(GIT_NO_LAZY_FETCH) and is counted as missing. Global and system git configuration are
ignored, so diffs are those of a clean CI runner. Keep clones and results under one corpus
root outside the repository. Run from anywhere:

    uv run --offline --no-project python -I text-policy/tools/repo-corpus/repo_corpus.py \\
        run --sources sources.toml --root ROOT [--only NAME]... [--scan-only | --replay-only] [--force] [--allow-any-version]
    ... values   --sources sources.toml --root ROOT [--allow-any-version]
    ... controls --sources sources.toml --root ROOT
    ... tables   --sources sources.toml --root ROOT --page PAGE
    ... accommodate --sources sources.toml --root ROOT --only NAME --policy-file FILE
    ... findings --sources sources.toml --root ROOT --out FILE
    ... measure  --clone CLONE --commit REV --out PREFIX
    ... select   --sources sources.toml --measured DIR --out FILE

run, values, accommodate, controls and measure first build text-inspect and the C library from
the checkout this script is in, since a prebuilt binary that is stale gives stale verdicts
silently; run, values and accommodate refuse a build of any commit other than the one
sources.toml pins under text_inspect unless --allow-any-version is passed.

run clones every member of sources.toml under ROOT/clones, scans its pinned tree whole with
source, prose and the default review (passing --skip-binary), and replays its commits as
pull requests: `git --attr-source=COMMIT diff -U0 PARENT COMMIT` with --changed-lines and no
--skip-binary, on the files each commit adds or modifies, as committed. It writes ROOT/results
and skips what a run with the same build (and skip_binary=false for replays) finished unless
--force is passed. --scan-only runs only the whole-tree scans and --replay-only runs only the
pull-request replays. values admits the human-readable values of the Unicode-spanning members
under prose, the policy of a translated message; controls checks the positive controls; tables
rewrites the evidence page's tables, with each refused place's class from classes.toml;
accommodate replays a member's refused commits under a .text-policy and plants a defect under
each of its path lines; findings groups refused places for review. measure and select made the Unicode-spanning choice: facts
counts per candidate, then the greedy selection.
"""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib

CHECKOUT = Path(__file__).resolve().parents[3]
# A target directory of its own, so other builds in the checkout cannot replace the binary a
# long run is using.
TARGET = CHECKOUT / "target/repo-corpus"
# Every file up to 8 MiB is checked: ft/cli-w2's default --input-bytes, which master's
# 128 KiB default would leave large sources and translation catalogs unchecked.
INPUT_BYTES = 8388608
GIT_ENV = dict(os.environ, GIT_OPTIONAL_LOCKS="0", GIT_NO_LAZY_FETCH="1", GIT_TERMINAL_PROMPT="0",
               GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1")
EMPTY_TREE = "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
SCAN_CHECKS = {
    "source": ["--policy", "source"],
    "prose": ["--policy", "prose"],
    "review": [],
}


def git(clone, *args):
    return subprocess.run(["git", "-C", str(clone), *args], env=GIT_ENV, check=True,
                          capture_output=True).stdout


def resolve(clone, rev):
    return git(clone, "rev-parse", "--verify", rev + "^{commit}").decode("ascii").strip()


def tree_entries(clone, commit):
    """(mode, sha, path) of every blob in the commit's tree."""
    for entry in git(clone, "ls-tree", "-r", "-z", "--full-tree", commit).split(b"\0"):
        if entry:
            meta, path = entry.split(b"\t", 1)
            mode, kind, sha = meta.split(b" ")
            if kind == b"blob":
                yield mode.decode("ascii"), sha.decode("ascii"), path


class Blobs:
    """One `git cat-file --batch`; get(sha) returns the bytes, or None when missing."""

    def __init__(self, clone):
        self.proc = subprocess.Popen(["git", "-C", str(clone), "cat-file", "--batch"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=GIT_ENV)

    def get(self, sha):
        self.proc.stdin.write(sha.encode("ascii") + b"\n")
        self.proc.stdin.flush()
        header = self.proc.stdout.readline().split()
        if header[1] == b"missing":
            return None
        data = self.proc.stdout.read(int(header[2]))
        self.proc.stdout.read(1)
        return data

    def close(self):
        self.proc.stdin.close()
        self.proc.wait()


def missing_objects(clone, commit):
    out = git(clone, "rev-list", "--objects", "--missing=print", "--no-walk", commit)
    return {line[1:].split(b" ")[0].decode("ascii") for line in out.splitlines() if line.startswith(b"?")}


def build(sources=None, allow_any_version=True):
    """Build text-inspect and the C library from this checkout; return the text-inspect path.
    With sources, refuse a build of a commit other than the one it pins under text_inspect."""
    # Target options apply to every package named, so --lib is what builds the C library.
    subprocess.run(["cargo", "build", "--release", "--locked", "--offline", "-p", "text-policy",
                    "-p", "text-policy-ffi", "--bin", "text-inspect", "--lib",
                    "--target-dir", str(TARGET)], cwd=CHECKOUT, check=True)
    binary = TARGET / "release/text-inspect"
    if sources is not None and not allow_any_version:
        version = text_inspect(binary, ["--version"])[1].decode().strip()
        expected = sources["run"]["text_inspect"]
        if f"({expected})" not in version:
            raise SystemExit(f"this checkout builds {version!r}; sources.toml pins {expected}. "
                             "Check out that commit, or pass --allow-any-version.")
    return binary


def text_inspect(binary, args, cwd=None, stdin=None):
    proc = subprocess.run(["nice", "-n", "19", binary, *args], cwd=cwd, capture_output=True, input=stdin)
    return proc.returncode, proc.stdout, proc.stderr


def compact(doc):
    """Keep what a finding needs: path, outcome, the places and counts; drop the policy block."""
    out = {k: doc[k] for k in ("path", "outcome", "exit") if k in doc}
    for key in ("places", "changed_lines", "error", "name_refused"):
        if key in doc:
            out[key] = doc[key]
    if "refusal" in doc:
        out["refusal_counts"] = doc["refusal"].get("counts")
        out["violations"] = [
            {"line": v.get("line"), "column": v.get("column"), "rule": v["reason"].get("rule"),
             "scalar": v["reason"].get("match", {}).get("scalar"),
             "name": v["reason"].get("match", {}).get("name")}
            for v in doc["refusal"].get("violations", {}).get("items", [])[:20]]
    if "review" in doc:
        review = doc["review"]
        out["reasons"] = review.get("reasons")
        out["locations"] = review.get("locations", {}).get("items", [])[:20]
    return out


def measure(args):
    commit = resolve(args.clone, args.commit)
    entries = [(sha, path) for mode, sha, path in tree_entries(args.clone, commit)
               if mode in ("100644", "100755")]
    missing = missing_objects(args.clone, commit)
    counts = {"files": len(entries), "text": 0, "binary": 0, "missing": 0, "oversize": 0, "text_bytes": 0}
    by_sha = {}
    for sha, path in entries:
        by_sha.setdefault(sha, []).append(path)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    blobs = Blobs(args.clone)
    with tempfile.NamedTemporaryFile("wb", dir=args.out.parent, suffix=".jsonl", delete=False) as samples:
        for sha, paths in by_sha.items():
            data = None if sha in missing else blobs.get(sha)
            if data is None:
                counts["missing"] += len(paths)
                continue
            if len(data) > INPUT_BYTES:
                counts["oversize"] += len(paths)
                continue
            try:
                if b"\0" in data:
                    raise UnicodeDecodeError("utf-8", data, 0, 1, "NUL")
                text = data.decode("utf-8", errors="strict")
            except UnicodeDecodeError:
                counts["binary"] += len(paths)
                continue
            for path in paths:
                record = {"id": path.decode("utf-8", errors="backslashreplace"), "text": text}
                samples.write(json.dumps(record, ensure_ascii=True).encode("ascii") + b"\n")
                counts["text"] += 1
                counts["text_bytes"] += len(data)
    blobs.close()
    try:
        with open(f"{args.out}.summary.json", "wb") as out:
            counts["facts_exit"] = subprocess.run(
                ["nice", "-n", "19", build(), "facts", "--samples", samples.name,
                 "--input-bytes", str(INPUT_BYTES), "--results", f"{args.out}.results.jsonl",
                 "--overwrite"], stdout=out, check=False).returncode
    finally:
        os.unlink(samples.name)
    record = {"clone": str(args.clone), "commit": commit, **counts}
    Path(f"{args.out}.read.json").write_text(json.dumps(record, indent=1) + "\n")
    print(json.dumps(record))


def write_files(blobs, root, entries):
    """Write each (mode, sha, path) regular file under root; return (written paths, skipped)."""
    written, skipped = [], []
    for mode, sha, path in entries:
        shown = path.decode("utf-8", "backslashreplace")
        parts = path.split(b"/")
        if any(part in (b"", b".", b"..") or part.lower() == b".git" for part in parts):
            skipped.append({"path": shown, "mode": "unsafe path"})
            continue
        target = root / os.fsdecode(path)
        if mode not in ("100644", "100755"):
            skipped.append({"path": shown, "mode": mode})
            continue
        data = blobs.get(sha)
        if data is None:
            skipped.append({"path": shown, "mode": "missing"})
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
        written.append(path)
    return written, skipped


LOCALIZATION = re.compile(r"(^|/)(locales?|l10n|i18n|translations?|lang|languages|po|values-[^/]+)/|"
                          r"\.(po|pot|xlf|xliff|ftl|properties|lcl|resx|strings)$|^common/(main|annotations)", re.I)
SOURCE_CODE = re.compile(r"\.(c|cc|cpp|cxx|h|hh|hpp|hxx|m|mm|rs|go|py|pyi|js|mjs|cjs|ts|tsx|jsx|java|kt|cs|"
                         r"fs|vb|php|rb|pl|pm|sh|bash|zsh|ps1|lua|swift|scala|hcl|tf|s|asm|el|lisp|tcl|"
                         r"sql|r|jl|dart|zig|d|f90|ada|adb|ads|gd|cmake)$", re.I)
DOCUMENTATION = re.compile(r"\.(md|rst|txt|adoc|asciidoc|html?|tex|texi|texinfo|man|[1-9])$", re.I)
DIRECTION_MARKS = {0x200E: "LRM", 0x200F: "RLM", 0x061C: "ALM"}


def file_kind(path):
    """A coarse kind for reporting where direction marks sit: localization, source code,
    documentation or other data."""
    if LOCALIZATION.search(path):
        return "localization"
    if SOURCE_CODE.search(path):
        return "source code"
    if DOCUMENTATION.search(path):
        return "documentation"
    return "other"


def census_file(path, data, census):
    """Count the signature, form-feed and direction-mark cases of one text file (raw bytes);
    a file with a NUL byte or bytes that are not UTF-8 is not text and is passed over."""
    if b"\0" in data:
        return
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        return
    bom = b"\xef\xbb\xbf"
    if data.startswith(bom):
        census["bom_signature"] += 1
        census["bom_paths"].add(path)
        if data.startswith(bom * 2):
            census["bom_doubled"] += 1
        if data[3:5] == b"#!":
            census["bom_before_shebang"] += 1
            census["examples"].setdefault("bom_before_shebang", path)
    start = 6 if data.startswith(bom * 2) else 3 if data.startswith(bom) else 0
    if bom in data[start:]:
        census["bom_interior_files"] += 1
        census["examples"].setdefault("bom_interior", path)
    if b"\x0c" in data:
        seen = set()
        for line in data.split(b"\n"):
            if b"\x0c" not in line:
                continue
            line = line.removesuffix(b"\r")
            core = line.strip(b" \t")
            if line == b"\x0c":
                case = "ff_alone"
            elif core == b"\x0c" and line.startswith((b" ", b"\t")) and not line.endswith((b" ", b"\t")):
                case = "ff_indented"
            elif core == b"\x0c":
                case = "ff_trailing_whitespace"
            else:
                case = "ff_embedded"
            census[case + "_lines"] += 1
            seen.add(case)
        for case in seen:
            census[case + "_files"] += 1
            census["examples"].setdefault(case, path)
    if any(mark in data for mark in (b"\xe2\x80\x8e", b"\xe2\x80\x8f", b"\xd8\x9c")):
        kind = file_kind(path)
        inside = 0
        for at, ch in enumerate(text):
            if ord(ch) in DIRECTION_MARKS:
                census["direction_marks"][kind][DIRECTION_MARKS[ord(ch)]] += 1
                if 0 < at < len(text) - 1 and text[at - 1].isalpha() and text[at + 1].isalpha():
                    inside += 1
        census["direction_marks"][kind]["files"] += 1
        census["direction_marks"][kind]["inside_words"] += inside


def new_census():
    from collections import Counter, defaultdict
    census = Counter()
    census["examples"] = {}
    census["bom_paths"] = set()
    census["direction_marks"] = defaultdict(Counter)
    return census


def scan_commit(clone, commit, text_inspect_bin, tree, prefix):
    """Write the commit's regular files under tree, check them whole, then remove tree."""
    if tree.exists():
        shutil.rmtree(tree)
    tree.mkdir(parents=True)
    entries = list(tree_entries(clone, commit))
    blobs = Blobs(clone)
    written, skipped = write_files(blobs, tree, entries)
    blobs.close()
    sha_of = {path: sha for mode, sha, path in entries}
    census = new_census()
    eligible_bytes = 0
    for path in written:
        data = (tree / os.fsdecode(path)).read_bytes()
        eligible_bytes += len(data)
        census_file(path.decode("utf-8", "backslashreplace"), data, census)
    listing = tree.parent / (tree.name + ".files")
    listing.write_bytes(b"".join(path + b"\0" for path in written))
    summary = {"commit": commit, "files": len(written), "bytes": eligible_bytes,
               "distinct_blobs": len({sha_of[path] for path in written}), "not_regular": skipped,
               "version": text_inspect(text_inspect_bin, ["--version"])[1].decode().strip(), "checks": {}}
    by_path = {path.decode("utf-8", "backslashreplace"): sha_of[path] for path in written}
    for name, policy in SCAN_CHECKS.items():
        status, out, err = text_inspect(text_inspect_bin, [
            *policy, "--input-bytes", str(INPUT_BYTES), "--skip-binary", "--files-from", str(listing),
            "--null", "--format", "jsonl"], cwd=tree)
        outcomes, excluded, refused_blobs = {}, {}, set()
        with open(f"{prefix}.{name}.jsonl", "w") as kept:
            for line in out.splitlines():
                doc = json.loads(line)
                outcome = doc.get("outcome", "?")
                outcomes[outcome] = outcomes.get(outcome, 0) + 1
                if outcome == "skipped":
                    reason = doc.get("skipped", "")
                    reason = ("binary (NUL byte)" if "NUL" in reason else
                              "encoding (not UTF-8)" if "UTF-8" in reason else reason)
                    excluded[reason] = excluded.get(reason, 0) + 1
                elif outcome == "not-evaluated":
                    excluded["size (over the input cap)"] = excluded.get("size (over the input cap)", 0) + 1
                if outcome in ("refuse", "attention"):
                    refused_blobs.add(by_path.get(doc.get("path")))
                if name == "source" and doc.get("path") in census["bom_paths"]:
                    census["bom_signature_accepted" if outcome == "pass" else "bom_signature_refused"] += 1
                if outcome not in ("pass", "clear", "skipped"):
                    kept.write(json.dumps(compact(doc), ensure_ascii=True) + "\n")
        summary["checks"][name] = {"exit": status, "outcomes": outcomes, "excluded": excluded,
                                   "flagged_distinct_blobs": len(refused_blobs - {None}),
                                   "stderr": err.decode("utf-8", "backslashreplace")[:2000]}
    census["direction_marks"] = {kind: dict(counts) for kind, counts in census["direction_marks"].items()}
    del census["bom_paths"]
    summary["census"] = dict(census)
    Path(f"{prefix}.scan.json").write_text(json.dumps(summary, indent=1) + "\n")
    shutil.rmtree(tree)
    listing.unlink()
    return summary


def changed_entries(clone, parent, commit):
    """(mode, sha, path) of each file the commit adds or modifies, under its new name."""
    fields = git(clone, "diff", "--raw", "-z", "--no-abbrev", "--diff-filter=d", parent, commit).split(b"\0")
    entries, i = [], 0
    while i < len(fields) and fields[i]:
        meta = fields[i].decode("ascii").split()
        renamed = meta[4][0] in "RC"
        entries.append((meta[1], meta[3], fields[i + 2] if renamed else fields[i + 1]))
        i += 3 if renamed else 2
    return entries


def replay_commits(clone, commits, text_inspect_bin, policies, work, prefix, header):
    """Check each commit as a pull request with each policy; write PREFIX.replay.POLICY.jsonl."""
    shallow_file = Path(git(clone, "rev-parse", "--git-path", "shallow").decode().strip())
    if not shallow_file.is_absolute():
        shallow_file = clone / shallow_file
    shallow = set(shallow_file.read_text().split()) if shallow_file.exists() else set()
    version = text_inspect(text_inspect_bin, ["--version"])[1].decode().strip()
    totals = {policy: {"commits": len(commits), "checked": 0, "files": {}, "exit": {}} for policy in policies}
    outs = {policy: open(f"{prefix}.replay.{policy}.jsonl", "w") for policy in policies}
    for policy, out in outs.items():
        out.write(json.dumps({"version": version, "policy": policy, "skip_binary": False,
                              **header, "commits": len(commits)}) + "\n")
    blobs = Blobs(clone)
    work.mkdir(parents=True, exist_ok=True)
    tree, patch = work / "tree", work / "change.patch"
    for commit in commits:
        if commit in shallow:
            for out in outs.values():
                out.write(json.dumps({"commit": commit, "skipped": "shallow boundary"}) + "\n")
            continue
        parents = git(clone, "rev-list", "--parents", "-n", "1", commit).decode().split()[1:]
        # A root commit, such as the first commit of a merged-in history, adds every file.
        parent = parents[0] if parents else EMPTY_TREE
        entries = changed_entries(clone, parent, commit)
        if not entries:
            continue
        if tree.exists():
            shutil.rmtree(tree)
        tree.mkdir()
        written, skipped = write_files(blobs, tree, entries)
        patch.write_bytes(git(clone, f"--attr-source={commit}", "diff", "-U0", "--no-color",
                              "--no-ext-diff", "--no-textconv", parent, commit))
        for policy in policies:
            status, stdout, stderr = text_inspect(text_inspect_bin, [
                "--policy", policy, "--changed-lines", str(patch),
                "--format", "jsonl"], cwd=tree)
            total = totals[policy]
            total["checked"] += 1
            total["exit"][str(status)] = total["exit"].get(str(status), 0) + 1
            outcomes, kept = {}, []
            for line in stdout.splitlines():
                doc = json.loads(line)
                outcome = doc.get("outcome", "error")
                outcomes[outcome] = outcomes.get(outcome, 0) + 1
                total["files"][outcome] = total["files"].get(outcome, 0) + 1
                if outcome not in ("pass", "skipped"):
                    kept.append(compact(doc))
            record = {"commit": commit, "files": len(written), "exit": status, "outcomes": outcomes}
            if skipped:
                record["not_regular"] = skipped
            if kept:
                record["reports"] = kept
            if stderr:
                record["stderr"] = stderr.decode("utf-8", "backslashreplace")[:2000]
            outs[policy].write(json.dumps(record, ensure_ascii=True) + "\n")
    blobs.close()
    for policy, out in outs.items():
        out.write(json.dumps({"totals": totals[policy]}) + "\n")
        out.close()
    if tree.exists():
        shutil.rmtree(tree)
    return totals


# The Unicode-spanning selection counts real text, not character inventories. A file is text
# in script S when S has at least SCRIPT_SCALARS scalars in it and at most MAX_SCRIPTS scripts
# do (a code chart or test table holds dozens). A candidate covers S when at least MIN_FILES
# files are text in S, and covers the pair (S, F) when feature F occurs in at least MIN_FILES
# files that are text in S. Latin is paired with a feature only in files whose sole text
# script is Latin, since Latin markup and identifiers surround text in every script.
SCRIPT_SCALARS = 100
MAX_SCRIPTS = 4
MIN_FILES = 2
NOT_SCRIPTS = ("Zyyy", "Zinh", "Zzzz")
FEATURES = (
    "exempt/invisibles/virama-joiner", "exempt/invisibles/joining-zwnj",
    "exempt/invisibles/joining-form-zwj", "exempt/invisibles/emoji-sequence",
    "exempt/invisibles/registered-variation", "exempt/invisibles/word-break-zwsp",
    "prop/Join_Control", "prop/Variation_Selector", "prop/gc/Mn", "prop/gc/Mc",
    "prop/gc/Me", "rule/direction-marks", "rule/direction-overrides", "rule/invisibles",
    "rule/non-nfc", "rule/detached-marks", "rule/excessive-marks",
    "rule/mixed-script-words", "rule/emoji", "rule/tag-payloads",
    "rule/styled-alphanumerics", "rule/width-forms", "rule/space-variants",
    "rule/hyphen-variants", "rule/soft-hyphens", "rule/nonstandard-separators",
    "rule/ideographic-space",
    "rule/blank-substitutes", "rule/private-use", "rule/unassigned",
    "rule/object-replacements", "rule/paste-debris",
)


def covered(results_path):
    """The scripts and (script, feature) pairs a candidate's per-file facts results cover."""
    files = {}
    with open(results_path) as results:
        for line in results:
            counts = json.loads(line).get("counts", {})
            scripts = [key[10:14] for key, value in counts.items() if key.startswith("script/sc/")
                       and key[10:14] not in NOT_SCRIPTS and value >= SCRIPT_SCALARS]
            if not scripts or len(scripts) > MAX_SCRIPTS:
                continue
            paired = [sc for sc in scripts if sc != "Latn"] or scripts
            for sc in scripts:
                files[sc] = files.get(sc, 0) + 1
            for sc in paired:
                for feature in FEATURES:
                    if counts.get(feature):
                        files[(sc, feature)] = files.get((sc, feature), 0) + 1
    return {key if isinstance(key, str) else f"{key[0]} {key[1]}"
            for key, count in files.items() if count >= MIN_FILES}


def select(args):
    with open(args.sources, "rb") as file:
        candidates = tomllib.load(file)["candidate"]
    pool = []
    for candidate in candidates:
        url = candidate["url"]
        repo = url.removeprefix("https://").removesuffix(".git").removeprefix("github.com/")
        name = repo.replace("/", "_")
        read = json.loads((args.measured / f"{name}.read.json").read_text())
        pool.append({"repo": repo, "url": url, "category": candidate["category"],
                     "origin": candidate["origin"], "commit": read["commit"],
                     "text_files": read["text"], "text_bytes": read["text_bytes"],
                     "items": sorted(covered(args.measured / f"{name}.results.jsonl"))})
    done, steps = set(), []
    remaining = list(pool)
    while remaining:
        gain = lambda c: len(set(c["items"]) - done)
        best = min(remaining, key=lambda c: (-gain(c), c["text_bytes"], c["repo"]))
        new = sorted(set(best["items"]) - done)
        if not new:
            break
        steps.append({"repo": best["repo"], "new": new})
        done |= set(new)
        remaining.remove(best)
    result = {"rule": {"script_scalars": SCRIPT_SCALARS, "max_scripts": MAX_SCRIPTS,
                       "min_files": MIN_FILES, "features": list(FEATURES)},
              "pool": pool, "steps": steps,
              "uncovered_by_choice": sorted(set().union(*(set(c["items"]) for c in pool)) - done)}
    args.out.write_text(json.dumps(result, indent=1) + "\n")
    for number, step in enumerate(steps, 1):
        scripts = sorted({i.split()[0] for i in step["new"]})
        print(number, step["repo"], len(step["new"]), "new;", "scripts:", " ".join(scripts))


def clone_name(url):
    return url.removeprefix("https://").removesuffix(".git").removeprefix("github.com/").replace("/", "_")


def shallow_commits(clone):
    path = Path(git(clone, "rev-parse", "--git-path", "shallow").decode().strip())
    path = path if path.is_absolute() else clone / path
    return set(path.read_text().split()) if path.exists() else set()


def has_commit(clone, commit):
    return subprocess.run(["git", "-C", str(clone), "cat-file", "-e", commit + "^{commit}"],
                          env=GIT_ENV, capture_output=True).returncode == 0


def ensure(clone, url, since, refs, branches):
    """Clone url bare with history since `since`, then fetch any pinned ref still missing.
    A flagship takes every branch, since its release tags sit on release branches."""
    env = dict(GIT_ENV, GIT_LFS_SKIP_SMUDGE="1")
    if not clone.exists():
        cloned = subprocess.run(["nice", "-n", "19", "git", "clone", "--quiet", "--bare", f"--shallow-since={since}",
                                 *(["--no-single-branch"] if branches else []), url, str(clone)], env=env)
        if cloned.returncode:
            # git refuses --shallow-since when no commit is that recent; the pinned tree is
            # then the last commit, and there is nothing to replay.
            shutil.rmtree(clone, ignore_errors=True)
            subprocess.run(["nice", "-n", "19", "git", "clone", "--quiet", "--bare", "--depth", "1", url,
                            str(clone)], env=env, check=True)
    for ref, commit in refs:
        if not has_commit(clone, commit):
            subprocess.run(["git", "-C", str(clone), "fetch", "--quiet", f"--shallow-since={since}",
                            "origin", ref], env=env, check=True)
        if not has_commit(clone, commit):
            raise SystemExit(f"{url}: {ref} does not supply {commit}")


def finished(prefix, policies, version, check_scan=True):
    """Whether a previous run left a complete scan and replays from this build (without --skip-binary)."""
    try:
        scan_version = json.loads(Path(f"{prefix}.scan.json").read_text())["version"] if check_scan else version
        for policy in policies:
            lines = Path(f"{prefix}.replay.{policy}.jsonl").read_text().splitlines()
            hdr = json.loads(lines[0])
            if hdr.get("version") != version or hdr.get("skip_binary") is not False or "totals" not in json.loads(lines[-1]):
                return False
    except (OSError, KeyError, IndexError, ValueError):
        return False
    return scan_version == version


def run(args):
    with open(args.sources, "rb") as file:
        sources = tomllib.load(file)
    settings = sources["run"]
    if args.scan_only and args.replay_only:
        raise SystemExit("pass at most one of --scan-only and --replay-only")
    binary = build(sources, args.allow_any_version)
    version = text_inspect(binary, ["--version"])[1].decode().strip()
    jobs = []
    for member in sources["flagship"]:
        jobs.append((member["url"], member["clone_since"],
                     [(f"refs/tags/{member[end]['tag']}:refs/tags/{member[end]['tag']}", member[end]["commit"])
                      for end in ("old", "new")],
                     ["source"], (member["old"]["commit"], member["new"]["commit"])))
    for member in sources["candidate"]:
        if "step" in member:
            jobs.append((member["url"], settings["unicode_clone_since"],
                         [(member["measured"], member["measured"])],
                         ["source"], (None, member["measured"])))
    for url, since, refs, policies, (old, new) in jobs:
        name = clone_name(url)
        if args.only and name not in args.only:
            continue
        clone, prefix = args.root / "clones" / f"{name}.git", args.root / "results" / name
        prefix.parent.mkdir(parents=True, exist_ok=True)
        if not args.force and finished(prefix, [] if args.scan_only else policies, version, check_scan=not args.replay_only):
            print(f"{name}: done")
            continue
        ensure(clone, url, since, refs, branches=bool(old))
        if old:
            commits = git(clone, "rev-list", "--no-merges", "--reverse", f"{old}..{new}").decode().split()
            header = {"range": f"{old}..{new}"}
        else:
            commits = git(clone, "rev-list", "--no-merges", "--reverse",
                          f"--since={settings['replay_since']}", new).decode().split()
            header = {"since": settings["replay_since"], "commit": new}
        # A shallow boundary inside OLD..NEW means history that would join the range to OLD is
        # missing, so the range would hold commits OLD already contains.
        if old and shallow_commits(clone) & set(git(clone, "rev-list", f"{old}..{new}").decode().split()):
            raise SystemExit(f"{name}: {old}..{new} reaches the shallow boundary; clone from earlier")
        if not args.replay_only:
            try:
                summary = json.loads(Path(f"{prefix}.scan.json").read_text())
            except OSError:
                summary = {}
            if args.force or summary.get("version") != version or summary.get("commit") != new:
                print(f"{name}: scan {new}", flush=True)
                summary = scan_commit(clone, new, binary, args.root / "trees" / name, prefix)
            print(json.dumps({check: value["outcomes"] for check, value in summary["checks"].items()}), flush=True)
        if args.scan_only:
            continue
        print(f"{name}: replay {len(commits)} commits with {', '.join(policies)}", flush=True)
        totals = replay_commits(clone, commits, binary, policies, args.root / "work" / name,
                                prefix, header)
        print(json.dumps(totals), flush=True)


SCRIPT_WORDS = {"CJK": "Han", "HANGUL": "Hangul", "HIRAGANA": "Hiragana", "KATAKANA": "Katakana",
                "BOPOMOFO": "Bopomofo", "OL": "Ol Chiki", "NEW": "New Tai Lue", "TAI": "Tai",
                "OLD": "Old", "MEETEI": "Meetei Mayek", "KAYAH": "Kayah Li", "CANADIAN": "Canadian Syllabics"}


def context_script(text, index):
    """The script word of the nearest letter or mark around text[index], from its character name.
    A grouping aid for review, not the Unicode Script property."""
    import unicodedata
    for distance in range(1, 40):
        for at in (index - distance, index + distance):
            if 0 <= at < len(text) and unicodedata.category(text[at])[0] in "LM" and ord(text[at]) > 0x7F:
                word = unicodedata.name(text[at], "UNKNOWN").split()[0]
                return SCRIPT_WORDS.get(word, word.title())
    return "ASCII only" if all(ord(c) < 0x80 or c == text[index] for c in text) else "none nearby"


def findings(args):
    """Group every refused place by check, rule, character and the script around it."""
    with open(args.sources, "rb") as file:
        sources = tomllib.load(file)
    members = [(clone_name(m["url"]), m["url"], "flagship") for m in sources["flagship"]]
    members += [(clone_name(m["url"]), m["url"], "unicode") for m in sources["candidate"] if "step" in m]
    groups = {}
    for name, url, corpus in members:
        prefix = args.root / "results" / name
        clone = args.root / "clones" / f"{name}.git"
        places = []
        try:
            scan_commit_id = json.loads(Path(f"{prefix}.scan.json").read_text())["commit"]
        except OSError:
            continue
        for check in ("source", "prose"):
            for line in open(f"{prefix}.{check}.jsonl"):
                doc = json.loads(line)
                for v in doc.get("violations") or []:
                    places.append(("tree", check, scan_commit_id, doc["path"], v["line"], v["column"],
                                   v["rule"] or "", v["name"] or ""))
        for check in ("source", "prose"):
            try:
                lines = open(f"{prefix}.replay.{check}.jsonl").read().splitlines()
            except OSError:
                continue
            for line in lines[1:]:
                record = json.loads(line)
                for report in record.get("reports", []):
                    for item in report.get("places", {}).get("items", []):
                        if item.get("changed"):
                            for rule in item["rules"]:
                                places.append(("replay", check, record["commit"], report["path"],
                                               item["line"], item["column"], rule, item["message"]))
        blobs = Blobs(clone)
        texts = {}
        for kind, check, commit, path, line, column, rule, what in places:
            if (commit, path) not in texts:
                data = blobs.get(f"{commit}:{path}") if "\n" not in path else None
                texts[(commit, path)] = data.decode("utf-8", "replace").split("\n") if data else []
            lines = texts[(commit, path)]
            text = lines[line - 1] if line and 0 < line <= len(lines) else ""
            script = context_script(text, column - 1) if text and column and column <= len(text) else "unknown"
            what = what.removeprefix("U+").split(" ", 1)[-1] if what.startswith("U+") else what
            key = (corpus, check, rule, what, script)
            group = groups.setdefault(key, {"places": 0, "files": set(), "members": set(), "examples": []})
            group["places"] += 1
            group["files"].add((name, path))
            group["members"].add(name)
            if len(group["examples"]) < 3 and (name, path) not in {(e[0], e[2]) for e in group["examples"]}:
                group["examples"].append((name, url, path, commit, line, column, kind))
        blobs.close()
    rows = [{"corpus": k[0], "check": k[1], "rule": k[2], "what": k[3], "script": k[4],
             "places": g["places"], "files": len(g["files"]), "members": sorted(g["members"]),
             "examples": g["examples"]} for k, g in groups.items()]
    rows.sort(key=lambda r: (r["corpus"], r["check"], -r["files"]))
    args.out.write_text(json.dumps(rows, indent=1, ensure_ascii=True) + "\n")
    print(f"{len(rows)} groups written to {args.out}")


# The kinds of refusal class, in the order a refused commit is counted: one with any place of
# kind a counts as a, else b, else c; classes.toml says what each asks of a repository.
KINDS = ("a", "b", "c")


class PathLines:
    """Which of a list of path-line patterns first matches a path, as text-inspect judges it:
    the patterns become skip lines of a policy file and text-inspect names the line that left
    each path out. The tool matches no path itself, since git and text-inspect match bytes."""

    def __init__(self, binary):
        self.binary = binary
        self.found = {}

    def first(self, patterns, paths):
        """{path: index in patterns of the first that matches it, or None}, for paths as str or
        as the bytes git gives."""
        patterns = tuple(patterns)
        raw = lambda path: path if isinstance(path, bytes) else path.encode("utf-8", "surrogateescape")
        todo = sorted({path for path in paths if (patterns, path) not in self.found}, key=raw)
        if todo:
            pin = text_inspect(self.binary, ["--print-policy-string", "--policy", "source"])[1]
            TARGET.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
                policy, listing = Path(tmp, "patterns.text-policy"), Path(tmp, "paths")
                policy.write_bytes(pin + b"".join(p.encode() + b" skip\n" for p in patterns))
                listing.write_bytes(b"\0".join(raw(path) for path in todo))
                _, out, err = text_inspect(self.binary, ["--policy", str(policy), "--files-from", str(listing),
                                                         "--null", "--format", "jsonl"], cwd=tmp)
            docs = [json.loads(line) for line in out.splitlines()]
            if len(docs) != len(todo):
                raise SystemExit(f"text-inspect judged {len(docs)} of {len(todo)} paths: {err.decode()[:300]}")
            for path, doc in zip(todo, docs):
                line = re.match(r"left out by .* line (\d+) \(", doc.get("skipped", ""))
                # Line 1 is the policy line; the patterns follow it in order.
                self.found[(patterns, path)] = int(line.group(1)) - 2 if line else None
        return {path: self.found[(patterns, path)] for path in paths}


def load_classes(path):
    with open(path, "rb") as file:
        classes = tomllib.load(file)["class"]
    for cls in classes:
        if cls["kind"] not in KINDS:
            raise SystemExit(f"{path}: class {cls['id']}: kind must be one of {', '.join(KINDS)}")
    return classes


def class_of(classes, member, path, rule, scalar, lines):
    """The first class whose repositories, paths, rules and characters all match the place;
    `lines`, a PathLines, matches the paths."""
    for cls in classes:
        if (("members" not in cls or member in cls["members"]) and
                ("rules" not in cls or rule in cls["rules"]) and
                ("chars" not in cls or scalar in cls["chars"]) and
                ("paths" not in cls or lines.first(cls["paths"], [path])[path] is not None)):
            return cls
    return None


def prime(classes, lines, paths):
    """Match every path against each class's patterns in one text-inspect run per class."""
    for cls in classes:
        if "paths" in cls:
            lines.first(cls["paths"], paths)


def refused_places(report):
    """The refused places of one file's report as (path, rule, scalar): those on lines the
    change adds, or for a file refused without one (a file that is not UTF-8, or a check that
    kept only places on other lines) every place it kept."""
    if report.get("outcome") != "refuse":
        return []
    items = report.get("places", {}).get("items", [])
    places = [(report["path"], "file-name", scalar) for scalar in name_scalars(report)]
    for item in [i for i in items if i.get("changed")] or items:
        for rule in item["rules"]:
            rule = "encoding" if rule.startswith("invalid_encoding") else rule.split("@")[0]
            scalar = item["message"].split(" ")[0] if item["message"].startswith("U+") else ""
            places.append((report["path"], rule, scalar))
    return places


NAME_REFUSED = re.compile(r"refused: the file name holds (.*); rename the file, or give its path a line in \.text-policy")
NAME_PLACE = re.compile(r"(U\+[0-9A-F]{4,6}) [A-Z0-9 -]+(?: \([A-Z0-9 -]+\))*(?: \(\d+ in a row\))? \([a-z0-9@, -]+\)")


def name_scalars(report):
    """The characters for which the policy refused a file's name, as U+XXXX, read from the
    report's `name_refused`, which text-inspect writes for a reader; a name that is not UTF-8
    gives "". Fails on a refusal it cannot read, so a changed wording cannot drop a place."""
    if "name_refused" not in report:
        return []
    found = NAME_REFUSED.search(report["name_refused"])
    if not found:
        raise SystemExit(f"cannot read the name refusal of {report['path']!r}: {report['name_refused']!r}")
    body, scalars = found.group(1), []
    while body:
        place = NAME_PLACE.match(body)
        if not place:
            if body.startswith("invalid UTF-8 (encoding)"):
                return scalars + [""]
            raise SystemExit(f"cannot read the name refusal of {report['path']!r} at {body!r}")
        scalars.append(place.group(1))
        body = body[place.end():].removeprefix(", ")
    return scalars


def replay_places(prefix):
    """Each refused commit of a replay, with its refused places."""
    lines = Path(f"{prefix}.replay.source.jsonl").read_text().splitlines()
    for record in map(json.loads, lines[1:-1]):
        if record.get("exit") == 1:
            yield record["commit"], [p for report in record.get("reports", []) for p in refused_places(report)]


def first_kind(classes, member, places, lines):
    """The kind a refused commit counts under: that of its first place of kind a, else b, else c."""
    prime(classes, lines, [place[0] for place in places])
    kinds = sorted((class_of(classes, member, *place, lines) or {"kind": "?"})["kind"] for place in places)
    return kinds[0] if kinds else "?"


def classify(sources, results, classes, lines):
    """{class id: {corpus: refused commits}} over every replay, and the places no class takes."""
    from collections import Counter, defaultdict
    counts, unassigned = defaultdict(Counter), Counter()
    members = [("flagship", m) for m in sources["flagship"]] + \
        [("unicode", m) for m in sources["candidate"] if "step" in m]
    rank = {kind: at for at, kind in enumerate(KINDS)}
    replays = [(corpus, clone_name(member["url"])) for corpus, member in members]
    replays = [(corpus, name, list(replay_places(results / name))) for corpus, name in replays]
    prime(classes, lines, [path for *_, commits in replays for _, places in commits for path, _, _ in places])
    for corpus, name, commits in replays:
        for commit, places in commits:
            found = []
            for path, rule, scalar in places:
                cls = class_of(classes, name, path, rule, scalar, lines)
                if cls is None:
                    top = "/".join(path.split("/")[:2])
                    unassigned[(name, top, rule, scalar)] += 1
                else:
                    found.append((rank[cls["kind"]], classes.index(cls), cls["id"]))
            if found:
                counts[min(found)[2]][corpus] += 1
            elif not places:
                unassigned[(name, "(no refused place)", "", commit)] += 1
    return counts, unassigned


def classes_table(sources, results, classes, lines):
    counts, unassigned = classify(sources, results, classes, lines)
    if unassigned:
        for (name, top, rule, scalar), n in sorted(unassigned.items())[:60]:
            print(f"unassigned: {name} {top} {rule} {scalar} ({n})")
        raise SystemExit(f"{len(unassigned)} groups of refused places have no class in classes.toml")
    rows = ["| Class | Kind | Flagship commits | Unicode-spanning commits |", "| --- | --- | ---: | ---: |"]
    totals = {"flagship": 0, "unicode": 0}
    for kind in KINDS:
        for cls in sorted((c for c in classes if c["kind"] == kind),
                          key=lambda c: -sum(counts[c["id"]].values())):
            got = counts[cls["id"]]
            if not got:
                continue
            rows.append(f"| {cls['what']} | {kind} | {got['flagship']:,} | {got['unicode']:,} |")
            for corpus in totals:
                totals[corpus] += got[corpus]
    rows.append(f"| All refused commits | | {totals['flagship']:,} | {totals['unicode']:,} |")
    return "\n".join(rows), totals


TABLE = re.compile(r"(<!-- BEGIN TABLE: ([a-z0-9-]+) -->\n).*?(\n<!-- END TABLE: \2 -->)", re.S)


def replay_totals(prefix, policy):
    lines = Path(f"{prefix}.replay.{policy}.jsonl").read_text().splitlines()
    return json.loads(lines[0]), json.loads(lines[-1])["totals"]


def tables(args):
    """Render the evidence page's tables from a run's results and replace them in the page."""
    with open(args.sources, "rb") as file:
        sources = tomllib.load(file)
    results = args.root / "results"
    pin = f"({sources['run']['text_inspect']})"
    for member in sources["flagship"] + [m for m in sources["candidate"] if "step" in m]:
        prefix = results / clone_name(member["url"])
        for version in (json.loads(Path(f"{prefix}.scan.json").read_text())["version"],
                        replay_totals(prefix, "source")[0]["version"]):
            if pin not in version:
                raise SystemExit(f"{prefix}: results from {version!r}; sources.toml pins {pin}")
    rows = ["| Language | Repository | Release tags | Commits | Refused | Stopped | Files | Files refused | "
            "Too large |", "| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for member in sources["flagship"]:
        prefix = results / clone_name(member["url"])
        header, total = replay_totals(prefix, "source")
        scan = json.loads(Path(f"{prefix}.scan.json").read_text())["checks"]["source"]["outcomes"]
        repo = member["url"].removeprefix("https://").removesuffix(".git")
        exits = total["exit"]
        if exits.get("2"):
            raise SystemExit(f"{repo}: {exits['2']} replayed commits failed; the flagship table has no column for it")
        shown = repo.split("/", 1)[1] if repo.startswith("github.com/") else repo.rsplit("/", 1)[1]
        rows.append(f"| {member['language']} | [{shown}]({member['url'].removesuffix('.git')}) | "
                    f"{member['old']['tag']} to {member['new']['tag']} | {total['checked']:,} | "
                    f"{exits.get('1', 0):,} | {exits.get('3', 0):,} | "
                    f"{sum(scan.values()) - scan.get('skipped', 0):,} | {scan.get('refuse', 0):,} | "
                    f"{scan.get('not-evaluated', 0):,} |")
    flagship = "\n".join(rows)
    rows = ["| Step | Repository | Pinned commit | Commits checked | Refused | Stopped at a cap | "
            "Files in the tree | Refused by `source` | Refused by `prose` |",
            "| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for member in sorted((m for m in sources["candidate"] if "step" in m), key=lambda m: m["step"]):
        prefix = results / clone_name(member["url"])
        _, source = replay_totals(prefix, "source")
        checks = json.loads(Path(f"{prefix}.scan.json").read_text())["checks"]
        tree = checks["source"]["outcomes"]
        repo = member["url"].removeprefix("https://").removesuffix(".git").removeprefix("github.com/")
        if source["exit"].get("2"):
            raise SystemExit(f"{repo}: {source['exit']['2']} replayed commits failed; the unicode table has no column for it")
        rows.append(f"| {member['step']} | [{repo}]({member['url'].removesuffix('.git')}) | "
                    f"`{member['measured'][:12]}` | {source['checked']:,} | {source['exit'].get('1', 0):,} | "
                    f"{source['exit'].get('3', 0):,} | {sum(tree.values()) - tree.get('skipped', 0):,} | "
                    f"{tree.get('refuse', 0):,} | {checks['prose']['outcomes'].get('refuse', 0):,} |")
    unicode_table = "\n".join(rows)
    members = [m["url"] for m in sources["flagship"]] + \
        [m["url"] for m in sorted((m for m in sources["candidate"] if "step" in m), key=lambda m: m["step"])]
    census_columns = {
        "census-bom": (["Leading BOM", "Accepted", "Refused", "Doubled", "Before `#!`", "Inside"],
                       ["bom_signature", "bom_signature_accepted", "bom_signature_refused", "bom_doubled",
                        "bom_before_shebang", "bom_interior_files"]),
        "census-ff": (["Alone", "Indented", "Trailing space", "Inside a line"],
                      ["ff_alone_files", "ff_indented_files", "ff_trailing_whitespace_files", "ff_embedded_files"]),
        "census-marks": (["Localization", "Source code", "Documentation", "Other"],
                         ["localization", "source code", "documentation", "other"]),
    }
    census_tables = {}
    for table, (titles, keys) in census_columns.items():
        rows = ["| Repository | " + " | ".join(titles) + " |", "| --- |" + " ---: |" * len(titles)]
        for url in members:
            census = json.loads(Path(f"{results / clone_name(url)}.scan.json").read_text())["census"]
            if table == "census-marks":
                cells = [census.get("direction_marks", {}).get(key, {}).get("files", 0) for key in keys]
            else:
                cells = [census.get(key, 0) for key in keys]
            if any(cells):
                repo = url.removeprefix("https://").removesuffix(".git").removeprefix("github.com/")
                rows.append(f"| {repo} | " + " | ".join(f"{c:,}" for c in cells) + " |")
        census_tables[table] = "\n".join(rows)
    from collections import defaultdict
    # Each extracted value is checked as the translated message it is, under prose; inventories
    # and keyboard definitions are not text a person wrote.
    classes_list = load_classes(args.classes)
    path_lines = PathLines(build(sources))
    merged = defaultdict(lambda: [0, set()])
    refused = []
    for member in sources["candidate"]:
        name = clone_name(member["url"])
        path = args.root / "values" / f"{name}.json"
        if "step" not in member or not path.exists():
            continue
        for group in json.loads(path.read_text())["groups"]:
            if group["policy"] != "prose" or group["decision"] != "refused" or \
                    group["kind"] in ("character inventory", "keyboard definition"):
                continue
            refused.append((member, name, group))
    prime(classes_list, path_lines, [group["examples"][0]["path"] for _, _, group in refused])
    for member, name, group in refused:
        rule = group["rule"].split("@")[0]
        cls = class_of(classes_list, name, group["examples"][0]["path"], rule, group["scalar"], path_lines)
        if cls is None:
            raise SystemExit(f"classes.toml: no class for {name} {group['examples'][0]['path']} "
                             f"{rule} {group['scalar']}")
        key = (cls["what"], cls["kind"], rule, group["kind"])
        merged[key][0] += group["distinct_values"]
        merged[key][1].add(member["url"].removeprefix("https://github.com/").removesuffix(".git"))
    rows = ["| Class | Kind | Rule | Kind of value | Distinct values | Repositories |",
            "| --- | --- | --- | --- | ---: | ---: |"]
    for (what, kind, rule, value_kind), (distinct, repos) in \
            sorted(merged.items(), key=lambda kv: (kv[0][1], -kv[1][0])):
        if distinct >= args.min_values:
            rows.append(f"| {what} | {kind} | `{rule}` | {value_kind} | {distinct:,} | {len(repos)} |")
    values_table = "\n".join(rows)
    classes, totals = classes_table(sources, results, classes_list, path_lines)
    refused = {"flagship": 0, "unicode": 0}
    for corpus, member in [("flagship", m) for m in sources["flagship"]] + \
            [("unicode", m) for m in sources["candidate"] if "step" in m]:
        refused[corpus] += replay_totals(results / clone_name(member["url"]), "source")[1]["exit"].get("1", 0)
    if refused != totals:
        raise SystemExit(f"the classes count {totals} refused commits, the replays {refused}")
    generated = {"flagship": flagship, "unicode": unicode_table, "values": values_table, "classes": classes,
                 **census_tables}
    page = args.page.read_text()
    page = TABLE.sub(lambda m: (m.group(1) + generated[m.group(2)] + m.group(3)) if m.group(2) in generated else m.group(0), page)
    args.page.write_text(page)
    print("\n\n".join(generated.values()))


# What accommodate plants under each path line: the Trojan Source override, which every line
# must refuse; under a policy line also an isolate, which it must refuse, and, where the line
# permits direction-embeddings, an embedding, which it must pass.
PLANTED = "planted \u202egpj.exe\n"
PLANTED_ISOLATE = "planted \u2067isolated\u2069\n"
PLANTED_EMBEDDING = "planted \u202bembedded\u202c\n"


def added_lines(patch):
    """{path: the lines a unified diff adds to it, joined by LF, as bytes}."""
    added, path = {}, None
    for line in patch.split(b"\n"):
        if line.startswith(b"+++ "):
            name = line[4:]
            path = name[2:].decode("utf-8", "backslashreplace") if name.startswith(b"b/") else None
        elif path is not None and line.startswith(b"+"):
            added.setdefault(path, []).append(line[1:])
    return {path: b"\n".join(lines) + b"\n" for path, lines in added.items()}


def accommodate(args):
    """Replay each commit the run refused under a repository's .text-policy, then plant a
    right-to-left override under each of its path lines: on a new line of a file a policy line
    matches, or in a new file beside the files a skip line names. Under a policy line it also
    plants an isolate, and an embedding where the line permits direction-embeddings."""
    from collections import Counter
    with open(args.sources, "rb") as file:
        sources = tomllib.load(file)
    binary = build(sources, args.allow_any_version)
    classes = load_classes(args.classes)
    name = args.only
    clone, prefix = args.root / "clones" / f"{name}.git", args.root / "results" / name
    policy = args.policy_file.resolve()
    lines = [line.split(None, 1) for line in policy.read_text().splitlines()
             if line.strip() and not line.startswith("#") and len(line.split(None, 1)) == 2]
    work = args.root / "work" / f"{name}-accommodate"
    blobs = Blobs(clone)
    path_lines = PathLines(binary)
    patterns = [pattern for pattern, _ in lines]
    before, after, matched = Counter(), Counter(), {}
    admitted = []
    for commit, places in replay_places(prefix):
        before[first_kind(classes, name, places, path_lines)] += 1
        defects = [p for p in places
                   if (class_of(classes, name, *p, path_lines) or {"kind": "?"})["kind"] == "a"]
        kind = None
        parents = git(clone, "rev-list", "--parents", "-n", "1", commit).decode().split()[1:]
        parent = parents[0] if parents else EMPTY_TREE
        entries = changed_entries(clone, parent, commit)
        # The path line text-inspect judges each changed file by, which the witness names.
        judged = path_lines.first(patterns, [path for _, _, path in entries])
        for _, sha, path in entries:
            if judged[path] is not None:
                matched.setdefault(patterns[judged[path]], (commit, sha, path.decode("utf-8", "backslashreplace")))
        if work.exists():
            shutil.rmtree(work)
        work.mkdir(parents=True)
        write_files(blobs, work, entries)
        patch = work.parent / f"{name}-accommodate.patch"
        patch.write_bytes(git(clone, f"--attr-source={commit}", "diff", "-U0", "--no-color", "--no-ext-diff",
                              "--no-textconv", parent, commit))
        status, out, _ = text_inspect(binary, ["--policy", str(policy), "--changed-lines", str(patch),
                                               "--format", "jsonl"], cwd=work)
        still = []
        if status == 1:
            still = [place for doc in map(json.loads, out.splitlines()) for place in refused_places(doc)]
            kind = first_kind(classes, name, still, path_lines)
            after[kind] += 1
            if kind != "a":
                print(f"still refused, {kind}: {commit} {sorted({p[0] for p in still})[:3]}")
        elif status != 0:
            raise SystemExit(f"{commit}: text-inspect exited {status}")
        # A commit source refuses for a defect must stay refused for one under the file; the
        # places listed are the defects source found in it. A refusal that kept only places on
        # other lines (it keeps 64) leaves its changed lines undecided, so the lines the commit
        # adds are checked again on their own, each file's as one text.
        if defects and kind != "a":
            added = added_lines(patch.read_bytes())
            found = []
            for path, text in added.items():
                status, out, _ = text_inspect(binary, ["--policy", "source", "--stdin-filename", path,
                                                       "--format", "jsonl", "-"], cwd=work, stdin=text)
                found += [place for doc in map(json.loads, out.splitlines()) for place in refused_places(doc)]
            if first_kind(classes, name, found, path_lines) == "a":
                admitted += [(commit, *d) for d in dict.fromkeys(defects)]
            else:
                print(f"no defect on the lines it adds, checked on their own: {commit}")
    counts = lambda kinds: ", ".join(f"{n} of kind {k}" for k, n in sorted(kinds.items())) or "none"
    summary = (f"Refused commits with `source`: {sum(before.values())} ({counts(before)}); with "
               f"[{policy.name}](../../../tools/repo-corpus/accommodations/{policy.name}): "
               f"{sum(after.values())} ({counts(after)}).")
    print(summary)
    # An accommodation must never admit a defect.
    for commit, path, rule, scalar in admitted:
        print(f"defect no longer refused: {commit} {path} {rule} {scalar}")
    if admitted:
        raise SystemExit(f"{policy.name} admits {len(admitted)} defect(s) source refuses; narrow its path lines")
    shown = []
    # The negative witnesses, one per file planted.
    planted = set()
    for pattern, value in lines:
        if pattern not in matched:
            print(f"no refused commit touched {pattern}; nothing to plant")
            continue
        commit, sha, path = matched[pattern]
        if value == "skip":
            path = f"{path.rsplit('/', 1)[0]}/planted.txt" if "/" in path else "planted.txt"
            text = b""
            plants = [(PLANTED, 1)]
        else:
            text = blobs.get(sha) or b""
            if text and not text.endswith(b"\n"):
                text += b"\n"
            plants = [(PLANTED, 1), (PLANTED_ISOLATE, 1)]
            if "direction-embeddings@1=" not in value:
                plants.append((PLANTED_EMBEDDING, 0))
        if path in planted:
            continue
        planted.add(path)
        for line, expected in plants:
            if work.exists():
                shutil.rmtree(work)
            work.mkdir(parents=True)
            target = work / path
            target.parent.mkdir(parents=True, exist_ok=True)
            # What must pass is planted alone, so an old line the file refuses past the 64 places
            # a refusal keeps cannot leave the check undecided.
            base = text if expected else b""
            target.write_bytes(base + line.encode())
            added = base.count(b"\n") + 1
            old = f"--- a/{path}" if base else "new file mode 100644\n--- /dev/null"
            diff = (f"diff --git a/{path} b/{path}\n{old}\n+++ b/{path}\n"
                    f"@@ -{added - 1},0 +{added} @@\n+{line}")
            patch = work.parent / f"{name}-accommodate.patch"
            patch.write_text(diff)
            shutil.copy(policy, work / ".text-policy")
            status, out, _ = text_inspect(binary, ["--policy", ".text-policy", "--changed-lines", str(patch)],
                                          cwd=work)
            if status != expected:
                raise SystemExit(f"planted {line!r} under {pattern}: exit {status}, expected {expected}")
            # The verdict and each refused place; the report's next steps are the same every time.
            kept = [out_line for out_line in out.decode("utf-8", "backslashreplace").splitlines()
                    if out_line.startswith(path)
                    and ("error[" in out_line or ": refused" in out_line or "not checked" in out_line
                         or "nothing refused" in out_line or "requirements met" in out_line)]
            shown += [f"$ # planted under {pattern}: {ascii(line.strip())[1:-1]}", *kept, f"exit {status}"]
    print("\n".join(shown))
    if args.page:
        block = f"{summary}\n\n```text\n" + "\n".join(shown) + "\n```"
        marker = re.compile(rf"(<!-- BEGIN WITNESS: {re.escape(policy.stem)} -->\n).*?(<!-- END WITNESS: {re.escape(policy.stem)} -->)", re.S)
        page = args.page.read_text()
        if not marker.search(page):
            raise SystemExit(f"{args.page} has no WITNESS block for {policy.stem}")
        args.page.write_text(marker.sub(lambda m: m.group(1) + block + "\n" + m.group(2), page))
    blobs.close()
    shutil.rmtree(work, ignore_errors=True)


XML_VALUE = re.compile(r"<([\w:-]+)[^<>]*>([^<>]*[^<>\s][^<>]*)</\1>")
INVENTORY_TAGS = {"exemplarCharacters", "characterLabelPattern", "parseLenient", "transformName"}
QUOTED = r'"((?:[^"\\]|\\.)*)"'
JSON_VALUE = re.compile(r'"(?:[^"\\]|\\.)*"\s*:\s*' + QUOTED)
PO_VALUE = re.compile(r'^(?:msgstr(?:\[\d+\])?\s+)?' + QUOTED + r'\s*$')
TEXTPROTO_VALUE = re.compile(r'^\s*\w+:\s*' + QUOTED + r'\s*$')
KEY_VALUE = re.compile(r"^\s*[\w.-]+\s*=\s*(.*\S)\s*$")


def value_kind(path):
    """Which extractor reads a file, and the kind of value it yields; None leaves it out."""
    if re.search(r"(^|/)common/(main|annotations|annotationsDerived|subdivisions)/[^/]+\.xml$", path) or \
            re.search(r"(^|/)sldr/.+\.xml$", path):
        return "xml", "locale data"
    if path.endswith(".kvks"):
        return "xml", "keyboard definition"
    if re.search(r"(^|/)values-[^/]+/strings\.xml$", path):
        return "xml", "localization"
    if path.endswith((".po", ".pot")):
        return "po", "localization"
    if path.endswith(".json") and re.search(r"(^|/)(main|annotations|annotationsDerived)/", path) and "cldr" in path:
        return "json", "locale data"
    if path.endswith(".json") and LOCALIZATION.search(path):
        return "json", "localization"
    if path.endswith((".ftl", ".properties")) or path.endswith("strings/strings.txt"):
        return "keyvalue", "localization"
    if path.endswith(".textproto"):
        return "textproto", "language data"
    return None


def extract_values(kind, text):
    """Yield (line, value, is an inventory) for each human-readable value; JSON and PO escapes
    are decoded, and a UnicodeSet such as an exemplar list counts as a character inventory."""
    import html
    in_msgstr = False
    for number, line in enumerate(text.split("\n"), 1):
        if kind == "xml":
            for match in XML_VALUE.finditer(line):
                value = html.unescape(match.group(2))
                inventory = match.group(1) in INVENTORY_TAGS or (value.startswith("[") and value.endswith("]"))
                yield number, value, inventory
        elif kind == "json":
            for match in JSON_VALUE.finditer(line):
                try:
                    yield number, json.loads('"' + match.group(1) + '"'), False
                except ValueError:
                    pass
        elif kind == "po":
            stripped = line.strip()
            if stripped.startswith("msgstr"):
                in_msgstr = True
            elif not stripped.startswith('"'):
                in_msgstr = False
            match = PO_VALUE.match(stripped) if in_msgstr else None
            if match and match.group(1):
                try:
                    yield number, json.loads('"' + match.group(1) + '"'), False
                except ValueError:
                    pass
        elif kind == "textproto":
            match = TEXTPROTO_VALUE.match(line)
            if match:
                try:
                    yield number, json.loads('"' + match.group(1) + '"'), False
                except ValueError:
                    pass
        elif kind == "keyvalue":
            match = KEY_VALUE.match(line)
            if match and not line.lstrip().startswith(("#", "!")):
                yield number, match.group(1), False


def values(args):
    """Extract the human-readable values of the Unicode-spanning members and admit each
    distinct value under prose, the policy of a translated message, through the C library."""
    import sys
    from collections import Counter
    with open(args.sources, "rb") as file:
        sources = tomllib.load(file)
    binary = build(sources, args.allow_any_version)
    sys.path.insert(0, str(CHECKOUT / "text-policy-ffi/bindings/python"))
    os.environ["TEXT_POLICY_LIB"] = str(TARGET / "release/libtext_policy_ffi.so")
    import text_policy
    policies = {}
    for preset in ("prose",):
        pinned = text_inspect(binary, ["--print-policy-string", "--policy", preset])[1].decode().strip()
        policies[preset] = text_policy.Policy.parse(pinned)
    cap = 1 << 20
    options = text_policy.Options(input_bytes=cap, output_bytes=4 * cap, storage_bytes=72 * cap + 65536)
    out_dir = args.root / "values"
    out_dir.mkdir(parents=True, exist_ok=True)
    for member in sorted((m for m in sources["candidate"] if "step" in m), key=lambda m: m["step"]):
        name = clone_name(member["url"])
        if args.only and name not in args.only:
            continue
        clone, commit = args.root / "clones" / f"{name}.git", member["measured"]
        occurrences = {}
        counts = Counter()
        blobs = Blobs(clone)
        for mode, sha, path in tree_entries(clone, commit):
            shown = path.decode("utf-8", "backslashreplace")
            chosen = value_kind(shown)
            if mode not in ("100644", "100755") or not chosen:
                continue
            data = blobs.get(sha)
            try:
                text = data.decode("utf-8") if data else None
            except UnicodeDecodeError:
                text = None
            if text is None:
                counts["files not UTF-8 or missing"] += 1
                continue
            counts[f"files: {chosen[1]}"] += 1
            for line, value, inventory in extract_values(chosen[0], text):
                kind = "character inventory" if inventory else chosen[1]
                counts[f"values: {kind}"] += 1
                occurrences.setdefault(value, []).append((kind, shown, line))
        blobs.close()
        groups = {}
        for value, places in occurrences.items():
            for preset, policy in policies.items():
                try:
                    result = policy.admit(value, options)
                except text_policy.TextPolicyError as error:
                    findings = [("error", str(error.kind) if hasattr(error, "kind") else "error", None)]
                else:
                    if isinstance(result, text_policy.Refused):
                        findings = [("refused", v["reason"].get("rule") or v["reason"].get("kind"),
                                     v["location"].get("span")) for v in result.violations]
                    else:
                        findings = [("repaired", r["rule"], r["source"].get("span")) for r in result.repairs]
                for decision, rule, span in {(d, r, tuple(sp) if sp else None) for d, r, sp in findings}:
                    at = span[0] if span else 0
                    script = context_script(value, at) if value and at < len(value) else "unknown"
                    what = ""
                    if span and span[1] - span[0] == 1 and at < len(value):
                        what = "U+%04X" % ord(value[at])
                    key = (preset, decision, rule, what, script, places[0][0])
                    group = groups.setdefault(key, {"distinct_values": 0, "occurrences": 0, "examples": []})
                    group["distinct_values"] += 1
                    group["occurrences"] += len(places)
                    if len(group["examples"]) < 3:
                        kind, path, line = places[0]
                        group["examples"].append({"value": value, "path": path, "line": line, "kind": kind})
        rows = [{"policy": k[0], "decision": k[1], "rule": k[2], "scalar": k[3], "script": k[4],
                 "kind": k[5], **g}
                for k, g in groups.items()]
        rows.sort(key=lambda r: (r["policy"], r["decision"], -r["distinct_values"]))
        summary = {"member": name, "commit": commit, "distinct_values": len(occurrences),
                   "counts": dict(counts), "groups": rows}
        (out_dir / f"{name}.json").write_text(json.dumps(summary, indent=1, ensure_ascii=True) + "\n")
        print(name, len(occurrences), dict(counts), flush=True)


def controls(args):
    """Check that this checkout's build still finds each real defect sources.toml lists as a
    positive control. It checks the build, not a measurement, so it takes any commit."""
    with open(args.sources, "rb") as file:
        sources = tomllib.load(file)
    binary = build()
    missing = 0
    for control in sources["control"]:
        clone = args.root / "clones" / f"{clone_name(control['url'])}.git"
        data = git(clone, "cat-file", "blob", f"{control['commit']}:{control['path']}")
        line = control["line"]
        if control.get("line_only"):
            # A field check of a whole data file stops listing after its first violations,
            # so a value deep in the file is checked as its own line.
            data, line = data.split(b"\n")[line - 1].strip(), 1
        check = [] if control["check"] == "review" else ["--policy", control["check"]]
        proc = subprocess.run([binary, *check, "--format", "json", "--findings", "100000",
                               "--stdin-filename", control["path"], "-"], input=data, capture_output=True)
        doc = json.loads(proc.stdout)
        if "review" in doc:
            places = [(item["line"], [sc["scalar"] for sc in item["scalars"]["items"]] +
                       [odd["scalar"] for odd in ((item.get("word") or {}).get("odd") or {}).get("items", [])])
                      for item in doc["review"]["locations"]["items"]]
        else:
            # Each violation's span gives the scalars it covers, a word for a mixed-script word.
            # A streamed check gives each violation its byte span, from which the line follows.
            places = [(v.get("line") or data[:v["location"]["span"][0]].count(b"\n") + 1,
                       [ord(ch) for ch in data[slice(*v["location"]["span"])]
                                       .decode("utf-8", "replace")])
                      for v in doc.get("refusal", {}).get("violations", {}).get("items", [])
                      if v.get("location", {}).get("span")]
        scalar = int(control["scalar"].removeprefix("U+"), 16)
        found = any(at == line and scalar in scalars for at, scalars in places)
        missing += not found
        print(f"{'found' if found else 'MISSING'}: {control['what']} "
              f"({control['url'].removesuffix('.git')} {control['path']}:{control['line']}, {control['check']})")
    if missing:
        raise SystemExit(f"{missing} positive controls not found")


ANY_VERSION = "allow building a commit other than the one sources.toml pins under text_inspect"


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="operation", required=True)
    p = sub.add_parser("run", help="clone and check every member of sources.toml")
    p.add_argument("--sources", required=True, type=Path)
    p.add_argument("--root", required=True, type=Path)
    p.add_argument("--only", action="append", help="a clone name; repeat for several")
    p.add_argument("--scan-only", action="store_true", help="scan the pinned trees, without replays")
    p.add_argument("--replay-only", action="store_true", help="replay the commits, without scanning pinned trees")
    p.add_argument("--force", action="store_true", help="rerun even when finished results exist")
    p.add_argument("--allow-any-version", action="store_true", help=ANY_VERSION)
    p = sub.add_parser("findings", help="group the refused places of a run for review")
    p.add_argument("--sources", required=True, type=Path)
    p.add_argument("--root", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    p = sub.add_parser("tables", help="replace the evidence page's tables with a run's results")
    p.add_argument("--sources", required=True, type=Path)
    p.add_argument("--root", required=True, type=Path)
    p.add_argument("--page", required=True, type=Path)
    p.add_argument("--min-values", type=int, default=20, help="smallest group the values table lists")
    p.add_argument("--classes", type=Path, default=Path(__file__).resolve().parent / "classes.toml",
                   help="the disposition of each kind of refused place")
    p = sub.add_parser("values", help="admit the extracted values of the Unicode members")
    p.add_argument("--sources", required=True, type=Path)
    p.add_argument("--root", required=True, type=Path)
    p.add_argument("--only", action="append")
    p.add_argument("--allow-any-version", action="store_true", help=ANY_VERSION)
    p = sub.add_parser("controls", help="check that the real defects listed in sources.toml are found")
    p.add_argument("--sources", required=True, type=Path)
    p.add_argument("--root", required=True, type=Path)
    p = sub.add_parser("accommodate", help="replay a member's refused commits under a .text-policy "
                       "and plant a defect under each of its path lines")
    p.add_argument("--sources", required=True, type=Path)
    p.add_argument("--root", required=True, type=Path)
    p.add_argument("--only", required=True, help="the member's clone name")
    p.add_argument("--policy-file", required=True, type=Path)
    p.add_argument("--page", type=Path, help="write the result into the page's WITNESS block for the file")
    p.add_argument("--classes", type=Path, default=Path(__file__).resolve().parent / "classes.toml")
    p.add_argument("--allow-any-version", action="store_true", help=ANY_VERSION)
    p = sub.add_parser("select")
    p.add_argument("--sources", required=True, type=Path)
    p.add_argument("--measured", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    p = sub.add_parser("measure")
    p.add_argument("--clone", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--commit", required=True)
    args = parser.parse_args()
    {"measure": measure, "select": select, "run": run, "findings": findings, "tables": tables, "values": values, "controls": controls,
     "accommodate": accommodate}[args.operation](args)


if __name__ == "__main__":
    main()
