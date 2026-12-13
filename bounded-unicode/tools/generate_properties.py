"""Generate the tables for the pinned Unicode algorithms and properties."""

from array import array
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


def rows(data, filename):
    for line in (data / filename).read_text(encoding="utf-8").splitlines():
        content = line.partition("#")[0].strip()
        if content:
            yield [field.strip() for field in content.split(";")]


def span(field):
    start, _, end = field.partition("..")
    return int(start, 16), int(end or start, 16)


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


def table(out, name, type_, values):
    out.write(f"\n#[rustfmt::skip]\npub(super) static {name}: &[{type_}] = &[\n")
    for value in values:
        out.write(f"    {value},\n")
    out.write("];\n")


def scalar_masks(data, unicode_data):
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
    return masks


def scalar_tables(data, out, unicode_data):
    masks = scalar_masks(data, unicode_data)
    for name, mask in CLASSES.items():
        out.write(f"pub const CLASS_{name.upper()}: u16 = {mask};\n")
    table(out, "SCALAR_CLASSES", "(u32, u32, u16)", (
        f"(0x{start:X}, 0x{end:X}, {mask})" for start, end, mask in contiguous(masks)
    ))


def scripts(data):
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
    return aliases, primary, extensions


def concrete_script_bits(aliases):
    scripts = sorted(set(aliases.values()) - {"Zyyy", "Zinh"})
    assert len(scripts) <= 192
    return {script: 1 << i for i, script in enumerate(scripts)}


def script_words(mask):
    return ", ".join(f"0x{(mask >> shift) & ((1 << 64) - 1):X}" for shift in (0, 64, 128))


def category_and_script_tables(data, out, unicode_data):
    aliases, primary, extensions = scripts(data)
    bits = concrete_script_bits(aliases)
    script_masks = {}
    letters = [None] * LIMIT
    marks = bytearray(LIMIT)
    for start, end, _, category, _ in unicode_data:
        if category.startswith("M"):
            marks[start:end + 1] = b"\1" * (end + 1 - start)
        if not category.startswith("L"):
            continue
        for cp in range(start, end + 1):
            options = extensions.get(cp, frozenset((primary[cp],)))
            if options not in script_masks:
                script_masks[options] = sum(bits.get(script, 0) for script in options)
            # None is a non-letter. The tuple keeps a zero concrete-script set.
            letters[cp] = (script_masks[options],)
    table(out, "MARKS", "(u32, u32, bool)", (
        f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(marks)
    ))
    table(out, "LETTER_SCRIPTS", "(u32, u32, Option<[u64; 3]>)", (
        f"(0x{start:X}, 0x{end:X}, Some([{script_words(mask)}]))"
        for start, end, (mask,) in contiguous(letters)
    ))


def joining_table(data, out):
    joining = {"C": "JoinCausing", "D": "Dual", "L": "Left", "R": "Right", "T": "Transparent"}
    table(out, "JOINING_TYPE", "(u32, u32, JoiningType)", (
        f"(0x{start:X}, 0x{end:X}, JoiningType::{joining[value]})"
        for start, end, value in sorted(
            (*span(field), value) for field, value in rows(data, "DerivedJoiningType.txt")
        )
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
    qualifications = {
        "fully-qualified": "FULLY_QUALIFIED",
        "minimally-qualified": "MINIMALLY_QUALIFIED",
        "unqualified": "UNQUALIFIED",
        "component": "COMPONENT",
    }
    fact_names = ("RGI", "VALID_FLAG_TAG", "VARIATION", *qualifications.values())
    facts = {name: 1 << i for i, name in enumerate(fact_names)}
    for name, mask in facts.items():
        out.write(f"pub(super) const EMOJI_{name}: u8 = {mask};\n")

    sequences = {}

    def add(sequence, fact):
        sequences[sequence] = sequences.get(sequence, 0) | facts[fact]

    flags = sorted(set(annex_c(data)))
    assert len(flags) == 5684
    for flag in flags:
        add("🏴" + "".join(chr(0xE0000 + ord(c)) for c in flag) + "\U000e007f", "VALID_FLAG_TAG")
    for filename in ("emoji-sequences.txt", "emoji-zwj-sequences.txt"):
        for field, *_ in rows(data, filename):
            for sequence in points(field):
                add(sequence, "RGI")
    text_bases = set()
    for field, style, *_ in rows(data, "emoji-variation-sequences.txt"):
        sequence, = points(field)
        if style == "emoji style":
            add(sequence, "VARIATION")
        else:
            assert style == "text style" and sequence[-1] == "\ufe0e"
            text_bases.add(ord(sequence[0]))
    for field, status in rows(data, "emoji-test.txt"):
        sequence, = points(field)
        add(sequence, qualifications[status])

    nodes = [{}]
    terminal = [0]
    continuations = [0]
    for sequence, mask in sorted(sequences.items()):
        node = 0
        for ch in sequence:
            continuations[node] |= mask
            if ch not in nodes[node]:
                nodes[node][ch] = len(nodes)
                nodes.append({})
                terminal.append(0)
                continuations.append(0)
            node = nodes[node][ch]
        terminal[node] = mask
    edges = []
    transitions = []
    for i, children in enumerate(nodes):
        start = len(edges)
        edges.extend(sorted(children.items()))
        transitions.append(f"({start}, {len(edges)}, {terminal[i]}, {continuations[i]})")
    table(out, "EMOJI_NODES", "(usize, usize, u8, u8)", transitions)
    table(out, "EMOJI_EDGES", "(u32, usize)", (f"(0x{ord(ch):X}, {node})" for ch, node in edges))
    table(out, "TEXT_PRESENTATION", "u32", (f"0x{cp:X}" for cp in sorted(text_bases)))
    table(out, "FLAG_IDS", "&str", (f'"{flag}"' for flag in flags))


def generate(data, out):
    out.write("// Generated by bounded-unicode/tools/generate_properties.py.\n\n")
    out.write("use crate::JoiningType;\n\n")
    unicode_data = list(unicode_ranges(data))
    scalar_tables(data, out, unicode_data)
    joining_table(data, out)
    category_and_script_tables(data, out, unicode_data)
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
    data, properties = map(Path, sys.argv[1:])
    with properties.open("w", encoding="utf-8", newline="\n") as out:
        generate(data, out)
