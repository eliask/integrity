"""Test-only UTS #39 (rev 34 / Unicode 18.0.0) evaluator built from pinned data.

Implements:
- General Security Profile (IdentifierStatus.txt == Allowed)
- Restriction-Level Detection (§5.2: ASCII-Only, Single-Script, Highly Restrictive,
  Moderately Restrictive, Minimally Restrictive, Unrestricted)
- internalSkeleton (§4: NFD, remove Default_Ignorable_Code_Point, confusables map, NFD)
- raw_skeleton (without Default_Ignorable removal, for comparison)
"""

import ucd18

# UAX #31 Table 5 Recommended Scripts (Unicode 18.0.0).
# Derived from IdentifierType.txt == Recommended over letters; confirmed explicitly here.
RECOMMENDED_SCRIPTS = frozenset((
    "Arabic", "Armenian", "Bengali", "Bopomofo", "Cyrillic", "Devanagari",
    "Ethiopic", "Georgian", "Greek", "Gujarati", "Gurmukhi", "Han", "Hangul",
    "Hebrew", "Hiragana", "Kannada", "Katakana", "Khmer", "Lao", "Latin",
    "Malayalam", "Myanmar", "Oriya", "Sinhala", "Tamil", "Telugu", "Thaana",
    "Thai", "Tibetan",
))

# UTS #39 §5.2 Highly Restrictive script sets (besides Single-Script).
HIGHLY_RESTRICTIVE_SETS = (
    frozenset(("Latin", "Han", "Hiragana", "Katakana")),  # Latn + Jpan
    frozenset(("Latin", "Han", "Bopomofo")),              # Latn + Hanb
    frozenset(("Latin", "Han", "Hangul")),                # Latn + Kore
)


def is_identifier_allowed_char(cp: int) -> bool:
    return cp in ucd18.uts39_identifier_status()


def is_identifier_allowed(s: str) -> tuple[bool, int | None]:
    """General Security Profile: True iff every code point is Allowed in IdentifierStatus.txt."""
    allowed = ucd18.uts39_identifier_status()
    for ch in s:
        cp = ord(ch)
        if cp not in allowed:
            return False, cp
    return True, None


def _augmented_script_set(cp: int) -> frozenset[str]:
    """UTS #39 §5.1 augmented Script_Extensions."""
    ext = ucd18.script_extensions(cp)
    if ext == frozenset(("Common",)) or ext == frozenset(("Inherited",)):
        return frozenset()  # ALL sentinel represented as empty set (ignored in intersection)
    s = set(ext)
    if "Han" in s:
        s.add("Hanb")
        s.add("Jpan")
        s.add("Kore")
    if "Hiragana" in s or "Katakana" in s:
        s.add("Jpan")
    if "Bopomofo" in s:
        s.add("Hanb")
    if "Hangul" in s:
        s.add("Kore")
    return frozenset(s)


def _resolved_script_set(s: str) -> frozenset[str] | None:
    """Intersect augmented script sets of all characters. Returns None for ALL (no concrete script)."""
    acc = None
    for ch in s:
        aug = _augmented_script_set(ord(ch))
        if not aug:
            continue
        if acc is None:
            acc = set(aug)
        else:
            acc &= aug
            if not acc:
                return frozenset()
    return None if acc is None else frozenset(acc)


def restriction_level(s: str) -> str:
    """UTS #39 rev 34 §5.2 Restriction-Level Detection.

    Returns one of: 'ASCII-Only', 'Single-Script', 'Highly Restrictive',
    'Moderately Restrictive', 'Minimally Restrictive', 'Unrestricted'.
    """
    allowed = ucd18.uts39_identifier_status()
    # Check Identifier Profile on NFC form (matching UTS #39 / unicode-security).
    nfc_s = ucd18.nfc(s)
    for ch in nfc_s:
        cp = ord(ch)
        if cp not in allowed:
            # Also check if all NFD components are Allowed? UTS #39 §5.2 says profile directly,
            # unicode-security checks char OR all NFD chars. Report exact IdentifierStatus check.
            return "Unrestricted"

    if all(ord(ch) <= 0x7F for ch in nfc_s):
        return "ASCII-Only"

    # Collect unique non-empty augmented script sets (SOSS).
    soss = set()
    for ch in nfc_s:
        aug = _augmented_script_set(ord(ch))
        if aug:
            soss.add(aug)

    if not soss:
        return "Single-Script"

    # Single-Script if intersection of all entries in SOSS is nonempty.
    inter = set.intersection(*(set(x) for x in soss))
    if inter:
        return "Single-Script"

    # Remove entries containing Latin.
    non_latin = [x for x in soss if "Latin" not in x]
    if not non_latin:
        return "Single-Script"

    # Highly Restrictive: covered by {Kore}, {Hanb}, or {Jpan}.
    for target in ("Kore", "Hanb", "Jpan"):
        if all(target in x for x in non_latin):
            return "Highly Restrictive"

    # Moderately Restrictive: intersection of non-Latin contains a Recommended script
    # other than Cyrillic or Greek (and note Cherokee is NOT Recommended in UAX #31 Table 5).
    nl_inter = set.intersection(*(set(x) for x in non_latin))
    if any(sc in RECOMMENDED_SCRIPTS and sc not in ("Cyrillic", "Greek") for sc in nl_inter):
        return "Moderately Restrictive"

    return "Minimally Restrictive"


def internal_skeleton(s: str) -> str:
    """UTS #39 rev 34 §4 internalSkeleton: NFD -> drop Default_Ignorable -> confusables -> NFD."""
    conf = ucd18.uts39_confusables()
    nfd_s = ucd18.nfd(s)
    mapped = []
    for ch in nfd_s:
        cp = ord(ch)
        if ucd18.has_core_prop(cp, "Default_Ignorable_Code_Point"):
            continue
        mapped.append(conf.get(cp, ch))
    return ucd18.nfd("".join(mapped))


def raw_skeleton(s: str) -> str:
    """Older skeleton definition (without dropping Default_Ignorable_Code_Point)."""
    conf = ucd18.uts39_confusables()
    nfd_s = ucd18.nfd(s)
    return ucd18.nfd("".join(conf.get(ord(ch), ch) for ch in nfd_s))


def confusable_stats() -> dict:
    conf = ucd18.uts39_confusables()
    target_chars = sum(len(v) for v in conf.values())
    multi = sum(1 for v in conf.values() if len(v) > 1)
    # Compact UTF-8 estimate: u32 source + u8 offset/len + UTF-8 target bytes.
    utf8_bytes = sum(len(v.encode("utf-8")) for v in conf.values())
    return {
        "entries": len(conf),
        "multi_char_targets": multi,
        "total_target_chars": target_chars,
        "utf8_target_bytes": utf8_bytes,
        "naive_table_bytes": len(conf) * 8 + utf8_bytes,
    }
