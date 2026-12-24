"""Unicode data for the lookalike measurements.

Scripts, script extensions and identifier status come from the repository's UCD 18.0.0
directory. confusables.txt and intentional.txt (UTS #39 18.0.0) and the CLDR 49 exemplars
are read from the zips that fetch.py caches as CACHE/<sha256>; set lib.CACHE before the
first call to read them from elsewhere. Each cached file is checked against the SHA-256
that sources.toml pins before it is used.
"""

from functools import lru_cache
import hashlib
from pathlib import Path
import re
import tomllib
import unicodedata
import zipfile

ROOT = Path(__file__).resolve().parents[3]
UCD = ROOT / "bounded-unicode/tools/ucd-18.0.0"
SOURCES = Path(__file__).resolve().with_name("sources.toml")
CACHE = ROOT / "target/lookalike/sha256"


@lru_cache(None)
def pinned():
    """{id: source table} from sources.toml."""
    with open(SOURCES, "rb") as f:
        return {s["id"]: s for s in tomllib.load(f)["source"]}


@lru_cache(None)
def source(source_id):
    """Path of a pinned source in the cache, after checking its size and SHA-256."""
    s = pinned()[source_id]
    path = Path(CACHE) / s["sha256"]
    if not path.exists():
        raise SystemExit(f"{path}: missing; run text-policy/tools/lookalike/fetch.py")
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            digest.update(chunk)
    if digest.hexdigest() != s["sha256"] or path.stat().st_size != s["size"]:
        raise SystemExit(f"{path}: not the bytes sources.toml pins for {source_id}")
    return path


def _parse(lines):
    """(first, last, fields) for each data line of a UCD-style file."""
    for line in lines:
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        fields = [x.strip() for x in line.split(";")]
        cp = fields[0]
        if ".." in cp:
            a, b = cp.split("..")
            yield int(a, 16), int(b, 16), fields[1:]
        else:
            yield int(cp, 16), int(cp, 16), fields[1:]


def _ranges(path):
    with open(path, encoding="utf-8") as f:
        yield from _parse(f)


def _uts39(name):
    with zipfile.ZipFile(source("uts39-data-18.0.0")) as z:
        return z.read(name).decode("utf-8").splitlines()


@lru_cache(None)
def scripts():
    m = {}
    for a, b, f in _ranges(UCD / "Scripts.txt"):
        for c in range(a, b + 1):
            m[c] = f[0]
    return m


@lru_cache(None)
def short_names():
    m = {}
    with open(UCD / "PropertyValueAliases.txt", encoding="utf-8") as f:
        for line in f:
            if line.startswith("sc ;"):
                parts = [x.strip() for x in line.split("#")[0].split(";")]
                m[parts[1]] = parts[2]
    return m


@lru_cache(None)
def script_extensions():
    long_by_short = {v: k for k, v in short_names().items()}
    m = {}
    for a, b, f in _ranges(UCD / "ScriptExtensions.txt"):
        names = frozenset(long_by_short.get(s, s) for s in f[0].split())
        for c in range(a, b + 1):
            m[c] = names
    return m


def script(ch):
    return scripts().get(ord(ch), "Unknown")


def scx(ch):
    return script_extensions().get(ord(ch), frozenset([script(ch)]))


@lru_cache(None)
def allowed():
    s = set()
    for a, b, f in _ranges(UCD / "IdentifierStatus.txt"):
        if f[0] == "Allowed":
            s.update(range(a, b + 1))
    return frozenset(s)


@lru_cache(None)
def confusables():
    m = {}
    for a, b, f in _parse(_uts39("confusables.txt")):
        m[chr(a)] = "".join(chr(int(x, 16)) for x in f[0].split())
    return m


@lru_cache(None)
def intentional():
    """Pairs UTS #39 lists as identical in appearance, as an undirected adjacency map."""
    adj = {}
    for a, b, f in _parse(_uts39("intentional.txt")):
        x, y = chr(a), chr(int(f[0].split()[0], 16))
        adj.setdefault(x, set()).add(y)
        adj.setdefault(y, set()).add(x)
    return adj


def intentional_class(ch):
    """Transitive closure of ch under the identical-appearance pairs."""
    adj = intentional()
    seen, todo = {ch}, [ch]
    while todo:
        c = todo.pop()
        for d in adj.get(c, ()):
            if d not in seen:
                seen.add(d)
                todo.append(d)
    return seen


def skeleton(s):
    """UTS #39 skeleton: NFD, map each character by confusables.txt, NFD again."""
    conf = confusables()
    s = unicodedata.normalize("NFD", s)
    s = "".join(conf.get(c, c) for c in s)
    return unicodedata.normalize("NFD", s)


def is_letter(ch):
    return unicodedata.category(ch)[0] == "L"


def is_mark(ch):
    return unicodedata.category(ch)[0] == "M"


def words(text):
    """(start, word) for each maximal run of letters and marks in text.

    Digits and underscores inside a run do not end it when a letter or mark follows them,
    approximating the word of mixed-script-words@1.
    """
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if is_letter(c) or is_mark(c):
            j = i
            while j < n:
                d = text[j]
                if is_letter(d) or is_mark(d):
                    j += 1
                    continue
                if (unicodedata.category(d) == "Nd" or d == "_") and j + 1 < n:
                    k = j
                    while k < n and (unicodedata.category(text[k]) == "Nd" or text[k] == "_"):
                        k += 1
                    if k < n and (is_letter(text[k]) or is_mark(text[k])):
                        j = k
                        continue
                break
            out.append((i, text[i:j]))
            i = j
        else:
            i += 1
    return out


CONCRETE_IGNORED = {"Common", "Inherited", "Unknown"}


def single_script(word, sc):
    """Every letter of word has sc in its Script_Extensions."""
    letters = [c for c in word if is_letter(c)]
    return bool(letters) and all(sc in scx(c) for c in letters)


def latin_target(ch):
    """A combining mark, or a Latin letter that IdentifierStatus.txt marks Allowed."""
    if is_mark(ch):
        return True
    return is_letter(ch) and script(ch) == "Latin" and ord(ch) in allowed()


@lru_cache(None)
def skeleton_latin(word):
    """(whether the skeleton of word is identifier-allowed Latin letters and marks, skeleton)."""
    sk = skeleton(word)
    return all(latin_target(c) for c in sk) and any(is_letter(c) for c in sk), sk


# ---------- CLDR exemplars ----------

def parse_unicodeset(s):
    """Parse the simple UnicodeSet syntax CLDR exemplars use; return a set of NFC strings."""
    s = s.strip()
    assert s.startswith("[") and s.endswith("]"), s
    body = s[1:-1]
    out = set()
    i = 0

    def read_char(i):
        c = body[i]
        if c == "\\":
            n = body[i + 1]
            if n == "u":
                return chr(int(body[i + 2:i + 6], 16)), i + 6
            if n == "U":
                return chr(int(body[i + 2:i + 10], 16)), i + 10
            if n == "x" and body[i + 2] == "{":
                j = body.index("}", i)
                return chr(int(body[i + 3:j], 16)), j + 1
            return n, i + 2
        return c, i + 1

    prev = None
    while i < len(body):
        c = body[i]
        if c.isspace():
            i += 1
            continue
        if c == "{":
            j = i + 1
            buf = ""
            while body[j] != "}":
                ch, j = read_char(j)
                buf += ch
            out.add(unicodedata.normalize("NFC", buf))
            i = j + 1
            prev = None
            continue
        if c == "-" and prev is not None and i + 1 < len(body) and not body[i + 1].isspace():
            hi, i = read_char(i + 1)
            for cp in range(ord(prev) + 1, ord(hi) + 1):
                out.add(chr(cp))
            prev = None
            continue
        ch, i = read_char(i)
        out.add(unicodedata.normalize("NFC", ch))
        prev = ch
    return out


def _unescape_xml(x):
    return (x.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
            .replace("&quot;", '"').replace("&apos;", "'"))


@lru_cache(None)
def cldr_exemplars():
    """{locale: (script, main set, auxiliary set)}, the script being the one most of the
    main set's letters belong to."""
    res = {}
    member = re.compile(r"common/main/([^/]+)\.xml")
    with zipfile.ZipFile(source("cldr-common-49")) as z:
        for name in sorted(z.namelist()):
            m = member.fullmatch(name)
            if not m:
                continue
            text = z.read(name).decode("utf-8")
            main = re.search(r"<exemplarCharacters>(.*?)</exemplarCharacters>", text, re.S)
            if not main:
                continue
            aux = re.search(r'<exemplarCharacters type="auxiliary">(.*?)</exemplarCharacters>', text, re.S)
            mset = parse_unicodeset(_unescape_xml(main.group(1)))
            aset = parse_unicodeset(_unescape_xml(aux.group(1))) if aux else set()
            counts = {}
            for item in mset:
                for c in item:
                    if is_letter(c):
                        counts[script(c)] = counts.get(script(c), 0) + 1
            if not counts:
                continue
            sc = max(counts, key=counts.get)
            res[m.group(1)] = (sc, frozenset(mset), frozenset(aset))
    return res


STRESS = {"\u0301", "\u0300"}


def fits_alphabet(word, letters):
    """Whether each letter of the lowercased NFC word, with its marks, is in letters.

    A letter also fits when its base letter does and its only further marks are the stress
    accents U+0301 or U+0300, which dictionaries and textbooks add to any vowel. Digits and
    underscores inside a word are skipped.
    """
    w = unicodedata.normalize("NFC", word.lower())
    i = 0
    while i < len(w):
        j = i + 1
        while j < len(w) and is_mark(w[j]):
            j += 1
        g = w[i:j]
        if not is_letter(g[0]):
            i = j
            continue
        if g not in letters:
            d = unicodedata.normalize("NFD", g)
            base = unicodedata.normalize("NFC", d.rstrip("".join(STRESS)))
            if not (base in letters and all(m in STRESS for m in d[len(unicodedata.normalize("NFD", base)):])):
                return False
        i = j
    return True


def alphabet(items):
    """Letters of an exemplar set: its items plus the letters inside its multigraphs."""
    out = set()
    for it in items:
        out.add(it)
        if len(it) > 1:
            out.update(c for c in unicodedata.normalize("NFC", it) if is_letter(c))
    return frozenset(out)


@lru_cache(None)
def alphabets(sc, with_aux=False):
    """{locale: alphabet} for the CLDR locales written in script sc."""
    return {loc: alphabet(m | a) if with_aux else alphabet(m)
            for loc, (s, m, a) in cldr_exemplars().items() if s == sc}


@lru_cache(None)
def fitting_locales(word, sc, with_aux=False):
    return tuple(loc for loc, al in alphabets(sc, with_aux).items() if fits_alphabet(word, al))
