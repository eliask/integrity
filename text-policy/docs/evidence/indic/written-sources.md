# Written sources for the contested Indic and Ol Chiki joiner spellings

Of seven contested Indic and Ol Chiki joiner spellings, only Marathi U+0905 U+200D U+0945 has a published source that says what it does (L2/07-255, written before Unicode 5.1 encoded U+0972). For a word-final virama + ZWNJ the sources support removal: the standard gives it no function there and the NLCI WinScript and Malar keyboard specifications delete it. No written source found documents the other five. A published source establishes "documented" only if it addresses the exact sequence in that script and says what it does; counts and general virama rules do not. Non-ASCII is written as U+XXXX.

## Summary

| Case | Verdict | Source |
| --- | --- | --- |
| Marathi U+0905 U+200D U+0945 | **Specific written source found** (historical; superseded by U+0972) | L2/07-255 p. 12 |
| Kannada virama + ZWJ + ZWNJ + consonant (and ZWNJ + ZWJ) | None found; the written sources that address it call it equivalent to virama + ZWNJ | TUS 18 12.8; L2/04-279; Open Kannada profile |
| Word-final virama + ZWNJ (Kannada, Malayalam, Odia, Telugu, Bengali, Devanagari incl. Marathi, Hindi, Nepali) | **Removal supported**: no function found; keyboard specifications delete it | TUS 18 12.1; Keyman NLCI WinScript and Malar keyboards; L2/04-279; Open Kannada profile |
| Malayalam chillu + ZWNJ (before a letter, at a word end) | None found | TUS 18 12.9; L2/14-113 (PRI 263); Mozhi layout |
| Sinhala ZWNJ after a vowel sign, single or repeated (sin_Sinh dev 428, dev 697, devtest 698) | None found | SLS 1134:2004 (L2/04-131); L2/04-279 note 10; TUS 18 13.2 |
| Telugu virama + U+200B + consonant | None found | TUS 18 12.7 and 23.2; L2/04-279 |
| Ol Chiki ZWNJ inside a word / at a word end | None found | TUS 18 13.10; L2/05-243R |

## Marathi U+0905 U+200D U+0945

- **L2/07-255**, Swaran Lata (CDAC GIST, Government of India), "Remarks on the use of ZWJ & ZWNJ in the Brahmi and Perso-Arabic families", 2007-08-03, PDF page 12, section MARATHI: "The following words require ZWNJ & ZWJ so that they appear in the proper form", with the word written in Mangal and coded `0905+200D+0945+092A+094D+0932+0947+091F` ("A+SIGN CANDRA E+PA+SIGN VIRAMA+LA+SIGN E+TTA"), shown against the wrong rendering without the joiner. [L2/07-255 p. 12](https://www.unicode.org/L2/L2007/07255-remarks-zwj-zwnj.pdf#page=12) (SHA-256 `c2116961785fb64e799f3d155ab4b1d18848eb46d6cd72779cd25a41ee87cf11`). This is the exact sequence, in Marathi, with its purpose (display of the candra A vowel).
- **Context it supports:** U+0905 U+200D U+0945 as the independent vowel /ae/ (English "a" in "apple") at the start of a word, before a consonant. The source gives one word; it says nothing about other positions.
- **What supersedes it:** L2/07-133 (WG2 N2809, 2007-04-20, Unicode Consortium), "Proposal to Encode Devanagari Letter Candra A": the Government of India asked for this text element; the proposal chose an atomic character over the sequence <0905, 0945> and asked for urgency "to avoid the creation of data with incorrect encoding". [L2/07-133](https://www.unicode.org/L2/L2007/07133-chandra-a.pdf) (SHA-256 `bcd9fe5b1345967341d8f71cd4c01d1198a0b04a3df907df42ff5eba8828fcdf`). WG2 N3225 (ballot disposition, section T.2) repeats this. U+0972 DEVANAGARI LETTER CANDRA A arrived in Unicode 5.1.
- **TUS 18, section 12.1, Table 12-1 "Devanagari Vowel Letters":** for U+0972 "Use" U+0972, "Do Not Use" <0905, 0945>. The ZWJ form is not listed in that column (Table 12-2 does list ZWJ forms for consonants), and TUS gives no legacy-representation guidance for it, unlike the Malayalam legacy chillus (Table 12-43).
- **Verdict:** specific written source found. It is a contribution document from the Government of India's CDAC GIST, written while the vowel had no code point; the standard now prescribes U+0972. Implementing it as documented treats it like other pre-encoding representations; whether TUS's silence on the ZWJ form is enough is a policy decision, not a finding.

## Kannada virama + ZWJ + ZWNJ + letter (and ZWNJ + ZWJ, longer runs)

Searched: TUS 18 section 12.8 (whole section), section 12.1 rules; L2/04-279 (PRI 37); L2/01-037 (Government of Karnataka, 2001); L2/07-255; web searches for Nudi and KGP behaviour; Keyman `release/k/kannada_kgp`, `release/nlci/nlci_kannada_winscript`, `release/k/kannada_baraha_ime`.

- TUS 18 12.8 "Explicit Virama (Halant)": ZWNJ "is introduced immediately after the encoded dead consonant that is to be excluded from conjunct formation". Nothing on a ZWJ + ZWNJ pair.
- **L2/04-279**, Peter Constable, "Proposal on Clarification and Consolidation of the Function of ZERO WIDTH JOINER in Indic Scripts", 2004-06-30, p. 13-14 (adopted as the PRI 37 model): "For all Indic scripts, ZWNJ can be used in a sequence < C1, virama, ZWNJ, C2 > to explicitly restrict the display to the level-3 alternative, the overt halant form. No other function for ZWNJ is defined." [L2/04-279](https://www.unicode.org/L2/L2004/04279-zwj-indic.pdf) (SHA-256 `813823b099e1cfe8c7d8cdffa909cd2135fdeb85b490f5ed8e2fbb5345e58ff8`).
- L2/07-255 p. 4: "Similar use of ZWNJ/ZWJ is noticed in Kannada" (no sequence given).
- **Open Kannada normalization profile** (`openkannada/kannadi`, NORMALIZATION.md at commit `93fa0917d22a39df892bbe206a7bb3ce49f75ff9`, 2026-11-19; SHA-256 `79b528262a7254df3ea739a3b96d57fff3d3aec1c67704116911013890707e53`), rule C7: "Any run of joiners between a virama and a consonant becomes 1 ZWNJ"; its render check lists "ZWJ with ZWNJ in either order" between virama and consonant as rendering the same as virama + ZWNJ in 6 of 6 fonts (HarfBuzz 15.0.0). A community profile, not an orthographic authority, but it addresses the exact sequence and finds no distinct function.
- Keyman KGP layout (`release/k/kannada_kgp/source/kannada_kgp.kmn`, keyboards commit `4f5c68440d57f6df93837e12f9e29fd70b71874a`): `U+200D + 'F' > U+200C`, a second F replaces a ZWJ with a ZWNJ, so this layout never stores the pair; its comment says that elsewhere "a joiner would change nothing".
- **Verdict:** none found. The only written sources that address the run treat it as equivalent to virama + ZWNJ.

## Word-final virama + ZWNJ (Kannada, Malayalam, Odia, Telugu, Bengali, Devanagari)

Searched: TUS 18 chapter 12 (each script's virama section, "Explicit Virama", Malayalam candrakkala and chillu sections, Telugu rendering, Oriya); L2/04-279; L2/07-255 (whole); L2/01-037 (whole); L2/14-113; ICANN Malayalam root-zone LGR proposal; r12a Odia orthography notes; web searches for Odia, Nepali and Kannada practice; Keyman keyboards for every script.

- TUS 18: every documented ZWNJ after a virama is before a following consonant (12.1 Figure 12-4; 12.7 "used to prevent U+0C4D TELUGU SIGN VIRAMA from subscripting a following letter"; 12.8 as above; 12.9 "<C1, virama, ZWNJ, C2>"). No word-final use is described. A word-final dead consonant already shows its virama (12.1 "Dead Consonants"; 12.9 candrakkala, Table 12-38, spelled without ZWNJ).
- L2/04-279 p. 13: "No other function for ZWNJ is defined."
- **L2/07-255 pp. 2-3** (Oriya, Bangla, Assamese): an explicit halanta marks the unpronounced final consonant of an English loanword ("TABLE"); "the ZWNJ ensures that the root word to which a Halanta is added ... does not create a conjunct when a grammatical suffix is added". This is virama + ZWNJ + suffix consonant inside a word, already accepted as the documented explicit virama. It does not describe a ZWNJ before a space.
- **L2/01-037**, C. V. Srinatha Sastry for the Directorate of IT, Government of Karnataka, "Unicode for Kannada Script", 2001, sections 1.10 and 2.3: proposes U+200C as an "invisible consonant" that "can also be used to provide proper collation of the words containing dead consonants", and, for "words terminating with dead consonants", says U+200C "can be used appropriately in the pre-processor and collation algorithms". [L2/01-037](https://www.unicode.org/L2/L2001/01037-kannada.pdf) (SHA-256 `5328523a4b6e1cd4266ef5bc311c6bbc56057ea1a628423529186e5b838b2c8c`). A collation device in processing, not a spelling writers store; not adopted in TUS. Closest written lead for Kannada; does not establish the context.
- **ICANN Malayalam LGR proposal** (2019-04-22, section 3.6): ZWNJ prevents a conjunct "in a 2-word label, the first word ending in virama ... with the second word starting in a consonant" -- labels without spaces, so the next letter is a consonant; not a ZWNJ before a space. [ICANN Malayalam LGR](https://www.icann.org/en/system/files/files/proposal-malayalam-lgr-22apr19-en.pdf) (SHA-256 `e0d0fec7d2bea2b30bd3aac5bf1f446ce6683bee9d2129b240fa1c4258d12d96`).
- **r12a Odia notes**: "Word-final consonants without a following inherent vowel use the halant"; ZWNJ examples are all mid-word, with nothing on a ZWNJ after a word-final halanta. [r12a Odia notes](https://r12a.github.io/scripts/orya/or.html), read 2026-12-24
- **Keyboards (Keyman keyboards commit `4f5c68440d57f6df93837e12f9e29fd70b71874a`):**
  - NLCI WinScript layouts for Bengali, Devanagari, Gujarati, Gurmukhi, Kannada, Malayalam, Oriya, Tamil and Telugu, plus `kui_odia_winscript` and `lavanya`: `U+200C + any(WordFinalPunct) > index(WordFinalPunct, 2)`, where `WordFinalPunct` begins with a space (for example, `release/nlci/nlci_kannada_winscript/source/nlci_kannada_winscript.kmn` lines 84-87). Their X key types virama + ZWNJ after a consonant, and typing a space or punctuation next deletes the ZWNJ. The keyboard authors treat a word-final ZWNJ as something to remove.
  - Malar Malayalam, Malar Malayalam InScript, Malar Tirhuta: `U+200C + U+0020 > U+0020`.
  - KGP Kannada: the second f's ZWNJ is "written when that consonant comes" (`kannada_kgp.kmn` lines 45-55), so it never ends a word.
  - SIL Devanagari Typewriter: Shift+x types U+094D U+200C as one key; its help says "The ZWNJ is used when you want an explicit halant between the consonants". A typist who uses that key at a word end stores a trailing ZWNJ: a mechanism for the FLORES npi/san cases, not a function.
- **Open Kannada profile** (above), rule C8: a joiner "at the end ... of a word" is removed; its evidence section counts 313,136 word-final virama + ZWNJ in Kannada Wikipedia (1 November 2026 dump; for example, U+0C86 U+0CAB U+0CCD U+200C 6,978 times, U+0C85 U+0C82 U+0CA1 U+0CCD U+200C 3,004 times, both English loanwords "of" and "and"), "where they change nothing", against 5,776 joiner removals of all kinds in Kannada Wikisource. Widespread in one independently authored source, with no rendering function found.
- **Shaping and line breaking:** every word with a word-final virama + ZWNJ in FLORES-200 (333 distinct words with their following delimiter, in 275 sentences, Bengali, Devanagari, Kannada, Malayalam, Oriya and Telugu) and in the repository corpus's extracted values (1,661 distinct words in 4,148 values, also Myanmar, Newa and Sinhala) was shaped with and without the ZWNJ run by HarfBuzz 15.0.0 in every candidate font that covers all of the word's characters: Noto Sans and Noto Serif for the script and FreeSerif, at least two fonts per word except one Newa word in Noto Sans Newa alone. Glyph IDs, advances, offsets and cluster boundaries were identical in every word and font, with the ZWNJ's own invisible glyph left out, and the UAX #14 line-break opportunities of all 4,423 texts were identical (ICU4X 2.4): U+200C has Line_Break class CM, which attaches to the character before it.
- **Verdict:** no function found, and written sources for its removal. TUS 18 12.1, "Dead Consonants", defines a dead consonant as "a consonant letter followed by a virama" whose default rendering positions the virama "as a combining mark bound to the consonant letterform"; conjuncts form "only in the context of a consonant cluster", one or more dead consonants "followed by a normal, live consonant letter", which a word end does not have. The NLCI WinScript keyboards for Bengali, Devanagari, Gujarati, Gurmukhi, Kannada, Malayalam, Oriya, Tamil and Telugu replace a ZWNJ followed by a space or punctuation with that character (`U+200C + any(WordFinalPunct) > index(WordFinalPunct, 2)`, for example `release/nlci/nlci_kannada_winscript/source/nlci_kannada_winscript.kmn` lines 86-87), and the Malar Malayalam, Malar Malayalam InScript and Malar Tirhuta keyboards do the same before a space (`U+200C + U+0020 > U+0020`, `release/m/malar_malayalam/source/malar_malayalam.kmn` line 311), all at keyboards commit 4f5c68440d57f6df93837e12f9e29fd70b71874a. `prose@1` and `label@1` remove it as paste debris; `source@1` refuses it. The occurrence counts above, and those on the independent-sources page, stay as evidence of how widespread it is.

## Malayalam chillu + ZWNJ (before a letter; at a word end)

Searched: TUS 18 12.9 (Chillu Forms, Legacy Chillu Sequences, Special Cases Involving rra, Dot Reph); L2/07-057 (Kerala workshop report, 2007); L2/13-219 and L2/14-113 (PRI 263 background); ICANN Malayalam LGR; Keyman Mozhi, Malar, NLCI Malayalam.

- TUS 18 12.9: chillus are atomic dead consonants; "In Malayalam language text, chillu forms never start a word"; conjuncts with chillus use the virama. No ZWNJ after an encoded chillu.
- **L2/14-113** (PRI 263 background, 2014), section 9: "Today only two type of joiner usages exists in Malayalam: <Consonant, Virama, ZWJ> for the chillus; <Consonant, Virama, ZWNJ, Consonant> for the visible virama." [L2/14-113](https://unicode.org/L2/L2014/14113-pri263-malayalam.pdf) (SHA-256 `08a1408fc0de1f072be4a1b6afee8f0e73e92557a9131ae7caacab10e02b2838`).
- Mozhi layout (`release/m/mozhi_malayalam/assets/layout.md`, "Joiners"): shows how to type U+0D7B U+200C U+0D4D U+0D30 and U+0D7B U+200B U+0D46 as examples of typing joiners; no purpose stated, and not the FLORES construction (chillu + ZWNJ + letter).
- **Verdict:** none found. A ZWNJ after an encoded chillu cannot inherit the evidence for the legacy <virama, ZWJ> chillus.

## Sinhala ZWNJ after a vowel sign (single or repeated)

The FLORES words: U+0DB1 U+0DD0 U+200C U+200C U+0D9F U+0DD9 U+0DB1 U+0DC4 U+0DD2 U+0DBB (dev 428, devtest 698; three U+200C in another devtest 698 occurrence) and U+0DB6 U+0DDC U+200C U+0DC4 U+0DDD (dev 697): ZWNJ after vowel signs U+0DD0 and U+0DDC, before a consonant.

Searched: TUS 18 13.2 Sinhala (virama, consonant forms, touching letters); SLS 1134:2004 draft (L2/04-131), sections 5.4-5.8; L2/04-279 note 10; Everson's ISO 10646 to SLS 1134 mapping page.

- **SLS 1134:2004** (Sri Lanka Standards Institution, second revision; L2/04-131): ZWNJ is used only for a vowel sign with no consonant ("200C 0DCF"), a stand-alone yansaya ("200C 0DCA 200D 0DBA"), a stand-alone repaya ("0DBB 0DCA 200D 200C") and yansaya with repaya. Nothing on ZWNJ after a vowel sign before a consonant, single or repeated. [L2/04-131](https://www.unicode.org/L2/L2004/04131-sls1134.pdf) (SHA-256 `6f1b45136f2a56490fa5e8221bfa7318881e6d5e921acc002b2fe27150e9502f`).
- TUS 18 13.2: joiners described only with the al-lakuna (U+0DCA).
- **Verdict:** none found. Repetition has no written support at all.

## Telugu virama + U+200B + consonant

Searched: TUS 18 12.7 (whole) and 23.2 "Zero Width Space"; L2/04-279; web searches for L2 documents and Telugu input tools.

- TUS 18 12.7: the documented way to keep the virama visible before a consonant is U+200C ("used to prevent U+0C4D TELUGU SIGN VIRAMA from subscripting a following letter").
- TUS 18 23.2: U+200B indicates a word or line break opportunity, for scripts written without spaces; Telugu is written with spaces.
- **Verdict:** none found. No written source uses U+200B in Telugu for any purpose.

## Ol Chiki ZWNJ (inside a word; at a word end)

Searched: TUS 18 13.10 (whole); L2/05-243R (WG2 N2984R, Everson, final Ol Chiki proposal, 2005-09-21); L2/02-422 (WG2 N2505, 2002); Keyman keyboards (no Ol Chiki layout in the release tree; `experimental/s/santali_latin` is Latin script).

- TUS 18 13.10: Ol Chiki "has none of the structural properties of the abugidas"; "Ligatures are not a normal feature of printed Ol Chiki", except handwriting and script-font ligatures with U+1C7D AHAD.
- L2/05-243R, "Glyph variants": letters that combine with AHAD ligate with it in handwriting fonts; "Should such be required, ZWJ could be used for force them". No ZWNJ use. [L2/05-243R](https://www.unicode.org/L2/L2005/05243r-n2984-ol-chiki.pdf) (SHA-256 `fb04ec4fa6b390ed9e5e4fc594fe33484ddb33ec548a28540c453326f47019fc`).
- The FLORES Ol Chiki ZWNJs do not stand next to U+1C7D (preceding letters: LAA 6, OTT 4, LE 4, AAM 3, ...), so they are not the AHAD ligature case either way.
- **Verdict:** none found.

## Documents read

| Document | URL | SHA-256 |
| --- | --- | --- |
| L2/07-255 CDAC GIST, ZWJ/ZWNJ remarks, 2007 | [PDF](https://www.unicode.org/L2/L2007/07255-remarks-zwj-zwnj.pdf) | `c2116961785fb64e799f3d155ab4b1d18848eb46d6cd72779cd25a41ee87cf11` |
| L2/07-133 Candra A proposal, 2007 | [PDF](https://www.unicode.org/L2/L2007/07133-chandra-a.pdf) | `bcd9fe5b1345967341d8f71cd4c01d1198a0b04a3df907df42ff5eba8828fcdf` |
| WG2 N3225 ballot disposition | [PDF](https://www.unicode.org/wg2/docs/n3225.pdf) | `9fda70c2657637158aae54c17155343ce2d394c1c9cc0a2961acbd22d3de962c` |
| L2/04-279 ZWJ in Indic scripts (PRI 37), 2004 | [PDF](https://www.unicode.org/L2/L2004/04279-zwj-indic.pdf) | `813823b099e1cfe8c7d8cdffa909cd2135fdeb85b490f5ed8e2fbb5345e58ff8` |
| L2/01-037 Kannada, Government of Karnataka, 2001 | [PDF](https://www.unicode.org/L2/L2001/01037-kannada.pdf) | `5328523a4b6e1cd4266ef5bc311c6bbc56057ea1a628423529186e5b838b2c8c` |
| L2/04-131 SLS 1134:2004 draft | [PDF](https://www.unicode.org/L2/L2004/04131-sls1134.pdf) | `6f1b45136f2a56490fa5e8221bfa7318881e6d5e921acc002b2fe27150e9502f` |
| L2/07-057 Kerala workshop report, 2007 | [PDF](https://www.unicode.org/L2/L2007/07057-kerala-workshop.pdf) | `7dbf28bcc2736f1bafece4822a3a63d35d5b61f2d80624fa1c294155a175b7b7` |
| L2/13-219 Malayalam conjunct selection | [PDF](https://www.unicode.org/L2/L2013/13219-malayalam-conjunct.pdf) | `64b6ba202054e184866838777b6f69387ad88a96476380c0a355bf3b8edea618` |
| L2/14-113 PRI 263 Malayalam background | [PDF](https://unicode.org/L2/L2014/14113-pri263-malayalam.pdf) | `08a1408fc0de1f072be4a1b6afee8f0e73e92557a9131ae7caacab10e02b2838` |
| ICANN Malayalam LGR proposal, 2019 | [PDF](https://www.icann.org/en/system/files/files/proposal-malayalam-lgr-22apr19-en.pdf) | `e0d0fec7d2bea2b30bd3aac5bf1f446ce6683bee9d2129b240fa1c4258d12d96` |
| L2/05-243R Ol Chiki final proposal, 2005 | [PDF](https://www.unicode.org/L2/L2005/05243r-n2984-ol-chiki.pdf) | `fb04ec4fa6b390ed9e5e4fc594fe33484ddb33ec548a28540c453326f47019fc` |
| L2/02-422 Ol Chiki proposal, 2002 | [PDF](https://www.unicode.org/L2/L2002/02422-n2505-olchiki.pdf) | `438ce9be3068ac5c793fedb9e3e7bcf05486e8746a930abe809ec03728f035d2` |
| Open Kannada NORMALIZATION.md | [NORMALIZATION.md](https://github.com/openkannada/kannadi/blob/93fa0917d22a39df892bbe206a7bb3ce49f75ff9/NORMALIZATION.md) | `79b528262a7254df3ea739a3b96d57fff3d3aec1c67704116911013890707e53` |
| TUS 18 chapters 12, 13, 23 | [Unicode 18.0.0 core-spec](https://www.unicode.org/versions/Unicode18.0.0/core-spec/) | text extracted from the HTML chapters |
| Keyman keyboards | [keyboards](https://github.com/keymanapp/keyboards/tree/4f5c68440d57f6df93837e12f9e29fd70b71874a) | `4f5c68440d57f6df93837e12f9e29fd70b71874a` |

Not read: the ACM paper [Building a Public Domain Voice Database for Odia](https://dl.acm.org/doi/fullHtml/10.1145/3487553.3524931) could not be fetched (HTTP 403), so Odia loanword joiner behavior in that paper remains unverified.


## RFC 5892 CONTEXTJ (considered)

[RFC 5892 Appendix A](https://www.rfc-editor.org/rfc/rfc5892#appendix-A) defines the IDNA2008 and PRECIS contextual joiner rules for U+200C ZERO WIDTH NON-JOINER (rule A.1) and U+200D ZERO WIDTH JOINER (rule A.2).

- **Rule A.1 (U+200C):** allows U+200C whenever `Canonical_Combining_Class(Before(cp)) == Virama` (9), or when it matches `(Joining_Type:{L,D})(Joining_Type:T)* U+200C (Joining_Type:T)*(Joining_Type:{R,D})`. Because the virama branch places no condition on what follows U+200C, it permits word-final virama + ZWNJ (and virama + ZWNJ + ZWJ, or virama + ZWNJ before a combining mark) only by omission, and says nothing about any function at a word end.
- **Rule A.2 (U+200D):** allows U+200D only when `Canonical_Combining_Class(Before(cp)) == Virama` (9), with no lookahead. It therefore permits virama + ZWJ + ZWNJ (the unresolved Kannada pair) by omission, while rejecting pre-virama ZWJ (Bengali ra-phala, TUS 18 12.2), Marathi U+0905 U+200D U+0945 (L2/07-255), Arabic joining-form ZWJ, Hebrew meteg ZWJ, and emoji ZWJ sequences.
- **Measured on FLORES-200 `dev` (4,870 U+200C/U+200D occurrences in 203,388 sentences):** RFC 5892 A.1 accepts 183 word-final virama + ZWNJ occurrences (179 deleted by `prose@1` and refused by `source@1`; 4 refused by both), 1 virama + ZWNJ + ZWJ (`kan_Knda/0130`), and 56 virama + ZWJ + ZWNJ (`kan_Knda/0059` and similar, accepted by A.2). Conversely, A.1 rejects 12 Arabic-script ZWNJ occurrences after a right-joining letter (`ace_Arab/0154`), and A.2 rejects 11 Marathi U+0905 U+200D U+0945 occurrences (`mar_Deva/0024`), 3 Bengali pre-virama ZWJ occurrences (`ben_Beng/0807`), and 1 Pashto word-initial ZWJ (`pbt_Arab/0531`). See the [standards parity comparison](../standards/parity.md#rfc-5892-contextj-and-joiner-contexts).
- **Verdict:** not a written source establishing a word-end function for virama + ZWNJ. Rule A.1 is permissive after any virama because it omits a following-character check.
