# When lookalike detectors get ordinary text wrong

Many ordinary Cyrillic and Greek words are spelled only with letters that look Latin, so no detector tested here can tell a spoof from a real word by the word and the text around it. A rule that flags such words in mostly Latin text flagged 932 of the 7,828 Cyrillic and Greek words quoted in Simple English Wikipedia; limited to longer words it still flagged 70, and none of them was an attack. Warn about a whole-word lookalike only where the destination says which script to expect. In a parsed host name, use rule D1 below: warn when the host has an ASCII top-level domain that is not a country domain of the label's script, show the decoded name, and do not block. In other fields, limit the repertoire to the scripts the field expects.

Browsers change their rules; these results describe the mechanisms tested, not any browser's current policy. [Reproduce](#reproduce)

## Terms and detectors

- A **whole-word lookalike** is a word written entirely in one script that reads as a word in another, such as `\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}`: five Cyrillic letters that read as "apple".
- The **UTS #39 skeleton** is a word's spelling for comparison. It is made by decomposing the word (NFD), replacing each character with the prototype that Unicode's `confusables.txt` lists for it, and decomposing again. Strings that look alike have the same skeleton. The Russian word `\u{0441}\u{043E}\u{0440}`, "litter", has the skeleton `cop`.
- **CLDR exemplars** are the letters that the Unicode Common Locale Data Repository lists for writing each language. The main set covers ordinary words; an auxiliary set adds letters of loanwords and foreign names.
- A **ccTLD** is a two-letter country-code top-level domain, such as `.ru` or `.gr`.
- A **target word** is a run of letters and marks whose letters can all be used in Cyrillic, or all in Greek, and at least one of which belongs to that script. Only target words are tested.

| Detector | Flags a target word when |
| --- | --- |
| S | its skeleton contains only combining marks and Latin letters that UTS #39 allows in identifiers |
| S strict | S, and the skeleton contains no mark that the word lacks; `\u{04E9}`, whose skeleton is `o` followed by U+0335, fails |
| Chromium letter list | every letter is in Chromium's hand-made list of Latin-lookalike letters for that script |
| Latin-dominant | after the word is left out, more than half the letters of its sentence, paragraph or field are Latin; letters of the Common and Inherited scripts are not counted |
| D1, in prose | S, and Latin-dominant |
| D1, in a host name | S, and the top-level domain is ASCII and not a ccTLD of a country that uses the script: bg, by, kz, ru, su, ua, uz, mk, rs, kg, mn, tj, ba or me for Cyrillic; gr or cy for Greek |
| D2 | none of the CLDR 49 main exemplar sets for the script holds every letter; there are 23 Cyrillic sets and 2 Greek ones |

D1 strict uses S strict. "3+ letters, over 67% Latin" adds both conditions to D1.

## How each mechanism fails

FLORES-200 is a set of edited translations: its 409,836 dev and devtest sentences in 204 language varieties contain 500,968 target words. The Simple English Wikipedia set is the 2,842 paragraphs, out of 3,548,187, that contain a target word; together they have 7,828 target words.

- **Skeleton alone (S)**
  - **What goes wrong.** Ordinary Cyrillic and Greek words have Latin skeletons
  - **Evidence.** 29,047 of 500,968 FLORES-200 words (S strict: 26,826). By variety, from 365 of 33,582 words in Kyrgyz to 5,304 of 39,682 in Serbian. Chromium's letter list in place of the skeleton flags 52,489
- **Surrounding Latin majority (D1)**
  - **What goes wrong.** Quoted words, native names, abbreviations and Greek letters used as symbols all sit in Latin text
  - **Evidence.** 932 of 7,828 Wikipedia words (D1 strict: 787), 791 of them a single letter. A field with no text around the word gives the rule nothing to go on: it flags 0 of 673 generated spoofs written alone
- **Minimum word length**
  - **What goes wrong.** Drops the one-letter symbols and keeps the quoted words
  - **Evidence.** With 3+ letters and over 67% Latin: 70 of 7,828 (strict: 53), all quoted words, names and abbreviations, such as `\u{041A}\u{0443}\u{0440}\u{0441}` in a Russian book title
- **CLDR alphabet consistency (D2)**
  - **What goes wrong.** Real lookalikes fit a real alphabet, and gaps in the exemplar data flag ordinary text
  - **Evidence.** 3 of 4 named spoofs fit an alphabet. Of 673 generated spellings, 185 fit one, and 0 of 40 spelled with Russian letters are flagged. 192 of 7,828 Wikipedia words are flagged: Church Slavonic, historic Cyrillic letters and polytonic Greek. CLDR 49's polytonic Greek set lacks U+1F40, U+1F41, U+1F45 and U+1FE5
- **Parsed host context (D1 in a host name)**
  - **What goes wrong.** Catches spoofs whose skeleton is plain Latin and misses the other kinds
  - **Evidence.** 11 of 65 hosts that Chromium's tests treat as unsafe. It misses `\u{043C}\u{0435}\u{0445}\u{0441}`, "mexc", because `\u{043C}` maps to U+028D, which is not an identifier letter
- **Restricted repertoire**
  - **What goes wrong.** Keeps other scripts out, but cannot tell a word from a lookalike inside the allowed script
  - **Evidence.** A field limited to identifier-allowed Cyrillic letters admits 354 of the 673 generated spellings, all 40 spelled with Russian letters, and ordinary words such as `\u{0441}\u{043E}\u{0440}`

The generated spellings are the 673 English words of 3+ letters from FLORES-200's English dev text that can be written entirely with Cyrillic letters whose `confusables.txt` prototype is the Latin letter. Russian letters were preferred where there was a choice. 40 of these words can be spelled with Russian letters alone, such as `\u{0440}\u{0430}\u{0443}` for "pay" and `\u{0441}\u{043E}\u{0440}\u{0443}` for "copy". The 185 spellings that D2 passes fit Macedonian most often (92), then Adyghe, Chechen and Kabardian (89 each) and Kazakh (82). For Greek there are 23 such words: D1 catches all 23 in a Latin sentence, and D2 catches 19.

## Why a low count on translated text misleads

D1 flags 4 of the 500,968 target words in FLORES-200, but 932 of the 7,828 in the Wikipedia paragraphs. A translation corpus keeps each language in its own sentences: only 2,157 of its 26,120 sentences with a target word contain any Latin letter. The Wikipedia paragraphs were selected because they quote Cyrillic or Greek inside English. They show how the rule fails; they do not say how often a given field will see such text. Any field that accepts encyclopedic, scholarly or multilingual prose gets text of the second kind, so a low count on translations gives false assurance.

The 4 FLORES-200 words:

- Three are `\u{03B9}`, GREEK SMALL LETTER IOTA, typed in Kabiye text for U+0269 LATIN SMALL LETTER IOTA (kbp_Latn.devtest:556, 557 and 566). After a hyphen it stands alone as a one-letter Greek word. These are real lookalikes, but not attacks.
- One is the Bulgarian verb `\u{0435}`, "is", in a short sentence whose other letters are 64.8% Latin because it names the taxa Hesperonychus leucops and Dromaeosauridae (bul_Cyrl.dev:82).

D2 flags one FLORES-200 word, `\u{0511}` CYRILLIC SMALL LETTER REVERSED ZE, typed in Akan text for U+025B LATIN SMALL LETTER OPEN E (aka_Latn.devtest:197).

Of the Wikipedia words that D1 flags, none is an attack:

- 515 of the 791 one-letter words are Greek letters, mostly used as symbols: `\u{03B1}` appears 133 times, `\u{03B2}` 95, `\u{03C3}` 58, `\u{03B8}` 57 and `\u{03B3}` 41. The Cyrillic ones include letters named in articles about alphabets, and initials and prepositions in quotations. Some are slips, where a writer typed a Cyrillic letter for a Latin one: `\u{0430}` for the article "a" (simplewiki:314159:p2) and `\u{0443}` for the variable y (simplewiki:436664:p8).
- Of the 141 words of two letters or more, two are slips that stand for English words: `\u{041D}\u{0435}` for "He" (simplewiki:208610:p0) and `\u{0399}\u{0399}` for the numeral II (simplewiki:701221:p0). One, `\u{0441}\u{043E}`, is a stray Cyrillic word in an English sentence (simplewiki:135553:p5). The other 138 are quoted words, names, abbreviations and letters under discussion.

A slip is a lookalike that a writer may want to fix. A rule in prose cannot tell a slip from a quotation, though, so the most it can usefully do is warn.

## The host rule on published spoofs

In a host name, the top-level domain supplies the expectation that prose lacks. D1 compares the label's skeleton with Latin and takes the domain into account. On published test sets:

| Test set | D1 | D1 strict |
| --- | --- | --- |
| Named public spoofs, as hosts under .com | 4/4 | 4/4 |
| Chromium unsafe test hosts with a Latin skeleton | 11/11 | 9/11 |
| Hu et al. category 3, whole-script Cyrillic, with a Latin skeleton under an ASCII TLD | 146/146 | 62/146 |
| Hu et al. category 6, unmixed Cyrillic or Greek letters, same selection | 55/55 | 35/55 |
| Hu et al. category 9, whole-script lookalikes of top domains, same selection | 9/9 | 4/9 |
| Hu et al. categories 1, 5 and 7, the whole-script Cyrillic or Greek labels in them, same selection | 14/14 | 14/14 |

These are selected subsets. Each holds only labels with a Latin skeleton under an ASCII top-level domain, and none is under an exempt ccTLD, so D1 catches every one. What the table measures is how much the strict skeleton gives up. Use the plain skeleton for an advisory warning. The strict one misses 2 of 11 Chromium cases and 84 of 146 in category 3. On the 22 legitimate Chromium test hosts, S and S strict match the same 9 labels before the domain is considered, so strictness bought nothing measurable.

Limits:

- **D1 is not a general domain-spoof detector.** Of the 65 unsafe Chromium test hosts whose label is written entirely in Cyrillic or Greek, D1 catches 11. Chromium blocks the other 54 with other checks, such as comparing the skeleton against a list of top domains and refusing letters that look like digits. Those labels have skeletons outside Latin: `\u{043C}` maps to U+028D, `\u{03BA}` to U+0138, and `\u{044E}` has no mapping, so `\u{0441}\u{044E}` keeps a Cyrillic skeleton.
- **Zero false warnings on 22 legitimate hosts is far too small a sample for a blocking rule.** D1 flags none of Chromium's 22 legitimate test hosts. Without the ccTLD exemption it flags 4: `\u{0455}\u{0441}\u{043E}\u{0440}\u{0435}.ru` and three variants of it, which Chromium allows. A blocking rule needs a much larger set of legitimate Cyrillic and Greek host names, including ones under `.com` and other generic domains, with each disagreement reviewed by hand.
- **A ccTLD exemption is an expectation, not trust.** Under `.ru`, D1 says nothing about `\u{0455}\u{0441}\u{043E}\u{0440}\u{0435}`, which reads as "scope". UTS #39 gives the same example the other way around: `\u{0441}\u{0456}\u{0433}\u{0441}\u{04C0}\u{0435}` is appropriate under `.\u{0440}\u{0444}` and suspect under `.com`. Keep comparisons against protected names, such as your own brands, independent of the ccTLD rule.

A warning should show the decoded label, its skeleton as the comparison spelling, the complete host and the reason. D2 is no substitute: it catches only 1 of the 4 named spoofs. `\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}` fits the Adyghe, Chechen and Kabardian alphabets. `\u{04BB}\u{0435}\u{0433}\u{0435}` fits Azerbaijani, Bashkir, Buryat, Kazakh and Tatar. `\u{0455}\u{0441}\u{043E}\u{0440}\u{0435}` fits Macedonian.

text-policy has no whole-word lookalike rule for these reasons. `mixed-script-words@1` refuses words that mix scripts, which is a different question, and writing-system packs limit a field to the scripts it expects. [Mixed-script words](policies.md#mixed-script-words) · [Writing-system packs](policies.md#writing-system-packs)

## Reproduce

The scripts read every input from a cache keyed by SHA-256 and check each file before using it. The data is not kept in this repository. These commands need a checkout of the repository, which holds the scripts; the packaged documentation does not. Run them from its root; the first two need the network:

```sh
uv run --no-project python -I text-policy/tools/corpus/fetch.py
uv run --no-project python -I text-policy/tools/lookalike/fetch.py
uv run --offline --no-project --python 3.14 --with pyarrow==27.0.0 \
    --with openpyxl==3.1.5 --with et-xmlfile==2.0.0 \
    python -I text-policy/tools/lookalike/measure.py
```

`measure.py` writes [summary.json](evidence/lookalike/summary.json), which every count on this page comes from, measured on 2026-12-24 on pinned inputs. It also writes [wikipedia-hits.tsv](evidence/lookalike/wikipedia-hits.tsv), which lists each Wikipedia word that D1 flags with two letters or more and each word that D2 flags, with an excerpt. The one-letter words are counted by letter in `summary.json`. The full hit records go to `target/lookalike/work/`. Python 3.14 is pinned because Python's `unicodedata`, which provides normalization and letter categories, is at Unicode 16.0.0 in that version. Scripts and identifier status come from the repository's Unicode 18.0.0 data. [measure.py](../tools/lookalike/measure.py) · [detectors.py](../tools/lookalike/detectors.py) · [lib.py](../tools/lookalike/lib.py) · [Pinned sources](../tools/lookalike/sources.toml)

- [FLORES-200](https://github.com/facebookresearch/flores/blob/a6c830c6e1051fb4ac1a44b32358f00463f332bd/flores200/README.md) dev and devtest archive. Pinned at: [corpus sources](../tools/corpus/sources.toml). SHA-256: `b8b0b76783024b85797e5cc75064eb83fc5288b41e9654dabc7be6ae944011f6`.
- [UTS #39 data 18.0.0](https://www.unicode.org/Public/security/latest/uts39-data-18.0.0.zip): `confusables.txt`. Pinned at: release 18.0.0, served from `latest/`. SHA-256: `57a61dc4cf2fcd01d88b23cbcfec9a610dffbeb0b8a750b58b68ce26a6618d48`.
- [CLDR 49 common data](https://www.unicode.org/Public/cldr/49/cldr-common-49.zip): exemplar characters. Pinned at: release 49. SHA-256: `78403d8d6fb1fed6e208bf9001bf5be00bb5abfd9f8110dae062bf49309d6a89`.
- [Chromium `idn_spoof_checker_unittest.cc`](https://github.com/chromium/chromium/blob/5a9061c727e8ca1256eaf26e5eb5c5a04bbc5337/components/url_formatter/spoof_checks/idn_spoof_checker_unittest.cc). Pinned at: `5a9061c727e8ca1256eaf26e5eb5c5a04bbc5337`. SHA-256: `c68c8d1c311a02fd527b1bce98b409d07358d5e69734f4a95f2004680b322292`.
- [IDN_Testing `testcases.xlsx`](https://github.com/stevetkjan/IDN_Testing/tree/7619e49cf95cfc401e4dda9b9299ef622425ca92), Hu, Jan, Wang and Wang, [USENIX Security 2021](https://www.usenix.org/system/files/sec21-hu-hang.pdf). Pinned at: `7619e49cf95cfc401e4dda9b9299ef622425ca92`. SHA-256: `55fb28c51b637e6f6ac3899f06fb228f20e022c64eb458536b3254f6cce4efb1`.
- [Simple English Wikipedia 20231101](https://huggingface.co/datasets/wikimedia/wikipedia/tree/b04c8d1ceb2f5cd4588862100d08de323dccfbaa/20231101.simple), `train-00000-of-00001.parquet`. Pinned at: `b04c8d1ceb2f5cd4588862100d08de323dccfbaa`. SHA-256: `31bded16768a47c286becd292079122f5d7d4397a17b87d4250a00ccd581e6f0`.
- Unicode 18.0.0 `Scripts.txt`, `ScriptExtensions.txt`, `PropertyValueAliases.txt`, `IdentifierStatus.txt`. Pinned at: [this repository](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS). SHA-256: in `SHA256SUMS`.

The named spoofs are:

- `xn--80ak6aa92e.com`, the apple.com demonstration. [Zheng 2017](https://www.xudongz.com/blog/2017/idn-phishing/)
- `xn--c1adb74c.com`, a here.com spoof. [Roundcube issue 6891, CVE-2019-15237](https://github.com/roundcube/roundcubemail/issues/6891)
- "scope" from UTS #39 section 4, placed under `.com`. [UTS #39 revision 34, section 4](https://www.unicode.org/reports/tr39/tr39-34.html#Confusable_Detection)
- "circle" from section 4.1, lowercased as IDNA maps it. [UTS #39 revision 34, section 4.1](https://www.unicode.org/reports/tr39/tr39-34.html#Whole_Script_Confusables)

Chromium's whole-script rule and its letter lists are `IsLabelWholeScriptConfusableForScript` and `kWholeScriptConfusables` in [idn_spoof_checker.cc](https://github.com/chromium/chromium/blob/5a9061c727e8ca1256eaf26e5eb5c5a04bbc5337/components/url_formatter/spoof_checks/idn_spoof_checker.cc). The Hu et al. categories are described in Table 3 of the paper.
