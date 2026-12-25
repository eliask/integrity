"""Test-only PRECIS (RFC 8264, 8265, 8266) evaluator built from pinned UCD 18.0.0 data.

Implements:
- RFC 8264 §8 derived property algorithm
- RFC 5892 Appendix A CONTEXTJ (A.1-A.2) and CONTEXTO (A.3-A.9)
- RFC 5893 §2 Bidi Rule
- String classes: IdentifierClass, FreeformClass
- Profiles: UsernameCaseMapped, UsernameCasePreserved, OpaqueString, Nickname
"""

from dataclasses import dataclass
from functools import lru_cache
import re
import ucd18

PVALID = "PVALID"
FREE_PVAL = "FREE_PVAL"
ID_DIS = "ID_DIS"
DISALLOWED = "DISALLOWED"
UNASSIGNED = "UNASSIGNED"
CONTEXTJ = "CONTEXTJ"
CONTEXTO = "CONTEXTO"

# RFC 5892 Section 2.6 Exceptions (Table F).
_EXCEPTIONS: dict[int, str] = {
    0x00DF: PVALID,
    0x03C2: PVALID,
    0x06FD: PVALID,
    0x06FE: PVALID,
    0x0F0B: PVALID,
    0x3007: PVALID,
    0x00B7: CONTEXTO,
    0x0375: CONTEXTO,
    0x05F3: CONTEXTO,
    0x05F4: CONTEXTO,
    0x30FB: CONTEXTO,
    0x0640: DISALLOWED,
    0x07FA: DISALLOWED,
    0x302E: DISALLOWED,
    0x302F: DISALLOWED,
    0x3031: DISALLOWED,
    0x3032: DISALLOWED,
    0x3033: DISALLOWED,
    0x3034: DISALLOWED,
    0x3035: DISALLOWED,
    0x303B: DISALLOWED,
}
for _cp in range(0x0660, 0x066A):
    _EXCEPTIONS[_cp] = CONTEXTO
for _cp in range(0x06F0, 0x06FA):
    _EXCEPTIONS[_cp] = CONTEXTO

# RFC 5892 Section 2.7 BackwardCompatible (currently empty in IANA registry).
_BACKWARD_COMPATIBLE: dict[int, str] = {}

_UNSTABLE_EXCLUDED = frozenset((0x00DF, 0x03C2, 0x06FD, 0x06FE, 0x0F0B, 0x3007))


@lru_cache(1)
def _build_derived_table() -> tuple[str, ...]:
    """Compute RFC 8264 §8 derived property for every code point 0..=0x10FFFF."""
    table = [DISALLOWED] * 0x110000
    for cp in range(0x110000):
        if 0xD800 <= cp <= 0xDFFF:
            table[cp] = DISALLOWED
            continue

        # (A) Exceptions
        exc = _EXCEPTIONS.get(cp)
        if exc is not None:
            table[cp] = exc
            continue

        # (B) BackwardCompatible
        bc_val = _BACKWARD_COMPATIBLE.get(cp)
        if bc_val is not None:
            table[cp] = bc_val
            continue

        gc = ucd18.general_category(cp)

        # (C) Unassigned (noncharacters fall through to PrecisIgnorableProperties -> DISALLOWED)
        if not ucd18.is_assigned(cp) and not ucd18.has_prop(cp, "Noncharacter_Code_Point"):
            table[cp] = UNASSIGNED
            continue

        # (D) ASCII7
        if 0x0021 <= cp <= 0x007E:
            table[cp] = PVALID
            continue

        # (E) JoinControl
        if ucd18.has_prop(cp, "Join_Control"):
            table[cp] = CONTEXTJ
            continue

        # (F) OldHangulJamo
        if ucd18.hangul_syllable_type(cp) in ("L", "V", "T"):
            table[cp] = DISALLOWED
            continue

        # (G) PrecisIgnorableProperties
        if ucd18.has_core_prop(cp, "Default_Ignorable_Code_Point") or ucd18.has_prop(cp, "Noncharacter_Code_Point"):
            table[cp] = DISALLOWED
            continue

        # (H) Controls
        if gc == "Cc":
            table[cp] = DISALLOWED
            continue

        # (I) HasCompat: toNFKC(cp) != cp
        ch = chr(cp)
        if ucd18.nfkc(ch) != ch:
            table[cp] = FREE_PVAL
            continue

        # (J) LetterDigits
        if gc in ("Ll", "Lu", "Lo", "Nd", "Lm", "Mn", "Mc"):
            table[cp] = PVALID
            continue

        # (K) OtherLetterDigits
        if gc in ("Lt", "Nl", "No", "Me"):
            table[cp] = FREE_PVAL
            continue

        # (L) Spaces
        if gc == "Zs":
            table[cp] = FREE_PVAL
            continue

        # (M) Symbols
        if gc in ("Sm", "Sc", "Sk", "So"):
            table[cp] = FREE_PVAL
            continue

        # (N) Punctuation
        if gc in ("Pc", "Pd", "Ps", "Pe", "Pi", "Pf", "Po"):
            table[cp] = FREE_PVAL
            continue

        # (O) Everything else (Cf non-ignorable, Co, Zl, Zp, etc.)
        table[cp] = DISALLOWED
    return tuple(table)


def derived_property(cp: int) -> str:
    return _build_derived_table()[cp]


# ---------- RFC 5892 Appendix A context rules ----------

def check_contextj(s: str, i: int) -> tuple[bool, str]:
    cp = ord(s[i])
    if cp == 0x200C:  # A.1 ZWNJ
        if i > 0 and ucd18.combining_class(ord(s[i - 1])) == 9:
            return True, ""
        # RegExpMatch((Joining_Type:{L,D})(Joining_Type:T)*\u200C(Joining_Type:T)*(Joining_Type:{R,D}))
        l = i - 1
        while l >= 0 and ucd18.joining_type(ord(s[l])) == "T":
            l -= 1
        if l < 0 or ucd18.joining_type(ord(s[l])) not in ("L", "D"):
            return False, "contextj-zwnj"
        r = i + 1
        n = len(s)
        while r < n and ucd18.joining_type(ord(s[r])) == "T":
            r += 1
        if r >= n or ucd18.joining_type(ord(s[r])) not in ("R", "D"):
            return False, "contextj-zwnj"
        return True, ""
    if cp == 0x200D:  # A.2 ZWJ
        if i > 0 and ucd18.combining_class(ord(s[i - 1])) == 9:
            return True, ""
        return False, "contextj-zwj"
    return False, "contextj-unknown"


def check_contexto(s: str, i: int) -> tuple[bool, str]:
    cp = ord(s[i])
    n = len(s)
    if cp == 0x00B7:  # A.3 MIDDLE DOT
        if 0 < i < n - 1 and ord(s[i - 1]) == 0x006C and ord(s[i + 1]) == 0x006C:
            return True, ""
        return False, "contexto-middle-dot"
    if cp == 0x0375:  # A.4 GREEK LOWER NUMERAL SIGN (KERAIA)
        if i + 1 < n and ucd18.script(ord(s[i + 1])) == "Greek":
            return True, ""
        return False, "contexto-keraia"
    if cp in (0x05F3, 0x05F4):  # A.5 GERESH / A.6 GERSHAYIM
        if i > 0 and ucd18.script(ord(s[i - 1])) == "Hebrew":
            return True, ""
        return False, "contexto-hebrew-punct"
    if cp == 0x30FB:  # A.7 KATAKANA MIDDLE DOT
        if any(ucd18.script(ord(ch)) in ("Hiragana", "Katakana", "Han") for ch in s):
            return True, ""
        return False, "contexto-katakana-middle-dot"
    if 0x0660 <= cp <= 0x0669:  # A.8 ARABIC-INDIC DIGITS
        if any(0x06F0 <= ord(ch) <= 0x06F9 for ch in s):
            return False, "contexto-mixed-arabic-digits"
        return True, ""
    if 0x06F0 <= cp <= 0x06F9:  # A.9 EXTENDED ARABIC-INDIC DIGITS
        if any(0x0660 <= ord(ch) <= 0x0669 for ch in s):
            return False, "contexto-mixed-arabic-digits"
        return True, ""
    return False, "contexto-unknown"


# ---------- RFC 5893 §2 Bidi Rule ----------

def has_rtl(s: str) -> bool:
    return any(ucd18.bidi_class(ord(c)) in ("R", "AL", "AN") for c in s)


def check_bidi(s: str) -> tuple[bool, str, int | None]:
    if not s:
        return True, "", None
    bcs = [ucd18.bidi_class(ord(c)) for c in s]
    is_rtl = any(bc in ("R", "AL", "AN") for bc in bcs)
    n = len(bcs)

    if is_rtl:
        # 1. First character must be R or AL.
        if bcs[0] not in ("R", "AL"):
            return False, "bidi-rtl-first", ord(s[0])
        # 2. Only R, AL, AN, EN, ES, CS, ET, ON, BN, NSM allowed.
        allowed_rtl = {"R", "AL", "AN", "EN", "ES", "CS", "ET", "ON", "BN", "NSM"}
        for i, bc in enumerate(bcs):
            if bc not in allowed_rtl:
                return False, "bidi-rtl-char", ord(s[i])
        # 3. End with R, AL, EN, AN followed by zero or more NSM.
        end = n - 1
        while end >= 0 and bcs[end] == "NSM":
            end -= 1
        if end < 0 or bcs[end] not in ("R", "AL", "EN", "AN"):
            return False, "bidi-rtl-end", ord(s[max(end, 0)])
        # 4. EN and AN must not both appear.
        if "EN" in bcs and "AN" in bcs:
            return False, "bidi-rtl-en-an", ord(s[bcs.index("EN")])
    else:
        # 5. First character must be L.
        if bcs[0] != "L":
            return False, "bidi-ltr-first", ord(s[0])
        # 6. Only L, EN, ES, CS, ET, ON, BN, NSM allowed.
        allowed_ltr = {"L", "EN", "ES", "CS", "ET", "ON", "BN", "NSM"}
        for i, bc in enumerate(bcs):
            if bc not in allowed_ltr:
                return False, "bidi-ltr-char", ord(s[i])
        # 7. End with L or EN followed by zero or more NSM.
        end = n - 1
        while end >= 0 and bcs[end] == "NSM":
            end -= 1
        if end < 0 or bcs[end] not in ("L", "EN"):
            return False, "bidi-ltr-end", ord(s[max(end, 0)])
    return True, "", None


@dataclass(frozen=True)
class Verdict:
    accepted: bool
    output: str | None
    reason: str = ""
    offending_cp: int | None = None


def _check_string_class(s: str, allow_free: bool) -> Verdict:
    for i, ch in enumerate(s):
        cp = ord(ch)
        prop = derived_property(cp)
        if prop == PVALID or (allow_free and prop == FREE_PVAL):
            continue
        if prop == CONTEXTJ:
            ok, reason = check_contextj(s, i)
            if not ok:
                return Verdict(False, None, reason, cp)
            continue
        if prop == CONTEXTO:
            ok, reason = check_contexto(s, i)
            if not ok:
                return Verdict(False, None, reason, cp)
            continue
        return Verdict(False, None, f"derived-{prop.lower()}", cp)
    return Verdict(True, s)


def identifier_class(s: str) -> Verdict:
    return _check_string_class(s, allow_free=False)


def freeform_class(s: str) -> Verdict:
    return _check_string_class(s, allow_free=True)


def _map_spaces_to_ascii(s: str) -> str:
    return "".join(" " if ucd18.general_category(ord(c)) == "Zs" else c for c in s)


_SPACE_RUN = re.compile(r" +")


def _nickname_additional_map(s: str) -> str:
    # RFC 8266 §2.1: map non-ASCII spaces (Zs) to U+0020, strip leading/trailing U+0020,
    # collapse sequences of more than one U+0020 to a single U+0020.
    s = _map_spaces_to_ascii(s)
    s = s.strip(" ")
    return _SPACE_RUN.sub(" ", s)


def username_case_mapped(s: str) -> Verdict:
    """RFC 8265 §3.3 UsernameCaseMapped enforce."""
    def apply_once(x: str) -> tuple[str | None, Verdict | None]:
        t = ucd18.width_map(x)
        t = ucd18.to_lowercase(t)
        t = ucd18.nfc(t)
        if has_rtl(t):
            ok, reason, cp = check_bidi(t)
            if not ok:
                return None, Verdict(False, None, reason, cp)
        return t, None

    t, err = apply_once(s)
    if err is not None:
        return err
    assert t is not None
    if not t:
        return Verdict(False, None, "empty", None)
    cls_v = identifier_class(t)
    if not cls_v.accepted:
        return cls_v
    # RFC 8264 §7 idempotence check: re-applying rules yields identical string.
    t2, err2 = apply_once(t)
    if err2 is not None or t2 != t:
        return Verdict(False, None, "not-idempotent", None)
    return Verdict(True, t)


def username_case_preserved(s: str) -> Verdict:
    """RFC 8265 §3.4 UsernameCasePreserved enforce."""
    def apply_once(x: str) -> tuple[str | None, Verdict | None]:
        t = ucd18.width_map(x)
        t = ucd18.nfc(t)
        if has_rtl(t):
            ok, reason, cp = check_bidi(t)
            if not ok:
                return None, Verdict(False, None, reason, cp)
        return t, None

    t, err = apply_once(s)
    if err is not None:
        return err
    assert t is not None
    if not t:
        return Verdict(False, None, "empty", None)
    cls_v = identifier_class(t)
    if not cls_v.accepted:
        return cls_v
    t2, err2 = apply_once(t)
    if err2 is not None or t2 != t:
        return Verdict(False, None, "not-idempotent", None)
    return Verdict(True, t)


def opaque_string(s: str) -> Verdict:
    """RFC 8265 §4.2 OpaqueString enforce."""
    t = _map_spaces_to_ascii(s)
    t = ucd18.nfc(t)
    if not t:
        return Verdict(False, None, "empty", None)
    return freeform_class(t)


def nickname_enforce(s: str) -> Verdict:
    """RFC 8266 §2.1 Nickname enforce (case-preserving, NFKC, idempotence loop)."""
    t = s
    for _ in range(4):
        prev = t
        t = _nickname_additional_map(t)
        t = ucd18.nfkc(t)
        if t == prev:
            break
    else:
        return Verdict(False, None, "not-idempotent", None)
    if not t:
        return Verdict(False, None, "empty", None)
    return freeform_class(t)


def nickname_compare(s: str) -> Verdict:
    """RFC 8266 §2.1 Nickname compare key (additional map -> toLowerCase -> NFKC, idempotent)."""
    t = s
    for _ in range(4):
        prev = t
        t = _nickname_additional_map(t)
        t = ucd18.to_lowercase(t)
        t = ucd18.nfkc(t)
        if t == prev:
            break
    else:
        return Verdict(False, None, "not-idempotent", None)
    if not t:
        return Verdict(False, None, "empty", None)
    return freeform_class(t)


PROFILES = {
    "IdentifierClass": identifier_class,
    "FreeformClass": freeform_class,
    "UsernameCaseMapped": username_case_mapped,
    "UsernameCasePreserved": username_case_preserved,
    "OpaqueString": opaque_string,
    "Nickname": nickname_enforce,
    "NicknameCompare": nickname_compare,
}
