import re
import sys
from collections import Counter
from pathlib import Path
from xml.parsers import expat
from xml.sax.saxutils import unescape


INPUTS = ("att-29245", "att-29246", "arxiv")
DELIMITER_CODES = dict(zip(
    (0, 1, 16, 17, 18, 19, 2, 3, 20, 21), map(ord, "()()()[][]")
))
NUM_REF = re.compile(r"&#(?:x([0-9a-fA-F]+)|([0-9]+));")
SURROGATE_BYTES = re.compile(rb"\xed[\xa0-\xbf][\x80-\xbf]")
CHAR_ELEMENT = re.compile(r'<char bbox="([^"]*)" c="([^"]*)"/>')
TXEXS_SPAN = re.compile(r'<span [^\n]* font="[^"]*\+txexs"[^\n]*>\n(.*?)</span>', re.S)
XML_PAIR = re.compile(
    r'<char bbox="(-?\d+) (-?\d+) (-?\d+) (-?\d+)" c="&#x(d[89ab][0-9a-f]{2});"/>\n'
    r'<char bbox="(-?\d+) (-?\d+) (-?\d+) (-?\d+)" c="&#x(d[cdef][0-9a-f]{2});"/>'
)


def xml_codepoint(match):
    return int(match[1], 16) if match[1] else int(match[2], 10)


def valid_xml_char(value):
    return (
        value in (9, 10, 13)
        or 0x20 <= value <= 0xD7FF
        or 0xE000 <= value <= 0xFFFD
        or 0x10000 <= value <= 0x10FFFF
    )


def xml_chars(text):
    return [
        (bbox, chr(xml_codepoint(ref)) if (ref := NUM_REF.fullmatch(value))
         else unescape(value, {"&quot;": '"', "&apos;": "'"}))
        for bbox, value in CHAR_ELEMENT.findall(text)
    ]


def xml_status(raw):
    if raw.count(b"<page>") > 1:
        raw = b"<pages>\n" + raw + b"</pages>"
    try:
        expat.ParserCreate().Parse(raw, True)
    except expat.ExpatError as error:
        return str(error)
    return "pass"


def decode_status(raw, encoding):
    try:
        raw.decode(encoding)
    except UnicodeDecodeError as error:
        return f"fail@{error.start}"
    return "pass"


def c0_counts(value):
    return Counter(ord(c) for c in value if ord(c) < 0x20 and c not in "\t\n\r")


def values(counts):
    return " ".join(f"U+{value:04X}×{count}" for value, count in sorted(counts.items())) or "none"


def collapse_surrogate_pairs(value):
    units = value.encode("utf-16-le", errors="surrogatepass")
    return units.decode("utf-16-le", errors="surrogatepass")


def delimiter_projection(value):
    return "".join(c for c in value if c in "()[]" or ord(c) in DELIMITER_CODES)


def read_output(folder, build, name, fmt):
    return (folder / f"{build}-{name}.{fmt}").read_bytes()


def inspect(raw, fmt):
    encoding = "utf-16" if fmt == "2" else "utf-8"
    source = raw.decode(encoding, errors="surrogatepass")
    chars = xml_chars(source) if fmt in ("0", "1") else []
    invalid = Counter()
    if chars:
        value = "".join(char for _, char in chars)
        for match in NUM_REF.finditer(source):
            codepoint = xml_codepoint(match)
            if not valid_xml_char(codepoint):
                invalid[codepoint] += 1
    else:
        value = source
    controls = c0_counts(value)
    return {
        "native": decode_status(raw, encoding),
        "utf8": decode_status(raw, "utf-8"),
        "literal_c0": sum(c0_counts(source).values()),
        "surrogates": len(SURROGATE_BYTES.findall(raw)),
        "xml": xml_status(raw) if fmt in ("0", "1") else "n/a",
        "invalid": invalid,
        "controls": controls,
        "replacement": value.count("\ufffd"),
        "chars": chars,
        "value": value,
        "source": source,
    }


def join_xml_pair(match):
    pair = chr(int(match[5], 16)) + chr(int(match[10], 16))
    scalar = ord(collapse_surrogate_pairs(pair))
    return f'<char bbox="{match[1]} {match[2]} {match[8]} {match[4]}" c="&#x{scalar:x};"/>'


def expected_xml(source, name):
    for code, char in DELIMITER_CODES.items():
        source = source.replace(f'c="&#x{code:x};"', f'c="{chr(char)}"')
    if name == "arxiv":
        source = source.replace('bbox="246 158 249 158" c="&quot;"',
                                'bbox="246 158 249 158" c="["')
        source = source.replace('bbox="404 158 407 158" c="#"',
                                'bbox="404 158 407 158" c="]"')
    return XML_PAIR.sub(join_xml_pair, source)


def main(folder):
    for name in INPUTS:
        for fmt in ("0", "1", "2", "3", "default"):
            original = read_output(folder, "orig", name, fmt)
            patched = read_output(folder, "patched", name, fmt)
            if fmt == "default":
                assert original == read_output(folder, "orig", name, "3")
                assert patched == read_output(folder, "patched", name, "3")
                print(name, "default matches explicit 3 on both builds")
                continue

            before = inspect(original, fmt)
            after = inspect(patched, fmt)
            print(f"{name} format {fmt} ({'identical bytes' if original == patched else 'changed bytes'})")
            for build, result in (("orig", before), ("patched", after)):
                value = result["value"]
                normalized = collapse_surrogate_pairs(value)
                c0 = sum(result["controls"].values())
                invalid = sum(result["invalid"].values())
                print(
                    f"  {build:7s} C0={c0} U+FFFD={result['replacement']} "
                    f"strict UTF-8={result['utf8']} native={result['native']} "
                    f"surrogate byte triples={result['surrogates']} "
                    f"invalid refs={invalid if fmt in ('0', '1') else 'n/a'} "
                    f"XML={result['xml']} astral={sum(ord(c) > 0xffff for c in normalized)}"
                )
                if fmt in ("0", "1"):
                    print(f"    literal C0={result['literal_c0']} "
                          f"pages={result['source'].count('<page>')}")
                if c0:
                    print("    C0:", values(result["controls"]))
                if result["replacement"]:
                    print("    U+FFFD offsets in extracted text:",
                          [i for i, c in enumerate(value) if c == "\ufffd"][:12])
                if invalid:
                    by_kind = Counter()
                    for codepoint, count in result["invalid"].items():
                        kind = ("C0" if codepoint < 0x20 else "surrogate"
                                if 0xD800 <= codepoint <= 0xDFFF else "other")
                        by_kind[kind] += count
                    print("    invalid references by type:", dict(by_kind))
                if name != "arxiv":
                    print("    delimiter projection:", ascii(delimiter_projection(value)),
                          "variation selectors:", values(Counter(
                              ord(c) for c in value if 0xFE00 <= ord(c) <= 0xFE0F
                          )))
                if name == "att-29246":
                    if fmt in ("0", "1"):
                        print("    XML q:", [line for line in result["source"].splitlines()
                                            if re.search(r'c="&#x(?:d835|dc5e|1d45e);"', line)]
                              [:2 if build == "orig" else 1])
                    elif fmt == "3":
                        output = original if build == "orig" else patched
                        q_raw = bytes.fromhex("eda0b5edb19e" if build == "orig" else "f09d919e")
                        print("    q byte offset and bytes:", output.index(q_raw), q_raw.hex(" "))
                    else:
                        print("    UTF-16 q count:", value.count("\U0001d45e"))
                if name == "att-29245" and fmt == "3":
                    print("    output with spaces collapsed:", re.sub(rb" +", b" ",
                          original if build == "orig" else patched))

            old_scalars = collapse_surrogate_pairs(before["value"])
            expected = old_scalars.translate(DELIMITER_CODES)
            print("  after folding surrogate pairs and mapping the ten codes:",
                  "exact character match" if expected == after["value"] else "additional changes")
            if expected != after["value"] and len(expected) == len(after["value"]):
                print("    (text offset, expected, actual):",
                      [(i, ascii(a), ascii(b)) for i, (a, b) in
                       enumerate(zip(expected, after["value"])) if a != b][:20])
            if fmt in ("0", "1"):
                print("  XML after expected substitutions and pair merges matches byte for byte:",
                      expected_xml(before["source"], name).encode("utf-8") == patched)
            if name == "arxiv" and fmt == "0":
                txexs = [pair for span in TXEXS_SPAN.findall(before["source"])
                         for pair in xml_chars(span)]
                counts = c0_counts("".join(c for _, c in txexs))
                print("  original txexs C0:", values(counts))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
