"""Generate a compact, deterministic binary Unicode scalar-name asset (TPNM v1).

Usage:
  uv run --offline --no-project python -I scripts/scalar_names_asset.py --ucd-dir DIR --out FILE
  uv run --offline --no-project python -I scripts/scalar_names_asset.py --self-test

The asset encodes the same names that bounded-unicode/tools/generate_properties.py::generate_names
derives from UnicodeData.txt: Hangul syllable flag, prefix-hex algorithmic ranges (CJK Unified,
Tangut Ideograph, Jurchen, Small Seal, CJK Compatibility, Egyptian Hieroglyph, Khitan Small Script,
Nushu), Tangut component ranges, and every remaining named scalar (including Unicode 1.0 names for
<control> code points in field 10). Non-algorithmic names are stored in 64-entry byte-prefix-LCP
blocks for fast random access in web/shared/scalar-names.mjs and strong HTTP gzip / ZIP deflate
compression.
"""

from __future__ import annotations

import argparse
import struct
import sys
import tempfile
from pathlib import Path

MAGIC = b"TPNM"
VERSION = 1
FLAG_HANGUL = 1
BLOCK_SIZE = 64

HEADER_STRUCT = struct.Struct("<4sHHHHHIII")
TANGUT_STRUCT = struct.Struct("<III")
RUN_STRUCT = struct.Struct("<IHI")

ALGO_HEX_PREFIXES = (
    "CJK COMPATIBILITY IDEOGRAPH-",
    "EGYPTIAN HIEROGLYPH-",
    "KHITAN SMALL SCRIPT CHARACTER-",
    "NUSHU CHARACTER-",
)


def parse_unicode_data(ucd_dir: Path) -> list[tuple[int, int, str, str, list[str]]]:
    path = ucd_dir / "UnicodeData.txt"
    if not path.is_file():
        raise FileNotFoundError(f"UnicodeData.txt not found in {ucd_dir}")
    entries: list[tuple[int, int, str, str, list[str]]] = []
    first: int | None = None
    with path.open("r", encoding="utf-8") as fh:
        for raw_line in fh:
            line = raw_line.rstrip("\r\n")
            if not line:
                continue
            parts = line.split(";")
            if len(parts) < 11:
                raise ValueError(f"malformed UnicodeData.txt line: {line!r}")
            value = int(parts[0], 16)
            name = parts[1]
            category = parts[2]
            fields = parts[3:]
            if name.endswith(", First>"):
                first = value
                continue
            start = value if first is None else first
            first = None
            entries.append((start, value, name, category, fields))
    if first is not None:
        raise ValueError("unclosed ', First>' range in UnicodeData.txt")
    return entries


def algo_hex_ranges(named_map: dict[int, str], prefix: str) -> list[tuple[int, int, str]]:
    cps = sorted(
        cp for cp, name in named_map.items() if name.startswith(prefix) and name == f"{prefix}{cp:04X}"
    )
    if not cps:
        return []
    ranges: list[tuple[int, int, str]] = []
    start = prev = cps[0]
    for cp in cps[1:]:
        if cp == prev + 1:
            prev = cp
        else:
            ranges.append((start, prev, prefix))
            start = prev = cp
    ranges.append((start, prev, prefix))
    return ranges


def encode_scalar_names_asset(ucd_dir: Path) -> bytes:
    unicode_data = parse_unicode_data(ucd_dir)

    prefix_ranges: list[tuple[int, int, str]] = []
    has_hangul = False
    for start, end, name, _, _ in unicode_data:
        if name.startswith("<CJK Ideograph"):
            prefix_ranges.append((start, end, "CJK UNIFIED IDEOGRAPH-"))
        elif name.startswith("<Tangut Ideograph"):
            prefix_ranges.append((start, end, "TANGUT IDEOGRAPH-"))
        elif name == "<Jurchen Character, Last>":
            prefix_ranges.append((start, end, "JURCHEN CHARACTER-"))
        elif name == "<Seal Character, Last>":
            prefix_ranges.append((start, end, "SMALL SEAL CHARACTER-"))
        elif name.startswith("<Hangul Syllable"):
            has_hangul = True

    all_names: list[tuple[int, str]] = [
        (end, fields[7] if name.startswith("<") else name)
        for _, end, name, _, fields in unicode_data
        if not name.startswith("<") or fields[7]
    ]
    named_map = dict(all_names)
    if len(named_map) != len(all_names):
        raise ValueError("duplicate code point in UnicodeData.txt names")

    for prefix in ALGO_HEX_PREFIXES:
        prefix_ranges.extend(algo_hex_ranges(named_map, prefix))
    prefix_ranges.sort()

    tangut_comp_ranges: list[tuple[int, int, int]] = []
    for start, end, base in ((0x18800, 0x18AFF, 1), (0x18D80, 0x18DF2, 769)):
        if all(named_map.get(cp) == f"TANGUT COMPONENT-{base + (cp - start):03d}" for cp in range(start, end + 1)):
            tangut_comp_ranges.append((start, end, base))

    algo_cps: set[int] = set()
    for start, end, prefix in prefix_ranges:
        for cp in range(start, end + 1):
            if cp in named_map:
                if named_map[cp] != f"{prefix}{cp:04X}":
                    raise ValueError(f"unexpected algorithmic name for U+{cp:04X}: {named_map[cp]!r}")
                algo_cps.add(cp)
    for start, end, _ in tangut_comp_ranges:
        algo_cps.update(range(start, end + 1))

    rem = [(cp, name) for cp, name in all_names if cp not in algo_cps]
    runs: list[tuple[int, int, int]] = []
    if rem:
        run_start = run_prev = rem[0][0]
        run_base = 0
        for idx, (cp, _) in enumerate(rem[1:], 1):
            if cp == run_prev + 1:
                run_prev = cp
            else:
                cur = run_start
                off = run_base
                while cur <= run_prev:
                    span_len = min(run_prev - cur, 0xFFFF)
                    runs.append((cur, span_len, off))
                    cur += span_len + 1
                    off += span_len + 1
                run_start = run_prev = cp
                run_base = idx
        cur = run_start
        off = run_base
        while cur <= run_prev:
            span_len = min(run_prev - cur, 0xFFFF)
            runs.append((cur, span_len, off))
            cur += span_len + 1
            off += span_len + 1

    block_offsets: list[int] = [0]
    stream = bytearray()
    for i in range(0, len(rem), BLOCK_SIZE):
        prev_bytes = b""
        for _, name in rem[i : i + BLOCK_SIZE]:
            raw = name.encode("ascii")
            limit = min(len(prev_bytes), len(raw), 255)
            lcp = 0
            while lcp < limit and prev_bytes[lcp] == raw[lcp]:
                lcp += 1
            suffix = raw[lcp:]
            if len(suffix) > 255:
                raise ValueError(f"name suffix exceeds 255 bytes: {name!r}")
            stream.append(lcp)
            stream.append(len(suffix))
            stream.extend(suffix)
            prev_bytes = raw
        block_offsets.append(len(stream))

    block_count = len(block_offsets) - 1
    flags = FLAG_HANGUL if has_hangul else 0

    out = bytearray()
    out.extend(
        HEADER_STRUCT.pack(
            MAGIC,
            VERSION,
            flags,
            BLOCK_SIZE,
            len(prefix_ranges),
            len(tangut_comp_ranges),
            len(runs),
            block_count,
            len(stream),
        )
    )
    for start, end, prefix in prefix_ranges:
        pbytes = prefix.encode("ascii")
        if len(pbytes) > 255:
            raise ValueError(f"prefix exceeds 255 bytes: {prefix!r}")
        out.extend(struct.pack("<IIB", start, end, len(pbytes)))
        out.extend(pbytes)
    for start, end, base in tangut_comp_ranges:
        out.extend(TANGUT_STRUCT.pack(start, end, base))
    for start, span_len, base_id in runs:
        out.extend(RUN_STRUCT.pack(start, span_len, base_id))
    for off in block_offsets:
        out.extend(struct.pack("<I", off))
    out.extend(stream)
    return bytes(out)


def decode_scalar_names_asset(data: bytes) -> dict[int, str]:
    """Reference Python decoder used by --self-test."""
    if len(data) < HEADER_STRUCT.size:
        raise ValueError("truncated TPNM header")
    magic, version, flags, block_size, prefix_count, tangut_count, run_count, block_count, stream_len = (
        HEADER_STRUCT.unpack_from(data, 0)
    )
    if magic != MAGIC or version != VERSION or block_size == 0:
        raise ValueError("invalid TPNM header")
    pos = HEADER_STRUCT.size
    prefix_ranges: list[tuple[int, int, str]] = []
    for _ in range(prefix_count):
        if pos + 9 > len(data):
            raise ValueError("truncated prefix range")
        start, end, plen = struct.unpack_from("<IIB", data, pos)
        pos += 9
        if pos + plen > len(data):
            raise ValueError("truncated prefix bytes")
        prefix_ranges.append((start, end, data[pos : pos + plen].decode("ascii")))
        pos += plen
    tangut_ranges: list[tuple[int, int, int]] = []
    for _ in range(tangut_count):
        if pos + TANGUT_STRUCT.size > len(data):
            raise ValueError("truncated tangut range")
        tangut_ranges.append(TANGUT_STRUCT.unpack_from(data, pos))
        pos += TANGUT_STRUCT.size
    runs: list[tuple[int, int, int]] = []
    for _ in range(run_count):
        if pos + RUN_STRUCT.size > len(data):
            raise ValueError("truncated run entry")
        runs.append(RUN_STRUCT.unpack_from(data, pos))
        pos += RUN_STRUCT.size
    offsets_size = (block_count + 1) * 4
    if pos + offsets_size > len(data):
        raise ValueError("truncated block offsets")
    block_offsets = list(struct.unpack_from(f"<{block_count + 1}I", data, pos))
    pos += offsets_size
    if block_offsets[0] != 0 or block_offsets[-1] != stream_len or pos + stream_len != len(data):
        raise ValueError("invalid block offset table or stream length")
    stream = data[pos:]

    out: dict[int, str] = {}
    for start, span_len, base_id in runs:
        for delta in range(span_len + 1):
            cp = start + delta
            entry_id = base_id + delta
            bidx = entry_id // block_size
            in_block = entry_id % block_size
            bpos = block_offsets[bidx]
            bend = block_offsets[bidx + 1]
            cur = bytearray()
            for j in range(in_block + 1):
                if bpos + 2 > bend:
                    raise ValueError("truncated stream entry")
                lcp = stream[bpos]
                slen = stream[bpos + 1]
                bpos += 2
                if lcp > len(cur) or bpos + slen > bend:
                    raise ValueError("corrupt stream entry")
                cur = cur[:lcp] + stream[bpos : bpos + slen]
                bpos += slen
            out[cp] = cur.decode("ascii")
    _ = flags, prefix_ranges, tangut_ranges
    return out


def self_test() -> None:
    repo_root = Path(__file__).resolve().parents[1]
    ucd_dir = repo_root / "bounded-unicode/tools/ucd-18.0.0"
    if not ucd_dir.is_dir():
        raise SystemExit(f"self-test: missing {ucd_dir}")

    # Bad-input checks
    try:
        decode_scalar_names_asset(b"BAD!")
    except ValueError:
        pass
    else:
        raise SystemExit("self-test: bad magic did not fail")

    with tempfile.TemporaryDirectory() as scratch:
        empty = Path(scratch)
        try:
            encode_scalar_names_asset(empty)
        except FileNotFoundError:
            pass
        else:
            raise SystemExit("self-test: missing UnicodeData.txt did not fail")

    asset = encode_scalar_names_asset(ucd_dir)
    decoded = decode_scalar_names_asset(asset)
    assert decoded[0x0003] == "END OF TEXT", decoded.get(0x0003)
    assert decoded[0x0041] == "LATIN CAPITAL LETTER A", decoded.get(0x0041)
    assert decoded[0x200B] == "ZERO WIDTH SPACE", decoded.get(0x200B)
    assert decoded[0x202E] == "RIGHT-TO-LEFT OVERRIDE", decoded.get(0x202E)
    assert decoded[0x0430] == "CYRILLIC SMALL LETTER A", decoded.get(0x0430)
    assert 0xE000 not in decoded
    assert 0xAC00 not in decoded  # algorithmic Hangul
    assert 0x4E00 not in decoded  # algorithmic CJK Unified
    assert 0x18800 not in decoded  # algorithmic Tangut component
    assert encode_scalar_names_asset(ucd_dir) == asset  # deterministic
    print(f"scalar_names_asset.py self-test passed ({len(asset)} bytes, {len(decoded)} table entries).")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--self-test", action="store_true", help="verify encoding and decoding against ucd-18.0.0")
    parser.add_argument("--ucd-dir", type=Path, help="directory containing UnicodeData.txt")
    parser.add_argument("--out", type=Path, help="output .bin asset path")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.ucd_dir or not args.out:
        parser.error("pass --self-test, or both --ucd-dir and --out")
    data = encode_scalar_names_asset(args.ucd_dir)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_bytes(data)
    return 0


if __name__ == "__main__":
    sys.exit(main())
