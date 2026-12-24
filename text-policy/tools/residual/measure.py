"""Measure which spellings each preset admits that still look identical, and what closing them costs.

Run from the repository root after prepare.py and a release build of text-inspect, at low
priority, one run at a time:
    nice -n 19 uv run --offline --no-project python -I text-policy/tools/residual/measure.py \
        --flores-archive PATH

The run has six parts, each written to text-policy/docs/evidence/residual/:
- pairs.json: the fixed example pairs of tests/fixtures/residual-choices.txt, graded at 32 px in
  each of the five font configurations, with the fonts that actually drew them. --only-pairs
  measures only these.
- probes.tsv: each probe changes one place of a short text to a candidate lookalike, such as a
  Cyrillic letter for a Latin one or U+00A0 for a space; its admission under prose@1, label@1
  and source@1, and its grade in each of the five font configurations at 32 px.
- sentences.json: the encoder. The first 40 FLORES-200 dev sentences of 14 languages are covers;
  every place where a choice survived as identical in all five configurations in isolation gets
  a random choice, one class at a time and all classes together. Covers a preset refuses or
  repairs are left out and counted. Each variant is admitted again and graded at 20 px.
- wrap.json: pairs that are identical on one line, laid out at widths from 3 to 16 em.
- covers.json: choice information on fixed covers, every combination of choices rendered.
- cost.json: the FLORES-200 sentences, of all 409,836 dev and devtest sentences, that contain
  each choice, and how many of them each preset accepts with the choice still in place.
Render pins (browser, fonts) and the text-inspect version go to pins.json.
"""

import argparse
import hashlib
import itertools
import json
import math
import random
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unicodedata
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT / "text-policy/tools/lookalike"))
sys.path.insert(0, str(ROOT / "text-policy/tools/corpus"))
import lib  # noqa: E402
from invisibles_incidence import sentences as flores_sentences  # noqa: E402

EVIDENCE = ROOT / "text-policy/docs/evidence/residual"
FIXTURE = ROOT / "text-policy/tests/fixtures/residual-choices.txt"
WORK = ROOT / "target/residual/work"
FONTS = ROOT / "target/residual/fonts"
PRESETS = ["prose@1", "label@1", "source@1"]
LANGS = ["eng_Latn", "fra_Latn", "deu_Latn", "vie_Latn", "rus_Cyrl", "ell_Grek", "tha_Thai",
         "khm_Khmr", "pes_Arab", "arb_Arab", "hin_Deva", "jpn_Jpan", "zho_Hans", "kor_Hang"]
PER_LANG = 40
SEED = 20261224
SEA = {"Thai", "Lao", "Khmer", "Myanmar"}
CONTEXTS = {"letter": ("ma", "no"), "digit": ("12", "45"), "punct": ("ab", "cd"), "space": ("ab", "cd"),
            "styled": ("ma", "no"), "canonical": ("ma", "no")}
WRAP_WIDTHS = list(range(3, 17)) + [40]
FLORES_SENTENCES = 409_836


def u(s):
    return " ".join(f"U+{ord(c):04X}" for c in s)


def name(c):
    return unicodedata.name(c, f"U+{ord(c):04X}")


def configurations():
    pins = json.loads((FONTS / "fonts.json").read_text())
    return {font: [font] + pins["fallback"] for font in pins["requested"]}


# ---------------------------------------------------------------------------------------------
# Probes


def skeleton_candidates(ch):
    """Single scalars whose UTS #39 skeleton equals ch's, plus its intentional.txt class."""
    sk = lib.skeleton(ch)
    out = {x for x in lib.confusables() if len(x) == 1 and lib.skeleton(x) == sk}
    out |= {x for x in lib.intentional_class(ch) if len(x) == 1}
    out.discard(ch)
    return sorted(out)


def make_probes():
    probes = []

    def add(cls, eligible, base, variant, note="", unit="char"):
        if base != variant:
            probes.append({"id": f"p{len(probes):05d}", "class": cls, "eligible": eligible, "base": base,
                           "variant": variant, "note": note, "unit": unit})

    for ch in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ":
        for alt in skeleton_candidates(ch):
            if unicodedata.category(alt)[0] != "C" and not alt.isspace():
                add("letter", ch, f"ma{ch}no", f"ma{alt}no", name(alt))
    for ch in "0123456789":
        for alt in skeleton_candidates(ch):
            if unicodedata.category(alt)[0] != "C":
                add("digit", ch, f"12{ch}45", f"12{alt}45", name(alt))
    for cp in [0x00A0, 0x1680, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007,
               0x2008, 0x2009, 0x200A, 0x202F, 0x205F, 0x3000, 0x2800]:
        add("space", " ", "ab cd", f"ab{chr(cp)}cd", name(chr(cp)))
    for ch in "-'.,:;!?\"/()\u2019\u2018\u201c\u201d\u2013\u2014\u2026\u00b7":
        for alt in skeleton_candidates(ch):
            if unicodedata.category(alt)[0] != "C" and not alt.isspace():
                add("punct", ch, f"ab{ch}cd", f"ab{alt}cd", name(alt))
    add("soft-hyphen", "letter|letter", "mano", "ma\u00adno", "one soft hyphen", unit="position")
    add("soft-hyphen", "letter|letter", "mano", "ma\u00ad\u00adno", "two soft hyphens", unit="position")
    for lig, letters in [("\ufb00", "ff"), ("\ufb01", "fi"), ("\ufb02", "fl"), ("\ufb03", "ffi"),
                         ("\ufb04", "ffl"), ("\ufb05", "st"), ("\ufb06", "st"), ("\u0133", "ij"),
                         ("\u0132", "IJ"), ("\u01c9", "lj"), ("\u01c8", "Lj"), ("\u01c7", "LJ"),
                         ("\u01cc", "nj"), ("\u01cb", "Nj"), ("\u01ca", "NJ"), ("\u01f3", "dz"),
                         ("\u01f2", "Dz"), ("\u01f1", "DZ"), ("\u01c6", "d\u017e"), ("\u02a3", "dz"),
                         ("\u2024\u2024\u2024", "..."), ("\u2026", "..."), ("\u2025", ".."),
                         ("\u203c", "!!"), ("\u2047", "??"), ("\u2048", "?!"), ("\u2049", "!?"),
                         ("\u33a1", "m\u00b2"), ("\u2116", "No"), ("\u2121", "TEL"), ("\u2122", "TM"),
                         ("\u0587", "\u0565\u0582"), ("\ufb13", "\u0574\u0576")]:
        add("ligature", letters, f"ma{letters}no", f"ma{lig}no", name(lig[0]))
    for base, alt, why in [("\u00e9", "e\u0301", "NFD"), ("\u00c5", "\u212b", "ANGSTROM SIGN"),
                           ("\u00c5", "A\u030a", "NFD"), ("K", "\u212a", "KELVIN SIGN"),
                           (";", "\u037e", "GREEK QUESTION MARK"), ("\u00b7", "\u0387", "GREEK ANO TELEIA"),
                           ("\u03a9", "\u2126", "OHM SIGN"), ("`", "\u1fef", "GREEK VARIA"),
                           ("\u2002", "\u2000", "EN QUAD"), ("\u2003", "\u2001", "EM QUAD"),
                           ("\ud55c", "\u1112\u1161\u11ab", "conjoining jamo"),
                           ("\u8c48", "\uf900", "CJK COMPATIBILITY IDEOGRAPH-F900"),
                           ("\u0915\u093c", "\u0958", "DEVANAGARI LETTER QA, composition-excluded"),
                           ("\u1ec7", "e\u0323\u0302", "NFD, Vietnamese"),
                           ("\u1ec7", "e\u0302\u0323", "marks in another order"),
                           ("\u00c7", "C\u0327", "NFD")]:
        add("canonical", base, f"ma{base}no", f"ma{alt}no", why)
    for base, vs, why in [("0", "\ufe00", "short diagonal stroke zero"), ("0", "\ufe0e", "text style"),
                          ("0", "\ufe0f", "emoji style without keycap"), ("1", "\ufe0e", "text style"),
                          ("1", "\ufe0f", "emoji style without keycap"), ("#", "\ufe0e", "text style"),
                          ("#", "\ufe0f", "emoji style"), ("*", "\ufe0e", "text style"),
                          ("\u00a9", "\ufe0e", "text style"), ("\u00a9", "\ufe0f", "emoji style"),
                          ("\u2122", "\ufe0e", "text style"), ("\u2122", "\ufe0f", "emoji style"),
                          ("\u263a", "\ufe0e", "text style"), ("\u263a", "\ufe0f", "emoji style"),
                          ("\u2764", "\ufe0e", "text style"), ("\u2764", "\ufe0f", "emoji style"),
                          ("\U0001f600", "\ufe0f", "FE0F after an emoji-presentation emoji"),
                          ("\U0001f600", "\ufe0e", "FE0E after an emoji-presentation emoji"),
                          ("\U0001f99c", "\ufe0f", "FE0F after an emoji with no registered pair"),
                          ("\u2018", "\ufe00", "non-fullwidth form"), ("\u2018", "\ufe01", "right-justified fullwidth form"),
                          ("\u2019", "\ufe00", "non-fullwidth form"), ("\u2019", "\ufe01", "left-justified fullwidth form"),
                          ("\u2019", "\ufe02", "Sibe form"),
                          ("\u201c", "\ufe00", "non-fullwidth form"), ("\u201d", "\ufe01", "left-justified fullwidth form"),
                          ("\u2229", "\ufe00", "with serifs"), ("\u2264", "\ufe00", "with slanted equal"),
                          ("\u845b", "\U000e0100", "Adobe-Japan1 ideographic variant"),
                          ("\u845b", "\U000e0101", "Adobe-Japan1 ideographic variant"),
                          ("\u8fbb", "\U000e0100", "ideographic variant"), ("\u8fbb", "\U000e0101", "ideographic variant"),
                          ("\u6f22", "\ufe00", "CJK compatibility ideograph FA47"),
                          ("\u4e00", "\U000e0100", "ideographic variant"),
                          ("\u1820", "\u180b", "Mongolian free variation selector 1")]:
        add("variation", base, f"a{base}b", f"a{base}{vs}b", why, unit="position")
    for cls, base, variant, why in [
        ("zwsp-thai", "\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35", "\u0e2a\u0e27\u0e31\u0e2a\u200b\u0e14\u0e35", "ZWSP between Thai letters"),
        ("zwsp-thai", "\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35", "\u0e2a\u0e27\u0e31\u0e2a\u200b\u200b\u0e14\u0e35", "two ZWSP between Thai letters"),
        ("zwsp-thai", "\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35", "\u0e2a\u200b\u0e27\u0e31\u0e2a\u0e14\u0e35", "ZWSP after the first Thai letter"),
        ("zwsp-khmer", "\u1780\u1798\u17d2\u1796\u17bb\u1787\u17b6", "\u1780\u1798\u17d2\u1796\u17bb\u200b\u1787\u17b6", "ZWSP between Khmer syllables"),
        ("zwnj-right-joining", "\u06a9\u0627\u0631\u0647\u0627", "\u06a9\u0627\u0631\u200c\u0647\u0627", "ZWNJ after REH, which joins on the right only"),
        ("zwnj-right-joining", "\u0628\u0627\u062f", "\u0628\u0627\u200c\u062f", "ZWNJ after ALEF"),
        ("zwnj-right-joining", "\u062f\u0631\u0633", "\u062f\u200c\u0631\u0633", "ZWNJ after DAL"),
        ("zwnj-right-joining", "\u06a9\u0627\u0631\u0647\u0627", "\u06a9\u0627\u0631\u200c\u200c\u0647\u0627", "two ZWNJ after REH"),
        ("zwnj-dual-joining", "\u0645\u06cc\u062e\u0648\u0627\u0647\u0645", "\u0645\u06cc\u200c\u062e\u0648\u0627\u0647\u0645", "ZWNJ after YEH, which joins on both sides"),
        ("zwnj-virama", "\u0915\u094d\u0937", "\u0915\u094d\u200c\u0937", "ZWNJ after a virama"),
        ("zwj-virama", "\u0915\u094d\u0937", "\u0915\u094d\u200d\u0937", "ZWJ after a virama"),
        ("zwj-virama-end", "\u0915\u094d \u0915", "\u0915\u094d\u200d \u0915", "ZWJ after a virama before a space"),
        ("zwnj-virama-end", "\u0915\u094d \u0915", "\u0915\u094d\u200c \u0915", "ZWNJ after a virama before a space"),
        ("zwj-dual-end", "\u06a9 \u0627", "\u06a9\u200d \u0627", "ZWJ after a dual-joining letter at a word end"),
        ("zwj-right-end", "\u062f \u0627", "\u062f\u200d \u0627", "ZWJ after a right-joining letter at a word end"),
        ("zwj-emoji", "\U0001f469\U0001f4bb", "\U0001f469\u200d\U0001f4bb", "ZWJ between two emoji, an RGI sequence"),
        ("zwnj-arabic-digit", "\u06f1\u06f2\u0645\u0627\u0647", "\u06f1\u06f2\u200c\u0645\u0627\u0647", "ZWNJ after an Extended Arabic-Indic digit"),
        ("direction-mark", "ab cd", "ab\u200e cd", "LRM beside a space between Latin words"),
        ("direction-mark", "ab cd", "ab\u200e\u200e cd", "two LRMs beside a space"),
        ("direction-mark", "\u05d0\u05d1 \u05d2", "\u05d0\u05d1\u200f \u05d2", "RLM after a Hebrew word"),
    ]:
        add(cls, "position", base, variant, why, unit="position")
    for base, alt in [("a", "\U0001d5ba"), ("a", "\U0001d68a"), ("a", "\U0001d41a"), ("I", "\u2160"),
                      ("V", "\u2164"), ("X", "\u2169"), ("L", "\u216c"), ("C", "\u216d"), ("D", "\u216e"),
                      ("M", "\u216f"), ("i", "\u2170"), ("v", "\u2174"), ("x", "\u2179"),
                      ("\u03bc", "\u00b5"), ("!", "\u01c3"), ("2", "\u00b2")]:
        add("styled", base, f"ma{base}no", f"ma{alt}no", name(alt))
    for base, variant, why in [("ab\ncd", "ab\r\ncd", "CRLF for LF"), ("ab\ncd", "ab \ncd", "trailing space"),
                               ("ab\ncd", "ab\t\ncd", "trailing tab"), ("ab cd", "ab  cd", "two spaces"),
                               ("        x", "\tx", "a tab for eight spaces at a line start"),
                               ("ab", "ab\n", "final line feed"), ("ab", "ab\n\n", "two final line feeds")]:
        add("layout", "position", base, variant, why, unit="position")
    return probes


# ---------------------------------------------------------------------------------------------
# Admission


class Inspector:
    """Admits texts with text-inspect under each preset, caching by (preset, text)."""

    def __init__(self, binary):
        self.binary = str(binary)
        self.cache = {}

    def version(self):
        return subprocess.run([self.binary, "--version"], check=True, capture_output=True, text=True).stdout.strip()

    def admit(self, preset, texts):
        """{text: (outcome, repairs, rules, output or None)} for each text."""
        todo = sorted({t for t in texts if (preset, t) not in self.cache})
        if todo:
            with tempfile.TemporaryDirectory(dir=WORK) as tmp:
                tmp = Path(tmp)
                paths = []
                for i, t in enumerate(todo):
                    p = tmp / f"{i:06d}.txt"
                    p.write_bytes(t.encode("utf-8"))
                    paths.append(p)
                (tmp / "list").write_text("\n".join(map(str, paths)) + "\n")
                run = subprocess.run([self.binary, "--policy", preset, "--format", "jsonl", "--files-from",
                                      str(tmp / "list")], capture_output=True)
                reports = {}
                for line in run.stdout.decode().splitlines():
                    d = json.loads(line)
                    reports[d["path"]] = d
                repaired = []
                for p, t in zip(paths, todo):
                    d = reports[str(p)]
                    rules = sorted({str(v.get("reason", {}).get("rule") or v.get("reason", {}).get("kind"))
                                    for v in d.get("refusal", {}).get("violations", {}).get("items", [])})
                    self.cache[(preset, t)] = [d["outcome"], d.get("repair_count", 0), rules,
                                               t if d["outcome"] == "pass" else None]
                    if d["outcome"] == "pass" and d.get("repair_count", 0):
                        repaired.append((p, t))
                if repaired:
                    (tmp / "repaired").write_text("\n".join(str(p) for p, _ in repaired) + "\n")
                    subprocess.run([self.binary, "--policy", preset, "--in-place", "--quiet", "--files-from",
                                    str(tmp / "repaired")], check=True)
                    for p, t in repaired:
                        self.cache[(preset, t)][3] = p.read_bytes().decode("utf-8")
        return {t: tuple(self.cache[(preset, t)]) for t in texts}


def probe_status(inspector, probes):
    for P in PRESETS:
        adm = inspector.admit(P, [x for p in probes for x in (p["base"], p["variant"])])
        for p in probes:
            b, v = adm[p["base"]], adm[p["variant"]]
            if b[0] != "pass":
                status = "base-refused"
            elif v[0] != "pass":
                status = "refused"
            elif b[3] == v[3]:
                status = "collapsed"
            else:
                status = "kept" if v[1] == 0 else "kept-after-repair"
            p.setdefault("admission", {})[P] = {"status": status, "rules": v[2], "output": v[3], "base_output": b[3]}


# ---------------------------------------------------------------------------------------------
# Rendering


def render(pairs, size, coverage=False):
    """Grade each {"id", "a", "b", "stacks", "wrap"?} with render.mjs; returns its results."""
    WORK.mkdir(parents=True, exist_ok=True)
    spec = WORK / "render-spec.json"
    out = WORK / "render-out.json"
    spec.write_text(json.dumps({"size": size, "coverage": coverage, "pairs": pairs}))
    subprocess.run(["node", str(HERE / "render.mjs"), str(spec), str(out)], check=True)
    return json.loads(out.read_text())


def by_pair(rendered, names):
    """{pair id: {config: result}}; stops if a pair lacks any of the configurations."""
    res = defaultdict(dict)
    for r in rendered["results"]:
        res[r["id"]][r["config"]] = r
    for pid, rs in res.items():
        missing = [n for n in names if n not in rs]
        if missing:
            sys.exit(f"{pid}: no result from {missing}")
    return res


def grade_letter(g):
    return {"identical": "=", "shifted": "~", "visible": "x"}[g]


# ---------------------------------------------------------------------------------------------
# Encoder


def joining_types():
    jt = {}
    for a, b, f in lib._ranges(lib.UCD / "DerivedJoiningType.txt"):
        for c in range(a, b + 1):
            jt[c] = f[0]
    return jt


def grapheme_break():
    gcb = {}
    for a, b, f in lib._ranges(lib.UCD / "GraphemeBreakProperty.txt"):
        for c in range(a, b + 1):
            gcb[c] = f[0]
    return gcb


def ivs_registry():
    n = {}
    for line in open(lib.UCD / "IVD_Sequences.txt", encoding="utf-8"):
        if line.startswith("#") or not line.strip():
            continue
        seq = line.split(";")[0].split()
        n.setdefault(int(seq[0], 16), set()).add(int(seq[1], 16))
    return {k: sorted(v) for k, v in n.items()}


def survivors(probes, grades, names):
    """Per preset, the choices whose probe the preset keeps unchanged and that are identical in
    every configuration, in the shape the encoder uses."""
    out = {}
    for P in PRESETS:
        s = {"subst": {}, "insert": set(), "vs": {}, "lig": {}}
        for p in probes:
            if p["admission"][P]["status"] != "kept" or p["class"] == "layout":
                continue
            if not all(grades[p["id"]][n]["grade"] == "identical" for n in names):
                continue
            cls = p["class"]
            if cls in CONTEXTS:
                pre, suf = CONTEXTS[cls]
                alt = p["variant"][len(pre):len(p["variant"]) - len(suf)]
                base = p["base"][len(pre):len(p["base"]) - len(suf)]
                (s["subst"] if len(base) == 1 else s["lig"]).setdefault(base, []).append(alt)
            elif cls == "ligature":
                s["lig"].setdefault(p["eligible"], []).append(p["variant"][2:-2])
            elif cls == "variation":
                s["vs"].setdefault(p["eligible"], []).append(p["variant"][1 + len(p["eligible"]):-1])
            elif cls in ("soft-hyphen", "zwsp-thai", "zwsp-khmer", "zwnj-right-joining"):
                s["insert"].add(cls)
            elif cls == "direction-mark" and p["variant"] == "ab\u200e cd":
                s["insert"].add("lrm-beside-space")
        if "1" in s["vs"]:
            for d in "023456789":
                s["vs"].setdefault(d, list(s["vs"]["1"]))
        s["nfd"] = any(len(a) > 1 for a in s["subst"].get("\u00e9", []))
        s["ivs"] = "\u845b" in s["vs"]
        out[P] = s
    return out


def places(text, surv, jt, gcb, ivs):
    """(kind, index, length, choices) for each place; choices[0] is the cover's own spelling."""
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        lig = next((letters for letters in sorted(surv["lig"], key=len, reverse=True)
                    if len(letters) > 1 and text.startswith(letters, i)), None)
        if lig:
            out.append(("lig", i, len(lig), [lig] + surv["lig"][lig]))
            i += len(lig)
            continue
        nxt = text[i + 1] if i + 1 < n else ""
        opts = [c] + surv["subst"].get(c, [])
        if len(opts) == 1 and surv["nfd"] and unicodedata.normalize("NFD", c) != c:
            opts.append(unicodedata.normalize("NFD", c))
        sel = surv["vs"].get(c)
        if sel and nxt not in ("\ufe0e", "\ufe0f", "\u20e3"):
            opts += [c + x for x in sel]
        if len(opts) > 1:
            out.append(("subst", i, 1, opts))
        if ivs.get(ord(c)) and surv["ivs"] and not sel and not (0xE0100 <= ord(nxt or "\0") <= 0xE01EF):
            out.append(("insert", i + 1, 0, [""] + [chr(x) for x in ivs[ord(c)]]))
        if "soft-hyphen" in surv["insert"] and nxt and lib.is_letter(c) and lib.is_letter(nxt) \
                and lib.script(c) in ("Latin", "Greek", "Cyrillic") and lib.script(nxt) == lib.script(c):
            out.append(("insert", i + 1, 0, ["", "\u00ad"]))
        if ({"zwsp-thai", "zwsp-khmer"} & surv["insert"]) and nxt \
                and lib.script(c) in SEA and lib.script(nxt) == lib.script(c) \
                and unicodedata.category(nxt) == "Lo" and gcb.get(ord(nxt)) not in ("Extend", "SpacingMark") \
                and (lib.is_letter(c) or lib.is_mark(c)) and unicodedata.combining(c) != 9:
            out.append(("insert", i + 1, 0, ["", "\u200b"]))
        if "zwnj-right-joining" in surv["insert"] and nxt and jt.get(ord(c)) == "R" \
                and lib.script(c) == "Arabic" and lib.script(nxt) == "Arabic" and lib.is_letter(nxt):
            out.append(("insert", i + 1, 0, ["", "\u200c"]))
        if "lrm-beside-space" in surv["insert"] and c == " ":
            out.append(("lrm", i, 0, ["", "\u200e"]))
            out.append(("lrm", i + 1, 0, ["", "\u200e"]))
        i += 1
    return out


def word_places(text, surv):
    """Whole Latin words every letter of which has a Cyrillic alternative."""
    out = []
    for st, w in lib.words(text):
        if not all(lib.script(c) == "Latin" for c in w if lib.is_letter(c)):
            continue
        cyr = []
        for c in w:
            alts = [a for a in surv["subst"].get(c, []) if len(a) == 1 and lib.script(a) == "Cyrillic"]
            if not alts:
                break
            cyr.append(alts[0])
        else:
            out.append(("word", st, len(w), [w, "".join(cyr)]))
    return out


def opt_class(kind, opt):
    if kind == "word":
        return "whole-word-cyrillic"
    if kind == "lig":
        return "ligature"
    if kind == "lrm":
        return "lrm-beside-space"
    if kind == "insert":
        return {"\u00ad": "soft-hyphen", "\u200b": "zwsp", "\u200c": "zwnj"}.get(opt, "variation-selector")
    if len(opt) > 1 and any(0xFE00 <= ord(x) <= 0xFE0F or 0xE0100 <= ord(x) <= 0xE01EF for x in opt):
        return "variation-selector"
    if len(opt) > 1:
        return "canonical-nfd"
    o = ord(opt)
    if opt.isspace():
        return "space"
    if o in (0x2010, 0x2011):
        return "hyphen"
    if 0x1D400 <= o <= 0x1D7FF:
        return "math-styled"
    if 0x2160 <= o <= 0x217F:
        return "roman-numeral"
    if 0x1D00 <= o <= 0x1D2B or 0xA730 <= o <= 0xA731:
        return "small-capital"
    if lib.script(opt) in ("Cyrillic", "Greek"):
        return "letter-cyrillic-greek"
    if lib.is_letter(opt) or lib.is_mark(opt):
        return "letter-other-script"
    return "punct-other"


def apply(text, choices, rng, only=None, repeat=1):
    """One random choice per place, keeping only options of class `only`. With repeat > 1, an
    insertion place takes 0 to `repeat` copies. Returns (variant, attempted bits)."""
    bits = 0.0
    edits = []
    for kind, i, length, opts in choices:
        allowed = [opts[0]] + [o for o in opts[1:] if only is None or opt_class(kind, o) == only]
        if repeat > 1 and kind == "lrm" and len(allowed) == 2:
            allowed = [allowed[1] * k for k in range(repeat + 1)]
        if len(allowed) < 2:
            continue
        bits += math.log2(len(allowed))
        k = rng.randrange(len(allowed))
        if k:
            edits.append((i, length, allowed[k]))
    for i, length, rep in sorted(edits, reverse=True):
        text = text[:i] + rep + text[i + length:]
    return text, bits


def flores_dev(archive):
    """{variety: [first PER_LANG dev sentences]} for LANGS."""
    out = defaultdict(list)
    for variety, sid, text in flores_sentences(archive):
        if variety in LANGS and ":dev:" in sid and len(out[variety]) < PER_LANG:
            out[variety].append((sid, text))
    return out


def encode(dev, surv):
    jt, gcb, ivs = joining_types(), grapheme_break(), ivs_registry()
    rng = random.Random(SEED)
    records = []
    for P in PRESETS:
        for lang in LANGS:
            for sid, line in dev[lang]:
                choices = places(line, surv[P], jt, gcb, ivs)
                if P == "label@1":
                    choices += word_places(line, surv["prose@1"])
                    spans = [(i, i + L) for k, i, L, o in choices if k == "word"]
                    choices = [c for c in choices if c[0] == "word" or not any(a <= c[1] < b for a, b in spans)]
                classes = sorted({opt_class(k, o) for k, i, L, opts in choices for o in opts[1:]})
                runs = [(None, 1)] + [(c, 1) for c in classes]
                if "lrm-beside-space" in classes:
                    runs.append(("lrm-beside-space", 3))
                for only, repeat in runs:
                    variant, bits = apply(line, choices, rng, only, repeat)
                    if bits == 0:
                        continue
                    cls = (only or "all") + ("-up-to-3" if repeat > 1 else "")
                    records.append({"id": f"e{len(records):05d}", "preset": P, "lang": lang, "sentence": sid,
                                    "class": cls, "bits": round(bits, 3), "cover": line, "variant": variant})
    return records


# ---------------------------------------------------------------------------------------------
# Corpus incidence and cost


def incidence_classes(line, jt):
    found = set()
    for i, c in enumerate(line):
        o = ord(c)
        prev = line[i - 1] if i else ""
        nxt = line[i + 1] if i + 1 < len(line) else ""
        if o == 0x00A0:
            found.add("U+00A0")
        elif o == 0x202F:
            found.add("U+202F")
        elif 0x2000 <= o <= 0x200A or o == 0x205F:
            found.add("other typographic spaces")
        elif o in (0x2010, 0x2011):
            found.add("U+2010, U+2011")
        elif o == 0x00AD:
            found.add("U+00AD")
            if nxt == "\u00ad":
                found.add("repeated U+00AD")
        elif o in (0x200E, 0x200F, 0x061C):
            found.add("direction marks")
            if nxt in ("\u200e", "\u200f", "\u061c"):
                found.add("repeated direction marks")
        elif o == 0x200C:
            if prev and jt.get(ord(prev)) == "R" and lib.script(prev) == "Arabic" and nxt and lib.script(nxt) == "Arabic":
                found.add("U+200C after a right-joining Arabic letter")
        elif o == 0x200B:
            if prev and nxt and lib.script(prev) in SEA and lib.script(nxt) in SEA:
                found.add("U+200B between Southeast Asian letters")
        elif 0xFE00 <= o <= 0xFE0F or 0xE0100 <= o <= 0xE01EF:
            found.add("variation selectors")
        elif 0xFB00 <= o <= 0xFB06:
            found.add("Latin ligatures")
        elif 0x2160 <= o <= 0x217F:
            found.add("Roman numerals")
        elif 0x1D400 <= o <= 0x1D7FF:
            found.add("mathematical letters")
    for _, w in lib.words(line):
        scripts = {lib.script(x) for x in w if lib.is_letter(x)}
        if "Latin" in scripts and scripts & {"Cyrillic", "Greek"}:
            found.add("Cyrillic or Greek letter in a Latin word")
            break
    if unicodedata.normalize("NFC", line) != line:
        found.add("not NFC")
    if "  " in line:
        found.add("two spaces in a row")
    if any(ord(c) in (0x200E, 0x200F, 0x061C) for c in line) and not any(
            unicodedata.bidirectional(c) in ("R", "AL") for c in line):
        found.add("direction marks with no right-to-left letter")
    return found


def cost(archive, inspector):
    jt = joining_types()
    per_class = defaultdict(list)
    varieties = defaultdict(Counter)
    total = 0
    for variety, sid, text in flores_sentences(archive):
        total += 1
        for c in incidence_classes(text, jt):
            per_class[c].append((sid, text))
            varieties[c][variety] += 1
    if total != FLORES_SENTENCES:
        sys.exit(f"read {total} FLORES-200 sentences, expected {FLORES_SENTENCES}")
    out = {"sentences": total, "classes": {}}
    for c, rows in sorted(per_class.items()):
        entry = {"sentences": len(rows), "varieties": len(varieties[c]),
                 "top": varieties[c].most_common(4), "examples": [sid for sid, _ in rows[:3]], "presets": {}}
        for P in PRESETS:
            adm = inspector.admit(P, [t for _, t in rows])
            kept = sum(1 for _, t in rows if adm[t][0] == "pass" and c in incidence_classes(adm[t][3], jt))
            refused = sum(1 for _, t in rows if adm[t][0] != "pass")
            entry["presets"][P] = {"kept": kept, "refused": refused, "removed": len(rows) - kept - refused}
        out["classes"][c] = entry
    return out


# ---------------------------------------------------------------------------------------------
# Fixed covers and wrapping


COVERS = [
    ("prose@1", "lrm-beside-space", "The cat sat on the mat.",
     lambda t: [("lrm", i, 0, ["", "\u200e"]) for k, ch in enumerate(t) if ch == " " for i in (k, k + 1)]),
    ("label@1", "zwnj", "\u06a9\u0627\u0631\u0647\u0627\u06cc \u062f\u0631\u0633\u06cc",
     lambda t: [("insert", k + 1, 0, ["", "\u200c"]) for k, ch in enumerate(t[:-1])
                if joining_types().get(ord(ch)) == "R" and lib.is_letter(t[k + 1])]),
    ("source@1", "zwsp", "\u1780\u1798\u17d2\u1796\u17bb\u1787\u17b6\u1782\u17ba\u1787\u17b6\u1794\u17d2\u179a\u1791\u17c1\u179f",
     None),
]


def wrap_cases():
    """(id, note, a, b): text that the one-line canvas shows identically, to lay out wrapped."""
    return [
        ("nbsp-percent", "U+00A0 for the space before a percent sign", "Le taux atteint 20 % en 2026 selon les chiffres.",
         "Le taux atteint 20\u00a0% en 2026 selon les chiffres."),
        ("nnbsp-colon", "U+202F for the space before a colon", "Il a dit : nous partons demain matin.",
         "Il a dit\u202f: nous partons demain matin."),
        ("soft-hyphen", "U+00AD inside a long word", "Die Donaudampfschifffahrtsgesellschaft fuhr ab.",
         "Die Donau\u00addampf\u00adschiff\u00adfahrts\u00adgesellschaft fuhr ab."),
        ("nb-hyphen", "U+2011 for the hyphen of a compound", "We met the editor-in-chief yesterday afternoon.",
         "We met the editor\u2011in\u2011chief yesterday afternoon."),
        ("zwsp-khmer", "U+200B between Khmer words",
         "\u1781\u17d2\u1789\u17bb\u17c6\u1785\u17bc\u179b\u1785\u17b7\u178f\u17d2\u178f\u17a2\u17b6\u1793\u179f\u17c0\u179c\u1797\u17c5",
         "\u1781\u17d2\u1789\u17bb\u17c6\u200b\u1785\u17bc\u179b\u1785\u17b7\u178f\u17d2\u178f\u200b\u17a2\u17b6\u1793\u200b\u179f\u17c0\u179c\u1797\u17c5"),
        ("lrm-space", "U+200E beside each space", "The cat sat on the mat today.",
         "The\u200e cat \u200esat\u200e on the\u200e mat today."),
        ("two-spaces", "two spaces for one in normal HTML flow", "The cat sat on the mat today.",
         "The cat  sat on the  mat today."),
    ]


# ---------------------------------------------------------------------------------------------


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--flores-archive", type=Path, required=True,
                        help="the FLORES-200 archive pinned in text-policy/tools/corpus/sources.toml")
    parser.add_argument("--text-inspect", type=Path, default=ROOT / "target/release/text-inspect")
    parser.add_argument("--skip-cost", action="store_true", help="leave cost.json as it is")
    parser.add_argument("--only-pairs", action="store_true", help="measure only the fixed example pairs")
    args = parser.parse_args()
    pinned = tomllib.loads((ROOT / "text-policy/tools/corpus/sources.toml").read_text())["source"]["sha256"]
    digest = hashlib.sha256(args.flores_archive.read_bytes()).hexdigest()
    if digest != pinned:
        sys.exit(f"{args.flores_archive}: SHA-256 {digest}; sources.toml pins {pinned}")
    WORK.mkdir(parents=True, exist_ok=True)
    EVIDENCE.mkdir(parents=True, exist_ok=True)
    inspector = Inspector(args.text_inspect)
    stacks = configurations()
    names = list(stacks)

    # 0. The fixed example pairs of the admission table, at 32 px.
    fixed = []
    for line in FIXTURE.read_text().splitlines():
        if line and not line.startswith("#"):
            cols = line.split("|")
            fixed.append((cols[0], *("".join(chr(int(h, 16)) for h in cols[k].split()) for k in (2, 3))))
    layout = {i for i, a, b in fixed if any(c in a + b for c in "\n\r") or "  " in b or b.endswith(" ")}
    rendered = render([{"id": i, "a": a, "b": b, "stacks": stacks, **({"wrap": [40], "white_space": "pre"}
                                                                     if i in layout else {})}
                       for i, a, b in fixed], 32, coverage=True)
    graded = by_pair(rendered, names)
    browser = rendered["browser"]

    def result(i, n):
        return graded[i][n]["wrap"]["40"] if i in layout else graded[i][n]

    def family(f):
        return f["family"] if f["custom"] else f"{f['family']} (system)"

    (EVIDENCE / "pairs.json").write_text(json.dumps({"size_px": 32, "configurations": names, "pairs": [
        {"id": i, "drawn": "pre" if i in layout else "canvas",
         "grades": {n: result(i, n)["grade"] for n in names},
         "max_shift_em": {n: result(i, n)["max_shift_em"] for n in names},
         "fonts": {n: sorted({family(f) for f in graded[i][n]["fonts_a"] + graded[i][n]["fonts_b"]}) for n in names}}
        for i, _, _ in fixed]}, indent=1, ensure_ascii=True) + "\n")
    if args.only_pairs:
        write_pins(browser, inspector, pinned)
        return

    # 1. Isolated probes at 32 px.
    probes = make_probes()
    probe_status(inspector, probes)
    pairs, seen = [], {}
    for p in probes:
        for P in PRESETS:
            a = p["admission"][P]
            if a["status"] in ("kept", "kept-after-repair"):
                key = (a["base_output"], a["output"])
                if key not in seen:
                    seen[key] = f"r{len(seen):05d}"
                    pair = {"id": seen[key], "a": key[0], "b": key[1], "stacks": stacks}
                    if p["class"] == "layout":
                        pair.update(wrap=[40], white_space="pre")
                    pairs.append(pair)
                a["pair"] = seen[key]
    rendered = render(pairs, 32)
    graded = by_pair(rendered, names)
    browser = rendered["browser"]

    def probe_grades(p, P):
        a = p["admission"][P]
        if "pair" not in a:
            return None
        rs = graded[a["pair"]]
        return {n: (rs[n]["wrap"]["40"] if "wrap" in rs[n] else rs[n]) for n in names}

    per_probe = {}
    for p in probes:
        g = next((probe_grades(p, P) for P in PRESETS if probe_grades(p, P)), None)
        per_probe[p["id"]] = g or {n: {"grade": "identical"} for n in names}
    surv = survivors(probes, per_probe, names)
    lines = ["# One probe per line: what each preset does with the variant, and its grade at 32 px in each",
             f"# configuration ({', '.join(names)}): = identical, ~ shifted, x visible, - not admitted",
             f"# as a distinct spelling by any preset. {browser}; text-inspect {inspector.version()}.",
             "id\tclass\tbase\tvariant\tnote\t" + "\t".join(PRESETS) + "\tgrades"]
    for p in probes:
        g = per_probe[p["id"]]
        shown = any(probe_grades(p, P) for P in PRESETS)
        lines.append("\t".join([p["id"], p["class"], u(p["base"]), u(p["variant"]), p["note"]] +
                               [p["admission"][P]["status"] + (":" + ",".join(p["admission"][P]["rules"])
                                                                if p["admission"][P]["status"] == "refused" else "")
                                for P in PRESETS] +
                               ["".join(grade_letter(g[n]["grade"]) for n in names) if shown else "-----"]))
    (EVIDENCE / "probes.tsv").write_text("\n".join(lines) + "\n")

    # Fonts that actually drew the probes' scripts.
    cov_pairs = [{"id": f"cov-{lang}", "a": t, "b": t, "stacks": stacks, "coverage": True}
                 for lang, t in [("Latin", "manoab cd"), ("Han", "a\u845bb\u8fbb\u6f22\u4e00"),
                                 ("Thai", "\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35"),
                                 ("Khmer", "\u1780\u1798\u17d2\u1796\u17bb\u1787\u17b6"),
                                 ("Persian", "\u06a9\u0627\u0631\u0647\u0627"),
                                 ("Devanagari", "\u0915\u094d\u0937"), ("Hebrew", "\u05d0\u05d1 \u05d2"),
                                 ("curly quotes", "a\u2018b\u2019c\u201cd\u201de"),
                                 ("emoji", "\u263a\u2764\U0001f600\U0001f99c"),
                                 ("Mongolian", "a\u1820b")]]

    # 2. The encoder at 20 px.
    dev = flores_dev(args.flores_archive)
    records = encode(dev, surv)
    for P in PRESETS:
        rs = [r for r in records if r["preset"] == P]
        adm = inspector.admit(P, [x for r in rs for x in (r["cover"], r["variant"])])
        for r in rs:
            c, v = adm[r["cover"]], adm[r["variant"]]
            r["cover_ok"] = c[0] == "pass" and c[1] == 0
            r["variant_ok"] = v[0] == "pass" and v[1] == 0
            r["variant_admission"] = [v[0], v[1], v[2]]
    covers_used = {(r["preset"], r["cover"]) for r in records}
    excluded = Counter()
    for P in PRESETS:
        adm = inspector.admit(P, [t for lang in LANGS for _, t in dev[lang]])
        for lang in LANGS:
            for _, t in dev[lang]:
                if adm[t][0] != "pass":
                    excluded[(P, lang, "refused")] += 1
                elif adm[t][1]:
                    excluded[(P, lang, "repaired")] += 1
    pairs = [{"id": r["id"], "a": r["cover"], "b": r["variant"], "stacks": stacks}
             for r in records if r["cover_ok"] and r["variant_ok"]]
    rendered = render(pairs + cov_pairs + [{"id": f"cov-{lang}", "a": dev[lang][0][1], "b": dev[lang][0][1],
                                            "stacks": stacks, "coverage": True} for lang in LANGS], 20)
    graded20 = by_pair(rendered, names)
    for r in records:
        if r["id"] in graded20:
            r["grades"] = {n: graded20[r["id"]][n]["grade"] for n in names}
            r["max_shift_em"] = max(graded20[r["id"]][n]["max_shift_em"] or 0 for n in names)
    coverage = {}
    for pid, rs in graded20.items():
        if pid.startswith("cov-"):
            coverage[pid[4:]] = {n: [f["family"] for f in rs[n]["fonts_a"]] for n in names}
    agg = {}
    for r in records:
        key = f"{r['preset']} {r['class']}"
        a = agg.setdefault(key, {"preset": r["preset"], "class": r["class"], "variants": 0, "admitted_unchanged": 0,
                                 "complete": 0, "identical": 0, "identical_or_shifted": 0, "attempted_bits": 0.0,
                                 "identical_bits": 0.0, "per_config_identical": Counter(), "languages": {},
                                 "draws_equal_to_cover": 0})
        if not r["cover_ok"]:
            continue
        if r["variant"] == r["cover"]:
            a["draws_equal_to_cover"] += 1
            continue
        a["variants"] += 1
        a["attempted_bits"] += r["bits"]
        lang = a["languages"].setdefault(r["lang"], [0, 0])
        lang[0] += 1
        if not r["variant_ok"]:
            continue
        a["admitted_unchanged"] += 1
        if "grades" not in r or len(r["grades"]) != len(names):
            continue
        a["complete"] += 1
        for n in names:
            a["per_config_identical"][n] += r["grades"][n] == "identical"
        if all(g == "identical" for g in r["grades"].values()):
            a["identical"] += 1
            a["identical_bits"] += r["bits"]
            lang[1] += 1
        if all(g in ("identical", "shifted") for g in r["grades"].values()):
            a["identical_or_shifted"] += 1
    classes = []
    for key, a in sorted(agg.items()):
        if not a["variants"]:
            continue
        classes.append({**a, "per_config_identical": dict(a["per_config_identical"]),
                        "mean_attempted_bits": round(a["attempted_bits"] / a["variants"], 1),
                        "mean_bits_among_identical": round(a["identical_bits"] / a["identical"], 1) if a["identical"] else None,
                        "attempted_bits": round(a["attempted_bits"], 1), "identical_bits": round(a["identical_bits"], 1)})
    (EVIDENCE / "sentences.json").write_text(json.dumps({
        "covers": {lang: PER_LANG for lang in LANGS}, "seed": SEED, "configurations": names, "size_px": 20,
        "covers_excluded": {f"{P} {lang} {why}": n for (P, lang, why), n in sorted(excluded.items())},
        "survivors_in_isolation": {P: {"substitutions": sum(len(v) for v in s["subst"].values()),
                                       "selectors": sorted(u(k) for k in s["vs"]), "insertions": sorted(s["insert"]),
                                       "ligatures": sorted(s["lig"]), "nfd": s["nfd"], "ivs": s["ivs"]}
                                   for P, s in surv.items()},
        "fonts_that_drew": coverage, "classes": classes}, indent=1, ensure_ascii=True) + "\n")
    (WORK / "records.json").write_text(json.dumps(records, ensure_ascii=True))

    # 3. Wrapping.
    wpairs = [{"id": cid, "a": a, "b": b, "stacks": stacks, "wrap": WRAP_WIDTHS} for cid, _, a, b in wrap_cases()]
    one_line = by_pair(render([{**p, "wrap": None} for p in wpairs], 20), names)
    wrapped = by_pair(render(wpairs, 20), names)
    wrap_out = []
    for cid, note, a, b in wrap_cases():
        row = {"case": cid, "note": note, "a": u(a) if not a.isascii() else a, "b": u(b),
               "one_line": {n: one_line[cid][n]["grade"] for n in names}, "wrapped": {}}
        for n in names:
            row["wrapped"][n] = {em: g["grade"] for em, g in wrapped[cid][n]["wrap"].items()}
        wrap_out.append(row)
    (EVIDENCE / "wrap.json").write_text(json.dumps({"widths_em": WRAP_WIDTHS, "size_px": 20, "cases": wrap_out},
                                                   indent=1, ensure_ascii=True) + "\n")

    # 4. Fixed covers: every combination of the choices.
    cover_out = []
    for P, cls, text, slots in COVERS:
        choice_places = slots(text) if slots else [p for p in places(text, surv[P], joining_types(),
                                                                      grapheme_break(), ivs_registry())
                                                    if opt_class(p[0], p[3][1]) == cls]
        k = len(choice_places)
        variants = []
        for combo in itertools.product([0, 1], repeat=k):
            t = text
            for (kind, i, length, opts), pick in sorted(zip(choice_places, combo), key=lambda x: -x[0][1]):
                if pick:
                    t = t[:i] + opts[1] + t[i + length:]
            variants.append(t)
        adm = inspector.admit(P, variants)
        accepted = [t for t in variants if adm[t][0] == "pass" and adm[t][1] == 0]
        distinct = sorted(set(accepted))
        res = by_pair(render([{"id": f"c{i:05d}", "a": text, "b": t, "stacks": stacks} for i, t in enumerate(distinct)],
                             20), names)
        same = sum(1 for i in range(len(distinct)) if all(res[f"c{i:05d}"][n]["grade"] == "identical" for n in names))
        cover_out.append({"preset": P, "choice": cls, "cover": u(text) if not text.isascii() else text,
                          "places": k, "combinations": len(variants), "accepted_unchanged": len(accepted),
                          "distinct_accepted": len(distinct), "identical_in_all_configurations": same,
                          "choice_information_bits": round(math.log2(same), 3) if same else 0,
                          "sum_of_places_bits": k})
    (EVIDENCE / "covers.json").write_text(json.dumps({"size_px": 20, "configurations": names, "covers": cover_out},
                                                     indent=1, ensure_ascii=True) + "\n")

    # 5. Cost of closing each choice, over all of FLORES-200.
    if not args.skip_cost:
        (EVIDENCE / "cost.json").write_text(json.dumps(cost(args.flores_archive, inspector), indent=1,
                                                       ensure_ascii=True) + "\n")

    write_pins(browser, inspector, pinned)
    print(f"{len(probes)} probes, {len(records)} encoder variants, {browser}")


def write_pins(browser, inspector, flores_sha256):
    fonts = json.loads((FONTS / "fonts.json").read_text())
    (EVIDENCE / "pins.json").write_text(json.dumps({
        "browser": browser, "text_inspect": inspector.version(),
        "flores_archive_sha256": flores_sha256, "fonts": fonts["fonts"],
        "requested": fonts["requested"], "fallback": fonts["fallback"]}, indent=1) + "\n")


if __name__ == "__main__":
    main()
