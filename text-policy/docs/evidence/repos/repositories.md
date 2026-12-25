# Text policy on real repositories

Run as a pull-request check with `source@1`, `text-inspect` refused 103 of 28,113 commits in eleven flagship repositories. 79 of those changed only test fixtures or test inputs: 54 with hidden or control characters in UTF-8 files, and 25 with files that are not UTF-8. The other 24 were 21 UTF-8 commits that added doubled zero-width spaces and control characters to translations, a byte order mark before `#!`, or controls and form feeds in generated and GNU-style files, with a few deliberate characters in documentation and data, plus 3 commits touching legacy-encoded non-test files (GCC gettext catalogues, one together with testsuite files, and vendored C# sources). Check each pull request at the top of its checkout with `git diff -U0 origin/main...HEAD | text-inspect --policy source@1 --changed-lines -`, and leave fixture directories and legacy-encoded paths out of the diff with a git pathspec such as `-- . ':!tests/fixtures'`.

On 24 repositories chosen to span writing systems, the same rules found real defects, such as Akan annotations in CLDR spelled with a Greek epsilon and 718 Odia LibreOffice messages containing an unassigned code point. They misjudged some ordinary spellings, such as the Mongolian vowel separator, a word-final virama with a zero-width non-joiner in South Indian translations and superscript unit symbols in labels, which round 5 has since decided, and they refuse right-to-left formatting patterns as labels. Each finding below names its repository, file, commit and the command that shows it.

The whole-tree scans and value checks come from `text-inspect` and its C library at the commit `sources.toml` records under `text_inspect`, built after the latest rule revision covered by the scans, which this page calls RULES4C. Pull-request replays come from the build `sources.toml` records under `replay_text_inspect` (after round 5 and TRIAL-FRICTION), running the documented pull-request command without `--skip-binary`. The [comparisons](#what-recent-rule-changes-did) say what each revision changed and show its effect on the same inputs.

## Rerun the check

The repositories, their pinned commits and the rules that chose them are in [sources.toml](../../../tools/repo-corpus/sources.toml); no repository data is kept here. From the root of a checkout of the repository, which holds the tools the packaged documentation lacks, with 30 GB free in `ROOT`, run the scans and values with the commit `sources.toml` names under `text_inspect`, and the replays (`--replay-only`, adding `--force` to rerun finished ones) with the commit it names under `replay_text_inspect`:

```sh
cargo build --release --locked -p text-policy --bin text-inspect -p text-policy-ffi
tool=text-policy/tools/repo-corpus/repo_corpus.py
sources=text-policy/tools/repo-corpus/sources.toml
uv run --offline --no-project python -I $tool run --sources $sources --root ROOT \
    --text-inspect target/release/text-inspect --scan-only
uv run --offline --no-project python -I $tool run --sources $sources --root ROOT \
    --text-inspect REPLAY_TEXT_INSPECT --replay-only
uv run --offline --no-project python -I $tool values --sources $sources --root ROOT \
    --text-inspect target/release/text-inspect --lib target/release/libtext_policy_ffi.so \
    --binding text-policy-ffi/bindings/python
uv run --offline --no-project python -I $tool controls --sources $sources --root ROOT \
    --text-inspect target/release/text-inspect
uv run --offline --no-project python -I $tool tables --sources $sources --root ROOT \
    --page text-policy/docs/evidence/repos/repositories.md
```

`run` clones each repository under `ROOT/clones` with the history its range needs, checks it into `ROOT/results`, and resumes where an earlier run with the same build stopped. It reads the clones with git plumbing and never checks out, builds or runs anything from them. `values` checks the extracted values, `controls` confirms that the real defects listed below are still found, `tables` rewrites the tables on this page, and `findings --out FILE` groups every refused place by rule, character and surrounding script for review.

The commands on this page name a clone as `ROOT/clones/NAME.git`, as `run` creates it.

## What was checked

**Flagship repositories.** For each of the ten languages GitHub's Octoverse 2025 ranks highest by contributors, the repository where its reference compiler, interpreter or runtime is developed, or its most-used implementation where there is no reference one, plus git, since every repository's changes pass through it. Each is pinned at the first final tags of its two most recent feature releases published by 2026-12-24. JavaScript has no reference implementation and V8 publishes no releases, so Node.js stands for it; C++ has none either, so GCC does, the compiler 70% of C++ developers use. [Octoverse 2025](https://github.blog/news-insights/octoverse/octoverse-a-new-developer-joins-github-every-second-as-ai-leads-typescript-to-1/), [JetBrains State of C++ 2025](https://lp.jetbrains.com/the-state-of-cpp-2025/)

**Unicode-spanning repositories.** The candidates came from four categories: projects that keep their translations in git, language-data repositories, text libraries for particular writing systems, and emoji and font repositories. 50 were chosen from the four categories by hand and 40 came from a research report's catalogue; each was measured on a shallow clone before it could count, and `sources.toml` marks which came from where. A file counts as text in a script when it holds at least 100 characters of that script and at most four scripts do, which keeps code charts and test tables from counting. The greedy choice repeatedly added the candidate covering the most new scripts and (script, feature) pairs, until no candidate added one; it chose 24. This set is a stress grid for the rules, not a sample: its counts say where the rules meet real text, never how often a repository has a problem.

**Pull-request replays.** Every non-merge commit is checked as a pull request: `git --attr-source=COMMIT diff -U0 PARENT COMMIT` with `--changed-lines` and no `--skip-binary`, on the files the commit adds or modifies, as committed. Passing `--attr-source=COMMIT` makes bare clones read each commit's `.gitattributes` just as a checkout does, so files git records as binary (including PHP's `pear/install-pear-nozlib.phar`, Organic Maps's `*.bin` style files, and Nextcloud's `/dist/*` and `/core/css/*.css*`) are left out with a skipped notice rather than diffed as text. A refused commit is one where the policy refuses a place on a line the commit adds, or where decoding stops before rules run on a file that is not UTF-8 (even if the non-UTF-8 byte is on an unchanged line). Flagship repositories replay every non-merge commit between their two tags with `source@1`; Unicode-spanning repositories replay every commit since 2025-12-24T00:00Z with `source@1`. Compared with earlier replays that passed `--skip-binary`, 28 more flagship commits fail, every one for a file that is not UTF-8 (20 of them with the non-UTF-8 byte on an unchanged line): 25 change only test fixtures or test inputs (17 in PHP, including Big5, CP1251 and EUC-JP tests under `ext/*/tests/` and Shift_JIS in `ext/gd/libgd/gdtestft.c`; 2 GCC testsuite files; 2 Go `testdata/` files; 2 git `t/t4201-shortlog.sh` commits; 1 Roslyn Shift_JIS F# test resource; 1 Node.js WPT PDF fixture with no NUL byte), 1 mixes a gettext catalogue with testsuite files (GCC `254a858ae7ae`: `libstdc++-v3/po/fr.po` plus 11 testsuite files), and 2 change only non-test files (GCC `a0a6eb605fdc`: `libcpp/po/ca.po` in Latin-1 and `libcpp/po/el.po` in ISO-8859-7; GCC `7a79219383c8`: `zlib/contrib/dotzlib/DotZLib/*.cs` with a Latin-1 copyright byte). In the Unicode-spanning repositories, 7 more Firefox commits fail for Hunspell dictionaries with non-UTF-8 bytes (ISO-8859-2 `pl.aff`/`pl.dic` and `sl.aff`/`sl.dic`, `hu.aff`/`hu.dic`, and ISO-8859-1 `xh.dic` and `en-US.dic` copies under `ja/`, `ja-JP-mac/` and `zh-TW/`; `hu.aff` declares `SET UTF-8` but carries Latin-1/2 bytes in its comment header). Honoring `.gitattributes` drops Nextcloud from 224 refused and 135 stopped to 23 refused and 0 stopped (every dropped commit touched only `/dist/*` or `/core/css/*`, which its `.gitattributes` marks `binary`), and round 5's Mongolian vowel separator rule newly accepts `kaunghtetsan275/ricelang` `b52aaa1f7f63` (`demo/server.py` line 254).

**Whole-tree scans.** Every regular file of the pinned tree is checked with `source@1`, `prose@1` and the default review. A file with a NUL byte or bytes that are not UTF-8 is skipped, and one over the 8 MiB input cap is not evaluated; the tables count both separately.

**Extracted values.** `prose@1` and `label@1` are field policies, so on whole XML or JSON files they mostly report tabs and line breaks. For the Unicode-spanning repositories, the human-readable values were also extracted and admitted one by one: CLDR and SIL locale data, gettext `msgstr`, JSON message files, Android strings, Fluent and properties files, and Google Fonts language data. Exemplar sets and other character lists count as character inventories, and keyboard definitions are kept apart, since neither is text a person wrote. 22,553,680 values, 8,247,772 of them distinct, were admitted through the C library.

## Flagship repositories

Commits counts the commits checked, without those that only delete files or change nothing a text check reads. Refused and Stopped count commits, Stopped meaning a file over the 8 MiB input cap ended the check; no replay failed. Files, Files refused and Too large count the files of the tree at the later tag under `source@1`.

<!-- BEGIN TABLE: flagship -->
| Language | Repository | Release tags | Commits | Refused | Stopped | Files | Files refused | Too large |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TypeScript | [microsoft/TypeScript](https://github.com/microsoft/TypeScript) | v7.0.2 to v7.1.2 | 732 | 40 | 0 | 69,741 | 820 | 0 |
| Python | [python/cpython](https://github.com/python/cpython) | v3.14.0 to v3.15.0 | 5,619 | 2 | 0 | 5,434 | 11 | 0 |
| JavaScript | [nodejs/node](https://github.com/nodejs/node) | v25.0.0 to v26.0.0 | 1,213 | 9 | 5 | 46,912 | 95 | 2 |
| Java | [openjdk/jdk](https://github.com/openjdk/jdk) | jdk-26-ga to jdk-27-ga | 2,349 | 1 | 0 | 69,442 | 79 | 0 |
| C# | [dotnet/roslyn](https://github.com/dotnet/roslyn) | v10.0.4 to v11.0.0 | 3,329 | 5 | 0 | 20,289 | 39 | 1 |
| PHP | [php/php-src](https://github.com/php/php-src) | php-8.5.0 to php-8.6.0 | 3,548 | 20 | 5 | 27,816 | 92 | 2 |
| Shell | [bash](https://git.savannah.gnu.org/git/bash) | bash-5.2 to bash-5.3 | 40 | 2 | 0 | 1,541 | 28 | 0 |
| C++ | [gcc](https://gcc.gnu.org/git/gcc) | releases/gcc-15.1.0 to releases/gcc-16.1.0 | 8,818 | 17 | 1 | 157,785 | 161 | 1 |
| HCL | [hashicorp/hcl](https://github.com/hashicorp/hcl) | v2.25.0 to v2.26.0 | 38 | 0 | 0 | 383 | 0 | 0 |
| Go | [golang/go](https://github.com/golang/go) | go1.26.0 to go1.27.0 | 1,723 | 5 | 0 | 14,833 | 23 | 0 |
| git | [git/git](https://github.com/git/git) | v2.56.0 to v2.98.0 | 704 | 2 | 0 | 4,846 | 4 | 0 |
<!-- END TABLE: flagship -->

Replays come from this build, running the documented pull-request command without `--skip-binary`:

<!-- BEGIN TABLE: replay-builds -->
- **after round 5 and TRIAL-FRICTION:** microsoft/TypeScript, python/cpython, nodejs/node, openjdk/jdk, dotnet/roslyn, php/php-src, git.savannah.gnu.org/git/bash, gcc.gnu.org/git/gcc, hashicorp/hcl, golang/go, git/git, unicode-org/cldr, virtualvinodh/aksharamukha-python, keymanapp/keyboards, googlefonts/lang, LibreOffice/translations, unicode-org/cldr-json, wikimedia/mediawiki, hermitdave/FrequencyWords, unicode-org/unicodetools, hailaykidu/MoVoC, google/language-resources, silnrsi/sldr, milesj/emojibase, silnrsi/font-padauk, kaunghtetsan275/ricelang, nextcloud/server, mozilla-l10n/firefox-l10n, gege-mn/gege-converter, PyThaiNLP/pythainlp, Ezhil-Language-Foundation/open-tamil, Sefaria/Sefaria-Project, open-korean-text/open-korean-text, rosettatype/hyperglot, organicmaps/organicmaps
<!-- END TABLE: replay-builds -->

TypeScript's refusals sit almost all in `tsc/testdata` and `tests/baselines`: compiler output with ESC colour codes, files that test byte order marks, and separators. Its range from v7.0.2 to v7.1.2 has 736 commits once the clone reaches far enough back; a clone cut at 2025 made 380 older commits look new, which `run` now refuses. Roslyn's range holds 1,119 commits from 2018 to 2024 that a merged-in history brought into the release, among them root commits, which are replayed against the empty tree.

The 28 flagship refusals that come from non-UTF-8 files break down into:

- **PHP tests (17 commits):** 16 commits touching `ext/*/tests/` — including `3502c6500c22` (56 Big5 and CP1251 Windows multibyte-path tests), `9dc29aafa5ee` (EUC-JP `iconv` tests), `02a7c49564be` (raw BER bytes in an LDAP test), `99ed66b49fa5` (JPEG bytes in an image test) and `f6852befa34b` (raw `0xD7` in a multipart header test) — plus `d826d4948324` (Shift_JIS in `ext/gd/libgd/gdtestft.c`). PHP's `pear/install-pear-nozlib.phar` (`a082f1211aa4`), previously counted among 29 extra refusals, is marked `binary` in `.gitattributes`, so `git diff` leaves it out as in a checkout.
- **GCC legacy-encoded files (5 commits):** 2 testsuite-only commits (`92b6926a85e4`, `gcc/testsuite/rust/compile/macros/builtin/invalid_utf8`; `cf270d06000e`, Latin-1 `gcc/testsuite/gfortran.dg/intrinsic_actual_4.f90`), 1 mixed commit (`254a858ae7ae`, Latin-1 `libstdc++-v3/po/fr.po` with 11 testsuite files), 1 gettext-only commit (`a0a6eb605fdc`, Latin-1 `libcpp/po/ca.po` and ISO-8859-7 `libcpp/po/el.po`), and 1 vendored C# commit (`7a79219383c8`, Latin-1 copyright byte in `zlib/contrib/dotzlib/DotZLib/{ChecksumImpl,CodecBase,GZipStream}.cs`).
- **Go test data (2 commits):** `388145c51b07` (`src/compress/flate/testdata/huffman-text.sync.expect` and `-noinput`, compressed bytes without a NUL) and `f5d830d57ae0` (`src/cmd/go/testdata/script/get_panic_issue75251.txt`, deliberate `0xFF`).
- **git test script (2 commits):** `253118d1d99b` and `da2926c8f5fa` (`t/t4201-shortlog.sh`, non-UTF-8 test bytes).
- **Roslyn test resource (1 commit):** `ecc1a4c80f80` (`src/Workspaces/MSBuild/Test/Resources/NetCoreMultiTFM_ProjectReferenceToFSharp/fsharplib/Library.fs`, Shift_JIS).
- **Node.js fixture (1 commit):** `1baafcc882e8` (`test/fixtures/wpt/resources/example.pdf`, a 618-byte PDF with no NUL byte and non-UTF-8 header comment bytes).

## Unicode-spanning repositories

<!-- BEGIN TABLE: unicode -->
| Step | Repository | Pinned commit | Commits checked | Refused | Stopped at a cap | Files in the tree | Refused by `source@1` | Refused by `prose@1` |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | [unicode-org/cldr](https://github.com/unicode-org/cldr) | `c8f03665aafd` | 764 | 45 | 6 | 7,272 | 269 | 4,600 |
| 2 | [virtualvinodh/aksharamukha-python](https://github.com/virtualvinodh/aksharamukha-python) | `09df29813a7a` | 12 | 4 | 4 | 855 | 31 | 70 |
| 3 | [keymanapp/keyboards](https://github.com/keymanapp/keyboards) | `4f5c68440d57` | 1,262 | 52 | 0 | 14,939 | 528 | 2,622 |
| 4 | [googlefonts/lang](https://github.com/googlefonts/lang) | `732e9ed80b57` | 32 | 0 | 0 | 2,164 | 62 | 62 |
| 5 | [LibreOffice/translations](https://github.com/LibreOffice/translations) | `da48e72c3146` | 63 | 44 | 0 | 25,867 | 788 | 555 |
| 6 | [unicode-org/cldr-json](https://github.com/unicode-org/cldr-json) | `7d2b9cb11cec` | 25 | 6 | 0 | 26,846 | 1,519 | 389 |
| 7 | [wikimedia/mediawiki](https://github.com/wikimedia/mediawiki) | `22b01e67d253` | 4,081 | 94 | 0 | 12,960 | 244 | 11,418 |
| 8 | [hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) | `525f9b560de4` | 0 | 0 | 0 | 363 | 59 | 78 |
| 9 | [unicode-org/unicodetools](https://github.com/unicode-org/unicodetools) | `243a758f24ad` | 354 | 71 | 12 | 6,911 | 261 | 2,023 |
| 10 | [hailaykidu/MoVoC](https://github.com/hailaykidu/MoVoC) | `380a02a6a57b` | 148 | 6 | 2 | 269 | 18 | 31 |
| 11 | [google/language-resources](https://github.com/google/language-resources) | `a90601024f07` | 0 | 0 | 0 | 1,925 | 26 | 1,229 |
| 12 | [silnrsi/sldr](https://github.com/silnrsi/sldr) | `6ce8c0702dc6` | 33 | 4 | 0 | 4,128 | 856 | 4,050 |
| 13 | [milesj/emojibase](https://github.com/milesj/emojibase) | `eccb5b07e696` | 8 | 2 | 0 | 647 | 12 | 189 |
| 14 | [silnrsi/font-padauk](https://github.com/silnrsi/font-padauk) | `306e1a9b8334` | 3 | 0 | 0 | 2,024 | 7 | 25 |
| 15 | [kaunghtetsan275/ricelang](https://github.com/kaunghtetsan275/ricelang) | `21305d824714` | 64 | 8 | 0 | 86 | 30 | 36 |
| 16 | [nextcloud/server](https://github.com/nextcloud/server) | `b5c60d1dc021` | 6,171 | 23 | 0 | 17,996 | 84 | 7,547 |
| 17 | [mozilla-l10n/firefox-l10n](https://github.com/mozilla-l10n/firefox-l10n) | `10e318a3a5ae` | 17,203 | 239 | 5 | 45,774 | 932 | 377 |
| 18 | [gege-mn/gege-converter](https://github.com/gege-mn/gege-converter) | `20fb6b8c3398` | 20 | 1 | 0 | 98 | 7 | 6 |
| 19 | [PyThaiNLP/pythainlp](https://github.com/PyThaiNLP/pythainlp) | `ed01f9add341` | 1,283 | 7 | 0 | 477 | 5 | 64 |
| 20 | [Ezhil-Language-Foundation/open-tamil](https://github.com/Ezhil-Language-Foundation/open-tamil) | `5ce20bd727a6` | 0 | 0 | 0 | 1,077 | 13 | 528 |
| 21 | [Sefaria/Sefaria-Project](https://github.com/Sefaria/Sefaria-Project) | `02751e3f2f57` | 1,801 | 21 | 1 | 3,800 | 25 | 627 |
| 22 | [open-korean-text/open-korean-text](https://github.com/open-korean-text/open-korean-text) | `74cc4ae7d3da` | 0 | 0 | 0 | 98 | 2 | 6 |
| 23 | [rosettatype/hyperglot](https://github.com/rosettatype/hyperglot) | `12d0c093c800` | 121 | 6 | 0 | 1,670 | 63 | 780 |
| 24 | [organicmaps/organicmaps](https://github.com/organicmaps/organicmaps) | `7af3aab267f6` | 2,156 | 19 | 0 | 11,620 | 17 | 1,373 |
<!-- END TABLE: unicode -->

## Extracted values under prose@1 and label@1

Groups of at least 150 distinct values, by the script of the letters around the finding. Repaired values were accepted with the named change. Left out: `prose@1` repairs, character inventories, keyboard definitions, and line breaks and spacing, which paragraph-long values make expected label refusals rather than misjudgments.

<!-- BEGIN TABLE: values -->
| Policy | Decision | Rule | Kind of value | Script around it | Distinct values | Occurrences | Repositories |
| --- | --- | --- | --- | --- | ---: | ---: | ---: |
| `label@1` | refused | `mixed-script-words@1` | localization | Cyrillic | 8,312 | 9,156 | 6 |
| `label@1` | refused | `mixed-script-words@1` | locale data | Greek | 7,089 | 7,622 | 3 |
| `label@1` | refused | `direction-marks@1` | localization | Hebrew | 3,766 | 4,515 | 4 |
| `label@1` | refused | `mixed-script-words@1` | locale data | Cyrillic | 3,460 | 4,359 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Latin | 2,115 | 2,278 | 4 |
| `label@1` | refused | `mixed-script-words@1` | locale data | Latin | 1,705 | 1,908 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Devanagari | 1,597 | 2,841 | 5 |
| `label@1` | refused | `styled-alphanumerics@1` | locale data | ASCII only | 1,554 | 64,638 | 3 |
| `label@1` | refused | `bidi-controls@1` | localization | Hebrew | 1,233 | 1,394 | 2 |
| `label@1` | refused | `invisibles@1` | localization | Hebrew | 1,233 | 1,394 | 2 |
| `label@1` | refused | `controls-except-lf@1` | localization | Latin | 1,074 | 1,161 | 4 |
| `label@1` | refused | `direction-marks@1` | locale data | Arabic | 935 | 3,639 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Arabic | 825 | 1,100 | 5 |
| `label@1` | refused | `invisibles@1` | localization | Arabic | 816 | 981 | 4 |
| `label@1` | refused | `mixed-script-words@1` | localization | Tibetan | 813 | 974 | 1 |
| `label@1` | refused | `direction-marks@1` | localization | Arabic | 725 | 845 | 3 |
| `label@1` | refused | `unassigned@1` | localization | Oriya | 717 | 751 | 1 |
| `label@1` | refused | `detached-marks@1` | locale data | Arabic | 658 | 1,072 | 3 |
| `label@1` | refused | `controls-except-lf@1` | localization | ASCII only | 586 | 1,152 | 4 |
| `label@1` | refused | `styled-alphanumerics@1` | localization | Latin | 553 | 596 | 4 |
| `label@1` | refused | `mixed-script-words@1` | localization | Greek | 542 | 607 | 5 |
| `label@1` | refused | `styled-alphanumerics@1` | locale data | Cyrillic | 531 | 3,318 | 3 |
| `label@1` | refused | `invisibles@1` | localization | Malayalam | 433 | 536 | 3 |
| `label@1` | refused | `bidi-controls@1` | localization | Arabic | 420 | 516 | 3 |
| `label@1` | refused | `direction-marks@1` | locale data | none nearby | 400 | 22,523 | 3 |
| `label@1` | refused | `styled-alphanumerics@1` | locale data | Latin | 384 | 746 | 3 |
| `label@1` | refused | `invisibles@1` | localization | Sinhala | 383 | 544 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Ethiopic | 330 | 356 | 2 |
| `label@1` | refused | `styled-alphanumerics@1` | localization | ASCII only | 315 | 447 | 2 |
| `label@1` | refused | `mixed-script-words@1` | localization | Oriya | 274 | 426 | 3 |
| `label@1` | refused | `controls-except-lf@1` | localization | Arabic | 271 | 309 | 3 |
| `label@1` | refused | `controls-except-lf@1` | localization | none nearby | 264 | 287 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Bengali | 261 | 469 | 3 |
| `label@1` | refused | `detached-marks@1` | locale data | Devanagari | 252 | 285 | 3 |
| `label@1` | refused | `invisibles@1` | locale data | Kannada | 249 | 252 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Telugu | 235 | 378 | 4 |
| `label@1` | refused | `direction-marks@1` | locale data | ASCII only | 234 | 5,490 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Armenian | 213 | 319 | 4 |
| `label@1` | refused | `mixed-script-words@1` | localization | Ol Chiki | 210 | 265 | 3 |
| `label@1` | refused | `styled-alphanumerics@1` | locale data | Devanagari | 205 | 418 | 3 |
| `label@1` | refused | `mixed-script-words@1` | localization | Georgian | 190 | 337 | 3 |
| `label@1` | refused | `styled-alphanumerics@1` | locale data | Ethiopic | 186 | 555 | 3 |
| `label@1` | refused | `styled-alphanumerics@1` | locale data | Arabic | 181 | 6,604 | 3 |
| `label@1` | refused | `direction-marks@1` | localization | ASCII only | 180 | 205 | 3 |
| `label@1` | refused | `invisibles@1` | locale data | Malayalam | 178 | 183 | 3 |
| `label@1` | refused | `invisibles@1` | localization | ASCII only | 176 | 331 | 2 |
| `label@1` | refused | `invisibles@1` | locale data | Mongolian | 172 | 172 | 2 |
| `label@1` | refused | `bidi-controls@1` | localization | ASCII only | 171 | 326 | 1 |
| `label@1` | refused | `invisibles@1` | locale data | Devanagari | 167 | 210 | 3 |
| `label@1` | refused | `styled-alphanumerics@1` | locale data | Armenian | 163 | 243 | 3 |
| `label@1` | refused | `mixed-script-words@1` | locale data | Hebrew | 162 | 581 | 3 |
| `label@1` | refused | `direction-marks@1` | localization | Cyrillic | 159 | 163 | 2 |
| `label@1` | repaired | `paste-debris@1` | localization | Khmer | 28,137 | 32,463 | 3 |
| `label@1` | repaired | `non-nfc@1` | localization | Bengali | 16,681 | 29,214 | 3 |
| `label@1` | repaired | `space-variants@1` | localization | Khmer | 15,759 | 17,650 | 2 |
| `label@1` | repaired | `space-variants@1` | localization | Latin | 15,284 | 20,188 | 5 |
| `label@1` | repaired | `space-variants@1` | locale data | none nearby | 12,092 | 1,459,222 | 3 |
| `label@1` | repaired | `space-variants@1` | localization | none nearby | 7,781 | 12,436 | 5 |
| `label@1` | repaired | `non-nfc@1` | localization | Gurmukhi | 6,192 | 7,644 | 2 |
| `label@1` | repaired | `space-variants@1` | locale data | ASCII only | 5,578 | 161,894 | 3 |
| `label@1` | repaired | `space-variants@1` | locale data | Latin | 5,516 | 51,455 | 3 |
| `label@1` | repaired | `space-variants@1` | locale data | Cyrillic | 3,667 | 25,079 | 3 |
| `label@1` | repaired | `non-nfc@1` | localization | Myanmar | 3,262 | 4,824 | 2 |
| `label@1` | repaired | `space-variants@1` | localization | ASCII only | 3,193 | 4,140 | 5 |
| `label@1` | repaired | `paste-debris@1` | locale data | Oriya | 2,995 | 3,178 | 3 |
| `label@1` | repaired | `space-variants@1` | localization | Cyrillic | 2,120 | 2,331 | 4 |
| `label@1` | repaired | `non-nfc@1` | localization | Tamil | 1,723 | 2,001 | 2 |
| `label@1` | repaired | `hyphen-variants@1` | locale data | Latin | 1,674 | 1,832 | 3 |
| `label@1` | repaired | `non-nfc@1` | localization | Arabic | 1,186 | 1,655 | 3 |
| `label@1` | repaired | `paste-debris@1` | locale data | Kannada | 978 | 1,094 | 3 |
| `label@1` | repaired | `space-variants@1` | locale data | Arabic | 646 | 6,325 | 3 |
| `label@1` | repaired | `paste-debris@1` | localization | Javanese | 641 | 674 | 1 |
| `label@1` | repaired | `paste-debris@1` | localization | Kannada | 617 | 775 | 4 |
| `label@1` | repaired | `space-variants@1` | locale data | Devanagari | 550 | 1,720 | 3 |
| `label@1` | repaired | `space-variants@1` | locale data | Bengali | 412 | 1,066 | 3 |
| `label@1` | repaired | `paste-debris@1` | localization | Arabic | 374 | 455 | 5 |
| `label@1` | repaired | `space-variants@1` | localization | Arabic | 351 | 407 | 4 |
| `label@1` | repaired | `non-nfc@1` | localization | Combining | 332 | 503 | 4 |
| `label@1` | repaired | `paste-debris@1` | localization | Malayalam | 308 | 364 | 3 |
| `label@1` | repaired | `paste-debris@1` | locale data | Khmer | 291 | 306 | 3 |
| `label@1` | repaired | `paste-debris@1` | localization | Tai | 262 | 265 | 1 |
| `label@1` | repaired | `non-nfc@1` | localization | Devanagari | 253 | 322 | 3 |
| `label@1` | repaired | `space-variants@1` | locale data | Ethiopic | 243 | 775 | 3 |
| `label@1` | repaired | `hyphen-variants@1` | locale data | none nearby | 229 | 2,535 | 2 |
| `label@1` | repaired | `paste-debris@1` | localization | Myanmar | 226 | 326 | 3 |
| `label@1` | repaired | `space-variants@1` | locale data | Gujarati | 211 | 401 | 3 |
| `label@1` | repaired | `paste-debris@1` | locale data | Lao | 202 | 331 | 3 |
| `label@1` | repaired | `space-variants@1` | locale data | Han | 201 | 944 | 3 |
| `label@1` | repaired | `hyphen-variants@1` | localization | Latin | 201 | 213 | 4 |
| `label@1` | repaired | `space-variants@1` | locale data | Khmer | 182 | 228 | 3 |
| `label@1` | repaired | `paste-debris@1` | localization | Lao | 167 | 227 | 3 |
| `label@1` | repaired | `non-nfc@1` | language data | Combining | 165 | 165 | 1 |
| `prose@1` | refused | `invisibles@1` | localization | Hebrew | 1,233 | 1,394 | 2 |
| `prose@1` | refused | `bidi-controls@1` | localization | Hebrew | 1,233 | 1,394 | 2 |
| `prose@1` | refused | `controls-except-lf@1` | localization | Latin | 1,156 | 1,248 | 4 |
| `prose@1` | refused | `invisibles@1` | localization | Arabic | 816 | 981 | 4 |
| `prose@1` | refused | `unassigned@1` | localization | Oriya | 717 | 751 | 1 |
| `prose@1` | refused | `detached-marks@1` | locale data | Arabic | 658 | 1,072 | 3 |
| `prose@1` | refused | `controls-except-lf@1` | localization | ASCII only | 627 | 1,198 | 4 |
| `prose@1` | refused | `invisibles@1` | localization | Malayalam | 433 | 536 | 3 |
| `prose@1` | refused | `bidi-controls@1` | localization | Arabic | 420 | 516 | 3 |
| `prose@1` | refused | `invisibles@1` | localization | Sinhala | 383 | 544 | 3 |
| `prose@1` | refused | `controls-except-lf@1` | localization | Arabic | 289 | 327 | 3 |
| `prose@1` | refused | `controls-except-lf@1` | localization | none nearby | 268 | 291 | 3 |
| `prose@1` | refused | `detached-marks@1` | locale data | Devanagari | 252 | 285 | 3 |
| `prose@1` | refused | `invisibles@1` | locale data | Kannada | 249 | 252 | 3 |
| `prose@1` | refused | `invisibles@1` | locale data | Malayalam | 178 | 183 | 3 |
| `prose@1` | refused | `invisibles@1` | localization | ASCII only | 176 | 331 | 2 |
| `prose@1` | refused | `invisibles@1` | locale data | Mongolian | 172 | 172 | 2 |
| `prose@1` | refused | `bidi-controls@1` | localization | ASCII only | 171 | 326 | 1 |
| `prose@1` | refused | `invisibles@1` | locale data | Devanagari | 167 | 210 | 3 |
| `prose@1` | refused | `controls-except-lf@1` | localization | Cyrillic | 153 | 195 | 3 |
<!-- END TABLE: values -->

## File census

Text files in the scanned trees, by case. `source@1` accepts a leading byte order mark unless it comes before `#!` or the file has another refusal, and a form feed alone on its line.

Byte order marks, as files: a leading one and whether `source@1` accepts the file, a doubled one, one before `#!`, and one inside the file:

<!-- BEGIN TABLE: census-bom -->
| Repository | Leading BOM | Accepted | Refused | Doubled | Before `#!` | Inside |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| microsoft/TypeScript | 832 | 825 | 7 | 0 | 0 | 13 |
| python/cpython | 164 | 164 | 0 | 0 | 0 | 0 |
| nodejs/node | 18 | 15 | 3 | 1 | 2 | 6 |
| openjdk/jdk | 1 | 1 | 0 | 0 | 0 | 0 |
| dotnet/roslyn | 19,176 | 19,141 | 35 | 0 | 1 | 6 |
| php/php-src | 1 | 1 | 0 | 0 | 0 | 1 |
| gcc.gnu.org/git/gcc | 69 | 65 | 4 | 0 | 1 | 6 |
| golang/go | 0 | 0 | 0 | 0 | 0 | 2 |
| unicode-org/cldr | 13 | 9 | 4 | 0 | 0 | 0 |
| keymanapp/keyboards | 2,085 | 1,909 | 176 | 0 | 0 | 20 |
| LibreOffice/translations | 0 | 0 | 0 | 0 | 0 | 4 |
| wikimedia/mediawiki | 1 | 1 | 0 | 0 | 0 | 2 |
| hermitdave/FrequencyWords | 7 | 7 | 0 | 0 | 0 | 29 |
| unicode-org/unicodetools | 131 | 65 | 66 | 0 | 0 | 17 |
| google/language-resources | 1 | 1 | 0 | 0 | 0 | 1 |
| silnrsi/sldr | 1 | 1 | 0 | 0 | 0 | 0 |
| silnrsi/font-padauk | 3 | 3 | 0 | 0 | 0 | 0 |
| kaunghtetsan275/ricelang | 0 | 0 | 0 | 0 | 0 | 2 |
| nextcloud/server | 0 | 0 | 0 | 0 | 0 | 2 |
| mozilla-l10n/firefox-l10n | 7 | 5 | 2 | 0 | 0 | 3 |
| PyThaiNLP/pythainlp | 8 | 7 | 1 | 0 | 0 | 2 |
| Ezhil-Language-Foundation/open-tamil | 3 | 3 | 0 | 0 | 0 | 3 |
| Sefaria/Sefaria-Project | 127 | 123 | 4 | 0 | 0 | 2 |
| rosettatype/hyperglot | 0 | 0 | 0 | 0 | 0 | 1 |
| organicmaps/organicmaps | 3 | 3 | 0 | 0 | 0 | 1 |
<!-- END TABLE: census-bom -->

Form feeds, as files with at least one line of each kind:

<!-- BEGIN TABLE: census-ff -->
| Repository | Alone | Indented | Trailing space | Inside a line |
| --- | ---: | ---: | ---: | ---: |
| python/cpython | 0 | 0 | 0 | 1 |
| nodejs/node | 31 | 0 | 0 | 9 |
| openjdk/jdk | 1 | 0 | 0 | 0 |
| dotnet/roslyn | 0 | 0 | 0 | 4 |
| php/php-src | 1 | 0 | 0 | 35 |
| git.savannah.gnu.org/git/bash | 6 | 1 | 0 | 2 |
| gcc.gnu.org/git/gcc | 754 | 12 | 10 | 32 |
| golang/go | 0 | 0 | 0 | 1 |
| git/git | 8 | 0 | 0 | 0 |
| unicode-org/cldr | 2 | 0 | 0 | 0 |
| keymanapp/keyboards | 1 | 0 | 0 | 0 |
| unicode-org/unicodetools | 3 | 0 | 0 | 0 |
| mozilla-l10n/firefox-l10n | 3 | 0 | 0 | 0 |
<!-- END TABLE: census-ff -->

Files with U+200E, U+200F or U+061C, by kind of file. Localization means a path under a locale directory, a gettext or Fluent file, or CLDR's `common/main` and `common/annotations`.

<!-- BEGIN TABLE: census-marks -->
| Repository | Localization | Source code | Documentation | Other |
| --- | ---: | ---: | ---: | ---: |
| nodejs/node | 0 | 4 | 3 | 4 |
| openjdk/jdk | 0 | 0 | 2 | 27 |
| php/php-src | 0 | 0 | 0 | 5 |
| gcc.gnu.org/git/gcc | 0 | 3 | 0 | 0 |
| unicode-org/cldr | 31 | 4 | 14 | 23 |
| virtualvinodh/aksharamukha-python | 0 | 0 | 4 | 4 |
| keymanapp/keyboards | 0 | 19 | 6 | 49 |
| googlefonts/lang | 18 | 0 | 0 | 9 |
| LibreOffice/translations | 191 | 0 | 0 | 0 |
| unicode-org/cldr-json | 0 | 0 | 3 | 687 |
| wikimedia/mediawiki | 52 | 1 | 1 | 0 |
| hermitdave/FrequencyWords | 0 | 0 | 29 | 0 |
| unicode-org/unicodetools | 0 | 5 | 154 | 0 |
| google/language-resources | 0 | 0 | 0 | 8 |
| silnrsi/sldr | 0 | 0 | 0 | 32 |
| kaunghtetsan275/ricelang | 0 | 0 | 0 | 3 |
| nextcloud/server | 4 | 0 | 0 | 0 |
| mozilla-l10n/firefox-l10n | 259 | 0 | 0 | 2 |
| Sefaria/Sefaria-Project | 0 | 2 | 2 | 4 |
| rosettatype/hyperglot | 29 | 0 | 0 | 2 |
| organicmaps/organicmaps | 0 | 0 | 0 | 4 |
<!-- END TABLE: census-marks -->

## Real defects

Each of these is a positive control: `repo_corpus.py controls` checks that the build still finds it.

### Hidden characters in shipped translations

- **Where:** microsoft/TypeScript, `tsc/internal/diagnostics/loc/pl-PL.generated.json` line 1442, `ko-KR.generated.json` line 638 and `zh-TW.generated.json` line 1628, at v7.1.2 (`715a8bf8d11b6ffac48be74167ea8caefa09e7a7`).
- **What:** a U+0083 NO BREAK HERE control before a quoted placeholder in a Polish compiler message, a doubled U+200B ZERO WIDTH SPACE inside a Korean message, and a U+200B inside quotes before `{0}` in a Chinese one. Users see these messages.
- **Command:** `git -C ROOT/clones/microsoft_TypeScript.git show 715a8bf8d11b6ffac48be74167ea8caefa09e7a7:tsc/internal/diagnostics/loc/pl-PL.generated.json | text-inspect --policy source@1 --stdin-filename pl-PL.generated.json -`

### A doubled zero-width space across projects

- **Where:** git/git `po/ga.po` line 18198 at v2.98.0 (`dec13ab65fd1479d0d70a320aeac692fd289dcf2`); GNU Bash `po/pt_BR.po` line 4656 at bash-5.3 (`b8c60bc9ca365f8261fa97900b6fa939f6ebc303`); GCC `gcc/po/sv.po` and a comment in `gcc/config/xtensa/xtensa.cc`; dotnet/roslyn Portuguese `.xlf` files; CLDR Lao and Marathi annotations.
- **What:** U+200B U+200B in the middle of an ordinary sentence, in Irish, Portuguese, Swedish, Korean and English text alike. The pair has no role in any of these languages.
- **Command:** `git -C ROOT/clones/git_git.git show dec13ab65fd1479d0d70a320aeac692fd289dcf2:po/ga.po | text-inspect --policy source@1 --stdin-filename ga.po -`

### A Cyrillic letter in a file name

- **Where:** microsoft/TypeScript `tsc/internal/diagnostics/loc/ru-RU.generated.json` line 567 at v7.1.2.
- **What:** the Russian message names "tsconfig.js" followed by U+0441 CYRILLIC SMALL LETTER ES where "on" belongs, so the file name it tells the user to create does not exist. The review reports it as a mixed-script word.
- **Command:** `git -C ROOT/clones/microsoft_TypeScript.git show 715a8bf8d11b6ffac48be74167ea8caefa09e7a7:tsc/internal/diagnostics/loc/ru-RU.generated.json | text-inspect --detail --stdin-filename ru-RU.generated.json -`

### Akan spelled with Greek and Cyrillic letters

- **Where:** unicode-org/cldr `common/annotations/ak.xml`, for example lines 17 and 149, at `c8f03665aafde887915b11c43f249acab9af3758`.
- **What:** Akan emoji names write the open e as U+03B5 GREEK SMALL LETTER EPSILON or U+0511 CYRILLIC SMALL LETTER REVERSED ZE instead of U+025B LATIN SMALL LETTER OPEN E. They look the same and sort, search and spell-check differently. `label@1` refuses each as a mixed-script word. Akan's three CLDR files have 8,669 places where such a letter touches a Latin one, most of the Greek and Cyrillic mixed-script groups in the values table; Kabyle has 32 more.
- **Command:** `git -C ROOT/clones/unicode-org_cldr.git show c8f03665aafde887915b11c43f249acab9af3758:common/annotations/ak.xml | sed -n 17p | sed -E 's/.*>([^<]*)<.*/\1/' | tr -d '\n' | text-inspect --policy label@1 -`

### An unassigned code point in Odia messages

- **Where:** LibreOffice/translations `source/or/`, for example `source/or/basctl/messages.po` line 41, at `da48e72c31464c0c6193df2502a680aedc086bcc`.
- **What:** 718 distinct Odia messages end sentences with U+0B64, which is unassigned in the Oriya block, instead of U+0964 DEVANAGARI DANDA, which Odia uses. Fonts show nothing or a box.
- **Command:** `git -C ROOT/clones/LibreOffice_translations.git show da48e72c31464c0c6193df2502a680aedc086bcc:source/or/basctl/messages.po | text-inspect --policy source@1 --stdin-filename messages.po -`

### Stray joiners and selectors in CLDR

- **Where:** unicode-org/cldr at `c8f03665aafde887915b11c43f249acab9af3758`: `common/annotations/my.xml` line 737, `common/main/mn_Mong_MN.xml` line 61, `docs/ldml/tr35-collation.md` line 209, `common/annotations/ne.xml` line 265 and `common/annotations/si.xml` line 1680.
- **What:** U+FFFC OBJECT REPLACEMENT CHARACTER at the end of a Burmese annotation; a doubled U+180B MONGOLIAN FREE VARIATION SELECTOR ONE; a doubled U+FE0F VARIATION SELECTOR-16 in the collation specification; U+200D ZERO WIDTH JOINER between a Nepali vowel sign and a letter, and after a Sinhala independent vowel, where no joining is defined.
- **Command:** `git -C ROOT/clones/unicode-org_cldr.git show c8f03665aafde887915b11c43f249acab9af3758:common/annotations/my.xml | text-inspect --policy source@1 --stdin-filename my.xml -`

### Other defects in text

- **Where:** python/cpython `Doc/glossary.rst` line 326 at v3.15.0 (`d220409a13b77de7a6c30abe16ea90db01528edc`); git/git `Documentation/RelNotes/2.3.0.adoc` line 98 at v2.98.0; CLDR `common/main/mzn.xml` line 30 and `common/main/bqi.xml` line 2677.
- **What:** "key U+00AD value" in the glossary, which renders as "keyvalue"; U+3000 IDEOGRAPHIC SPACE at the end of an English line; an Arabic kasra after a space in Mazanderani, with no letter to sit on; a doubled U+200C ZERO WIDTH NON-JOINER in Bakhtiari.
- **Command:** `git -C ROOT/clones/python_cpython.git show d220409a13b77de7a6c30abe16ea90db01528edc:Doc/glossary.rst | text-inspect --policy source@1 --stdin-filename glossary.rst -`

### A byte order mark before #! and inside files

- **Where:** nodejs/node `deps/v8/third_party/ittapi/buildall.py` at v26.0.0 (`1eaf8a9bd9b665c104bc49f1890e962dddc87d8c`); dotnet/roslyn `eng/snap.cs` at v11.0.0 (`3a38d0c1ca5f8d11dcbb01400ec26eff6d51f609`); keymanapp/keyboards `legacy/a/amazigh_lat/source/help/amazigh_lat.php` line 7 at `4f5c68440d57f6df93837e12f9e29fd70b71874a`.
- **What:** a signature before `#!` stops the kernel from recognising the script, so running it directly fails or hands it to the wrong interpreter; `source@1` refuses it and the review names it `bom-before-shebang`. The Keyman help page has a second U+FEFF at line 7, inside the file, where it does nothing but hide.
- **Command:** `git -C ROOT/clones/nodejs_node.git show 1eaf8a9bd9b665c104bc49f1890e962dddc87d8c:deps/v8/third_party/ittapi/buildall.py | text-inspect --stdin-filename buildall.py -`

## Deliberate content

These refusals are correct about the text and wrong about the intent; a repository that checks its own pull requests would leave these paths out or allow the rule there.

- **Test fixtures:** compiler and error-snapshot output with ESC colour codes (TypeScript baselines, Node.js snapshots), encoding tables with C1 controls (Node.js `test/fixtures/encoding`), ISO-2022-JP samples (git, CPython), Unicode conformance data (`NormalizationTest.txt`, `emoji-data.txt` with reserved code points in GCC, the JDK and CLDR).
- **Generated files:** formatted manual pages with backspace overstrike (Bash `doc/bash.0`), `configure` scripts using BEL as an awk separator (CPython, GCC, Bash), Perl and assembly sources with form feeds followed by code (OpenSSL in Node.js).
- **Locale data:** CLDR's direction marks inside date, number and list patterns (`ar.xml`, `fa.xml`, `he.xml`, also in the JDK's copy under `make/data/cldr`), soft hyphens that mark where long city names may break (`de.xml`, `nl.xml`), U+2060 WORD JOINER in list patterns (`en.xml`), and date skeletons such as `MMMM` beside letters of another script, which `label@1` reads as mixed-script words.
- **Keyboards and inventories:** keyboard definitions that emit joiners, direction controls and prepended concatenation marks, and exemplar sets that list combining marks on their own.
- **Legacy-encoded files:** non-UTF-8 text files that git diffs as text fail the pull-request check even when the non-UTF-8 byte is on an unchanged line, because decoding stops before rules run. Examples are PHP tests in Big5, CP1251, EUC-JP and Shift_JIS, GCC gettext catalogues in Latin-1 and ISO-8859-7 (`libcpp/po/{ca,el}.po`, `libstdc++-v3/po/fr.po`), GCC's vendored `zlib/contrib/dotzlib/DotZLib/*.cs` (Latin-1 copyright byte), Firefox Hunspell dictionaries (`pl.aff`/`pl.dic` and `sl.aff`/`sl.dic` in ISO-8859-2; `hu.aff`/`hu.dic` with non-UTF-8 bytes despite `SET UTF-8` in `hu.aff`; `xh.dic` and `en-US.dic` copies in ISO-8859-1), Go and git test data, Roslyn's Shift_JIS F# test resource, and Node.js's 618-byte WPT PDF fixture (no NUL byte).
- **Ahead of the edition:** CLDR's script metadata and Keyman's experimental keyboards use code points that Unicode 18 leaves unassigned, such as U+16D93 and the U+16E00 range.

## Misjudged ordinary text

Western and CJK first, then Persian, Arabic and Hebrew, then Indic and the rest. Each is a proposal for a later rule revision, with its source. Round 5 has since decided three of them, as each says.

### Superscript units in labels

- **Where:** unicode-org/cldr `common/main/af.xml` line 7783 (`myl` followed by U+00B2 SUPERSCRIPT TWO), `ba.xml` line 13871 (metres per second squared in Cyrillic), `kgp.xml` line 1817 (U+207F).
- **What:** `label@1` refuses U+00B2, U+00B3 and U+207F as styled letters and digits in unit names: 5,592 distinct values across CLDR, its JSON form, SIL's locale data, LibreOffice and MediaWiki. Superscript digits are the ordinary spelling of square and cubic units, and `prose@1` accepts them.
- **Proposal:** let `label@1` admit U+00B2, U+00B3 and U+00B9 directly after a letter, as unit exponents, the spelling CLDR's own unit names use; keep refusing the other styled forms.
- **Since round 5:** `label@1` accepts U+00B2 and U+00B3 that end a unit symbol, the context The Unicode Standard 18.0 names in section 22.4, which newly accepts 5,112 distinct values of these members, abbreviated units such as Afrikaans `vt.` with U+00B2 included. U+00B9 and U+207F stay refused. [Styled alphanumerics](../../policies.md#styled-alphanumerics)
- **Command:** `git -C ROOT/clones/unicode-org_cldr.git show c8f03665aafde887915b11c43f249acab9af3758:common/main/af.xml | sed -n 7783p | sed -E 's/.*>([^<]*)<.*/\1/' | tr -d '\n' | text-inspect --policy label@1 -`

### Right-to-left formatting patterns in labels

- **Where:** unicode-org/cldr `common/main/he.xml` line 242, `ar.xml` line 1578, `common/annotationsDerived/fa.xml` line 77; LibreOffice/translations `source/he/basctl/messages.po` line 89.
- **What:** `label@1` refuses U+200E and U+200F rather than deleting them: 6,723 distinct values in eight repositories, among them 3,587 LibreOffice messages, 1,102 CLDR values, mostly date and number patterns, and 957 Firefox strings. Hebrew LibreOffice messages wrap a quoted placeholder in U+200F U+202A ... U+202C U+200F, a right-to-left mark around a left-to-right embedding; `prose@1` and `source@1` refuse the embedding in 1,251 distinct values in LibreOffice, Firefox and MediaWiki.
- **Proposal:** none for labels, where refusing the marks prevents silent reordering. For localization values, a scoped override: a field that holds translated messages could allow direction marks and embeddings, while overrides and isolates stay refused.

### Word-final virama with a zero-width non-joiner

- **Where:** unicode-org/cldr `common/annotations/kn.xml` line 1718 and `common/annotations/ml.xml` line 1122; mozilla-l10n/firefox-l10n Malayalam files.
- **What:** Kannada, Malayalam, Bengali, Odia and Telugu text often ends a word with a virama followed by U+200C. From RULES4C to round 5, `prose@1` and `label@1` refused it where it had been deleted before: 754 distinct values in eight repositories, 185 of them in CLDR. The Unicode Standard defines the sequence only between consonants, to show an explicit virama.
- **Status:** since round 5, `prose@1` and `label@1` remove it as paste debris, on written sources: Indic keyboard specifications delete it before a space or punctuation, The Unicode Standard gives it no function at a word end, and shaping every such word with and without it changed nothing. `source@1` refuses it. [Written sources](../indic/written-sources.md#word-final-virama--zwnj-kannada-malayalam-odia-telugu-bengali-devanagari) · [Invisible characters that writing systems need](../../legitimate-invisibles.md) · [Unicode 18 core specification, section 12.1, Explicit Virama](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/#G57332) · [L2/05-372](https://www.unicode.org/L2/L2005/05372-pai-chillu.pdf)

### The Mongolian vowel separator

- **Where:** unicode-org/cldr `common/main/mn_Mong_MN.xml` lines 21 and 68, also in the JDK's copy; virtualvinodh/aksharamukha-python Mongolian test texts.
- **What:** U+180E MONGOLIAN VOWEL SEPARATOR before a word-final A or E is standard Traditional Mongolian spelling. Before round 5 every policy refused it as an invisible character: 385 distinct values in CLDR, SIL's locale data, Google Fonts' language data and MediaWiki.
- **Proposal:** accept U+180E between a Mongolian letter, optionally followed by a free variation selector, and a final U+1820 or U+1821. [Unicode 18 core specification, section 13.5, Special Shaping for Separated Vowels](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/#G27934)
- **Since round 5:** every preset accepts U+180E between a Hudum letter, optionally with a free variation selector, and a word-final U+1820 or U+1821, which newly accepts 78 of these distinct values. Before a separated suffix it stays refused, since the standard names no suffix. [Invisibles and format characters](../../policies.md#invisibles-and-format-characters)
- **Command:** `git -C ROOT/clones/unicode-org_cldr.git show c8f03665aafde887915b11c43f249acab9af3758:common/main/mn_Mong_MN.xml | text-inspect --policy source@1 --stdin-filename mn_Mong_MN.xml -`

### Form feed that is not alone on its line

- **Where:** GCC `gcc/ira.cc` (indented), `gcc/algol68/Make-lang.in`, OpenSSL Perl sources in Node.js; see the census table.
- **What:** `source@1` accepts a form feed alone on its line; GNU sources also indent it, follow it with spaces, or put code after it, and those are still refused.
- **Proposal:** none yet. The census separates the cases so the next round can decide whether an indented form feed or one with trailing spaces counts as alone.

## What recent rule changes did

Each table lists the repositories where a check's result changed on the same inputs, as files or commits newly accepted and newly refused. No other repository changed.

### RULES4C: unresolved joiners and interior U+FEFF

RULES4C refuses an interior U+FEFF and unresolved Indic, Ol Chiki and Sinhala joiners instead of deleting them, and accepts documented pre-virama joiners, the Marathi candra-A spelling and an Arabic ZWJ between joining letters. No flagship's `source@1` result changed; `prose@1` refuses a few more files there, where a joiner it used to delete now stays. In the Unicode-spanning repositories, `source@1` accepts 18 more files and 9 more commits, and `prose@1` refuses 234 more files and accepts 10, most of them Firefox and LibreOffice translations with the Indic joiners described [above](#word-final-virama-with-a-zero-width-non-joiner). Rerunning the replay comparison without `--skip-binary` and with `--attr-source=COMMIT` left every row unchanged (those historical builds predate the incomplete-decoding fix, so non-UTF-8 bytes on unchanged lines still passed there).

<!-- BEGIN TABLE: compare-rules4c -->
| Repository | Check | Newly accepted | Newly refused |
| --- | --- | ---: | ---: |
| microsoft/TypeScript | `prose@1`, files in the tree | 0 | 13 |
| nodejs/node | `prose@1`, files in the tree | 0 | 5 |
| dotnet/roslyn | `prose@1`, files in the tree | 0 | 3 |
| php/php-src | `prose@1`, files in the tree | 0 | 1 |
| gcc.gnu.org/git/gcc | `prose@1`, files in the tree | 0 | 4 |
| unicode-org/cldr | `source@1`, files in the tree | 1 | 0 |
| unicode-org/cldr | `prose@1`, files in the tree | 0 | 2 |
| unicode-org/cldr | review, files warned | 1 | 0 |
| unicode-org/cldr | `source@1`, commits replayed | 3 | 0 |
| virtualvinodh/aksharamukha-python | `prose@1`, files in the tree | 0 | 4 |
| keymanapp/keyboards | `source@1`, files in the tree | 5 | 0 |
| keymanapp/keyboards | `prose@1`, files in the tree | 0 | 7 |
| keymanapp/keyboards | `source@1`, commits replayed | 1 | 0 |
| LibreOffice/translations | `prose@1`, files in the tree | 0 | 44 |
| unicode-org/cldr-json | `source@1`, files in the tree | 4 | 0 |
| unicode-org/cldr-json | `prose@1`, files in the tree | 4 | 18 |
| unicode-org/cldr-json | review, files warned | 4 | 0 |
| wikimedia/mediawiki | `source@1`, files in the tree | 2 | 0 |
| wikimedia/mediawiki | `prose@1`, files in the tree | 0 | 1 |
| wikimedia/mediawiki | `source@1`, commits replayed | 2 | 0 |
| hermitdave/FrequencyWords | `prose@1`, files in the tree | 0 | 1 |
| google/language-resources | `prose@1`, files in the tree | 0 | 1 |
| nextcloud/server | `prose@1`, files in the tree | 0 | 2 |
| mozilla-l10n/firefox-l10n | `source@1`, files in the tree | 4 | 0 |
| mozilla-l10n/firefox-l10n | `prose@1`, files in the tree | 4 | 121 |
| mozilla-l10n/firefox-l10n | review, files warned | 4 | 0 |
| PyThaiNLP/pythainlp | `prose@1`, files in the tree | 0 | 2 |
| Ezhil-Language-Foundation/open-tamil | `prose@1`, files in the tree | 0 | 1 |
| rosettatype/hyperglot | `prose@1`, files in the tree | 0 | 1 |
| organicmaps/organicmaps | `source@1`, files in the tree | 2 | 0 |
| organicmaps/organicmaps | `prose@1`, files in the tree | 2 | 3 |
| organicmaps/organicmaps | review, files warned | 2 | 0 |
| organicmaps/organicmaps | `source@1`, commits replayed | 3 | 0 |
<!-- END TABLE: compare-rules4c -->

### RULES4B: leading signature, lone form feed and direction marks in labels

RULES4B lets `source@1` read one leading signature (never one before `#!`) and pass a form feed alone on its line, and makes `label@1` refuse direction marks. These repositories had finished on the earlier build when it merged. Rerunning the replay comparison without `--skip-binary` and with `--attr-source=COMMIT` matched every previously completed row and completed Roslyn's replay, which had not finished before (179 newly accepted commits from leading signatures). Those historical builds also predate the incomplete-decoding fix.

<!-- BEGIN TABLE: compare-rules4b -->
| Repository | Check | Newly accepted | Newly refused |
| --- | --- | ---: | ---: |
| microsoft/TypeScript | `source@1`, files in the tree | 825 | 0 |
| python/cpython | `source@1`, files in the tree | 164 | 0 |
| python/cpython | `source@1`, commits replayed | 2 | 0 |
| nodejs/node | `source@1`, files in the tree | 38 | 0 |
| openjdk/jdk | `source@1`, files in the tree | 2 | 0 |
| dotnet/roslyn | `source@1`, files in the tree | 19,141 | 0 |
| dotnet/roslyn | review, files warned | 1 | 0 |
| dotnet/roslyn | `source@1`, commits replayed | 179 | 0 |
| php/php-src | `source@1`, files in the tree | 3 | 0 |
| php/php-src | `prose@1`, files in the tree | 1 | 0 |
| php/php-src | review, files warned | 1 | 0 |
| git.savannah.gnu.org/git/bash | `source@1`, files in the tree | 6 | 0 |
| gcc.gnu.org/git/gcc | `source@1`, files in the tree | 797 | 0 |
| gcc.gnu.org/git/gcc | `prose@1`, files in the tree | 2 | 0 |
| gcc.gnu.org/git/gcc | review, files warned | 1 | 0 |
| gcc.gnu.org/git/gcc | `source@1`, commits replayed | 13 | 0 |
| git/git | `source@1`, files in the tree | 8 | 0 |
| unicode-org/cldr | `source@1`, files in the tree | 11 | 0 |
| unicode-org/cldr | `prose@1`, files in the tree | 3 | 0 |
| unicode-org/cldr | review, files warned | 7 | 0 |
| unicode-org/cldr | `source@1`, commits replayed | 1 | 0 |
| keymanapp/keyboards | `source@1`, files in the tree | 1,959 | 0 |
| keymanapp/keyboards | `prose@1`, files in the tree | 26 | 0 |
| keymanapp/keyboards | review, files warned | 26 | 0 |
| keymanapp/keyboards | `source@1`, commits replayed | 136 | 0 |
<!-- END TABLE: compare-rules4b -->

## How the tool behaved

- **Caps:** a file over the 8 MiB input cap is not evaluated and ends a pull-request check with exit 3. This stopped commits that update SQLite's amalgamation in Node.js (`deps/sqlite/sqlite3.c`, 9.4 MB), lexbor and `fileinfo` data in PHP, and Unicode collation tests in CLDR and unicodetools. Nextcloud's `.gitattributes` marks `/dist/* binary`, so a checkout's `git diff` leaves `dist/core-common.js.map` out rather than stopping on it (0 stopped commits, down from 135 when diffed as text).
- **Submodules:** builds before RULES4B read a submodule's path under `--changed-lines` as a changed file and exited 2 on any pull request that moved a submodule, unless `--skip-binary` was given. TypeScript `988210480d4d87b1de176a28974ef4a7292ab4d1` is one. Builds since then skip gitlinks.
- **Shallow clones:** a range is only as complete as the clone. `run` refuses a range that reaches the clone's shallow boundary, and clones far enough back for TypeScript and Roslyn.
