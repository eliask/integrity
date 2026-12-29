"""The part of the fields tool that reads downloaded data. fields.py runs it inside a Podman
container with no network, the archives mounted read-only:

    python3 -I inner.py --sources sources.toml --dispositions dispositions.toml --cache /cache \
        --repo-corpus /repo-corpus --repo-manifest repo-sources.toml --text-inspect BIN \
        --site /site --work /work

It samples every field (extract), checks every sample with text-inspect under the field's
policies and the review (evaluate), assigns every refusal and repair a disposition, and writes
/work/summary.json, the aggregate fields.py turns into the evidence page. Samples, per-sample
results and findings for reading stay under /work, which is target/fields/work on the host.
"""

import argparse
from collections import Counter, defaultdict
import email
import email.header
import email.policy
import gzip
import hashlib
import heapq
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unicodedata
import xml.etree.ElementTree as ET

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import sevenzip  # noqa: E402

SEED = "fields-corpus-1"
INPUT_BYTES = 8388608
GIT_ENV = dict(os.environ, GIT_OPTIONAL_LOCKS="0", GIT_NO_LAZY_FETCH="1", GIT_TERMINAL_PROMPT="0",
               GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1")

# Per field: the policies it is checked under, as (name, short form, subset). A subset names
# the samples a policy applies to; None is every sample.
FIELDS = {
    "person-name": [("label", "label:any:graphemes=1..128", None),
                    ("label-latin", "label:latin-text:graphemes=1..128", "latin")],
    "email-display-name": [("label", "label:any:graphemes=..64", None)],
    "email-subject": [("label", "label:any:graphemes=..200", None)],
    "email-body": [("prose", "prose:any:line-end-whitespace=permit", None)],
    "comment": [("prose", "prose:any:line-end-whitespace=permit", None)],
    "post-body": [("prose", "prose:any:line-end-whitespace=permit", None)],
    "post-title": [("label", "label:any:graphemes=1..200,styled-alphanumerics=permit", None)],
    "commit-subject": [("label", "label:any", None)],
    "commit-message": [("prose", "prose:any", None)],
    "filename": [("label", "label:any", None)],
    "postal-address": [("prose", "prose:any:graphemes=1..500", None)],
    "llm-user-turn": [("source", "source:any", None)],
}


def score(*parts):
    """The sampling key: SHA-256 of the seed and the record's stable key."""
    digest = hashlib.sha256("\0".join((SEED, *map(str, parts))).encode("utf-8", "surrogatepass"))
    return digest.digest()


class BottomK:
    """Keep the k records with the lowest score: a seeded uniform sample, independent of order."""

    def __init__(self, k):
        self.k, self.heap, self.kept = k, [], set()

    def offer(self, key, record):
        """Offer a record; a key already kept (a duplicate) is passed over."""
        s = score(*key)
        if s in self.kept:
            return
        if len(self.heap) < self.k:
            heapq.heappush(self.heap, (_Neg(s), record))
            self.kept.add(s)
        elif s < self.heap[0][0].value:
            old, _ = heapq.heapreplace(self.heap, (_Neg(s), record))
            self.kept.discard(old.value)
            self.kept.add(s)

    def records(self):
        return [r for _, r in sorted(self.heap, key=lambda item: item[0].value)]


class _Neg:
    __slots__ = ("value",)

    def __init__(self, value):
        self.value = value

    def __lt__(self, other):
        return self.value > other.value


def value(data, **meta):
    """A sample: the exact bytes (as text when valid UTF-8) and what it came from."""
    if isinstance(data, str):
        data = data.encode("utf-8", "surrogatepass")
    try:
        return {"text": data.decode("utf-8"), **meta}
    except UnicodeDecodeError:
        return {"hex": data.hex(), **meta}


def sample_bytes(sample):
    return bytes.fromhex(sample["hex"]) if "hex" in sample else sample["text"].encode("utf-8")


# ---------------------------------------------------------------- extraction, one per source

def letters_latin(text):
    letters = [c for c in text if unicodedata.category(c).startswith("L")]
    return bool(letters) and all(unicodedata.name(c, "").startswith("LATIN") for c in letters)


def extract_names(path, cfg):
    """ParaNames rows of type PER: per language, a seeded sample of labels."""
    per_language = defaultdict(lambda: BottomK(cfg["per_language"]))
    totals = Counter()
    with gzip.open(path, "rb") as file:
        header = file.readline().rstrip(b"\n").split(b"\t")
        if header != [b"wikidata_id", b"eng", b"label", b"language", b"type"]:
            raise SystemExit(f"paranames: unexpected header {header}")
        for line in file:
            parts = line.rstrip(b"\n").split(b"\t")
            if len(parts) != 5 or parts[4] != b"PER":
                continue
            qid, _eng, label, language, _type = parts
            language = language.decode("ascii", "replace")
            totals[language] += 1
            per_language[language].offer((qid.decode("ascii", "replace"), language),
                                         {"label": label, "qid": qid.decode("ascii", "replace")})
    languages = sorted(lang for lang, n in totals.items() if n >= cfg["min_language_labels"])
    samples = []
    for language in languages:
        records = per_language[language].records()
        decoded = [r["label"].decode("utf-8", "replace") for r in records]
        latin_share = sum(letters_latin(t) for t in decoded) / len(decoded)
        for record in records:
            samples.append(value(record["label"], id=f"{language}/{record['qid']}", language=language,
                                 latin=latin_share >= cfg["latin_share"]))
    meta = {"languages": len(languages), "per_language": cfg["per_language"],
            "per_rows_in_sampled_languages": sum(totals[lang] for lang in languages),
            "latin_languages": sorted({s["language"] for s in samples if s["latin"]})}
    return {"person-name": samples}, meta


def decode_mail(raw, charset):
    """Bytes of a header or body as the writer's text: ASCII, else UTF-8, else the declared
    charset, else Windows-1252, which Enron's Outlook clients wrote."""
    if raw.isascii():
        return raw.decode("ascii"), "ascii"
    for name in ("utf-8", charset, "cp1252"):
        if not name:
            continue
        try:
            return raw.decode(name), name
        except (UnicodeDecodeError, LookupError):
            continue
    return raw.decode("latin-1"), "latin-1"


def header_text(message, name):
    raw = message.get(name)
    if raw is None:
        return None
    if isinstance(raw, email.header.Header):
        raw = str(raw)
    try:
        return str(email.header.make_header(email.header.decode_header(raw)))
    except (UnicodeDecodeError, LookupError, email.errors.HeaderParseError):
        return raw


def display_name(x_from):
    """The display name in an Enron X-From value: the text before an address in angle
    brackets, without its quotes; None for a bare address, which has no display name."""
    name = x_from.split("<", 1)[0] if "<" in x_from else x_from
    name = name.strip()
    if len(name) >= 2 and name[0] == name[-1] == '"':
        name = name[1:-1]
    if not name or ("@" in name and " " not in name):
        return None
    return name


def extract_enron(path, cfg):
    """Messages of the CMU Enron corpus, one per Message-ID: a seeded sample; from each, the
    X-From display name, the subject and the body."""
    sample = BottomK(cfg["messages"])
    members = 0
    with tarfile.open(path, "r|gz") as archive:
        for member in archive:
            if not member.isfile():
                continue
            members += 1
            data = archive.extractfile(member).read()
            head = data.split(b"\r\n\r\n", 1)[0] if b"\r\n\r\n" in data[:20000] else data.split(b"\n\n", 1)[0]
            match = re.search(rb"(?mi)^Message-ID:\s*(\S+)", head)
            if not match:
                continue
            sample.offer((match[1].decode("ascii", "replace"),), {"name": member.name, "data": data})
    out = defaultdict(list)
    decodings = Counter()
    for record in sample.records():
        message = email.message_from_bytes(record["data"], policy=email.policy.compat32)
        mid = message.get("Message-ID", "").strip()
        key = hashlib.sha256(mid.encode()).hexdigest()[:16]
        charset = message.get_content_charset()
        for field, header in (("email-display-name", "X-From"), ("email-subject", "Subject")):
            raw = message.get(header)
            if raw is None:
                continue
            raw_bytes = raw.encode("utf-8", "surrogateescape") if isinstance(raw, str) else bytes(raw)
            # Unfold a folded header as RFC 5322 says: delete each line break that whitespace
            # continues. folds keeps where, so a disposition can tell the folder's spaces
            # from the writer's.
            folds, unfolded, last = [], bytearray(), 0
            for match in re.finditer(rb"\r?\n(?=[ \t])", raw_bytes):
                unfolded += raw_bytes[last:match.start()]
                folds.append(len(unfolded))
                last = match.end()
            raw_bytes = bytes(unfolded + raw_bytes[last:])
            text, used = decode_mail(raw_bytes, charset)
            if header == "Subject" and "=?" in text:
                text = header_text(message, header) or text
            if header == "X-From":
                text = display_name(text)
                if text is None:
                    continue
            decodings[used] += 1
            out[field].append(value(text, id=key, decoding=used, **({"folds": folds} if folds and header == "Subject" else {})))
        if message.is_multipart():
            parts = [p for p in message.walk() if p.get_content_type() == "text/plain"]
            payload = parts[0].get_payload(decode=True) if parts else None
        else:
            payload = message.get_payload(decode=True)
        if payload is not None:
            text, used = decode_mail(payload, charset)
            decodings[used] += 1
            out["email-body"].append(value(text, id=key, decoding=used))
    return dict(out), {"tar_files": members, "messages": cfg["messages"], "decodings": dict(decodings)}


def extract_stackexchange(path, cfg, site):
    """Comments (Comments.xml Text), first post bodies (PostHistory type 2, the Markdown the
    writer submitted) and first titles (type 1) of one site: seeded samples by row Id."""
    archive = sevenzip.Archive(path)
    comments, bodies, titles = (BottomK(cfg["per_site"]) for _ in range(3))
    counts = Counter()
    for member, handle in (("Comments.xml", "comment"), ("PostHistory.xml", "history")):
        stream = sevenzip.ChunkFile(archive.open_member(member))
        for _event, element in ET.iterparse(stream, events=("end",)):
            if element.tag != "row":
                continue
            row_id = element.get("Id")
            text = element.get("Text")
            if text is not None:
                if handle == "comment":
                    counts["comments"] += 1
                    comments.offer((site, "comment", row_id), (row_id, text))
                else:
                    kind = element.get("PostHistoryTypeId")
                    if kind == "2":
                        counts["bodies"] += 1
                        bodies.offer((site, "body", row_id), (row_id, text))
                    elif kind == "1":
                        counts["titles"] += 1
                        titles.offer((site, "title", row_id), (row_id, text))
            element.clear()
    out = {}
    for field, keeper in (("comment", comments), ("post-body", bodies), ("post-title", titles)):
        out[field] = [value(text, id=f"{site}/{row_id}", site=site) for row_id, text in keeper.records()]
    return out, {"site": site, "rows": dict(counts), "per_site": cfg["per_site"]}


def git(clone, *args):
    return subprocess.run(["git", "-C", str(clone), *args], env=GIT_ENV, check=True,
                          capture_output=True).stdout


def commit_message(raw):
    """The message bytes of a raw commit object, decoded from its encoding header if any."""
    head, _, message = raw.partition(b"\n\n")
    match = re.search(rb"(?m)^encoding (\S+)$", head)
    if match:
        try:
            return message.decode(match[1].decode("ascii")).encode("utf-8"), match[1].decode("ascii")
        except (LookupError, UnicodeDecodeError):
            return message, "undecodable " + match[1].decode("ascii", "replace")
    return message, None


def cat_objects(clone, shas):
    proc = subprocess.run(["git", "-C", str(clone), "cat-file", "--batch"], env=GIT_ENV, check=True,
                          input="".join(s + "\n" for s in shas).encode(), capture_output=True)
    data, pos, out = proc.stdout, 0, {}
    for sha in shas:
        end = data.index(b"\n", pos)
        header = data[pos:end].split()
        if header[1] == b"missing":
            pos = end + 1
            continue
        size = int(header[2])
        out[sha] = data[end + 1:end + 1 + size]
        pos = end + 1 + size + 1
    return out


def clone_name(url):
    return url.removeprefix("https://").removesuffix(".git").removeprefix("github.com/").replace("/", "_")


def extract_repos(root, manifest, cfg):
    """Commit messages and file names of the repo corpus: each flagship's non-merge commits
    OLD..NEW and file names at NEW; each Unicode-spanning member's non-merge commits since
    replay_since and file names at its measured commit."""
    members = []
    for item in manifest["flagship"]:
        members.append((clone_name(item["url"]), [f"{item['old']['commit']}..{item['new']['commit']}"],
                        item["new"]["commit"], cfg["commits_per_flagship"], "flagship"))
    for item in manifest["candidate"]:
        if "step" in item:
            members.append((clone_name(item["url"]), [f"--since={manifest['run']['replay_since']}",
                                                       item["measured"]],
                            item["measured"], cfg["commits_per_unicode_member"], "unicode"))
    out = defaultdict(list)
    meta = []
    for name, revs, tree, k, kind in members:
        clone = root / "clones" / f"{name}.git"
        shas = git(clone, "rev-list", "--no-merges", *revs).decode().split()
        keeper = BottomK(k)
        for sha in shas:
            keeper.offer((name, sha), sha)
        chosen = keeper.records()
        objects = cat_objects(clone, chosen)
        encodings = Counter()
        for sha in chosen:
            message, encoding = commit_message(objects[sha])
            encodings[encoding or "utf-8 (none declared)"] += 1
            out["commit-message"].append(value(message, id=f"{name}/{sha[:12]}", repo=name, group=kind))
            subject = message.split(b"\n", 1)[0]
            out["commit-subject"].append(value(subject, id=f"{name}/{sha[:12]}", repo=name, group=kind))
        names = set()
        for path in git(clone, "ls-tree", "-r", "-z", "--name-only", "--full-tree", tree).split(b"\0"):
            if path:
                names.add(path.rsplit(b"/", 1)[-1])
        files = BottomK(cfg["filenames_per_repo"])
        for base in names:
            files.offer((name, base.hex()), base)
        for base in files.records():
            out["filename"].append(value(base, id=f"{name}/{base.hex()[:24]}", repo=name, group=kind))
        meta.append({"repo": name, "group": kind, "commits": len(shas), "sampled_commits": len(chosen),
                     "distinct_file_names": len(names), "encodings": dict(encodings)})
    return dict(out), {"members": meta}


def yaml_expected(text):
    """The `expected:` value of each document of an address-formatting test case file: a
    literal block (|) or a quoted or plain one-line scalar. Enough YAML for these files."""
    values = []
    for document in re.split(r"(?m)^---\s*$", text):
        lines = document.split("\n")
        for i, line in enumerate(lines):
            match = re.match(r"expected:\s*(.*)$", line)
            if not match:
                continue
            rest = match[1].strip()
            if rest.startswith("|"):
                block = []
                for following in lines[i + 1:]:
                    if following.strip() and not following.startswith((" ", "\t")):
                        break
                    block.append(following)
                while block and not block[-1].strip():
                    block.pop()
                indent = min(len(b) - len(b.lstrip(" ")) for b in block if b.strip())
                values.append("\n".join(b[indent:] for b in block))
            elif rest.startswith('"'):
                values.append(json.loads(rest))
            elif rest.startswith("'"):
                values.append(rest[1:-1].replace("''", "'"))
            else:
                values.append(rest)
            break
    return values


def extract_addresses(path, cfg):
    """Every expected formatted address of address-formatting's per-country test cases."""
    out = []
    countries = 0
    with tarfile.open(path, "r:gz") as archive:
        for member in sorted(archive.getmembers(), key=lambda m: m.name):
            match = re.search(r"/testcases/countries/([^/]+)\.yaml$", member.name)
            if not match or not member.isfile():
                continue
            countries += 1
            text = archive.extractfile(member).read().decode("utf-8")
            for index, address in enumerate(yaml_expected(text)):
                out.append(value(address, id=f"{match[1]}/{index}", country=match[1]))
    return {"postal-address": out}, {"country_files": countries}


def extract_wildchat(path, cfg, site):
    """User turns of one WildChat-1M shard: a seeded sample of (conversation, turn)."""
    sys.path.insert(0, site)
    import pyarrow.parquet as pq  # noqa: PLC0415
    keeper = BottomK(cfg["turns"])
    turns = 0
    languages = Counter()
    table = pq.ParquetFile(path)
    for batch in table.iter_batches(columns=["conversation_hash", "conversation"], batch_size=2048):
        for conv_hash, conversation in zip(batch.column(0).to_pylist(), batch.column(1).to_pylist()):
            for index, turn in enumerate(conversation):
                if turn.get("role") != "user" or turn.get("content") is None:
                    continue
                turns += 1
                keeper.offer((conv_hash, index),
                             (conv_hash, index, turn["content"], turn.get("language") or "unknown"))
    out = []
    for conv_hash, index, content, language in keeper.records():
        languages[language] += 1
        out.append(value(content, id=f"{conv_hash[:16]}/{index}", language=language))
    return {"llm-user-turn": out}, {"user_turns": turns, "sampled": len(out),
                                    "languages": dict(languages.most_common(15))}


def extract(args, sources):
    samples, meta = defaultdict(list), {}
    for source in sources["source"]:
        path = Path(args.cache) / source["sha256"] if "sha256" in source else None
        reader = source["reader"]
        cfg = source.get("sample", {})
        print(f"extract: {source['id']}", file=sys.stderr, flush=True)
        if reader == "paranames":
            got, info = extract_names(path, cfg)
        elif reader == "enron":
            got, info = extract_enron(path, cfg)
        elif reader == "stackexchange":
            got, info = extract_stackexchange(path, cfg, source["site"])
        elif reader == "address-formatting":
            got, info = extract_addresses(path, cfg)
        elif reader == "wildchat":
            got, info = extract_wildchat(path, cfg, args.site)
        elif reader == "repo-corpus":
            with open(args.repo_manifest, "rb") as file:
                manifest = tomllib.load(file)
            got, info = extract_repos(Path(args.repo_corpus), manifest, cfg)
        else:
            raise SystemExit(f"unknown reader {reader}")
        for field, values in got.items():
            samples[field].extend(values)
        meta[source["id"]] = info
    samples_dir = Path(args.work) / "samples"
    samples_dir.mkdir(parents=True, exist_ok=True)
    for field, values in samples.items():
        with open(samples_dir / f"{field}.jsonl", "w", encoding="utf-8") as file:
            for item in values:
                file.write(json.dumps(item, ensure_ascii=True) + "\n")
    (Path(args.work) / "extract.json").write_text(json.dumps(meta, indent=1, sort_keys=True) + "\n")


# ---------------------------------------------------------------- evaluation

def subject_name(subject):
    kind = subject.get("kind")
    if kind == "rule":
        return subject["rule"].split("@")[0]
    rest = [str(v) for k, v in sorted(subject.items()) if k != "kind"]
    return ":".join([kind, *rest])


def violation_subject(reason):
    kind = reason.get("kind")
    if kind == "rule":
        return reason["rule"].split("@")[0]
    if kind == "repertoire":
        return "repertoire"
    if kind == "invalid_encoding":
        return "encoding"
    if kind == "limit":
        return ":".join(["limit", *(str(reason.get(k)) for k in ("unit", "direction"))])
    return kind


def scalars_in(data, span, limit=8):
    piece = data[span[0]:span[1]].decode("utf-8", "replace")
    return [ord(c) for c in piece[:limit]]


def in_code(data, offset):
    """Whether a byte offset of Markdown text lies in code: inside a fenced block, on a line
    indented by four spaces or a tab, or between backticks on its line. An approximation of
    CommonMark, enough to tell code from sentences."""
    before = data[:offset]
    fences = len(re.findall(rb"(?m)^[ ]{0,3}(```|~~~)", before))
    if fences % 2:
        return True
    start = before.rfind(b"\n") + 1
    line = before[start:]
    if line.startswith((b"    ", b"\t")):
        return True
    return line.count(b"`") % 2 == 1


MARKDOWN_FIELDS = {"comment", "post-body", "post-title", "llm-user-turn"}


def run_inspector(binary, args, paths, workdir):
    listing = workdir / "list"
    listing.write_bytes(b"".join(os.fsencode(p) + b"\0" for p in paths))
    proc = subprocess.run([binary, *args, "--files-from", str(listing), "--null", "--format", "jsonl",
                           "--jobs", str(os.cpu_count() or 1), "--input-bytes", str(INPUT_BYTES)],
                          capture_output=True)
    lines = proc.stdout.decode("utf-8").splitlines()
    if len(lines) != len(paths):
        raise SystemExit(f"text-inspect {args}: {len(lines)} results for {len(paths)} inputs: "
                         f"{proc.stderr.decode(errors='replace')[:500]}")
    return [json.loads(line) for line in lines]


def compact_admit(doc, data, markdown):
    outcome = doc.get("outcome")
    if outcome == "pass":
        changes = []
        for change in doc.get("changes", {}).get("items", []):
            changes.append({"rules": [r.split("@")[0] for r in change.get("rules", [])],
                            "removed": [ord(c) for c in change.get("removed", "")[:8]],
                            "replacement": [ord(c) for c in change.get("replacement", "")[:8]],
                            "original": change.get("original")})
        rules = sorted({r["rule"].split("@")[0] for r in doc.get("accepted", {}).get("repairs", [])})
        return {"outcome": "repair" if rules else "pass", "repairs": rules, "changes": changes[:40],
                "repair_count": doc.get("repair_count", 0)}
    if outcome == "refuse":
        refusal = doc["refusal"]
        violations = []
        for item in refusal.get("violations", {}).get("items", []):
            span = item.get("location", {}).get("span") or (item.get("location", {}).get("spans") or [[0, 0]])[0]
            violations.append({"subject": violation_subject(item["reason"]), "span": span,
                               "scalars": scalars_in(data, span), "line": item.get("line"),
                               "match": item["reason"].get("match", {}).get("kind"),
                               "context": ("code" if in_code(data, span[0]) else "text") if markdown else None})
        return {"outcome": "refuse", "stage": refusal.get("at", {}).get("stage"),
                "subjects": sorted({subject_name(c["subject"]) for c in refusal.get("counts", [])}),
                "violations": violations[:40]}
    return {"outcome": outcome or "error", "error": doc.get("error")}


def compact_review(doc):
    review = doc.get("review", {})
    return {"outcome": doc.get("outcome"),
            "reasons": {r["reason"].removeprefix("review:"): r["locations"] for r in review.get("reasons", [])},
            "warning_classes": [c["id"] for c in review.get("classes", []) if c.get("warning") and c.get("locations")],
            "locations": [{"reason": loc["reason"].removeprefix("review:"), "span": loc.get("span"),
                           "scalars": [s["scalar"] for s in loc.get("scalars", {}).get("items", [])[:8]],
                           "class": loc.get("class")}
                          for loc in review.get("locations", {}).get("items", [])[:40]]}


def evaluate(args):
    work = Path(args.work)
    results_dir = work / "results"
    results_dir.mkdir(parents=True, exist_ok=True)
    pins = {}
    for field, policies in FIELDS.items():
        samples_path = work / "samples" / f"{field}.jsonl"
        samples = [json.loads(line) for line in samples_path.read_text().splitlines()]
        print(f"evaluate: {field} ({len(samples)})", file=sys.stderr, flush=True)
        with tempfile.TemporaryDirectory(dir=args.scratch) as scratch:
            scratch = Path(scratch)
            paths, datas = [], []
            for index, sample in enumerate(samples):
                data = sample_bytes(sample)
                path = scratch / f"{index:07d}"
                path.write_bytes(data)
                paths.append(path)
                datas.append(data)
            per_sample = [{"id": s["id"], **{k: v for k, v in s.items() if k not in ("id", "text", "hex")},
                           "bytes": len(d)} for s, d in zip(samples, datas)]
            for name, short, subset in policies:
                pin = subprocess.run([args.text_inspect, "--print-policy-string", "--policy-string", short],
                                     capture_output=True, check=True).stdout.decode().strip()
                pins[short] = pin
                chosen = [i for i, s in enumerate(samples) if subset is None or s.get(subset)]
                docs = run_inspector(args.text_inspect, ["--policy-string", pin], [paths[i] for i in chosen],
                                     scratch)
                for i, doc in zip(chosen, docs):
                    per_sample[i][name] = compact_admit(doc, datas[i], field in MARKDOWN_FIELDS)
            docs = run_inspector(args.text_inspect, ["inspect"], paths, scratch)
            for i, doc in enumerate(docs):
                per_sample[i]["review"] = compact_review(doc)
        with open(results_dir / f"{field}.jsonl", "w") as file:
            for record in per_sample:
                file.write(json.dumps(record, ensure_ascii=True) + "\n")
    (work / "pins.json").write_text(json.dumps(pins, indent=1, sort_keys=True) + "\n")


# ---------------------------------------------------------------- dispositions and aggregate

def scalar_set(spec):
    out = set()
    for item in spec:
        if ".." in item:
            lo, hi = item.split("..")
            out.update(range(int(lo[2:], 16), int(hi[2:], 16) + 1))
        else:
            out.add(int(item[2:], 16))
    return out


def matches(entry, field, policy, outcome, subject, record, result):
    if field not in entry["fields"]:
        return False
    if entry.get("policy", policy) != policy or entry["outcome"] != outcome:
        return False
    if entry.get("rule", subject) != subject:
        return False
    if "group" in entry and record.get("group") != entry["group"] and record.get("site") != entry["group"]:
        return False
    if "decoding" in entry and record.get("decoding") not in entry["decoding"]:
        return False
    if "ids" in entry and record["id"] not in entry["ids"]:
        return False
    if entry.get("at_fold") and not any(
            v["subject"] == subject and any(v["span"][0] <= f <= v["span"][1] for f in record.get("folds", []))
            for v in result.get("violations", [])):
        return False
    found = set()
    if outcome == "refuse":
        relevant = [v for v in result["violations"] if v["subject"] == subject]
        if "context" in entry:
            relevant = [v for v in relevant if v.get("context") == entry["context"]]
            if not relevant:
                return False
        for v in relevant:
            found.update(v["scalars"])
    else:
        for change in result["changes"]:
            if subject in change["rules"]:
                found.update(change["removed"])
    if "scalars" in entry and not (found & scalar_set(entry["scalars"])):
        return False
    if "only_scalars" in entry and not found <= scalar_set(entry["only_scalars"]):
        return False
    return True


def aggregate(args):
    work = Path(args.work)
    with open(args.dispositions, "rb") as file:
        entries = tomllib.load(file)["disposition"]
    counts = {e["id"]: 0 for e in entries}
    fields_out = {}
    unassigned = []
    findings = work / "findings"
    findings.mkdir(exist_ok=True)
    for field, policies in FIELDS.items():
        records = [json.loads(line) for line in (work / "results" / f"{field}.jsonl").read_text().splitlines()]
        samples = {json.loads(line)["id"]: json.loads(line)
                   for line in (work / "samples" / f"{field}.jsonl").read_text().splitlines()}
        field_out = {"samples": len(records), "policies": {}, "review": {}}
        for name, short, _subset in policies:
            stats = {"short": short, "checked": 0, "pass": 0, "repair": 0, "refuse": 0, "error": 0,
                     "repairs": Counter(), "refusals": Counter(), "dispositions": Counter(), "by_source": {}}
            lines = []
            for record in records:
                result = record.get(name)
                if result is None:
                    continue
                stats["checked"] += 1
                outcome = result["outcome"] if result["outcome"] in ("pass", "repair", "refuse") else "error"
                stats[outcome] += 1
                source = record.get("site") or record.get("group")
                if source:
                    by = stats["by_source"].setdefault(source, {"checked": 0, "pass": 0, "repair": 0, "refuse": 0, "error": 0})
                    by["checked"] += 1
                    by[outcome] += 1
                if result["outcome"] == "refuse":
                    stats["refusals"].update(result["subjects"])
                    chosen = None
                    for entry in entries:
                        if any(matches(entry, field, name, "refuse", s, record, result) for s in result["subjects"]):
                            chosen = entry
                            break
                    if chosen is None:
                        unassigned.append((field, name, "refuse", record["id"], result["subjects"]))
                    else:
                        counts[chosen["id"]] += 1
                        stats["dispositions"][chosen["id"]] += 1
                    lines.append(finding_text(record, result, samples[record["id"]], chosen))
                elif result["outcome"] == "repair":
                    stats["repairs"].update(result["repairs"])
                    for rule in result["repairs"]:
                        chosen = next((e for e in entries if matches(e, field, name, "repair", rule, record, result)), None)
                        if chosen is None:
                            unassigned.append((field, name, "repair:" + rule, record["id"], result["repairs"]))
                        else:
                            counts[chosen["id"]] += 1
                            stats["dispositions"][chosen["id"]] += 1
                    lines.append(finding_text(record, result, samples[record["id"]], None))
            (findings / f"{field}.{name}.txt").write_text("".join(lines))
            field_out["policies"][name] = {k: (dict(v.most_common()) if isinstance(v, Counter) else v)
                                           for k, v in stats.items()}
        review = Counter()
        reasons = Counter()
        warnings = Counter()
        for record in records:
            r = record["review"]
            review[r["outcome"]] += 1
            reasons.update(r["reasons"].keys())
            # Classes 1 to 4 warn; typography and layout (5, 6) are notes.
            warnings.update({loc["reason"] for loc in r["locations"] if loc["class"] <= 4})
        field_out["review"] = {"outcomes": dict(review), "reasons": dict(reasons), "warnings": dict(warnings)}
        fields_out[field] = field_out
    summary = {"seed": SEED, "fields": fields_out,
               "dispositions": [{**{k: e[k] for k in ("id", "kind", "outcome", "note") if k in e}, "count": counts[e["id"]]}
                                for e in entries],
               "pins": json.loads((work / "pins.json").read_text()),
               "extract": json.loads((work / "extract.json").read_text())}
    (work / "summary.json").write_text(json.dumps(summary, indent=1, sort_keys=True) + "\n")
    with open(work / "unassigned.txt", "w") as file:
        for item in unassigned:
            file.write(json.dumps(item) + "\n")
    print(f"aggregate: {len(unassigned)} unassigned refusals and repair classes", file=sys.stderr)
    unused = [e["id"] for e in entries if counts[e["id"]] == 0]
    if unused:
        print(f"aggregate: dispositions matching nothing: {unused}", file=sys.stderr)
    return 1 if unassigned or unused else 0


def escape(text):
    out = []
    for c in text:
        if c == "\n":
            out.append("\\n")
        elif 0x20 <= ord(c) < 0x7F:
            out.append(c)
        else:
            out.append(f"\\u{{{ord(c):04X}}}")
    return "".join(out)


def describe(scalars):
    return " ".join(f"U+{s:04X} {unicodedata.name(chr(s), '?')}" for s in scalars)


def finding_text(record, result, sample, chosen):
    data = sample_bytes(sample)
    meta = {k: v for k, v in record.items() if k not in ("id", "review", "bytes") and not isinstance(v, dict)}
    head = f"== {record['id']} {meta} {result['outcome']} {result.get('subjects') or result.get('repairs')}"
    if chosen:
        head += f" -> {chosen['id']}"
    lines = [head]
    items = result.get("violations") or result.get("changes") or []
    for item in items[:6]:
        span = item.get("span") or item.get("original") or [0, 0]
        before = data[max(0, span[0] - 60):span[0]].decode("utf-8", "ignore")
        at = data[span[0]:span[1]].decode("utf-8", "replace")
        after = data[span[1]:span[1] + 60].decode("utf-8", "ignore")
        label = item.get("subject") or ",".join(item.get("rules", []))
        if item.get("context"):
            label += f" ({item['context']})"
        names = describe(item.get("scalars") or item.get("removed") or [])
        lines.append(f"   {label}: ...{escape(before)}[[{escape(at)}]]{escape(after)}... {names}")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("step", choices=["extract", "evaluate", "aggregate", "all"])
    parser.add_argument("--sources", required=True)
    parser.add_argument("--dispositions", required=True)
    parser.add_argument("--cache", required=True)
    parser.add_argument("--repo-corpus", required=True)
    parser.add_argument("--repo-manifest", required=True)
    parser.add_argument("--text-inspect", required=True)
    parser.add_argument("--site", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--scratch", default="/tmp")
    args = parser.parse_args()
    with open(args.sources, "rb") as file:
        sources = tomllib.load(file)
    if args.step in ("extract", "all"):
        extract(args, sources)
    if args.step in ("evaluate", "all"):
        evaluate(args)
    if args.step in ("aggregate", "all"):
        sys.exit(aggregate(args))


if __name__ == "__main__":
    main()
