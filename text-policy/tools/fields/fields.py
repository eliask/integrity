"""Measure what each field policy does to real values of that field.

Run from the repository root. Once, on a connected machine, fetch the pinned sources into the
hash-keyed cache and install the locked parquet reader for the container:

    uv run --no-project python -I text-policy/tools/fields/fields.py fetch --cache DIR

Then, offline (run builds text-inspect from this checkout first):

    uv run --offline --no-project python -I text-policy/tools/fields/fields.py run --cache DIR \\
        --repo-corpus DIR

run verifies the cache, then reads the downloads only inside a Podman container with no
network (inner.py), with the archives, the repo corpus and this checkout mounted read-only.
The container samples each field, checks every sample with the text-inspect built from this
checkout under the field's policies and the review, gives every refusal and repair a
disposition from dispositions.toml, and writes target/fields/work/summary.json. run then copies
the summary beside the evidence page and rewrites the page's tables. It fails while any
refusal or repair class has no disposition (target/fields/work/unassigned.txt lists them;
target/fields/work/findings/ shows each refused or repaired sample, escaped, for reading).
Samples and per-sample results stay under target/fields/work: Enron and WildChat carry
personal data, so only counts leave it.

    ... tables     rewrites the page's tables from the committed summary
"""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib
import urllib.request

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SOURCES = HERE / "sources.toml"
DISPOSITIONS = HERE / "dispositions.toml"
REPO_MANIFEST = HERE.parent / "repo-corpus/sources.toml"
WORK = ROOT / "target/fields/work"
SITE = ROOT / "target/fields/site"
INSPECTOR = ROOT / "target/release/text-inspect"
PAGE = ROOT / "text-policy/docs/evidence/corpus/fields.md"
SUMMARY = ROOT / "text-policy/docs/evidence/corpus/fields.summary.json"
CHUNK = 1 << 20


def load_sources():
    with open(SOURCES, "rb") as file:
        return tomllib.load(file)


def digest(path):
    h, size = hashlib.sha256(), 0
    with open(path, "rb") as file:
        while chunk := file.read(CHUNK):
            h.update(chunk)
            size += len(chunk)
    return size, h.hexdigest()


def verify(cache, source):
    path = cache / source["sha256"]
    if not path.exists():
        return False
    got = digest(path)
    if got != (source["size"], source["sha256"]):
        raise SystemExit(f"{path}: {got[0]} bytes, SHA-256 {got[1]}; sources.toml pins "
                         f"{source['size']} bytes. Refusing to use or replace it.")
    return True


def download(cache, source):
    for url in source["urls"]:
        if not url.startswith("https://"):
            raise SystemExit(f"refusing non-HTTPS URL {url}")
        part = tempfile.NamedTemporaryFile(dir=cache, prefix=".fetch-", delete=False)
        h, got = hashlib.sha256(), 0
        try:
            with part, urllib.request.urlopen(url, timeout=120) as response:
                while chunk := response.read(CHUNK):
                    got += len(chunk)
                    if got > source["size"]:
                        raise ValueError(f"more than the pinned {source['size']} bytes")
                    h.update(chunk)
                    part.write(chunk)
            if (got, h.hexdigest()) != (source["size"], source["sha256"]):
                raise ValueError(f"got {got} bytes, SHA-256 {h.hexdigest()}")
        except (OSError, ValueError, http.client.HTTPException) as error:
            os.unlink(part.name)
            print(f"{url}: {error}", file=sys.stderr)
            continue
        os.replace(part.name, cache / source["sha256"])
        print(f"{source['id']}: fetched from {url} and verified, {got} bytes")
        return
    raise SystemExit(f"{source['id']}: no location supplied the pinned bytes")


def fetch(args):
    cache = Path(args.cache)
    cache.mkdir(parents=True, exist_ok=True)
    for source in load_sources()["source"]:
        if "sha256" not in source:
            continue
        if verify(cache, source):
            print(f"{source['id']}: verified, {source['size']} bytes")
        else:
            download(cache, source)
    container = load_sources()["container"]
    subprocess.run(["podman", "pull", container["image"]], check=True)
    # The parquet reader, wheels only, at the hashes uv.lock pins, for the container's Python.
    requirements = subprocess.run(
        ["uv", "export", "--project", str(HERE), "--frozen", "--no-emit-project", "--format",
         "requirements-txt"], check=True, capture_output=True).stdout
    with tempfile.NamedTemporaryFile("wb", suffix=".txt", dir=ROOT / "target") as req:
        req.write(requirements)
        req.flush()
        subprocess.run(["uv", "pip", "install", "--target", str(SITE), "--python-version",
                        container["python"], "--python-platform", container["platform"],
                        "--only-binary", ":all:", "--require-hashes", "--no-deps", "-r", req.name],
                       check=True)


def run(args):
    cache = Path(args.cache).resolve()
    sources = load_sources()
    for source in sources["source"]:
        if "sha256" in source and not verify(cache, source):
            raise SystemExit(f"{source['id']}: {cache / source['sha256']} missing; run fetch")
    # Build here rather than trust an existing binary: a stale one gives stale verdicts silently.
    subprocess.run(["cargo", "build", "--release", "--locked", "--offline", "-p", "text-policy",
                    "--bin", "text-inspect"], cwd=ROOT, check=True)
    WORK.mkdir(parents=True, exist_ok=True)
    container = sources["container"]
    command = [
        "podman", "run", "--rm", "--network=none", "--cap-drop=all",
        "--security-opt", "no-new-privileges", "--read-only", "--tmpfs", "/tmp:rw,size=8g",
        "--userns=keep-id", "--user", f"{os.getuid()}:{os.getgid()}",
        "-v", f"{ROOT}:/src:ro", "-v", f"{cache}:/cache:ro",
        "-v", f"{Path(args.repo_corpus).resolve()}:/repo-corpus:ro",
        "-v", f"{SITE}:/site:ro", "-v", f"{WORK}:/work:rw",
        container["image"],
        "python3", "-I", "/src/text-policy/tools/fields/inner.py", args.step,
        "--sources", "/src/text-policy/tools/fields/sources.toml",
        "--dispositions", "/src/text-policy/tools/fields/dispositions.toml",
        "--cache", "/cache", "--repo-corpus", "/repo-corpus",
        "--repo-manifest", "/src/text-policy/tools/repo-corpus/sources.toml",
        "--text-inspect", "/src/target/release/text-inspect", "--site", "/site", "--work", "/work",
    ]
    status = subprocess.run(command).returncode
    if status:
        raise SystemExit(f"container step {args.step} failed with status {status}")
    if args.step in ("all", "aggregate"):
        SUMMARY.write_text((WORK / "summary.json").read_text())
        tables(args)


# ---------------------------------------------------------------- the page's tables

def per_thousand(count, total):
    if not count:
        return "·"
    value = 1000 * count / total
    if value < 0.1:
        return f"{value:.2f}"
    return f"{value:.1f}" if value < 10 else f"{value:.0f}"


def by_count(counts):
    return sorted(counts.items(), key=lambda item: (-item[1], item[0]))


def table(header, rows, text_columns=1):
    """A Markdown table: the first text_columns left-aligned, the counts after them right-aligned."""
    out = ["| " + " | ".join(header) + " |",
           "| " + " | ".join(["---"] * text_columns + ["---:"] * (len(header) - text_columns)) + " |"]
    out += ["| " + " | ".join(row) + " |" for row in rows]
    return "\n".join(out)


def render(summary):
    fields = summary["fields"]
    disp = {d["id"]: d for d in summary["dispositions"]}
    blocks = {}
    rows = []
    for field, data in fields.items():
        for name, stats in data["policies"].items():
            n = stats["checked"]
            rows.append([f"{field}", f"`{stats['short']}`", str(n), per_thousand(stats["pass"], n),
                         per_thousand(stats["repair"], n), per_thousand(stats["refuse"], n)])
    blocks["outcomes"] = table(["Field", "Policy", "Samples", "Unchanged", "Repaired", "Refused"], rows, 2)
    blocks["review"] = review_table(fields)
    for field, data in fields.items():
        lines = []
        for name, stats in data["policies"].items():
            n = stats["checked"]
            items = [("Unchanged", stats["pass"]), ("Repaired", stats["repair"]), ("Refused", stats["refuse"])]
            items += [(f"repaired by `{r}`", c) for r, c in by_count(stats["repairs"])]
            items += [(f"refused by `{r}`", c) for r, c in by_count(stats["refusals"])]
            lines.append(f"`{stats['short']}`, {n} samples:\n")
            lines.append(table(["Outcome", "Samples", "Per thousand"],
                               [[label, str(c), per_thousand(c, n)] for label, c in items]))
            lines.append("")
            drows = [[f"`{d}`", "refused" if disp[d]["outcome"] == "refuse" else "repaired", disp[d]["kind"], str(c)]
                     for d, c in sorted(stats["dispositions"].items(),
                                        key=lambda item: (disp[item[0]]["outcome"] != "refuse", -item[1], item[0]))]
            if drows:
                lines.append(table(["Disposition", "Samples", "Kind", "Count"], drows, 3))
                lines.append("")
            if len(stats["by_source"]) > 1:
                srows = [[f"`{src}`", str(b["checked"]), per_thousand(b["pass"], b["checked"]),
                          per_thousand(b["repair"], b["checked"]), per_thousand(b["refuse"], b["checked"])]
                         for src, b in sorted(stats["by_source"].items())]
                lines.append(table(["Source", "Samples", "Unchanged", "Repaired", "Refused"], srows))
                lines.append("")
        blocks[f"field-{field}"] = "\n".join(lines).rstrip()
    return blocks


def review_table(fields):
    rows = []
    for field, data in fields.items():
        n = data["samples"]
        warned = data["review"]["outcomes"].get("attention", 0)
        top = ", ".join(f"`{r}` {c}" for r, c in by_count(data["review"]["warnings"])[:3]) or "none"
        rows.append([field, top, str(n), per_thousand(warned, n)])
    return table(["Field", "Most frequent warnings", "Samples", "Warned"], rows, 2)


def tables(_args=None):
    summary = json.loads(SUMMARY.read_text())
    page = PAGE.read_text()
    for name, body in render(summary).items():
        pattern = re.compile(rf"(<!-- BEGIN TABLE: {re.escape(name)} -->\n).*?(<!-- END TABLE: {re.escape(name)} -->)",
                             re.S)
        if not pattern.search(page):
            raise SystemExit(f"{PAGE}: no table markers for {name}")
        page = pattern.sub(lambda m: m[1] + body + "\n" + m[2], page)
    PAGE.write_text(page)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("fetch")
    p.add_argument("--cache", default=str(ROOT / "target/fields/sha256"))
    p = sub.add_parser("run")
    p.add_argument("--cache", default=str(ROOT / "target/fields/sha256"))
    p.add_argument("--repo-corpus", required=True, help="the repo corpus root, holding clones/")
    p.add_argument("--step", default="all", choices=["all", "extract", "evaluate", "aggregate"])
    sub.add_parser("tables")
    args = parser.parse_args()
    {"fetch": fetch, "run": run, "tables": tables}[args.command](args)


if __name__ == "__main__":
    main()
