"""Generate text-policy's repertoire, styled exceptions and inspector names."""

from itertools import permutations
from pathlib import Path
import sys

# Isolated Python omits the script directory from its import search path.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bounded-unicode/tools"))
from generate_properties import (
    LIMIT, contiguous, edition_manifest, rows, rust_string_literal, scalar_masks,
    scripts, span, table, unicode_ranges,
)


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


def unihan_points(data, filename, property_name):
    with (data / filename).open(encoding="utf-8") as unihan:
        for line in unihan:
            if line.startswith("U+"):
                code_point, prop, _ = line.split("\t")
                if prop == property_name:
                    yield int(code_point[2:], 16)


def scalar_names(out, names, cfg=None):
    table(out, "SCALAR_NAMES", "(u32, &str)", (
        f'(0x{cp:X}, "{name}")' for cp, name in names
    ), cfg=cfg)


def inspector_names(out, unicode_data, names):
    scalar_names(out, names, cfg='feature = "scalar-names"')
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


def styled_table(out, unicode_data):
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


def repertoire_tables(data, out, unicode_data):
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
            # latin@1 extends Latn letters with Identifier_Status=Allowed shared letters
            # whose Script_Extensions intersect Latn (U+02BC) plus Hawaiian okina (U+02BB).
            if compatible and ((script in neutral and "Latn" in options and allowed[cp]) or cp == 0x02BB):
                assert allowed[cp], hex(cp)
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
        pack_label = f"{name.lower().replace('_', '-')}@1"
        print(f"{pack_label}  +{added} -{len(changes) - added}")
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

    pack_features = {
        "LATIN": 'feature = "pack-latin"',
        "GREEK_LIMITED": 'feature = "pack-greek"',
        "CYRILLIC_LIMITED": 'feature = "pack-cyrillic"',
        "CJK_LIMITED": 'feature = "pack-cjk"',
    }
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

        cfg = pack_features[name]
        table(out, f"{name}_LETTERS", "(u32, u32, bool)", (
            f"(0x{start:X}, 0x{end:X}, true)" for start, end, _ in contiguous(members)
        ), cfg=cfg)
        table(out, f"{name}_MARKED", "&str", (
            '"' + "".join(f"\\u{{{cp:x}}}" for cp in spelling) + '"' for spelling in sorted(spellings)
        ), cfg=cfg)


def generate(data, out, inspector_out):
    for output in (out, inspector_out):
        output.write("// Generated by text-policy/tools/generate_policy.py.\n")
    out.write("\nuse crate::DecompositionTag;\n\n")
    edition_id, edition_digest, _ = edition_manifest(data)
    out.write(f"pub(super) const EDITION_ID: &str = {rust_string_literal(edition_id)};\n")
    out.write(
        "pub(super) const EDITION_DIGEST: &str =\n"
        f"    {rust_string_literal(edition_digest)};\n"
    )
    unicode_data = list(unicode_ranges(data))
    names = [
        (end, fields[7] if name.startswith("<") else name)
        for _, end, name, _, fields in unicode_data
        if not name.startswith("<") or fields[7]
    ]
    masks = scalar_masks(data, unicode_data)
    scalar_names(out, (
        (cp, name) for cp, name in names
        if masks[cp] or cp in (0x2010, 0x2011)  # hyphen-variants@1 findings
    ), cfg='feature = "scalar-names"')
    inspector_names(inspector_out, unicode_data, names)
    styled_table(out, unicode_data)
    repertoire_tables(data, out, unicode_data)


if __name__ == "__main__":
    data, properties, names = map(Path, sys.argv[1:])
    with (
        properties.open("w", encoding="utf-8", newline="\n") as out,
        names.open("w", encoding="utf-8", newline="\n") as inspector_out,
    ):
        generate(data, out, inspector_out)
