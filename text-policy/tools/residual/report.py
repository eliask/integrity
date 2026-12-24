"""Render the rendering, sentence, cover, wrapping and cost tables of docs/residual-choices.md.

Run from the repository root after measure.py and calibrate.py:
    uv run --offline --no-project python -I text-policy/tools/residual/report.py

Reads text-policy/docs/evidence/residual/ and rewrites the page's blocks between
<!-- BEGIN GENERATED: NAME --> and <!-- END GENERATED: NAME --> for every NAME below except
admission, which tests/residual_choices.rs renders and checks from the fixture.
"""

import json
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVIDENCE = ROOT / "text-policy/docs/evidence/residual"
FIXTURE = ROOT / "text-policy/tests/fixtures/residual-choices.txt"
PAGE = ROOT / "text-policy/docs/residual-choices.md"
PRESETS = ["prose@1", "label@1", "source@1"]
FONT_NAMES = {"DejaVuSans": "DejaVu Sans", "NotoSans": "Noto Sans", "NotoSerif": "Noto Serif",
              "Arimo": "Arimo", "DejaVuSansMono": "DejaVu Sans Mono"}
LANG_NAMES = {"eng_Latn": "English", "fra_Latn": "French", "deu_Latn": "German", "vie_Latn": "Vietnamese",
              "rus_Cyrl": "Russian", "ell_Grek": "Greek", "tha_Thai": "Thai", "khm_Khmr": "Khmer",
              "pes_Arab": "Persian", "arb_Arab": "Arabic", "hin_Deva": "Hindi", "jpn_Jpan": "Japanese",
              "zho_Hans": "Chinese", "kor_Hang": "Korean"}
CLASS_NAMES = {
    "all": "every class together",
    "space": "typographic spaces for a space",
    "hyphen": "U+2010 or U+2011 for a hyphen",
    "soft-hyphen": "soft hyphens between letters",
    "lrm-beside-space": "U+200E beside a space, at most one",
    "lrm-beside-space-up-to-3": "U+200E beside a space, up to three",
    "zwnj": "U+200C after a right-joining Arabic letter",
    "zwsp": "U+200B between Thai or Khmer letters",
    "variation-selector": "variation selectors after registered bases",
    "letter-cyrillic-greek": "a Cyrillic or Greek letter for a Latin one",
    "letter-other-script": "a letter of another script",
    "whole-word-cyrillic": "a whole word in Cyrillic",
    "canonical-nfd": "decomposed accents",
    "ligature": "a precomposed letter for its decomposition",
}
PROBE_CLASSES = [
    ("letter", "A lookalike for a Latin letter"), ("digit", "A lookalike for a digit"),
    ("space", "Another space for U+0020"), ("punct", "A lookalike for punctuation"),
    ("styled", "Styled letters, Roman numerals, U+00B5 and others"), ("ligature", "Ligatures and digraphs"),
    ("canonical", "Canonical equivalents"), ("variation", "Variation selectors after their bases"),
    ("soft-hyphen", "Soft hyphens"), ("direction-mark", "Direction marks"),
    ("zwsp-thai", "ZWSP in Thai"), ("zwsp-khmer", "ZWSP in Khmer"),
    ("zwnj-right-joining", "ZWNJ after a right-joining letter"), ("layout", "Line endings, tabs and spaces"),
]
GRADE = {"identical": "Identical", "shifted": "Shifted", "visible": "Visible"}


def load(name):
    return json.loads((EVIDENCE / name).read_text())


def thousands(n):
    return f"{n:,}"


def fixture():
    rows = []
    for line in FIXTURE.read_text().splitlines():
        if line and not line.startswith("#"):
            cols = line.split("|")
            rows.append((cols[0], cols[1], cols[4:7]))
    return rows


def rendering_pairs():
    pairs = {p["id"]: p for p in load("pairs.json")["pairs"]}
    names = load("pairs.json")["configurations"]
    out = ["| Choice | " + " | ".join(FONT_NAMES[n] for n in names) + " | Fonts that drew it |",
           "| --- |" + " --- |" * len(names) + " --- |"]
    for pid, choice, outcomes in fixture():
        p = pairs[pid]
        cells = []
        for n in names:
            g = p["grades"][n]
            cells.append(f"Shifted {p['max_shift_em'][n]:.2f} em" if g == "shifted" else GRADE[g])
        drew = sorted({f for n in names for f in p["fonts"][n]} - {FONT_NAMES[n] for n in names})
        out.append(f"| {choice} | " + " | ".join(cells) + " | " + (", ".join(drew) if drew else "the requested font") + " |")
    return "\n".join(out)


def calibration():
    c = load("calibration.json")
    out = ["| Largest move against a neighbour | Pairs | Answered the same | Answered different | Could not tell |",
           "| --- | --- | --- | --- | --- |"]
    for shift, s in c["pure_displacements_by_shift_em"].items():
        out.append(f"| {float(shift):.3f} em | {s['pairs']} | {s['same']} | {s['differs']} | {s['cant_tell']} |")
    shape = [p for p in c["pairs"] if p["reason"] in ("a glyph changed shape", "ink added or removed")]
    votes = Counter()
    for p in shape:
        for k, v in p["votes"].items():
            votes[k] += v
    out.append("")
    out.append(f"The other {len(shape)} pairs changed a glyph's shape or added or removed ink; their answers were "
               f"{votes['differs']} different, {votes['same']} the same and {votes['cant_tell']} could not tell. "
               f"The ink that still differs after moving each glyph back was {c['largest_residual_of_a_pure_displacement']} "
               f"for every pure move and at least {c['smallest_residual_of_a_changed_shape']:.2f} for every changed shape.")
    return "\n".join(out)


def isolated():
    rows = [line.split("\t") for line in (EVIDENCE / "probes.tsv").read_text().splitlines()
            if line and not line.startswith(("#", "id\t"))]
    names = load("pairs.json")["configurations"]
    out = ["| Probes | Listed | " + " | ".join(f"Kept by `{P}`" for P in PRESETS) +
           " | Identical in DejaVu Sans | Identical in all five |",
           "| --- | --- |" + " --- |" * 3 + " --- | --- |"]
    for cls, label in PROBE_CLASSES:
        rs = [r for r in rows if r[1] == cls]
        kept = [sum(1 for r in rs if r[5 + k].startswith("kept")) for k in range(3)]
        shown = [r for r in rs if r[8] != "-----"]
        dejavu = sum(1 for r in shown if r[8][names.index("DejaVuSans")] == "=")
        allfive = sum(1 for r in shown if r[8] == "=" * len(names))
        out.append(f"| {label} | {len(rs)} | " + " | ".join(map(str, kept)) + f" | {dejavu} | {allfive} |")
    return "\n".join(out)


def sentences():
    s = load("sentences.json")
    out = ["| Preset | Choices | Variants | Identical in all five | Identical or shifted | Attempted bits, mean | "
           "Bits of the identical ones, mean |",
           "| --- | --- | --- | --- | --- | --- | --- |"]
    order = list(CLASS_NAMES)
    for c in sorted(s["classes"], key=lambda c: (PRESETS.index(c["preset"]), order.index(c["class"]))):
        mean_ok = "" if c["mean_bits_among_identical"] is None else f"{c['mean_bits_among_identical']:.1f}"
        out.append(f"| `{c['preset']}` | {CLASS_NAMES[c['class']]} | {c['complete']} | "
                   f"{c['identical']} ({100 * c['identical'] / c['complete']:.0f}%) | "
                   f"{c['identical_or_shifted']} | {c['mean_attempted_bits']:.1f} | {mean_ok} |")
    return "\n".join(out)


def sentence_languages():
    s = load("sentences.json")
    keep = [("prose@1", "lrm-beside-space"), ("prose@1", "zwnj"), ("prose@1", "variation-selector"),
            ("prose@1", "soft-hyphen"), ("prose@1", "letter-cyrillic-greek")]
    by = {(c["preset"], c["class"]): c for c in s["classes"]}
    langs = [lang for lang in LANG_NAMES]
    # Languages are the rows: fourteen language columns, beside the wording of each choice, would
    # overflow a GitHub table.
    out = ["| Language, choices under `prose@1` | " + " | ".join(CLASS_NAMES[key[1]] for key in keep) + " |",
           "| --- |" + " --- |" * len(keep)]
    for lang in langs:
        cells = []
        for key in keep:
            v = by[key]["languages"].get(lang)
            cells.append(f"{v[1]}/{v[0]}" if v else "")
        out.append(f"| {LANG_NAMES[lang]} | " + " | ".join(cells) + " |")
    return "\n".join(out)


def covers():
    c = load("covers.json")
    out = []
    for r in c["covers"]:
        cover = r["cover"]
        if cover.startswith("U+"):
            cover = "".join(f"\\u{{{p[2:]}}}" for p in cover.split())
        out.append(f"- **`{r['preset']}`**\n  - **Cover.** `{cover}`\n"
                   f"  - **Choice.** {CLASS_NAMES.get(r['choice'], r['choice'])}\n"
                   f"  - **Places.** {r['places']}. **Distinct accepted variants.** {r['distinct_accepted']}. "
                   f"**Identical in all five.** {r['identical_in_all_configurations']}. "
                   f"**Choice information.** {r['choice_information_bits']:g} bits.")
    return "\n".join(out)


def wrapping():
    w = load("wrap.json")
    widths = w["widths_em"]
    out = ["| Change | On one line | Wrapped: widths with a visible difference, of " + str(len(widths)) + " |",
           "| --- | --- | --- |"]
    for c in w["cases"]:
        one = Counter(c["one_line"].values())
        one_cell = ", ".join(f"{GRADE[g].lower()} in {n}" for g, n in sorted(one.items()))
        per = []
        for n, gs in c["wrapped"].items():
            bad = [str(e) for e in widths if gs[str(e)] == "visible"]
            per.append(f"{FONT_NAMES[n]}: {len(bad)}")
        out.append(f"| {c['note']} | {one_cell} | " + "; ".join(per) + " |")
    return "\n".join(out)


def cost():
    c = load("cost.json")
    order = ["U+00A0", "U+202F", "other typographic spaces", "two spaces in a row", "U+2010, U+2011", "U+00AD",
             "repeated U+00AD", "direction marks", "direction marks with no right-to-left letter",
             "repeated direction marks", "U+200C after a right-joining Arabic letter",
             "U+200B between Southeast Asian letters", "variation selectors", "Cyrillic or Greek letter in a Latin word",
             "Roman numerals", "mathematical letters", "Latin ligatures", "not NFC"]
    out = ["| Choice | FLORES-200 sentences with it | Varieties | " +
           " | ".join(f"`{P}` keeps it in" for P in PRESETS) + " |",
           "| --- | --- | --- | --- | --- | --- |"]
    for name in order:
        e = c["classes"].get(name)
        if e is None:
            out.append(f"| {name} | 0 | 0 | 0 | 0 | 0 |")
            continue
        out.append(f"| {name} | {thousands(e['sentences'])} | {e['varieties']} | " +
                   " | ".join(thousands(e["presets"][P]["kept"]) for P in PRESETS) + " |")
    return "\n".join(out)


BLOCKS = {"rendering-pairs": rendering_pairs, "calibration": calibration, "isolated": isolated,
          "sentences": sentences, "sentence-languages": sentence_languages, "covers": covers,
          "wrapping": wrapping, "cost": cost}


def main():
    page = PAGE.read_text()
    for name, make in BLOCKS.items():
        begin, end = f"<!-- BEGIN GENERATED: {name} -->\n", f"<!-- END GENERATED: {name} -->"
        if page.count(begin) != 1 or page.count(end) != 1:
            raise SystemExit(f"{PAGE.name}: needs exactly one {begin.strip()} and one {end}")
        start, stop = page.index(begin) + len(begin), page.index(end)
        page = page[:start] + make() + "\n" + page[stop:]
    PAGE.write_text(page)
    print(f"rewrote {len(BLOCKS)} blocks of {PAGE.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
