"""Generate text-policy's repertoire, styled exceptions and transform mappings."""

from collections import Counter
from itertools import permutations
from pathlib import Path
import sys

# Isolated Python omits the script directory from its import search path.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bounded-unicode/tools"))
from generate_properties import (
    CLASSES, LIMIT, chunked_table, concrete_script_indices, contiguous, edition, edition_manifest,
    property_values, rows, rust_string_literal, scalar_masks, scripts, span, table,
    unicode_ranges,
)
sys.path.insert(0, str(Path(__file__).resolve().parent / "cldr"))
import data as cldr


ORTHOGRAPHY_ADDITIONS = {
    # ѝ and Ѝ, Bulgarian pronoun distinguished from и 'and'.
    # https://ibl.bas.bg/pishi_pravilno/bukva-i-s-udarenie-v-balgarskiya-ezik/
    0x045D, 0x040D,
    # ѐ and Ѐ, Macedonian grave accent in words such as сѐ (2017 orthography, §325).
    # https://pravopis.mk/sites/default/files/Pravopis-2017.PDF
    0x0450, 0x0400,
    # Modern standalone Hangul for letter names, shapes and grammar descriptions.
    # https://www.law.go.kr/%ED%96%89%EC%A0%95%EA%B7%9C%EC%B9%99/%ED%95%9C%EA%B8%80%EB%A7%9E%EC%B6%A4%EB%B2%95/%282017-12%2C20170328%29
    # https://www.unicode.org/Public/18.0.0/charts/PDF/U3130.pdf
    *range(0x3131, 0x3164),
    # Standardized element names absent from Allowed, Core 2020 and JIS X 0213.
    # https://www.chemsoc.org.cn/a2613.html
    # https://data.gov.tw/en/datasets/14843
    0x9FD4,  # 112 鿔
    0x9FED,  # 113 鿭
    0x2B7F7,  # 116 𫟷
    0x9FEC,  # 117 鿬
    0x9FEB,  # 118 鿫
    # A Cantonese character in CLDR 49's yue exemplars, absent from Allowed, Core 2020 and
    # JIS X 0213. https://github.com/unicode-org/cldr/blob/release-49/common/main/yue.xml
    0x7CE5,
}

# Polytonic Greek: the letters of the Greek Extended block, which UTS #39 marks obsolete for
# identifiers but Greek text written with breathings and accents uses.
POLYTONIC_GREEK = range(0x1F00, 0x2000)

# Russian stress marks: a Cyrillic vowel followed by U+0301 COMBINING ACUTE ACCENT, as in
# dictionaries, textbooks and names written for learners. Unicode has no precomposed letters
# for these spellings. https://www.unicode.org/L2/L2004/04101-cyrillic-stress.pdf
RUSSIAN_STRESS_VOWELS = "аеиоуыэюяАЕИОУЫЭЮЯ"
EXTRA_SPELLINGS = {
    "CYRILLIC": {(ord(vowel), 0x0301) for vowel in RUSSIAN_STRESS_VOWELS},
    # Lowercase mappings of SpecialCasing.txt: U+0130 lowercases to i with dot above in every
    # language, and under lt the dot is kept before an accent: U+00CC, U+00CD and U+0128 lowercase
    # to i, U+0307 and the accent, and I, J and U+012E before an accent gain U+0307, as
    # "\u00CD".toLocaleLowerCase("lt") does. https://www.unicode.org/Public/18.0.0/ucd/SpecialCasing.txt
    # Guarani g and G with U+0303, a letter of the alphabet the Academia de la Lengua Guarani
    # approved in 2015, which CLDR 49 has no locale for.
    # https://www.abc.com.py/nacionales/guarani-con-alfabeto-oficial-1424011.html
    "LATIN": {(0x67, 0x0303), (0x47, 0x0303), (0x69, 0x0307)} | {
        (*base, 0x0307, accent)
        for base in ((0x69,), (0x6A,), (0x69, 0x0328)) for accent in (0x0300, 0x0301, 0x0303)
    },
}


def unihan_points(data, filename, property_name):
    with (data / filename).open(encoding="utf-8") as unihan:
        for line in unihan:
            if line.startswith("U+"):
                code_point, prop, _ = line.split("\t")
                if prop == property_name:
                    yield int(code_point[2:], 16)


# The <compat> forms that styled-alphanumerics matches as well, though their tag names no
# style: the Roman numerals U+2160 to U+217F, an alternative spelling of Latin letters, and the
# compatibility forms whose purpose is to enclose or decorate an ordinary letter or digit, as the
# circled ones do: U+2474 to U+24B5, the parenthesized digits and numbers, the numbers with a
# full stop and the parenthesized Latin letters; U+1F100 to U+1F10A, the digits with a full stop
# or comma; and U+1F110 to U+1F12A, the parenthesized, tortoise-shell bracketed Latin letters.
# The other <compat> letters, symbols and CJK units stay outside: they are ordinary spelling
# (Thai, Lao, Armenian), measurements, radicals or mathematics.
# https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-22/ (Enclosed Alphanumerics)
STYLED_COMPAT = {*range(0x2160, 0x2180), *range(0x2474, 0x24B6), *range(0x1F100, 0x1F10B),
                 *range(0x1F110, 0x1F12B)}

# Characters with a compatibility decomposition that are a writing system's ordinary spelling,
# so the review notes none of them.
ORDINARY_COMPATIBILITY = {
    # THAI CHARACTER SARA AM and LAO VOWEL SIGN AM, the vowel AM as Thai and Lao text encodes it.
    # https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/ (sections 16.4, 16.5)
    0x0E33, 0x0EB3,
    # LAO HO NO and LAO HO MO, letters of Lao text.
    # https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/ (section 16.5)
    0x0EDC, 0x0EDD,
    # ARMENIAN SMALL LIGATURE ECH YIWN, a letter of the reformed Armenian orthography.
    # https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-7/ (section 7.6)
    0x0587,
    # Hangul compatibility jamo: standalone Hangul letters for letter names, shapes and grammar
    # descriptions, as ORTHOGRAPHY_ADDITIONS cites; U+3164 HANGUL FILLER is invisibles's.
    *range(0x3131, 0x3164), *range(0x3165, 0x318F),
}


def styled_table(out, unicode_data, allowed):
    styles = {"<font>": "Font", "<super>": "Super", "<sub>": "Sub",
              "<circle>": "Circle", "<square>": "Square", "<compat>": "Compat"}
    alphanumeric = bytearray(LIMIT)
    for start, end, _, category, _ in unicode_data:
        if category.startswith("L") or category == "Nd":
            alphanumeric[start:end + 1] = b"\1" * (end + 1 - start)
    styled = [""] * LIMIT
    for _, cp, _, _, fields in unicode_data:
        tag, _, mapping = fields[2].partition(" ")
        styled_tag = cp in STYLED_COMPAT if tag == "<compat>" else tag in styles
        if styled_tag and cp not in allowed and any(
            alphanumeric[int(ch, 16)] for ch in mapping.split()
        ):
            styled[cp] = styles[tag]
    table(out, "STYLED_COMPATIBILITY", "(u32, u32, Option<DecompositionTag>)", (
        f"(0x{start:X}, 0x{end:X}, Some(DecompositionTag::{tag}))"
        for start, end, tag in contiguous(styled)
    ))
    return styled


def width_table(out, unicode_data):
    """Scalars whose compatibility decomposition is tagged <wide> or <narrow>."""
    width = [False] * LIMIT
    for _, cp, _, _, fields in unicode_data:
        if fields[2].partition(" ")[0] in ("<wide>", "<narrow>"):
            width[cp] = True
    table(out, "WIDTH_FORMS", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(width)
    ))


def compatibility_table(out, unicode_data, masks, styled, emoji, allowed):
    """Scalars the review notes as compatibility characters: every scalar whose decomposition
    has a compatibility tag (UnicodeData.txt), so that NFKC changes it, except the scalars other
    rules and decisions cover: styled-alphanumerics's and the characters it allows, the
    <wide> and <narrow> forms (width-forms, ordinary in East Asian text), the <noBreak> forms
    and the spaces (space-variants, hyphen-variants), the emoji such as U+203C, which the
    review names as emoji, and ORDINARY_COMPATIBILITY."""
    white_space = CLASSES["White_Space"]
    noted = [False] * LIMIT
    for _, cp, _, _, fields in unicode_data:
        tag = fields[2].partition(" ")[0]
        if not tag.startswith("<") or tag in ("<wide>", "<narrow>", "<noBreak>"):
            continue
        if styled[cp] or cp in allowed or cp in ORDINARY_COMPATIBILITY:
            continue
        if masks[cp] & white_space or emoji[cp]:
            continue
        noted[cp] = True
    table(out, "COMPATIBILITY_NOTES", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(noted)
    ))


# The accents apostrophe-variants@1 matches between two letters: U+00B4 ACUTE ACCENT and U+1FFD
# GREEK OXIA, its only canonical equivalent, which NFC turns into it.
APOSTROPHE_ACCENTS = (0x00B4, 0x1FFD)


def check_apostrophe_accents(unicode_data):
    """Fail unless U+1FFD is the one scalar whose canonical decomposition is U+00B4 alone, so NFC
    can bring no other accent into the output after the apostrophe-variants pass."""
    equivalents = {
        cp for _, cp, _, _, fields in unicode_data if fields[2] == "00B4"
    }
    assert equivalents == set(APOSTROPHE_ACCENTS) - {0x00B4}, sorted(map(hex, equivalents))


# The Latin ligatures of the Alphabetic Presentation Forms block that latin-ligatures repairs:
# U+FB00 LATIN SMALL LIGATURE FF through U+FB06 LATIN SMALL LIGATURE ST.
LATIN_LIGATURES = range(0xFB00, 0xFB07)


def ligature_table(out, unicode_data):
    """Each Latin ligature with its full compatibility decomposition (UnicodeData.txt,
    decomposed recursively as NFKD does), the letters latin-ligatures writes for it."""
    mapping = {}
    for _, cp, _, _, fields in unicode_data:
        if fields[2]:
            mapping[cp] = fields[2]

    def full(cp):
        tag, _, rest = mapping.get(cp, "").rpartition(">")
        parts = (rest if tag else mapping.get(cp, "")).split()
        if not parts:
            return chr(cp)
        return "".join(full(int(part, 16)) for part in parts)

    rows = []
    for cp in LATIN_LIGATURES:
        assert mapping[cp].startswith("<compat> "), hex(cp)
        letters = full(cp)
        assert letters.isascii() and letters.isalpha(), (hex(cp), letters)
        rows.append(f"(0x{cp:X}, {rust_string_literal(letters)})")
    table(out, "LATIN_LIGATURES", "(u32, &str)", rows)


def emoji_table(out, data):
    """Scalars with the Emoji property (emoji-data.txt), the bases after which `invisibles`
    passes one presentation selector."""
    emoji = property_values([
        (*span(field), key) for field, key, *_ in rows(data, "emoji-data.txt") if key == "Emoji"
    ])
    table(out, "EMOJI", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(emoji)
    ), cfg='feature = "emoji-data"')
    return emoji


def prepended_concatenation_mark_table(out, data):
    """Scalars with the Prepended_Concatenation_Mark property (PropList.txt): visible signs that
    span the digits or letters after them, such as the Arabic number sign U+0600, which
    `invisibles` leaves alone although their category is Cf."""
    marks = [False] * LIMIT
    for field, prop, *_ in rows(data, "PropList.txt"):
        if prop == "Prepended_Concatenation_Mark":
            start, end = span(field)
            marks[start:end + 1] = [True] * (end + 1 - start)
    assert sum(marks) == 13
    table(out, "PREPENDED_CONCATENATION_MARKS", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(marks)
    ))


def emoji_modifier_table(out, data):
    """Scalars with the Emoji_Modifier property (emoji-data.txt), the skin-tone swatches, which
    have an appearance of their own, so `detached-marks` passes one that stands alone."""
    modifiers = property_values([
        (*span(field), key) for field, key, *_ in rows(data, "emoji-data.txt")
        if key == "Emoji_Modifier"
    ])
    assert sum(1 for value in modifiers if value) == 5
    table(out, "EMOJI_MODIFIERS", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(modifiers)
    ))


def transform_tables(out, unicode_data):
    """The mappings of the `nfkc` and `fold-width` transforms (text-policy/docs/cleaning.md)."""
    mappings = {}
    for _, cp, _, _, fields in unicode_data:
        if fields[2]:
            tag, *parts = fields[2].split()
            if not tag.startswith("<"):
                tag, parts = None, [tag, *parts]
            mappings[cp] = (tag, [int(part, 16) for part in parts])

    def full(cp, compatibility):
        if 0xAC00 <= cp < 0xAC00 + 11172:
            index = cp - 0xAC00
            jamo = [0x1100 + index // 588, 0x1161 + index % 588 // 28]
            return jamo + ([0x11A7 + index % 28] if index % 28 else [])
        tag, parts = mappings.get(cp, (None, None))
        if parts is None or (tag and not compatibility):
            return [cp]
        return [scalar for part in parts for scalar in full(part, compatibility)]

    # Each scalar whose full compatibility decomposition differs from its full canonical one,
    # with the compatibility decomposition, which NFC then composes. Stored as pointer-free
    # sorted keys, monotonic UTF-8 byte offsets and one concatenated string to avoid per-entry
    # pointers and relocations.
    compat_keys = []
    compat_offsets = [0]
    compat_buf = bytearray()
    for cp in sorted(mappings):
        target = full(cp, True)
        if target != full(cp, False):
            encoded = "".join(chr(scalar) for scalar in target).encode("utf-8")
            compat_keys.append(cp)
            compat_buf.extend(encoded)
            compat_offsets.append(len(compat_buf))
    assert len(compat_buf) <= 0xFFFF, len(compat_buf)
    chunked_table(out, "COMPATIBILITY_KEYS", "u32", (f"0x{cp:X}" for cp in compat_keys), 8)
    chunked_table(out, "COMPATIBILITY_OFFSETS", "u16", (f"{off}" for off in compat_offsets), 16)
    compat_str = compat_buf.decode("utf-8")
    out.write("\n#[rustfmt::skip]\npub(super) const COMPATIBILITY_STR: &str = \"")
    for idx, ch in enumerate(compat_str):
        if idx > 0 and idx % 16 == 0 and ch != " ":
            out.write("\\\n    ")
        code = ord(ch)
        if code == 0x22:
            out.write(r'\"')
        elif code == 0x5C:
            out.write(r"\\")
        elif 0x20 <= code < 0x7F:
            out.write(ch)
        else:
            out.write(f"\\u{{{code:04X}}}")
    out.write("\";\n")
    # fold-width takes the <wide> and <narrow> forms and the <vertical> and <small> forms of
    # punctuation and symbols, each one scalar. U+3000 IDEOGRAPHIC SPACE is <wide> too, but
    # fold-width keeps it, as width-forms does. The <vertical> kana digraphs, such as U+309F
    # HIRAGANA DIGRAPH YORI, map to two letters: they are letters, not presentation forms of
    # punctuation, and fold-width keeps them.
    categories = {cp: category for _, cp, _, category, _ in unicode_data}
    width = []
    for cp in sorted(mappings):
        tag, parts = mappings[cp]
        if tag in ("<vertical>", "<small>") and len(parts) != 1:
            if not all(categories.get(part, "Cn").startswith("L") for part in parts):
                raise SystemExit(f"{tag} mapping of U+{cp:04X} is neither one scalar nor letters")
            continue
        if tag in ("<wide>", "<narrow>", "<vertical>", "<small>") and cp != 0x3000:
            if len(parts) != 1 or cp > 0xFFFF or parts[0] > 0xFFFF:
                raise SystemExit(f"width mapping of U+{cp:04X} is not one BMP scalar")
            width.append(f"(0x{cp:04X}, 0x{parts[0]:04X})")
    table(out, "WIDTH", "(u16, u16)", width)


def bitmap_pages_512(out, prefix, members, cfg):
    max_cp = max(members)
    pages = {}
    index = []
    for start in range(0, max_cp + 1, 512):
        page_data = sum(((cp in members) << (cp - start)) for cp in range(start, start + 512))
        bitmap = page_data.to_bytes(64, "little")
        index.append(pages.setdefault(bitmap, len(pages)))
    assert len(pages) <= 256
    page_list = list(pages)
    for cp in range(LIMIT):
        i = cp >> 9
        admitted = i < len(index) and bool(page_list[index[i]][(cp >> 3) & 63] & (1 << (cp & 7)))
        assert admitted == (cp in members)
    chunked_table(out, f"{prefix}_INDEX", "u8", (f"{v}" for v in index), 16, cfg=cfg)
    out.write(f"\n#[cfg({cfg})]\n#[rustfmt::skip]\npub(super) static {prefix}_PAGES: &[[u8; 64]] = &[\n")
    for bitmap in page_list:
        out.write("    [\n")
        for off in range(0, 64, 16):
            chunk = ", ".join(f"0x{b:02X}" for b in bitmap[off:off + 16])
            out.write(f"        {chunk},\n")
        out.write("    ],\n")
    out.write("];\n")


# Non-ASCII punctuation and symbols every pack admits: quotes, guillemets, dashes, the ellipsis,
# inverted punctuation and the middle dot; the signs of arithmetic, measurement and publishing,
# among them U+2212 MINUS SIGN, which ICU writes in negative numbers for fi, sv, nb, et, lt and
# sl, the primes, the superscript and subscript digits, the vulgar fractions, the micro, degree
# and numero signs; arrows, bullets, check marks, the music signs, the light box-drawing lines of
# plain-text diagrams; and every currency sign (General_Category=Sc) but the <wide>, <narrow> and
# <small> forms. Simple Wikipedia's articles, CLDR 49's number symbols and a forum's use asked for
# them. A pack is not a lookalike defence, so lookalikes of ASCII such as U+2212 are in. The ones
# with Extended_Pictographic, U+2194, U+2195 and U+25AA, stay out: emoji is its own rule. The
# signs U+00A9, U+00AE and U+2122, which every pack admitted before, stay in.
SHARED_LISTED = (
    "\u2018\u2019\u201A\u201C\u201D\u201E\u00AB\u00BB\u2039\u203A"
    "\u2013\u2014\u2015\u2026\u00BF\u00A1\u00B7"
    "\u00D7\u00F7\u00B1\u00A9\u00AE\u2122\u00BC\u00BD\u00BE"
    "\u2022\u2020\u2021\u2030\u2190\u2192\u00B0\u00A7\u00B6\u2264\u2265"
    "\u2212\u2248\u2243\u2260\u2261\u221E\u221A\u22C5\u2208\u2206\u2234"
    "\u2032\u2033\u00B9\u00B2\u00B3\u2070\u2074\u2075\u2076\u2077\u2078\u2079"
    "\u2080\u2081\u2082\u2083\u2084\u2085\u2086\u2087\u2088\u2089"
    "\u2150\u2151\u2152\u2153\u2154\u2155\u2156\u2157\u2158\u2159\u215A\u215B"
    "\u215C\u215D\u215E\u2044\u00B5\u2103\u2109\u2116\u2031\u27E8\u27E9"
    "\u2191\u2193\u2194\u2195\u21D0\u21D2\u21D4"
    "\u25CF\u25E6\u25AA\u2023\u2043"
    "\u2500\u2502\u250C\u2510\u2514\u2518\u251C\u2524\u252C\u2534\u253C"
    "\u2713\u2717\u266D\u266E\u266F\u00A6"
)

# Symbols east-asian-text adds to its CLDR punctuation: U+3012 POSTAL MARK, which starts a
# Japanese postal code, and U+266A EIGHTH NOTE, a common decoration of Japanese labels.
EAST_ASIAN_LISTED = "\u3012\u266A"


def extended_pictographic(data):
    return property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "emoji-data.txt")
        if key == "Extended_Pictographic"
    ])


def pack_symbols(data, unicode_data):
    """The shared symbols, and each pack's own: the non-ASCII punctuation, symbols and numbers of
    the CLDR 49 exemplars and latn number symbols of the locales it serves (tools/cldr/
    exemplars.txt), less the exclusions there. Spaces and format characters stay with the rules
    that decide them."""
    ep = extended_pictographic(data)
    category = {}
    tag = {}
    for start, end, _, cat, fields in unicode_data:
        for cp in range(start, end + 1):
            category[cp] = cat
        tag[end] = fields[2].partition(" ")[0] if fields[2].startswith("<") else ""
    shared = {ord(c) for c in SHARED_LISTED} | {
        cp for cp, cat in category.items()
        if cat == "Sc" and cp > 0x7F and tag.get(cp) not in ("<wide>", "<narrow>", "<small>")
    }
    assert {cp for cp in shared if ep[cp]} >= {0x2194, 0x2195, 0x25AA}
    shared = {cp for cp in shared if not ep[cp] or cp in (0xA9, 0xAE, 0x2122)}
    entries = cldr.exclusions()
    own = {name: set() for name in PACK_TABLES.values()}
    own["EAST_ASIAN"].update(map(ord, EAST_ASIAN_LISTED))
    # Every pack admits the hyphens U+2010 and U+2011 too, and east-asian-text the fullwidth and
    # halfwidth forms of ASCII and katakana, by their own rules.
    admitted = shared | {0x2010, 0x2011}
    width = {*range(0xFF01, 0xFF5F), *range(0xFF61, 0xFF9E)}
    for pack, kind, item in cldr.items():
        name = PACK_TABLES[pack]
        for scalar in item:
            cp = ord(scalar)
            if cp > 0x7F and category[cp][0] in "PSN" and cp not in admitted \
                    and not (name == "EAST_ASIAN" and cp in width) \
                    and not cldr.excluded(entries, pack, scalar):
                own[name].add(cp)
    return shared, own


def styled_allowed(unicode_data, shared, own):
    """The compatibility characters the packs admit as ordinary text, which styled-alphanumerics
    passes and the review does not note; the nfkc transform still folds them. Each shared or pack
    symbol and each CLDR exemplar letter (tools/cldr/exemplars.txt) whose decomposition has a
    compatibility tag other than <wide>, <narrow> and <noBreak>, such as U+00B2 in m U+00B2,
    U+2082 in CO U+2082, U+2153, U+2103, U+2116 and the French ordinal U+1D49, and also the
    ordinals U+00AA and U+00BA and U+2139 INFORMATION SOURCE."""
    tags = {cp: fields[2].partition(" ")[0] for start, cp, _, _, fields in unicode_data
            if start == cp and fields[2].startswith("<")}
    candidates = set(shared).union(*own.values())
    entries = cldr.exclusions()
    for pack, kind, item in cldr.items():
        if kind in ("main", "numbers") and not cldr.excluded(entries, pack, item):
            candidates.update(map(ord, item))
    allowed = {cp for cp in candidates if tags.get(cp) not in (None, "<wide>", "<narrow>", "<noBreak>")}
    return allowed | {0xAA, 0xBA, 0x2139}


def clean_fast_path_tables(data, out, unicode_data, masks, styled, aliases, primary, extensions, letters, marks, canonical, combining, shared_symbols, own_symbols):
    indices = concrete_script_indices(aliases)
    sb = {script: 1 << index for script, index in indices.items()}
    letter_scripts = [None] * LIMIT
    for start, end, _, category, _ in unicode_data:
        if category.startswith("L"):
            for cp in range(start, end + 1):
                options = extensions.get(cp, frozenset((primary[cp],)))
                letter_scripts[cp] = sum(sb.get(script, 0) for script in options)

    gb = property_values([
        (*span(field), prop) for field, prop, *_ in rows(data, "GraphemeBreakProperty.txt")
    ], ("CR", "LF", "Control", "L", "V", "LV", "LVT", "T", "Extend", "ZWJ",
        "SpacingMark", "Prepend", "Regional_Indicator"))
    incb = property_values([
        (*span(field), value)
        for field, prop, *values in rows(data, "DerivedCoreProperties.txt")
        if prop == "InCB" for value in values
    ], ("Linker", "Extend", "Consonant"))
    ep = property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "emoji-data.txt")
        if key == "Extended_Pictographic"
    ])
    ny = property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "DerivedNormalizationProps.txt")
        if key == "NFC_QC"
    ])

    # The hyphens U+2010 and U+2011 that prose keeps. Every pack admits them, but rules match
    # them, so they never take the clean fast path. Extended_Pictographic shared symbols stay out
    # of the clean fast path too.
    typography = {0x2010, 0x2011}
    shared = {10, *range(32, 65), *range(91, 97), *range(123, 127), *shared_symbols, *typography}
    exceptions = {
        0xAD, 0x200B, 0x2060, 0xFEFF,
        0xA0, *range(0x2000, 0x200B), 0x202F, 0x205F,
        0x2010, 0x2011,
        0x2800, 0x3164, 0x115F, 0x1160, 0xFFA0, 0x180E, 0x034F, 0x200C, 0x200D,
        0x1680, 0x3000, 0x2028, 0x2029,
    }
    assert exceptions & shared == typography

    def pattern(cp):
        if cp in canonical:
            return "".join(pattern(part) for part in canonical[cp])
        return str(marks[cp])

    def is_clean_singleton(cp):
        if gb[cp] not in (0, 2, 6, 7) or ep[cp] or incb[cp]:
            return False
        if cp in combining or ny[cp]:
            return False
        if cp in exceptions or 0x1100 <= cp < 0x1113:
            return False
        if masks[cp] != ({32: 32, 10: 33}.get(cp, 0)):
            return False
        if styled[cp]:
            return False
        if marks[cp] or pattern(cp) not in {"0", "00", "000", "01", "011", "0111"}:
            return False
        return True

    families = ("Latn", "Grek", "Cyrl", "Latn Hani Hira Kana", "Latn Hani Bopo", "Latn Hani Hang")
    compatible = [sum(sb[s] for s in fam.split()) for fam in families]

    def family_bits(cp):
        ls = letter_scripts[cp]
        return sum(1 << j for j, m in enumerate(compatible) if not ls or (ls & m))

    expected_excluded = typography | {cp for cp in shared if ep[cp]}
    sets = {}
    for name in ("EAST_ASIAN", "CYRILLIC", "GREEK", "LATIN"):
        allcp = {cp for cp, v in enumerate(letters[name]) if v} | shared | own_symbols[name]
        good = {cp for cp in allcp if is_clean_singleton(cp)}
        assert allcp - good == expected_excluded, (name, [hex(x) for x in sorted(allcp - good - expected_excluded)], [hex(x) for x in sorted(expected_excluded - (allcp - good))])
        sets[name] = good

    checks = edition(data)["checks"]
    assert len(sets["LATIN"]) == checks["latin_clean_singletons"], len(sets["LATIN"])
    assert all(family_bits(c) & 1 for c in sets["LATIN"])
    union = set.union(*sets.values())
    assert all(family_bits(c) for c in union)

    # Verify the exact word-script state reduction inside the union.
    masks_by_script = {letter_scripts[c]: family_bits(c) for c in union if letter_scripts[c]}
    allbits = sum(sb.values())
    initial = (allbits, 7, 63)
    states = {initial}
    queue = [initial]
    for concrete, grps, witness in queue:
        for s, w in masks_by_script.items():
            nxt = (concrete & s, grps & (w >> 3), witness & w)
            assert bool(nxt[0] or nxt[1]) == bool(nxt[2]), nxt
            if nxt not in states:
                states.add(nxt)
                queue.append(nxt)
    assert len(states) == checks["word_script_states"], len(states)


def script_lists(data, out, unicode_data, concrete, primary):
    """Scripts that two rules treat by how they are written, by each letter's Script value."""
    letters = [
        cp for start, end, _, category, _ in unicode_data if category.startswith("L")
        for cp in range(start, end + 1)
    ]
    # Cursive scripts, whose letters U+200C ZERO WIDTH NON-JOINER keeps apart in ordinary
    # spelling: at least one letter joins, with Joining_Type Dual, Left or Right.
    joining_types = {}
    for field, value in rows(data, "DerivedJoiningType.txt"):
        start, end = span(field)
        joining_types.update(dict.fromkeys(range(start, end + 1), value))
    joining = sorted({primary[cp] for cp in letters if joining_types.get(cp) in ("D", "L", "R")})
    # Scripts written without spaces between words: most of their letters have Line_Break
    # Complex_Context (SA), Ideographic (ID) or Conditional_Japanese_Starter (CJ).
    line_breaks = {}
    for field, value in rows(data, "LineBreak.txt"):
        start, end = span(field)
        line_breaks.update(dict.fromkeys(range(start, end + 1), value))
    totals, unspaced_letters = Counter(), Counter()
    for cp in letters:
        totals[primary[cp]] += 1
        unspaced_letters[primary[cp]] += line_breaks.get(cp) in ("SA", "ID", "CJ")
    unspaced = sorted(
        script for script, total in totals.items()
        if script in concrete and 2 * unspaced_letters[script] > total
    )
    assert set(joining) <= concrete
    assert {"Arab", "Syrc", "Nkoo", "Mong"} <= set(joining) and "Hebr" not in joining
    assert {"Thai", "Laoo", "Khmr", "Mymr", "Hani", "Hira", "Kana"} <= set(unspaced)
    assert not {"Latn", "Hang", "Arab"} & set(unspaced)
    for name, scripts in (("JOINING_SCRIPTS", joining), ("UNSPACED_SCRIPTS", unspaced)):
        table(out, name, "&str", (f'"{script}"' for script in scripts))


PACK_TABLES = {"latin-text": "LATIN", "greek-text": "GREEK", "cyrillic-text": "CYRILLIC",
               "east-asian-text": "EAST_ASIAN"}


def cldr_letters(unicode_data, letters, membership_changes, primary, extensions, marks, decompose,
                 canonical_order, identifier_scripts):
    """Admit the letters CLDR 49 lists for the locales each pack serves: every letter of their
    main and numbers exemplars (tools/cldr/exemplars.txt), with its uppercase (the simple mapping
    of UnicodeData.txt, applied to the base of the decomposed letter), joins the pack, though the
    default rule leaves out superscript letters such as the French ordinal U+1D49 and Tamazight
    U+02B7. Return each pack's letters with marks, in NFD, which join its spellings, as the
    Yoruba U+1EB9 U+0301 and the Dutch j with U+0301 do."""
    named = {}
    for start, end, name, category, fields in unicode_data:
        for cp in range(start, end + 1):
            named[cp] = (name if start == end else f"{name[1:-8]}-{cp:X}", category, fields[9])
    pack_scripts = {"LATIN": {"Latn"}, **identifier_scripts}
    entries = cldr.exclusions()
    spellings = {name: set() for name in letters}
    for pack, kind, item in cldr.items():
        if kind not in ("main", "numbers") or cldr.excluded(entries, pack, item):
            continue
        name = PACK_TABLES[pack]
        clusters = []
        for cp in (part for scalar in item for part in decompose(ord(scalar))):
            if marks[cp]:
                clusters[-1].append(cp)
            else:
                clusters.append([cp])
        for base, *run in clusters:
            unicode_name, category, upper = named[base]
            if not category.startswith("L"):
                continue
            for letter in {base, int(upper, 16) if upper else base}:
                if not letters[name][letter]:
                    scripts = extensions.get(letter, frozenset((primary[letter],)))
                    assert scripts & pack_scripts[name], (pack, hex(letter))
                    letters[name][letter] = 1
                    membership_changes[name].append((True, letter, named[letter][0]))
                if run:
                    spellings[name].add((letter, *canonical_order(run)))
    return spellings


def repertoire_tables(data, out, unicode_data, masks, styled, shared_symbols, own_symbols):
    aliases, primary, extensions = scripts(data)
    neutral = {"Zyyy", "Zinh"}
    allowed = bytearray(LIMIT)
    for field, status in rows(data, "IdentifierStatus.txt"):
        if status == "Allowed":
            start, end = span(field)
            allowed[start:end + 1] = b"\1" * (end + 1 - start)
    unified = set()
    for field, prop in rows(data, "PropList.txt"):
        if prop == "Unified_Ideograph":
            start, end = span(field)
            unified.update(range(start, end + 1))
    han = set(unihan_points(data, "Unihan_Selected.txt", "kUnihanCore2020"))
    han.update(unihan_points(data, "Unihan_Selected.txt", "kJIS0213"))
    composition_excluded = set()
    for field, prop, *_ in rows(data, "DerivedNormalizationProps.txt"):
        if prop == "Full_Composition_Exclusion":
            start, end = span(field)
            composition_excluded.update(range(start, end + 1))
    ignored = set()
    for field, prop, *_ in rows(data, "DerivedCoreProperties.txt"):
        if prop == "Default_Ignorable_Code_Point":
            start, end = span(field)
            ignored.update(range(start, end + 1))

    identifier_scripts = {
        "GREEK": {"Grek"},
        "CYRILLIC": {"Cyrl"},
        "EAST_ASIAN": {"Hani", "Hira", "Kana", "Hang"},
    }
    letters = {name: bytearray(LIMIT) for name in ("LATIN", *identifier_scripts)}
    membership_changes = {name: [] for name in letters}
    marks = bytearray(LIMIT)
    combining = {}
    canonical = {}
    excluded = {"<font>", "<super>", "<sub>", "<circle>", "<square>", "<wide>", "<narrow>"}

    # Permitted multi-script combinations (UTS #39 Highly Restrictive).
    # Each word passes if every concrete-script letter belongs to one group.
    groups = (
        ("Latn", "Hani", "Hira", "Kana"),
        ("Latn", "Hani", "Bopo"),
        ("Latn", "Hani", "Hang"),
    )
    concrete = set(aliases.values()) - neutral
    assert all(script in concrete for group in groups for script in group)
    table(out, "WORD_SCRIPT_GROUPS", "&[&str]", (
        "&[" + ", ".join(f'"{script}"' for script in group) + "]" for group in groups
    ))
    script_lists(data, out, unicode_data, concrete, primary)

    for start, end, unicode_name, category, fields in unicode_data:
        mapping = fields[2].split()
        if fields[0] != "0":
            combining[end] = int(fields[0])
        if mapping and not mapping[0].startswith("<"):
            canonical[end] = tuple(int(cp, 16) for cp in mapping)
        if category.startswith("M"):
            marks[start:end + 1] = b"\1" * (end + 1 - start)
        is_letter = category.startswith("L")
        if not is_letter and category != "Nl":
            continue
        compatible = not mapping or mapping[0] not in excluded
        for cp in range(start, end + 1):
            script = primary[cp]
            options = extensions.get(cp, frozenset((script,)))
            if not is_letter and (script != "Hani" or cp in unified or not allowed[cp]):
                continue
            if cp in ignored or cp in composition_excluded:
                continue
            if script == "Latn" and (compatible or cp in (0xAA, 0xBA)):
                assert "Latn" in options, hex(cp)
                letters["LATIN"][cp] = 1
            # latin-text extends Latn letters with Identifier_Status=Allowed shared letters
            # whose Script_Extensions intersect Latn (U+02BC) plus Hawaiian okina (U+02BB).
            if compatible and ((script in neutral and "Latn" in options and allowed[cp]) or cp == 0x02BB):
                assert allowed[cp], hex(cp)
                assert letters["LATIN"][cp] == 0, hex(cp)
                letters["LATIN"][cp] = 1
                membership_changes["LATIN"].append((True, cp, unicode_name))
            # U+02B9 MODIFIER LETTER PRIME and U+02BA MODIFIER LETTER DOUBLE PRIME, which romanize
            # the Cyrillic soft and hard signs in names: the ALA-LC Russian table writes ь and ъ
            # as them, and NamesList annotates them as the transliteration of both signs.
            # https://www.loc.gov/catdir/cpso/romanization/russian.pdf
            # https://www.unicode.org/Public/18.0.0/ucd/NamesList.txt
            if cp in (0x02B9, 0x02BA):
                assert letters["LATIN"][cp] == 0, hex(cp)
                letters["LATIN"][cp] = 1
                membership_changes["LATIN"].append((True, cp, unicode_name))
            if not compatible:
                continue
            membership = options if script in neutral else {script}
            for name, pack_scripts in identifier_scripts.items():
                if membership.isdisjoint(pack_scripts):
                    continue
                default = is_letter and bool(allowed[cp])
                admitted = bool(allowed[cp]) or (cp in unified and cp in han)
                if name == "GREEK" and is_letter and cp in POLYTONIC_GREEK:
                    admitted = True
                if cp in ORTHOGRAPHY_ADDITIONS:
                    assert not admitted, (name, f"redundant orthography addition U+{cp:04X}")
                    admitted = True
                letters[name][cp] = admitted
                if admitted != default:
                    label = unicode_name
                    if start != end and cp in unified:
                        label = f"CJK UNIFIED IDEOGRAPH-{cp:X}"
                    membership_changes[name].append((admitted, cp, label))

    def decompose(cp):
        if cp not in canonical:
            yield cp
        else:
            for part in canonical[cp]:
                yield from decompose(part)

    def canonical_order(marks):
        run = list(marks)
        # A class-zero mark starts a new run. Sorting is stable within a class.
        start = 0
        for end in range(len(run) + 1):
            if end == len(run) or combining.get(run[end], 0) == 0:
                run[start:end] = sorted(run[start:end], key=lambda mark: combining.get(mark, 0))
                start = end + 1
        return tuple(run)

    cldr_spellings = cldr_letters(unicode_data, letters, membership_changes, primary, extensions,
                                  marks, decompose, canonical_order, identifier_scripts)

    print("Repertoire changes from the default L* and Identifier_Status=Allowed selector with decomposition exclusions")
    for name, changes in membership_changes.items():
        added = sum(admitted for admitted, _, _ in changes)
        pack_label = f"{name.lower().replace('_', '-')}-text"
        print(f"{pack_label}  +{added} -{len(changes) - added}")
        for admitted, cp, unicode_name in changes:
            print(f"  {'+' if admitted else '-'} U+{cp:04X} {unicode_name}")

    pack_features = {
        "LATIN": 'feature = "pack-latin-text"',
        "GREEK": 'feature = "pack-greek-text"',
        "CYRILLIC": 'feature = "pack-cyrillic-text"',
        "EAST_ASIAN": 'feature = "pack-east-asian-text"',
    }
    spellings_by_pack = {}
    for name, members in letters.items():
        composed = {}
        for cp in canonical:
            if not members[cp]:
                continue
            base, *run = decompose(cp)
            assert members[base] and run and all(marks[mark] for mark in run), (name, hex(cp))
            composed[(base, *canonical_order(run))] = cp

        # Only the literal NFD marks are admitted. A prefix of a reordered
        # spelling can also be supplied as an admitted precomposed letter.
        extras = EXTRA_SPELLINGS.get(name, set()) | cldr_spellings[name]
        for base, *run in extras:
            assert members[base] and run and all(marks[mark] for mark in run), (name, hex(base))
            assert canonical_order(run) == tuple(run), (name, hex(base))
        spellings = set()
        for base, *run in set(composed) | extras:
            nfd_marks = tuple(run)
            for order in set(permutations(run)):
                if canonical_order(order) != nfd_marks:
                    continue
                spellings.add((base, *order))
                for end in range(1, len(order)):
                    partial = composed.get((base, *order[:end]))
                    if partial is not None:
                        spellings.add((partial, *order[end:]))

        sorted_spellings = sorted(spellings)
        assert all(2 <= len(w) <= 4 and w[0] < (1 << 14) for w in sorted_spellings), name
        spellings_by_pack[name] = sorted_spellings

        cfg = pack_features[name]
        if name == "EAST_ASIAN":
            cjk_set = {cp for cp, val in enumerate(members) if val}
            bitmap_pages_512(out, "EAST_ASIAN_LETTERS", cjk_set, cfg=cfg)
        else:
            table(out, f"{name}_LETTERS", "(u32, u32, bool)", (
                f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(members)
            ), cfg=cfg)

    all_words = [w for words in spellings_by_pack.values() for w in words]
    mark_alphabet = sorted({cp for w in all_words for cp in w[1:]})
    mark_ids = {cp: i + 1 for i, cp in enumerate(mark_alphabet)}
    assert len(mark_ids) <= 63 and max(mark_alphabet) <= 0xFFFF

    # A spelling's key: its base in the 14 bits above three 6-bit mark numbers, 0 for none.
    def encode_marked(word):
        return (word[0] << 18) | sum(mark_ids[m] << (12 - 6 * i) for i, m in enumerate(word[1:]))

    marked_any_cfg = (
        'any(feature = "pack-latin-text", feature = "pack-greek-text", '
        'feature = "pack-cyrillic-text", feature = "pack-east-asian-text")'
    )
    chunked_table(
        out,
        "MARKED_MARKS",
        "u16",
        (f"0x{cp:04X}" for cp in mark_alphabet),
        8,
        cfg=marked_any_cfg,
    )
    for name, sorted_spellings in spellings_by_pack.items():
        keys = [encode_marked(w) for w in sorted_spellings]
        assert keys == sorted(set(keys)), name
        chunked_table(
            out,
            f"{name}_MARKED",
            "u32",
            (f"0x{k:08X}" for k in keys),
            8,
            cfg=pack_features[name],
        )

    # The symbols each pack admits beyond ASCII: bit 0 for arabic-script, then latin-text,
    # greek-text, cyrillic-text and east-asian-text; the shared ones have every bit.
    bits = {"LATIN": 2, "GREEK": 4, "CYRILLIC": 8, "EAST_ASIAN": 16}
    symbol_bits = bytearray(LIMIT)
    for cp in shared_symbols:
        symbol_bits[cp] = 31
    for name, symbols in own_symbols.items():
        # The letter numbers, such as U+3007 in the CJK numbers exemplars, are letters already.
        symbols -= {cp for cp in symbols if letters[name][cp]}
        for cp in symbols:
            symbol_bits[cp] |= bits[name]
    table(out, "PACK_SYMBOLS", "(u32, u32, u8)", (
        f"(0x{start:X}, 0x{end:X}, {value})" for start, end, value in contiguous(symbol_bits)
    ))

    # arabic-script: Script=Arabic, Identifier_Status=Allowed, General_Category=Lo.
    # Script membership only; no spelling judgments.
    arabic_marks = {*range(0x064B, 0x0656), 0x0670}
    ny = property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "DerivedNormalizationProps.txt")
        if key == "NFC_QC"
    ])
    arabic_lo = bytearray(LIMIT)
    arabic_set = set()
    for start, end, _, category, fields in unicode_data:
        if category != "Lo":
            continue
        mapping = fields[2].split()
        for cp in range(start, end + 1):
            if primary[cp] != "Arab" or not allowed[cp]:
                continue
            assert cp not in ignored, hex(cp)
            assert cp not in composition_excluded, hex(cp)
            assert not mapping or mapping[0] not in excluded, hex(cp)
            arabic_lo[cp] = 1
            arabic_set.add(cp)
    assert len(arabic_set) == 155, len(arabic_set)
    assert all(not ny[cp] for cp in arabic_set), [hex(cp) for cp in arabic_set if ny[cp]]
    decomposed_arabic = set()
    for cp in arabic_set:
        if cp in canonical:
            base, *run = decompose(cp)
            assert base in arabic_set and set(run) <= {0x0653, 0x0654, 0x0655}, (
                hex(cp), hex(base), [hex(m) for m in run]
            )
            decomposed_arabic.add(cp)
    assert len(decomposed_arabic) == 8, [hex(cp) for cp in sorted(decomposed_arabic)]
    # NFC closure: composing any admitted Arabic Lo letter with any of the 12 marks stays in
    # arabic_set (excluding Full_Composition_Exclusion pairs), so skipping output after NFC is sound.
    for cp, parts in canonical.items():
        if cp in composition_excluded or len(parts) != 2:
            continue
        if parts[0] in arabic_set and parts[1] in arabic_marks:
            assert cp in arabic_set, (hex(cp), hex(parts[0]), hex(parts[1]))
    table(out, "ARABIC_SCRIPT_LETTERS", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(arabic_lo)
    ), cfg='feature = "pack-arabic-script"')

    clean_fast_path_tables(
        data, out, unicode_data, masks, styled,
        aliases, primary, extensions, letters, marks, canonical, combining,
        shared_symbols, own_symbols,
    )


def _emoji_bmp_starters(data):
    """Exact BMP set matching bounded_unicode::Edition::is_emoji_starter."""
    from generate_properties import points
    starters = set()
    for fname in ("emoji-sequences.txt", "emoji-zwj-sequences.txt"):
        for field, *_ in rows(data, fname):
            for seq in points(field):
                cp = ord(seq[0])
                if cp < 0x10000:
                    starters.add(cp)
    for field, style, *_ in rows(data, "emoji-variation-sequences.txt"):
        (seq,) = points(field)
        cp = ord(seq[0])
        if cp < 0x10000:
            starters.add(cp)
    for field, _status in rows(data, "emoji-test.txt"):
        (seq,) = points(field)
        cp = ord(seq[0])
        if cp < 0x10000:
            starters.add(cp)
    return starters


def _emit_u16_pairs(out, name, pairs, per_line=8, cfg=None):
    if cfg is not None:
        out.write(f"\n#[cfg({cfg})]\n")
    else:
        out.write("\n")
    out.write(f"#[rustfmt::skip]\npub(super) static {name}: &[(u16, u16)] = &[\n")
    for off in range(0, len(pairs), per_line):
        chunk = ", ".join(f"({a}, {b})" for a, b in pairs[off:off + per_line])
        out.write(f"    {chunk},\n")
    out.write("];\n")


def _base_certs_bits(raw):
    def is_printable_ascii(a):
        return a in (1, 4, 5) or 32 <= a <= 63

    def is_letter_sg(a, sg):
        return a in (32 + sg, 64 + sg, 96 + sg)

    def is_latin_plain_or_decomp(a):
        return a in (32 + 0, 96 + 0)

    def is_arab(a):
        return is_letter_sg(a, 3) or is_letter_sg(a, 4)

    def all_range(lo, hi, pred):
        return all(pred(raw[cp]) for cp in range(lo, hi + 1))

    bits = 0
    if all_range(0x20, 0x7E, is_printable_ascii):
        bits |= 1 << 0
    if raw[0x0A] == 2:
        bits |= 1 << 1
    if raw[0x09] == 3:
        bits |= 1 << 2
    if (
        all_range(0x00C0, 0x00D6, is_latin_plain_or_decomp)
        and all_range(0x00D8, 0x00F6, is_latin_plain_or_decomp)
        and all_range(0x00F8, 0x00FF, is_latin_plain_or_decomp)
    ):
        bits |= 1 << 3
    if (
        all_range(0x0410, 0x044F, lambda a: is_letter_sg(a, 1))
        and is_letter_sg(raw[0x0401], 1)
        and is_letter_sg(raw[0x0451], 1)
    ):
        bits |= 1 << 4
    if (
        all_range(0x0391, 0x03A1, lambda a: is_letter_sg(a, 2))
        and all_range(0x03B1, 0x03BF, lambda a: is_letter_sg(a, 2))
        and all_range(0x03C0, 0x03C9, lambda a: is_letter_sg(a, 2))
    ):
        bits |= 1 << 5
    if (
        all_range(0x0621, 0x063A, is_arab)
        and all_range(0x0641, 0x064A, is_arab)
        and all(is_arab(raw[cp]) for cp in (0x067E, 0x0686, 0x0698, 0x06A9, 0x06AF, 0x06CC))
    ):
        bits |= 1 << 6
    if all_range(0x4E00, 0x9FFF, lambda a: is_letter_sg(a, 5)):
        bits |= 1 << 7
    if (
        all_range(0x3041, 0x3096, lambda a: is_letter_sg(a, 6))
        and all_range(0x30A1, 0x30FA, lambda a: is_letter_sg(a, 6))
    ):
        bits |= 1 << 8
    if all_range(0xAC00, 0xD7A3, lambda a: a == 6):
        bits |= 1 << 9
    return bits


def compiled_skim_tables(data, out, unicode_data, masks, styled, allowed):
    """Emit shared 64-byte leaf pages, unified base skim tables with sparse kill bitsets, and
    1024-entry top maps for prose, label, source, and review."""
    from generate_properties import joining_values, normalization_row_fields, scripts as gp_scripts

    aliases, primary, extensions = gp_scripts(data)
    joining = joining_values(data)
    major = bytearray(LIMIT)
    marks = bytearray(LIMIT)
    width = bytearray(LIMIT)
    for start, end, _, category, fields in unicode_data:
        g = {"L": 1, "M": 2, "N": 3, "P": 4, "S": 5, "Z": 6}.get(category[0], 0)
        if g:
            major[start:end + 1] = bytes([g]) * (end + 1 - start)
        if category.startswith("M"):
            marks[start:end + 1] = b"\1" * (end + 1 - start)
        if start == end and fields[2].partition(" ")[0] in ("<wide>", "<narrow>"):
            width[start] = 1
    _, ccc_idx, nfd_resets, nfd_marks, has_decomp, _, can_compose_second = normalization_row_fields(
        data, unicode_data, marks
    )
    unicode_ccc = bytearray(LIMIT)
    for start, end, _, _, fields in unicode_data:
        c = int(fields[0]) if fields[0] else 0
        if c:
            unicode_ccc[start:end + 1] = bytes([c]) * (end + 1 - start)
    gb = property_values([
        (*span(field), prop) for field, prop, *_ in rows(data, "GraphemeBreakProperty.txt")
    ], ("CR", "LF", "Control", "L", "V", "LV", "LVT", "T", "Extend", "ZWJ",
        "SpacingMark", "Prepend", "Regional_Indicator"))
    incb = property_values([
        (*span(field), value)
        for field, prop, *values in rows(data, "DerivedCoreProperties.txt")
        if prop == "InCB" for value in values
    ], ("Linker", "Extend", "Consonant"))
    ep = property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "emoji-data.txt")
        if key == "Extended_Pictographic"
    ])
    ny = property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "DerivedNormalizationProps.txt")
        if key == "NFC_QC"
    ])
    emoji_starters = _emoji_bmp_starters(data)
    compat_notes = bytearray(LIMIT)
    white_space = CLASSES["White_Space"]
    emoji_prop = property_values([
        (*span(field), key) for field, key, *_ in rows(data, "emoji-data.txt") if key == "Emoji"
    ])
    for _, cp, _, _, fields in unicode_data:
        tag = fields[2].partition(" ")[0]
        if not tag.startswith("<") or tag in ("<wide>", "<narrow>", "<noBreak>"):
            continue
        if styled[cp] or cp in allowed or cp in ORDINARY_COMPATIBILITY:
            continue
        if masks[cp] & white_space or emoji_prop[cp]:
            continue
        compat_notes[cp] = 1

    greek_no_lookalike = {
        0x0393, 0x0394, 0x0398, 0x039B, 0x039E, 0x03A0, 0x03A3, 0x03A6, 0x03A8, 0x03A9,
        0x03B4, 0x03B6, 0x03B8, 0x03BB, 0x03BC, 0x03BE, 0x03C0, 0x03C6, 0x03C8,
    }
    sg_map = {
        "Latn": 0, "Cyrl": 1, "Grek": 2, "Hani": 5, "Hira": 6, "Kana": 6,
        "Deva": 7, "Beng": 8, "Thai": 9, "Khmr": 10, "Hebr": 11, "Tibt": 12,
        "Ethi": 13, "Mymr": 14, "Hang": 15, "Taml": 16, "Mlym": 17, "Knda": 18,
        "Telu": 19, "Sinh": 20, "Gujr": 21, "Guru": 22, "Orya": 23, "Geor": 24,
        "Armn": 25, "Laoo": 26,
    }
    cc_bit = CLASSES["Cc"]
    cf_bit = CLASSES["Cf"]
    co_bit = CLASSES["Co"]
    cn_bit = CLASSES["Cn"]
    nc_bit = CLASSES["Noncharacter_Code_Point"]
    bidi_bit = CLASSES["Bidi_Control"]
    di_bit = CLASSES["Default_Ignorable_Code_Point"]
    ws_bit = CLASSES["White_Space"]
    tag_bit = CLASSES["Tag_Payload"]

    # Guarantee page 0 is always the all-cold page [0u8; 64].
    zero_page = bytes(64)
    pages = [zero_page]
    page_map = {zero_page: 0}

    def intern_block(blk):
        pid = page_map.get(blk)
        if pid is None:
            pid = len(pages)
            page_map[blk] = pid
            pages.append(blk)
        return pid

    def intern(raw):
        return [intern_block(bytes(raw[p * 64:(p + 1) * 64])) for p in range(1024)]

    def mark_sg1(cp):
        opts = extensions.get(cp, frozenset((primary[cp],))) - {"Zyyy", "Zinh"}
        if len(opts) == 1:
            s = next(iter(opts))
            if s in sg_map:
                return sg_map[s]
        elif opts == frozenset(("Hira", "Kana")):
            return 6
        elif opts == frozenset(("Arab", "Syrc")):
            return 3
        return None

    def build_base_and_kills():
        # RuleId::ALL bit indices 0..37, plus:
        # 37 = KILL_REVIEW_MODE_BIT, 38 = KILL_RESTRICTED_MARKS_BIT, 39 = KILL_MIXED_SCRIPT_BIT.
        kill_bits = 40
        raw0 = bytearray(65536)
        raw1 = bytearray(65536)
        kills = [{} for _ in range(kill_bits)]

        def add_kill(bit, cp):
            p = cp >> 6
            kills[bit][p] = kills[bit].get(p, 0) | (1 << (cp & 63))

        for cp in range(65536):
            if 0xD800 <= cp <= 0xDFFF or cp == 0xFEFF:
                continue
            if cp == 0x20:
                raw0[cp] = raw1[cp] = 1
                continue
            if cp == 0x0A:
                raw0[cp] = raw1[cp] = 2
                add_kill(5, cp)   # CONTROLS
                add_kill(15, cp)  # LINE_BREAKS
                continue
            if cp == 0x09:
                raw0[cp] = raw1[cp] = 3
                # The skim refuses a space or tab before LF under line-end-whitespace, so that
                # rule leaves a tab boring; the rules that match a tab, or a run or edge it starts,
                # do not.
                for b in (5, 7, 22, 23, 26, 37):
                    add_kill(b, cp)
                continue

            m = masks[cp]
            mc = major[cp]
            is_ext = gb[cp] in (9, 11)
            is_neutral = (gb[cp] == 0 and ep[cp] == 0 and incb[cp] == 0)

            b0 = 0
            b1 = 0
            if marks[cp]:
                if (
                    nfd_resets[cp] == 0 and nfd_marks[cp] == 1
                    and not (m & (cf_bit | di_bit))
                ):
                    sg1 = mark_sg1(cp)
                    sg0 = sg1 if sg1 is not None else 31
                    if ny[cp] == 0 and can_compose_second[cp] == 0:
                        if is_ext and not is_neutral:
                            if ccc_idx[cp] == 0:
                                b0 = 128 + sg0
                                b1 = 128 + sg1 if sg1 is not None else 0
                            elif incb[cp] == 1:
                                if unicode_ccc[cp] == 9:
                                    b0 = 192 + sg0
                                    b1 = 192 + sg1 if sg1 is not None else 0
                            else:
                                b0 = 160 + sg0
                                b1 = 160 + sg1 if sg1 is not None else 0
                        elif not is_ext and is_neutral and ccc_idx[cp] == 0:
                            b0 = 8
                            b1 = 8 if sg1 == 14 else 0
                    elif not has_decomp[cp] and is_ext and not is_neutral and incb[cp] != 1:
                        b0 = 224 + sg0
                        b1 = 224 + sg1 if sg1 is not None else 0
            elif ccc_idx[cp] or is_ext:
                continue
            elif 0xAC00 <= cp <= 0xD7A3:
                b0 = b1 = 6
            elif not is_neutral and (
                mc != 1 or not (gb[cp] == 0 and ep[cp] == 0 and incb[cp] == 3)
            ):
                continue
            elif mc == 1:
                if joining[cp] == 1:
                    continue
                opts = extensions.get(cp, frozenset((primary[cp],))) - {"Zyyy", "Zinh"}
                if not opts:
                    continue
                is_arab = (opts == {"Arab"})
                if is_arab:
                    sg0 = 3 if joining[cp] in (2, 3) else 4
                elif len(opts) == 1 and next(iter(opts)) in sg_map:
                    sg0 = sg_map[next(iter(opts))]
                elif opts == {"Hira", "Kana"}:
                    sg0 = 6
                else:
                    sg0 = 31

                def cls(sg):
                    if nfd_marks[cp] > 0:
                        return 96 + sg
                    if not is_neutral:
                        return 64 + sg
                    return 32 + sg

                b0 = cls(sg0)
                if cp in greek_no_lookalike:
                    b1 = 7
                elif is_arab:
                    b1 = b0
                else:
                    sg1 = None
                    if len(opts) == 1 and next(iter(opts)) in sg_map:
                        sg1 = sg_map[next(iter(opts))]
                    elif opts == {"Hira", "Kana"}:
                        sg1 = 6
                    b1 = cls(sg1) if sg1 is not None else 0
            elif not is_neutral:
                continue
            elif mc == 3:
                b0 = b1 = 5
            else:
                b0 = b1 = 4

            if b0 == 0 and b1 == 0:
                continue
            raw0[cp] = b0
            raw1[cp] = b1

            if b0 != 0 and b1 == 0:
                add_kill(39, cp)  # KILL_MIXED_SCRIPT_BIT

            # Stateless rule hits
            if m & cc_bit:
                add_kill(5, cp)   # CONTROLS
                if cp != 0x0A:
                    add_kill(7, cp)  # CONTROLS_EXCEPT_LF
                    if cp not in (0x09, 0x0D):
                        add_kill(6, cp)  # CONTROLS_EXCEPT_TAB_LF
                if cp not in (0x09, 0x0A):
                    add_kill(31, cp)  # SOURCE_CONTROLS
                add_kill(37, cp)  # KILL_REVIEW_MODE_BIT
            if cp == 0x0D:
                add_kill(6, cp)   # CONTROLS_EXCEPT_TAB_LF
                add_kill(14, cp)  # CR
            if cp in (0x202D, 0x202E):
                add_kill(2, cp)   # DIRECTION_OVERRIDES
            if 0x2066 <= cp <= 0x2069:
                add_kill(35, cp)  # DIRECTION_ISOLATES
            if cp in (0x202A, 0x202B, 0x202C):
                add_kill(36, cp)  # DIRECTION_EMBEDDINGS
            if cp in (0x200E, 0x200F, 0x061C):
                add_kill(3, cp)   # DIRECTION_MARKS
            if m & co_bit:
                add_kill(10, cp)  # PRIVATE_USE
            if m & (cn_bit | nc_bit):
                add_kill(11, cp)  # UNASSIGNED
            if cp == 0x00AD:
                add_kill(16, cp)  # SOFT_HYPHENS
            if cp in (0x2010, 0x2011):
                add_kill(19, cp)  # HYPHEN_VARIANTS
            if cp == 0xFFFC:
                add_kill(12, cp)  # OBJECT_REPLACEMENTS
            if cp == 0xFFFD:
                add_kill(32, cp)  # REPLACEMENT_CHARACTERS
            if width[cp] and cp not in (0x3000, 0xFFA0):
                add_kill(9, cp)   # WIDTH_FORMS
            if 0xFB00 <= cp <= 0xFB06:
                add_kill(29, cp)  # LATIN_LIGATURES
            if styled[cp]:
                add_kill(8, cp)   # STYLED_ALPHANUMERICS

            # Stateful cold triggers & review mode
            if cp in (0x0A, 0x0B, 0x0C, 0x0D, 0x85, 0x2028, 0x2029):
                add_kill(15, cp)  # LINE_BREAKS
                add_kill(37, cp)  # KILL_REVIEW_MODE_BIT
            if compat_notes[cp]:
                add_kill(37, cp)  # KILL_REVIEW_MODE_BIT
            if m & tag_bit:
                add_kill(0, cp)   # TAG_PAYLOADS
            if cp == 0x2800:
                add_kill(27, cp)  # BLANK_SUBSTITUTES
                add_kill(26, cp)  # BLANK
            if cp in (0x2028, 0x2029, 0x1680):
                add_kill(20, cp)  # NONSTANDARD_SEPARATORS
            if cp in (0x00A0, 0x202F, 0x205F) or 0x2000 <= cp <= 0x200A:
                add_kill(18, cp)  # SPACE_VARIANTS
            if cp == 0x3000:
                add_kill(34, cp)  # IDEOGRAPHIC_SPACE
            if cp in APOSTROPHE_ACCENTS:
                add_kill(33, cp)  # APOSTROPHE_VARIANTS
            if cp == 0x2060:
                add_kill(30, cp)  # WORD_JOINERS
            if cp in (0xFEFF, 0x200B, 0x200C, 0x2060, 0x00AD, 0x200E, 0x200F, 0x061C):
                add_kill(17, cp)  # PASTE_DEBRIS
            if m & (cf_bit | di_bit):
                add_kill(4, cp)   # INVISIBLES
                add_kill(26, cp)  # BLANK
            if (m & ws_bit) or mc == 6:
                add_kill(21, cp)  # LINE_END_WHITESPACE
                add_kill(22, cp)  # OUTER_WHITESPACE
                add_kill(23, cp)  # REPEATED_SPACES
            if m & ws_bit:
                add_kill(26, cp)  # BLANK

            is_ascii_emoji_base = cp in (0x23, 0x2A, *range(0x30, 0x3A))
            if not is_ascii_emoji_base and cp in emoji_starters:
                add_kill(1, cp)   # EMOJI
                add_kill(4, cp)   # INVISIBLES
                add_kill(24, cp)  # DETACHED_MARKS

            if marks[cp]:
                if cp == 0x20E3:
                    add_kill(1, cp)   # EMOJI
                add_kill(38, cp)      # KILL_RESTRICTED_MARKS_BIT
            else:
                if nfd_marks[cp] > 3:
                    add_kill(25, cp)  # EXCESSIVE_MARKS
                if ny[cp] or can_compose_second[cp]:
                    add_kill(13, cp)  # NON_NFC
                if mc == 1 and (m & (ws_bit | di_bit)):
                    add_kill(24, cp)  # DETACHED_MARKS

        return raw0, raw1, kills

    def build(
        check_ms, check_exc_marks, check_det_marks, check_nfc, check_styled,
        check_ligs, check_ctrl_no_lf, check_src_ctrl, check_cr, check_lf,
        check_ws_rules, check_inv, check_debris, check_dir, check_soft,
        check_hyph, check_wj, check_sp_var, check_nonstd, check_ideo, check_blank_sub,
        check_emoji, check_repl, check_pua, check_apos, review_mode, tab_ok,
    ):
        raw = bytearray(65536)
        for cp in range(65536):
            if 0xD800 <= cp <= 0xDFFF:
                continue
            if cp == 0x20:
                raw[cp] = 1
                continue
            if cp == 0x0A:
                if not check_lf:
                    raw[cp] = 2
                continue
            if cp == 0x09:
                if tab_ok:
                    raw[cp] = 3
                continue
            m = masks[cp]
            mc = major[cp]
            if (
                ((check_pua and (m & co_bit)) or (m & (cn_bit | nc_bit | bidi_bit | tag_bit)))
                or ((review_mode or check_ctrl_no_lf or check_src_ctrl) and (m & cc_bit))
                or (check_cr and cp == 0x0D)
                or ((check_lf or review_mode) and cp in (0x0A, 0x0B, 0x0C, 0x0D, 0x85, 0x2028, 0x2029))
                or ((check_inv or check_debris) and (m & (cf_bit | di_bit)))
                or (check_dir and cp in (0x200E, 0x200F, 0x061C))
                or (check_soft and cp == 0xAD)
                or (check_hyph and cp in (0x2010, 0x2011))
                or (check_apos and cp in APOSTROPHE_ACCENTS)
                or (check_wj and cp == 0x2060)
                or cp == 0xFFFC
                or (check_repl and cp == 0xFFFD)
                or (check_blank_sub and cp == 0x2800)
                or (check_nonstd and cp in (0x2028, 0x2029, 0x1680))
                or (check_sp_var and (cp in (0x00A0, 0x202F, 0x205F) or 0x2000 <= cp <= 0x200A))
                or (check_ideo and cp == 0x3000)
                or (check_ws_rules and ((m & ws_bit) or mc == 6))
            ):
                continue
            if check_styled and styled[cp]:
                continue
            if check_ligs and 0xFB00 <= cp <= 0xFB06:
                continue
            if review_mode and compat_notes[cp]:
                continue
            is_ascii_emoji_base = cp in (0x23, 0x2A, *range(0x30, 0x3A))
            if check_emoji and not is_ascii_emoji_base and cp in emoji_starters:
                continue
            if check_emoji and is_ascii_emoji_base and not review_mode:
                continue
            if not is_ascii_emoji_base and (check_inv or check_det_marks) and cp in emoji_starters:
                continue
            if check_exc_marks and not marks[cp] and nfd_marks[cp] > 3:
                continue
            is_ext = gb[cp] in (9, 11)
            is_neutral = (gb[cp] == 0 and ep[cp] == 0 and incb[cp] == 0)
            if marks[cp]:
                if (
                    nfd_resets[cp] == 0 and nfd_marks[cp] == 1
                    and not (m & (cf_bit | di_bit))
                ):
                    sg1 = mark_sg1(cp)
                    sg = (sg1 if sg1 is not None else 31) if not check_ms else sg1
                    if sg is not None:
                        if ny[cp] == 0 and can_compose_second[cp] == 0:
                            if is_ext and not is_neutral:
                                if ccc_idx[cp] == 0:
                                    raw[cp] = 128 + sg
                                elif incb[cp] == 1 and unicode_ccc[cp] == 9:
                                    raw[cp] = 192 + sg
                                elif incb[cp] != 1:
                                    raw[cp] = 160 + sg
                            elif (
                                not is_ext and is_neutral and ccc_idx[cp] == 0
                                and (not check_ms or sg1 == 14)
                            ):
                                raw[cp] = 8
                        elif (
                            not has_decomp[cp] and is_ext and not is_neutral and incb[cp] != 1
                        ):
                            raw[cp] = 224 + sg
                continue
            if check_nfc and (ny[cp] or can_compose_second[cp]):
                continue
            if ccc_idx[cp]:
                continue
            if is_ext:
                continue
            if 0xAC00 <= cp <= 0xD7A3:
                raw[cp] = 6
                continue
            if not is_neutral:
                if mc != 1 or not (gb[cp] == 0 and ep[cp] == 0 and incb[cp] == 3):
                    continue
            if mc == 1:
                if joining[cp] == 1:
                    continue
                opts = extensions.get(cp, frozenset((primary[cp],)))
                concrete = opts - {"Zyyy", "Zinh"}
                if not concrete:
                    continue
                if check_ms and cp in greek_no_lookalike:
                    raw[cp] = 7
                    continue
                if concrete == {"Arab"}:
                    sg = 3 if joining[cp] in (2, 3) else 4
                elif len(concrete) == 1 and next(iter(concrete)) in sg_map:
                    sg = sg_map[next(iter(concrete))]
                elif concrete == {"Hira", "Kana"}:
                    sg = 6
                elif not check_ms:
                    sg = 31
                else:
                    continue
                if nfd_marks[cp] > 0:
                    raw[cp] = 96 + sg
                elif not is_neutral:
                    raw[cp] = 64 + sg
                else:
                    raw[cp] = 32 + sg
                continue
            if not is_neutral:
                continue
            if mc == 3:
                raw[cp] = 5
            else:
                raw[cp] = 4
        return intern(raw)

    # Unified SkimBase (mode0 with unified marks + ms_patch for mode1 + 3-tier kills).
    # Intern base and ms_patch pages first so every base page ID sits in 0..base_page_count,
    # allowing a compact SKIM_BASE_PAGE_NONZERO slice while preset tables still deduplicate.
    raw0, raw1, kills = build_base_and_kills()
    base_top = intern(raw0)

    ms_patch = []
    for p in range(1024):
        base_cp = p * 64
        if any(raw1[cp] != 0 and raw1[cp] != raw0[cp] for cp in range(base_cp, base_cp + 64)):
            pid1 = intern_block(bytes(raw1[base_cp:base_cp + 64]))
            ms_patch.append((p, pid1))

    base_page_count = len(pages)
    base_page_nonzero = [
        sum((1 << i) for i, b in enumerate(leaf) if b)
        for leaf in pages[:base_page_count]
    ]

    # prose
    prose_top = build(
        check_ms=False, check_exc_marks=True, check_det_marks=True, check_nfc=True,
        check_styled=False, check_ligs=False, check_ctrl_no_lf=True, check_src_ctrl=False,
        check_cr=True, check_lf=False, check_ws_rules=True, check_inv=True, check_debris=True,
        check_dir=False, check_soft=False, check_hyph=False, check_wj=False, check_sp_var=False,
        check_nonstd=True, check_ideo=True, check_blank_sub=False, check_emoji=False, check_repl=True,
        check_pua=True, check_apos=False, review_mode=False, tab_ok=True,
    )
    # label
    label_top = build(
        check_ms=True, check_exc_marks=True, check_det_marks=True, check_nfc=True,
        check_styled=True, check_ligs=True, check_ctrl_no_lf=True, check_src_ctrl=False,
        check_cr=True, check_lf=True, check_ws_rules=True, check_inv=True, check_debris=True,
        check_dir=True, check_soft=True, check_hyph=True, check_wj=True, check_sp_var=True,
        check_nonstd=True, check_ideo=True, check_blank_sub=True, check_emoji=False, check_repl=True,
        check_pua=True, check_apos=True, review_mode=False, tab_ok=False,
    )
    # source
    source_top = build(
        check_ms=False, check_exc_marks=False, check_det_marks=False, check_nfc=False,
        check_styled=False, check_ligs=False, check_ctrl_no_lf=False, check_src_ctrl=True,
        check_cr=False, check_lf=False, check_ws_rules=False, check_inv=True, check_debris=False,
        check_dir=True, check_soft=True, check_hyph=False, check_wj=True, check_sp_var=False,
        check_nonstd=True, check_ideo=True, check_blank_sub=True, check_emoji=False, check_repl=False,
        check_pua=False, check_apos=False, review_mode=False, tab_ok=True,
    )
    # review
    review_top = build(
        check_ms=True, check_exc_marks=True, check_det_marks=True, check_nfc=True,
        check_styled=True, check_ligs=False, check_ctrl_no_lf=False, check_src_ctrl=False,
        check_cr=True, check_lf=False, check_ws_rules=True, check_inv=True, check_debris=True,
        check_dir=True, check_soft=True, check_hyph=True, check_wj=True, check_sp_var=True,
        check_nonstd=True, check_ideo=True, check_blank_sub=True, check_emoji=True, check_repl=True,
        check_pua=True, check_apos=False, review_mode=True, tab_ok=False,
    )

    cert0 = _base_certs_bits(raw0)
    cert1 = _base_certs_bits(raw1)

    full_runs = []
    full_offs = [0]
    singles = []
    single_offs = [0]
    partial_pages = []
    partial_masks = []
    partial_offs = [0]
    all_ones = (1 << 64) - 1
    for kmap in kills:
        full_p = sorted(p for p, km in kmap.items() if km == all_ones)
        for p in full_p:
            if full_runs and len(full_runs) > full_offs[-1] and p == full_runs[-1][1] + 1:
                full_runs[-1] = (full_runs[-1][0], p)
            else:
                full_runs.append((p, p))
        full_offs.append(len(full_runs))
        for p in sorted(kmap):
            km = kmap[p]
            if km == all_ones:
                continue
            if km & (km - 1) == 0:
                bit = km.bit_length() - 1
                singles.append((p << 6) | bit)
            else:
                partial_pages.append(p)
                partial_masks.append(km)
        single_offs.append(len(singles))
        partial_offs.append(len(partial_pages))

    assert len(pages) <= 65536
    assert pages[0] == zero_page
    assert len(full_runs) <= 65535 and len(singles) <= 65535 and len(partial_pages) <= 65535

    out.write("\n#[rustfmt::skip]\npub(super) static SKIM_PAGES: &[[u8; 64]] = &[\n")
    for leaf in pages:
        out.write("    [\n")
        for off in range(0, 64, 16):
            out.write("        " + ", ".join(f"{b}" for b in leaf[off:off + 16]) + ",\n")
        out.write("    ],\n")
    out.write("];\n")

    preset_cfg = 'all(feature = "emoji-data", feature = "ivd-data")'
    for name, top in (
        ("SKIM_PROSE_TOP", prose_top),
        ("SKIM_LABEL_TOP", label_top),
        ("SKIM_SOURCE_TOP", source_top),
        ("SKIM_REVIEW_TOP", review_top),
    ):
        chunked_table(out, name, "u16", (f"{v}" for v in top), 16, cfg=preset_cfg)

    chunked_table(out, "SKIM_BASE_TOP", "u16", (f"{v}" for v in base_top), 16)
    chunked_table(
        out,
        "SKIM_BASE_PAGE_NONZERO",
        "u64",
        (f"0x{v:016X}" for v in base_page_nonzero),
        4,
    )
    _emit_u16_pairs(out, "SKIM_BASE_MS_PATCH", ms_patch, per_line=8)
    out.write(
        f"\npub(super) const SKIM_BASE_CERTS: [u16; 2] = [0x{cert0:04X}, 0x{cert1:04X}];\n"
    )
    _emit_u16_pairs(out, "SKIM_KILL_FULL_RUNS", full_runs, per_line=8)
    chunked_table(out, "SKIM_KILL_FULL_OFFS", "u16", (f"{v}" for v in full_offs), 16)
    chunked_table(out, "SKIM_KILL_SINGLES", "u16", (f"0x{v:04X}" for v in singles), 12)
    chunked_table(out, "SKIM_KILL_SINGLE_OFFS", "u16", (f"{v}" for v in single_offs), 16)
    chunked_table(out, "SKIM_KILL_PARTIAL_PAGES", "u16", (f"{v}" for v in partial_pages), 16)
    chunked_table(out, "SKIM_KILL_PARTIAL_MASKS", "u64", (f"0x{v:016X}" for v in partial_masks), 4)
    chunked_table(out, "SKIM_KILL_PARTIAL_OFFS", "u16", (f"{v}" for v in partial_offs), 16)


def generate(data, out):
    out.write("// Generated by text-policy/tools/generate_policy.py.\n")
    out.write("\nuse crate::DecompositionTag;\n\n")
    write_edition(out, data)
    unicode_data = list(unicode_ranges(data))
    masks = scalar_masks(data, unicode_data)
    shared_symbols, own_symbols = pack_symbols(data, unicode_data)
    allowed = styled_allowed(unicode_data, shared_symbols, own_symbols)
    styled = styled_table(out, unicode_data, allowed)
    width_table(out, unicode_data)
    emoji = emoji_table(out, data)
    emoji_modifier_table(out, data)
    prepended_concatenation_mark_table(out, data)
    ligature_table(out, unicode_data)
    check_apostrophe_accents(unicode_data)
    compatibility_table(out, unicode_data, masks, styled, emoji, allowed)
    repertoire_tables(data, out, unicode_data, masks, styled, shared_symbols, own_symbols)
    compiled_skim_tables(data, out, unicode_data, masks, styled, allowed)


def write_edition(out, data):
    edition_id, edition_digest, _ = edition_manifest(data)
    out.write(f"pub(super) const EDITION_ID: &str = {rust_string_literal(edition_id)};\n")
    out.write(
        "pub(super) const EDITION_DIGEST: &str =\n"
        f"    {rust_string_literal(edition_digest)};\n"
    )


def generate_transform(data, out):
    out.write("// Generated by text-policy/tools/generate_policy.py.\n\n")
    write_edition(out, data)
    transform_tables(out, list(unicode_ranges(data)))


if __name__ == "__main__":
    data, properties, transform = map(Path, sys.argv[1:])
    with properties.open("w", encoding="utf-8", newline="\n") as out:
        generate(data, out)
    with transform.open("w", encoding="utf-8", newline="\n") as out:
        generate_transform(data, out)
