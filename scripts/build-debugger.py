"""Deterministic static site & offline archive assembler for the text-policy debugger.

Usage:
  uv run --offline --no-project python -I scripts/build-debugger.py \\
    [--out target/debugger-site] \\
    [--wasm target/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm] \\
    [--simd-wasm target/wasm-simd/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm] \\
    [--ucd-dir bounded-unicode/tools/ucd-18.0.0 ...] \\
    [--zip target/text-policy-debugger-offline.zip] \\
    [--serve [--port 0]]
"""

from __future__ import annotations

import argparse
import functools
import hashlib
import http.server
import importlib.util
import json
import os
import shutil
import socketserver
import subprocess
import sys
import zipfile
from pathlib import Path

PROTOCOL_VERSION = "0.5"
FORMAT_VERSION = 1
FIXED_ZIP_TIME = (2026, 1, 1, 0, 0, 0)

MIME_MAP = {
    ".html": "text/html; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".mjs": "text/javascript; charset=utf-8",
    ".js": "text/javascript; charset=utf-8",
    ".json": "application/json; charset=utf-8",
    ".wasm": "application/wasm",
    ".bin": "application/octet-stream",
    ".txt": "text/plain; charset=utf-8",
    ".md": "text/markdown; charset=utf-8",
}

SERVE_PY_TEMPLATE = '''#!/usr/bin/env python3
"""Offline loopback server for the assembled text-policy debugger site."""

import argparse
import functools
import http.server
import socketserver
from pathlib import Path

MIME_MAP = {
    ".html": "text/html; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".mjs": "text/javascript; charset=utf-8",
    ".js": "text/javascript; charset=utf-8",
    ".json": "application/json; charset=utf-8",
    ".wasm": "application/wasm",
    ".bin": "application/octet-stream",
    ".txt": "text/plain; charset=utf-8",
    ".md": "text/markdown; charset=utf-8",
}


class DebuggerHandler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, **MIME_MAP}

    def guess_type(self, path):
        suffix = Path(str(path).split("?", 1)[0]).suffix.lower()
        return MIME_MAP.get(suffix, super().guess_type(path))

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        super().end_headers()


class ReusableLoopbackServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def main():
    parser = argparse.ArgumentParser(description="Serve the text-policy debugger locally over 127.0.0.1")
    parser.add_argument("--port", type=int, default=8080, help="Port to bind (0 for ephemeral)")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    handler = functools.partial(DebuggerHandler, directory=str(root))
    with ReusableLoopbackServer(("127.0.0.1", args.port), handler) as httpd:
        port = httpd.server_address[1]
        print(f"Serving the text-policy debugger at http://127.0.0.1:{port}/text-policy/", flush=True)
        print(f"Landing page: http://127.0.0.1:{port}/", flush=True)
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
'''


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> tuple[int, str]:
    h = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            total += len(chunk)
            h.update(chunk)
    return total, h.hexdigest()


def read_git_state(repo_root: Path) -> tuple[str, bool]:
    rev = subprocess.run(
        ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    status = subprocess.run(
        ["git", "-C", str(repo_root), "status", "--porcelain"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    return rev, bool(status)


def collect_assets(site_dir: Path, exclude_rel: set[str] | None = None) -> dict[str, dict[str, object]]:
    exclude = exclude_rel or set()
    entries: dict[str, dict[str, object]] = {}
    for file_path in sorted(p for p in site_dir.rglob("*") if p.is_file()):
        rel = file_path.relative_to(site_dir).as_posix()
        if rel in exclude:
            continue
        size, digest = sha256_file(file_path)
        entries[rel] = {"bytes": size, "sha256": digest}
    return entries


def canonical_json_bytes(obj: object) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")


def write_deterministic_json(path: Path, obj: object) -> None:
    text = json.dumps(obj, sort_keys=True, indent=2, ensure_ascii=True) + "\n"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8"))


def copy_notices(repo_root: Path, notices_dir: Path) -> None:
    notices_dir.mkdir(parents=True, exist_ok=True)
    candidates: list[tuple[Path, str]] = [
        (repo_root / "LICENSE", "LICENSE"),
        (repo_root / "bounded-unicode" / "src" / "normalization" / "LICENSES.md", "normalization-LICENSES.md"),
    ]
    ucd_licenses = sorted((repo_root / "bounded-unicode" / "tools").glob("ucd-*/UNICODE-LICENSE.txt"))
    for ucd_lic in ucd_licenses:
        candidates.append((ucd_lic, "UNICODE-LICENSE.txt"))

    # A listed notice that is missing stops the build, so the list cannot name deleted files unseen.
    for src, dst_name in candidates:
        if not src.is_file():
            raise FileNotFoundError(f"Licence notice missing: {src}")
        shutil.copyfile(src, notices_dir / dst_name)


def generate_scalar_names(
    repo_root: Path, ucd_dirs: list[Path], names_dir: Path
) -> dict[str, dict[str, object]]:
    gen_path = repo_root / "scripts" / "scalar_names_asset.py"
    spec = importlib.util.spec_from_file_location("scalar_names_asset", gen_path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Cannot load {gen_path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)

    names_dir.mkdir(parents=True, exist_ok=True)
    entries: dict[str, dict[str, object]] = {}
    for ucd_dir in sorted(ucd_dirs):
        edition_file = ucd_dir / "edition.json"
        if not edition_file.is_file():
            raise FileNotFoundError(f"Edition metadata missing: {edition_file}")
        edition_meta = json.loads(edition_file.read_text(encoding="utf-8"))
        edition_id = edition_meta["id"]
        asset_bytes = module.encode_scalar_names_asset(ucd_dir)
        out_name = f"{edition_id}.bin"
        out_path = names_dir / out_name
        out_path.write_bytes(asset_bytes)
        entries[edition_id] = {
            "bytes": len(asset_bytes),
            "path": f"./names/{out_name}",
            "sha256": sha256_bytes(asset_bytes),
        }
    return entries


def assemble_site(
    repo_root: Path,
    out_dir: Path,
    wasm_path: Path,
    simd_wasm_path: Path,
    ucd_dirs: list[Path] | None = None,
) -> dict[str, object]:
    for binary in (wasm_path, simd_wasm_path):
        if not binary.is_file():
            raise FileNotFoundError(f"WASM binary not found: {binary}")
    if ucd_dirs is None:
        ucd_dirs = sorted((repo_root / "bounded-unicode" / "tools").glob("ucd-*"))

    web_dir = repo_root / "web"
    shared_src = web_dir / "shared"
    debugger_src = web_dir / "debugger"
    landing_src = web_dir / "index.html"

    for required in (landing_src, shared_src, debugger_src):
        if not required.exists():
            raise FileNotFoundError(f"Required web source missing: {required}")

    stage_dir = out_dir.parent / f".{out_dir.name}.staging.{os.getpid()}"
    if stage_dir.exists():
        shutil.rmtree(stage_dir)
    stage_dir.mkdir(parents=True, exist_ok=True)

    try:
        # 1. Landing page (/integrity/)
        shutil.copyfile(landing_src, stage_dir / "index.html")

        # 2. Shared ESM modules (/integrity/shared/*.mjs -> resolves ../shared/*.mjs cleanly)
        shared_dst = stage_dir / "shared"
        shared_dst.mkdir(parents=True, exist_ok=True)
        for mjs in sorted(shared_src.glob("*.mjs")):
            shutil.copyfile(mjs, shared_dst / mjs.name)

        # 3. Debugger workbench (/integrity/text-policy/*) and embeddable parts (/integrity/text-policy/parts/*)
        tp_dst = stage_dir / "text-policy"
        tp_dst.mkdir(parents=True, exist_ok=True)
        for name in ("index.html", "styles.css"):
            shutil.copyfile(debugger_src / name, tp_dst / name)
        for mjs in sorted(debugger_src.glob("*.mjs")):
            shutil.copyfile(mjs, tp_dst / mjs.name)
        parts_src = debugger_src / "parts"
        if parts_src.is_dir():
            parts_dst = tp_dst / "parts"
            parts_dst.mkdir(parents=True, exist_ok=True)
            for mjs in sorted(parts_src.glob("*.mjs")):
                shutil.copyfile(mjs, parts_dst / mjs.name)

        # 4. Packaged WASM binaries: the baseline one, and the one built with WebAssembly SIMD
        # that the worker loads instead where the browser supports SIMD.
        wasm_dst_dir = tp_dst / "wasm"
        wasm_dst_dir.mkdir(parents=True, exist_ok=True)
        wasm_dst = wasm_dst_dir / "text_policy_debugger.wasm"
        simd_wasm_dst = wasm_dst_dir / "text_policy_debugger_simd.wasm"
        shutil.copyfile(wasm_path, wasm_dst)
        shutil.copyfile(simd_wasm_path, simd_wasm_dst)

        # 4b. Lazy Unicode scalar-names binary assets (one per UCD edition directory)
        scalar_names_meta = generate_scalar_names(repo_root, ucd_dirs, tp_dst / "names")

        # 5. License notices
        copy_notices(repo_root, tp_dst / "notices")

        # 6. Deterministic build metadata & manifest (zero wall-clock timestamps)
        git_revision, git_dirty = read_git_state(repo_root)
        wasm_bytes, wasm_sha256 = sha256_file(wasm_dst)
        simd_wasm_bytes, simd_wasm_sha256 = sha256_file(simd_wasm_dst)

        core_assets = collect_assets(stage_dir)
        build_id_payload = {
            "core_assets": core_assets,
            "format_version": FORMAT_VERSION,
            "git_dirty": git_dirty,
            "git_revision": git_revision,
            "protocol_version": PROTOCOL_VERSION,
            "scalar_names": scalar_names_meta,
            "wasm_sha256": wasm_sha256,
            "wasm_simd_sha256": simd_wasm_sha256,
        }
        build_id = sha256_bytes(b"text-policy-debugger:build:v1\0" + canonical_json_bytes(build_id_payload))

        build_meta = {
            "build_id": build_id,
            "format_version": FORMAT_VERSION,
            "git_dirty": git_dirty,
            "git_revision": git_revision,
            "protocol_version": PROTOCOL_VERSION,
            "scalar_names": scalar_names_meta,
            "wasm_bytes": wasm_bytes,
            "wasm_path": "./wasm/text_policy_debugger.wasm",
            "wasm_sha256": wasm_sha256,
            "wasm_simd_bytes": simd_wasm_bytes,
            "wasm_simd_path": "./wasm/text_policy_debugger_simd.wasm",
            "wasm_simd_sha256": simd_wasm_sha256,
        }
        write_deterministic_json(tp_dst / "build-meta.json", build_meta)

        final_assets = collect_assets(stage_dir, exclude_rel={"manifest.json", "text-policy/manifest.json"})
        manifest = {
            "assets": final_assets,
            "build_id": build_id,
            "format_version": FORMAT_VERSION,
            "git_dirty": git_dirty,
            "git_revision": git_revision,
            "protocol_version": PROTOCOL_VERSION,
            "scalar_names": scalar_names_meta,
            "wasm": {
                "bytes": wasm_bytes,
                "path": "text-policy/wasm/text_policy_debugger.wasm",
                "sha256": wasm_sha256,
            },
            "wasm_simd": {
                "bytes": simd_wasm_bytes,
                "path": "text-policy/wasm/text_policy_debugger_simd.wasm",
                "sha256": simd_wasm_sha256,
            },
        }
        write_deterministic_json(stage_dir / "manifest.json", manifest)
        write_deterministic_json(tp_dst / "manifest.json", manifest)

        if out_dir.exists():
            shutil.rmtree(out_dir)
        out_dir.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(stage_dir), str(out_dir))
        return manifest
    finally:
        if stage_dir.exists():
            shutil.rmtree(stage_dir, ignore_errors=True)


def write_deterministic_zip(site_dir: Path, zip_path: Path) -> None:
    zip_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_zip = zip_path.parent / f".{zip_path.name}.tmp.{os.getpid()}"
    try:
        with zipfile.ZipFile(tmp_zip, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
            # Include offline loopback server at archive root
            srv_info = zipfile.ZipInfo("serve.py", date_time=FIXED_ZIP_TIME)
            srv_info.compress_type = zipfile.ZIP_DEFLATED
            srv_info.external_attr = 0o100755 << 16
            zf.writestr(srv_info, SERVE_PY_TEMPLATE.encode("utf-8"))

            for file_path in sorted(p for p in site_dir.rglob("*") if p.is_file()):
                rel = file_path.relative_to(site_dir).as_posix()
                info = zipfile.ZipInfo(rel, date_time=FIXED_ZIP_TIME)
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = 0o100644 << 16
                zf.writestr(info, file_path.read_bytes())
        tmp_zip.replace(zip_path)
    finally:
        if tmp_zip.exists():
            tmp_zip.unlink(missing_ok=True)


class DebuggerHttpHandler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, **MIME_MAP}

    def guess_type(self, path: str) -> str:
        suffix = Path(str(path).split("?", 1)[0]).suffix.lower()
        return MIME_MAP.get(suffix, super().guess_type(path))

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        super().end_headers()


class ReusableLoopbackServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def serve_site(site_dir: Path, port: int) -> None:
    handler = functools.partial(DebuggerHttpHandler, directory=str(site_dir))
    with ReusableLoopbackServer(("127.0.0.1", port), handler) as httpd:
        bound_port = httpd.server_address[1]
        print(f"Serving the text-policy debugger at http://127.0.0.1:{bound_port}/text-policy/", flush=True)
        print(f"Landing page: http://127.0.0.1:{bound_port}/", flush=True)
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            pass


def self_test(repo_root: Path) -> None:
    import tempfile

    def require_missing(fn, needle: str, case: str) -> None:
        try:
            fn()
        except FileNotFoundError as err:
            if needle in str(err):
                return
            raise SystemExit(f"self-test: {case}: expected {needle!r}, got {err!r}") from None
        raise SystemExit(f"self-test: {case}: expected FileNotFoundError containing {needle!r}")

    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        require_missing(
            lambda: assemble_site(repo_root, tmp / "site", tmp / "missing.wasm", tmp / "missing.wasm"),
            "WASM binary not found",
            "missing wasm",
        )
        empty = tmp / "empty"
        empty.mkdir()
        require_missing(
            lambda: copy_notices(empty, tmp / "notices"),
            "Licence notice missing",
            "missing notice",
        )
        dummy_wasm = tmp / "dummy.wasm"
        dummy_wasm.write_bytes(b"\0asm\x01\0\0\0")
        dummy_simd_wasm = tmp / "dummy-simd.wasm"
        dummy_simd_wasm.write_bytes(b"\0asm\x01\0\0\0\0\x01\x00")
        require_missing(
            lambda: assemble_site(repo_root, tmp / "site", dummy_wasm, tmp / "missing-simd.wasm"),
            "missing-simd.wasm",
            "missing SIMD wasm",
        )
        for label in ("a", "b"):
            site = tmp / f"site-{label}"
            assemble_site(repo_root, site, dummy_wasm, dummy_simd_wasm)
            write_deterministic_zip(site, tmp / f"out-{label}.zip")
        for rel in ("manifest.json", "text-policy/build-meta.json"):
            if (tmp / "site-a" / rel).read_bytes() != (tmp / "site-b" / rel).read_bytes():
                raise SystemExit(f"self-test: {rel} was not deterministic across two builds")
        meta = json.loads((tmp / "site-a" / "text-policy/build-meta.json").read_text(encoding="utf-8"))
        expected_asset = tmp / "site-a" / "text-policy/names/u18.0.0-e18.0-cldr49-r1.bin"
        if not expected_asset.is_file() or "u18.0.0-e18.0-cldr49-r1" not in meta.get("scalar_names", {}):
            raise SystemExit("self-test: missing lazy scalar-names asset or build-meta entry")
        if not meta.get("wasm_simd_sha256") or meta["wasm_simd_sha256"] == meta["wasm_sha256"]:
            raise SystemExit("self-test: build-meta lacks a SIMD module entry distinct from the baseline")
        if not (tmp / "site-a/text-policy/wasm/text_policy_debugger_simd.wasm").is_file():
            raise SystemExit("self-test: the SIMD module was not packaged")
        if not (tmp / "site-a/shared/cases.mjs").is_file() or "shared/cases.mjs" not in json.loads(
            (tmp / "site-a/manifest.json").read_text(encoding="utf-8")
        ).get("assets", {}):
            raise SystemExit("self-test: shared/cases.mjs was not packaged or listed in manifest.json")
        if "./text-policy/#case=trojan-source" not in (tmp / "site-a/index.html").read_text(encoding="utf-8"):
            raise SystemExit("self-test: landing page lacks showcase case links")
        with zipfile.ZipFile(tmp / "out-a.zip") as zf:
            names = set(zf.namelist())
        for expected_zip in ("index.html", "shared/cases.mjs", "text-policy/index.html"):
            if expected_zip not in names:
                raise SystemExit(f"self-test: offline ZIP missing {expected_zip}")
        if (tmp / "out-a.zip").read_bytes() != (tmp / "out-b.zip").read_bytes():
            raise SystemExit("self-test: offline ZIP was not deterministic across two builds")
    print("build-debugger.py self-test passed.")


def main(argv: list[str] | None = None) -> int:
    repo_root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description="Assemble the deterministic text-policy debugger static site")
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="check missing-input refusals and double-build determinism",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=repo_root / "target" / "debugger-site",
        help="Output site directory (default: target/debugger-site)",
    )
    parser.add_argument(
        "--wasm",
        type=Path,
        default=repo_root / "target" / "wasm32-unknown-unknown" / "wasm-size" / "text_policy_debugger.wasm",
        help="Path to compiled text_policy_debugger.wasm",
    )
    parser.add_argument(
        "--simd-wasm",
        type=Path,
        default=repo_root / "target" / "wasm-simd" / "wasm32-unknown-unknown" / "wasm-size" / "text_policy_debugger.wasm",
        help="Path to text_policy_debugger.wasm built with -C target-feature=+simd128",
    )
    parser.add_argument(
        "--ucd-dir",
        type=Path,
        action="append",
        default=None,
        help="UCD directory to generate a lazy scalar-names asset from (repeatable; defaults to bounded-unicode/tools/ucd-*)",
    )
    parser.add_argument(
        "--zip",
        type=Path,
        default=None,
        help="Optional output path for deterministic offline ZIP archive",
    )
    parser.add_argument(
        "--serve",
        action="store_true",
        help="Start a 127.0.0.1 loopback HTTP server after assembling",
    )
    parser.add_argument(
        "--port",
        type=int,
        default=0,
        help="Loopback HTTP port when --serve is set (default: 0 ephemeral)",
    )

    args = parser.parse_args(argv)
    if args.self_test:
        self_test(repo_root)
        return 0
    out_dir = args.out if args.out.is_absolute() else (repo_root / args.out)
    wasm_path = args.wasm if args.wasm.is_absolute() else (repo_root / args.wasm)
    simd_wasm_path = args.simd_wasm if args.simd_wasm.is_absolute() else (repo_root / args.simd_wasm)
    ucd_dirs = (
        [p if p.is_absolute() else (repo_root / p) for p in args.ucd_dir]
        if args.ucd_dir
        else None
    )

    manifest = assemble_site(repo_root, out_dir, wasm_path, simd_wasm_path, ucd_dirs)
    print(
        f"Assembled {len(manifest['assets'])} assets -> {out_dir} "
        f"(build_id={manifest['build_id'][:12]}, wasm={manifest['wasm']['bytes']} bytes, "
        f"simd wasm={manifest['wasm_simd']['bytes']} bytes)",
        flush=True,
    )

    if args.zip is not None:
        zip_path = args.zip if args.zip.is_absolute() else (repo_root / args.zip)
        write_deterministic_zip(out_dir, zip_path)
        z_size, z_sha = sha256_file(zip_path)
        print(f"Wrote offline ZIP -> {zip_path} ({z_size} bytes, sha256={z_sha})", flush=True)

    if args.serve:
        serve_site(out_dir, args.port)

    return 0


if __name__ == "__main__":
    sys.exit(main())
