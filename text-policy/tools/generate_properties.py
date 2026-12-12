"""Generate the inspection, repertoire, segmentation and emoji tables."""

from array import array
from itertools import permutations
from pathlib import Path
import sys
import xml.etree.ElementTree as ET


LIMIT = 0x110000
CATEGORIES = ("Cc", "Cf", "Co", "Cn")
PROPERTIES = (
    "Noncharacter_Code_Point", "White_Space", "Bidi_Control", "Join_Control",
    "Variation_Selector", "Default_Ignorable_Code_Point",
)
TAGS = ("Tag_Payload", "Language_Tag", "Cancel_Tag")
CLASSES = {name: 1 << i for i, name in enumerate(CATEGORIES + PROPERTIES + TAGS)}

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
}


def rows(data, filename):
    for line in (data / filename).read_text(encoding="utf-8").splitlines():
        content = line.partition("#")[0].strip()
        if content:
            yield [field.strip() for field in content.split(";")]


def span(field):
    start, _, end = field.partition("..")
    return int(start, 16), int(end or start, 16)


def unihan_points(data, filename, property_name):
    with (data / filename).open(encoding="utf-8") as unihan:
        for line in unihan:
            if line.startswith("U+"):
                code_point, prop, _ = line.split("\t")
                if prop == property_name:
                    yield int(code_point[2:], 16)


def points(field):
    if ".." in field:
        start, end = span(field)
        return (chr(cp) for cp in range(start, end + 1))
    return ["".join(chr(int(cp, 16)) for cp in field.split())]


def contiguous(values):
    start = 0
    value = values[0]
    for i, next_value in enumerate(values, 0):
        if next_value != value:
            if value:
                yield start, i - 1, value
            start, value = i, next_value
    if value:
        yield start, len(values) - 1, value


def unicode_ranges(data):
    first = None
    for cp, name, category, *fields in rows(data, "UnicodeData.txt"):
        value = int(cp, 16)
        if name.endswith(", First>"):
            first = value
            continue
        start = value if first is None else first
        first = None
        yield start, value, name, category, fields


def scalar_tables(data, out, unicode_data, names):
    masks = array("H", [CLASSES["Cn"]]) * LIMIT
    for start, end, _, category, _ in unicode_data:
        for scalar in range(start, end + 1):
            masks[scalar] = CLASSES.get(category, 0)
    for filename in ("PropList.txt", "DerivedCoreProperties.txt"):
        for field, prop, *_ in rows(data, filename):
            if prop in PROPERTIES:
                start, end = span(field)
                for cp in range(start, end + 1):
                    masks[cp] |= CLASSES[prop]
    for cp in range(0xE0020, 0xE007F):
        masks[cp] |= CLASSES["Tag_Payload"]
    masks[0xE0001] |= CLASSES["Language_Tag"]
    masks[0xE007F] |= CLASSES["Cancel_Tag"]
    for cp in range(LIMIT):
        if masks[cp] & CLASSES["Noncharacter_Code_Point"]:
            masks[cp] &= ~CLASSES["Cn"]
    for name, mask in CLASSES.items():
        out.write(f"pub(super) const CLASS_{name.upper()}: u16 = {mask};\n")
    table(out, "SCALAR_CLASSES", "(u32, u32, u16)", (
        f"(0x{start:X}, 0x{end:X}, {mask})" for start, end, mask in contiguous(masks)
    ))
    scalar_names(out, (
        (cp, name) for cp, name in names
        if masks[cp] or cp in (0x2010, 0x2011)  # hyphen-variants@1 findings
    ))


def scalar_names(out, names):
    table(out, "SCALAR_NAMES", "(u32, &str)", (
        f'(0x{cp:X}, "{name}")' for cp, name in names
    ))


def inspector_names(out, unicode_data, names):
    scalar_names(out, names)
    name_prefixes = []
    # Unicode 18, section 4.8, Table 4-8 gives the names omitted from UnicodeData.txt.
    for start, end, name, _, _ in unicode_data:
        if name.startswith("<CJK Ideograph"):
            name_prefixes.append((start, end, "CJK UNIFIED IDEOGRAPH-"))
        elif name.startswith("<Tangut Ideograph"):
            name_prefixes.append((start, end, "TANGUT IDEOGRAPH-"))
        elif name == "<Jurchen Character, Last>":
            name_prefixes.append((start, end, "JURCHEN CHARACTER-"))
        elif name == "<Seal Character, Last>":
            name_prefixes.append((start, end, "SMALL SEAL CHARACTER-"))
    table(out, "SCALAR_NAME_PREFIXES", "(u32, u32, &str)", (
        f'(0x{start:X}, 0x{end:X}, "{prefix}")' for start, end, prefix in name_prefixes
    ))


def property_table(out, name, rows, values=None):
    if values:
        values_by_name = {value: i for i, value in enumerate(values, 1)}
    else:
        values_by_name = {row[2]: 1 for row in rows}
    table(out, name, "(u32, u32, u8)", (
        f"(0x{start:X}, 0x{end:X}, {values_by_name[value]})"
        for start, end, value in sorted(rows)
    ))


def check_tables(data, out, unicode_data):
    styles = {"<font>": "Font", "<super>": "Super", "<sub>": "Sub",
              "<circle>": "Circle", "<square>": "Square"}
    allowed = {0xAA, 0xBA, 0x2122, 0x2139}
    alphanumeric = bytearray(LIMIT)
    for start, end, _, category, _ in unicode_data:
        if category.startswith("L") or category == "Nd":
            alphanumeric[start:end + 1] = b"\1" * (end + 1 - start)
    styled = [""] * LIMIT
    for _, cp, _, _, fields in unicode_data:
        tag, _, mapping = fields[2].partition(" ")
        if tag in styles and cp not in allowed and any(
            alphanumeric[int(ch, 16)] for ch in mapping.split()
        ):
            styled[cp] = styles[tag]
    table(out, "STYLED_COMPATIBILITY", "(u32, u32, Option<DecompositionTag>)", (
        f"(0x{start:X}, 0x{end:X}, Some(DecompositionTag::{tag}))"
        for start, end, tag in contiguous(styled)
    ))

    joining = {"C": "JoinCausing", "D": "Dual", "L": "Left", "R": "Right", "T": "Transparent"}
    table(out, "JOINING_TYPE", "(u32, u32, JoiningType)", (
        f"(0x{start:X}, 0x{end:X}, JoiningType::{joining[value]})"
        for start, end, value in sorted(
            (*span(field), value) for field, value in rows(data, "DerivedJoiningType.txt")
        )
    ))


def repertoire_tables(data, out, unicode_data):
    aliases = {
        long: short for prop, short, long, *_ in rows(data, "PropertyValueAliases.txt")
        if prop == "sc"
    }
    primary = ["Zzzz"] * LIMIT
    for field, name in rows(data, "Scripts.txt"):
        start, end = span(field)
        primary[start:end + 1] = [aliases[name]] * (end + 1 - start)
    extensions = {}
    for field, scripts in rows(data, "ScriptExtensions.txt"):
        start, end = span(field)
        extensions.update(dict.fromkeys(range(start, end + 1), frozenset(scripts.split())))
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
    han = set(unihan_points(data, "Unihan_DictionaryLikeData.txt", "kUnihanCore2020"))
    han.update(unihan_points(data, "Unihan_OtherMappings.txt", "kJIS0213"))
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
        "GREEK_LIMITED": {"Grek"},
        "CYRILLIC_LIMITED": {"Cyrl"},
        "CJK_LIMITED": {"Hani", "Hira", "Kana", "Hang"},
    }
    letters = {name: bytearray(LIMIT) for name in ("LATIN", *identifier_scripts)}
    membership_changes = {name: [] for name in letters}
    word_scripts = [0] * LIMIT
    marks = bytearray(LIMIT)
    combining = {}
    canonical = {}
    excluded = {"<font>", "<super>", "<sub>", "<circle>", "<square>", "<wide>", "<narrow>"}

    # Give each permitted combination its own bit. It survives the word's
    # intersection exactly when every letter can be written within that group.
    groups = (
        {"Latn", "Hani", "Hira", "Kana"},
        {"Latn", "Hani", "Bopo"},
        {"Latn", "Hani", "Hang"},
    )
    scripts = sorted((set(aliases.values()) - neutral))
    bits = {script: 1 << (i + len(groups)) for i, script in enumerate(scripts)}
    assert len(bits) + len(groups) <= 192
    script_masks = {}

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
            if is_letter:
                if options not in script_masks:
                    concrete = options - neutral
                    script_masks[options] = (
                        sum(bits[s] for s in concrete)
                        | sum(1 << i for i, group in enumerate(groups) if concrete & group)
                    ) if concrete else (1 << 192) - 1
                word_scripts[cp] = script_masks[options]
            elif script != "Hani" or cp in unified or not allowed[cp]:
                continue
            if cp in ignored or cp in composition_excluded:
                continue
            if script == "Latn" and (compatible or cp in (0xAA, 0xBA)):
                assert "Latn" in options, hex(cp)
                letters["LATIN"][cp] = 1
            if not compatible:
                continue
            membership = options if script in neutral else {script}
            for name, pack_scripts in identifier_scripts.items():
                if membership.isdisjoint(pack_scripts):
                    continue
                default = is_letter and bool(allowed[cp])
                admitted = bool(allowed[cp]) or (cp in unified and cp in han)
                if cp in ORTHOGRAPHY_ADDITIONS:
                    assert not admitted, (name, f"redundant orthography addition U+{cp:04X}")
                    admitted = True
                letters[name][cp] = admitted
                if admitted != default:
                    label = unicode_name
                    if start != end and cp in unified:
                        label = f"CJK UNIFIED IDEOGRAPH-{cp:X}"
                    membership_changes[name].append((admitted, cp, label))

    print("Repertoire changes from the default L* and Identifier_Status=Allowed selector with decomposition exclusions")
    for name, changes in membership_changes.items():
        added = sum(admitted for admitted, _, _ in changes)
        print(f"{name.lower().replace('_', '-')}@1  +{added} -{len(changes) - added}")
        for admitted, cp, unicode_name in changes:
            print(f"  {'+' if admitted else '-'} U+{cp:04X} {chr(cp)} {unicode_name}")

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

    table(out, "REPERTOIRE_MARKS", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(marks)
    ))

    def script_words(mask):
        return ", ".join(f"0x{(mask >> shift) & ((1 << 64) - 1):X}" for shift in (0, 64, 128))

    table(out, "LETTER_SCRIPTS", "(u32, u32, [u64; 3])", (
        f"(0x{start:X}, 0x{end:X}, [{script_words(mask)}])"
        for start, end, mask in contiguous(word_scripts)
    ))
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
        spellings = set()
        for base, *run in composed:
            nfd_marks = tuple(run)
            for order in set(permutations(run)):
                if canonical_order(order) != nfd_marks:
                    continue
                spellings.add((base, *order))
                for end in range(1, len(order)):
                    partial = composed.get((base, *order[:end]))
                    if partial is not None:
                        spellings.add((partial, *order[end:]))

        table(out, f"{name}_LETTERS", "(u32, u32, bool)", (
            f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(members)
        ))
        table(out, f"{name}_MARKED", "&str", (
            '"' + "".join(f"\\u{{{cp:x}}}" for cp in spelling) + '"' for spelling in sorted(spellings)
        ))


def annex_c(data):
    for filename in ("subdivision.xml", "region.xml"):
        for ids in ET.parse(data / filename).iterfind(".//id"):
            if ids.attrib["idStatus"] not in ("regular", "deprecated", "macroregion"):
                continue
            for compact in ids.text.split():
                start, _, end = compact.partition("~")
                codes = [start]
                if end:
                    assert len(end) == 1
                    codes = (start[:-1] + chr(cp) for cp in range(ord(start[-1]), ord(end) + 1))
                for code in codes:
                    if filename == "subdivision.xml" or (len(code) == 3 and code.isdecimal()):
                        yield code


def emoji_tables(data, out):
    flags = sorted(set(annex_c(data)))
    assert len(flags) == 5684
    emoji = {"🏴" + "".join(chr(0xE0000 + ord(c)) for c in flag) + "\U000e007f"
             for flag in flags}
    for filename in ("emoji-sequences.txt", "emoji-zwj-sequences.txt"):
        for field, *_ in rows(data, filename):
            emoji.update(points(field))
    text_bases = set()
    for field, style, *_ in rows(data, "emoji-variation-sequences.txt"):
        sequence, = points(field)
        if style == "emoji style":
            emoji.add(sequence)
        else:
            assert style == "text style" and sequence[-1] == "\ufe0e"
            text_bases.add(ord(sequence[0]))
    for field, status in rows(data, "emoji-test.txt"):
        sequence, = points(field)
        if len(sequence) > 1 and status in ("minimally-qualified", "unqualified"):
            emoji.add(sequence)

    nodes = [{}]
    terminal = set()
    for sequence in sorted(emoji):
        node = 0
        for ch in sequence:
            if ch not in nodes[node]:
                nodes[node][ch] = len(nodes)
                nodes.append({})
            node = nodes[node][ch]
        terminal.add(node)
    edges = []
    transitions = []
    for i, children in enumerate(nodes):
        start = len(edges)
        edges.extend(sorted(children.items()))
        transitions.append(f"({start}, {len(edges)}, {str(i in terminal).lower()})")
    table(out, "EMOJI_NODES", "(usize, usize, bool)", transitions)
    table(out, "EMOJI_EDGES", "(u32, usize)", (f"(0x{ord(ch):X}, {node})" for ch, node in edges))
    table(out, "TEXT_PRESENTATION", "u32", (f"0x{cp:X}" for cp in sorted(text_bases)))
    table(out, "FLAG_IDS", "&str", (f'"{flag}"' for flag in flags))


def table(out, name, type_, values):
    out.write(f"\n#[rustfmt::skip]\npub(super) static {name}: &[{type_}] = &[\n")
    for value in values:
        out.write(f"    {value},\n")
    out.write("];\n")


def generate(data, out, inspector_out):
    for output in (out, inspector_out):
        output.write("// Generated by tools/generate_properties.py.\n")
    out.write("\n")
    out.write("use crate::{DecompositionTag, checks::JoiningType};\n\n")
    unicode_data = list(unicode_ranges(data))
    names = [
        (end, fields[7] if name.startswith("<") else name)
        for _, end, name, _, fields in unicode_data
        if not name.startswith("<") or fields[7]
    ]
    scalar_tables(data, out, unicode_data, names)
    inspector_names(inspector_out, unicode_data, names)
    check_tables(data, out, unicode_data)
    repertoire_tables(data, out, unicode_data)
    property_table(out, "GRAPHEME_BREAK", [
        (*span(field), prop) for field, prop, *_ in rows(data, "GraphemeBreakProperty.txt")
    ], ("CR", "LF", "Control", "L", "V", "LV", "LVT", "T", "Extend", "ZWJ",
        "SpacingMark", "Prepend", "Regional_Indicator"))
    property_table(out, "INDIC_CONJUNCT_BREAK", [
        (*span(field), value)
        for field, prop, *values in rows(data, "DerivedCoreProperties.txt")
        if prop == "InCB" for value in values
    ], ("Linker", "Extend", "Consonant"))
    for name, filename, prop in (
        ("EXTENDED_PICTOGRAPHIC", "emoji-data.txt", "Extended_Pictographic"),
        ("NFC_NOT_YES", "DerivedNormalizationProps.txt", "NFC_QC"),
    ):
        property_table(out, name, [
            (*span(field), key) for field, key, *_ in rows(data, filename) if key == prop
        ])
    emoji_tables(data, out)


if __name__ == "__main__":
    data, properties, names = map(Path, sys.argv[1:])
    with (
        properties.open("w", encoding="utf-8", newline="\n") as out,
        names.open("w", encoding="utf-8", newline="\n") as inspector_out,
    ):
        generate(data, out, inspector_out)
