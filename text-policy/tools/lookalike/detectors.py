"""Whole-word lookalike detectors for Cyrillic and Greek words, in prose and in host names.

S         the word's UTS #39 skeleton is identifier-allowed Latin letters and marks;
S_strict  S, and every mark in the skeleton is one the word itself has;
S_chr     every letter is in Chromium's hand-made list of Latin-lookalike letters;
LD        Latin letters are more than half of the concrete-script letters of the rest of
          the unit (sentence, paragraph or field), the word left out;
D1        S and LD; D1_strict S_strict and LD; D1_chr S_chr and LD;
          _67 raises the Latin share to more than 67%, _L3 requires 3 letters or more;
D2        no CLDR 49 main exemplar alphabet of the word's script holds all its letters;
          D2aux adds the auxiliary exemplars; D2s is D2 and S.
For a host label, D1 is S under an ASCII top-level domain that is not a country domain
of a country using the label's script (CC_TLDS).
"""

import unicodedata

import lib

TARGET_SCRIPTS = ("Cyrillic", "Greek")
# Chromium's Latin-lookalike letters for each script, from kWholeScriptConfusables in
# components/url_formatter/spoof_checks/idn_spoof_checker.cc at 5a9061c7.
CHROMIUM_LOOKALIKE = {
    "Cyrillic": set("\u0430\u044b\u0441\u0501\u0435\u050d\u04bb\u0456\u044e\u043a\u0458\u04cf\u043c\u043e\u0440\u0517\u051b\u0455\u0442\u045f\u051d\u0445\u0443\u044a\u044c\u04bd\u043f\u0433\u0475\u0461"),
    "Greek": set("\u03b1\u03b9\u03ba\u03bd\u03c1\u03c5\u03c9\u03b7\u03bf\u03c4"),
}
# The country domains exempted for each script; Chromium exempts the first seven Cyrillic.
CC_TLDS = {
    "Cyrillic": {"bg", "by", "kz", "ru", "su", "ua", "uz", "mk", "rs", "kg", "mn", "tj", "ba", "me"},
    "Greek": {"gr", "cy"},
}
# Chromium's whole-script rule (IsLabelWholeScriptConfusableForScript), reimplemented with
# its country domains and kAllowedWholeScriptConfusableWords; any non-ASCII top-level
# domain stands in for one containing a letter of the script.
CHROMIUM_TLDS = {"Cyrillic": {"bg", "by", "kz", "ru", "su", "ua", "uz"}, "Greek": {"gr"}}
CHROMIUM_ALLOWED_WORDS = {
    "\u0441\u0435\u043a\u0441", "\u043a\u0430\u043a", "\u043a\u043e\u0441\u0430", "\u043a\u0443\u0440\u0441",
    "\u043f\u0430\u0440\u043a", "\u0442\u0430\u043a\u0438\u0439", "\u0443\u043a\u0440\u043e\u043f",
    "\u0441\u0430\u0445\u0430\u0440\u043e\u043a", "\u043f\u043e\u043a\u0440\u0430\u0441\u043a\u0430",
    "\u0442\u0435\u0430\u0442\u0440", "\u0430\u0441\u0442\u0440\u043e", "\u043f\u0445\u0443\u043a\u0435\u0442",
    "\u043c\u043e\u0442\u043e\u043a\u0430\u0440",
}
HOST_KEYS = ("S", "S_strict", "D1_no_exemption", "D1_cc", "D1_cc_strict", "D2", "D2s",
             "D3and_cc", "D3or_cc", "chromium_rule")


def word_script(word):
    """The target script a word is written in, or None: every letter has it in its
    Script_Extensions and at least one letter has it as its Script."""
    for sc in TARGET_SCRIPTS:
        if lib.single_script(word, sc) and any(lib.script(c) == sc for c in word if lib.is_letter(c)):
            return sc
    return None


def latin_share(text, skip):
    """(Latin share, count) of the concrete-script letters of text outside the span skip."""
    counts = {}
    for i, c in enumerate(text):
        if skip[0] <= i < skip[1] or not lib.is_letter(c):
            continue
        sc = lib.script(c)
        if sc not in lib.CONCRETE_IGNORED:
            counts[sc] = counts.get(sc, 0) + 1
    total = sum(counts.values())
    return (counts.get("Latin", 0) / total if total else 0.0), total


def analyse_word(text, start, word):
    """Detector verdicts for the target-script word at text[start:]; None for other words."""
    sc = word_script(word)
    if sc is None:
        return None
    s, sk = lib.skeleton_latin(word)
    own_marks = {c for c in unicodedata.normalize("NFD", word) if lib.is_mark(c)}
    s_strict = s and all(c in own_marks for c in sk if lib.is_mark(c))
    s_chr = all(c.lower() in CHROMIUM_LOOKALIKE[sc] for c in word if lib.is_letter(c))
    share, total = latin_share(text, (start, start + len(word)))
    ld = total > 0 and share > 0.5
    over67 = total > 0 and share > 0.67
    nletters = sum(1 for c in word if lib.is_letter(c))
    fit_main = lib.fitting_locales(word, sc, False)
    fit_aux = lib.fitting_locales(word, sc, True)
    return {
        "script": sc, "skeleton": sk, "nletters": nletters, "share": share, "fits": list(fit_main),
        "S": s, "S_strict": s_strict, "S_chr": s_chr, "LD": ld,
        "D1": s and ld, "D1_strict": s_strict and ld, "D1_chr": s_chr and ld,
        "D1_67": s and over67,
        "D1_67_L3": s and over67 and nletters >= 3,
        "D1_strict_67_L3": s_strict and over67 and nletters >= 3,
        "D1_chr_67_L3": s_chr and over67 and nletters >= 3,
        "D2": not fit_main, "D2aux": not fit_aux, "D2s": s and not fit_main,
        "D3and": s and ld and not fit_main, "D3or": (s and ld) or (s and not fit_main),
        "D3or_67_L3": (s and over67 and nletters >= 3) or (s and not fit_main),
    }


def decode_label(label):
    return label[4:].encode("ascii").decode("punycode") if label.startswith("xn--") else label


def host_verdicts(host):
    """Verdicts for a host name: each word of each label but the last, the top-level domain
    as context. None if a label does not decode."""
    try:
        labels = [decode_label(x) for x in host.lower().split(".")]
    except UnicodeError:
        return None
    tld = labels[-1]
    flags = dict.fromkeys(HOST_KEYS, False)
    out = {"host": ".".join(labels), "any_target": False, "flags": flags, "fits": []}
    for label in labels[:-1]:
        for start, w in lib.words(label):
            sc = word_script(w)
            if not sc:
                continue
            out["any_target"] = True
            a = analyse_word(label, start, w)
            expected = tld.isascii() and tld not in CC_TLDS[sc]
            letters = {c for c in label if lib.script(c) == sc}
            v = {
                "S": a["S"], "S_strict": a["S_strict"],
                "D1_no_exemption": a["S"] and tld.isascii(),
                "D1_cc": a["S"] and expected, "D1_cc_strict": a["S_strict"] and expected,
                "D2": a["D2"], "D2s": a["D2s"],
                "D3and_cc": a["S"] and expected and a["D2"],
                "D3or_cc": (a["S"] and expected) or a["D2s"],
                "chromium_rule": (letters <= CHROMIUM_LOOKALIKE[sc] and tld.isascii()
                                  and tld not in CHROMIUM_TLDS[sc] and label not in CHROMIUM_ALLOWED_WORDS),
            }
            for k in HOST_KEYS:
                flags[k] |= v[k]
            out["fits"].append(a["fits"])
    return out


def whole_script(v):
    """Every letter of the host's labels but the last is of one script, Cyrillic or Greek."""
    letters = [c for label in v["host"].split(".")[:-1] for c in label if lib.is_letter(c)]
    scripts = {lib.script(c) for c in letters}
    return len(scripts) == 1 and scripts <= set(TARGET_SCRIPTS)


def esc(s):
    """Every character other than printable ASCII as \\u{XXXX}."""
    return "".join(c if (c.isascii() and c.isprintable()) else f"\\u{{{ord(c):04X}}}" for c in s)
