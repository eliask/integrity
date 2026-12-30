"""Generate the tables for the pinned Unicode algorithms and properties."""

from array import array
import hashlib
import json
from pathlib import Path
import re
import sys
import xml.etree.ElementTree as ET


EDITION_DOMAIN = b"text-policy-edition-manifest-v1\0"
MAX_INTEGER = (1 << 53) - 1
JCS_ESCAPES = {
    '"': r'\"',
    "\\": r"\\",
    "\b": r"\b",
    "\t": r"\t",
    "\n": r"\n",
    "\f": r"\f",
    "\r": r"\r",
}
RUST_ESCAPES = {
    '"': r'\"',
    "\\": r"\\",
    "\n": r"\n",
    "\r": r"\r",
    "\t": r"\t",
}


LIMIT = 0x110000
CATEGORIES = ("Cc", "Cf", "Co", "Cn")
PROPERTIES = (
    "Noncharacter_Code_Point", "White_Space", "Bidi_Control", "Join_Control",
    "Variation_Selector", "Default_Ignorable_Code_Point",
)
TAGS = ("Tag_Payload", "Language_Tag", "Cancel_Tag")
CLASSES = {name: 1 << i for i, name in enumerate(CATEGORIES + PROPERTIES + TAGS)}


def edition(data):
    """The edition an input directory defines: its ID, versions, algorithm revisions and the
    counts the generators check its data against, from edition.json."""
    return json.loads((data / "edition.json").read_text(encoding="utf-8"))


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


def table(out, name, type_, values, cfg=None):
    out.write("\n")
    if cfg:
        out.write(f"#[cfg({cfg})]\n")
    out.write(f"#[rustfmt::skip]\npub(super) static {name}: &[{type_}] = &[\n")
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
    return masks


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


def concrete_script_indices(aliases):
    scripts = sorted(set(aliases.values()) - {"Zyyy", "Zinh"})
    assert len(scripts) <= 192
    return {script: i for i, script in enumerate(scripts)}


def script_words(mask):
    return ", ".join(f"0x{(mask >> shift) & ((1 << 64) - 1):X}" for shift in (0, 64, 128))


def chunked_table(out, name, type_, values, per_line, cfg=None):
    out.write("\n")
    if cfg:
        out.write(f"#[cfg({cfg})]\n")
    out.write(f"#[rustfmt::skip]\npub(super) static {name}: &[{type_}] = &[\n")
    values = list(values)
    for idx in range(0, len(values), per_line):
        out.write(f"    {', '.join(values[idx:idx + per_line])},\n")
    out.write("];\n")


def category_and_script_tables(data, out, unicode_data):
    aliases, primary, extensions = scripts(data)
    indices = concrete_script_indices(aliases)
    bits = {script: 1 << index for script, index in indices.items()}
    script_masks = {}
    letters = [None] * LIMIT
    mark_scripts = [None] * LIMIT
    marks = bytearray(LIMIT)
    major_groups = {
        "L": 1,  # Letter
        "M": 2,  # Mark
        "N": 3,  # Number
        "P": 4,  # Punctuation
        "S": 5,  # Symbol
        "Z": 6,  # Separator
    }
    major_categories = bytearray(LIMIT)
    for start, end, _, category, _ in unicode_data:
        group = major_groups.get(category[0], 0)
        if group:
            major_categories[start:end + 1] = bytes([group]) * (end + 1 - start)
        if category.startswith("M"):
            marks[start:end + 1] = b"\1" * (end + 1 - start)
            for cp in range(start, end + 1):
                options = extensions.get(cp, frozenset((primary[cp],)))
                if options not in script_masks:
                    script_masks[options] = sum(bits.get(script, 0) for script in options)
                mark_scripts[cp] = (script_masks[options],)
        if not category.startswith("L"):
            continue
        for cp in range(start, end + 1):
            options = extensions.get(cp, frozenset((primary[cp],)))
            if options not in script_masks:
                script_masks[options] = sum(bits.get(script, 0) for script in options)
            # None is a non-letter. The tuple keeps a zero concrete-script set.
            letters[cp] = (script_masks[options],)
    script_items = list(indices.items())
    script_codes_list = [script for script, _ in script_items]
    assert all(len(s) == 4 and s.isascii() for s in script_codes_list)
    assert script_codes_list == sorted(script_codes_list)
    assert [idx for _, idx in script_items] == list(range(len(script_items)))
    script_codes_bytes = "".join(script_codes_list).encode("ascii")
    out.write("\n#[rustfmt::skip]\n")
    out.write(
        "pub(super) static SCRIPT_CODES: &[u8] = "
        f"{_rust_byte_string_wrapped(script_codes_bytes)};\n"
    )

    # Deduplicate ScriptSet values across both tables and store compact (start, len-1, set_idx)
    # ranges (8 bytes per entry instead of 40).
    unique_sets = []
    set_index = {}

    def intern_ranges(values):
        rows = []
        for start, end, (mask,) in contiguous(values):
            idx = set_index.get(mask)
            if idx is None:
                idx = len(unique_sets)
                set_index[mask] = idx
                unique_sets.append(mask)
            cur = start
            while cur <= end:
                span_len = min(end - cur, 0xFFFF)
                rows.append(f"(0x{cur:X}, {span_len}, {idx})")
                cur += span_len + 1
        return rows

    letter_rows = intern_ranges(letters)
    mark_rows = intern_ranges(mark_scripts)
    assert len(unique_sets) <= 0xFFFF, len(unique_sets)
    table(out, "SCRIPT_SETS", "ScriptSet", (
        f"ScriptSet::from_raw([{script_words(mask)}])" for mask in unique_sets
    ))
    table(out, "LETTER_SCRIPTS", "(u32, u16, u16)", letter_rows)
    table(out, "MARK_SCRIPTS", "(u32, u16, u16)", mark_rows)
    return major_categories, marks


def joining_values(data):
    joining = {"C": 1, "D": 2, "L": 3, "R": 4, "T": 5}
    result = bytearray(LIMIT)
    for field, value in rows(data, "DerivedJoiningType.txt"):
        start, end = span(field)
        result[start:end + 1] = bytes([joining[value]]) * (end + 1 - start)
    return result


def property_values(entries, values=None):
    if values:
        values_by_name = {value: i for i, value in enumerate(values, 1)}
    else:
        values_by_name = {row[2]: 1 for row in entries}
    result = bytearray(LIMIT)
    for start, end, value in entries:
        result[start:end + 1] = bytes([values_by_name[value]]) * (end + 1 - start)
    return result


def grapheme_dfa_and_classes(data, out, gb, ep, incb):
    triples = sorted(set(zip(gb, ep, incb)))
    assert len(triples) <= 32, len(triples)
    assert triples[0] == (0, 0, 0), triples[0]
    triple_to_class = {triple: i for i, triple in enumerate(triples)}
    gclass = bytearray(triple_to_class[t] for t in zip(gb, ep, incb))

    extender_mask = 0
    for i, (cur, _, _) in enumerate(triples):
        if cur in (9, 11):  # Extend | SpacingMark
            extender_mask |= 1 << i
    for cp in range(LIMIT):
        assert ((extender_mask >> gclass[cp]) & 1) == (1 if gb[cp] in (9, 11) else 0)

    other, cr, lf, control, l, v, lv, lvt, t, extend, zwj, spacing, prepend, ri = range(14)
    controls = {cr, lf, control}
    initial = (None, False, False, False, False)

    def transition(st, facts):
        prev, odd, pic_extend, after_zwj, link = st
        cur, pic, indic = facts
        if prev is None:
            new = True
        elif prev == cr and cur == lf:
            new = False
        elif prev in controls or cur in controls:
            new = True
        elif (
            prev == l and cur in (l, v, lv, lvt)
            or prev in (lv, v) and cur in (v, t)
            or prev in (lvt, t) and cur == t
        ):
            new = False
        elif cur in (extend, zwj, spacing) or prev == prepend:
            new = False
        elif link and indic == 3 or after_zwj and pic or prev == cur == ri and odd:
            new = False
        else:
            new = True
        return new, (
            cur,
            cur == ri and not odd,
            bool(pic or cur == extend and pic_extend),
            cur == zwj and pic_extend,
            indic == 1 or indic == 2 and link,
        )

    reachable = [initial]
    for st in reachable:
        for facts in triples:
            nxt = transition(st, facts)[1]
            if nxt not in reachable:
                reachable.append(nxt)
    group = dict.fromkeys(reachable, 0)
    while True:
        labels, refined = {}, {}
        for st in reachable:
            row = tuple((new, group[dst]) for new, dst in (transition(st, f) for f in triples))
            refined[st] = labels.setdefault(row, len(labels))
        if group == refined:
            break
        group = refined
    assert group[initial] == 0
    assert len(labels) <= 128
    dfa = bytes((new << 7) | target for row in labels for new, target in row)
    for st in reachable:
        for i, facts in enumerate(triples):
            new, dst = transition(st, facts)
            assert dfa[group[st] * len(triples) + i] == ((new << 7) | group[dst])

    cases = 0
    for line in (data / "GraphemeBreakTest.txt").read_text(encoding="utf-8").splitlines():
        tokens = line.partition("#")[0].split()
        if not tokens:
            continue
        state = 0
        assert tokens[-1] == "÷"
        for marker, hex_cp in zip(tokens[:-1:2], tokens[1::2], strict=True):
            cp = int(hex_cp, 16)
            packed = dfa[state * len(triples) + gclass[cp]]
            assert ("÷" if packed & 0x80 else "×") == marker, line
            state = packed & 0x7F
        cases += 1
    assert cases == edition(data)["checks"]["grapheme_test_cases"], cases

    out.write(f"\npub(super) const GRAPHEME_CLASSES: usize = {len(triples)};\n")
    out.write(f"pub(super) const GRAPHEME_EXTENDER_MASK: u32 = 0x{extender_mask:X};\n")
    chunked_table(
        out,
        "GRAPHEME_DFA",
        "u8",
        (f"0x{byte:02X}" for byte in dfa),
        len(triples),
    )
    table(
        out,
        "GRAPHEME_INPUT_TRIPLES",
        "(u8, u8, u8)",
        (f"({cur}, {pic}, {indic})" for cur, pic, indic in triples),
        cfg="test",
    )
    return gclass


def normalization_row_fields(data, unicode_data, marks):
    ccc = bytearray(LIMIT)
    decomp = {}
    for start, end, _, _, fields in unicode_data:
        cval = int(fields[0])
        if start != end:
            assert cval == 0, (hex(start), hex(end), cval)
            assert not fields[2] or fields[2].startswith("<"), (hex(start), hex(end), fields[2])
            continue
        if cval:
            ccc[start] = cval
        if fields[2] and not fields[2].startswith("<"):
            decomp[start] = [int(x, 16) for x in fields[2].split()]

    exclusions = set()
    for field, prop, *_ in rows(data, "DerivedNormalizationProps.txt"):
        if prop == "Full_Composition_Exclusion":
            start, end = span(field)
            exclusions.update(range(start, end + 1))

    can_compose_first = bytearray(LIMIT)
    can_compose_second = bytearray(LIMIT)
    for cp, parts in decomp.items():
        if len(parts) == 2 and cp not in exclusions and ccc[parts[0]] == 0:
            can_compose_first[parts[0]] = 1
            can_compose_second[parts[1]] = 1
    # Algorithmic Hangul L+V and LV+T composition.
    for cp in range(0x1100, 0x1113):
        can_compose_first[cp] = 1
    for cp in range(0x1161, 0x1176):
        can_compose_second[cp] = 1
    for cp in range(0xAC00, 0xD7A4, 28):
        can_compose_first[cp] = 1
    for cp in range(0x11A8, 0x11C3):
        can_compose_second[cp] = 1

    # Memoize recursive NFD B/M pattern per code point.
    pat_cache = {}

    def nfd_pat(cp):
        cached = pat_cache.get(cp)
        if cached is not None:
            return cached
        parts = decomp.get(cp)
        if parts is None:
            pat = "M" if marks[cp] else "B"
        else:
            pat = "".join(nfd_pat(p) for p in parts)
        assert "B" not in pat.lstrip("B"), (hex(cp), pat)
        assert pat.count("M") <= 3, (hex(cp), pat)
        pat_cache[cp] = pat
        return pat

    distinct_ccc = sorted(set(ccc))
    assert distinct_ccc[0] == 0 and len(distinct_ccc) <= 64, distinct_ccc
    ccc_map = {val: i for i, val in enumerate(distinct_ccc)}
    ccc_idx = bytearray(ccc_map[val] for val in ccc)

    nfd_resets = bytearray(LIMIT)
    nfd_marks = bytearray(LIMIT)
    has_decomp = bytearray(LIMIT)
    for cp in range(LIMIT):
        if cp in decomp:
            has_decomp[cp] = 1
            pat = nfd_pat(cp)
            nfd_resets[cp] = 1 if pat[0] == "B" else 0
            nfd_marks[cp] = pat.count("M")
        elif marks[cp]:
            nfd_marks[cp] = 1
        else:
            nfd_resets[cp] = 1

    return distinct_ccc, ccc_idx, nfd_resets, nfd_marks, has_decomp, can_compose_first, can_compose_second


def common_props_tables(
    out,
    masks,
    major_cat,
    joining,
    marks,
    gclass,
    nfc_not_yes,
    distinct_ccc,
    ccc_idx,
    nfd_resets,
    nfd_marks,
    has_decomp,
    can_compose_first,
    can_compose_second,
):
    assert max(masks) < (1 << 13)
    assert max(major_cat) < (1 << 3)
    assert max(joining) < (1 << 3)
    assert max(marks) <= 1
    assert max(gclass) < (1 << 5)
    assert max(nfc_not_yes) <= 1
    assert max(ccc_idx) < (1 << 6)
    assert max(nfd_resets) <= 1
    assert max(nfd_marks) < (1 << 2)
    assert max(has_decomp) <= 1
    assert max(can_compose_first) <= 1
    assert max(can_compose_second) <= 1

    basic = array("Q", (
        masks[cp]
        | (major_cat[cp] << 13)
        | (joining[cp] << 16)
        | (marks[cp] << 19)
        | (gclass[cp] << 20)
        | (nfc_not_yes[cp] << 25)
        | (ccc_idx[cp] << 26)
        | (nfd_resets[cp] << 32)
        | (nfd_marks[cp] << 33)
        | (has_decomp[cp] << 35)
        | (can_compose_first[cp] << 36)
        | (can_compose_second[cp] << 37)
        for cp in range(LIMIT)
    ))
    leaf_map = {}
    row_ids = array("B", (leaf_map.setdefault(v, len(leaf_map)) for v in basic))
    leaf_values = list(leaf_map)
    assert len(leaf_values) <= 256, len(leaf_values)

    page_size = 16
    group_size = 32
    page_map = {}
    leaf_pages = bytearray()
    page_ids = array("H")
    for i in range(0, LIMIT, page_size):
        block = bytes(row_ids[i:i + page_size])
        page_id = page_map.get(block)
        if page_id is None:
            page_id = len(page_map)
            page_map[block] = page_id
            leaf_pages.extend(block)
        page_ids.append(page_id)
    assert len(page_map) <= 65536

    group_map = {}
    mid_groups = array("H")
    top = bytearray()
    for i in range(0, len(page_ids), group_size):
        slice_ids = page_ids[i:i + group_size]
        block = slice_ids.tobytes()
        group_id = group_map.get(block)
        if group_id is None:
            group_id = len(group_map)
            group_map[block] = group_id
            mid_groups.extend(slice_ids)
        top.append(group_id)
    assert len(group_map) <= 256

    for cp in range(LIMIT):
        g = top[cp >> 9]
        p = mid_groups[(g << 5) | ((cp >> 4) & 31)]
        r = leaf_pages[(p << 4) | (cp & 15)]
        assert leaf_values[r] == basic[cp]

    chunked_table(out, "CCC_VALUES", "u8", (f"{v}" for v in distinct_ccc), 16)
    chunked_table(out, "COMMON_PROPS_TOP", "u8", (f"{v}" for v in top), 16)
    chunked_table(out, "COMMON_PROPS_MID", "u16", (f"{v}" for v in mid_groups), 12)
    chunked_table(out, "COMMON_PROPS_PAGES", "u8", (f"{v}" for v in leaf_pages), 16)
    chunked_table(out, "COMMON_PROPS_LEAF", "u64", (f"0x{v:010X}" for v in leaf_values), 4)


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


IVD_FIRST_SELECTOR = 0xE0100


def pack_variation_selector(vs):
    if 0x180B <= vs <= 0x180F:
        return vs - 0x180B
    if 0xFE00 <= vs <= 0xFE0F:
        return 5 + (vs - 0xFE00)
    if 0xE0100 <= vs <= 0xE01EF:
        return 21 + (vs - 0xE0100)
    raise ValueError(f"unsupported variation selector U+{vs:04X}")


def _encode_uleb128(value, out):
    while value >= 0x80:
        out.append((value & 0x7F) | 0x80)
        value >>= 7
    out.append(value)


def _rust_bytes_hex(out, name, data, per_line=16, cfg=None):
    chunked_table(out, name, "u8", (f"0x{b:02X}" for b in data), per_line, cfg=cfg)


def variation_tables(data, out):
    # StandardizedVariants stays a flat u32 slice (~5.7 KB).
    packed = set()
    for field, *_ in rows(data, "StandardizedVariants.txt"):
        parts = [int(cp, 16) for cp in field.split()]
        assert len(parts) == 2, ("StandardizedVariants.txt", field)
        base, vs = parts
        assert 0 <= base <= 0x10FFFF, ("StandardizedVariants.txt", field)
        packed.add((base << 9) | pack_variation_selector(vs))
    ordered = sorted(packed)
    out.write("\n#[rustfmt::skip]\npub(super) static STANDARDIZED_VARIANTS: &[u32] = &[\n")
    for idx in range(0, len(ordered), 8):
        chunk = ", ".join(f"0x{value:08X}" for value in ordered[idx:idx + 8])
        out.write(f"    {chunk},\n")
    out.write("];\n")

    # IVD_Sequences: about 40k sequences on 15k bases, which share a few selector sets. Each base
    # is one byte, its gap from the previous base (1 to 7, or 0 when a ULEB128 gap follows) above
    # its selector set's index, in blocks of 128 bases that start from IVD_BLOCK_FIRST.
    ivd_by_base = {}
    for field, *_ in rows(data, "IVD_Sequences.txt"):
        parts = [int(cp, 16) for cp in field.split()]
        assert len(parts) == 2, ("IVD_Sequences.txt", field)
        base, vs = parts
        assert 0 <= base <= 0x10FFFF, ("IVD_Sequences.txt", field)
        assert IVD_FIRST_SELECTOR <= vs < IVD_FIRST_SELECTOR + 32, ("IVD_Sequences.txt", field)
        ivd_by_base[base] = ivd_by_base.get(base, 0) | 1 << (vs - IVD_FIRST_SELECTOR)
    ivd_sets = sorted(set(ivd_by_base.values()))
    assert len(ivd_sets) <= 32, len(ivd_sets)
    set_index = {mask: i for i, mask in enumerate(ivd_sets)}
    ivd_bases = sorted(ivd_by_base)
    block_size = 128
    ivd_first = []
    ivd_offsets = [0]
    ivd_stream = bytearray()
    for start in range(0, len(ivd_bases), block_size):
        block = ivd_bases[start:start + block_size]
        ivd_first.append(block[0])
        prev = block[0]
        for base in block:
            gap = base - prev
            code = gap if 1 <= gap <= 7 else 0
            ivd_stream.append(code << 5 | set_index[ivd_by_base[base]])
            if gap and not code:
                _encode_uleb128(gap, ivd_stream)
            prev = base
        ivd_offsets.append(len(ivd_stream))
    assert len(ivd_stream) <= 0xFFFF, len(ivd_stream)
    assert _decode_ivd(ivd_first, ivd_offsets, ivd_stream, ivd_sets) == ivd_by_base
    chunked_table(out, "IVD_SELECTOR_SETS", "u32", (f"0x{v:08X}" for v in ivd_sets), 8, cfg='feature = "ivd"')
    chunked_table(out, "IVD_BLOCK_FIRST", "u32", (f"0x{v:05X}" for v in ivd_first), 8, cfg='feature = "ivd"')
    chunked_table(out, "IVD_BLOCK_OFFSETS", "u16", (f"{v}" for v in ivd_offsets), 16, cfg='feature = "ivd"')
    _rust_bytes_hex(out, "IVD_STREAM", ivd_stream, 16, cfg='feature = "ivd"')


def _decode_ivd(firsts, offsets, stream, sets):
    """Read the IVD tables back as {base: selector mask}, the way the Rust lookup reads them."""
    decoded = {}
    for block, base in enumerate(firsts):
        pos, end = offsets[block], offsets[block + 1]
        head = True
        while pos < end:
            byte = stream[pos]
            pos += 1
            if not head:
                gap = byte >> 5
                if not gap:
                    shift = 0
                    while True:
                        b = stream[pos]
                        pos += 1
                        gap |= (b & 0x7F) << shift
                        shift += 7
                        if not b & 0x80:
                            break
                base += gap
            head = False
            decoded[base] = sets[byte & 0x1F]
    return decoded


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
    assert len(flags) == edition(data)["checks"]["flag_tag_ids"], len(flags)
    for flag in flags:
        add("🏴" + "".join(chr(0xE0000 + ord(c)) for c in flag) + "\U000e007f", "VALID_FLAG_TAG")
    for field, *_ in rows(data, "emoji-sequences.txt"):
        for sequence in points(field):
            add(sequence, "RGI")
    for field, *_ in rows(data, "emoji-zwj-sequences.txt"):
        for sequence in points(field):
            add(sequence, "RGI")
    rgi_flags = sorted(
        "".join(chr(ord(ch) - 0xE0000) for ch in sequence[1:-1])
        for sequence, mask in sequences.items()
        if (mask & facts["RGI"])
        and len(sequence) >= 3
        and sequence[0] == "🏴"
        and sequence[-1] == "\U000e007f"
        and all(0xE0020 <= ord(ch) <= 0xE007E for ch in sequence[1:-1])
    )
    assert rgi_flags and set(rgi_flags).issubset(flags), rgi_flags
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
    raw_edges = []
    raw_nodes = []
    for i, children in enumerate(nodes):
        start = len(raw_edges)
        raw_edges.extend((ord(ch), child) for ch, child in sorted(children.items()))
        raw_nodes.append((start, len(raw_edges), terminal[i], continuations[i]))

    classes = {}
    keys = []
    state = [None] * len(raw_nodes)
    for i in reversed(range(len(raw_nodes))):
        lo, hi, node_facts, continuation = raw_nodes[i]
        out_edges = raw_edges[lo:hi]
        assert 0 <= lo <= hi <= len(raw_edges)
        assert all(0 <= cp < LIMIT and i < child < len(raw_nodes) for cp, child in out_edges)
        assert all(a[0] < b[0] for a, b in zip(out_edges, out_edges[1:]))
        assert 0 <= node_facts < 256 and 0 <= continuation < 256
        key = node_facts, continuation, tuple((cp, state[child]) for cp, child in out_edges)
        if key not in classes:
            classes[key] = len(keys)
            keys.append(key)
        state[i] = classes[key]

    num_states = len(keys)
    assert num_states <= 2048
    assert state[0] == num_states - 1
    remap = [num_states - 1 - s for s in range(num_states)]
    state = [remap[s] for s in state]
    assert state[0] == 0

    records = []
    arcs = []
    for node_facts, continuation, out_edges in reversed(keys):
        records.append((len(arcs), node_facts, continuation))
        for cp, old_target in out_edges:
            target = remap[old_target]
            assert 0 <= cp < LIMIT and 0 <= target < num_states
            arcs.append((cp << 11) | target)
    assert len(arcs) <= 0xFFFF
    records.append((len(arcs), 0, 0))

    # A cursor tells prefixes apart by a hash of the scalars it stepped on, prefix * multiplier +
    # scalar in u32 arithmetic, which must differ for every prefix of every sequence: the first
    # odd multiplier from the golden ratio up for which no two trie nodes collide.
    visited = set()
    valid_flags = []
    flag_bit = facts["VALID_FLAG_TAG"]
    prefixes = []

    def verify(i, j, prefix):
        assert i == len(visited) and i not in visited and j == state[i]
        visited.add(i)
        prefixes.append(prefix)
        lo, hi, node_facts, continuation = raw_nodes[i]
        offset, f, c = records[j]
        end = records[j + 1][0]
        assert (f, c, end - offset) == (node_facts, continuation, hi - lo)
        if f & flag_bit:
            assert prefix[0] == 0x1F3F4 and prefix[-1] == 0xE007F
            valid_flags.append("".join(chr(cp - 0xE0000) for cp in prefix[1:-1]))
        for k in range(offset, end):
            packed = arcs[k]
            cp, target = packed >> 11, packed & 2047
            edge_cp, child = raw_edges[lo + k - offset]
            assert cp == edge_cp
            verify(child, target, prefix + (cp,))

    verify(0, 0, ())
    assert len(visited) == len(raw_nodes)
    assert sorted(valid_flags) == flags

    multiplier = 0x9E3779B1
    while True:
        hashes = set()
        for prefix in prefixes:
            h = 0
            for cp in prefix:
                h = (h * multiplier + cp) & 0xFFFFFFFF
            hashes.add(h)
        if len(hashes) == len(prefixes):
            break
        multiplier += 2
    out.write(f'\n#[cfg(feature = "emoji")]\npub(super) const EMOJI_PREFIX_MULTIPLIER: u32 = 0x{multiplier:08X};\n')

    chunked_table(
        out,
        "EMOJI_RECORDS",
        "(u16, u8, u8)",
        (f"({offset}, {f}, {c})" for offset, f, c in records),
        4,
        cfg='feature = "emoji"',
    )
    chunked_table(
        out,
        "EMOJI_ARCS",
        "u32",
        (f"0x{arc:08X}" for arc in arcs),
        8,
        cfg='feature = "emoji"',
    )
    table(
        out,
        "TEXT_PRESENTATION",
        "u32",
        (f"0x{cp:X}" for cp in sorted(text_bases)),
        cfg='feature = "emoji"',
    )
    flag_bytes = bytearray()
    flag_offsets = [0]
    for flag in flags:
        raw = flag.encode("ascii")
        assert all(0x20 <= b <= 0x7E for b in raw), flag
        flag_bytes.extend(raw)
        flag_offsets.append(len(flag_bytes))
    assert len(flag_bytes) <= 0xFFFF, len(flag_bytes)
    out.write('\n#[cfg(not(feature = "emoji"))]\n#[rustfmt::skip]\n')
    out.write(
        "pub(super) static FLAG_IDS_BYTES: &[u8] = "
        f"{_rust_byte_string_wrapped(bytes(flag_bytes))};\n"
    )
    chunked_table(
        out,
        "FLAG_IDS_OFFSETS",
        "u16",
        (f"{off}" for off in flag_offsets),
        16,
        cfg='not(feature = "emoji")',
    )
    rgi_flag_bytes = bytearray()
    rgi_flag_offsets = [0]
    for flag in rgi_flags:
        raw = flag.encode("ascii")
        assert all(0x20 <= b <= 0x7E for b in raw), flag
        rgi_flag_bytes.extend(raw)
        rgi_flag_offsets.append(len(rgi_flag_bytes))
    assert len(rgi_flag_bytes) <= 0xFFFF, len(rgi_flag_bytes)
    out.write('\n#[cfg(not(feature = "emoji"))]\n#[rustfmt::skip]\n')
    out.write(
        "pub(super) static RGI_FLAG_IDS_BYTES: &[u8] = "
        f"{_rust_byte_string_wrapped(bytes(rgi_flag_bytes))};\n"
    )
    chunked_table(
        out,
        "RGI_FLAG_IDS_OFFSETS",
        "u16",
        (f"{off}" for off in rgi_flag_offsets),
        16,
        cfg='not(feature = "emoji")',
    )


def jcs_quote(value):
    parts = ['"']
    for scalar in value:
        code = ord(scalar)
        if 0xD800 <= code <= 0xDFFF:
            raise ValueError("JCS strings must contain Unicode scalar values")
        if scalar in JCS_ESCAPES:
            parts.append(JCS_ESCAPES[scalar])
        elif code < 0x20:
            parts.append(f"\\u{code:04x}")
        else:
            parts.append(scalar)
    parts.append('"')
    return "".join(parts)


def jcs(value):
    """Return canonical JSON text for the integer-only schema-1 subset."""
    if value is None:
        return "null"
    if type(value) is bool:
        return "true" if value else "false"
    if type(value) is int:
        if not 0 <= value <= MAX_INTEGER:
            raise ValueError("integer outside schema-1 range")
        return str(value)
    if type(value) is str:
        return jcs_quote(value)
    if type(value) is list:
        return "[" + ",".join(jcs(item) for item in value) + "]"
    if type(value) is dict:
        if any(type(key) is not str for key in value):
            raise TypeError("JSON object keys must be strings")
        keys = sorted(value, key=lambda key: key.encode("utf-16-be"))
        members = [jcs_quote(key) + ":" + jcs(value[key]) for key in keys]
        return "{" + ",".join(members) + "}"
    raise TypeError(f"unsupported JSON value type: {type(value).__name__}")


def rust_string_literal(value):
    parts = ['"']
    for scalar in value:
        code = ord(scalar)
        if scalar in RUST_ESCAPES:
            parts.append(RUST_ESCAPES[scalar])
        elif code < 0x20 or code >= 0x7F:
            parts.append(f"\\u{{{code:x}}}")
        else:
            parts.append(scalar)
    parts.append('"')
    return "".join(parts)


def edition_manifest(data):
    files = {}
    for line in (data / "SHA256SUMS").read_text(encoding="ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9_-]+\.[A-Za-z0-9]+)", line)
        if match is None:
            raise ValueError(f"invalid SHA256SUMS entry: {line!r}")
        digest, name = match.groups()
        if name in files:
            raise ValueError(f"duplicate edition file: {name}")
        if hashlib.sha256((data / name).read_bytes()).hexdigest() != digest:
            raise ValueError(f"checksum mismatch: {name}")
        files[name] = digest
    defined = edition(data)
    expected = defined["checks"]["pinned_files"]
    if len(files) != expected:
        raise ValueError(f"expected {expected} pinned files in SHA256SUMS, got {len(files)}")
    manifest = {
        "manifest_schema": 1,
        "id": defined["id"],
        "unicode": defined["unicode"],
        "emoji": defined["emoji"],
        "cldr": defined["cldr"],
        "algorithms": defined["algorithms"],
        "files": files,
    }
    canonical = jcs(manifest)
    digest = hashlib.sha256(EDITION_DOMAIN + canonical.encode("utf-8")).hexdigest()
    return defined["id"], digest, canonical


def generate(data, out):
    out.write("// Generated by bounded-unicode/tools/generate_properties.py.\n")
    out.write("use crate::ScriptSet;\n\n")
    edition_id, edition_digest, edition_manifest_json = edition_manifest(data)
    out.write(f"pub const EDITION_ID: &str = {rust_string_literal(edition_id)};\n")
    out.write(f"pub const EDITION_DIGEST: &str = {rust_string_literal(edition_digest)};\n")
    out.write("#[rustfmt::skip]\n")
    out.write(f"pub const EDITION_MANIFEST_JSON: &str = {rust_string_literal(edition_manifest_json)};\n")
    defined = edition(data)
    for name, key in (("UNICODE_VERSION", "unicode"), ("EMOJI_VERSION", "emoji"), ("CLDR_VERSION", "cldr")):
        out.write(f"pub(super) const {name}: &str = {rust_string_literal(defined[key])};\n")
    out.write("\n")
    unicode_data = list(unicode_ranges(data))
    masks = scalar_tables(data, out, unicode_data)
    joining = joining_values(data)
    major_categories, marks = category_and_script_tables(data, out, unicode_data)
    grapheme_break = property_values([
        (*span(field), prop) for field, prop, *_ in rows(data, "GraphemeBreakProperty.txt")
    ], ("CR", "LF", "Control", "L", "V", "LV", "LVT", "T", "Extend", "ZWJ",
        "SpacingMark", "Prepend", "Regional_Indicator"))
    indic_conjunct_break = property_values([
        (*span(field), value)
        for field, prop, *values in rows(data, "DerivedCoreProperties.txt")
        if prop == "InCB" for value in values
    ], ("Linker", "Extend", "Consonant"))
    extended_pictographic = property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "emoji-data.txt")
        if key == "Extended_Pictographic"
    ])
    nfc_not_yes = property_values([
        (*span(field), key)
        for field, key, *_ in rows(data, "DerivedNormalizationProps.txt")
        if key == "NFC_QC"
    ])
    gclass = grapheme_dfa_and_classes(
        data, out, grapheme_break, extended_pictographic, indic_conjunct_break
    )
    norm_fields = normalization_row_fields(data, unicode_data, marks)
    common_props_tables(
        out, masks, major_categories, joining, marks, gclass, nfc_not_yes, *norm_fields
    )
    variation_tables(data, out)
    emoji_tables(data, out)


# A name is decoded from the start of its block, so the block size trades table size for lookup
# cost: blocks of 64 names take 16 KB more than blocks of 256, and a lookup decodes a quarter of
# the bytes.
NAME_GROUP_SIZE = 64
# The most names and front-coded bytes a block may have: the decoder's buffers in
# bounded-unicode/src/names.rs (NAME_MAX_GROUP, NAME_MAX_BLOCK_BYTES).
NAME_MAX_GROUP = 64
NAME_MAX_BLOCK_BYTES = 3072
NAME_MAX_DIST = 2048
NAME_MIN_MATCH = 3
NAME_MAX_MATCH = 34
NAME_LIT_BYTES = sorted(b" ()-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ")
NAME_LCP_COUNT = 12
NAME_EOB_SYM = NAME_LCP_COUNT
NAME_LIT_BASE = NAME_EOB_SYM + 1
NAME_MATCH_BASE = NAME_LIT_BASE + len(NAME_LIT_BYTES)


def _length_limited_huff(freq, max_bits=15):
    import heapq

    items = sorted((c, s) for s, c in freq.items() if c > 0)
    if not items:
        return {}
    if len(items) == 1:
        return {items[0][1]: 1}
    heap = [[c, i, [s]] for i, (c, s) in enumerate(items)]
    heapq.heapify(heap)
    lens = dict.fromkeys((s for _, s in items), 0)
    uid = len(heap)
    while len(heap) > 1:
        a = heapq.heappop(heap)
        b = heapq.heappop(heap)
        for s in a[2]:
            lens[s] += 1
        for s in b[2]:
            lens[s] += 1
        heapq.heappush(heap, [a[0] + b[0], uid, a[2] + b[2]])
        uid += 1
    if max(lens.values()) > max_bits:
        ordered = sorted(lens.keys(), key=lambda s: (lens[s], -freq[s], s))
        clamped = {s: min(lens[s], max_bits) for s in ordered}
        kraft = sum(1 << (max_bits - l) for l in clamped.values())
        limit = 1 << max_bits
        while kraft > limit:
            for s in reversed(ordered):
                if clamped[s] < max_bits:
                    kraft -= 1 << (max_bits - clamped[s] - 1)
                    clamped[s] += 1
                    break
        lens = clamped
    return lens


def _canonical_codes(lens):
    max_b = max(lens.values())
    counts = [0] * (max_b + 1)
    by_len = sorted(lens.items(), key=lambda kv: (kv[1], kv[0]))
    symbols = [s for s, _ in by_len]
    for _, l in by_len:
        counts[l] += 1
    codes = {}
    code = 0
    prev_l = 0
    for s, l in by_len:
        code <<= l - prev_l
        codes[s] = (code, l)
        code += 1
        prev_l = l
    return counts[1:], symbols, codes


def _dist_bucket(dist):
    d = dist - 1
    if d < 4:
        return d, 0, 0
    nb = d.bit_length() - 1
    eb = nb - 1
    bkt = nb * 2 + ((d >> eb) & 1)
    return bkt, eb, d & ((1 << eb) - 1)


def _decode_huff_py(reader, counts, symbols):
    code = 0
    first = 0
    index = 0
    for len_idx, count in enumerate(counts):
        bit = reader()
        code = (code << 1) | bit
        if code < first + count:
            return symbols[index + (code - first)]
        index += count
        first = (first + count) << 1
    raise ValueError("invalid canonical Huffman code")


def _algo_hex_ranges(named_map, prefix):
    cps = sorted(cp for cp, val in named_map.items() if val == f"{prefix}{cp:04X}")
    runs = []
    start = prev = cps[0]
    for cp in cps[1:]:
        if cp == prev + 1:
            prev = cp
        else:
            runs.append((start, prev, prefix))
            start = prev = cp
    runs.append((start, prev, prefix))
    return runs


def _rust_byte_string_wrapped(data: bytes, width: int = 100) -> str:
    text = data.decode("ascii")
    chunks = []
    i = 0
    while i < len(text):
        end = min(i + width, len(text))
        # Rust's `\<newline>` continuation strips leading ASCII whitespace on the next line.
        while end < len(text) and text[end] == " ":
            end += 1
        chunks.append(text[i:end])
        i = end
    if not chunks:
        return 'b""'
    if len(chunks) == 1:
        return f'b"{chunks[0]}"'
    return 'b"' + "\\\n".join(chunks) + '"'


def generate_names(data, out):
    from collections import Counter

    out.write("// Generated by bounded-unicode/tools/generate_properties.py.\n")
    unicode_data = list(unicode_ranges(data))

    name_prefixes = []
    for start, end, name, _, _ in unicode_data:
        if name.startswith("<CJK Ideograph"):
            name_prefixes.append((start, end, "CJK UNIFIED IDEOGRAPH-"))
        elif name.startswith("<Tangut Ideograph"):
            name_prefixes.append((start, end, "TANGUT IDEOGRAPH-"))
        elif name == "<Jurchen Character, Last>":
            name_prefixes.append((start, end, "JURCHEN CHARACTER-"))
        elif name == "<Seal Character, Last>":
            name_prefixes.append((start, end, "SMALL SEAL CHARACTER-"))
    table(
        out,
        "SCALAR_NAME_PREFIXES",
        "(u32, u32, &str)",
        (f'(0x{start:X}, 0x{end:X}, "{prefix}")' for start, end, prefix in name_prefixes),
    )

    all_names = [
        (end, fields[7] if name.startswith("<") else name)
        for _, end, name, _, fields in unicode_data
        if not name.startswith("<") or fields[7]
    ]
    named_map = dict(all_names)
    assert len(named_map) == len(all_names)

    algo_hex_ranges = []
    for prefix in (
        "CJK COMPATIBILITY IDEOGRAPH-",
        "EGYPTIAN HIEROGLYPH-",
        "KHITAN SMALL SCRIPT CHARACTER-",
        "NUSHU CHARACTER-",
    ):
        algo_hex_ranges.extend(_algo_hex_ranges(named_map, prefix))
    algo_hex_ranges.sort()

    tangut_comp_ranges = [
        (0x18800, 0x18AFF, 1),
        (0x18D80, 0x18DF2, 769),
    ]
    for start, end, base in tangut_comp_ranges:
        for cp in range(start, end + 1):
            assert named_map.get(cp) == f"TANGUT COMPONENT-{base + (cp - start):03d}", hex(cp)

    algo_cps = set()
    for start, end, prefix in algo_hex_ranges:
        for cp in range(start, end + 1):
            assert named_map.get(cp) == f"{prefix}{cp:04X}", hex(cp)
            algo_cps.add(cp)
    for start, end, _ in tangut_comp_ranges:
        algo_cps.update(range(start, end + 1))

    rem = [(cp, name) for cp, name in all_names if cp not in algo_cps]
    runs = []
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

    assert len(NAME_LIT_BYTES) == 40
    lit_set = set(NAME_LIT_BYTES)
    c2sym = {b: NAME_LIT_BASE + i for i, b in enumerate(NAME_LIT_BYTES)}

    # Pass 1: build word-LCP raw byte stream per block.
    assert NAME_GROUP_SIZE <= NAME_MAX_GROUP
    blocks_raw = []
    for i in range(0, len(rem), NAME_GROUP_SIZE):
        blk = bytearray()
        prev_w = []
        for j, (_, name) in enumerate(rem[i:i + NAME_GROUP_SIZE]):
            words = name.split(" ")
            assert len(words) <= 16
            assert len(name) <= 128
            lcp = 0
            while lcp < len(prev_w) and lcp < len(words) and prev_w[lcp] == words[lcp]:
                lcp += 1
            assert lcp < NAME_LCP_COUNT
            if j > 0:
                blk.append(lcp)
            tail = " ".join(words[lcp:]).encode("ascii")
            assert all(b in lit_set for b in tail), name
            blk.extend(tail)
            prev_w = words
        assert len(blk) <= NAME_MAX_BLOCK_BYTES, len(blk)
        blocks_raw.append(bytes(blk))

    # Pass 2: greedy LZ77 inside each block (window=NAME_MAX_DIST, len=3..=34).
    blk_tokens = []
    sym_freq = Counter()
    dist_freq = Counter()
    for blk in blocks_raw:
        toks = []
        pos = 0
        ht = {}
        while pos < len(blk):
            best_len = 0
            best_dist = 0
            if pos + NAME_MIN_MATCH <= len(blk):
                key = blk[pos:pos + NAME_MIN_MATCH]
                cands = ht.get(key)
                if cands:
                    for prev_pos in reversed(cands[-8:]):
                        dist = pos - prev_pos
                        if dist > NAME_MAX_DIST:
                            break
                        l = NAME_MIN_MATCH
                        ml = min(NAME_MAX_MATCH, len(blk) - pos)
                        while l < ml and blk[prev_pos + l] == blk[pos + l]:
                            l += 1
                        if l > best_len:
                            best_len = l
                            best_dist = dist
                ht.setdefault(key, []).append(pos)
            if best_len >= NAME_MIN_MATCH:
                sym = NAME_MATCH_BASE + (best_len - NAME_MIN_MATCH)
                bkt, eb, ex = _dist_bucket(best_dist)
                toks.append((sym, bkt, eb, ex))
                sym_freq[sym] += 1
                dist_freq[bkt] += 1
                for k in range(1, best_len):
                    if pos + k + NAME_MIN_MATCH <= len(blk):
                        ht.setdefault(
                            blk[pos + k:pos + k + NAME_MIN_MATCH], []
                        ).append(pos + k)
                pos += best_len
            else:
                b = blk[pos]
                sym = b if b < NAME_LCP_COUNT else c2sym[b]
                toks.append((sym, None, 0, 0))
                sym_freq[sym] += 1
                pos += 1
        toks.append((NAME_EOB_SYM, None, 0, 0))
        sym_freq[NAME_EOB_SYM] += 1
        blk_tokens.append(toks)

    slens = _length_limited_huff(sym_freq, 15)
    dlens = _length_limited_huff(dist_freq, 15)
    scounts, ssyms, scodes = _canonical_codes(slens)
    dcounts, dsyms, dcodes = _canonical_codes(dlens)
    assert max(ssyms) < 256 and max(dsyms) < 22

    # Pass 3: MSB-first canonical Huffman bitstream.
    stream = bytearray()
    block_offsets = [0]
    for toks in blk_tokens:
        buf = 0
        nbits = 0
        for sym, bkt, eb, ex in toks:
            c, l = scodes[sym]
            buf = (buf << l) | c
            nbits += l
            if bkt is not None:
                dc, dl = dcodes[bkt]
                buf = (buf << dl) | dc
                nbits += dl
                if eb:
                    buf = (buf << eb) | ex
                    nbits += eb
            while nbits >= 8:
                nbits -= 8
                stream.append((buf >> nbits) & 0xFF)
                buf &= (1 << nbits) - 1
        if nbits > 0:
            stream.append((buf << (8 - nbits)) & 0xFF)
        block_offsets.append(len(stream))

    # Verify round-trip decoding of every remaining name before emitting Rust tables.
    for bidx, expected_raw in enumerate(blocks_raw):
        data_blk = stream[block_offsets[bidx]:block_offsets[bidx + 1]]
        state = [0, 0]

        def next_bit():
            bi, bt = state
            val = (data_blk[bi] >> (7 - bt)) & 1
            bt += 1
            if bt == 8:
                bi += 1
                bt = 0
            state[0], state[1] = bi, bt
            return val

        def next_bits(n):
            val = 0
            for _ in range(n):
                val = (val << 1) | next_bit()
            return val

        ring = bytearray(NAME_MAX_DIST)
        rpos = 0
        out_raw = bytearray()
        while True:
            sym = _decode_huff_py(next_bit, scounts, ssyms)
            if sym == NAME_EOB_SYM:
                break
            if sym < NAME_LCP_COUNT:
                out_raw.append(sym)
                ring[rpos & (NAME_MAX_DIST - 1)] = sym
                rpos += 1
            elif sym < NAME_MATCH_BASE:
                ch = NAME_LIT_BYTES[sym - NAME_LIT_BASE]
                out_raw.append(ch)
                ring[rpos & (NAME_MAX_DIST - 1)] = ch
                rpos += 1
            else:
                mlen = NAME_MIN_MATCH + (sym - NAME_MATCH_BASE)
                bkt = _decode_huff_py(next_bit, dcounts, dsyms)
                if bkt < 4:
                    dist = bkt + 1
                else:
                    eb = (bkt // 2) - 1
                    base = ((2 + (bkt & 1)) << eb) + 1
                    dist = base + next_bits(eb)
                for _ in range(mlen):
                    ch = ring[(rpos - dist) & (NAME_MAX_DIST - 1)]
                    out_raw.append(ch)
                    ring[rpos & (NAME_MAX_DIST - 1)] = ch
                    rpos += 1
        assert bytes(out_raw) == expected_raw, f"block {bidx} mismatch"

    cfg = 'feature = "scalar-names"'
    table(
        out,
        "ALGO_HEX_PREFIXES",
        "(u32, u32, &str)",
        (f'(0x{start:X}, 0x{end:X}, "{prefix}")' for start, end, prefix in algo_hex_ranges),
        cfg=cfg,
    )
    table(
        out,
        "TANGUT_COMPONENT_RANGES",
        "(u32, u32, u32)",
        (f"(0x{start:X}, 0x{end:X}, {base})" for start, end, base in tangut_comp_ranges),
        cfg=cfg,
    )
    out.write(f"\n#[cfg({cfg})]\npub(crate) const NAME_GROUP_SIZE: usize = {NAME_GROUP_SIZE};\n")
    chunked_table(out, "NAME_SYM_COUNTS", "u8", (f"{v}" for v in scounts), 16, cfg=cfg)
    chunked_table(out, "NAME_SYM_SYMBOLS", "u8", (f"{v}" for v in ssyms), 16, cfg=cfg)
    chunked_table(out, "NAME_DIST_COUNTS", "u8", (f"{v}" for v in dcounts), 16, cfg=cfg)
    chunked_table(out, "NAME_DIST_SYMBOLS", "u8", (f"{v}" for v in dsyms), 16, cfg=cfg)
    chunked_table(out, "NAME_BLOCK_OFFSETS", "u32", (f"{v}" for v in block_offsets), 12, cfg=cfg)
    table(
        out,
        "NAME_RUNS",
        "(u32, u16, u16)",
        (f"(0x{start:X}, {span_len}, {base})" for start, span_len, base in runs),
        cfg=cfg,
    )
    chunked_table(out, "NAME_STREAM", "u8", (f"0x{b:02X}" for b in stream), 16, cfg=cfg)


GENERAL_CATEGORIES = (
    ("Lu", "Uppercase_Letter"),
    ("Ll", "Lowercase_Letter"),
    ("Lt", "Titlecase_Letter"),
    ("Lm", "Modifier_Letter"),
    ("Lo", "Other_Letter"),
    ("Mn", "Nonspacing_Mark"),
    ("Mc", "Spacing_Mark"),
    ("Me", "Enclosing_Mark"),
    ("Nd", "Decimal_Number"),
    ("Nl", "Letter_Number"),
    ("No", "Other_Number"),
    ("Pc", "Connector_Punctuation"),
    ("Pd", "Dash_Punctuation"),
    ("Ps", "Open_Punctuation"),
    ("Pe", "Close_Punctuation"),
    ("Pi", "Initial_Punctuation"),
    ("Pf", "Final_Punctuation"),
    ("Po", "Other_Punctuation"),
    ("Sm", "Math_Symbol"),
    ("Sc", "Currency_Symbol"),
    ("Sk", "Modifier_Symbol"),
    ("So", "Other_Symbol"),
    ("Zs", "Space_Separator"),
    ("Zl", "Line_Separator"),
    ("Zp", "Paragraph_Separator"),
    ("Cc", "Control"),
    ("Cf", "Format"),
    ("Cs", "Surrogate"),
    ("Co", "Private_Use"),
    ("Cn", "Unassigned"),
)


def generate_anatomy(data, out):
    gc_aliases = {
        fields[1]: fields[2]
        for fields in rows(data, "PropertyValueAliases.txt")
        if fields[0] == "gc" and len(fields[1]) == 2 and fields[1] != "LC"
    }
    assert gc_aliases == dict(GENERAL_CATEGORIES), "General_Category aliases mismatch"
    gc_to_id = {short: i for i, (short, _) in enumerate(GENERAL_CATEGORIES)}
    assert len(gc_to_id) == 30

    gc_arr = bytearray([gc_to_id["Cn"]] * LIMIT)
    for start, end, _, category, _ in unicode_ranges(data):
        cat_id = gc_to_id[category]
        gc_arr[start:end + 1] = bytes([cat_id]) * (end + 1 - start)

    sc_pairs = sorted(
        (fields[1], fields[2])
        for fields in rows(data, "PropertyValueAliases.txt")
        if fields[0] == "sc"
    )
    assert len(sc_pairs) < (1 << 9)
    for short, long_name in sc_pairs:
        assert len(short) == 4 and short.isascii(), short
        assert long_name.isascii(), long_name
    sc_short_to_id = {short: i for i, (short, _) in enumerate(sc_pairs)}
    sc_long_to_id = {long_name: i for i, (_, long_name) in enumerate(sc_pairs)}

    sc_arr = array("H", [sc_short_to_id["Zzzz"]] * LIMIT)
    for field, name in rows(data, "Scripts.txt"):
        start, end = span(field)
        sid = sc_long_to_id[name]
        for cp in range(start, end + 1):
            sc_arr[cp] = sid

    scx_map = {}
    for field, codes in rows(data, "ScriptExtensions.txt"):
        start, end = span(field)
        tuple_ids = tuple(sc_short_to_id[code] for code in codes.split())
        assert tuple_ids == tuple(sorted(tuple_ids)) and len(tuple_ids) >= 1
        for cp in range(start, end + 1):
            scx_map[cp] = tuple_ids

    ext_pool = list(range(len(sc_pairs)))
    ext_span = {(i,): (i, 1) for i in range(len(sc_pairs))}
    for tuple_ids in sorted(set(scx_map.values())):
        if tuple_ids not in ext_span:
            offset = len(ext_pool)
            ext_pool.extend(tuple_ids)
            ext_span[tuple_ids] = (offset, len(tuple_ids))
    assert len(ext_pool) < (1 << 12)
    assert max(length for _, length in ext_span.values()) < (1 << 6)

    packed = array("I")
    for cp in range(LIMIT):
        gc_val = gc_arr[cp]
        sc_val = sc_arr[cp]
        scx_off, scx_len = ext_span[scx_map.get(cp, (sc_val,))]
        packed.append(gc_val | (sc_val << 5) | (scx_off << 14) | (scx_len << 26))

    leaf_map = {}
    row_ids = array("H", (leaf_map.setdefault(v, len(leaf_map)) for v in packed))
    leaf_values = list(leaf_map)
    assert len(leaf_values) <= 65536

    page_size = 16
    group_size = 32
    page_map = {}
    leaf_pages = array("H")
    page_ids = array("H")
    for i in range(0, LIMIT, page_size):
        slice_rows = row_ids[i:i + page_size]
        block = slice_rows.tobytes()
        page_id = page_map.get(block)
        if page_id is None:
            page_id = len(page_map)
            page_map[block] = page_id
            leaf_pages.extend(slice_rows)
        page_ids.append(page_id)
    assert len(page_map) <= 65536

    group_map = {}
    mid_groups = array("H")
    top = bytearray()
    for i in range(0, len(page_ids), group_size):
        slice_ids = page_ids[i:i + group_size]
        block = slice_ids.tobytes()
        group_id = group_map.get(block)
        if group_id is None:
            group_id = len(group_map)
            group_map[block] = group_id
            mid_groups.extend(slice_ids)
        top.append(group_id)
    assert len(group_map) <= 256

    for cp in range(LIMIT):
        g = top[cp >> 9]
        p = mid_groups[(g << 5) | ((cp >> 4) & 31)]
        r = leaf_pages[(p << 4) | (cp & 15)]
        val = leaf_values[r]
        assert val == packed[cp]
        assert (val & 0x1F) == gc_arr[cp]
        assert ((val >> 5) & 0x1FF) == sc_arr[cp]
        off = (val >> 14) & 0xFFF
        ln = (val >> 26) & 0x3F
        assert tuple(ext_pool[off:off + ln]) == scx_map.get(cp, (sc_arr[cp],))

    short_blob = "".join(short for short, _ in sc_pairs).encode("ascii")
    long_blob = "".join(long_name for _, long_name in sc_pairs).encode("ascii")
    long_offsets = [0]
    for _, long_name in sc_pairs:
        long_offsets.append(long_offsets[-1] + len(long_name))
    assert long_offsets[-1] <= 0xFFFF

    out.write("// Generated by bounded-unicode/tools/generate_properties.py.\n\n")
    out.write(f"pub(super) const RAW_SCRIPT_COUNT: u16 = {len(sc_pairs)};\n")
    out.write(f"pub(super) const RAW_SCRIPT_COMMON_ID: u16 = {sc_short_to_id['Zyyy']};\n")
    out.write(f"pub(super) const RAW_SCRIPT_INHERITED_ID: u16 = {sc_short_to_id['Zinh']};\n")
    out.write(f"pub(super) const RAW_SCRIPT_UNKNOWN_ID: u16 = {sc_short_to_id['Zzzz']};\n")
    out.write(
        "\n#[rustfmt::skip]\n"
        f"pub(super) static RAW_SCRIPT_CODES: &[u8] = {_rust_byte_string_wrapped(short_blob)};\n"
    )
    out.write(
        "\n#[rustfmt::skip]\n"
        f"pub(super) static RAW_SCRIPT_NAMES_BYTES: &[u8] = {_rust_byte_string_wrapped(long_blob)};\n"
    )
    chunked_table(out, "RAW_SCRIPT_NAMES_OFFSETS", "u16", (f"{v}" for v in long_offsets), 16)
    chunked_table(out, "ANATOMY_SCRIPT_EXTENSIONS", "u16", (f"{v}" for v in ext_pool), 16)
    chunked_table(out, "ANATOMY_TOP", "u8", (f"{v}" for v in top), 16)
    chunked_table(out, "ANATOMY_MID", "u16", (f"{v}" for v in mid_groups), 12)
    chunked_table(out, "ANATOMY_PAGES", "u16", (f"{v}" for v in leaf_pages), 12)
    chunked_table(out, "ANATOMY_LEAF", "u32", (f"0x{v:08X}" for v in leaf_values), 8)


if __name__ == "__main__":
    if len(sys.argv) not in (3, 4, 5):
        raise SystemExit(
            "usage: generate_properties.py <ucd-dir> <generated_properties.rs> [generated_scalar_names.rs [generated_anatomy.rs]]"
        )
    data = Path(sys.argv[1])
    properties = Path(sys.argv[2])
    with properties.open("w", encoding="utf-8", newline="\n") as out:
        generate(data, out)
    if len(sys.argv) >= 4:
        names_path = Path(sys.argv[3])
        with names_path.open("w", encoding="utf-8", newline="\n") as out:
            generate_names(data, out)
    if len(sys.argv) == 5:
        anatomy_path = Path(sys.argv[4])
        with anatomy_path.open("w", encoding="utf-8", newline="\n") as out:
            generate_anatomy(data, out)
