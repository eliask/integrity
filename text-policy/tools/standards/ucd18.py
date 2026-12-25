"""Pinned Unicode 18.0.0 properties, normalization, width mapping and case conversion.

Never uses Python's built-in `unicodedata` (which follows the interpreter's Unicode release,
15.0.0 on Python 3.12). Reads every property directly from `bounded-unicode/tools/ucd-18.0.0/`
and the pinned files cached by `fetch.py` under `target/standards/sha256/`.
"""

from functools import lru_cache
import hashlib
from pathlib import Path
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[3]
UCD = ROOT / "bounded-unicode/tools/ucd-18.0.0"
SOURCES = Path(__file__).resolve().with_name("sources.toml")
CACHE = ROOT / "target/standards/sha256"

# Hangul algorithmic constants (TUS §3.12).
_S_BASE = 0xAC00
_L_BASE = 0x1100
_V_BASE = 0x1161
_T_BASE = 0x11A7
_L_COUNT = 19
_V_COUNT = 21
_T_COUNT = 28
_N_COUNT = _V_COUNT * _T_COUNT  # 588
_S_COUNT = _L_COUNT * _N_COUNT  # 11172


def _verify_cached(filename: str) -> Path:
    entries = {e["file"]: e for e in tomllib.loads(SOURCES.read_text(encoding="utf-8"))["source"]}
    entry = entries[filename]
    path = CACHE / filename
    if not path.exists():
        raise SystemExit(f"{path} missing; run text-policy/tools/standards/fetch.py")
    data = path.read_bytes()
    if len(data) != entry["size"] or hashlib.sha256(data).hexdigest() != entry["sha256"]:
        raise SystemExit(f"{path}: size or SHA-256 does not match sources.toml")
    return path


def _parse_ucd_lines(lines):
    for line in lines:
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        fields = [f.strip() for f in line.split(";")]
        rng = fields[0]
        if ".." in rng:
            lo, hi = rng.split("..")
            yield int(lo, 16), int(hi, 16), fields[1:]
        else:
            cp = int(rng, 16)
            yield cp, cp, fields[1:]


def _parse_ucd_file(path: Path):
    with open(path, encoding="utf-8") as f:
        yield from _parse_ucd_lines(f)


@lru_cache(1)
def _unicode_data():
    """Load UnicodeData.txt into per-codepoint dicts/arrays."""
    gc = ["Cn"] * 0x110000
    ccc = [0] * 0x110000
    bidi = {}
    canon_decomp = {}
    compat_decomp = {}
    width_map = {}
    simple_lower = {}
    simple_upper = {}
    assigned = [False] * 0x110000

    range_start = None
    with open(UCD / "UnicodeData.txt", encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n")
            if not line:
                continue
            parts = line.split(";")
            cp = int(parts[0], 16)
            name = parts[1]
            cat = parts[2]
            comb = int(parts[3])
            bc = parts[4]
            decomp = parts[5]
            low = parts[13]
            up = parts[12]

            if name.endswith(", First>"):
                range_start = cp
                continue
            if name.endswith(", Last>") and range_start is not None:
                for c in range(range_start, cp + 1):
                    gc[c] = cat
                    ccc[c] = comb
                    bidi[c] = bc
                    assigned[c] = True
                range_start = None
                continue

            gc[cp] = cat
            ccc[cp] = comb
            bidi[cp] = bc
            assigned[cp] = True

            if decomp:
                if decomp.startswith("<"):
                    tag, rest = decomp.split(">", 1)
                    tag = tag + ">"
                    seq = "".join(chr(int(x, 16)) for x in rest.split())
                    compat_decomp[cp] = seq
                    if tag in ("<wide>", "<narrow>"):
                        width_map[cp] = seq
                else:
                    seq = "".join(chr(int(x, 16)) for x in decomp.split())
                    canon_decomp[cp] = seq
                    compat_decomp[cp] = seq

            if low:
                simple_lower[cp] = int(low, 16)
            if up:
                simple_upper[cp] = int(up, 16)

    # Default Bidi_Class for unassigned code points (DerivedBidiClass rules).
    return {
        "gc": gc,
        "ccc": ccc,
        "bidi": bidi,
        "canon_decomp": canon_decomp,
        "compat_decomp": compat_decomp,
        "width_map": width_map,
        "simple_lower": simple_lower,
        "simple_upper": simple_upper,
        "assigned": assigned,
    }


def _default_bidi(cp: int) -> str:
    # Per Unicode 18.0.0 DerivedBidiClass.txt default ranges for unassigned code points.
    if (
        0x0600 <= cp <= 0x07BF
        or 0x0860 <= cp <= 0x08FF
        or 0xFB50 <= cp <= 0xFDCF
        or 0xFDF0 <= cp <= 0xFDFF
        or 0xFE70 <= cp <= 0xFEFF
        or 0x10D00 <= cp <= 0x10D3F
        or 0x10EC0 <= cp <= 0x10EFF
        or 0x1EC70 <= cp <= 0x1ECBF
        or 0x1ED00 <= cp <= 0x1ED4F
        or 0x1EE00 <= cp <= 0x1EEFF
    ):
        return "AL"
    if (
        0x0590 <= cp <= 0x05FF
        or 0x07C0 <= cp <= 0x085F
        or 0xFB1D <= cp <= 0xFB4F
        or 0x10800 <= cp <= 0x10FFF
        or 0x1E800 <= cp <= 0x1EFFF
    ):
        return "R"
    if 0x20A0 <= cp <= 0x20CF:
        return "ET"
    return "L"


def general_category(cp: int) -> str:
    return _unicode_data()["gc"][cp]


def combining_class(cp: int) -> int:
    return _unicode_data()["ccc"][cp]


def bidi_class(cp: int) -> str:
    b = _unicode_data()["bidi"].get(cp)
    return b if b is not None else _default_bidi(cp)


def is_assigned(cp: int) -> bool:
    return _unicode_data()["assigned"][cp]


@lru_cache(1)
def _prop_list():
    props = {}
    for lo, hi, fields in _parse_ucd_file(UCD / "PropList.txt"):
        name = fields[0]
        s = props.setdefault(name, set())
        s.update(range(lo, hi + 1))
    return {k: frozenset(v) for k, v in props.items()}


def has_prop(cp: int, name: str) -> bool:
    return cp in _prop_list().get(name, ())


@lru_cache(1)
def _derived_core_props():
    props = {}
    for lo, hi, fields in _parse_ucd_file(UCD / "DerivedCoreProperties.txt"):
        name = fields[0]
        s = props.setdefault(name, set())
        s.update(range(lo, hi + 1))
    return {k: frozenset(v) for k, v in props.items()}


def has_core_prop(cp: int, name: str) -> bool:
    return cp in _derived_core_props().get(name, ())


@lru_cache(1)
def _norm_props():
    exclusions = set()
    for lo, hi, fields in _parse_ucd_file(UCD / "DerivedNormalizationProps.txt"):
        if fields[0] == "Full_Composition_Exclusion":
            exclusions.update(range(lo, hi + 1))
    return frozenset(exclusions)


@lru_cache(1)
def _canonical_compositions():
    excl = _norm_props()
    comp = {}
    for cp, seq in _unicode_data()["canon_decomp"].items():
        if cp in excl:
            continue
        if len(seq) == 2:
            comp[(ord(seq[0]), ord(seq[1]))] = cp
    return comp


@lru_cache(1)
def _joining_types():
    jt = {}
    for lo, hi, fields in _parse_ucd_file(UCD / "DerivedJoiningType.txt"):
        for cp in range(lo, hi + 1):
            jt[cp] = fields[0]
    return jt


def joining_type(cp: int) -> str:
    return _joining_types().get(cp, "U")


@lru_cache(1)
def _hangul_syllable_type():
    hst = {}
    path = _verify_cached("HangulSyllableType.txt")
    for lo, hi, fields in _parse_ucd_file(path):
        for cp in range(lo, hi + 1):
            hst[cp] = fields[0]
    return hst


def hangul_syllable_type(cp: int) -> str:
    return _hangul_syllable_type().get(cp, "NA")


@lru_cache(1)
def _script_aliases():
    short_to_long = {}
    long_to_short = {}
    with open(UCD / "PropertyValueAliases.txt", encoding="utf-8") as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if not line.startswith("sc ;"):
                continue
            parts = [p.strip() for p in line.split(";")]
            short_to_long[parts[1]] = parts[2]
            long_to_short[parts[2]] = parts[1]
    return short_to_long, long_to_short


@lru_cache(1)
def _scripts():
    m = {}
    for lo, hi, fields in _parse_ucd_file(UCD / "Scripts.txt"):
        name = fields[0]
        for cp in range(lo, hi + 1):
            m[cp] = name
    return m


def script(cp: int) -> str:
    return _scripts().get(cp, "Unknown")


def script_short(cp: int) -> str:
    _, long_to_short = _script_aliases()
    return long_to_short.get(script(cp), "Zzzz")


@lru_cache(1)
def _script_extensions():
    short_to_long, _ = _script_aliases()
    m = {}
    for lo, hi, fields in _parse_ucd_file(UCD / "ScriptExtensions.txt"):
        sc_set = frozenset(short_to_long.get(s, s) for s in fields[0].split())
        for cp in range(lo, hi + 1):
            m[cp] = sc_set
    return m


def script_extensions(cp: int) -> frozenset[str]:
    return _script_extensions().get(cp, frozenset((script(cp),)))


def _decomp_hangul(cp: int):
    s_index = cp - _S_BASE
    if 0 <= s_index < _S_COUNT:
        l = _L_BASE + s_index // _N_COUNT
        v = _V_BASE + (s_index % _N_COUNT) // _T_COUNT
        t = _T_BASE + s_index % _T_COUNT
        if t != _T_BASE:
            return chr(l) + chr(v) + chr(t)
        return chr(l) + chr(v)
    return None


def _decompose_char(cp: int, compat: bool, table: dict) -> list[int]:
    h = _decomp_hangul(cp)
    if h is not None:
        return [ord(c) for c in h]
    seq = table.get(cp)
    if seq is None:
        return [cp]
    out = []
    for c in seq:
        out.extend(_decompose_char(ord(c), compat, table))
    return out


def _canonical_order(cps: list[int]) -> list[int]:
    ccc = _unicode_data()["ccc"]
    # Insertion sort on runs with ccc > 0.
    i = 1
    n = len(cps)
    while i < n:
        ci = ccc[cps[i]]
        if ci == 0:
            i += 1
            continue
        j = i
        while j > 0 and ccc[cps[j - 1]] > ci:
            cps[j], cps[j - 1] = cps[j - 1], cps[j]
            j -= 1
        i += 1
    return cps


def _compose(cps: list[int]) -> list[int]:
    if not cps:
        return cps
    ccc = _unicode_data()["ccc"]
    comp = _canonical_compositions()
    out = [cps[0]]
    starter_idx = 0 if ccc[cps[0]] == 0 else -1
    last_ccc = ccc[cps[0]]

    for ch in cps[1:]:
        ch_ccc = ccc[ch]
        if starter_idx >= 0 and (last_ccc == 0 and starter_idx == len(out) - 1 or last_ccc < ch_ccc):
            starter = out[starter_idx]
            # Hangul L + V -> LV
            if _L_BASE <= starter < _L_BASE + _L_COUNT and _V_BASE <= ch < _V_BASE + _V_COUNT:
                l_idx = starter - _L_BASE
                v_idx = ch - _V_BASE
                out[starter_idx] = _S_BASE + (l_idx * _V_COUNT + v_idx) * _T_COUNT
                continue
            # Hangul LV + T -> LVT
            if _S_BASE <= starter < _S_BASE + _S_COUNT and (starter - _S_BASE) % _T_COUNT == 0 and _T_BASE < ch < _T_BASE + _T_COUNT:
                out[starter_idx] = starter + (ch - _T_BASE)
                continue
            # General composition pair
            merged = comp.get((starter, ch))
            if merged is not None:
                out[starter_idx] = merged
                continue
        if ch_ccc == 0:
            starter_idx = len(out)
            last_ccc = 0
        else:
            last_ccc = ch_ccc
        out.append(ch)
    return out


def nfd(s: str) -> str:
    table = _unicode_data()["canon_decomp"]
    cps = []
    for c in s:
        cps.extend(_decompose_char(ord(c), False, table))
    return "".join(chr(c) for c in _canonical_order(cps))


def nfkd(s: str) -> str:
    table = _unicode_data()["compat_decomp"]
    cps = []
    for c in s:
        cps.extend(_decompose_char(ord(c), True, table))
    return "".join(chr(c) for c in _canonical_order(cps))


def nfc(s: str) -> str:
    table = _unicode_data()["canon_decomp"]
    cps = []
    for c in s:
        cps.extend(_decompose_char(ord(c), False, table))
    return "".join(chr(c) for c in _compose(_canonical_order(cps)))


def nfkc(s: str) -> str:
    table = _unicode_data()["compat_decomp"]
    cps = []
    for c in s:
        cps.extend(_decompose_char(ord(c), True, table))
    return "".join(chr(c) for c in _compose(_canonical_order(cps)))


def width_map(s: str) -> str:
    """RFC 8264 §5.2.1 width mapping: map <wide> and <narrow> compatibility chars."""
    wm = _unicode_data()["width_map"]
    return "".join(wm.get(ord(c), c) for c in s)


@lru_cache(1)
def _special_casing():
    uncond_lower = {}
    final_sigma = None
    path = _verify_cached("SpecialCasing.txt")
    for lo, _hi, fields in _parse_ucd_file(path):
        low_seq = "".join(chr(int(x, 16)) for x in fields[0].split()) if fields[0] else ""
        cond = fields[3] if len(fields) > 3 else ""
        if not cond:
            uncond_lower[lo] = low_seq
        elif cond == "Final_Sigma":
            final_sigma = (lo, low_seq)
    return uncond_lower, final_sigma


def _is_final_sigma(s: str, idx: int) -> bool:
    """Unicode Default Case Algorithm: Final_Sigma condition (TUS §3.13)."""
    # Preceded by Cased, ignoring Case_Ignorable.
    j = idx - 1
    found_cased = False
    while j >= 0:
        cp = ord(s[j])
        if has_core_prop(cp, "Case_Ignorable"):
            j -= 1
            continue
        found_cased = has_core_prop(cp, "Cased")
        break
    if not found_cased:
        return False
    # Not followed by Cased, ignoring Case_Ignorable.
    k = idx + 1
    n = len(s)
    while k < n:
        cp = ord(s[k])
        if has_core_prop(cp, "Case_Ignorable"):
            k += 1
            continue
        return not has_core_prop(cp, "Cased")
    return True


def to_lowercase(s: str) -> str:
    """Unicode Default Case Conversion toLowerCase() (language-independent)."""
    simple_lower = _unicode_data()["simple_lower"]
    uncond_lower, final_sigma = _special_casing()
    out = []
    for i, ch in enumerate(s):
        cp = ord(ch)
        if final_sigma and cp == final_sigma[0] and _is_final_sigma(s, i):
            out.append(final_sigma[1])
        elif cp in uncond_lower:
            out.append(uncond_lower[cp])
        elif cp in simple_lower:
            out.append(chr(simple_lower[cp]))
        else:
            out.append(ch)
    return "".join(out)


@lru_cache(1)
def _case_folding():
    m = {}
    path = _verify_cached("CaseFolding.txt")
    for lo, _hi, fields in _parse_ucd_file(path):
        status = fields[0]
        if status in ("C", "F"):
            m[lo] = "".join(chr(int(x, 16)) for x in fields[1].split())
    return m


def casefold(s: str) -> str:
    """Full Unicode CaseFolding (C+F status from CaseFolding.txt)."""
    cf = _case_folding()
    return "".join(cf.get(ord(c), c) for c in s)


@lru_cache(1)
def uts39_identifier_status():
    allowed = set()
    for lo, hi, fields in _parse_ucd_file(UCD / "IdentifierStatus.txt"):
        if fields[0] == "Allowed":
            allowed.update(range(lo, hi + 1))
    return frozenset(allowed)


@lru_cache(1)
def _read_uts39_member(member: str) -> list[str]:
    zpath = _verify_cached("uts39-data-18.0.0.zip")
    with zipfile.ZipFile(zpath) as z:
        return z.read(member).decode("utf-8").splitlines()


@lru_cache(1)
def uts39_identifier_type():
    m = {}
    for lo, hi, fields in _parse_ucd_lines(_read_uts39_member("IdentifierType.txt")):
        vals = frozenset(fields[0].split())
        for cp in range(lo, hi + 1):
            m[cp] = vals
    return m


@lru_cache(1)
def uts39_confusables():
    m = {}
    for lo, _hi, fields in _parse_ucd_lines(_read_uts39_member("confusables.txt")):
        m[lo] = "".join(chr(int(x, 16)) for x in fields[0].split())
    return m


@lru_cache(1)
def uts39_intentional():
    adj = {}
    for lo, _hi, fields in _parse_ucd_lines(_read_uts39_member("intentional.txt")):
        target = int(fields[0].split()[0], 16)
        adj.setdefault(lo, set()).add(target)
        adj.setdefault(target, set()).add(lo)
    return adj
