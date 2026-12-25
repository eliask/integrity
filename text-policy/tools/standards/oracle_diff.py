"""Differential harness comparing PRECIS and UTS #39 implementations on one shared dataset.

Constructs a deterministic dataset from:
1. FLORES-200 dev (read-only): ~500 username-like tokens and ~500 nickname-like phrases
   spanning all 29 scripts in FLORES-200.
2. Public repository corpus (read-only clones): ~600 identifier-like tokens extracted from
   source files and localization strings across pinned repos.
3. Adversarial & boundary cases: Unicode 9..18 assigned scalars, SpecialCasing, CaseFolding vs
   toLowerCase, width mapping, Zs spaces, CONTEXTJ/CONTEXTO, Bidi, OldHangulJamo, HasCompat,
   Default_Ignorable, emoji/ZWJ/tags/controls, empty/whitespace-only, idempotence edge cases.

Runs the pinned UCD 18.0.0 evaluators (precis.py, uts39.py) plus any installed external oracle
drivers (passed by path) and prints exact pairwise disagreement counts and root-cause classes
with every non-ASCII code point escaped as U+XXXX.
"""

import argparse
from collections import Counter, defaultdict
import glob
import json
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import precis  # noqa: E402
import ucd18   # noqa: E402
import uts39   # noqa: E402

FLORES_DEV = Path("/corpora/flores-200/flores200_dataset/dev")
REPO_CLONES = Path("/corpora/repo-corpus/clones")


def esc(s: str | None) -> str:
    if s is None:
        return "None"
    out = []
    for ch in s:
        cp = ord(ch)
        if 0x20 <= cp <= 0x7E:
            out.append(ch)
        else:
            out.append(f"U+{cp:04X}")
    return "".join(out)


def first_diff_cp(a: str, b: str) -> str:
    for i, (ca, cb) in enumerate(zip(a, b)):
        if ca != cb:
            return f"pos {i}: U+{ord(ca):04X} vs U+{ord(cb):04X}"
    if len(a) != len(b):
        if len(a) > len(b):
            return f"pos {len(b)}: U+{ord(a[len(b)]):04X} vs EOF"
        return f"pos {len(a)}: EOF vs U+{ord(b[len(a)]):04X}"
    return "equal"


def sample_flores() -> list[dict]:
    """Deterministically sample ~500 username tokens and ~500 nickname phrases across all 29 FLORES scripts."""
    by_script: dict[str, list[Path]] = defaultdict(list)
    for p in sorted(glob.glob(str(FLORES_DEV / "*.dev"))):
        name = Path(p).stem
        _lang, sc = name.split("_")
        by_script[sc].append(Path(p))

    scripts = sorted(by_script.keys())
    items: list[dict] = []
    seen_user: set[str] = set()
    seen_nick: set[str] = set()

    # Aim for ~18 usernames and ~18 nicknames per script (29 * 18 = 522 each).
    target_per_script = 18
    for sc in scripts:
        files = by_script[sc]
        u_count = 0
        n_count = 0
        for fidx in range(len(files) * 3):
            if u_count >= target_per_script and n_count >= target_per_script:
                break
            fp = files[fidx % len(files)]
            lines = fp.read_text(encoding="utf-8").splitlines()
            start_line = (fidx * 37) % min(len(lines), 400)
            for li in range(start_line, len(lines), 13):
                line = lines[li].strip()
                if not line:
                    continue
                words = [w.strip(".,;:!?()[]{}\"'") for w in line.split()]
                words = [w for w in words if w]
                # Username candidate: single word or word+digit/underscore
                if u_count < target_per_script and words:
                    w = words[min(1, len(words) - 1)]
                    if 1 <= len(w) <= 24 and w not in seen_user:
                        seen_user.add(w)
                        items.append({
                            "id": f"flores_user_{sc}_{u_count:02d}",
                            "group": "flores-username",
                            "script": sc,
                            "text": w,
                        })
                        u_count += 1
                # Nickname candidate: 2-3 word phrase (sometimes with leading/trailing/double space)
                if n_count < target_per_script and len(words) >= 2:
                    phrase = " ".join(words[: min(3, len(words))])
                    if n_count % 5 == 0:
                        phrase = "  " + phrase.replace(" ", "  ", 1) + " "
                    if 2 <= len(phrase) <= 40 and phrase not in seen_nick:
                        seen_nick.add(phrase)
                        items.append({
                            "id": f"flores_nick_{sc}_{n_count:02d}",
                            "group": "flores-nickname",
                            "script": sc,
                            "text": phrase,
                        })
                        n_count += 1
                if u_count >= target_per_script and n_count >= target_per_script:
                    break
    return items


# Regex for identifier-like tokens containing at least one non-ASCII character or interesting ASCII.
_NON_ASCII_IDENT = re.compile(r"[^\s\"'`()\[\]{}<>,;:!?/\\=+*&|^~%#@]{2,32}")


def sample_repo_corpus() -> list[dict]:
    """Deterministically extract ~600 identifier-like tokens from read-only repo-corpus clones."""
    sources = [
        ("python_cpython.git", ["Lib/test/test_syntax.py", "Lib/test/test_utf8source.py", "Lib/test/test_unicode_identifiers.py"]),
        ("golang_go.git", ["test/utf8.go", "test/syntax/semi6.go", "src/unicode/letter_test.go", "src/go/scanner/scanner_test.go"]),
        ("microsoft_TypeScript.git", ["tests/cases/compiler/unicodeExtendedEscapesInIdentifiers10.ts", "tests/cases/conformance/scanner/ecmascript5/scannerNonAsciiWhiteSpace.ts"]),
        ("mozilla-l10n_firefox-l10n.git", []),
        ("unicode-org_cldr.git", []),
        ("wikimedia_mediawiki.git", []),
        ("LibreOffice_translations.git", []),
    ]
    items: list[dict] = []
    seen: set[str] = set()

    def add_tok(repo_tag: str, tok: str) -> bool:
        if len(tok) < 2 or len(tok) > 32 or tok in seen:
            return False
        if not any(ord(c) > 0x7F for c in tok):
            return False
        # Require identifier-like: starts with letter/underscore/mark, mostly letters/digits/marks/_/-
        if not (ucd18.general_category(ord(tok[0]))[0] in ("L", "N") or tok[0] == "_"):
            return False
        if not all(
            ucd18.general_category(ord(c))[0] in ("L", "N", "M") or c in "_-.\u200c\u200d"
            for c in tok
        ):
            return False
        seen.add(tok)
        items.append({
            "id": f"repo_{repo_tag}_{len(items):04d}",
            "group": "repo-identifier",
            "script": repo_tag,
            "text": tok,
        })
        return True

    def scan_repo_paths(git_dir: Path, paths: list[str], repo_tag: str, cap: int) -> None:
        if not git_dir.exists():
            return
        added = 0
        for path in paths:
            try:
                raw = subprocess.check_output(
                    ["git", "-C", str(git_dir), "show", f"HEAD:{path}"],
                    stderr=subprocess.DEVNULL,
                )
            except subprocess.CalledProcessError:
                continue
            try:
                text = raw.decode("utf-8")
            except UnicodeDecodeError:
                continue
            for m in _NON_ASCII_IDENT.finditer(text):
                if add_tok(repo_tag, m.group(0)):
                    added += 1
                    if added >= cap:
                        return

    for repo_name, paths in sources:
        git_dir = REPO_CLONES / repo_name
        if not git_dir.exists():
            continue
        tag = repo_name.split("_")[-1].replace(".git", "")
        if not paths:
            try:
                all_paths = subprocess.check_output(
                    ["git", "-C", str(git_dir), "ls-tree", "-r", "--name-only", "HEAD"],
                    text=True,
                    stderr=subprocess.DEVNULL,
                ).splitlines()
            except subprocess.CalledProcessError:
                continue
            # Pick a deterministic spread of localization/data files.
            cand = [
                p for p in all_paths
                if p.endswith((".json", ".ftl", ".po", ".xml")) and "test" not in p.lower()
            ]
            if not cand:
                continue
            step = max(1, len(cand) // 25)
            paths = cand[::step][:25]
        scan_repo_paths(git_dir, paths, tag, 90)

    # Also add ~60 pure-ASCII identifiers with edge punctuation/case from cpython/go.
    ascii_samples = [
        "Alice", "alice_01", "user-name", "camelCase", "SCREAMING_SNAKE",
        "a.b.c", "user@example.com", "foo+bar", "x_1", "test123",
        "Admin", "root", "foo__bar", "-leading", "trailing-",
        "_private", "a:b", "a/b", "a\\b", "a!b",
        "a?b", "a#b", "a$b", "a%b", "a&b",
        "a*b", "a(b)", "a[b]", "a{b}", "a~b",
    ]
    for s in ascii_samples:
        items.append({"id": f"repo_ascii_{len(items):04d}", "group": "repo-identifier", "script": "ascii", "text": s})
    return items


def sample_adversarial() -> list[dict]:
    """Build targeted adversarial and Unicode-version boundary test cases."""
    cases: list[tuple[str, str]] = [
        # Empty & whitespace
        ("empty", ""),
        ("space_only", " "),
        ("spaces_only", "   "),
        ("nbsp_only", "\u00A0"),
        ("ideographic_space_only", "\u3000"),
        ("ogham_space_only", "\u1680"),
        ("thin_space_mid", "a\u2009b"),
        ("nnbsp_mid", "a\u202Fb"),
        ("ogham_space_mid", "a\u1680b"),
        ("ideographic_space_mid", "a\u3000b"),
        ("mvs_alone", "\u180E"),
        ("mvs_mongolian", "\u182C\u1820\u1828\u180E\u1820"),
        # Controls & non-Zs breaks
        ("tab", "a\tb"),
        ("lf", "a\nb"),
        ("cr", "a\rb"),
        ("crlf", "a\r\nb"),
        ("vt", "a\x0Bb"),
        ("ff", "a\x0Cb"),
        ("nel", "a\u0085b"),
        ("ls_2028", "a\u2028b"),
        ("ps_2029", "a\u2029b"),
        ("esc", "a\x1Bb"),
        ("del", "a\x7Fb"),
        ("c1_83", "a\u0083b"),
        ("nul", "a\x00b"),
        # Case mapping / SpecialCasing / CaseFolding
        ("final_sigma", "\u039F\u0394\u03A5\u03A3\u03A3\u0395\u03A5\u03A3"),
        ("sigma_alone", "\u03A3"),
        ("sigma_final_mark", "\u0391\u03A3\u0301"),
        ("sigma_before_hyphen", "\u03A3-a"),
        ("dotted_I_0130", "\u0130"),
        ("dotted_I_word", "\u0130stanbul"),
        ("sharp_s_00DF", "fu\u00DFball"),
        ("capital_sharp_s_1E9E", "FU\u1E9EBALL"),
        ("kelvin_212A", "\u212Aevin"),
        ("angstrom_212B", "\u212Bng"),
        ("ohm_2126", "\u2126mega"),
        ("long_s_017F", "\u017Fong"),
        ("micro_00B5", "\u00B5s"),
        ("greek_ypogegrammeni", "\u1F88"),
        ("greek_prosgegrammeni_pair", "\u1F80"),
        ("lithuanian_I_dot", "I\u0307"),
        ("cherokee_upper_13A0", "\u13A0\u13A1"),
        ("cherokee_lower_AB70", "\uAB70\uAB71"),
        ("georgian_mtavruli_1C90", "\u1C90\u1C91"),
        ("georgian_mkhedruli_10D0", "\u10D0\u10D1"),
        ("deseret_10400", "\U00010400\U00010428"),
        ("adlam_1E900", "\U0001E900\U0001E922"),
        ("osage_104B0", "\U000104B0\U000104D8"),
        ("vithkuqi_10570", "\U00010570\U00010597"),
        ("garay_10D50", "\U00010D50\U00010D70"),
        # Width mapping & HasCompat
        ("fw_latin", "\uFF2Bevin"),
        ("fw_digit", "\uFF11\uFF12\uFF13"),
        ("fw_space", "a\u3000b"),
        ("fw_paren", "\uFF08a\uFF09"),
        ("hw_katakana", "\uFF71\uFF72\uFF73"),
        ("hw_hangul", "\uFFA1\uFFA2"),
        ("hw_won", "\uFFE6"),
        ("ligature_fi", "\uFB01le"),
        ("ligature_ffl", "o\uFB04ine"),
        ("superscript_2", "m\u00B2"),
        ("superscript_3", "m\u00B3"),
        ("roman_iv", "Henry \u2163"),
        ("roman_lower_iv", "henry \u2173"),
        ("circled_a", "\u24D0"),
        ("math_bold_A", "\U0001D400"),
        ("fraction_half", "\u00BD"),
        ("fraction_slash_compat", "a\u2153b"),
        ("arabic_pres_form", "\uFE8D\uFE91"),
        # Nickname idempotence edge cases (RFC 8266 §2.1 & errata)
        ("idem_latin_i_dot", "\u0130"),
        ("idem_composed_greek", "\u1FA8"),
        ("idem_width_and_space", "\uFF21\u3000\u3000\uFF22"),
        ("idem_nfd_acute", "e\u0301"),
        ("idem_precomposed_eacute", "\u00E9"),
        ("idem_hangul_decomp", "\u1100\u1161"),
        ("idem_hangul_precomp", "\uAC00"),
        ("idem_roman_numeral", "\u2163"),
        ("idem_sharp_s_space", " \u1E9E  \u00DF "),
        ("idem_combining_order", "a\u0323\u0302"),
        ("idem_combining_swapped", "a\u0302\u0323"),
        # RFC 5892 CONTEXTJ
        ("ctxj_virama_zwnj_c", "\u0915\u094D\u200C\u0915"),
        ("ctxj_virama_zwnj_end", "\u0915\u094D\u200C"),
        ("ctxj_virama_zwnj_space", "\u0915\u094D\u200C a"),
        ("ctxj_virama_zwj_c", "\u0915\u094D\u200D\u0915"),
        ("ctxj_virama_zwj_end", "\u0915\u094D\u200D"),
        ("ctxj_virama_zwj_zwnj", "\u0C95\u0CCD\u200D\u200C\u0C95"),
        ("ctxj_arabic_D_zwnj_R", "\u0628\u200C\u0627"),
        ("ctxj_arabic_D_zwnj_D", "\u0628\u200C\u0628"),
        ("ctxj_arabic_R_zwnj_D", "\u0627\u200C\u0628"),
        ("ctxj_arabic_D_T_zwnj_T_R", "\u0628\u064E\u200C\u064E\u0627"),
        ("ctxj_arabic_D_zwj_R", "\u0628\u200D\u0627"),
        ("ctxj_latin_zwnj", "a\u200Cb"),
        ("ctxj_latin_zwj", "a\u200Db"),
        ("ctxj_emoji_zwj", "\U0001F469\u200D\U0001F4BB"),
        ("ctxj_hebrew_meteg_zwnj", "\u05E9\u05C1\u200C\u05BD"),
        ("ctxj_hebrew_meteg_zwj", "\u05E9\u05C1\u200D\u05BD"),
        ("ctxj_beng_ra_zwj_virama", "\u09B0\u200D\u09CD\u09AF"),
        ("ctxj_marathi_a_zwj_candra_e", "\u0905\u200D\u0945\u092A"),
        ("ctxj_olck_zwnj", "\u1C5A\u200C\u1C5B"),
        ("ctxj_chillu_zwnj", "\u0D7B\u200C\u0D15"),
        ("ctxj_zwnj_alone", "\u200C"),
        ("ctxj_zwj_alone", "\u200D"),
        ("ctxj_persian_digit_zwnj", "\u06F1\u200C\u0645"),
        # RFC 5892 CONTEXTO
        ("ctxo_middot_ll", "l\u00B7l"),
        ("ctxo_middot_other", "a\u00B7b"),
        ("ctxo_middot_start", "\u00B7l"),
        ("ctxo_middot_end", "l\u00B7"),
        ("ctxo_keraia_greek", "\u0375\u03B1"),
        ("ctxo_keraia_latin", "\u0375a"),
        ("ctxo_geresh_hebrew", "\u05D0\u05F3"),
        ("ctxo_geresh_latin", "a\u05F3"),
        ("ctxo_gershayim_hebrew", "\u05D0\u05F4\u05D1"),
        ("ctxo_gershayim_latin", "a\u05F4b"),
        ("ctxo_katakana_dot_kana", "\u3042\u30FB\u3044"),
        ("ctxo_katakana_dot_han", "\u4E2D\u30FB\u6587"),
        ("ctxo_katakana_dot_latin", "a\u30FBb"),
        ("ctxo_arabic_digits_only", "\u0660\u0661\u0662"),
        ("ctxo_ext_arabic_digits_only", "\u06F0\u06F1\u06F2"),
        ("ctxo_mixed_arabic_digits", "\u0660\u06F0"),
        ("ctxo_arabic_digit_in_rtl", "\u0627\u0660\u0628"),
        ("ctxo_ext_arabic_digit_in_rtl", "\u0627\u06F0\u0628"),
        # RFC 5893 Bidi
        ("bidi_rtl_pure", "\u05D0\u05D1\u05D2"),
        ("bidi_arabic_pure", "\u0645\u0631\u062D\u0628\u0627"),
        ("bidi_rtl_plus_latin", "\u05D0a"),
        ("bidi_latin_plus_rtl", "a\u05D0"),
        ("bidi_ltr_leading_digit", "1abc"),
        ("bidi_rtl_leading_digit", "1\u05D0"),
        ("bidi_rtl_leading_an", "\u0660\u0627"),
        ("bidi_rtl_trailing_punct", "\u05D0!"),
        ("bidi_ltr_trailing_punct", "abc!"),
        ("bidi_rtl_en_and_an", "\u0627\u06601"),
        ("bidi_rtl_mark_nsm", "\u05D0\u05B8"),
        ("bidi_rtl_en_end", "\u05D01"),
        ("bidi_ltr_en_end", "a1"),
        ("bidi_rlo_override", "a\u202Eb"),
        ("bidi_lri_isolate", "\u2066a\u2069"),
        ("bidi_lrm", "a\u200Eb"),
        ("bidi_rlm", "\u05D0\u200Fb"),
        ("bidi_alm", "\u061C\u0645"),
        # Invisibles / ignorables / tags / noncharacters / PUA
        ("zwsp_latin", "a\u200Bb"),
        ("zwsp_khmer", "\u1780\u200B\u1781"),
        ("zwsp_double_khmer", "\u1780\u200B\u200B\u1781"),
        ("wj_latin", "a\u2060b"),
        ("shy_latin", "soft\u00ADhyphen"),
        ("bom_leading", "\uFEFFabc"),
        ("bom_interior", "a\uFEFFb"),
        ("cgj_between_marks", "a\u05AE\u034F\u0596"),
        ("vs16_parrot", "\U0001F99C\uFE0F"),
        ("vs16_heart", "\u2764\uFE0F"),
        ("vs15_heart", "\u2764\uFE0E"),
        ("tag_flag_england", "\U0001F3F4\U000E0067\U000E0062\U000E0065\U000E006E\U000E0067\U000E007F"),
        ("tag_payload_hidden", "a\U000E0061\U000E0062"),
        ("braille_blank", "\u2800"),
        ("hangul_filler", "\u3164"),
        ("halfwidth_hangul_filler", "\uFFA0"),
        ("musical_blank", "\U0001D159"),
        ("obj_replacement", "\uFFFC"),
        ("replacement_char", "\uFFFD"),
        ("pua_e000", "\uE000"),
        ("nonchar_fdd0", "\uFDD0"),
        ("nonchar_fffe", "\uFFFE"),
        ("nonchar_1fffe", "\U0001FFFE"),
        ("old_hangul_L", "\u1100"),
        ("old_hangul_V", "\u1161"),
        ("old_hangul_T", "\u11A8"),
        ("old_hangul_LVT", "\u1100\u1161\u11A8"),
        ("old_hangul_archaic_L", "\u1113"),
        ("arabic_number_sign_pcm", "\u0600\u0661"),
        ("arabic_tatweel", "\u0628\u0640\u0627"),
        ("nko_lajanyalan", "\u07CA\u07FA"),
        ("exception_06FD", "\u06FD"),
        ("exception_0F0B", "\u0F0B"),
        ("exception_3007", "\u3007"),
        ("exception_302E", "\u302E"),
        ("exception_303B", "\u303B"),
        ("zero_width_no_break", "\uFEFF"),
        ("confusable_paypal", "p\u0430ypal"),
        ("confusable_google", "g\u03BFogle"),
        ("confusable_scope", "\u0455\u0441\u043E\u0440\u0435"),
        ("confusable_m_rn", "m"),
        ("confusable_rtl_bidi", "al\u05E9\u05C2<"),
        ("confusable_rtl_mixed_digits", "a\u05D01b"),
        ("confusable_zwsp", "pay\u200Bpal"),
        ("mixed_latin_deva", "a\u0915"),
        ("mixed_latin_han", "iPhone\u7528"),
        ("mixed_latin_kana", "T\u30B7\u30E3\u30C4"),
        ("mixed_latin_hang", "K\uD31D"),
        ("mixed_greek_mu", "5\u03BCs"),
        # Unicode version progression probes (U7 -> U18 newly assigned letters/digits/marks/symbols)
        ("u07_mahajani_11150", "a\U00011150"),
        ("u07_elbasan_10500", "a\U00010500"),
        ("u07_emoji_1F575", "a\U0001F575"),
        ("u08_ahom_11700", "a\U00011700"),
        ("u08_hatran_108E0", "\U000108E0"),
        ("u08_cherokee_small_AB70", "\uAB70"),
        ("u09_arabic_08B6", "\u08B6"),
        ("u09_cyrillic_1C80", "\u1C80"),
        ("u09_osage_104B0", "\U000104B0"),
        ("u09_adlam_1E900", "\U0001E900"),
        ("u09_newa_11400", "\U00011400"),
        ("u10_masaram_11D00", "\U00011D00"),
        ("u10_zanabazar_11A00", "\U00011A00"),
        ("u10_bitcoin_20BF", "\u20BF"),
        ("u11_hanifi_10D00", "\U00010D00"),
        ("u11_georgian_mtavruli_1C90", "\u1C90"),
        ("u11_dogra_11800", "\U00011800"),
        ("u11_parrot_1F99C", "\U0001F99C"),
        ("u12_elymaic_10FE0", "\U00010FE0"),
        ("u12_nandinagari_119A0", "\U000119A0"),
        ("u12_ballet_1FA70", "\U0001FA70"),
        ("u13_yezidi_10E80", "\U00010E80"),
        ("u13_chorasmian_10FB0", "\U00010FB0"),
        ("u13_latin_A7C7", "\uA7C7"),
        ("u14_latin_ext_1DF00", "\U0001DF00"),
        ("u14_latin_ext_1DF25", "\U0001DF25"),
        ("u14_arabic_0898", "\u0898"),
        ("u14_vithkuqi_10570", "\U00010570"),
        ("u14_cypro_minoan_12F90", "\U00012F90"),
        ("u14_toto_1E290", "\U0001E290"),
        ("u15_kawi_11F04", "\U00011F04"),
        ("u15_nag_mundari_1E4D0", "\U0001E4D0"),
        ("u15_devanagari_097D", "\u097D"),
        ("u15_arabic_0897", "\u0897"),
        ("u15_emoji_1FA77", "\U0001FA77"),
        ("u16_cyrillic_1C89", "\u1C89"),
        ("u16_cyrillic_1C8A", "\u1C8A"),
        ("u16_arabic_10EC2", "\U00010EC2"),
        ("u16_garay_10D50", "\U00010D50"),
        ("u16_rohingya_digit_10D40", "\U00010D40"),
        ("u16_ol_onal_1E5D0", "\U0001E5D0"),
        ("u16_sunuwar_11BC0", "\U00011BC0"),
        ("u16_kirat_rai_16D40", "\U00016D40"),
        ("u16_todhri_105C0", "\U000105C0"),
        ("u16_gurmukhi_11B60", "\U00011B60"),
        ("u17_tai_yo_1E6C0", "\U0001E6C0"),
        ("u17_beria_erfe_16EA0", "\U00016EA0"),
        ("u17_sidetic_10940", "\U00010940"),
        ("u17_tolong_siki_11DB0", "\U00011DB0"),
        ("u17_sharada_ext_11DF0", "\U00011DF0"),
        ("u17_emoji_1FAEA", "\U0001FAEA"),
        ("u18_new_scalar_probe_1", "\u0896"),
        ("u18_new_scalar_probe_2", "\U00010950"),
    ]
    # Also dynamically add up to 20 genuine Unicode 18.0.0 newly assigned scalars if we want;
    # we'll check unassigned vs assigned via Rust/Go/Python diffs directly!
    return [{"id": f"adv_{name}", "group": "adversarial", "script": "adv", "text": text} for name, text in cases]


def run_jsonl(cmd: list[str], items: list[dict]) -> dict[str, dict]:
    payload = "".join(json.dumps({"id": it["id"], "text": it["text"]}, ensure_ascii=True) + "\n" for it in items)
    proc = subprocess.run(cmd, input=payload, capture_output=True, text=True, check=True)
    res = {}
    for line in proc.stdout.split("\n"):
        if not line:
            continue
        rec = json.loads(line)
        res[rec["id"]] = rec
    return res


def classify_precis_diff(text: str, a_name: str, a_res: dict, b_name: str, b_res: dict) -> str:
    if a_res["ok"] != b_res["ok"]:
        err = (b_res.get("err") if a_res["ok"] else a_res.get("err")) or ""
        err_l = err.lower()
        if "unassigned" in err_l:
            return "unassigned-unicode-version"
        if "bidi" in err_l or "direction" in err_l:
            return "bidi-rule"
        if "context" in err_l:
            return "context-rule"
        if "empty" in err_l:
            return "empty-rule"
        if "disallowed" in err_l or "bad codepoint" in err_l or "invalid codepoint" in err_l:
            # Distinguish version skew (one thinks PVALID, other thinks disallowed/unassigned)
            if any(not ucd18.is_assigned(ord(c)) for c in text):
                return "unassigned-unicode-version"
            if any(ord(c) >= 0x0800 for c in text) and any(
                precis.derived_property(ord(c)) in (precis.PVALID, precis.FREE_PVAL) for c in text
            ):
                return "derived-property-or-version"
            return "disallowed-codepoint"
        return f"accept-reject-other:{err[:30]}"
    # Both ok, outputs differ
    oa, ob = a_res["out"], b_res["out"]
    if ucd18.nfkc(oa) == ucd18.nfkc(ob):
        return "output-nfkc-or-width-or-space"
    if ucd18.to_lowercase(oa) == ucd18.to_lowercase(ob):
        return "output-case-mapping"
    return "output-other"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--go-driver", default="")
    ap.add_argument("--rust-driver", default="")
    ap.add_argument("--py-driver", default="")
    ap.add_argument("--py-exe", default="python3")
    ap.add_argument("--js-driver", default="")
    ap.add_argument("--out", default="")
    args = ap.parse_args()

    items = sample_flores() + sample_repo_corpus() + sample_adversarial()
    group_counts = Counter(it["group"] for it in items)
    print(f"Dataset: {len(items)} items {dict(group_counts)}")

    # Run our UCD 18.0.0 evaluator.
    libs: dict[str, dict[str, dict]] = {"ucd18-ref": {}}
    for it in items:
        s = it["text"]
        rec = {}
        for pname in ("IdentifierClass", "FreeformClass", "UsernameCaseMapped", "UsernameCasePreserved", "OpaqueString", "Nickname"):
            v = precis.PROFILES[pname](s)
            rec[pname] = {"ok": v.accepted, "out": v.output, "err": v.reason}
        rec["IdentifierAllowed"] = uts39.is_identifier_allowed(s)[0]
        rec["RestrictionLevel"] = uts39.restriction_level(s)
        rec["Skeleton"] = uts39.internal_skeleton(s)
        libs["ucd18-ref"][it["id"]] = rec

    if args.go_driver:
        libs["go-x-text-u17"] = run_jsonl([args.go_driver], items)
    if args.rust_driver:
        libs["rust-precis-u17-u6.3"] = run_jsonl([args.rust_driver], items)
    if args.py_driver:
        libs["py-precis-i18n-u15"] = run_jsonl([args.py_exe, args.py_driver], items)
    if args.js_driver:
        js_raw = run_jsonl(["node", args.js_driver], items)
        libs["js-precis-wasm-u6.3"] = {k: v["precis_wasm"] for k, v in js_raw.items()}
        libs["js-tynor-precis"] = {k: v["tynor_precis"] for k, v in js_raw.items()}
        libs["js-spoof-checker-u18"] = {k: v["spoof_checker"] for k, v in js_raw.items()}
        libs["js-unconfusables-u18"] = {k: v["unconfusables"] for k, v in js_raw.items()}

    # PRECIS pairwise differentials across the 4 profiles.
    precis_libs = [k for k in ("ucd18-ref", "go-x-text-u17", "rust-precis-u17-u6.3", "py-precis-i18n-u15", "js-precis-wasm-u6.3", "js-tynor-precis") if k in libs]
    profiles = ["UsernameCaseMapped", "UsernameCasePreserved", "OpaqueString", "Nickname"]

    # Also compare py-precis-i18n NicknameCasePreserved directly against Nickname if present.
    if "py-precis-i18n-u15" in libs:
        libs["py-precis-i18n-u15-nn-preserved"] = {
            k: {"Nickname": v["NicknameCasePreserved"]}
            for k, v in libs["py-precis-i18n-u15"].items()
            if "NicknameCasePreserved" in v
        }
        precis_libs.append("py-precis-i18n-u15-nn-preserved")

    summary = {
        "dataset_counts": dict(group_counts),
        "dataset_total": len(items),
        "precis_libs": precis_libs,
        "pairwise": {},
        "vs_ref_examples": {},
        "uts39": {},
    }

    print("\n=== PRECIS Pairwise Disagreements ===")
    for p in profiles:
        print(f"\nProfile: {p}")
        p_libs = [l for l in precis_libs if p in next(iter(libs[l].values()))]
        summary["pairwise"][p] = {}
        for i in range(len(p_libs)):
            for j in range(i + 1, len(p_libs)):
                la, lb = p_libs[i], p_libs[j]
                ar_diff = 0
                out_diff = 0
                cats = Counter()
                ex = []
                for it in items:
                    iid = it["id"]
                    ra, rb = libs[la][iid][p], libs[lb][iid][p]
                    if ra["ok"] != rb["ok"]:
                        ar_diff += 1
                        cat = classify_precis_diff(it["text"], la, ra, lb, rb)
                        cats[cat] += 1
                        if len(ex) < 8:
                            ex.append({
                                "id": iid, "group": it["group"], "text": esc(it["text"]),
                                "cat": cat,
                                la: f"ok={ra['ok']} out={esc(ra.get('out'))} err={ra.get('err','')[:40]}",
                                lb: f"ok={rb['ok']} out={esc(rb.get('out'))} err={rb.get('err','')[:40]}",
                            })
                    elif ra["ok"] and ra["out"] != rb["out"]:
                        out_diff += 1
                        cat = classify_precis_diff(it["text"], la, ra, lb, rb)
                        cats[cat] += 1
                        if len(ex) < 8:
                            ex.append({
                                "id": iid, "group": it["group"], "text": esc(it["text"]),
                                "cat": cat,
                                la: f"out={esc(ra['out'])}",
                                lb: f"out={esc(rb['out'])}",
                                "diff": first_diff_cp(ra["out"], rb["out"]),
                            })
                total_diff = ar_diff + out_diff
                key = f"{la} vs {lb}"
                summary["pairwise"][p][key] = {
                    "accept_reject_diff": ar_diff,
                    "output_diff": out_diff,
                    "total_diff": total_diff,
                    "categories": dict(cats.most_common()),
                    "examples": ex,
                }
                print(f"  {la} vs {lb}: total={total_diff} (accept/reject={ar_diff}, output={out_diff}) {dict(cats.most_common())}")

    # Print detailed examples for each external library vs ucd18-ref.
    print("\n=== Examples vs ucd18-ref ===")
    for p in profiles:
        summary["vs_ref_examples"][p] = {}
        for k, v in summary["pairwise"][p].items():
            if not k.startswith("ucd18-ref vs "):
                continue
            other = k.split(" vs ", 1)[1]
            # Collect up to 2 examples per category.
            by_cat = defaultdict(list)
            for it in items:
                iid = it["id"]
                ra, rb = libs["ucd18-ref"][iid][p], libs[other][iid][p]
                if ra["ok"] != rb["ok"] or (ra["ok"] and ra["out"] != rb["out"]):
                    cat = classify_precis_diff(it["text"], "ucd18-ref", ra, other, rb)
                    if len(by_cat[cat]) < 2:
                        by_cat[cat].append({
                            "id": iid, "group": it["group"], "text": esc(it["text"]),
                            "ref": {"ok": ra["ok"], "out": esc(ra.get("out")), "err": ra.get("err", "")},
                            "other": {"ok": rb["ok"], "out": esc(rb.get("out")), "err": rb.get("err", "")},
                        })
            summary["vs_ref_examples"][p][other] = dict(by_cat)
            print(f"\n  [{p}] ucd18-ref vs {other}:")
            for cat, exs in by_cat.items():
                for e in exs:
                    print(f"    [{cat}] {e['id']} ({e['group']}) {e['text']!r} -> ref={e['ref']} other={e['other']}")

    # Derived-property scalar sweep against precis-i18n (Python) and precis-core (Rust).
    if args.py_driver:
        py_dump = subprocess.check_output([args.py_exe, args.py_driver, "--derived-dump"], text=True).splitlines()
        py_diffs = Counter()
        py_ex = defaultdict(list)
        for line in py_dump:
            cp_hex, py_prop = line.split("\t")
            cp = int(cp_hex, 16)
            ref_prop = precis.derived_property(cp)
            if py_prop != ref_prop:
                pair = f"{ref_prop} -> {py_prop}"
                py_diffs[pair] += 1
                if len(py_ex[pair]) < 3:
                    py_ex[pair].append(f"U+{cp:04X}")
        print(f"\n=== Derived property sweep: ucd18-ref vs precis-i18n (host U15.0) ===")
        print(f"  total differing scalars: {sum(py_diffs.values())} / {len(py_dump)}")
        for k, v in py_diffs.most_common():
            print(f"  {k}: {v} (e.g. {py_ex[k]})")
        summary["derived_sweep_py"] = {"total_diffs": sum(py_diffs.values()), "total_scalars": len(py_dump), "pairs": dict(py_diffs.most_common()), "examples": dict(py_ex)}

    if args.rust_driver:
        rs_dump = subprocess.check_output([args.rust_driver, "--derived-dump"], text=True).splitlines()
        rs_map = {
            "PValid": "PVALID", "FreePVal": "FREE_PVAL", "IDis": "DISALLOWED",
            "Disallowed": "DISALLOWED", "Unassigned": "UNASSIGNED",
            "ContextJ": "CONTEXTJ", "ContextO": "CONTEXTO",
        }
        rs_diffs = Counter()
        rs_ex = defaultdict(list)
        for line in rs_dump:
            cp_hex, rs_prop = line.split("\t")
            cp = int(cp_hex, 16)
            norm_rs = rs_map.get(rs_prop, rs_prop)
            ref_prop = precis.derived_property(cp)
            if norm_rs != ref_prop:
                pair = f"{ref_prop} -> {rs_prop}"
                rs_diffs[pair] += 1
                if len(rs_ex[pair]) < 3:
                    rs_ex[pair].append(f"U+{cp:04X}")
        print(f"\n=== Derived property sweep: ucd18-ref vs precis-core 0.2.0 (U6.3.0) ===")
        print(f"  total differing scalars: {sum(rs_diffs.values())} / {len(rs_dump)}")
        for k, v in rs_diffs.most_common():
            print(f"  {k}: {v} (e.g. {rs_ex[k]})")
        summary["derived_sweep_rust_core"] = {"total_diffs": sum(rs_diffs.values()), "total_scalars": len(rs_dump), "pairs": dict(rs_diffs.most_common()), "examples": dict(rs_ex)}

    # UTS #39 comparisons.
    print("\n=== UTS #39 Comparisons ===")
    def norm_rl(x: str) -> str:
        return x.lower().replace("_", "").replace("-", "").replace(" ", "")

    if "rust-precis-u17-u6.3" in libs:
        rs = libs["rust-precis-u17-u6.3"]
        id_d = [it for it in items if libs["ucd18-ref"][it["id"]]["IdentifierAllowed"] != rs[it["id"]]["IdentifierAllowed"]]
        rl_d = [it for it in items if norm_rl(libs["ucd18-ref"][it["id"]]["RestrictionLevel"]) != norm_rl(rs[it["id"]]["RestrictionLevel"])]
        sk_d = [it for it in items if libs["ucd18-ref"][it["id"]]["Skeleton"] != rs[it["id"]]["Skeleton"]]
        print(f"  ucd18-ref vs unicode-security 0.1.3 (U18): IdentifierAllowed={len(id_d)}, RestrictionLevel={len(rl_d)}, Skeleton={len(sk_d)}")
        summary["uts39"]["rust_unicode_security"] = {
            "id_allowed_diff": len(id_d),
            "restriction_level_diff": len(rl_d),
            "skeleton_diff": len(sk_d),
            "rl_examples": [
                {"id": it["id"], "text": esc(it["text"]), "ref": libs["ucd18-ref"][it["id"]]["RestrictionLevel"], "other": rs[it["id"]]["RestrictionLevel"]}
                for it in rl_d[:10]
            ],
            "sk_examples": [
                {"id": it["id"], "text": esc(it["text"]), "ref": esc(libs["ucd18-ref"][it["id"]]["Skeleton"]), "other": esc(rs[it["id"]]["Skeleton"])}
                for it in sk_d[:10]
            ],
        }
        for e in summary["uts39"]["rust_unicode_security"]["rl_examples"][:5]:
            print(f"    RL diff: {e}")
        for e in summary["uts39"]["rust_unicode_security"]["sk_examples"][:5]:
            print(f"    SK diff: {e}")

    if "go-x-text-u17" in libs:
        go = libs["go-x-text-u17"]
        sk_d = [it for it in items if libs["ucd18-ref"][it["id"]]["Skeleton"] != go[it["id"]]["Skeleton"]]
        print(f"  ucd18-ref vs go.mau.fi/util/confusable (U17): Skeleton={len(sk_d)}")
        summary["uts39"]["go_confusable"] = {
            "skeleton_diff": len(sk_d),
            "sk_examples": [
                {"id": it["id"], "text": esc(it["text"]), "ref": esc(libs["ucd18-ref"][it["id"]]["Skeleton"]), "other": esc(go[it["id"]]["Skeleton"])}
                for it in sk_d[:10]
            ],
        }
        for e in summary["uts39"]["go_confusable"]["sk_examples"][:5]:
            print(f"    SK diff: {e}")

    if "js-spoof-checker-u18" in libs:
        js = libs["js-spoof-checker-u18"]
        id_d = [it for it in items if libs["ucd18-ref"][it["id"]]["IdentifierAllowed"] != js[it["id"]]["IdentifierAllowed"]]
        rl_d = [it for it in items if norm_rl(libs["ucd18-ref"][it["id"]]["RestrictionLevel"]) != norm_rl(js[it["id"]]["RestrictionLevel"])]
        sk_ltr_d = [it for it in items if libs["ucd18-ref"][it["id"]]["Skeleton"] != js[it["id"]]["SkeletonLTR"]]
        sk_rtl_d = [it for it in items if libs["ucd18-ref"][it["id"]]["Skeleton"] != js[it["id"]]["SkeletonRTL"]]
        print(f"  ucd18-ref vs unicode-spoof-checker 1.2.0 (U18): IdentifierAllowed={len(id_d)}, RestrictionLevel={len(rl_d)}, SkeletonLTR={len(sk_ltr_d)}, SkeletonRTL={len(sk_rtl_d)}")
        summary["uts39"]["js_spoof_checker"] = {
            "id_allowed_diff": len(id_d),
            "restriction_level_diff": len(rl_d),
            "skeleton_ltr_diff": len(sk_ltr_d),
            "skeleton_rtl_diff": len(sk_rtl_d),
            "rl_examples": [
                {"id": it["id"], "text": esc(it["text"]), "ref": libs["ucd18-ref"][it["id"]]["RestrictionLevel"], "other": js[it["id"]]["RestrictionLevel"]}
                for it in rl_d[:10]
            ],
            "sk_ltr_examples": [
                {"id": it["id"], "text": esc(it["text"]), "ref": esc(libs["ucd18-ref"][it["id"]]["Skeleton"]), "other": esc(js[it["id"]]["SkeletonLTR"])}
                for it in sk_ltr_d[:10]
            ],
        }
        for e in summary["uts39"]["js_spoof_checker"]["rl_examples"][:5]:
            print(f"    RL diff: {e}")
        for e in summary["uts39"]["js_spoof_checker"]["sk_ltr_examples"][:5]:
            print(f"    SK_LTR diff: {e}")

    if "js-unconfusables-u18" in libs:
        un = libs["js-unconfusables-u18"]
        sk_d = [it for it in items if libs["ucd18-ref"][it["id"]]["Skeleton"] != un[it["id"]]["Skeleton"]]
        print(f"  ucd18-ref vs unconfusables 0.1.2 (U18): Skeleton={len(sk_d)}")
        summary["uts39"]["js_unconfusables"] = {
            "skeleton_diff": len(sk_d),
            "sk_examples": [
                {"id": it["id"], "text": esc(it["text"]), "ref": esc(libs["ucd18-ref"][it["id"]]["Skeleton"]), "other": esc(un[it["id"]]["Skeleton"])}
                for it in sk_d[:10]
            ],
        }

    if args.out:
        Path(args.out).write_text(json.dumps(summary, indent=2, ensure_ascii=True) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
