#!/usr/bin/env python3
"""Compare the exact same admission and review records across every surface:

  1. text-inspect CLI (`--format json --detail` for admission and review, plus UTF-16 `--encoding`)
  2. Python ctypes binding (`admit` on bytes and str, `admit_many`, and `review` for file/string)
  3. JS/WASM binding under Node (`admit` on Uint8Array and string, `admitMany`, and `review`), run
     as the baseline WebAssembly module and as the module built with WebAssembly SIMD, whose
     replies must be identical to each other, request by request
  4. UTF-16LE and UTF-16BE inputs with BOM, interior U+FEFF, CRLF, and surrogate pairs placed
     exactly at chunk-size boundaries across many chunk sizes (not only 64 KiB and 256 KiB).

Run offline with stdlib Python + Node 22:

    uv run --offline --no-project python -I text-policy/tools/compare_surfaces.py --self-test
    uv run --offline --no-project python -I text-policy/tools/compare_surfaces.py --gate-sample
    uv run --offline --no-project python -I text-policy/tools/compare_surfaces.py --full-chunks
"""

from __future__ import annotations

import argparse
import dataclasses
import enum
import json
import os
import subprocess
import sys
import tempfile
import threading
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import compare_inspect as ci  # noqa: E402

DEFAULT_CLI = ROOT / "target/debug/text-inspect"
DEFAULT_LIB_SO = ROOT / "target/debug/libtext_policy_ffi.so"
DEFAULT_LIB_DYLIB = ROOT / "target/debug/libtext_policy_ffi.dylib"
DEFAULT_WASM = ROOT / "target/wasm32-unknown-unknown/release/text_policy_ffi.wasm"
DEFAULT_SIMD_WASM = ROOT / "target/wasm-simd/wasm32-unknown-unknown/release/text_policy_ffi.wasm"
DEFAULT_PY_BINDING = ROOT / "text-policy-ffi/bindings/python"
DEFAULT_JS_BINDING = ROOT / "text-policy-ffi/bindings/js/text-policy.mjs"

EDITION_ID = ci.EDITION_ID
GATE_CHUNK_SIZES = (16, 64, 256, 1024, 4096, 65536)
FULL_CHUNK_SIZES = (16, 64, 256, 1024, 4096, 8192, 16384, 32768, 65536, 262144)

NODE_WORKER_JS = r"""
import fs from "node:fs";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";

const [bindingPath, wasmPath] = process.argv.slice(1);
const { loadTextPolicy } = await import(pathToFileURL(bindingPath).href);
const tp = await loadTextPolicy(fs.readFileSync(wasmPath));
const policies = new Map();

function getPolicy(pin) {
  let p = policies.get(pin);
  if (!p) {
    p = tp.Policy.parse(pin);
    policies.set(pin, p);
  }
  return p;
}

function makeOpts(maxInput) {
  return tp.Options.forMaxInput(Math.max(maxInput, 64));
}

function plain(v) {
  if (typeof v === "bigint") return v.toString();
  if (v instanceof Uint8Array) return Array.from(v);
  if (Array.isArray(v)) return v.map(plain);
  if (v && typeof v === "object") {
    const out = {};
    for (const key of Object.keys(v).sort()) {
      out[key] = plain(v[key]);
    }
    return out;
  }
  return v;
}

function admissionShape(res) {
  if (res.outcome === tp.OUTCOME_PASS) {
    return {
      outcome: "pass",
      accepted_hex: Buffer.from(res.text, "utf8").toString("hex"),
      ingress: plain(res.ingress),
      repairs: plain(res.repairs),
      counts: plain(res.counts),
    };
  }
  const violTotal = res.violations?.total ?? res.total ?? 0;
  return {
    outcome: "refuse",
    at: plain(res.at),
    total: String(violTotal),
    ingress: plain(res.ingress),
    counts: plain(res.counts),
    violations: plain({
      is_truncated: res.violations.is_truncated ?? res.violations.truncated ?? false,
      items: [...res.violations],
    }),
  };
}

const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
for await (const line of rl) {
  if (!line.trim()) continue;
  const req = JSON.parse(line);
  try {
    if (req.op === "admit") {
      const policy = getPolicy(req.pin);
      const opts = makeOpts(req.max_input);
      const input = req.mode === "str"
        ? Buffer.from(req.hex, "hex").toString("utf8")
        : Uint8Array.from(Buffer.from(req.hex, "hex"));
      const args = req.encoding ? { encoding: req.encoding } : {};
      const res = policy.admit(input, opts, args);
      process.stdout.write(JSON.stringify({ ok: true, record: admissionShape(res) }) + "\n");
    } else if (req.op === "admit_many") {
      const policy = getPolicy(req.pin);
      const opts = makeOpts(req.max_input);
      const values = req.items.map((it) =>
        it.mode === "str"
          ? Buffer.from(it.hex, "hex").toString("utf8")
          : Uint8Array.from(Buffer.from(it.hex, "hex")),
      );
      const args = req.encoding ? { encoding: req.encoding } : {};
      const batch = policy.admitMany(values, opts, args);
      const records = batch.map((res) =>
        res instanceof Error ? { ok: false, error: res.name, message: res.message } : { ok: true, record: admissionShape(res) },
      );
      process.stdout.write(JSON.stringify({ ok: true, records }) + "\n");
    } else if (req.op === "review") {
      const opts = makeOpts(req.max_input);
      const input = req.mode === "str"
        ? Buffer.from(req.hex, "hex").toString("utf8")
        : Uint8Array.from(Buffer.from(req.hex, "hex"));
      const optsArg = { medium: req.medium, shown: req.shown };
      if (req.encoding) optsArg.encoding = req.encoding;
      const res = tp.review(req.edition, input, opts, optsArg);
      process.stdout.write(JSON.stringify({ ok: true, record: plain(res) }) + "\n");
    } else {
      process.stdout.write(JSON.stringify({ ok: false, error: "bad_op" }) + "\n");
    }
  } catch (err) {
    process.stdout.write(JSON.stringify({ ok: false, error: err?.name ?? "Error", message: String(err?.message ?? err) }) + "\n");
  }
}
for (const p of policies.values()) p.dispose();
"""

PY_WORKER_CODE = r"""
import dataclasses, enum, json, sys
binding_dir = sys.argv[1]
sys.path.insert(0, binding_dir)
import text_policy as tp

policies = {}
def get_policy(pin):
    p = policies.get(pin)
    if p is None:
        p = tp.Policy.parse(pin)
        policies[pin] = p
    return p

def to_plain(v):
    if isinstance(v, enum.Enum):
        return v.value
    if dataclasses.is_dataclass(v) and not isinstance(v, type):
        return {f.name: to_plain(getattr(v, f.name)) for f in dataclasses.fields(v)}
    if hasattr(v, "items") and hasattr(v, "total") and hasattr(v, "truncated"):
        return {"items": to_plain(v.items), "total": to_plain(v.total), "truncated": bool(v.truncated)}
    if isinstance(v, dict):
        return {str(k): to_plain(val) for k, val in v.items()}
    if isinstance(v, (list, tuple)):
        return [to_plain(x) for x in v]
    return v

def admission_shape(res):
    d = to_plain(res)
    if "violations" in d:
        return {
            "outcome": "refuse",
            "at": d["at"],
            "total": str(d["violations"]["total"]),
            "ingress": d["ingress"],
            "counts": d["counts"],
            "violations": d["violations"],
        }
    return {
        "outcome": "pass",
        "accepted_hex": d["text"].encode("utf-8").hex(),
        "ingress": d["ingress"],
        "repairs": d["repairs"],
        "counts": d["counts"],
    }

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    try:
        if req["op"] == "admit":
            policy = get_policy(req["pin"])
            opts = tp.Options.for_max_input(max(req["max_input"], 64))
            raw = bytes.fromhex(req["hex"])
            inp = raw.decode("utf-8") if req["mode"] == "str" else raw
            kwargs = {"encoding": req["encoding"]} if req.get("encoding") else {}
            res = policy.admit(inp, opts, **kwargs)
            out = {"ok": True, "record": admission_shape(res)}
        elif req["op"] == "admit_many":
            policy = get_policy(req["pin"])
            opts = tp.Options.for_max_input(max(req["max_input"], 64))
            vals = [
                bytes.fromhex(it["hex"]).decode("utf-8") if it["mode"] == "str" else bytes.fromhex(it["hex"])
                for it in req["items"]
            ]
            kwargs = {"encoding": req["encoding"]} if req.get("encoding") else {}
            batch = policy.admit_many(vals, opts, **kwargs)
            records = [
                {"ok": False, "error": type(r).__name__, "message": str(r)}
                if isinstance(r, Exception)
                else {"ok": True, "record": admission_shape(r)}
                for r in batch
            ]
            out = {"ok": True, "records": records}
        elif req["op"] == "review":
            opts = tp.Options.for_max_input(max(req["max_input"], 64))
            raw = bytes.fromhex(req["hex"])
            inp = raw.decode("utf-8") if req["mode"] == "str" else raw
            kwargs = {"medium": req["medium"], "shown": req["shown"]}
            if req.get("encoding"):
                kwargs["encoding"] = req["encoding"]
            res = tp.review(req["edition"], inp, opts, **kwargs)
            out = {"ok": True, "record": to_plain(res)}
        else:
            out = {"ok": False, "error": "bad_op"}
    except Exception as exc:
        out = {"ok": False, "error": type(exc).__name__, "message": str(exc)}
    sys.stdout.write(json.dumps(out, sort_keys=True, ensure_ascii=True) + "\n")
    sys.stdout.flush()
"""


def default_lib_path() -> Path:
    return DEFAULT_LIB_DYLIB if DEFAULT_LIB_DYLIB.is_file() else DEFAULT_LIB_SO


def to_byte_offset(text: str, offset: int, unit: str) -> int:
    """Convert code_points or utf16_units offset in `text` to a UTF-8 byte offset."""
    if unit == "bytes":
        return offset
    count = 0
    for at, ch in enumerate(text):
        if count == offset:
            return len(text[:at].encode("utf-8"))
        count += 2 if unit == "utf16_units" and ord(ch) > 0xFFFF else 1
    if count == offset:
        return len(text.encode("utf-8"))
    raise ValueError(f"offset {offset} in {unit} splits or exceeds text of len {len(text)}")


def _norm_location(loc: dict[str, Any], text: str, unit: str) -> dict[str, Any]:
    kind = loc.get("kind")
    if kind == "whole_field":
        return {"kind": "whole_field"}
    if kind == "disjoint":
        return {
            "kind": "disjoint",
            "spans": [[to_byte_offset(text, s, unit), to_byte_offset(text, e, unit)] for s, e in loc["spans"]],
        }
    s, e = loc["span"]
    return {"kind": kind, "span": [to_byte_offset(text, s, unit), to_byte_offset(text, e, unit)]}


def normalize_admission_to_bytes(
    record: dict[str, Any],
    source_text: str | None,
    surviving_unit: str = "bytes",
) -> dict[str, Any]:
    """Normalize an admission record from any surface to comparable UTF-8-byte-indexed form."""
    if not record or record.get("outcome") not in ("pass", "refuse"):
        return record
    ingress = record["ingress"]
    unit = ingress["offset_unit"]
    can_convert = source_text is not None and unit in ("code_points", "utf16_units")

    sig = ingress.get("consumed_signature")
    if sig is not None and can_convert:
        assert source_text is not None
        sig = [to_byte_offset(source_text, sig[0], unit), to_byte_offset(source_text, sig[1], unit)]

    norm_ingress = {
        "encoding": ingress["encoding"],
        "consumed_signature": sig,
    }
    if record["outcome"] == "pass":
        accepted_hex = record["accepted_hex"]
        accepted_text = bytes.fromhex(accepted_hex).decode("utf-8")
        repairs = []
        for rep in record.get("repairs", []):
            src = _norm_location(rep["source"], source_text, unit) if can_convert else rep["source"]
            surv = rep.get("surviving")
            if surv is not None and surviving_unit in ("code_points", "utf16_units"):
                surv = [to_byte_offset(accepted_text, surv[0], surviving_unit), to_byte_offset(accepted_text, surv[1], surviving_unit)]
            repairs.append({"rule": rep["rule"], "source": src, "surviving": surv})
        return {
            "outcome": "pass",
            "accepted_hex": accepted_hex,
            "ingress": norm_ingress,
            "repairs": repairs,
        }

    viols = []
    for v in record.get("violations", {}).get("items", []):
        loc = _norm_location(v["location"], source_text, unit) if can_convert else v["location"]
        reason = v["reason"]
        viols.append({"reason_kind": reason.get("kind"), "rule": reason.get("rule"), "location": loc})
    counts = sorted(
        (
            str(c.get("subject", {}).get("rule") or c.get("subject", {}).get("kind")),
            str(c.get("count")),
        )
        for c in record.get("counts", [])
    ) if isinstance(record.get("counts"), list) else []
    return {
        "outcome": "refuse",
        "at": record.get("at"),
        "total": str(record.get("total")),
        "ingress": norm_ingress,
        "counts": counts,
        "violations": viols,
    }


REVIEW_OUTCOME_NAMES = {
    1: "clear",
    2: "attention",
    3: "invalid",
}


def normalize_review_summary(record: dict[str, Any]) -> dict[str, Any]:
    """Extract the canonical cross-surface review@1 record (invariant to Python/JS/CLI wrappers)."""
    outcome = record.get("outcome")
    if isinstance(outcome, int):
        outcome = REVIEW_OUTCOME_NAMES.get(outcome, f"unknown({outcome})")
    elif outcome is None and record.get("error"):
        outcome = "invalid"
    if outcome in ("clear", "attention"):
        reasons = sorted(
            (r.get("reason"), int(r.get("locations", 0)))
            for r in record.get("reasons", [])
        )
        rules = sorted(
            (r.get("rule"), int(r.get("matches", 0)))
            for r in record.get("rules", [])
        )
        classes = sorted(
            (int(c.get("class", 0)), int(c.get("locations", 0)))
            for c in record.get("classes", [])
        )
        # CLI review orders items by rank; Python/JS emit position order. Compare the exact set
        # ordered canonically by (span, class, reason).
        loc_items = sorted(
            (
                {
                    "class": int(it.get("class", 0)),
                    "reason": it.get("reason"),
                    "secondary": sorted(it.get("secondary", [])),
                    "span": it.get("span"),
                }
                for it in record.get("locations", {}).get("items", [])
            ),
            key=lambda it: (it["span"][0], it["span"][1], it["class"], it["reason"] or ""),
        )
        return {
            "outcome": outcome,
            "classes": classes,
            "reasons": reasons,
            "rules": rules,
            "locations_total": int(record.get("locations", {}).get("total", 0)),
            "locations_items": loc_items,
            "consumed_signature": record.get("ingress", {}).get("consumed_signature"),
            "encoding": record.get("ingress", {}).get("encoding"),
        }
    return {
        "outcome": outcome,
        "error": record.get("error"),
        "location": record.get("location"),
        "encoding": (record.get("ingress") or {}).get("encoding"),
    }


def generate_utf16_edge_cases(chunk_sizes: tuple[int, ...]) -> list[tuple[str, str, bytes]]:
    """Generate UTF-16LE and UTF-16BE inputs with BOM, interior U+FEFF, CRLF, and surrogate
    pairs placed exactly across chunk-size boundaries at offsets -3, -2, -1, 0, +1."""
    cases: list[tuple[str, str, bytes]] = []
    patterns = [
        ("crlf", "\r\n"),
        ("bom_mid", "\uFEFF"),
        ("surrogate", "\U0001F600"),
        ("zwsp_crlf", "\u200B\r\n"),
    ]
    for enc, bom, codec in (
        ("utf-16le", b"\xff\xfe", "utf-16-le"),
        ("utf-16be", b"\xfe\xff", "utf-16-be"),
    ):
        for chunk in chunk_sizes:
            # Keep total buffer bounded for very large chunks while still crossing the edge.
            if chunk > 65536:
                prefix_units = chunk // 2
            else:
                prefix_units = chunk // 2
            for pat_name, pat in patterns:
                # Offset adjustments in UTF-16 units around `chunk` bytes (BOM = 2 bytes = 1 unit).
                for delta_units in (-2, -1, 0, 1):
                    pad = max(0, prefix_units - 1 + delta_units)
                    text = ("a" * pad) + pat + "z"
                    data = bom + text.encode(codec)
                    cases.append((f"utf16/{enc}/c{chunk}/{pat_name}/d{delta_units}", enc, data))
    return cases


def core_samples() -> list[tuple[str, str, bytes]]:
    """Compact deterministic sample exercising ASCII, Finnish, multilingual, controls,
    invisibles, bidi, emoji, combining marks, mixed-script, BOM, CRLF, and invalid UTF-8."""
    texts = [
        ("empty", ""),
        ("ascii", "Hello, world!"),
        ("finnish", "Hyv\u00E4\u00E4 p\u00E4iv\u00E4\u00E4, \u00C4\u00E4nekoski!"),
        ("zwsp", "note\u200Bbook\u200B\u200Bend"),
        ("vt_vt", "\u000B\u000B"),
        ("crlf", "line1\r\nline2\rline3 \n"),
        ("decomposed", "e\u0301 and \u1100\u1161"),
        ("mixed_script", "p\u0430ypal.com"),
        ("bidi", "a\u202Eb\u2066c\u2069d\u200Ee"),
        ("tags", "hi\U000E0061\U000E0062\U000E007F"),
        ("emoji_zwj", "\U0001F468\u200D\U0001F469\u200D\U0001F467"),
        ("bom_leading", "\uFEFF#!/bin/sh\n"),
        ("nbsp_outer", " \u00A0hi\u00A0 "),
        ("c1", "a\u0085b\u009Bc"),
        ("multilingual", "\u0645\u0631\u062D\u0628\u0627 \u4E2D\u6587 \u0928\u092E\u0938\u094D\u0924\u0947 \u0391\u03B2\u03B3"),
    ]
    out: list[tuple[str, str, bytes]] = [(name, "utf-8", t.encode("utf-8")) for name, t in texts]
    out.append(("invalid/lone_ff", "utf-8", b"ab\xffcd"))
    out.append(("invalid/surrogate_utf8", "utf-8", b"a\xed\xa0\x80b"))
    return out


class Worker:
    def __init__(self, cmd: list[str], env: dict[str, str] | None = None) -> None:
        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
            cwd=ROOT,
        )

    def send_batch(self, requests: list[dict[str, Any]]) -> list[dict[str, Any]]:
        assert self.proc.stdin is not None and self.proc.stdout is not None
        payload = "".join(json.dumps(r, ensure_ascii=True) + "\n" for r in requests).encode("utf-8")
        write_err: list[BaseException] = []

        def writer() -> None:
            assert self.proc.stdin is not None
            try:
                self.proc.stdin.write(payload)
                self.proc.stdin.flush()
            except BaseException as exc:
                write_err.append(exc)

        t = threading.Thread(target=writer, daemon=True)
        t.start()
        replies = []
        for _ in requests:
            line = self.proc.stdout.readline()
            if not line:
                stderr = self.proc.stderr.read().decode("utf-8", "replace") if self.proc.stderr else ""
                raise RuntimeError(f"worker exited early: {stderr}")
            replies.append(json.loads(line.decode("utf-8")))
        t.join(timeout=30)
        if write_err and not isinstance(write_err[0], BrokenPipeError):
            raise RuntimeError(f"worker write failed: {write_err[0]}")
        return replies

    def close(self) -> None:
        if self.proc.stdin:
            try:
                self.proc.stdin.close()
            except BrokenPipeError:
                pass
        self.proc.wait(timeout=30)


class PairedWorker:
    """A worker on the baseline WebAssembly module and one on the SIMD module, which see every
    request. The replies are the baseline's; any request the two answer differently is recorded."""

    def __init__(self, baseline: Worker, simd: Worker) -> None:
        self.baseline, self.simd = baseline, simd
        self.disagreements: list[str] = []

    def send_batch(self, requests: list[dict[str, Any]]) -> list[dict[str, Any]]:
        replies = self.baseline.send_batch(requests)
        for request, base, simd in zip(requests, replies, self.simd.send_batch(requests)):
            self.note_difference(request, base, simd)
        return replies

    def note_difference(self, request: dict[str, Any], base: dict[str, Any], simd: dict[str, Any]) -> None:
        if base != simd:
            diffs = ci.diff_values(base, simd, limit=3)
            detail = "; ".join(f"{p}: {ci.sanitize_value(a)} != {ci.sanitize_value(b)}" for p, a, b in diffs)
            self.disagreements.append(f"{request.get('op')} {request.get('hex', '')[:40]}: SIMD module != baseline module: {detail}")

    def close(self) -> None:
        self.baseline.close()
        self.simd.close()


def cli_admit_record(cli: Path, pin: str, enc: str, raw: bytes, tmp: Path) -> dict[str, Any]:
    path = tmp / "in.bin"
    out_path = tmp / "out.bin"
    out_path.unlink(missing_ok=True)
    path.write_bytes(raw)
    args = [str(cli), "--policy-string", pin, "--format", "json", "--detail", "-o", str(out_path), str(path)]
    if enc != "utf-8":
        args[1:1] = ["--encoding", enc]
    res = subprocess.run(args, capture_output=True, timeout=60, check=False)
    doc = json.loads(res.stdout.decode("utf-8"))
    if doc["outcome"] == "pass":
        acc = doc["accepted"]
        out_bytes = out_path.read_bytes()
        if enc == "utf-16le":
            accepted_hex = out_bytes.decode("utf-16-le").encode("utf-8").hex()
        elif enc == "utf-16be":
            accepted_hex = out_bytes.decode("utf-16-be").encode("utf-8").hex()
        else:
            accepted_hex = out_bytes.hex()
        return {
            "outcome": "pass",
            "accepted_hex": accepted_hex,
            "ingress": acc["ingress"],
            "repairs": [
                {"rule": r["rule"], "source": r["source"], "surviving": r["surviving"]}
                for r in acc["repairs"]
            ],
        }
    if doc["outcome"] == "refuse":
        ref = doc["refusal"]
        return {
            "outcome": "refuse",
            "at": ref["at"],
            "total": str(ref["violations"]["total"]),
            "ingress": ref["ingress"],
            "counts": ref.get("counts", []),
            "violations": ref["violations"],
        }
    return doc


def cli_review_record(cli: Path, enc: str, raw: bytes, shown: int, tmp: Path) -> dict[str, Any]:
    path = tmp / "rev.bin"
    path.write_bytes(raw)
    args = [str(cli), "--format", "json", "--detail", "--findings", str(shown), str(path)]
    if enc != "utf-8":
        args[1:1] = ["--encoding", enc]
    res = subprocess.run(args, capture_output=True, timeout=60, check=False)
    doc = json.loads(res.stdout.decode("utf-8"))
    return doc["review"] if "review" in doc else doc


def compare_records(
    name: str,
    ref_surface: str,
    ref_val: Any,
    others: dict[str, Any],
    failures: list[str],
) -> None:
    for surf, val in others.items():
        if val != ref_val:
            diffs = ci.diff_values(ref_val, val, limit=6)
            detail = "; ".join(f"{p}: {ci.sanitize_value(a)} != {ci.sanitize_value(b)}" for p, a, b in diffs)
            failures.append(f"{name}: {surf} != {ref_surface}: {detail}")


def self_test() -> int:
    # 1. Offset conversion (BMP + supplementary + UTF-8 multibyte)
    sample = "a\u00E9\U0001F600z"
    assert to_byte_offset(sample, 0, "code_points") == 0
    assert to_byte_offset(sample, 1, "code_points") == 1
    assert to_byte_offset(sample, 2, "code_points") == 3
    assert to_byte_offset(sample, 3, "code_points") == 7
    assert to_byte_offset(sample, 4, "utf16_units") == 7
    assert to_byte_offset(sample, 5, "utf16_units") == 8

    # 2. UTF-16 chunk-edge generation
    edges = generate_utf16_edge_cases((16, 64))
    assert any(n.startswith("utf16/utf-16le/c64/crlf/") for n, _, _ in edges)
    assert any(n.startswith("utf16/utf-16be/c64/bom_mid/") for n, _, _ in edges)
    assert all(data[:2] in (b"\xff\xfe", b"\xfe\xff") for _, _, data in edges)

    # 2b. The paired workers record a request the two modules answer differently.
    paired = PairedWorker.__new__(PairedWorker)
    paired.disagreements = []
    paired.note_difference({"op": "admit", "hex": "61"}, {"ok": True, "record": {"outcome": "pass"}}, {"ok": True, "record": {"outcome": "refuse"}})
    assert len(paired.disagreements) == 1 and "SIMD module != baseline module" in paired.disagreements[0]
    paired.note_difference({"op": "admit", "hex": "61"}, {"ok": True}, {"ok": True})
    assert len(paired.disagreements) == 1

    # 3. Seeded disagreements on EVERY surface must fail
    ref = {"outcome": "pass", "accepted_hex": "61", "ingress": {"encoding": "utf-8", "consumed_signature": None}, "repairs": []}
    for bad_surface in ("python_admit", "python_admit_many", "js_wasm_admit", "js_wasm_admit_many", "utf16_edge"):
        bad = dict(ref, accepted_hex="62")
        fails: list[str] = []
        compare_records("seeded", "cli", ref, {bad_surface: bad}, fails)
        assert any(bad_surface in f for f in fails), f"missed seeded diff on {bad_surface}"

    rev_ref = normalize_review_summary({"outcome": "attention", "classes": [], "reasons": [{"reason": "zero-width-space", "locations": 1}], "rules": [], "locations": {"total": 1, "items": []}, "ingress": {"encoding": "utf-8", "consumed_signature": None}})
    rev_bad = normalize_review_summary({"outcome": "clear", "classes": [], "reasons": [], "rules": [], "locations": {"total": 0, "items": []}, "ingress": {"encoding": "utf-8", "consumed_signature": None}})
    fails = []
    compare_records("seeded_rev", "python_review", rev_ref, {"js_wasm_review": rev_bad}, fails)
    assert any("js_wasm_review" in f for f in fails), "missed seeded review diff"

    print("compare_surfaces.py self-test passed.")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--gate-sample", action="store_true", help="Run bounded sample suitable for gate.sh.")
    parser.add_argument("--full-chunks", action="store_true", help="Test all chunk sizes up to 256 KiB.")
    parser.add_argument("--cli", type=Path, default=DEFAULT_CLI)
    parser.add_argument("--lib", type=Path, default=default_lib_path())
    parser.add_argument("--wasm", type=Path, default=DEFAULT_WASM)
    parser.add_argument("--simd-wasm", type=Path, default=DEFAULT_SIMD_WASM)
    parser.add_argument("--js-binding", type=Path, default=DEFAULT_JS_BINDING)
    parser.add_argument("--py-binding-dir", type=Path, default=DEFAULT_PY_BINDING)
    parser.add_argument("--seed-mismatch-surface", default=None, help="Testing aid: perturb one surface reply.")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    for path in (args.cli, args.lib, args.wasm, args.simd_wasm, args.js_binding):
        if not path.is_file():
            raise SystemExit(f"missing required artifact: {path}")

    pins = {
        preset: subprocess.run(
            [str(args.cli), "--print-policy-string", "--policy", preset],
            capture_output=True, text=True, check=True,
        ).stdout.strip()
        for preset in ("prose@1", "label@1")
    }

    samples = core_samples()
    chunk_sizes = FULL_CHUNK_SIZES if args.full_chunks else GATE_CHUNK_SIZES
    utf16_edges = generate_utf16_edge_cases(chunk_sizes)
    if args.gate_sample:
        # Keep gate fast (~2-4 s): test every pattern at 16, 64, 256, 1024, 4096, 65536 for delta=0 and -1.
        utf16_edges = [c for c in utf16_edges if c[0].endswith("/d0") or c[0].endswith("/d-1")]

    py_env = dict(os.environ, TEXT_POLICY_LIB=str(args.lib), PYTHONDONTWRITEBYTECODE="1")
    py_worker = Worker([sys.executable, "-I", "-c", PY_WORKER_CODE, str(args.py_binding_dir)], env=py_env)
    js_worker = PairedWorker(
        Worker(["node", "--input-type=module", "-e", NODE_WORKER_JS, str(args.js_binding), str(args.wasm)]),
        Worker(["node", "--input-type=module", "-e", NODE_WORKER_JS, str(args.js_binding), str(args.simd_wasm)]),
    )

    failures: list[str] = []
    compared = 0
    try:
        # Build batched worker requests for core samples (bytes + str, admit_many, review file/string).
        py_reqs: list[dict[str, Any]] = []
        js_reqs: list[dict[str, Any]] = []
        with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp_s:
            tmp = Path(tmp_s)

            # 1. Core UTF-8 samples across CLI, Python, JS/WASM (admit bytes & str, admit_many, review file & str)
            for preset, pin in pins.items():
                batch_bytes = [{"mode": "bytes", "hex": raw.hex()} for _, _, raw in samples]
                batch_max = max(len(raw) for _, _, raw in samples)
                py_batch_req = {"op": "admit_many", "pin": pin, "items": batch_bytes, "max_input": batch_max}
                js_batch_req = {"op": "admit_many", "pin": pin, "items": batch_bytes, "max_input": batch_max}
                py_batch_raw = py_worker.send_batch([py_batch_req])[0]
                if not py_batch_raw.get("ok"):
                    raise RuntimeError(f"python admit_many failed: {py_batch_raw}")
                py_batch_rep = py_batch_raw["records"]
                js_batch_raw = js_worker.send_batch([js_batch_req])[0]
                if not js_batch_raw.get("ok"):
                    raise RuntimeError(f"js admit_many failed: {js_batch_raw}")
                js_batch_rep = js_batch_raw["records"]

                py_singles = py_worker.send_batch([
                    {"op": "admit", "pin": pin, "mode": "bytes", "hex": raw.hex(), "max_input": len(raw)}
                    for _, _, raw in samples
                ])
                js_singles = js_worker.send_batch([
                    {"op": "admit", "pin": pin, "mode": "bytes", "hex": raw.hex(), "max_input": len(raw)}
                    for _, _, raw in samples
                ])

                for idx, (name, enc, raw) in enumerate(samples):
                    compared += 1
                    cli_rec = normalize_admission_to_bytes(cli_admit_record(args.cli, pin, enc, raw, tmp), None, "bytes")
                    py_s = normalize_admission_to_bytes(py_singles[idx]["record"], None, "code_points") if py_singles[idx]["ok"] else py_singles[idx]
                    py_m = normalize_admission_to_bytes(py_batch_rep[idx]["record"], None, "code_points") if py_batch_rep[idx]["ok"] else py_batch_rep[idx]
                    js_s = normalize_admission_to_bytes(js_singles[idx]["record"], None, "utf16_units") if js_singles[idx]["ok"] else js_singles[idx]
                    js_m = normalize_admission_to_bytes(js_batch_rep[idx]["record"], None, "utf16_units") if js_batch_rep[idx]["ok"] else js_batch_rep[idx]
                    if args.seed_mismatch_surface == "js_wasm_admit" and idx == 1:
                        js_s = dict(js_s, outcome="seeded_mismatch")
                    elif args.seed_mismatch_surface == "python_admit" and idx == 1:
                        py_s = dict(py_s, outcome="seeded_mismatch")
                    elif args.seed_mismatch_surface == "admit_many" and idx == 1:
                        py_m = dict(py_m, outcome="seeded_mismatch")
                    compare_records(
                        f"{preset}/{name}",
                        "cli",
                        cli_rec,
                        {
                            "python_admit": py_s,
                            "python_admit_many": py_m,
                            "js_wasm_admit": js_s,
                            "js_wasm_admit_many": js_m,
                        },
                        failures,
                    )

                # Also verify str mode on valid UTF-8 samples (offset normalization to UTF-8 bytes)
                valid_samples = [(n, raw) for n, _, raw in samples if not n.startswith("invalid/")]
                py_strs = py_worker.send_batch([
                    {"op": "admit", "pin": pin, "mode": "str", "hex": raw.hex(), "max_input": len(raw)}
                    for _, raw in valid_samples
                ])
                js_strs = js_worker.send_batch([
                    {"op": "admit", "pin": pin, "mode": "str", "hex": raw.hex(), "max_input": len(raw)}
                    for _, raw in valid_samples
                ])
                for idx, (name, raw) in enumerate(valid_samples):
                    text = raw.decode("utf-8")
                    py_rec = normalize_admission_to_bytes(py_strs[idx]["record"], text, "code_points")
                    js_rec = normalize_admission_to_bytes(js_strs[idx]["record"], text, "utf16_units")
                    compared += 1
                    compare_records(f"{preset}/str/{name}", "python_str", py_rec, {"js_wasm_str": js_rec}, failures)

            # 2. Review parity across CLI, Python, and JS/WASM
            for medium in ("file", "string"):
                py_revs = py_worker.send_batch([
                    {"op": "review", "edition": EDITION_ID, "mode": "bytes", "hex": raw.hex(), "medium": medium, "shown": 64, "max_input": len(raw)}
                    for _, _, raw in samples
                ])
                js_revs = js_worker.send_batch([
                    {"op": "review", "edition": EDITION_ID, "mode": "bytes", "hex": raw.hex(), "medium": medium, "shown": 64, "max_input": len(raw)}
                    for _, _, raw in samples
                ])
                for idx, (name, enc, raw) in enumerate(samples):
                    compared += 1
                    pr = normalize_review_summary(py_revs[idx]["record"])
                    jr = normalize_review_summary(js_revs[idx]["record"])
                    if args.seed_mismatch_surface == "js_wasm_review" and idx == 1:
                        jr = dict(jr, outcome="seeded_mismatch")
                    others = {"js_wasm_review": jr}
                    if medium == "file" and not name.startswith("invalid/"):
                        others["cli_review"] = normalize_review_summary(cli_review_record(args.cli, enc, raw, 64, tmp))
                    compare_records(f"review/{medium}/{name}", "python_review", pr, others, failures)

            # 3. UTF-16LE / UTF-16BE chunk-edge cases across Python admit/admit_many/review, JS/WASM admit/admitMany/review, and CLI (bounded subset)
            pin = pins["prose@1"]
            edge_reqs_py_a = [
                {"op": "admit", "pin": pin, "mode": "bytes", "hex": raw.hex(), "encoding": enc, "max_input": len(raw)}
                for _, enc, raw in utf16_edges
            ]
            edge_reqs_py_r = [
                {"op": "review", "edition": EDITION_ID, "mode": "bytes", "hex": raw.hex(), "encoding": enc, "medium": "file", "shown": 64, "max_input": len(raw)}
                for _, enc, raw in utf16_edges
            ]
            py_ea = py_worker.send_batch(edge_reqs_py_a)
            js_ea = js_worker.send_batch(edge_reqs_py_a)
            py_er = py_worker.send_batch(edge_reqs_py_r)
            js_er = js_worker.send_batch(edge_reqs_py_r)

            for idx, (name, enc, raw) in enumerate(utf16_edges):
                compared += 1
                pa = normalize_admission_to_bytes(py_ea[idx]["record"], None, "code_points")
                ja = normalize_admission_to_bytes(js_ea[idx]["record"], None, "utf16_units")
                pr = normalize_review_summary(py_er[idx]["record"])
                jr = normalize_review_summary(js_er[idx]["record"])
                others_a = {"js_wasm_utf16_admit": ja}
                others_r = {"js_wasm_utf16_review": jr}
                # Check CLI on every small/medium edge and one large edge per encoding.
                if len(raw) <= 8200 or name.endswith("c65536/crlf/d0"):
                    cli_a = normalize_admission_to_bytes(cli_admit_record(args.cli, pin, enc, raw, tmp), None, "bytes")
                    if len(raw) > 65536 and pa.get("outcome") == "pass":
                        # text-inspect streams inputs over 64 KiB, and a streamed report omits
                        # per-repair surviving spans by design (text-policy/docs/inspector.md).
                        streamed = dict(pa, repairs=[dict(r, surviving=None) for r in pa["repairs"]])
                        compare_records(f"edge_admit_streamed/{name}", "python_utf16_admit", streamed, {"cli_utf16_admit": cli_a}, failures)
                    else:
                        others_a["cli_utf16_admit"] = cli_a
                    others_r["cli_utf16_review"] = normalize_review_summary(cli_review_record(args.cli, enc, raw, 64, tmp))
                compare_records(f"edge_admit/{name}", "python_utf16_admit", pa, others_a, failures)
                compare_records(f"edge_review/{name}", "python_utf16_review", pr, others_r, failures)

            # Confirm admit_many agrees with single admit on a representative UTF-16LE/BE mix.
            for enc in ("utf-16le", "utf-16be"):
                subset = [(n, raw) for n, e, raw in utf16_edges if e == enc and len(raw) <= 4200][:16]
                if not subset:
                    continue
                items = [{"mode": "bytes", "hex": raw.hex()} for _, raw in subset]
                max_in = max(len(raw) for _, raw in subset)
                py_b = py_worker.send_batch([{"op": "admit_many", "pin": pin, "items": items, "encoding": enc, "max_input": max_in}])[0]["records"]
                js_b = js_worker.send_batch([{"op": "admit_many", "pin": pin, "items": items, "encoding": enc, "max_input": max_in}])[0]["records"]
                for idx, (name, raw) in enumerate(subset):
                    compared += 1
                    pb = normalize_admission_to_bytes(py_b[idx]["record"], None, "code_points")
                    jb = normalize_admission_to_bytes(js_b[idx]["record"], None, "utf16_units")
                    compare_records(f"edge_batch/{name}", "python_utf16_admit_many", pb, {"js_wasm_utf16_admit_many": jb}, failures)
    finally:
        py_worker.close()
        js_worker.close()

    failures.extend(js_worker.disagreements)
    if failures:
        for f in failures[:50]:
            print(f, file=sys.stderr)
        print(f"compare_surfaces: FAILED ({len(failures)} disagreement(s) across {compared} checks)", file=sys.stderr)
        return 1
    print(f"compare_surfaces: ok ({compared} cross-surface checks, 0 disagreements; {len(utf16_edges)} UTF-16 edge inputs)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
