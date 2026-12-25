"""Verify UCD 18.0.0 normalization, PRECIS (RFC 8264/8265/8266/5892/5893) and UTS #39 evaluators.

Run from the repository root:
    uv run --offline --no-project python -I text-policy/tools/standards/test_evaluators.py
"""

from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import precis  # noqa: E402
import ucd18   # noqa: E402
import uts39   # noqa: E402


def test_normalization_suite() -> int:
    path = ucd18.UCD / "NormalizationTest.txt"
    total = 0
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if not line or line.startswith("@"):
                continue
            cols = line.split(";")
            c1, c2, c3, c4, c5 = [
                "".join(chr(int(x, 16)) for x in col.split()) for col in cols[:5]
            ]
            # NFC invariants
            assert ucd18.nfc(c1) == c2, f"NFC(c1) failed on {cols[0]}"
            assert ucd18.nfc(c2) == c2, f"NFC(c2) failed on {cols[0]}"
            assert ucd18.nfc(c3) == c2, f"NFC(c3) failed on {cols[0]}"
            assert ucd18.nfc(c4) == c4, f"NFC(c4) failed on {cols[0]}"
            assert ucd18.nfc(c5) == c4, f"NFC(c5) failed on {cols[0]}"
            # NFD invariants
            assert ucd18.nfd(c1) == c3, f"NFD(c1) failed on {cols[0]}"
            assert ucd18.nfd(c2) == c3, f"NFD(c2) failed on {cols[0]}"
            assert ucd18.nfd(c3) == c3, f"NFD(c3) failed on {cols[0]}"
            assert ucd18.nfd(c4) == c5, f"NFD(c4) failed on {cols[0]}"
            assert ucd18.nfd(c5) == c5, f"NFD(c5) failed on {cols[0]}"
            # NFKC invariants
            assert ucd18.nfkc(c1) == c4, f"NFKC(c1) failed on {cols[0]}"
            assert ucd18.nfkc(c2) == c4, f"NFKC(c2) failed on {cols[0]}"
            assert ucd18.nfkc(c3) == c4, f"NFKC(c3) failed on {cols[0]}"
            assert ucd18.nfkc(c4) == c4, f"NFKC(c4) failed on {cols[0]}"
            assert ucd18.nfkc(c5) == c4, f"NFKC(c5) failed on {cols[0]}"
            # NFKD invariants
            assert ucd18.nfkd(c1) == c5, f"NFKD(c1) failed on {cols[0]}"
            assert ucd18.nfkd(c2) == c5, f"NFKD(c2) failed on {cols[0]}"
            assert ucd18.nfkd(c3) == c5, f"NFKD(c3) failed on {cols[0]}"
            assert ucd18.nfkd(c4) == c5, f"NFKD(c4) failed on {cols[0]}"
            assert ucd18.nfkd(c5) == c5, f"NFKD(c5) failed on {cols[0]}"
            total += 1
    return total


def test_rfc8265_examples() -> int:
    count = 0
    # RFC 8265 §3.5 UsernameCaseMapped examples
    cm_cases = [
        ("juliet@example.com", True, "juliet@example.com"),
        ("fussball", True, "fussball"),
        ("fu\u00DFball", True, "fu\u00DFball"),
        ("\u03C0", True, "\u03C0"),
        ("\u03A3", True, "\u03C3"),
        ("\u03C3", True, "\u03C3"),
        ("\u03C2", True, "\u03C2"),
        ("\u0049", True, "i"),
        ("henry \u2163", False, None),  # space not in IdentifierClass
        ("foo bar", False, None),
        ("\u265A", False, None),        # chess king (symbol)
        ("a\u0300", True, "\u00E0"),
        ("a\u00A0b", False, None),
        ("\uFF2Bevin", True, "kevin"),
        ("\u212Aevin", True, "kevin"),
        ("", False, None),
        ("2009", True, "2009"),         # pure-LTR: Bidi Rule does not apply per RFC 8265 §3.3.1(5)
        ("11\uC6D4", True, "11\uC6D4"),
        ("\u039F\u0394\u03A5\u03A3\u03A3\u0395\u03A5\u03A3", True, "\u03BF\u03B4\u03C5\u03C3\u03C3\u03B5\u03C5\u03C2"),  # Final_Sigma!
    ]
    for inp, ok, exp in cm_cases:
        v = precis.username_case_mapped(inp)
        assert (v.accepted, v.output) == (ok, exp), f"UsernameCaseMapped({inp!r}) -> {v}, expected {(ok, exp)}"
        count += 1

    # RFC 8265 §3.4 UsernameCasePreserved
    cp_cases = [
        ("Juliet@Example.Com", True, "Juliet@Example.Com"),
        ("\uFF2Bevin", True, "Kevin"),
        ("\u03A3", True, "\u03A3"),
        ("foo bar", False, None),
    ]
    for inp, ok, exp in cp_cases:
        v = precis.username_case_preserved(inp)
        assert (v.accepted, v.output) == (ok, exp), f"UsernameCasePreserved({inp!r}) -> {v}"
        count += 1

    # RFC 8265 §4.3 OpaqueString examples
    op_cases = [
        ("correct horse battery staple", True, "correct horse battery staple"),
        ("Correct Horse Battery Staple", True, "Correct Horse Battery Staple"),
        ("\u03C0\u03B1\u03C1\u03AC\u03B4\u03B5\u03B9\u03B3\u03BC\u03B1", True, "\u03C0\u03B1\u03C1\u03AC\u03B4\u03B5\u03B9\u03B3\u03BC\u03B1"),
        ("Jack of \u2666s", True, "Jack of \u2666s"),
        ("foo\u00A0bar", True, "foo bar"),
        ("foo\u2003bar", True, "foo bar"),
        ("foo\u3000bar", True, "foo bar"),
        ("foo\tbar", False, None),      # control
        ("", False, None),
        (" ", True, " "),               # OpaqueString allows space-only!
        ("  a  ", True, "  a  "),       # OpaqueString preserves leading/trailing/multiple spaces
    ]
    for inp, ok, exp in op_cases:
        v = precis.opaque_string(inp)
        assert (v.accepted, v.output) == (ok, exp), f"OpaqueString({inp!r}) -> {v}"
        count += 1

    # RFC 8266 §2.3 Nickname examples
    nn_cases = [
        ("Foo", True, "Foo"),
        ("Foo Bar", True, "Foo Bar"),
        ("  Foo   Bar  ", True, "Foo Bar"),
        ("Foo\u00A0Bar", True, "Foo Bar"),
        ("Foo\u3000\u3000Bar", True, "Foo Bar"),
        ("   ", False, None),
        ("", False, None),
        ("Henry \u2163", True, "Henry IV"),  # NFKC per RFC 8266 §2.1
        ("\u0576\u0561\u0587", True, "\u0576\u0561\u0565\u0582"),
        ("\uFF09a", True, ")a"),
        ("\uFB01le", True, "file"),
        ("\u00A8", True, "\u0308"),     # NFKC -> " U+0308", next pass strips leading space -> "U+0308"
        ("a\t b", False, None),
        ("a\nb", False, None),
    ]
    for inp, ok, exp in nn_cases:
        v = precis.nickname_enforce(inp)
        assert (v.accepted, v.output) == (ok, exp), f"Nickname({inp!r}) -> {v}"
        count += 1

    # Nickname comparison
    cmp_cases = [
        ("Foo", "foo", "foo"),
        ("  Foo   Bar  ", "foo bar", "foo bar"),
        ("Henry \u2163", "henry \u2173", "henry iv"),
        ("\u212A", "k", "k"),
    ]
    for a, b, exp in cmp_cases:
        va = precis.nickname_compare(a)
        vb = precis.nickname_compare(b)
        assert va.accepted and vb.accepted and va.output == vb.output == exp, (a, b, va, vb)
        count += 1
    return count


def test_context_and_bidi() -> int:
    count = 0
    # CONTEXTJ A.1 ZWNJ
    assert precis.freeform_class("\u0915\u094D\u200C\u0915").accepted  # virama + ZWNJ + C
    assert precis.freeform_class("\u0915\u094D\u200C").accepted        # word-final virama + ZWNJ (permissive!)
    assert precis.freeform_class("\u0628\u200C\u0627").accepted        # D + ZWNJ + R
    assert not precis.freeform_class("\u0627\u200C\u0628").accepted    # R + ZWNJ + D (invalid per A.1)
    assert not precis.freeform_class("a\u200Cb").accepted
    # CONTEXTJ A.2 ZWJ
    assert precis.freeform_class("\u0915\u094D\u200D\u0915").accepted
    assert not precis.freeform_class("\u0628\u200D\u0627").accepted
    # CONTEXTO
    assert precis.identifier_class("l\u00B7l").accepted
    assert not precis.identifier_class("a\u00B7b").accepted
    assert precis.identifier_class("\u0375\u03B1").accepted
    assert not precis.identifier_class("\u0375a").accepted
    assert precis.identifier_class("\u05D0\u05F3").accepted
    assert not precis.identifier_class("a\u05F3").accepted
    assert precis.identifier_class("\u3042\u30FB\u3044").accepted
    assert not precis.identifier_class("a\u30FBb").accepted
    assert not precis.identifier_class("\u0660\u06F0").accepted
    # Bidi
    assert precis.check_bidi("abc")[0]
    assert precis.check_bidi("\u05D0\u05D1")[0]
    assert not precis.check_bidi("\u05D0a")[0]
    assert not precis.check_bidi("a\u05D0")[0]
    assert not precis.check_bidi("1abc")[0]
    assert not precis.check_bidi("\u0660\u0627\u0030")[0]
    assert precis.derived_property(0xFDD0) == precis.DISALLOWED
    assert precis.derived_property(0xFFFE) == precis.DISALLOWED
    assert precis.derived_property(0x1FFFE) == precis.DISALLOWED
    count += 22
    return count


def test_uts39() -> int:
    assert uts39.restriction_level("paypal") == "ASCII-Only"
    assert uts39.restriction_level("\u0395\u03BB\u03BB\u03AC\u03B4\u03B1") == "Single-Script"
    assert uts39.restriction_level("iPhone\u7528") == "Highly Restrictive"
    assert uts39.restriction_level("T\u30B7\u30E3\u30C4") == "Highly Restrictive"
    assert uts39.restriction_level("K\uD31D") == "Highly Restrictive"
    assert uts39.restriction_level("p\u0430ypal") == "Minimally Restrictive"  # Latin + Cyrillic
    assert uts39.restriction_level("g\u03BFogle") == "Minimally Restrictive" # Latin + Greek
    assert uts39.restriction_level("a\u0915") == "Moderately Restrictive"    # Latin + Devanagari
    assert uts39.restriction_level("a\u202Eb") == "Unrestricted"
    assert uts39.internal_skeleton("p\u0430ypal") == "paypal"
    assert uts39.internal_skeleton("m") == "rn"
    assert uts39.internal_skeleton("a\u200Bb") == "ab"
    assert uts39.raw_skeleton("a\u200Bb") == "a\u200Bb"
    return 13


def main() -> None:
    norm_n = test_normalization_suite()
    rfc_n = test_rfc8265_examples()
    ctx_n = test_context_and_bidi()
    u39_n = test_uts39()
    print(f"NormalizationTest.txt: {norm_n} lines PASSED")
    print(f"RFC 8265/8266 examples: {rfc_n} cases PASSED")
    print(f"CONTEXTJ/CONTEXTO/Bidi: {ctx_n} cases PASSED")
    print(f"UTS #39 examples: {u39_n} cases PASSED")
    print(f"confusables.txt stats: {uts39.confusable_stats()}")


if __name__ == "__main__":
    main()
