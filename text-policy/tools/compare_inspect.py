#!/usr/bin/env python3
"""Compare two `text-inspect` binaries (and optionally two `text-policy-ffi` libraries) record by record.

Designed to be reusable across steps (e.g. step 5 review and step 6 admission): runs bounded
batches with timeouts, caps individual file sizes, never writes raw controls, invisibles or
direction characters to output (everything non-printable-ASCII is rendered as U+XXXX), and
groups exact JSON differences by signature.

Run offline with stdlib Python only:

    uv run --offline --no-project python -I text-policy/tools/compare_inspect.py --self-test
    uv run --offline --no-project python -I text-policy/tools/compare_inspect.py \
        --old /tmp/old/target/release/text-inspect \
        --new /work/target/release/text-inspect \
        --flores /corpora/flores-200/flores200_dataset \
        --repo-corpus-clones /corpora/repo-corpus/clones \
        --fixtures-root /work \
        --synthetic \
        --report-out /work/target/oracle/report.json
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from typing import Any, Callable, Iterable, Iterator

GIT_ENV = dict(
    os.environ,
    GIT_OPTIONAL_LOCKS="0",
    GIT_NO_LAZY_FETCH="1",
    GIT_TERMINAL_PROMPT="0",
    GIT_CONFIG_GLOBAL="/dev/null",
    GIT_CONFIG_NOSYSTEM="1",
)

MAX_EXAMPLES_PER_GROUP = 5
MAX_SAMPLE_CHARS = 220
MAX_DIFF_PATHS_PER_RECORD = 24
DEFAULT_MAX_BYTES = 1_048_576  # 1 MiB
DEFAULT_TIMEOUT = 120
DEFAULT_FINDINGS = 1000
DEFAULT_REPO_SAMPLE = 25_000

EDITION_ID = "u18.0.0-e18.0-cldr49-r1"


def escape_scalar(cp: int) -> str:
    return f"U+{cp:04X}"


def escape_text(text: str, limit: int | None = None) -> str:
    """Render printable ASCII literally; escape everything else as U+XXXX."""
    out: list[str] = []
    length = 0
    for ch in text:
        cp = ord(ch)
        if 0x20 <= cp <= 0x7E:
            token = ch
        else:
            token = f"<{escape_scalar(cp)}>"
        if limit is not None and length + len(token) > limit:
            out.append("...")
            break
        out.append(token)
        length += len(token)
    return "".join(out)


def escape_bytes(data: bytes, limit: int | None = None) -> str:
    """Render UTF-8 text safely as U+XXXX, or hex tokens for invalid UTF-8."""
    try:
        text = data.decode("utf-8", errors="strict")
    except UnicodeDecodeError:
        out: list[str] = []
        length = 0
        for b in data:
            token = f"\\x{b:02X}" if not (0x20 <= b <= 0x7E) else chr(b)
            if limit is not None and length + len(token) > limit:
                out.append("...")
                break
            out.append(token)
            length += len(token)
        return "".join(out)
    return escape_text(text, limit=limit)


def sanitize_value(val: Any) -> Any:
    """Recursively escape strings so no raw control/invisible/bidi char ever enters reports."""
    if isinstance(val, str):
        return escape_text(val)
    if isinstance(val, list):
        return [sanitize_value(v) for v in val]
    if isinstance(val, dict):
        return {str(k): sanitize_value(v) for k, v in val.items()}
    return val


def normalize_record(doc: dict[str, Any], logical_id: str) -> dict[str, Any]:
    """Replace only the transient temp path with the logical record ID."""
    normalized = dict(doc)
    if "path" in normalized:
        normalized["path"] = logical_id
    return normalized


def _normalize_path_pattern(path: str) -> str:
    """Collapse array indices in JSON paths for diff signature grouping."""
    out: list[str] = []
    i = 0
    while i < len(path):
        if path[i] == "[":
            end = path.find("]", i)
            if end != -1 and path[i + 1 : end].isdigit():
                out.append("[*]")
                i = end + 1
                continue
        out.append(path[i])
        i += 1
    return "".join(out)


def diff_values(
    old: Any,
    new: Any,
    path: str = "$",
    out: list[tuple[str, Any, Any]] | None = None,
    limit: int = MAX_DIFF_PATHS_PER_RECORD,
) -> list[tuple[str, Any, Any]]:
    """Collect exact differences between two JSON-compatible values."""
    if out is None:
        out = []
    if len(out) >= limit:
        return out
    if type(old) is not type(new):
        out.append((path, old, new))
        return out
    if isinstance(old, dict):
        old_keys = set(old.keys())
        new_keys = set(new.keys())
        for key in sorted(old_keys | new_keys):
            if len(out) >= limit:
                break
            child = f"{path}.{key}"
            if key not in old:
                out.append((child, "<MISSING>", new[key]))
            elif key not in new:
                out.append((child, old[key], "<MISSING>"))
            else:
                diff_values(old[key], new[key], child, out, limit)
        return out
    if isinstance(old, list):
        if len(old) != len(new):
            out.append((f"{path}.<len>", len(old), len(new)))
        for idx, (ov, nv) in enumerate(zip(old, new)):
            if len(out) >= limit:
                break
            diff_values(ov, nv, f"{path}[{idx}]", out, limit)
        return out
    if old != new:
        out.append((path, old, new))
    return out


def _reason_key_tuple(doc: dict[str, Any]) -> tuple[str, ...]:
    rev = doc.get("review")
    if isinstance(rev, dict) and isinstance(rev.get("reasons"), list):
        return tuple(f"{r.get('reason')}={r.get('locations')}" for r in rev["reasons"])
    if isinstance(doc.get("reasons"), list):
        return tuple(f"{r.get('reason')}={r.get('locations')}" for r in doc["reasons"])
    return ()


def _first_diff_detail(diffs: list[tuple[str, Any, Any]], old_doc: dict[str, Any], new_doc: dict[str, Any]) -> str:
    """Build a concise signature string capturing the cause of a diff."""
    patterns = sorted({_normalize_path_pattern(p) for p, _, _ in diffs})
    parts = [",".join(patterns[:8])]
    if len(patterns) > 8:
        parts.append(f"+{len(patterns) - 8}more")

    # Add location-level reason context when review locations differ, or admission context otherwise.
    old_rev = old_doc.get("review") if isinstance(old_doc.get("review"), dict) else old_doc
    new_rev = new_doc.get("review") if isinstance(new_doc.get("review"), dict) else new_doc
    has_review = isinstance(old_doc.get("review"), dict) or isinstance(new_doc.get("review"), dict) or isinstance(old_rev.get("reasons"), list) or isinstance(new_rev.get("reasons"), list)
    old_out = old_rev.get("outcome")
    new_out = new_rev.get("outcome")
    if old_out != new_out:
        parts.append(f"outcome:{old_out}->{new_out}")

    if not has_review:
        top_old_out = old_doc.get("outcome")
        top_new_out = new_doc.get("outcome")
        if top_old_out != top_new_out and f"outcome:{top_old_out}->{top_new_out}" not in parts:
            parts.append(f"outcome:{top_old_out}->{top_new_out}")
        old_ref = old_doc.get("refusal") if isinstance(old_doc.get("refusal"), dict) else {}
        new_ref = new_doc.get("refusal") if isinstance(new_doc.get("refusal"), dict) else {}
        old_at = old_ref.get("at")
        new_at = new_ref.get("at")
        if old_at != new_at:
            parts.append(f"refusal.at:{old_at}->{new_at}")
        old_viols = old_ref.get("violations", []) if isinstance(old_ref.get("violations"), list) else []
        new_viols = new_ref.get("violations", []) if isinstance(new_ref.get("violations"), list) else []
        for p, ov, nv in diffs:
            if ".refusal.violations[" in p:
                idx_s = p.split(".refusal.violations[", 1)[1].split("]", 1)[0]
                if idx_s.isdigit():
                    idx = int(idx_s)
                    o_r = old_viols[idx].get("rule") or old_viols[idx].get("subject") if idx < len(old_viols) and isinstance(old_viols[idx], dict) else "?"
                    n_r = new_viols[idx].get("rule") or new_viols[idx].get("subject") if idx < len(new_viols) and isinstance(new_viols[idx], dict) else "?"
                    parts.append(f"viol_rule:{o_r}/{n_r}")
                    break
            elif ".accepted.repairs[" in p:
                old_reps = old_doc.get("accepted", {}).get("repairs", []) if isinstance(old_doc.get("accepted"), dict) else []
                new_reps = new_doc.get("accepted", {}).get("repairs", []) if isinstance(new_doc.get("accepted"), dict) else []
                idx_s = p.split(".accepted.repairs[", 1)[1].split("]", 1)[0]
                if idx_s.isdigit():
                    idx = int(idx_s)
                    o_r = old_reps[idx].get("rule") if idx < len(old_reps) and isinstance(old_reps[idx], dict) else "?"
                    n_r = new_reps[idx].get("rule") if idx < len(new_reps) and isinstance(new_reps[idx], dict) else "?"
                    parts.append(f"repair_rule:{o_r}/{n_r}")
                    break
            elif p.endswith(".error") or p.endswith(".exit") or p.endswith("._rc") or p.endswith(".stdout"):
                parts.append(f"{p}:{ov}->{nv}")
                break
        return "|".join(parts)

    old_reasons = dict(
        (r.get("reason"), r.get("locations"))
        for r in old_rev.get("reasons", [])
        if isinstance(r, dict)
    )
    new_reasons = dict(
        (r.get("reason"), r.get("locations"))
        for r in new_rev.get("reasons", [])
        if isinstance(r, dict)
    )
    if old_reasons != new_reasons:
        changed_r: list[str] = []
        for k in sorted(set(old_reasons) | set(new_reasons)):
            ov = old_reasons.get(k, 0)
            nv = new_reasons.get(k, 0)
            if ov != nv:
                changed_r.append(f"{k}:{ov}->{nv}")
        parts.append("reasons[" + ",".join(changed_r[:8]) + "]")

    # When reason counts match, highlight the differing location reason(s).
    if not parts[-1].startswith("reasons["):
        old_items = old_rev.get("locations", {}).get("items", []) if isinstance(old_rev.get("locations"), dict) else []
        new_items = new_rev.get("locations", {}).get("items", []) if isinstance(new_rev.get("locations"), dict) else []
        for p, ov, nv in diffs:
            if ".locations.items[" in p:
                idx_s = p.split(".locations.items[", 1)[1].split("]", 1)[0]
                if idx_s.isdigit():
                    idx = int(idx_s)
                    o_r = old_items[idx].get("reason") if idx < len(old_items) else "?"
                    n_r = new_items[idx].get("reason") if idx < len(new_items) else "?"
                    parts.append(f"loc_reason:{o_r}/{n_r}")
                    break
            elif p.endswith(".error") or p.endswith(".exit"):
                parts.append(f"{p}:{ov}->{nv}")
                break
    return "|".join(parts)


class DiffRecorder:
    """Tracks record counts per corpus and groups exact diffs by signature."""

    def __init__(self) -> None:
        self.counts: dict[str, dict[str, int]] = {}
        self.groups: dict[str, dict[str, Any]] = {}
        self.errors: list[dict[str, Any]] = []
        self.total_compared = 0
        self.total_diffs = 0

    def _bucket(self, corpus: str) -> dict[str, int]:
        return self.counts.setdefault(
            corpus,
            {"compared": 0, "matched": 0, "diff": 0, "skipped_oversize": 0, "errors": 0},
        )

    def record_skip(self, corpus: str) -> None:
        self._bucket(corpus)["skipped_oversize"] += 1

    def record_error(self, corpus: str, detail: str, record_id: str = "") -> None:
        self._bucket(corpus)["errors"] += 1
        if len(self.errors) < 50:
            self.errors.append(
                {
                    "corpus": corpus,
                    "id": escape_text(record_id),
                    "detail": escape_text(detail, limit=500),
                }
            )

    def record_match(self, corpus: str) -> None:
        self._bucket(corpus)["compared"] += 1
        self._bucket(corpus)["matched"] += 1
        self.total_compared += 1

    def record_diff(
        self,
        corpus: str,
        record_id: str,
        sig: str,
        diffs: list[tuple[str, Any, Any]],
        sample_bytes: bytes | None = None,
        extra: dict[str, Any] | None = None,
    ) -> None:
        self._bucket(corpus)["compared"] += 1
        self._bucket(corpus)["diff"] += 1
        self.total_compared += 1
        self.total_diffs += 1
        group = self.groups.setdefault(
            sig,
            {"count": 0, "corpora": {}, "examples": []},
        )
        group["count"] += 1
        group["corpora"][corpus] = group["corpora"].get(corpus, 0) + 1
        if len(group["examples"]) < MAX_EXAMPLES_PER_GROUP:
            example: dict[str, Any] = {
                "corpus": corpus,
                "id": escape_text(record_id),
                "diffs": [
                    {
                        "path": p,
                        "old": sanitize_value(ov),
                        "new": sanitize_value(nv),
                    }
                    for p, ov, nv in diffs[:8]
                ],
            }
            if sample_bytes is not None:
                example["input_len"] = len(sample_bytes)
                example["input_escaped"] = escape_bytes(sample_bytes, limit=MAX_SAMPLE_CHARS)
                # If a span diff is present, include a slice around the earliest span.
                span_hint = _extract_span_hint(diffs)
                if span_hint is not None:
                    lo = max(0, span_hint[0] - 16)
                    hi = min(len(sample_bytes), span_hint[1] + 16)
                    example["context_window"] = f"[{lo}..{hi}] " + escape_bytes(
                        sample_bytes[lo:hi], limit=MAX_SAMPLE_CHARS
                    )
            if extra:
                example["extra"] = sanitize_value(extra)
            group["examples"].append(example)

    def summary(self) -> dict[str, Any]:
        return {
            "total_compared": self.total_compared,
            "total_diffs": self.total_diffs,
            "corpora": self.counts,
            "diff_groups_count": len(self.groups),
            "diff_groups": dict(
                sorted(self.groups.items(), key=lambda kv: (-kv[1]["count"], kv[0]))
            ),
            "errors": self.errors,
        }


def _extract_span_hint(diffs: list[tuple[str, Any, Any]]) -> tuple[int, int] | None:
    for p, ov, nv in diffs:
        if p.endswith(".span") or p.endswith(".span[0]") or p.endswith(".span[1]"):
            for cand in (ov, nv):
                if isinstance(cand, list) and len(cand) == 2 and all(isinstance(x, int) for x in cand):
                    return (cand[0], cand[1])
    return None


def _run_binary(
    binary: str,
    args: list[str],
    stdin_bytes: bytes | None,
    timeout: int,
) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(
        [binary, *args],
        input=stdin_bytes,
        capture_output=True,
        timeout=timeout,
        check=False,
    )


def compare_batch_files(
    recorder: DiffRecorder,
    corpus: str,
    old_bin: str,
    new_bin: str,
    inspect_args: list[str],
    items: list[tuple[str, Path]],
    timeout: int,
    read_bytes_for_diff: bool = True,
) -> None:
    """Run old and new `text-inspect` on a batch via `--files-from - --null`."""
    if not items:
        return
    nul_list = b"".join(os.fsencode(path) + b"\0" for _, path in items)
    cmd_args = ["--files-from", "-", "--null", *inspect_args]

    with ThreadPoolExecutor(max_workers=2) as pool:
        fo = pool.submit(_run_binary, old_bin, cmd_args, nul_list, timeout)
        fn = pool.submit(_run_binary, new_bin, cmd_args, nul_list, timeout)
        try:
            po = fo.result()
        except subprocess.TimeoutExpired:
            recorder.record_error(corpus, f"old binary timed out after {timeout}s (batch of {len(items)})", items[0][0])
            return
        try:
            pn = fn.result()
        except subprocess.TimeoutExpired:
            recorder.record_error(corpus, f"new binary timed out after {timeout}s (batch of {len(items)})", items[0][0])
            return

    old_lines = [line for line in po.stdout.split(b"\n") if line]
    new_lines = [line for line in pn.stdout.split(b"\n") if line]

    if len(old_lines) != len(items) or len(new_lines) != len(items):
        # Fall back to single-file isolation to pinpoint crashes/line-count mismatches.
        recorder.record_error(
            corpus,
            f"batch line count mismatch: expected={len(items)} old={len(old_lines)} (rc={po.returncode}) new={len(new_lines)} (rc={pn.returncode}) "
            f"old_err={escape_bytes(po.stderr, 200)} new_err={escape_bytes(pn.stderr, 200)}",
            items[0][0],
        )
        if len(items) > 1:
            mid = len(items) // 2
            compare_batch_files(recorder, corpus, old_bin, new_bin, inspect_args, items[:mid], timeout, read_bytes_for_diff)
            compare_batch_files(recorder, corpus, old_bin, new_bin, inspect_args, items[mid:], timeout, read_bytes_for_diff)
        return

    if po.returncode != pn.returncode:
        recorder.record_diff(
            corpus,
            items[0][0],
            f"batch_exit_code:{po.returncode}->{pn.returncode}",
            [("$.batch_exit_code", po.returncode, pn.returncode)],
            None,
            {"old_stderr": escape_bytes(po.stderr, 200), "new_stderr": escape_bytes(pn.stderr, 200)},
        )

    for (logical_id, path), ol, nl in zip(items, old_lines, new_lines):
        if ol == nl:
            # Fast path: byte-identical JSONL line means identical record (except path, which matches).
            recorder.record_match(corpus)
            continue
        try:
            old_doc = json.loads(ol.decode("utf-8", errors="strict"))
            new_doc = json.loads(nl.decode("utf-8", errors="strict"))
        except Exception as exc:
            recorder.record_error(corpus, f"JSON parse error: {exc}", logical_id)
            continue
        old_norm = normalize_record(old_doc, logical_id)
        new_norm = normalize_record(new_doc, logical_id)
        diffs = diff_values(old_norm, new_norm)
        if not diffs:
            recorder.record_match(corpus)
            continue
        sig = _first_diff_detail(diffs, old_norm, new_norm)
        sample_bytes = None
        if read_bytes_for_diff:
            try:
                sample_bytes = path.read_bytes()
            except OSError:
                sample_bytes = None
        recorder.record_diff(corpus, logical_id, sig, diffs, sample_bytes)


def compare_single_json(
    recorder: DiffRecorder,
    corpus: str,
    old_bin: str,
    new_bin: str,
    inspect_args: list[str],
    logical_id: str,
    path: Path,
    timeout: int,
) -> None:
    """Compare old and new `text-inspect` on a single file (e.g. `--format json --detail`)."""
    cmd_args = [*inspect_args, "--", str(path)]
    with ThreadPoolExecutor(max_workers=2) as pool:
        fo = pool.submit(_run_binary, old_bin, cmd_args, None, timeout)
        fn = pool.submit(_run_binary, new_bin, cmd_args, None, timeout)
        try:
            po = fo.result()
        except subprocess.TimeoutExpired:
            recorder.record_error(corpus, f"old binary timed out after {timeout}s", logical_id)
            return
        try:
            pn = fn.result()
        except subprocess.TimeoutExpired:
            recorder.record_error(corpus, f"new binary timed out after {timeout}s", logical_id)
            return

    try:
        old_doc = json.loads(po.stdout.decode("utf-8", errors="strict"))
        new_doc = json.loads(pn.stdout.decode("utf-8", errors="strict"))
    except Exception as exc:
        recorder.record_error(
            corpus,
            f"single JSON parse error: {exc} old_rc={po.returncode} new_rc={pn.returncode} "
            f"old_err={escape_bytes(po.stderr, 160)} new_err={escape_bytes(pn.stderr, 160)}",
            logical_id,
        )
        return

    old_norm = normalize_record(old_doc, logical_id)
    new_norm = normalize_record(new_doc, logical_id)
    old_norm["_rc"] = po.returncode
    new_norm["_rc"] = pn.returncode
    diffs = diff_values(old_norm, new_norm)
    if not diffs:
        recorder.record_match(corpus)
        return
    sig = _first_diff_detail(diffs, old_norm, new_norm)
    try:
        sample_bytes = path.read_bytes()
    except OSError:
        sample_bytes = None
    recorder.record_diff(corpus, logical_id, sig, diffs, sample_bytes)


def compare_bytes_batches(
    recorder: DiffRecorder,
    corpus: str,
    old_bin: str,
    new_bin: str,
    inspect_args: list[str],
    entries: Iterable[tuple[str, bytes]],
    max_bytes: int,
    batch_size: int,
    timeout: int,
    scratch_parent: Path | None = None,
) -> None:
    """Materialize `(logical_id, bytes)` in bounded temp batches and compare both binaries."""
    batch: list[tuple[str, Path]] = []
    batch_dir = Path(tempfile.mkdtemp(prefix="oracle-batch-", dir=scratch_parent))
    idx = 0
    try:
        for logical_id, data in entries:
            if len(data) > max_bytes:
                recorder.record_skip(corpus)
                continue
            p = batch_dir / f"f{idx:06d}.bin"
            p.write_bytes(data)
            batch.append((logical_id, p))
            idx += 1
            if len(batch) >= batch_size:
                compare_batch_files(recorder, corpus, old_bin, new_bin, inspect_args, batch, timeout)
                for _, fp in batch:
                    fp.unlink(missing_ok=True)
                batch.clear()
        if batch:
            compare_batch_files(recorder, corpus, old_bin, new_bin, inspect_args, batch, timeout)
    finally:
        shutil.rmtree(batch_dir, ignore_errors=True)


def iter_flores(flores_dir: Path, mode: str) -> tuple[list[tuple[str, Path]], Iterator[tuple[str, bytes]]]:
    """Return whole-file list and lazy line iterator over FLORES-200 dev and devtest."""
    whole_files: list[tuple[str, Path]] = []
    for sub, ext in [("dev", "*.dev"), ("devtest", "*.devtest")]:
        d = flores_dir / sub
        if d.is_dir():
            for p in sorted(d.glob(ext)):
                whole_files.append((f"flores/{sub}/{p.name}", p))

    def lines_iter() -> Iterator[tuple[str, bytes]]:
        for label, p in whole_files:
            raw = p.read_bytes()
            for lineno, line in enumerate(raw.split(b"\n"), 1):
                if line:
                    yield (f"{label}:{lineno}", line)

    return (whole_files if mode in ("whole", "both") else [], lines_iter() if mode in ("lines", "both") else iter(()))


def _git(clone: Path, *args: str) -> bytes:
    return subprocess.run(
        ["git", "-C", str(clone), *args],
        env=GIT_ENV,
        check=True,
        capture_output=True,
    ).stdout


class GitBlobReader:
    """One `git cat-file --batch` helper."""

    def __init__(self, clone: Path) -> None:
        self.proc = subprocess.Popen(
            ["git", "-C", str(clone), "cat-file", "--batch"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            env=GIT_ENV,
        )

    def get(self, sha: str, max_bytes: int) -> bytes | None:
        assert self.proc.stdin is not None and self.proc.stdout is not None
        self.proc.stdin.write(sha.encode("ascii") + b"\n")
        self.proc.stdin.flush()
        header = self.proc.stdout.readline().split()
        if len(header) < 3 or header[1] == b"missing":
            return None
        size = int(header[2])
        data = self.proc.stdout.read(size)
        self.proc.stdout.read(1)
        if size > max_bytes:
            return None
        return data

    def close(self) -> None:
        if self.proc.stdin:
            self.proc.stdin.close()
        self.proc.wait()


def sample_repo_corpus(
    clones_dir: Path,
    target_size: int,
    max_bytes: int,
) -> list[tuple[Path, str, str]]:
    """Deterministically select up to `target_size` (clone_path, sha, logical_id) blobs.

    Stratified by repo: small repos contribute all blobs; larger repos contribute a deterministic
    SHA-256-hash-sorted slice so every clone is represented and total >= target_size.
    """
    clones = sorted(p for p in clones_dir.glob("*.git") if p.is_dir())
    per_repo: list[tuple[Path, list[tuple[str, str, str]]]] = []
    for clone in clones:
        rev_check = subprocess.run(
            ["git", "-C", str(clone), "rev-parse", "--verify", "HEAD"],
            env=GIT_ENV,
            capture_output=True,
        )
        if rev_check.returncode != 0:
            continue
        out = _git(clone, "ls-tree", "-r", "-l", "-z", "--full-tree", "HEAD")
        candidates: list[tuple[str, str, str]] = []
        seen_shas: set[str] = set()
        for entry in out.split(b"\0"):
            if not entry:
                continue
            meta, raw_path = entry.split(b"\t", 1)
            parts = meta.decode("ascii").split()
            if len(parts) < 4:
                continue
            mode, kind, sha, size_s = parts[0], parts[1], parts[2], parts[3]
            if kind != "blob" or mode not in ("100644", "100755"):
                continue
            if size_s == "-":
                continue
            size = int(size_s)
            if size > max_bytes:
                continue
            if sha in seen_shas:
                continue
            seen_shas.add(sha)
            rel = raw_path.decode("utf-8", errors="backslashreplace")
            # Deterministic pseudo-random sort key independent of platform/locale.
            rank = hashlib.sha256(f"{clone.name}:{sha}".encode("utf-8")).hexdigest()
            candidates.append((rank, sha, f"repo/{clone.name}/{rel}"))
        candidates.sort(key=lambda x: x[0])
        per_repo.append((clone, candidates))

    # Water-filling allocation across repos to hit target_size with maximum repo diversity.
    total_available = sum(len(c) for _, c in per_repo)
    if total_available <= target_size:
        alloc = [len(c) for _, c in per_repo]
    else:
        alloc = [0] * len(per_repo)
        remaining = target_size
        active = list(range(len(per_repo)))
        while remaining > 0 and active:
            share = max(1, remaining // len(active))
            next_active: list[int] = []
            for idx in active:
                avail = len(per_repo[idx][1]) - alloc[idx]
                take = min(avail, share, remaining)
                alloc[idx] += take
                remaining -= take
                if len(per_repo[idx][1]) - alloc[idx] > 0:
                    next_active.append(idx)
                if remaining == 0:
                    break
            active = next_active

    selected: list[tuple[Path, str, str]] = []
    for (clone, cands), take in zip(per_repo, alloc):
        for _, sha, logical_id in cands[:take]:
            selected.append((clone, sha, logical_id))
    return selected


def iter_repo_blobs(selected: list[tuple[Path, str, str]], max_bytes: int) -> Iterator[tuple[str, bytes]]:
    by_clone: dict[Path, list[tuple[str, str]]] = {}
    for clone, sha, logical_id in selected:
        by_clone.setdefault(clone, []).append((sha, logical_id))
    for clone in sorted(by_clone):
        reader = GitBlobReader(clone)
        try:
            for sha, logical_id in by_clone[clone]:
                data = reader.get(sha, max_bytes)
                if data is not None:
                    yield (logical_id, data)
        finally:
            reader.close()


def _parse_hex_codepoints(spec: str) -> bytes | None:
    """Parse '0061 200B' or 'U+0061 U+200B' into UTF-8 bytes."""
    tokens = spec.strip().split()
    if not tokens:
        return None
    chars: list[str] = []
    for tok in tokens:
        t = tok[2:] if tok.startswith("U+") else tok
        try:
            cp = int(t, 16)
        except ValueError:
            return None
        if not (0 <= cp <= 0x10FFFF) or (0xD800 <= cp <= 0xDFFF):
            return None
        chars.append(chr(cp))
    return "".join(chars).encode("utf-8")


def collect_fixtures(fixtures_root: Path) -> tuple[list[tuple[str, Path]], list[tuple[str, bytes]], list[tuple[str, str, bytes]]]:
    """Return (raw_files, extracted_utf8_samples, utf16_samples)."""
    raw_files: list[tuple[str, Path]] = []
    utf8_samples: list[tuple[str, bytes]] = []
    utf16_samples: list[tuple[str, str, bytes]] = []  # (id, encoding, raw_bytes)

    # 1. All files under text-policy/tests/fixtures/
    fix_dir = fixtures_root / "text-policy" / "tests" / "fixtures"
    if fix_dir.is_dir():
        for p in sorted(fix_dir.rglob("*")):
            if p.is_file():
                rel = p.relative_to(fixtures_root).as_posix()
                raw_files.append((f"fixture-file/{rel}", p))

    # 2. Extracted cases from audit-cases.txt, preset-matrix.txt, residual-choices.txt
    audit = fix_dir / "invisibles" / "audit-cases.txt"
    if audit.is_file():
        for line in audit.read_text(encoding="utf-8").splitlines():
            if not line or line.startswith("#"):
                continue
            cols = line.split("|")
            if len(cols) >= 7:
                data = _parse_hex_codepoints(cols[6])
                if data is not None:
                    utf8_samples.append((f"audit/{cols[0]}", data))

    preset_matrix = fix_dir / "preset-matrix.txt"
    if preset_matrix.is_file():
        for line in preset_matrix.read_text(encoding="utf-8").splitlines():
            if not line or line.startswith("#"):
                continue
            cols = line.split("|")
            if len(cols) >= 4:
                data = _parse_hex_codepoints(cols[3])
                if data is not None:
                    utf8_samples.append((f"preset-matrix/{cols[0]}", data))

    residual = fix_dir / "residual-choices.txt"
    if residual.is_file():
        for line in residual.read_text(encoding="utf-8").splitlines():
            if not line or line.startswith("#"):
                continue
            cols = line.split("|")
            if len(cols) >= 4:
                for label, col_idx in [("plain", 2), ("variant", 3)]:
                    data = _parse_hex_codepoints(cols[col_idx])
                    if data is not None:
                        utf8_samples.append((f"residual/{cols[0]}/{label}", data))

    # 3. Conformance vectors (semantic-core-1.json + vectors.json)
    vec_dir = fixtures_root / "text-policy" / "spec" / "vectors"
    for name in ("semantic-core-1.json", "vectors.json"):
        p = vec_dir / name
        if p.is_file():
            raw_files.append((f"vectors-file/{name}", p))
    sem = vec_dir / "semantic-core-1.json"
    if sem.is_file():
        doc = json.loads(sem.read_text(encoding="utf-8"))

        def add_vec_input(vid: str, inp: dict[str, Any]) -> None:
            kind = inp.get("kind")
            if kind == "str":
                utf8_samples.append((vid, inp["text"].encode("utf-8")))
            elif kind == "utf8_bytes":
                utf8_samples.append((vid, bytes(inp["bytes"])))
            elif kind == "utf16le_bytes":
                utf16_samples.append((vid, "utf16le", bytes(inp["bytes"])))
            elif kind == "utf16be_bytes":
                utf16_samples.append((vid, "utf16be", bytes(inp["bytes"])))
            elif kind == "utf16_units":
                units = inp["units"]
                utf16_samples.append((vid, "utf16le", struct.pack(f"<{len(units)}H", *units)))

        for v in doc.get("vectors", []):
            add_vec_input(f"vector/{v['id']}", v["input"])
        for pair in doc.get("equivalence_pairs", []):
            add_vec_input(f"equiv/{pair['id']}/first", pair["first"])
            add_vec_input(f"equiv/{pair['id']}/second", pair["second"])
        for rc in doc.get("reentry_cases", []):
            add_vec_input(f"reentry/{rc['id']}", rc["input"])

    # 4. Attention fixtures
    att = fixtures_root / "text-policy" / "tools" / "corpus" / "fixtures" / "attention-1.jsonl"
    if att.is_file():
        raw_files.append(("attention-file/attention-1.jsonl", att))
        for lineno, line in enumerate(att.read_text(encoding="utf-8").splitlines(), 1):
            if not line.strip():
                continue
            obj = json.loads(line)
            utf8_samples.append((f"attention/{obj.get('id', lineno)}", obj["text"].encode("utf-8")))

    # 5. Battery cases
    bat = fixtures_root / "text-policy" / "tools" / "battery" / "cases.json"
    if bat.is_file():
        doc = json.loads(bat.read_text(encoding="utf-8"))
        for bucket in ("samples", "names", "japanese"):
            for obj in doc.get(bucket, []):
                txt = obj.get("text", "")
                if txt.startswith("U+") or all(tok.startswith("U+") for tok in txt.split()[:3] if tok):
                    data = _parse_hex_codepoints(txt)
                    if data is None:
                        data = txt.encode("utf-8")
                else:
                    data = txt.encode("utf-8")
                utf8_samples.append((f"battery/{bucket}/{obj['id']}", data))

    return raw_files, utf8_samples, utf16_samples


def _repeat_to_bytes(prefix: str, unit: str, suffix: str, target_bytes: int) -> bytes:
    pb = prefix.encode("utf-8")
    ub = unit.encode("utf-8")
    sb = suffix.encode("utf-8")
    avail = max(0, target_bytes - len(pb) - len(sb))
    repeats = max(1, avail // len(ub))
    return pb + ub * repeats + sb


def _fill_ranges_utf8(ranges: list[tuple[int, int]], prefix_a: bool, max_bytes: int) -> bytes:
    pattern_parts: list[str] = []
    for lo, hi in ranges:
        for cp in range(lo, hi + 1):
            if 0xD800 <= cp <= 0xDFFF:
                continue
            if prefix_a:
                pattern_parts.append("a")
            pattern_parts.append(chr(cp))
    pat = "".join(pattern_parts)
    # Trim cleanly on scalar boundaries.
    out = bytearray()
    while len(out) < max_bytes:
        for ch in pat:
            enc = ch.encode("utf-8")
            if len(out) + len(enc) > max_bytes:
                return bytes(out)
            out.extend(enc)
    return bytes(out)


def generate_synthetics() -> list[tuple[str, bytes]]:
    """Generate worst_case.rs, review_worst_case.rs, worst-case.mjs classes up to 64 KiB,
    plus long heterogeneous runs (>32 scalars) of every class the review folds or delays.
    """
    samples: list[tuple[str, bytes]] = []
    sizes = [64, 1024, 8192, 65536]

    # A. All 15 worst_case.rs classes + 2 DENSITY_CLASSES
    repeat_classes = [
        ("mark-run", "a", "\u0301", ""),
        ("unsorted-marks", "a", "\u0301\u0316", ""),
        ("zwsp-every-char", "", "\u200B", ""),
        ("nbsp-repairs", "", "a\u00A0", ""),
        ("crlf-lines", "", "a\r\n", ""),
        ("trailing-spaces", "", "a \n", ""),
        ("mixed-script-word", "", "a\u0430", ""),
        ("rlo-runs", "", "\u202Ea", ""),
        ("emoji-zwj-chain", "", "\U0001F468\u200D", ""),
        ("tag-run", "", "\U000E0061", ""),
        ("decomposed-e", "", "e\u0301 ", ""),
        ("hangul-jamo", "", "\u1100\u1161", ""),
        ("repeated-spaces", "a", " ", ""),
        ("cr-run", "", "\r", ""),
        ("spaces-before-crs", "a", " \r", "a"),
        ("nbsp-before-crs", "a", "\u00A0\r", "a"),
        ("tabs-before-crs", "a", "\t\r", "a"),
    ]
    for name, pre, unit, suf in repeat_classes:
        for sz in sizes:
            samples.append((f"worst/{name}/{sz}", _repeat_to_bytes(pre, unit, suf, sz)))

    # B. All 4 Fill classes from review_worst_case.rs / worst-case.mjs
    fill_classes = [
        ("distinct-ideographs", [(0x3400, 0x4DBF), (0x4E00, 0x9FFF), (0x20000, 0x2A6DF)], False),
        ("distinct-common", [(0x2000, 0x2BFF), (0x1D400, 0x1D7FF), (0x1F000, 0x1FBFF)], False),
        ("distinct-supplementary", [(0x10000, 0x4FFFF)], False),
        (
            "distinct-marks",
            [(0x0300, 0x036F), (0x1AB0, 0x1AFF), (0x1DC0, 0x1DFF), (0x20D0, 0x20FF), (0xFE20, 0xFE2F), (0xE0100, 0xE01EF)],
            True,
        ),
    ]
    for name, ranges, prefix_a in fill_classes:
        for sz in sizes:
            samples.append((f"fill/{name}/{sz}", _fill_ranges_utf8(ranges, prefix_a, sz)))

    def add(name: str, text: str) -> None:
        samples.append((f"het/{name}", text.encode("utf-8")))

    # C. Long heterogeneous runs (>32 scalars) of every folded/delayed class
    # 1. Joiners (U+200C, U+200D, U+2060)
    for n in (33, 40, 64, 128, 260):
        add(f"joiners_zwnj_zwj/{n}", ("\u200C\u200D" * (n // 2 + 1))[:n])
        add(f"joiners_3way/{n}", ("\u200C\u200D\u2060" * (n // 3 + 1))[:n])
        add(f"joiners_latin_3way/{n}", "a" + ("\u200C\u200D\u2060" * (n // 3 + 1))[:n] + "b")
        add(f"joiners_arabic_3way/{n}", "\u0628" + ("\u200C\u200D\u2060" * (n // 3 + 1))[:n] + "\u0647")
        add(f"joiners_arabic_mark/{n}", "\u0628" + ("\u200C\u200C\u064E" * (n // 3 + 1))[:n] + "\u0647")
        add(f"joiners_deva_virama/{n}", "\u0915\u094D" + ("\u200C\u200D" * (n // 2 + 1))[:n] + "\u0937")
        add(f"joiners_beng_virama/{n}", "\u0995" + ("\u200D\u09CD" * (n // 2 + 1))[:n] + "\u09AF")
        add(f"joiners_emoji_mixed/{n}", ("\U0001F468\u200D\U0001F469\u200C\U0001F3FB\u200D" * (n // 4 + 1))[:n])
        add(f"joiners_zwnj_mark/{n}", "a" + ("\u200C\u0301\u200D\u0302" * (n // 4 + 1))[:n] + "b")
        add(f"joiners_space_mixed/{n}", "a" + ("\u2060 \u200C\u200D" * (n // 4 + 1))[:n] + "b")

    # 2. ZWSP + WJ + BOM + ZWNJ + ZWJ mixed
    for n in (33, 40, 64, 128):
        add(f"zwsp_wj_alt/{n}", ("\u200B\u2060" * (n // 2 + 1))[:n])
        add(f"zwsp_wj_bom/{n}", ("\u200B\u2060\uFEFF" * (n // 3 + 1))[:n])
        add(f"zwsp_wj_latin/{n}", "a" + ("\u200B\u2060\u200B" * (n // 3 + 1))[:n] + "b")
        add(f"zwsp_wj_thai/{n}", "\u0E2A\u0E21" + ("\u200B\u2060\u200B\u200B" * (n // 4 + 1))[:n] + "\u0E43\u0E08")
        add(f"zwsp_wj_khmer/{n}", "\u1797\u17B6" + ("\u200B\u2060\u200C\u200B" * (n // 4 + 1))[:n] + "\u1781\u17D2")
        add(f"zwsp_wj_myanmar/{n}", "\u101D\u1000" + ("\u200B\u200D\u2060" * (n // 3 + 1))[:n] + "\u1019")
        add(f"zwsp_wj_thinsp/{n}", "a" + ("\u2060\u2009\u2060\u200B" * (n // 4 + 1))[:n] + "b")
        add(f"zwsp_5way/{n}", "x" + ("\u200B\u2060\uFEFF\u200C\u200D" * (n // 5 + 1))[:n] + "y")
        add(f"wj_run_then_zwsp/{n}", "a" + "\u2060" * n + "\u200Bb")
        add(f"zwsp_run_then_wj/{n}", "a" + "\u200B" * n + "\u2060b")
        add(f"zwsp_thai_leading_run/{n}", "\u0E2A" + "\u200B" * n + "\u0E21")

    # 3. Direction marks & bidi controls
    dm_pat = "\u200E\u200F\u061C"
    bidi_pat = "\u202A\u202B\u202C\u202D\u202E\u2066\u2067\u2068\u2069"
    for n in (33, 40, 64, 128):
        add(f"dirmarks_alone/{n}", (dm_pat * (n // 3 + 1))[:n])
        add(f"dirmarks_edges/{n}", (dm_pat * (n // 3 + 1))[:n] + "abc" + (dm_pat * (n // 3 + 1))[:n])
        add(f"dirmarks_between_letters/{n}", "abc" + (dm_pat * (n // 3 + 1))[:n] + "def")
        add(f"dirmarks_between_digits/{n}", "12" + (dm_pat * (n // 3 + 1))[:n] + "34")
        add(f"dirmarks_between_spaces/{n}", "a " + (dm_pat * (n // 3 + 1))[:n] + " b")
        add(f"dirmarks_same_repeat/{n}", "a" + "\u200E" * n + "b")
        add(f"dirmarks_mixed_bidi/{n}", "a" + (("\u200E\u202E\u200F\u2066\u061C\u2069") * (n // 6 + 1))[:n] + "b")
        add(f"bidi_all_mixed/{n}", (bidi_pat * (n // len(bidi_pat) + 1))[:n])
        add(f"dirmarks_with_mark_before/{n}", "e\u0301" + (dm_pat * (n // 3 + 1))[:n] + "x")

    # 4. Variation selectors (BMP, IVS, Mongolian FVS, possible_bytes > 64)
    vs_bmp = "".join(chr(c) for c in range(0xFE00, 0xFE10))
    vs_ivs = "".join(chr(c) for c in range(0xE0100, 0xE0120))
    vs_mvs = "\u180B\u180C\u180D\u180F"
    # Valid UTF-8 payload "hello world! ..." encoded into VS1..VS256 (> 64 bytes)
    payload_bytes = (b"hello-oracle-payload-" * 5)[:80]
    vs_valid_payload = "".join(chr(0xFE00 + b) if b < 16 else chr(0xE0100 + (b - 16)) for b in payload_bytes)
    vs_invalid_payload = "".join(chr(0xE0100 + ((0xFF - i) - 16)) for i in range(40))
    for base_name, base in [("ascii", "a"), ("emoji", "\U0001F600"), ("han", "\u845B"), ("mong", "\u1820"), ("unassigned", "\u0378"), ("none", "")]:
        add(f"vs_bmp_run/{base_name}", base + vs_bmp * 3)
        add(f"vs_ivs_run/{base_name}", base + vs_ivs * 2)
        add(f"vs_mvs_run/{base_name}", base + vs_mvs * 10)
        add(f"vs_mixed_run/{base_name}", base + (vs_bmp[:8] + vs_ivs[:8] + vs_mvs) * 3)
    add("vs_valid_utf8_payload_80b", "x" + vs_valid_payload + "y")
    add("vs_invalid_utf8_payload_40b", "x" + vs_invalid_payload + "y")
    add("vs_after_emoji_fe0f_run", "\U0001F99C" + "\uFE0F" * 40)
    add("vs_after_reg_then_more", "\u263A\uFE0F" + "\uFE0E\uFE0F\uFE00\uE0100" * 12)
    add("vs_with_zwj", "\U0001F468\uFE0F\u200D\U0001F469" + "\uFE0F\uFE0E\uFE00" * 15)

    # 5. Tag characters (including > 256 for TAG_TEXT_KEPT)
    tag_ascii = "".join(chr(0xE0020 + (i % 95)) for i in range(300))
    for n in (40, 300):
        add(f"tags_plain/{n}", tag_ascii[:n])
        add(f"tags_e0001_prefix/{n}", "\U000E0001" + tag_ascii[:n])
        add(f"tags_e007f_prefix/{n}", "\U000E007F" + tag_ascii[:n])
        add(f"tags_cancel_chain/{n}", "a" + "\U000E007F" * n + "b")
        add(f"tags_flag_broken/{n}", "\U0001F3F4" + "\U000E0061" * n + "\U000E007F")
        add(f"tags_mixed_specials/{n}", ("\U000E0001\U000E0068\U000E0069\U000E007F\U000E0020" * (n // 5 + 1))[:n])
        add(f"tags_with_zwsp/{n}", "a" + ("\U000E0061\u200B\U000E0062\u200D" * (n // 4 + 1))[:n] + "b")
    # Valid flag sequence followed by extra tags
    add("tags_valid_flag_plus_extra", "\U0001F3F4\U000E0067\U000E0062\U000E0065\U000E006E\U000E0067\U000E007F" + tag_ascii[:50])

    # 6. Blank substitutes (U+2800, U+1D159, U+13441, U+13442)
    blanks_pat = "\u2800\U0001D159\U00013441\U00013442"
    for n in (36, 80):
        add(f"blanks_mixed_alone/{n}", (blanks_pat * (n // 4 + 1))[:n])
        add(f"blanks_braille_adj/{n}", "\u2801" + "\u2800" * n + "\u2802")
        add(f"blanks_braille_far/{n}", "\u2801 " + "\u2800" * n)
        add(f"blanks_egyp_alt/{n}", ("\U00013441\U00013442" * (n // 2 + 1))[:n])
        add(f"blanks_egyp_with_hieroglyph/{n}", ("\U00013441\U00013442" * (n // 2 + 1))[:n] + "\U00013000")
        add(f"blanks_egyp_prefix_hieroglyph/{n}", "\U00013000" + ("\U00013441\U00013442" * (n // 2 + 1))[:n])
        add(f"blanks_notehead_mark/{n}", "\U0001D159" * n + "\U0001D165")
        add(f"blanks_notehead_acute/{n}", "\U0001D159" * n + "\u0301")
        add(f"blanks_with_spaces_invis/{n}", ("\u2800 \u200B\U0001D159\U00013441\u00A0" * (n // 6 + 1))[:n])

    # 7. Combining marks (heterogeneous CCC, detached, attached, mixed with VS/joiners)
    marks_het = "\u0301\u0316\u0300\u0323\u0308\u0334\u0302\u0327\u030C\u0338\u0304\u031B\u0307\u0328\u030A\u0331"
    for n in (33, 64, 128):
        add(f"marks_attached_het/{n}", "a" + (marks_het * (n // len(marks_het) + 1))[:n])
        add(f"marks_detached_start/{n}", (marks_het * (n // len(marks_het) + 1))[:n] + "a")
        add(f"marks_detached_space/{n}", "a " + (marks_het * (n // len(marks_het) + 1))[:n] + "b")
        add(f"marks_detached_ctrl/{n}", "a\u0007" + (marks_het * (n // len(marks_het) + 1))[:n] + "b")
        add(f"marks_after_zwj/{n}", "a\u200D" + (marks_het * (n // len(marks_het) + 1))[:n] + "b")
        add(f"marks_after_zwnj/{n}", "a\u200C" + (marks_het * (n // len(marks_het) + 1))[:n] + "b")
        add(f"marks_with_vs_joiners/{n}", "e" + ("\u0301\uFE00\u200D\u0316\u200C\u0308" * (n // 6 + 1))[:n] + "x")
        add(f"marks_nfd_latin_run/{n}", ("e\u0301\u0323" * (n // 3 + 1)))

    # 8. Mixed-script words with transparent characters & >256 bytes / >8 odd letters
    trans = ["\u0301", "\u200D", "\u200C", "\u200B", "\u2060", "\u00AD", "\u200E", "\u200F", "\u061C", "\u0640", "\uFE00"]
    add(
        "mixed_word_all_transparent_short",
        "a" + "".join(t + "b" for t in trans) + "\u0430" + "".join(t for t in trans) + "c",
    )
    add(
        "mixed_word_long_over_256b",
        "a" * 100 + "".join("\u0430\u03BF\u0628\u0E01\u4E2D\u3042\u30A2\u3105\u0915" + trans[i % len(trans)] for i in range(18)) + "z" * 100,
    )
    add(
        "mixed_word_many_odd_letters",
        "hello" + "\u0430\u0435\u043E\u0440\u0441\u0445\u03BF\u03B1\u03B5\u03B9\u03BA\u03BC\u03BD" + "world",
    )
    add(
        "mixed_word_unspaced_fork_short",
        "x\na\u0E01\u3042\u3105" + "\u0E01" * 40 + " ",
    )
    add(
        "mixed_word_unspaced_fork_long",
        "x\na\u0430" + "\u0E01" * 90 + " ",
    )
    add(
        "mixed_word_unspaced_fork_trans",
        "a\u0430\u200B\u0301\u200D" + "\u0E01\u200B" * 50 + "\u3042\u3105\u0435 ",
    )
    add(
        "mixed_word_digits_underscore_greek",
        "ab_123\u03B1\u03B2\u03BF\u0430_456\u200B\u00AD\u0301cd",
    )
    add(
        "mixed_word_cjk_latin_hiragana_bopomofo",
        "abc\u2060\u00AD" + "\u4E2D\u3042\u30A2\u3105\u0430" * 12 + "xyz",
    )

    # 9. Medium / boundary / control / C1 / NFC / typography edge cases
    edge_cases = [
        ("empty", ""),
        ("bom_only", "\uFEFF"),
        ("bom_shebang", "\uFEFF#!/bin/sh\n"),
        ("bom_space_shebang", "\uFEFF #!/bin/sh\n"),
        ("bom_hash", "\uFEFF# comment\n"),
        ("bom_double", "\uFEFF\uFEFFabc"),
        ("bom_double_shebang", "\uFEFF\uFEFF#!/bin/sh\n"),
        ("bom_mid_text", "a\uFEFFb\uFEFFc"),
        ("trailing_lf", "abc\n"),
        ("trailing_crlf", "abc\r\n"),
        ("trailing_lflf", "abc\n\n"),
        ("trailing_cr", "abc\r"),
        ("trailing_space_lf", "abc \n"),
        ("trailing_space_crlf", "abc \r\n"),
        ("trailing_space_cr", "abc \r"),
        ("nbsp_outer_ws", "a\u00A0" * 10),
        ("nbsp_nl_repeated_spaces", "a\u00A0\n  "),
        ("consecutive_styled_nums", "\u2460\u2461\u2462\u2463"),
        ("consecutive_styled_syms", "\U0001F110\U0001F111\U0001F112"),
        ("retro_non_nfc", "\U0002F7FF\U0002F800"),
        ("c0_all", "".join(chr(c) for c in range(0x00, 0x20)) + "\u007F"),
        ("c1_all", "".join(chr(c) for c in range(0x80, 0xA0))),
        ("c1_mixed_text", "Syst\u008Ame d'Unit\u0082s \u008D\u0085\u009B\n"),
        ("fffd_mix", "a\uFFFD\u200Bb\uFFFD\u0301c\uFFFD\n"),
        ("blank_spaces_only", "   \t  \u00A0\u200B\n"),
        ("styled_roman_lig_width", "\U0001D41A\u2167\uFB01\uFF41\u00B2\u2488\u249C"),
        ("mvs_pair_rle", "\u182C\u1820\u1828\u180E\u180E\u1820"),
    ]
    for name, txt in edge_cases:
        add(name, txt)

    # Invalid UTF-8 samples
    samples.append(("invalid/lone_ff", b"ab\xffcd"))
    samples.append(("invalid/truncated_3byte", b"abc\xe2\x82"))
    samples.append(("invalid/overlong_nul", b"a\xc0\x80b"))
    samples.append(("invalid/surrogate_utf8", b"a\xed\xa0\x80b"))
    samples.append(("invalid/after_bom", b"\xef\xbb\xbfab\xffcd"))

    return samples


def build_single_args(
    inspect_args: list[str],
    replace_inspect_args: bool,
    findings: int,
    max_bytes: int,
    extra_args: list[str],
) -> list[str]:
    """Build single-file `--format json --detail` arguments preserving pass-through flags."""
    if replace_inspect_args:
        out: list[str] = []
        i = 0
        saw_format = False
        while i < len(inspect_args):
            tok = inspect_args[i]
            if tok == "--format" and i + 1 < len(inspect_args):
                fmt = inspect_args[i + 1]
                out.extend(["--format", "json" if fmt == "jsonl" else fmt])
                saw_format = True
                i += 2
                continue
            if tok.startswith("--format="):
                fmt = tok.split("=", 1)[1]
                out.append("--format=json" if fmt == "jsonl" else tok)
                saw_format = True
                i += 1
                continue
            out.append(tok)
            i += 1
        if not saw_format:
            out.extend(["--format", "json"])
        return out
    return [
        "--format",
        "json",
        "--detail",
        "--findings",
        str(findings),
        "--input-bytes",
        str(max_bytes),
        *extra_args,
    ]


def _write_args_from_inspect_args(inspect_args: list[str]) -> list[str]:
    """Strip report-formatting/batch flags and append `--write -` for byte comparison."""
    drop_with_val = {"--format", "--findings", "--files-from", "--report-bytes", "--github-level", "--color", "--changed-lines"}
    drop_flag = {"--detail", "--full-source", "--null", "--quiet", "-q", "--write", "--in-place", "--overwrite"}
    out: list[str] = []
    i = 0
    while i < len(inspect_args):
        tok = inspect_args[i]
        if tok == "--":
            break
        if tok in drop_with_val:
            i += 2
            continue
        if any(tok.startswith(f"{flag}=") for flag in drop_with_val):
            i += 1
            continue
        if tok in drop_flag:
            i += 1
            continue
        out.append(tok)
        i += 1
    out.extend(["--write", "-"])
    return out


def _compare_one_write_stdin(
    old_bin: str,
    new_bin: str,
    cmd_args: list[str],
    data: bytes,
    timeout: int,
) -> tuple[str, Any]:
    try:
        po = _run_binary(old_bin, cmd_args, data, timeout)
    except subprocess.TimeoutExpired:
        return ("error", f"old binary timed out after {timeout}s")
    try:
        pn = _run_binary(new_bin, cmd_args, data, timeout)
    except subprocess.TimeoutExpired:
        return ("error", f"new binary timed out after {timeout}s")
    if po.returncode == pn.returncode and po.stdout == pn.stdout:
        return ("match", None)
    diffs: list[tuple[str, Any, Any]] = []
    if po.returncode != pn.returncode:
        diffs.append(("$._rc", po.returncode, pn.returncode))
    if po.stdout != pn.stdout:
        # Find first differing byte offset for compact context.
        min_len = min(len(po.stdout), len(pn.stdout))
        first = min_len
        for idx in range(min_len):
            if po.stdout[idx] != pn.stdout[idx]:
                first = idx
                break
        lo = max(0, first - 12)
        hi_o = min(len(po.stdout), first + 24)
        hi_n = min(len(pn.stdout), first + 24)
        diffs.append(
            (
                "$.stdout",
                f"len={len(po.stdout)} @{first}: {escape_bytes(po.stdout[lo:hi_o], limit=120)}",
                f"len={len(pn.stdout)} @{first}: {escape_bytes(pn.stdout[lo:hi_n], limit=120)}",
            )
        )
    parts: list[str] = ["write_stdin"]
    if po.returncode != pn.returncode:
        parts.append(f"rc:{po.returncode}->{pn.returncode}")
    if po.stdout != pn.stdout:
        parts.append(f"bytes:{len(po.stdout)}->{len(pn.stdout)}")
    return ("diff", ("|".join(parts), diffs, {"old_stderr": escape_bytes(po.stderr, 160), "new_stderr": escape_bytes(pn.stderr, 160)}))


def compare_write_stdin(
    recorder: DiffRecorder,
    corpus: str,
    old_bin: str,
    new_bin: str,
    cmd_args: list[str],
    entries: list[tuple[str, bytes]],
    max_bytes: int,
    timeout: int,
    workers: int = 8,
) -> None:
    """Compare `[bin, *cmd_args]` exit codes and exact stdout bytes on stdin."""
    filtered: list[tuple[str, bytes]] = []
    for lid, data in entries:
        if len(data) > max_bytes:
            recorder.record_skip(corpus)
        else:
            filtered.append((lid, data))
    if not filtered:
        return
    with ThreadPoolExecutor(max_workers=max(1, workers)) as pool:
        futures = [
            (lid, data, pool.submit(_compare_one_write_stdin, old_bin, new_bin, cmd_args, data, timeout))
            for lid, data in filtered
        ]
        for lid, data, fut in futures:
            kind, payload = fut.result()
            if kind == "match":
                recorder.record_match(corpus)
            elif kind == "error":
                recorder.record_error(corpus, str(payload), lid)
            else:
                sig, diffs, extra = payload
                recorder.record_diff(corpus, lid, sig, diffs, data, extra)


def _strip_format_args(args: list[str]) -> list[str]:
    out: list[str] = []
    i = 0
    while i < len(args):
        tok = args[i]
        if tok == "--":
            break
        if tok == "--format" and i + 1 < len(args):
            i += 2
            continue
        if tok.startswith("--format="):
            i += 1
            continue
        out.append(tok)
        i += 1
    return out


def _normalize_path_bytes(data: bytes, raw_path: bytes, logical_id: str) -> bytes:
    rep = logical_id.encode("utf-8", errors="replace")
    return data.replace(raw_path, rep)


def _compare_one_format(
    old_bin: str,
    new_bin: str,
    cmd_args: list[str],
    raw_path: bytes,
    logical_id: str,
    timeout: int,
) -> tuple[str, Any]:
    try:
        po = _run_binary(old_bin, cmd_args, None, timeout)
    except subprocess.TimeoutExpired:
        return ("error", f"old binary timed out after {timeout}s")
    try:
        pn = _run_binary(new_bin, cmd_args, None, timeout)
    except subprocess.TimeoutExpired:
        return ("error", f"new binary timed out after {timeout}s")
    old_out = _normalize_path_bytes(po.stdout, raw_path, logical_id)
    new_out = _normalize_path_bytes(pn.stdout, raw_path, logical_id)
    old_err = _normalize_path_bytes(po.stderr, raw_path, logical_id)
    new_err = _normalize_path_bytes(pn.stderr, raw_path, logical_id)
    if po.returncode == pn.returncode and old_out == new_out and old_err == new_err:
        return ("match", None)
    diffs: list[tuple[str, Any, Any]] = []
    parts: list[str] = ["format_bytes"]
    if po.returncode != pn.returncode:
        diffs.append(("$._rc", po.returncode, pn.returncode))
        parts.append(f"rc:{po.returncode}->{pn.returncode}")
    for stream, ob, nb in (("stdout", old_out, new_out), ("stderr", old_err, new_err)):
        if ob != nb:
            min_len = min(len(ob), len(nb))
            first = min_len
            for idx in range(min_len):
                if ob[idx] != nb[idx]:
                    first = idx
                    break
            lo = max(0, first - 16)
            hi_o = min(len(ob), first + 48)
            hi_n = min(len(nb), first + 48)
            diffs.append(
                (
                    f"$.{stream}",
                    f"len={len(ob)} @{first}: {escape_bytes(ob[lo:hi_o], limit=160)}",
                    f"len={len(nb)} @{first}: {escape_bytes(nb[lo:hi_n], limit=160)}",
                )
            )
            parts.append(f"{stream}:{len(ob)}->{len(nb)}@{first}")
    return ("diff", ("|".join(parts), diffs, None))


def compare_format_bytes(
    recorder: DiffRecorder,
    corpus: str,
    old_bin: str,
    new_bin: str,
    base_args: list[str],
    fmt: str,
    entries: list[tuple[str, bytes]],
    max_bytes: int,
    timeout: int,
    workers: int = 8,
) -> None:
    """Compare exact normalized stdout, stderr, and exit code bytes for one `--format`."""
    tmp_dir = Path(tempfile.mkdtemp(prefix=f"oracle-fmt-{fmt}-"))
    try:
        items: list[tuple[str, Path, bytes]] = []
        for idx, (lid, data) in enumerate(entries):
            if len(data) > max_bytes:
                recorder.record_skip(corpus)
                continue
            fp = tmp_dir / f"f{idx:05d}.bin"
            fp.write_bytes(data)
            items.append((lid, fp, data))
        if not items:
            return
        stripped = _strip_format_args(base_args)
        with ThreadPoolExecutor(max_workers=max(1, workers)) as pool:
            futures = [
                (
                    lid,
                    data,
                    pool.submit(
                        _compare_one_format,
                        old_bin,
                        new_bin,
                        ["--format", fmt, *stripped, "--", str(fp)],
                        os.fsencode(fp),
                        lid,
                        timeout,
                    ),
                )
                for lid, fp, data in items
            ]
            for lid, data, fut in futures:
                kind, payload = fut.result()
                if kind == "match":
                    recorder.record_match(corpus)
                elif kind == "error":
                    recorder.record_error(corpus, str(payload), lid)
                else:
                    sig, diffs, extra = payload
                    recorder.record_diff(corpus, lid, sig, diffs, data, extra)
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)


def compare_ffi_reviews(
    recorder: DiffRecorder,
    corpus: str,
    old_lib: Path,
    new_lib: Path,
    binding_dir: Path,
    entries: list[tuple[str, bytes]],
    mediums: tuple[str, ...] = ("string", "file"),
    shown: int = 1000,
) -> None:
    """Compare full `review@1` JSON records from old and new `libtext_policy_ffi.so`."""
    # Run each library in a separate subprocess with TEXT_POLICY_LIB set so ctypes loads cleanly.
    helper_code = r"""
import dataclasses, enum, json, sys
binding_dir, edition_id, shown_s, medium = sys.argv[1:5]
shown = int(shown_s)
sys.path.insert(0, binding_dir)
import text_policy as tp
opts = tp.Options.for_max_input(1 << 20)
def to_plain(v):
    if isinstance(v, enum.Enum):
        return v.value
    if dataclasses.is_dataclass(v) and not isinstance(v, type):
        return {f.name: to_plain(getattr(v, f.name)) for f in dataclasses.fields(v)}
    if isinstance(v, dict):
        return {str(k): to_plain(val) for k, val in v.items()}
    if isinstance(v, (list, tuple)):
        return [to_plain(x) for x in v]
    return v
for line in sys.stdin:
    req = json.loads(line)
    data = bytes.fromhex(req["hex"])
    try:
        res = tp.review(edition_id, data, opts, medium=medium, shown=shown)
        out = {"ok": True, "record": to_plain(res)}
    except Exception as exc:
        out = {"ok": False, "error": type(exc).__name__, "message": str(exc)}
    sys.stdout.write(json.dumps(out, sort_keys=True, ensure_ascii=True) + "\n")
    sys.stdout.flush()
"""
    payload = "".join(json.dumps({"id": lid, "hex": data.hex()}) + "\n" for lid, data in entries).encode("ascii")
    for medium in mediums:
        sub_corpus = f"{corpus}/{medium}"
        env_old = dict(os.environ, TEXT_POLICY_LIB=str(old_lib))
        env_new = dict(os.environ, TEXT_POLICY_LIB=str(new_lib))
        with ThreadPoolExecutor(max_workers=2) as pool:
            fo = pool.submit(
                subprocess.run,
                [sys.executable, "-I", "-c", helper_code, str(binding_dir), EDITION_ID, str(shown), medium],
                input=payload,
                env=env_old,
                capture_output=True,
                timeout=DEFAULT_TIMEOUT,
                check=False,
            )
            fn = pool.submit(
                subprocess.run,
                [sys.executable, "-I", "-c", helper_code, str(binding_dir), EDITION_ID, str(shown), medium],
                input=payload,
                env=env_new,
                capture_output=True,
                timeout=DEFAULT_TIMEOUT,
                check=False,
            )
            po = fo.result()
            pn = fn.result()

        old_lines = [l for l in po.stdout.split(b"\n") if l]
        new_lines = [l for l in pn.stdout.split(b"\n") if l]
        if len(old_lines) != len(entries) or len(new_lines) != len(entries):
            recorder.record_error(
                sub_corpus,
                f"FFI line count mismatch: expected={len(entries)} old={len(old_lines)} (rc={po.returncode}) new={len(new_lines)} (rc={pn.returncode}) "
                f"old_err={escape_bytes(po.stderr, 200)} new_err={escape_bytes(pn.stderr, 200)}",
            )
            continue

        for (logical_id, data), ol, nl in zip(entries, old_lines, new_lines):
            if ol == nl:
                recorder.record_match(sub_corpus)
                continue
            od = json.loads(ol.decode("utf-8"))
            nd = json.loads(nl.decode("utf-8"))
            diffs = diff_values(od, nd)
            if not diffs:
                recorder.record_match(sub_corpus)
                continue
            o_rec = od.get("record", od) if isinstance(od, dict) else od
            n_rec = nd.get("record", nd) if isinstance(nd, dict) else nd
            sig = _first_diff_detail(diffs, o_rec if isinstance(o_rec, dict) else {}, n_rec if isinstance(n_rec, dict) else {})
            recorder.record_diff(sub_corpus, logical_id, sig, diffs, data)


def load_corpus_list(path: Path, nul: bool) -> list[tuple[str, Path]]:
    raw = path.read_bytes()
    if nul:
        entries = [os.fsdecode(p) for p in raw.split(b"\0") if p]
    else:
        entries = [
            line.strip()
            for line in raw.decode("utf-8").splitlines()
            if line.strip() and not line.strip().startswith("#")
        ]
    return [(e, Path(e)) for e in entries]


def run_self_test() -> int:
    """Self-test escaping, exact record diffing, grouping, corpus-list, size cap, and mock batch run."""
    # 1. Escaping: raw controls, invisibles, direction marks, supplementary scalars.
    raw = "a\x00\x07\t\n\r\x1b\x7f\u0085\u200b\u202e\u061c\U0001f468z"
    esc = escape_text(raw)
    assert esc == (
        "a<U+0000><U+0007><U+0009><U+000A><U+000D><U+001B><U+007F>"
        "<U+0085><U+200B><U+202E><U+061C><U+1F468>z"
    ), f"unexpected escape: {esc!r}"
    assert all(0x20 <= ord(c) <= 0x7E for c in esc)

    # 2. Exact diff detection across every review field.
    base_loc = {
        "class": 2,
        "code_page_readings": None,
        "column": 2,
        "line": 1,
        "possible_bytes": {"bytes": "61", "length": 1, "text": "a"},
        "reason": "zero-width-space",
        "rules": ["invisibles@1"],
        "scalars": {"items": [{"name": "ZERO WIDTH SPACE", "scalar": 0x200B}], "total": 1, "truncated": False},
        "secondary": [],
        "span": [1, 4],
        "tags": {"length": 1, "text": "h", "truncated": False},
        "word": {"majority": {"code": "Latn", "name": "Latin"}, "odd": {"items": [], "total": 0, "truncated": False}},
    }
    base = {
        "path": "x",
        "outcome": "attention",
        "review": {
            "outcome": "attention",
            "warnings": 1,
            "reasons": [{"class": 2, "label": "z", "locations": 1, "reason": "zero-width-space"}],
            "locations": {"items": [base_loc], "total": 1, "truncated": False},
            "counts": {"bytes": 5, "graphemes": 3, "scalars": 3, "utf16_units": 3},
        },
    }
    assert diff_values(base, json.loads(json.dumps(base))) == []
    mutations = [
        ("span", lambda d: d["review"]["locations"]["items"][0]["span"].__setitem__(1, 5)),
        ("line", lambda d: d["review"]["locations"]["items"][0].__setitem__("line", 2)),
        ("column", lambda d: d["review"]["locations"]["items"][0].__setitem__("column", 3)),
        ("class", lambda d: d["review"]["locations"]["items"][0].__setitem__("class", 5)),
        ("reason", lambda d: d["review"]["locations"]["items"][0].__setitem__("reason", "joiner")),
        ("secondary", lambda d: d["review"]["locations"]["items"][0].__setitem__("secondary", ["not-nfc"])),
        ("rules", lambda d: d["review"]["locations"]["items"][0].__setitem__("rules", ["paste-debris@1"])),
        ("scalars", lambda d: d["review"]["locations"]["items"][0]["scalars"]["items"][0].__setitem__("scalar", 0x2060)),
        ("tags", lambda d: d["review"]["locations"]["items"][0]["tags"].__setitem__("text", "i")),
        ("possible_bytes", lambda d: d["review"]["locations"]["items"][0]["possible_bytes"].__setitem__("bytes", "62")),
        ("word", lambda d: d["review"]["locations"]["items"][0]["word"]["majority"].__setitem__("code", "Cyrl")),
        ("code_page_readings", lambda d: d["review"]["locations"]["items"][0].__setitem__("code_page_readings", {"cp850": None, "windows_1252": None})),
        ("counts", lambda d: d["review"]["counts"].__setitem__("graphemes", 4)),
    ]
    for label, mutate in mutations:
        mut = json.loads(json.dumps(base))
        mutate(mut)
        diffs = diff_values(base, mut)
        assert diffs, f"missed mutation {label}"

    # 3. Mock binary batch execution, corpus list, size cap, and timeout handling.
    tmp = Path(tempfile.mkdtemp(prefix="compare-inspect-selftest-"))
    try:
        def write_mock(name: str, mode: str) -> Path:
            p = tmp / name
            p.write_text(
                f"#!/usr/bin/env python3\n"
                f"import json, sys, time\n"
                f"if {mode!r} == 'sleep':\n"
                f"    time.sleep(5)\n"
                f"data = sys.stdin.buffer.read()\n"
                f"for raw in data.split(b'\\0'):\n"
                f"    if not raw: continue\n"
                f"    path = raw.decode()\n"
                f"    b = open(path, 'rb').read()\n"
                f"    val = len(b) + (1 if ({mode!r} == 'diff' and b == b'bad') else 0)\n"
                f"    print(json.dumps({{'path': path, 'outcome': 'clear', 'review': {{'counts': {{'bytes': val}}, 'reasons': [], 'locations': {{'items': []}}}}}}))\n",
                encoding="utf-8",
            )
            p.chmod(0o755)
            return p

        m_old = write_mock("old.py", "ok")
        m_same = write_mock("same.py", "ok")
        m_diff = write_mock("diff.py", "diff")
        m_sleep = write_mock("sleep.py", "sleep")

        f_ok = tmp / "ok.txt"
        f_ok.write_bytes(b"good")
        f_bad = tmp / "bad.txt"
        f_bad.write_bytes(b"bad")
        f_big = tmp / "big.txt"
        f_big.write_bytes(b"x" * 100)
        clist = tmp / "list.txt"
        clist.write_text(f"# comment\n{f_ok}\n{f_bad}\n", encoding="utf-8")
        loaded = load_corpus_list(clist, False)
        assert len(loaded) == 2

        rec_ok = DiffRecorder()
        compare_batch_files(rec_ok, "t", str(m_old), str(m_same), [], loaded, timeout=10)
        assert rec_ok.total_compared == 2 and rec_ok.total_diffs == 0

        rec_diff = DiffRecorder()
        compare_batch_files(rec_diff, "t", str(m_old), str(m_diff), [], loaded, timeout=10)
        assert rec_diff.total_compared == 2 and rec_diff.total_diffs == 1

        rec_cap = DiffRecorder()
        compare_bytes_batches(rec_cap, "cap", str(m_old), str(m_same), [], [("ok", b"ok"), ("big", b"x" * 100)], max_bytes=16, batch_size=10, timeout=10)
        assert rec_cap.counts["cap"]["compared"] == 1 and rec_cap.counts["cap"]["skipped_oversize"] == 1

        rec_to = DiffRecorder()
        compare_batch_files(rec_to, "to", str(m_old), str(m_sleep), [], [("ok", f_ok)], timeout=1)
        assert rec_to.counts["to"]["errors"] == 1

        # 3b. --write-stdin comparison (matching bytes, differing bytes, differing exit code).
        w_ok = tmp / "w_ok.py"
        w_ok.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "sys.stdout.buffer.write(sys.stdin.buffer.read())\n",
            encoding="utf-8",
        )
        w_ok.chmod(0o755)
        w_diff = tmp / "w_diff.py"
        w_diff.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "b = sys.stdin.buffer.read()\n"
            "if b == b'bad':\n"
            "    sys.stdout.buffer.write(b'BAD')\n"
            "elif b == b'rc':\n"
            "    sys.exit(1)\n"
            "else:\n"
            "    sys.stdout.buffer.write(b)\n",
            encoding="utf-8",
        )
        w_diff.chmod(0o755)
        rec_w = DiffRecorder()
        compare_write_stdin(
            rec_w,
            "write",
            str(w_ok),
            str(w_diff),
            ["--policy", "prose@1", "--write", "-"],
            [("ok", b"hello"), ("bad", b"bad"), ("rc", b"rc")],
            max_bytes=16,
            timeout=10,
            workers=2,
        )
        assert rec_w.counts["write"]["compared"] == 3
        assert rec_w.counts["write"]["matched"] == 1
        assert rec_w.counts["write"]["diff"] == 2
        assert _write_args_from_inspect_args(
            ["--format", "jsonl", "--detail", "--findings", "100", "--input-bytes", "4096", "--policy", "prose@1", "--refuse-hidden-deletions"]
        ) == ["--input-bytes", "4096", "--policy", "prose@1", "--refuse-hidden-deletions", "--write", "-"]
        assert build_single_args(
            ["--format", "jsonl", "--detail", "--policy", "label@1"],
            replace_inspect_args=True,
            findings=100,
            max_bytes=4096,
            extra_args=[],
        ) == ["--format", "json", "--detail", "--policy", "label@1"]
        assert build_single_args(
            [],
            replace_inspect_args=False,
            findings=100,
            max_bytes=4096,
            extra_args=["--policy", "source@1"],
        ) == ["--format", "json", "--detail", "--findings", "100", "--input-bytes", "4096", "--policy", "source@1"]

        # 3c. --compare-formats byte comparison with temp path normalization.
        fmt_ok = tmp / "fmt_ok.py"
        fmt_ok.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "path = sys.argv[-1]\n"
            "b = open(path, 'rb').read()\n"
            "sys.stdout.buffer.write(path.encode() + b': ' + b + b'\\n')\n",
            encoding="utf-8",
        )
        fmt_ok.chmod(0o755)
        fmt_diff = tmp / "fmt_diff.py"
        fmt_diff.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "path = sys.argv[-1]\n"
            "b = open(path, 'rb').read()\n"
            "if b == b'bad':\n"
            "    sys.stdout.buffer.write(path.encode() + b': BAD\\n')\n"
            "else:\n"
            "    sys.stdout.buffer.write(path.encode() + b': ' + b + b'\\n')\n",
            encoding="utf-8",
        )
        fmt_diff.chmod(0o755)
        rec_fmt = DiffRecorder()
        compare_format_bytes(
            rec_fmt,
            "format/text",
            str(fmt_ok),
            str(fmt_diff),
            ["--format", "jsonl", "--detail"],
            "text",
            [("id1", b"good"), ("id2", b"bad")],
            max_bytes=16,
            timeout=10,
            workers=2,
        )
        assert rec_fmt.counts["format/text"]["compared"] == 2
        assert rec_fmt.counts["format/text"]["matched"] == 1
        assert rec_fmt.counts["format/text"]["diff"] == 1
        assert _strip_format_args(["--format", "jsonl", "--detail", "--format=json", "--policy", "prose@1"]) == [
            "--detail",
            "--policy",
            "prose@1",
        ]
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    # 4. Synthetic generator sanity.
    syns = generate_synthetics()
    assert len(syns) > 100
    assert all(isinstance(k, str) and isinstance(v, bytes) for k, v in syns)
    print(f"compare_inspect self-test passed ({len(syns)} synthetic inputs verified).")
    return 0


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--self-test", action="store_true", help="Run internal self-tests and exit.")
    parser.add_argument("--old", help="Path to old text-inspect binary.")
    parser.add_argument("--new", help="Path to new text-inspect binary.")
    parser.add_argument("--corpus-list", help="File with one path per line (or NUL-separated with --null).")
    parser.add_argument("--null", action="store_true", help="Treat --corpus-list as NUL-delimited.")
    parser.add_argument("--files", nargs="*", default=[], help="Explicit files to compare.")
    parser.add_argument("--dir", action="append", default=[], help="Directory to recursively collect files from.")
    parser.add_argument("--flores", help="Path to flores200_dataset directory.")
    parser.add_argument("--flores-mode", choices=("whole", "lines", "both"), default="both")
    parser.add_argument("--repo-corpus-clones", help="Path to directory containing bare *.git clones.")
    parser.add_argument("--repo-sample-size", type=int, default=DEFAULT_REPO_SAMPLE)
    parser.add_argument("--fixtures-root", help="Repository root for fixtures, vectors, attention and battery cases.")
    parser.add_argument("--synthetic", action="store_true", help="Generate pathological and heterogeneous inputs.")
    parser.add_argument("--max-bytes", type=int, default=DEFAULT_MAX_BYTES)
    parser.add_argument("--batch-size", type=int, default=500)
    parser.add_argument("--line-batch-size", type=int, default=2000)
    parser.add_argument("--timeout", type=int, default=DEFAULT_TIMEOUT)
    parser.add_argument("--findings", type=int, default=DEFAULT_FINDINGS)
    parser.add_argument("--inspect-arg", action="append", default=[], help="Extra argument passed to text-inspect.")
    parser.add_argument("--replace-inspect-args", action="store_true", help="Use only --inspect-arg / trailing args instead of default --format jsonl --detail ...")
    parser.add_argument("--json-single", action="store_true", help="Also run --format json --detail (single-file mode) on fixtures/synthetics.")
    parser.add_argument("--write-stdin", action="store_true", help="Compare `--write -` exit codes and stdout bytes on stdin.")
    parser.add_argument("--write-workers", type=int, default=8, help="Parallel worker pairs for --write-stdin.")
    parser.add_argument("--write-max-records", type=int, default=2000, help="Max sampled FLORES lines and repo blobs for --write-stdin.")
    parser.add_argument("--compare-formats", action="store_true", help="Compare exact stdout/stderr bytes and exit code for each format in --formats.")
    parser.add_argument("--formats", default="text,json,jsonl,github,sarif", help="Comma-separated formats for --compare-formats.")
    parser.add_argument("--format-max-records", type=int, default=200, help="Max records per pool for --compare-formats.")
    parser.add_argument("--old-ffi", help="Path to old libtext_policy_ffi.so for Medium::String/File review comparison.")
    parser.add_argument("--new-ffi", help="Path to new libtext_policy_ffi.so for Medium::String/File review comparison.")
    parser.add_argument("--ffi-binding-dir", default="text-policy-ffi/bindings/python")
    parser.add_argument("--old-wasm", help="Path to old text_policy_ffi.wasm for JS/WASM admission/admitMany/review comparison.")
    parser.add_argument("--new-wasm", help="Path to new text_policy_ffi.wasm for JS/WASM admission/admitMany/review comparison.")
    parser.add_argument("--js-binding", default="text-policy-ffi/bindings/js/text-policy.mjs")
    parser.add_argument("--ffi-admit", action="store_true", help="Also compare Python admit and admit_many across --old-ffi/--new-ffi.")
    parser.add_argument("--utf16-edges", action="store_true", help="Include UTF-16LE/BE BOM+CRLF chunk-edge inputs in surface comparisons.")
    parser.add_argument("--report-out", help="Write full JSON report to this path.")
    parser.add_argument("--quiet-progress", action="store_true")
    parser.add_argument("extra", nargs=argparse.REMAINDER)
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.self_test:
        return run_self_test()

    if not args.old or not args.new:
        print("error: --old and --new are required (unless --self-test)", file=sys.stderr)
        return 2

    extra = list(args.extra)
    if extra and extra[0] == "--":
        extra = extra[1:]

    if args.replace_inspect_args:
        inspect_args = [*args.inspect_arg, *extra]
    else:
        inspect_args = [
            "--format",
            "jsonl",
            "--detail",
            "--findings",
            str(args.findings),
            "--input-bytes",
            str(args.max_bytes),
            *args.inspect_arg,
            *extra,
        ]

    recorder = DiffRecorder()
    t0 = time.monotonic()

    def log(msg: str) -> None:
        if not args.quiet_progress:
            elapsed = time.monotonic() - t0
            print(f"[{elapsed:6.1f}s] {msg}", file=sys.stderr, flush=True)

    # 1. Explicit files / --dir / --corpus-list
    explicit_items: list[tuple[str, Path]] = []
    if args.corpus_list:
        explicit_items.extend(load_corpus_list(Path(args.corpus_list), args.null))
    for f in args.files:
        explicit_items.append((f, Path(f)))
    for d in args.dir:
        dp = Path(d)
        for p in sorted(dp.rglob("*")):
            if p.is_file():
                explicit_items.append((p.as_posix(), p))
    if explicit_items:
        filtered: list[tuple[str, Path]] = []
        for lid, p in explicit_items:
            try:
                sz = p.stat().st_size
            except OSError as exc:
                recorder.record_error("files", f"stat failed: {exc}", lid)
                continue
            if sz > args.max_bytes:
                recorder.record_skip("files")
                continue
            filtered.append((lid, p))
        log(f"files: comparing {len(filtered)} files")
        for i in range(0, len(filtered), args.batch_size):
            compare_batch_files(recorder, "files", args.old, args.new, inspect_args, filtered[i : i + args.batch_size], args.timeout)

    # 2. Fixtures, conformance vectors, attention fixtures, battery cases
    fix_raw: list[tuple[str, Path]] = []
    fix_utf8: list[tuple[str, bytes]] = []
    fix_utf16: list[tuple[str, str, bytes]] = []
    if args.fixtures_root:
        fix_raw, fix_utf8, fix_utf16 = collect_fixtures(Path(args.fixtures_root))
        log(f"fixtures: {len(fix_raw)} raw files, {len(fix_utf8)} extracted UTF-8 samples, {len(fix_utf16)} UTF-16 vector samples")
        for i in range(0, len(fix_raw), args.batch_size):
            chunk = []
            for lid, p in fix_raw[i : i + args.batch_size]:
                if p.stat().st_size > args.max_bytes:
                    recorder.record_skip("fixtures-files")
                else:
                    chunk.append((lid, p))
            compare_batch_files(recorder, "fixtures-files", args.old, args.new, inspect_args, chunk, args.timeout)
        compare_bytes_batches(recorder, "fixtures-samples", args.old, args.new, inspect_args, fix_utf8, args.max_bytes, args.line_batch_size, args.timeout)
        for enc in ("utf16le", "utf16be"):
            enc_items = [(lid, b) for lid, e, b in fix_utf16 if e == enc]
            if enc_items:
                enc_args = [*inspect_args, "--encoding", enc]
                compare_bytes_batches(recorder, f"fixtures-{enc}", args.old, args.new, enc_args, enc_items, args.max_bytes, args.batch_size, args.timeout)

    # 3. Synthetics & long heterogeneous runs
    syns: list[tuple[str, bytes]] = []
    if args.synthetic:
        syns = generate_synthetics()
        log(f"synthetics: comparing {len(syns)} inputs (findings={args.findings})")
        compare_bytes_batches(recorder, "synthetic", args.old, args.new, inspect_args, syns, args.max_bytes, args.batch_size, args.timeout)

    # 4. Single-file --format json --detail
    if args.json_single:
        single_args = build_single_args(
            inspect_args,
            args.replace_inspect_args,
            args.findings,
            args.max_bytes,
            [*args.inspect_arg, *extra],
        )
        # Representative subset: all attention/audit/edge cases + 1 size per worst-case class.
        single_pool = [(lid, b) for lid, b in fix_utf8 if lid.startswith(("attention/", "audit/", "vector/"))][:120]
        single_pool.extend([(lid, b) for lid, b in syns if lid.startswith("het/")][:120])
        if single_pool:
            log(f"json-single: comparing {len(single_pool)} inputs with --format json --detail")
            tmp_dir = Path(tempfile.mkdtemp(prefix="oracle-single-"))
            try:
                for idx, (lid, data) in enumerate(single_pool):
                    fp = tmp_dir / f"s{idx:04d}.bin"
                    fp.write_bytes(data)
                    compare_single_json(recorder, "json-single", args.old, args.new, single_args, lid, fp, args.timeout)
                    fp.unlink(missing_ok=True)
            finally:
                shutil.rmtree(tmp_dir, ignore_errors=True)

    # 5. FLORES-200 whole and lines
    flores_sample_lines: list[tuple[str, bytes]] = []
    flores_whole_bytes: list[tuple[str, bytes]] = []
    if args.flores:
        whole_files, lines_iter = iter_flores(Path(args.flores), args.flores_mode)
        if whole_files:
            log(f"flores-whole: comparing {len(whole_files)} files")
            for i in range(0, len(whole_files), args.batch_size):
                chunk = []
                for lid, p in whole_files[i : i + args.batch_size]:
                    if p.stat().st_size > args.max_bytes:
                        recorder.record_skip("flores-whole")
                    else:
                        chunk.append((lid, p))
                        if args.write_stdin:
                            flores_whole_bytes.append((lid, p.read_bytes()))
                compare_batch_files(recorder, "flores-whole", args.old, args.new, inspect_args, chunk, args.timeout)
        if args.flores_mode in ("lines", "both"):
            log("flores-lines: comparing all lines in batches")

            def tap_lines() -> Iterator[tuple[str, bytes]]:
                for idx, item in enumerate(lines_iter):
                    if idx % 100 == 0 and len(flores_sample_lines) < 5000:
                        flores_sample_lines.append(item)
                    yield item

            compare_bytes_batches(recorder, "flores-lines", args.old, args.new, inspect_args, tap_lines(), args.max_bytes, args.line_batch_size, args.timeout)
            log(f"flores-lines done: {recorder.counts.get('flores-lines', {})}")

    # 6. Repo corpus deterministic sample
    repo_sample_bytes: list[tuple[str, bytes]] = []
    if args.repo_corpus_clones:
        log(f"repo-corpus: sampling up to {args.repo_sample_size} blobs (max {args.max_bytes} B) from {args.repo_corpus_clones}")
        selected = sample_repo_corpus(Path(args.repo_corpus_clones), args.repo_sample_size, args.max_bytes)
        log(f"repo-corpus: selected {len(selected)} blobs across clones")

        def tap_repo() -> Iterator[tuple[str, bytes]]:
            step = max(1, len(selected) // max(1, args.write_max_records))
            for idx, item in enumerate(iter_repo_blobs(selected, args.max_bytes)):
                if args.write_stdin and idx % step == 0 and len(repo_sample_bytes) < args.write_max_records:
                    repo_sample_bytes.append(item)
                yield item

        compare_bytes_batches(
            recorder,
            "repo-corpus",
            args.old,
            args.new,
            inspect_args,
            tap_repo(),
            args.max_bytes,
            args.batch_size,
            args.timeout,
        )
        log(f"repo-corpus done: {recorder.counts.get('repo-corpus', {})}")

    # 6b. `--write -` exact stdout byte comparison
    if args.write_stdin:
        write_args = _write_args_from_inspect_args(inspect_args)
        if fix_utf8:
            log(f"write-stdin/fixtures: comparing {len(fix_utf8)} inputs")
            compare_write_stdin(recorder, "write-stdin/fixtures", args.old, args.new, write_args, fix_utf8, args.max_bytes, args.timeout, args.write_workers)
        for enc in ("utf16le", "utf16be"):
            enc_items = [(lid, b) for lid, e, b in fix_utf16 if e == enc]
            if enc_items:
                enc_args = [*write_args, "--encoding", enc]
                log(f"write-stdin/{enc}: comparing {len(enc_items)} inputs")
                compare_write_stdin(recorder, f"write-stdin/{enc}", args.old, args.new, enc_args, enc_items, args.max_bytes, args.timeout, args.write_workers)
        if syns:
            log(f"write-stdin/synthetic: comparing {len(syns)} inputs")
            compare_write_stdin(recorder, "write-stdin/synthetic", args.old, args.new, write_args, syns, args.max_bytes, args.timeout, args.write_workers)
        if flores_whole_bytes:
            log(f"write-stdin/flores-whole: comparing {len(flores_whole_bytes)} inputs")
            compare_write_stdin(recorder, "write-stdin/flores-whole", args.old, args.new, write_args, flores_whole_bytes, args.max_bytes, args.timeout, args.write_workers)
        if flores_sample_lines:
            sample = flores_sample_lines[: args.write_max_records]
            log(f"write-stdin/flores-lines: comparing {len(sample)} sampled lines")
            compare_write_stdin(recorder, "write-stdin/flores-lines", args.old, args.new, write_args, sample, args.max_bytes, args.timeout, args.write_workers)
        if repo_sample_bytes:
            log(f"write-stdin/repo-corpus: comparing {len(repo_sample_bytes)} sampled blobs")
            compare_write_stdin(recorder, "write-stdin/repo-corpus", args.old, args.new, write_args, repo_sample_bytes, args.max_bytes, args.timeout, args.write_workers)

    # 6c. Exact multi-format byte comparison
    if args.compare_formats:
        fmt_list = [f.strip() for f in args.formats.split(",") if f.strip()]
        fmt_pool: list[tuple[str, bytes]] = []
        if fix_utf8:
            fmt_pool.extend(fix_utf8[: args.format_max_records])
        if syns:
            fmt_pool.extend(syns[: args.format_max_records])
        if flores_sample_lines:
            fmt_pool.extend(flores_sample_lines[: args.format_max_records])
        if repo_sample_bytes:
            fmt_pool.extend(repo_sample_bytes[: args.format_max_records])
        if not fmt_pool and explicit_items:
            for lid, p in explicit_items[: args.format_max_records]:
                try:
                    fmt_pool.append((lid, p.read_bytes()))
                except OSError:
                    continue
        if fmt_pool:
            for fmt in fmt_list:
                log(f"format/{fmt}: comparing {len(fmt_pool)} inputs byte for byte")
                compare_format_bytes(
                    recorder,
                    f"format/{fmt}",
                    args.old,
                    args.new,
                    inspect_args,
                    fmt,
                    fmt_pool,
                    args.max_bytes,
                    args.timeout,
                    args.write_workers,
                )

    # 7. FFI Medium::String and Medium::File comparison
    if args.old_ffi and args.new_ffi:
        ffi_entries: list[tuple[str, bytes]] = []
        ffi_entries.extend(fix_utf8)
        ffi_entries.extend(syns)
        ffi_entries.extend(flores_sample_lines[:2000])
        if ffi_entries:
            log(f"ffi-review: comparing {len(ffi_entries)} inputs for medium=string and medium=file")
            compare_ffi_reviews(
                recorder,
                "ffi-review",
                Path(args.old_ffi),
                Path(args.new_ffi),
                Path(args.ffi_binding_dir),
                ffi_entries,
                mediums=("string", "file"),
                shown=args.findings,
            )

    # 8. Python admit / admit_many, JS/WASM admit / admitMany / review, and UTF-16 chunk edges
    if args.ffi_admit or (args.old_wasm and args.new_wasm) or args.utf16_edges:
        surfaces_script = Path(__file__).resolve().parent / "compare_surfaces.py"
        if surfaces_script.is_file():
            import importlib.util

            spec = importlib.util.spec_from_file_location("compare_surfaces", surfaces_script)
            if spec and spec.loader:
                cs = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(cs)
                edge_inputs = cs.generate_utf16_edge_cases(cs.GATE_CHUNK_SIZES) if args.utf16_edges else []
                core_inputs = cs.core_samples()
                if args.ffi_admit and args.old_ffi and args.new_ffi:
                    pin = subprocess.run(
                        [str(args.new or args.old or cs.DEFAULT_CLI), "--print-policy-string", "--policy", "prose@1"],
                        capture_output=True, text=True, check=True,
                    ).stdout.strip()
                    w_old = cs.Worker(
                        [sys.executable, "-I", "-c", cs.PY_WORKER_CODE, str(args.ffi_binding_dir)],
                        env=dict(os.environ, TEXT_POLICY_LIB=str(args.old_ffi), PYTHONDONTWRITEBYTECODE="1"),
                    )
                    w_new = cs.Worker(
                        [sys.executable, "-I", "-c", cs.PY_WORKER_CODE, str(args.ffi_binding_dir)],
                        env=dict(os.environ, TEXT_POLICY_LIB=str(args.new_ffi), PYTHONDONTWRITEBYTECODE="1"),
                    )
                    try:
                        reqs = [
                            {"op": "admit", "pin": pin, "mode": "bytes", "hex": b.hex(), "encoding": enc, "max_input": len(b)}
                            for _, enc, b in (core_inputs + edge_inputs)
                        ]
                        ro = w_old.send_batch(reqs)
                        rn = w_new.send_batch(reqs)
                        for (lid, _, raw), o, n in zip(core_inputs + edge_inputs, ro, rn):
                            if o == n:
                                recorder.record_match("ffi-admit")
                            else:
                                diffs = diff_values(o, n)
                                recorder.record_diff("ffi-admit", lid, _first_diff_detail(diffs, o, n), diffs, raw)
                    finally:
                        w_old.close()
                        w_new.close()
                if args.old_wasm and args.new_wasm:
                    pin = subprocess.run(
                        [str(args.new or args.old or cs.DEFAULT_CLI), "--print-policy-string", "--policy", "prose@1"],
                        capture_output=True, text=True, check=True,
                    ).stdout.strip()
                    w_old = cs.Worker(["node", "-e", cs.NODE_WORKER_JS, str(args.js_binding), str(args.old_wasm)])
                    w_new = cs.Worker(["node", "-e", cs.NODE_WORKER_JS, str(args.js_binding), str(args.new_wasm)])
                    try:
                        pool = core_inputs + edge_inputs
                        reqs = [
                            {"op": "admit", "pin": pin, "mode": "bytes", "hex": b.hex(), "encoding": enc, "max_input": len(b)}
                            for _, enc, b in pool
                        ] + [
                            {"op": "review", "edition": EDITION_ID, "mode": "bytes", "hex": b.hex(), "encoding": enc, "medium": "file", "shown": args.findings, "max_input": len(b)}
                            for _, enc, b in pool
                        ]
                        ro = w_old.send_batch(reqs)
                        rn = w_new.send_batch(reqs)
                        for idx, (o, n) in enumerate(zip(ro, rn)):
                            lid, _, raw = pool[idx % len(pool)]
                            corpus = "wasm-admit" if idx < len(pool) else "wasm-review"
                            if o == n:
                                recorder.record_match(corpus)
                            else:
                                diffs = diff_values(o, n)
                                recorder.record_diff(corpus, lid, _first_diff_detail(diffs, o, n), diffs, raw)
                    finally:
                        w_old.close()
                        w_new.close()

    summary = recorder.summary()
    if args.report_out:
        out_path = Path(args.report_out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps(summary, indent=2, ensure_ascii=True) + "\n", encoding="utf-8")
        log(f"report written to {out_path}")

    print(
        json.dumps(
            {
                "total_compared": summary["total_compared"],
                "total_diffs": summary["total_diffs"],
                "corpora": summary["corpora"],
                "diff_groups_count": summary["diff_groups_count"],
                "errors_count": len(summary["errors"]),
            },
            indent=2,
            ensure_ascii=True,
        )
    )
    return 0 if summary["total_diffs"] == 0 and not summary["errors"] else 1


if __name__ == "__main__":
    sys.exit(main())
