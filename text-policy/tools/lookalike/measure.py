"""Run the whole-word lookalike detectors on ordinary text and on published spoofs.

Offline, outside CI. From the repository root, after fetch.py (here) and
text-policy/tools/corpus/fetch.py have cached the pinned inputs:

    uv run --offline --no-project --python 3.14 --with pyarrow==27.0.0 \\
        --with openpyxl==3.1.5 --with et-xmlfile==2.0.0 \\
        python -I text-policy/tools/lookalike/measure.py

It reads FLORES-200 dev and devtest from the archive that ../corpus/sources.toml pins
(--archive PATH to read it from elsewhere; it must have the pinned digest) and the other
inputs from the cache (--cache DIR). It writes summary.json and wikipedia-hits.tsv to
--out (default text-policy/docs/evidence/lookalike/), and the full per-word records,
flores.json and wikipedia.json, to --work (default target/lookalike/work/).

Python's unicodedata supplies normalization and General_Category, so the Python
version is pinned: 3.14 has Unicode 16.0.0. Scripts and identifier status come from
the repository's UCD 18.0.0. A word is a maximal run of letters and marks
(lib.words); a target word is a Cyrillic or Greek one (detectors.word_script).
"""

import argparse
from collections import Counter
from functools import lru_cache
import hashlib
import importlib.metadata
import json
from pathlib import Path
import re
import sys
import tarfile
import tomllib
import unicodedata

sys.path.insert(0, str(Path(__file__).resolve().parent))
import lib  # noqa: E402
import detectors as det  # noqa: E402

ROOT = lib.ROOT
CORPUS_SOURCES = ROOT / "text-policy/tools/corpus/sources.toml"
MEMBER = re.compile(r"\./flores200_dataset/(dev|devtest)/([a-z]{3}_[A-Z][a-z]{3})\.(dev|devtest)")
WORD_KEYS = ("S", "S_strict", "S_chr", "D1", "D1_strict", "D1_67", "D1_67_L3", "D1_strict_67_L3",
             "D1_chr", "D1_chr_67_L3", "D2", "D2aux", "D2s", "D3and", "D3or", "D3or_67_L3")
NAMED = [
    ("xn--80ak6aa92e.com", "apple.com demo, Zheng 2017", "https://www.xudongz.com/blog/2017/idn-phishing/"),
    ("xn--c1adb74c.com", "here.com spoof, Roundcube issue 6891 (CVE-2019-15237)",
     "https://github.com/roundcube/roundcubemail/issues/6891"),
    ("xn--e1argc3h.com", "scope, UTS #39 section 4, placed under .com",
     "https://www.unicode.org/reports/tr39/tr39-34.html#Confusable_Detection"),
    ("\u0441\u0456\u0433\u0441\u04cf\u0435.com", "circle, UTS #39 section 4.1, lowercased as IDNA maps it",
     "https://www.unicode.org/reports/tr39/tr39-34.html#Whole_Script_Confusables"),
]
RUSSIAN = set("\u0430\u0431\u0432\u0433\u0434\u0435\u0451\u0436\u0437\u0438\u0439\u043a\u043b\u043c\u043d"
              "\u043e\u043f\u0440\u0441\u0442\u0443\u0444\u0445\u0446\u0447\u0448\u0449\u044a\u044b"
              "\u044c\u044d\u044e\u044f")


def flores_sentences(archive):
    """(variety, split, line number, text) for every dev and devtest sentence."""
    with tarfile.open(archive, "r:gz") as tar:
        for info in tar:
            m = MEMBER.fullmatch(info.name)
            if not m or not info.isreg():
                continue
            data = tar.extractfile(info).read()
            if b"\r" in data or not data.endswith(b"\n"):
                raise SystemExit(f"{info.name}: expected LF-terminated lines")
            for n, line in enumerate(data[:-1].split(b"\n"), 1):
                yield m.group(2), m.group(1), n, line.decode("utf-8")


@lru_cache(None)
def target_script_class():
    """A regular expression matching any character whose Script is Cyrillic or Greek."""
    cps = sorted(cp for cp, sc in lib.scripts().items() if sc in det.TARGET_SCRIPTS)
    runs = [[cps[0], cps[0]]]
    for cp in cps[1:]:
        if cp == runs[-1][1] + 1:
            runs[-1][1] = cp
        else:
            runs.append([cp, cp])
    return re.compile("[" + "".join(f"\\U{a:08x}-\\U{b:08x}" for a, b in runs) + "]")


def target_words(text):
    """(start, word) for each target word of text."""
    if not target_script_class().search(text):
        return []
    return [(st, w) for st, w in lib.words(text) if det.word_script(w)]


def run_flores(archive):
    per_variety, hits, english = {}, [], []
    sentences = 0
    for variety, split, n, line in flores_sentences(archive):
        sentences += 1
        if variety == "eng_Latn" and split == "dev":
            english.append(line)
        stats = per_variety.setdefault(variety, Counter())
        stats["sentences"] += 1
        tw = target_words(line)
        if not tw:
            continue
        stats["lines_with_target_words"] += 1
        stats["lines_mixed_latin_target"] += any(lib.script(c) == "Latin" for c in line)
        for st, w in tw:
            a = det.analyse_word(line, st, w)
            stats["target_words"] += 1
            for k in WORD_KEYS:
                stats[k] += a[k]
            if a["D1"] or a["D1_chr"] or a["D2"] or a["D2aux"]:
                hits.append({"id": f"{variety}.{split}:{n}", "word": det.esc(w), "script": a["script"],
                             "letters": a["nletters"], "latin_share": round(a["share"], 3),
                             "flags": [k for k in WORD_KEYS if a[k]], "fits": a["fits"],
                             "line": det.esc(line)})
    if sentences != 409_836:
        raise SystemExit(f"read {sentences} FLORES-200 sentences; dev and devtest have 409,836")
    return {"sentences": sentences, "per_variety": per_variety, "hits": hits}, english


def run_wikipedia(path):
    import pyarrow.parquet as pq

    table = pq.read_table(path, columns=["id", "title", "text"])
    ids, titles, texts = (table.column(c).to_pylist() for c in ("id", "title", "text"))
    tot, by_letters, one_letter, hits = Counter(), Counter(), Counter(), []
    for aid, title, text in zip(ids, titles, texts):
        tot["articles"] += 1
        paras = [p for p in text.split("\n") if p.strip()]
        tot["paragraphs"] += len(paras)
        for pi, para in enumerate(paras):
            tw = target_words(para)
            if not tw:
                continue
            tot["paragraphs_with_target_words"] += 1
            for st, w in tw:
                a = det.analyse_word(para, st, w)
                tot["target_words"] += 1
                tot["target_words_in_latin_dominant"] += a["LD"]
                for k in WORD_KEYS:
                    tot[k] += a[k]
                if a["D1"]:
                    by_letters[str(min(a["nletters"], 3))] += 1
                    if a["nletters"] == 1:
                        one_letter[det.esc(w)] += 1
                if a["D1"] or a["D1_chr"] or a["D2"]:
                    lo = max(0, st - 40)
                    hits.append({"id": f"simplewiki:{aid}:p{pi}", "title": title, "word": w,
                                 "script": a["script"], "letters": a["nletters"],
                                 "latin_share": round(a["share"], 3), "skeleton": a["skeleton"],
                                 "flags": [k for k in WORD_KEYS if a[k]], "fits": a["fits"],
                                 "excerpt": para[lo:st + len(w) + 40]})
    return {"totals": dict(tot), "D1_by_letters": dict(by_letters),
            "D1_one_letter_words": dict(one_letter.most_common()), "hits": hits}


def tally(rows):
    c = Counter(n=len(rows))
    for v in rows:
        for k in det.HOST_KEYS:
            c[k] += v["flags"][k]
    return dict(c)


def chromium_cases(path):
    """(host, verdict) for each punycode host the unit test expects a verdict for."""
    text = path.read_text(encoding="utf-8")
    cases = []
    for m in re.finditer(r'"([a-z0-9-]*xn--[a-z0-9.-]*)"', text):
        r = re.search(r"\b(kSafe|kUnsafe|kInvalid)\b|IDNSpoofCheckerResult::(k\w+)", text[m.end():m.end() + 400])
        if r:
            cases.append((m.group(1), r.group(1) or r.group(2)))
    return cases


def run_hosts():
    named = []
    for host, what, url in NAMED:
        v = det.host_verdicts(host)
        named.append({"host": det.esc(v["host"]), "what": what, "url": url,
                      "flags": v["flags"], "fits": v["fits"]})

    unique = {}
    for host, verdict in chromium_cases(lib.source("chromium-idn-spoof-checker-unittest")):
        v = det.host_verdicts(host)
        if v and v["any_target"] and det.whole_script(v):
            unique[host] = (verdict, v)
    unsafe = [v for verdict, v in unique.values() if verdict in ("kUnsafe", "kWholeScriptConfusable")]
    safe = [v for verdict, v in unique.values() if verdict == "kSafe"]
    chromium = {
        "unsafe": tally(unsafe),
        "unsafe_latin_skeleton": tally([v for v in unsafe if v["flags"]["S"]]),
        "unsafe_other": tally([v for v in unsafe if not v["flags"]["S"]]),
        "unsafe_missed_by_D1": [det.esc(v["host"]) for v in unsafe if not v["flags"]["D1_cc"]],
        "safe": tally(safe),
        "safe_hosts": [[det.esc(v["host"]), [k for k in det.HOST_KEYS if v["flags"][k]]] for v in safe],
        "other_verdicts": dict(Counter(verdict for verdict, v in unique.values()
                                       if verdict not in ("kUnsafe", "kWholeScriptConfusable", "kSafe"))),
    }

    import openpyxl

    with open(lib.source("idn-testing-testcases"), "rb") as f:
        rows = list(openpyxl.load_workbook(f, read_only=True).worksheets[0].iter_rows(values_only=True))
    categories = {}
    for row in rows[1:]:
        if not row[0]:
            continue
        v = det.host_verdicts(str(row[0]).strip())
        if v and v["any_target"] and det.whole_script(v):
            categories.setdefault(str(row[2]), []).append(v)
    hu = {c: {"all": tally(vs),
              "latin_skeleton": tally([v for v in vs if v["flags"]["S"]]),
              "latin_skeleton_ascii_tld": tally([v for v in vs if v["flags"]["S"]
                                                 and v["host"].rsplit(".", 1)[1].isascii()])}
          for c, vs in sorted(categories.items(), key=lambda x: int(x[0]))}
    return {"named": named, "chromium": chromium, "hu2021": hu}


def run_battery(english):
    """Frequent English words of 3+ letters spelled wholly with Cyrillic or Greek letters
    whose confusables.txt mapping is that ASCII letter."""
    subs = {}
    for x, target in lib.confusables().items():
        if len(target) == 1 and "a" <= target <= "z" and lib.script(x) in det.TARGET_SCRIPTS and x.islower():
            subs.setdefault(lib.script(x), {}).setdefault(target, []).append(x)
    allowed = lib.allowed()
    for d in subs.values():
        for k in d:
            d[k].sort(key=lambda x: (x not in RUSSIAN, ord(x) not in allowed, ord(x)))
    counts = Counter(w for line in english for w in re.findall(r"[a-z]+", line.lower()) if len(w) >= 3)
    stats, fits_per_locale, russian_words = {}, {}, []
    for w, _ in counts.most_common():
        for sc, d in subs.items():
            if not all(c in d for c in w):
                continue
            spellings = {"any": "".join(d[c][0] for c in w)}
            if sc == "Cyrillic":
                ru = [[x for x in d[c] if x in RUSSIAN] for c in w]
                if all(ru):
                    spellings["russian"] = "".join(r[0] for r in ru)
                    russian_words.append(w)
            for attacker, sp in spellings.items():
                key = f"{sc}/{attacker}"
                s = stats.setdefault(key, Counter())
                s["n"] += 1
                s["all_letters_identifier_allowed"] += all(ord(c) in allowed for c in sp)
                for k, val in det.host_verdicts(sp + ".com")["flags"].items():
                    s["host:" + k] += val
                ctx = f"Sign in to your {sp} account today"
                a = det.analyse_word(ctx, ctx.index(sp), sp)
                s["prose:D1"] += a["D1"]
                alone = det.analyse_word(sp, 0, sp)
                s["alone:D1"] += alone["D1"]
                s["alone:D2"] += alone["D2"]
                s["alone:S"] += alone["S"]
                if attacker == "any":
                    for loc in alone["fits"]:
                        fits_per_locale.setdefault(sc, Counter())[loc] += 1
    return {"stats": {k: dict(v) for k, v in stats.items()},
            "fits_per_locale": {sc: dict(c.most_common()) for sc, c in fits_per_locale.items()},
            "russian_words": russian_words}


def flores_summary(fl):
    tot = Counter()
    for s in fl["per_variety"].values():
        tot.update(s)
    with_target = {v: dict(s) for v, s in sorted(fl["per_variety"].items()) if s["target_words"]}
    return {"totals": dict(tot), "varieties_with_target_words": with_target, "hits": fl["hits"]}


def inputs(archive):
    out = {"flores200": {"archive_sha256": hashlib.sha256(archive.read_bytes()).hexdigest()}}
    for sid, s in lib.pinned().items():
        out[sid] = {"sha256": s["sha256"], "urls": s["urls"]}
    out["python"] = sys.version.split()[0]
    out["unicodedata"] = unicodedata.unidata_version
    for pkg in ("pyarrow", "openpyxl", "et-xmlfile"):
        out[pkg] = importlib.metadata.version(pkg)
    return out


def write_tsv(path, hits):
    """The Wikipedia words D1 flags with two letters or more, and every word D2 flags; the
    one-letter D1 words are counted in summary.json, all hits are in wikipedia.json."""
    with open(path, "w", encoding="ascii", newline="\n") as f:
        f.write("id\ttitle\tword\tletters\tlatin_share\tflags\tskeleton\texcerpt\n")
        for h in hits:
            if not ("D2" in h["flags"] or ("D1" in h["flags"] and h["letters"] > 1)):
                continue
            f.write("\t".join([h["id"], det.esc(h["title"]), det.esc(h["word"]), str(h["letters"]),
                               str(h["latin_share"]), ",".join(h["flags"]), det.esc(h["skeleton"]),
                               det.esc(h["excerpt"]).replace("\t", " ")]) + "\n")


def main():
    corpus = tomllib.loads(CORPUS_SOURCES.read_text(encoding="utf-8"))["source"]
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--archive", type=Path, default=ROOT / "target/corpus/sha256" / corpus["sha256"])
    parser.add_argument("--cache", type=Path, default=lib.CACHE)
    parser.add_argument("--out", type=Path, default=ROOT / "text-policy/docs/evidence/lookalike")
    parser.add_argument("--work", type=Path, default=ROOT / "target/lookalike/work")
    args = parser.parse_args()
    lib.CACHE = args.cache
    got = inputs(args.archive)
    if got["flores200"]["archive_sha256"] != corpus["sha256"]:
        raise SystemExit(f"{args.archive}: not the FLORES-200 archive {CORPUS_SOURCES} pins")
    args.out.mkdir(parents=True, exist_ok=True)
    args.work.mkdir(parents=True, exist_ok=True)

    hosts = run_hosts()
    fl, english = run_flores(args.archive)
    wk = run_wikipedia(lib.source("simplewiki-20231101"))
    summary = {
        "inputs": got,
        "flores200": flores_summary(fl),
        "wikipedia": {k: wk[k] for k in ("totals", "D1_by_letters", "D1_one_letter_words")},
        **hosts,
        "battery": run_battery(english),
    }
    for name, data in (("flores.json", fl), ("wikipedia.json", wk)):
        with open(args.work / name, "w", encoding="ascii") as f:
            json.dump(data, f, ensure_ascii=True, indent=1)
    with open(args.out / "summary.json", "w", encoding="ascii", newline="\n") as f:
        json.dump(summary, f, ensure_ascii=True, indent=1)
        f.write("\n")
    write_tsv(args.out / "wikipedia-hits.tsv", wk["hits"])


if __name__ == "__main__":
    main()
