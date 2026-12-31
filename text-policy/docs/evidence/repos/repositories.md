# Text policy on real repositories

On a new repository, `source` as a pull-request check refuses only defects. Of 28,113 commits in eleven flagship repositories, it refused 13 for something new text should never hold: zero-width spaces and a NO BREAK HERE control in shipped translations and comments, a byte order mark before the `#!` of a C# script, and a file committed by accident. Put [the pull-request workflow](../../recipes.md#check-a-pull-request) on a new repository as it is.

An existing repository also holds what older conventions or tests put there on purpose, and the same check refused 91 more flagship commits for it: test inputs, text in legacy encodings, generated files, a binary archive, and form feeds that GNU code indents. Name each such path in the repository's `.text-policy`, with a path line that leaves it out or gives it its own policy; every other path keeps `source`. GCC needs 20 path lines, PHP 19 and Firefox's translations 16, of which 5 admit the embeddings old Arabic, Persian, Southern Luri, Hebrew and Urdu messages hold. With them all three refuse only the defects, and a right-to-left override, and under a policy line an isolate, planted under any of those lines is still refused.

On 24 repositories chosen to span writing systems, a stress grid rather than a sample, 1,029 of 35,604 commits were refused. 249 added a defect, such as 718 Odia LibreOffice messages ending in an unassigned code point, and 194 added direction marks, soft hyphens or word joiners to translations, which new right-to-left and long-word translations need and the [translation path line](../../recipes.md#check-localization-data-with-direction-marks) accepts. The other 586 hold test data, character lists, keyboard definitions, built bundles or legacy content. Each class below says which of the three it is, and each finding names its repository, file and commit.

## What a new repository gets

Each refused commit counts once, under the most serious of its refused places:

- **a, greenfield refuses:** a defect or hazard in new text. `source` refuses it, and so should every repository.
- **b, legitimate going forward:** new text needs it. A recipe's path line accepts it where it belongs.
- **c, legacy only:** only old content, or content kept on purpose such as a test input, does it. `source` refuses it, and a path line in `.text-policy` names the paths of the repository that have it.

<!-- BEGIN TABLE: classes -->
| Class | Kind | Flagship commits | Unicode-spanning commits |
| --- | --- | ---: | ---: |
| Hidden characters with no role | a | 11 | 231 |
| Unassigned code points | a | 0 | 15 |
| Misplaced byte order mark | a | 1 | 2 |
| Hidden characters in a file name | a | 0 | 1 |
| File committed by accident | a | 1 | 0 |
| Marks in translations | b | 0 | 194 |
| Generated and vendored files | c | 5 | 354 |
| Character lists and data | c | 2 | 120 |
| Test data | c | 79 | 42 |
| Keyboard definitions | c | 0 | 51 |
| Legacy encodings | c | 3 | 9 |
| Embeddings in translations | c | 0 | 6 |
| Binary files without a NUL byte | c | 1 | 3 |
| Form feed not alone on its line | c | 1 | 0 |
| Vowel separator before a suffix | c | 0 | 1 |
| All refused commits | | 104 | 1,029 |
<!-- END TABLE: classes -->

[classes.toml](../../../tools/repo-corpus/classes.toml) gives each class its paths, rules and characters, and `repo_corpus.py tables` fails while a refused place has none.

### Hidden characters with no role (a)

- **What:** zero-width spaces doubled or beside a space, zero-width joiners and non-joiners where no writing system defines one (after an independent vowel, beside a space, at a word end after a virama), C1 controls left by a wrong decoding, Hangul fillers, and direction overrides in translated values. TypeScript's Polish, Korean and Chinese compiler messages, git's Irish, Bash's and GCC's Portuguese and Swedish catalogues, Roslyn's Portuguese resources, Khmer LibreOffice messages with U+0098 and U+009A, and Persian, Kurdish, Malayalam and Sinhala translations in Firefox, LibreOffice and MediaWiki.
- **Fix:** none; `prose`, which a translated message gets, deletes the ones that are debris, and `source` refuses them so a reviewer sees them. [Written sources](../indic/written-sources.md) · [Invisible characters that writing systems need](../../legitimate-invisibles.md)

### Unassigned code points (a)

- **What:** U+0B64 at the end of 718 Odia LibreOffice messages, where U+0964 DEVANAGARI DANDA belongs, and U+0590 and U+05FF written literally as the bounds of Hebrew ranges in Sefaria's code, where an escape says what is meant.

### Misplaced byte order mark (a)

- **What:** a U+FEFF before the `#!` of Roslyn's `eng/snap.cs`, which stops the script from running directly, and inside a Nextcloud app file and a Tamil Firefox file, where it does nothing but hide. A leading one is the file's encoding signature, which `source` accepts.

### Hidden characters in a file name (a)

- **What:** Keyman `8feb96f5ce16` added a keyboard in a directory under `release/a/` whose name is two U+200F RIGHT-TO-LEFT MARKs followed by `anglish_dvorak`; the marks have no role in a Latin name and are invisible in a file listing. Each file's name is checked under the policy that judges the file, so the commit is refused although every file in it passes.

### File committed by accident (a)

- **What:** GCC `f6e62242362c` added `gcc/J`, the output of `git blame` with the form feeds of the file it annotated.

### Mark with no letter (a)

- **What:** in extracted values, a combining mark after a space with no letter to sit on: an Arabic kasra in Mazanderani CLDR names, Urdu LibreOffice messages that start with one, and Sinhala messages that type a vowel sign before its consonant.

### Replacement characters (a)

- **What:** in extracted values, U+FFFD where a wrong decoding lost a letter, as in the Tajik LibreOffice name of the Icelandic DOS code page.

### Marks in translations (b)

- **What:** U+200E, U+200F and U+061C in Hebrew, Persian, Arabic, Kurdish and Urdu translations, which fix the reading order of numbers and names beside right-to-left words; U+00AD SOFT HYPHEN in German, Norwegian, Catalan and Armenian messages, where a long word may break; U+2060 WORD JOINER in Burmese messages, where a line must not break.
- **Fix:** the [translation path line](../../recipes.md#check-localization-data-with-direction-marks), `source` with `direction-marks`, `soft-hyphens` and `word-joiners` permitted, for the directories of reviewed translations; a translated message checked one at a time gets `prose`, which accepts all three, in [What each field needs](../../recipes.md#what-each-field-needs). Direction controls and every other hidden character stay refused. [The Unicode Standard 18.0, section 23.2, Layout Controls](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) · [UAX #9, implicit directional marks](https://www.unicode.org/reports/tr9/tr9-52.html#Implicit_Directional_Marks)

### Test data (c)

- **What:** compiler output with ESC colour codes (TypeScript baselines, GCC diagnostics tests, npm snapshots in Node.js), encoding tests with C1 controls, Big5, CP1251, EUC-JP and Shift_JIS (Node.js, PHP, Go, git, Roslyn, GCC's Ada and libstdc++ tests), and a Hebrew test with direction marks in the JDK.
- **Accommodation:** a path line per test directory with the rules its inputs need permitted, and a `skip` line naming each test file that is not UTF-8.

### Legacy encodings (c)

- **What:** GCC's Latin-1 and ISO-8859-7 catalogues (`libcpp/po/ca.po`, `libcpp/po/el.po`, `libstdc++-v3/po/fr.po`) and vendored C# files with a Latin-1 copyright byte, Bash's Latin-1 `ChangeLog` and Afrikaans catalogue, and Firefox's Hunspell dictionaries in the ISO-8859 encodings their `.aff` files declare. No rule reads them until they are converted to UTF-8.
- **Accommodation:** a `skip` line naming each file, so a new file in a legacy encoding is still refused.

### Binary files without a NUL byte (c)

- **What:** PHP's PEAR installer, a PHP stub followed by the archive's bytes, and Organic Maps' drawing rules in `data/drules_proto*.bin`, which are protocol buffers. `.gitattributes` marks both binary, and a binary entry is checked when its first 8,000 bytes hold no NUL byte, git's own test for text, so these are refused as text that is not UTF-8.
- **Accommodation:** a `skip` line naming each file.

### Generated and vendored files (c)

- **What:** Nextcloud's webpack bundles in `dist/`, which carry the hidden characters of the libraries they bundle and which `.gitattributes` marks binary, though they are text, so a pull-request check reads them; `configure` scripts that use BEL as a separator (GCC, Bash), formatted manual pages with backspace overstrike and Info files with U+001F (Bash), Libtool's coloured `ltmain.sh` (PHP), gettext's `en@boldquot.po` with ESC bold (Bash), a Yarn release in emojibase, and vendored code in Node.js, GCC and MediaWiki.
- **Accommodation:** a `skip` line for each generated or vendored file.

### Form feed not alone on its line (c)

- **What:** GCC's `gcc/algol68/Make-lang.in` indents its form feeds. The GNU Coding Standards ask for a form feed alone on its line ("The formfeeds should appear alone on lines by themselves"), which `source` accepts, so an indented one, one with trailing spaces or one before code follows an older habit. [GNU Coding Standards, Formatting Your Source Code](https://www.gnu.org/prep/standards/html_node/Formatting.html)
- **Accommodation:** a path line for the file with `source-controls` permitted.

### Character lists and data (c)

- **What:** Unicode's own data and tools (unicodetools, GCC's `contrib/unicode`, CLDR's collation tables and site documentation), character lists (hyperglot, emojibase's regular expressions, CLDR's exemplar characters), tokenizer vocabularies and language-model data (MoVoC, ricelang), transliteration tests (aksharamukha), and Python's language reference, which uses zero-width spaces to show a literal backquote. They hold the characters themselves, often ahead of the edition.
- **Accommodation:** a path line for the data directory with the rules its characters need permitted.

### Keyboard definitions (c)

- **What:** Keyman's keyboards emit joiners, direction marks and controls, and its experimental ones code points Unicode 18 leaves unassigned.
- **Accommodation:** a path line for `release/` and `experimental/`.

### Embeddings in translations (c)

- **What:** Hebrew, Arabic and Kurdish LibreOffice messages wrap a placeholder in U+202A LEFT-TO-RIGHT EMBEDDING ... U+202C POP DIRECTIONAL FORMATTING inside right-to-left marks, as do some Firefox and MediaWiki strings. The Unicode Bidirectional Algorithm encourages isolates instead of embeddings in new documents, and new translations need neither, since a mark around the placeholder or the program that formats the message isolates it. [UAX #9, section 2](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters)
- **Accommodation:** a path line for each locale whose catalogues hold them, ahead of the translation line, that also permits `direction-embeddings`: rewriting an old message passes, and an override or an isolate added there is still refused, since each has a rule of its own. An embedding alone still reorders code, so `source` keeps refusing it everywhere else. Isolates stay refused too: LibreOffice's catalogues hold 1,392 lines with an embedding and none with an isolate, Firefox's 99 and 1, MediaWiki's 16 and none, CLDR's 6 and none. [Bidirectional controls](../../policies.md#bidirectional-controls) · [LibreOffice's translations](#libreoffices-translations) · [MediaWiki](#mediawiki) · [Firefox's translations](#firefoxs-translations)

### Vowel separator before a suffix (c)

- **What:** U+180E MONGOLIAN VOWEL SEPARATOR before a letter that is not a word-final A or E, as in MediaWiki's Mongolian messages (`languages/i18n/codex/mvf.json`) and the gege converter's notes on spellings. The Unicode Standard names the separator only before a final A or E, which every preset accepts, and writes a separated suffix after U+202F NARROW NO-BREAK SPACE; the separator before a suffix is an older input method's habit. [The Unicode Standard 18.0, section 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/#G27934)
- **Accommodation:** none yet. Permitting `invisibles` for the files would also admit the stray joiners next to the separators, as in MediaWiki's `languages/i18n/datetime/mvf.json`, so the separator needs an owner of its own before a path line can admit it alone.

## What adopting it on an existing repository takes

A repository names its exceptions in `.text-policy`, the policy file the workflow already reads from the pull request's base commit: after the policy line, a path line holds a pattern and either `skip` or a pinned policy, and the first line that matches a path decides. A workflow's own pathspecs would not do, since a pull request can change the workflow it runs under; a pull request that adds a path line is judged without it. Each report names the line that judged a file, and each file a `skip` line leaves out is listed as not checked in every run. [Accommodate what an existing repository holds](../../recipes.md#accommodate-what-an-existing-repository-holds) · [Policy files](../../inspector.md#policy-strings)

The files below are what five of the repositories need for the replayed ranges. `repo_corpus.py accommodate` replays every commit `source` refused under the file and fails if a commit `source` refused for a defect is not refused for one under the file; a commit whose refusal kept only places on lines it did not add is checked again on the lines it adds. It then plants U+202E RIGHT-TO-LEFT OVERRIDE, the Trojan Source character, under each path line: on a new line of a file a policy line covers, or in a new file beside the files a `skip` line names. Under a policy line it also plants U+2067 RIGHT-TO-LEFT ISOLATE, which must be refused, and where the line permits `direction-embeddings`, U+202B RIGHT-TO-LEFT EMBEDDING, alone in the file, which must pass.

### GCC

<!-- BEGIN WITNESS: gcc -->
Refused commits with `source`: 17 (4 of kind a, 13 of kind c); with [gcc.text-policy](../../../tools/repo-corpus/accommodations/gcc.text-policy): 4 (4 of kind a).

```text
$ # planted under gcc/testsuite/ada/acats-4/tests/cxa/cxa3005.a: planted \u202egpj.exe
gcc/testsuite/ada/acats-4/tests/cxa/planted.txt: .text-policy line 28: refused: 1 place on the changed lines
gcc/testsuite/ada/acats-4/tests/cxa/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under gcc/testsuite/gfortran.dg/intrinsic_actual_4.f90: planted \u202egpj.exe
gcc/testsuite/gfortran.dg/planted.txt: .text-policy line 28: refused: 1 place on the changed lines
gcc/testsuite/gfortran.dg/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under gcc/testsuite/rust/compile/macros/builtin/invalid_utf8: planted \u202egpj.exe
gcc/testsuite/rust/compile/macros/builtin/planted.txt: .text-policy line 28: refused: 1 place on the changed lines
gcc/testsuite/rust/compile/macros/builtin/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libstdc++-v3/testsuite/22_locale/*/*/*/2.cc: planted \u202egpj.exe
libstdc++-v3/testsuite/22_locale/codecvt/always_noconv/wchar_t/planted.txt: .text-policy line 29: refused: 1 place on the changed lines
libstdc++-v3/testsuite/22_locale/codecvt/always_noconv/wchar_t/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libstdc++-v3/testsuite/22_locale/collate_byname/named_equivalence.cc: planted \u202egpj.exe
libstdc++-v3/testsuite/22_locale/collate_byname/planted.txt: .text-policy line 29: refused: 1 place on the changed lines
libstdc++-v3/testsuite/22_locale/collate_byname/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libstdc++-v3/testsuite/22_locale/ctype/cons/char/1.cc: planted \u202egpj.exe
libstdc++-v3/testsuite/22_locale/ctype/cons/char/planted.txt: .text-policy line 29: refused: 1 place on the changed lines
libstdc++-v3/testsuite/22_locale/ctype/cons/char/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libstdc++-v3/testsuite/22_locale/time_put/put/char/9780-1.cc: planted \u202egpj.exe
libstdc++-v3/testsuite/22_locale/time_put/put/char/planted.txt: .text-policy line 29: refused: 1 place on the changed lines
libstdc++-v3/testsuite/22_locale/time_put/put/char/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libstdc++-v3/testsuite/27_io/basic_filebuf/cons/wchar_t/10132-1.cc: planted \u202egpj.exe
libstdc++-v3/testsuite/27_io/basic_filebuf/cons/wchar_t/planted.txt: .text-policy line 29: refused: 1 place on the changed lines
libstdc++-v3/testsuite/27_io/basic_filebuf/cons/wchar_t/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libcpp/po/ca.po: planted \u202egpj.exe
libcpp/po/planted.txt: .text-policy: refused: 1 place on the changed lines
libcpp/po/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libstdc++-v3/po/fr.po: planted \u202egpj.exe
libstdc++-v3/po/planted.txt: .text-policy: refused: 1 place on the changed lines
libstdc++-v3/po/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under zlib/contrib/dotzlib/DotZLib/*.cs: planted \u202egpj.exe
zlib/contrib/dotzlib/DotZLib/planted.txt: .text-policy: refused: 1 place on the changed lines
zlib/contrib/dotzlib/DotZLib/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under **/configure: planted \u202egpj.exe
libga68/planted.txt: .text-policy: refused: 1 place on the changed lines
libga68/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libgrust/rustc-lib/core/src/char/methods.rs: planted \u202egpj.exe
libgrust/rustc-lib/core/src/char/planted.txt: .text-policy: refused: 1 place on the changed lines
libgrust/rustc-lib/core/src/char/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under contrib/unicode/emoji-data.txt: planted \u202egpj.exe
contrib/unicode/planted.txt: .text-policy: refused: 1 place on the changed lines
contrib/unicode/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under gcc/testsuite/**: planted \u202egpj.exe
gcc/testsuite/ada/acats-3/elabd.lst: .text-policy line 28: refused: 1 place on the changed lines
gcc/testsuite/ada/acats-3/elabd.lst:6:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under gcc/testsuite/**: planted \u2067isolated\u2069
gcc/testsuite/ada/acats-3/elabd.lst: .text-policy line 28: refused: 2 places on the changed lines
gcc/testsuite/ada/acats-3/elabd.lst:6:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
gcc/testsuite/ada/acats-3/elabd.lst:6:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under libstdc++-v3/testsuite/**: planted \u202egpj.exe
libstdc++-v3/testsuite/ext/unicode/properties.cc: .text-policy line 29: refused: 1 place on the changed lines
libstdc++-v3/testsuite/ext/unicode/properties.cc:129:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under libstdc++-v3/testsuite/**: planted \u2067isolated\u2069
libstdc++-v3/testsuite/ext/unicode/properties.cc: .text-policy line 29: refused: 2 places on the changed lines
libstdc++-v3/testsuite/ext/unicode/properties.cc:129:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
libstdc++-v3/testsuite/ext/unicode/properties.cc:129:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under gcc/algol68/Make-lang.in: planted \u202egpj.exe
gcc/algol68/Make-lang.in: .text-policy line 31: refused: 1 place on the changed lines
gcc/algol68/Make-lang.in:288:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under gcc/algol68/Make-lang.in: planted \u2067isolated\u2069
gcc/algol68/Make-lang.in: .text-policy line 31: refused: 2 places on the changed lines
gcc/algol68/Make-lang.in:288:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
gcc/algol68/Make-lang.in:288:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
```
<!-- END WITNESS: gcc -->

### PHP

<!-- BEGIN WITNESS: php-src -->
Refused commits with `source`: 21 (21 of kind c); with [php-src.text-policy](../../../tools/repo-corpus/accommodations/php-src.text-policy): 0 (none).

```text
$ # planted under ext/standard/tests/file/windows_mb_path/*.phpt: planted \u202egpj.exe
ext/standard/tests/file/windows_mb_path/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/standard/tests/file/windows_mb_path/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/iconv/tests/eucjp2iso2022jp.phpt: planted \u202egpj.exe
ext/iconv/tests/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/iconv/tests/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/mbstring/tests/mb_ereg*.phpt: planted \u202egpj.exe
ext/mbstring/tests/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/mbstring/tests/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/calendar/tests/jdtojewish.phpt: planted \u202egpj.exe
ext/calendar/tests/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/calendar/tests/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/fileinfo/tests/magic*: planted \u202egpj.exe
ext/fileinfo/tests/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/fileinfo/tests/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/intl/tests/msgfmt_format_error4.phpt: planted \u202egpj.exe
ext/intl/tests/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/intl/tests/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/ldap/tests/ldap_set_option_leak_attrvalue_context.phpt: planted \u202egpj.exe
ext/ldap/tests/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/ldap/tests/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/standard/tests/array/sort/locale_sort.phpt: planted \u202egpj.exe
ext/standard/tests/array/sort/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/standard/tests/array/sort/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/standard/tests/image/gh20582.phpt: planted \u202egpj.exe
ext/standard/tests/image/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/standard/tests/image/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/standard/tests/strings/md5_file.phpt: planted \u202egpj.exe
ext/standard/tests/strings/planted.txt: .text-policy line 26: refused: 1 place on the changed lines
ext/standard/tests/strings/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/gd/libgd/gdtestft.c: planted \u202egpj.exe
ext/gd/libgd/planted.txt: .text-policy: refused: 1 place on the changed lines
ext/gd/libgd/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under build/ltmain.sh: planted \u202egpj.exe
build/planted.txt: .text-policy: refused: 1 place on the changed lines
build/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under pear/install-pear-nozlib.phar: planted \u202egpj.exe
pear/planted.txt: .text-policy: refused: 1 place on the changed lines
pear/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/*/tests/**: planted \u202egpj.exe
ext/standard/tests/file/windows_mb_path/util.inc: .text-policy line 26: refused: 1 place on the changed lines
ext/standard/tests/file/windows_mb_path/util.inc:136:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ext/*/tests/**: planted \u2067isolated\u2069
ext/standard/tests/file/windows_mb_path/util.inc: .text-policy line 26: refused: 2 places on the changed lines
ext/standard/tests/file/windows_mb_path/util.inc:136:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
ext/standard/tests/file/windows_mb_path/util.inc:136:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
```
<!-- END WITNESS: php-src -->

### Firefox's translations

<!-- BEGIN WITNESS: firefox-l10n -->
Refused commits with `source`: 239 (72 of kind a, 154 of kind b, 13 of kind c); with [firefox-l10n.text-policy](../../../tools/repo-corpus/accommodations/firefox-l10n.text-policy): 72 (72 of kind a).

```text
$ # planted under hu/extensions/spellcheck/hunspell/hu.aff: planted \u202egpj.exe
hu/extensions/spellcheck/hunspell/planted.txt: .text-policy line 23: refused: 1 place on the changed lines
hu/extensions/spellcheck/hunspell/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ja/extensions/spellcheck/hunspell/en-US.dic: planted \u202egpj.exe
ja/extensions/spellcheck/hunspell/planted.txt: .text-policy line 23: refused: 1 place on the changed lines
ja/extensions/spellcheck/hunspell/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ja-JP-mac/extensions/spellcheck/hunspell/en-US.dic: planted \u202egpj.exe
ja-JP-mac/extensions/spellcheck/hunspell/planted.txt: .text-policy line 23: refused: 1 place on the changed lines
ja-JP-mac/extensions/spellcheck/hunspell/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under pl/extensions/spellcheck/hunspell/pl.aff: planted \u202egpj.exe
pl/extensions/spellcheck/hunspell/planted.txt: .text-policy line 23: refused: 1 place on the changed lines
pl/extensions/spellcheck/hunspell/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under sl/extensions/spellcheck/hunspell/sl.aff: planted \u202egpj.exe
sl/extensions/spellcheck/hunspell/planted.txt: .text-policy line 23: refused: 1 place on the changed lines
sl/extensions/spellcheck/hunspell/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under xh/extensions/spellcheck/hunspell/xh.dic: planted \u202egpj.exe
xh/extensions/spellcheck/hunspell/planted.txt: .text-policy line 23: refused: 1 place on the changed lines
xh/extensions/spellcheck/hunspell/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under zh-TW/extensions/spellcheck/hunspell/en-US.dic: planted \u202egpj.exe
zh-TW/extensions/spellcheck/hunspell/planted.txt: .text-policy line 23: refused: 1 place on the changed lines
zh-TW/extensions/spellcheck/hunspell/planted.txt:1:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ar/**: planted \u202egpj.exe
ar/browser/browser/preferences/preferences.ftl: .text-policy line 17: refused: 1 place on the changed lines
ar/browser/browser/preferences/preferences.ftl:1641:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ar/**: planted \u2067isolated\u2069
ar/browser/browser/preferences/preferences.ftl: .text-policy line 17: refused: 2 places on the changed lines
ar/browser/browser/preferences/preferences.ftl:1641:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
ar/browser/browser/preferences/preferences.ftl:1641:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under ar/**: planted \u202bembedded\u202c
ar/browser/browser/preferences/preferences.ftl: .text-policy line 17: requirements met; the review warns about 2 places (run text-inspect ar/browser/browser/preferences/preferences.ftl)
exit 0
$ # planted under bqi/**: planted \u202egpj.exe
bqi/browser/browser/linuxDesktopEntry.ftl: .text-policy line 18: refused: 1 place on the changed lines
bqi/browser/browser/linuxDesktopEntry.ftl:23:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under bqi/**: planted \u2067isolated\u2069
bqi/browser/browser/linuxDesktopEntry.ftl: .text-policy line 18: refused: 2 places on the changed lines
bqi/browser/browser/linuxDesktopEntry.ftl:23:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
bqi/browser/browser/linuxDesktopEntry.ftl:23:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under bqi/**: planted \u202bembedded\u202c
bqi/browser/browser/linuxDesktopEntry.ftl: .text-policy line 18: requirements met; the review warns about 2 places (run text-inspect bqi/browser/browser/linuxDesktopEntry.ftl)
exit 0
$ # planted under fa/**: planted \u202egpj.exe
fa/browser/browser/preferences/preferences.ftl: .text-policy line 19: refused: 1 place on the changed lines; 4 on other lines
fa/browser/browser/preferences/preferences.ftl:1281:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under fa/**: planted \u2067isolated\u2069
fa/browser/browser/preferences/preferences.ftl: .text-policy line 19: refused: 2 places on the changed lines; 4 on other lines
fa/browser/browser/preferences/preferences.ftl:1281:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
fa/browser/browser/preferences/preferences.ftl:1281:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under fa/**: planted \u202bembedded\u202c
fa/browser/browser/preferences/preferences.ftl: .text-policy line 19: requirements met; the review warns about 2 places (run text-inspect fa/browser/browser/preferences/preferences.ftl)
exit 0
$ # planted under he/**: planted \u202egpj.exe
he/browser/browser/preferences/preferences.ftl: .text-policy line 20: refused: 1 place on the changed lines
he/browser/browser/preferences/preferences.ftl:2106:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under he/**: planted \u2067isolated\u2069
he/browser/browser/preferences/preferences.ftl: .text-policy line 20: refused: 2 places on the changed lines
he/browser/browser/preferences/preferences.ftl:2106:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
he/browser/browser/preferences/preferences.ftl:2106:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under he/**: planted \u202bembedded\u202c
he/browser/browser/preferences/preferences.ftl: .text-policy line 20: requirements met; the review warns about 2 places (run text-inspect he/browser/browser/preferences/preferences.ftl)
exit 0
$ # planted under ur/**: planted \u202egpj.exe
ur/browser/browser/preferences/preferences.ftl: .text-policy line 21: refused: 1 place on the changed lines
ur/browser/browser/preferences/preferences.ftl:1080:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under ur/**: planted \u2067isolated\u2069
ur/browser/browser/preferences/preferences.ftl: .text-policy line 21: refused: 2 places on the changed lines
ur/browser/browser/preferences/preferences.ftl:1080:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
ur/browser/browser/preferences/preferences.ftl:1080:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under ur/**: planted \u202bembedded\u202c
ur/browser/browser/preferences/preferences.ftl: .text-policy line 21: requirements met; the review warns about 2 places (run text-inspect ur/browser/browser/preferences/preferences.ftl)
exit 0
$ # planted under */**: planted \u202egpj.exe
be/browser/browser/preferences/preferences.ftl: .text-policy line 23: refused: 1 place on the changed lines
be/browser/browser/preferences/preferences.ftl:1990:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under */**: planted \u2067isolated\u2069
be/browser/browser/preferences/preferences.ftl: .text-policy line 23: refused: 2 places on the changed lines
be/browser/browser/preferences/preferences.ftl:1990:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
be/browser/browser/preferences/preferences.ftl:1990:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
```
<!-- END WITNESS: firefox-l10n -->

### LibreOffice's translations

<!-- BEGIN WITNESS: libreoffice-translations -->
Refused commits with `source`: 44 (42 of kind a, 2 of kind b); with [libreoffice-translations.text-policy](../../../tools/repo-corpus/accommodations/libreoffice-translations.text-policy): 42 (42 of kind a).

```text
$ # planted under source/ar/**: planted \u202egpj.exe
source/ar/cui/messages.po: .text-policy line 6: refused: 1 place on the changed lines; 3 on other lines
source/ar/cui/messages.po:23368:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/ar/**: planted \u2067isolated\u2069
source/ar/cui/messages.po: .text-policy line 6: refused: 2 places on the changed lines; 3 on other lines
source/ar/cui/messages.po:23368:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/ar/cui/messages.po:23368:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/ar/**: planted \u202bembedded\u202c
source/ar/cui/messages.po: .text-policy line 6: requirements met; the review warns about 2 places (run text-inspect source/ar/cui/messages.po)
exit 0
$ # planted under source/ckb/**: planted \u202egpj.exe
source/ckb/cui/messages.po: .text-policy line 7: refused: 1 place on the changed lines
source/ckb/cui/messages.po:23336:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/ckb/**: planted \u2067isolated\u2069
source/ckb/cui/messages.po: .text-policy line 7: refused: 2 places on the changed lines
source/ckb/cui/messages.po:23336:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/ckb/cui/messages.po:23336:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/ckb/**: planted \u202bembedded\u202c
source/ckb/cui/messages.po: .text-policy line 7: requirements met; the review warns about 2 places (run text-inspect source/ckb/cui/messages.po)
exit 0
$ # planted under source/fa/**: planted \u202egpj.exe
source/fa/cui/messages.po: .text-policy line 8: refused: 1 place on the changed lines; 14 on other lines
source/fa/cui/messages.po:23875:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/fa/**: planted \u2067isolated\u2069
source/fa/cui/messages.po: .text-policy line 8: refused: 2 places on the changed lines; 14 on other lines
source/fa/cui/messages.po:23875:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/fa/cui/messages.po:23875:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/fa/**: planted \u202bembedded\u202c
source/fa/cui/messages.po: .text-policy line 8: requirements met; the review warns about 2 places (run text-inspect source/fa/cui/messages.po)
exit 0
$ # planted under source/he/**: planted \u202egpj.exe
source/he/cui/messages.po: .text-policy line 9: refused: 1 place on the changed lines
source/he/cui/messages.po:23384:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/he/**: planted \u2067isolated\u2069
source/he/cui/messages.po: .text-policy line 9: refused: 2 places on the changed lines
source/he/cui/messages.po:23384:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/he/cui/messages.po:23384:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/he/**: planted \u202bembedded\u202c
source/he/cui/messages.po: .text-policy line 9: requirements met; the review warns about 2 places (run text-inspect source/he/cui/messages.po)
exit 0
$ # planted under source/om/**: planted \u202egpj.exe
source/om/cui/messages.po: .text-policy line 10: refused: 1 place on the changed lines
source/om/cui/messages.po:23966:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/om/**: planted \u2067isolated\u2069
source/om/cui/messages.po: .text-policy line 10: refused: 2 places on the changed lines
source/om/cui/messages.po:23966:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/om/cui/messages.po:23966:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/om/**: planted \u202bembedded\u202c
source/om/cui/messages.po: .text-policy line 10: requirements met; the review warns about 2 places (run text-inspect source/om/cui/messages.po)
exit 0
$ # planted under source/skr/**: planted \u202egpj.exe
source/skr/avmedia/messages.po: .text-policy line 11: refused: 1 place on the changed lines
source/skr/avmedia/messages.po:172:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/skr/**: planted \u2067isolated\u2069
source/skr/avmedia/messages.po: .text-policy line 11: refused: 2 places on the changed lines
source/skr/avmedia/messages.po:172:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/skr/avmedia/messages.po:172:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/skr/**: planted \u202bembedded\u202c
source/skr/avmedia/messages.po: .text-policy line 11: requirements met; the review warns about 2 places (run text-inspect source/skr/avmedia/messages.po)
exit 0
$ # planted under source/ta/**: planted \u202egpj.exe
source/ta/cui/messages.po: .text-policy line 12: refused: 1 place on the changed lines; 2 on other lines
source/ta/cui/messages.po:23455:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/ta/**: planted \u2067isolated\u2069
source/ta/cui/messages.po: .text-policy line 12: refused: 2 places on the changed lines; 2 on other lines
source/ta/cui/messages.po:23455:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/ta/cui/messages.po:23455:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/ta/**: planted \u202bembedded\u202c
source/ta/cui/messages.po: .text-policy line 12: requirements met; the review warns about 2 places (run text-inspect source/ta/cui/messages.po)
exit 0
$ # planted under source/ug/**: planted \u202egpj.exe
source/ug/cui/messages.po: .text-policy line 13: refused: 1 place on the changed lines; 8 on other lines
source/ug/cui/messages.po:23442:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/ug/**: planted \u2067isolated\u2069
source/ug/cui/messages.po: .text-policy line 13: refused: 2 places on the changed lines; 8 on other lines
source/ug/cui/messages.po:23442:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/ug/cui/messages.po:23442:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under source/ug/**: planted \u202bembedded\u202c
source/ug/cui/messages.po: .text-policy line 13: requirements met; the review warns about 2 places (run text-inspect source/ug/cui/messages.po)
exit 0
$ # planted under source/**: planted \u202egpj.exe
source/ab/avmedia/messages.po: .text-policy line 15: refused: 1 place on the changed lines
source/ab/avmedia/messages.po:173:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under source/**: planted \u2067isolated\u2069
source/ab/avmedia/messages.po: .text-policy line 15: refused: 2 places on the changed lines
source/ab/avmedia/messages.po:173:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
source/ab/avmedia/messages.po:173:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
```
<!-- END WITNESS: libreoffice-translations -->

### MediaWiki

<!-- BEGIN WITNESS: mediawiki -->
Refused commits with `source`: 104 (71 of kind a, 11 of kind b, 22 of kind c); with [mediawiki.text-policy](../../../tools/repo-corpus/accommodations/mediawiki.text-policy): 88 (66 of kind a, 22 of kind c).

```text
$ # planted under languages/i18n/ckb.json: planted \u202egpj.exe
languages/i18n/ckb.json: .text-policy line 5: refused: no place on the changed lines among the first 64 rule matches, which a refusal keeps, but places past them may be, so the check is incomplete; 64 on other lines
exit 1
$ # planted under languages/i18n/ckb.json: planted \u2067isolated\u2069
languages/i18n/ckb.json: .text-policy line 5: refused: no place on the changed lines among the first 64 rule matches, which a refusal keeps, but places past them may be, so the check is incomplete; 64 on other lines
exit 1
$ # planted under languages/i18n/ckb.json: planted \u202bembedded\u202c
languages/i18n/ckb.json: .text-policy line 5: requirements met; the review warns about 2 places (run text-inspect languages/i18n/ckb.json)
exit 0
$ # planted under languages/i18n/lki.json: planted \u202egpj.exe
languages/i18n/lki.json: .text-policy line 6: refused: 1 place on the changed lines; 13 on other lines
languages/i18n/lki.json:2705:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under languages/i18n/lki.json: planted \u2067isolated\u2069
languages/i18n/lki.json: .text-policy line 6: refused: 2 places on the changed lines; 13 on other lines
languages/i18n/lki.json:2705:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
languages/i18n/lki.json:2705:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under languages/i18n/lki.json: planted \u202bembedded\u202c
languages/i18n/lki.json: .text-policy line 6: requirements met; the review warns about 2 places (run text-inspect languages/i18n/lki.json)
exit 0
$ # planted under languages/i18n/lrc.json: planted \u202egpj.exe
languages/i18n/lrc.json: .text-policy line 7: refused: 1 place on the changed lines; 16 on other lines
languages/i18n/lrc.json:2602:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under languages/i18n/lrc.json: planted \u2067isolated\u2069
languages/i18n/lrc.json: .text-policy line 7: refused: 2 places on the changed lines; 16 on other lines
languages/i18n/lrc.json:2602:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
languages/i18n/lrc.json:2602:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under languages/i18n/lrc.json: planted \u202bembedded\u202c
languages/i18n/lrc.json: .text-policy line 7: requirements met; the review warns about 2 places (run text-inspect languages/i18n/lrc.json)
exit 0
$ # planted under languages/i18n/ur.json: planted \u202egpj.exe
languages/i18n/ur.json: .text-policy line 8: refused: 1 place on the changed lines; 4 on other lines
languages/i18n/ur.json:3466:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under languages/i18n/ur.json: planted \u2067isolated\u2069
languages/i18n/ur.json: .text-policy line 8: refused: 2 places on the changed lines; 4 on other lines
languages/i18n/ur.json:3466:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
languages/i18n/ur.json:3466:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under languages/i18n/ur.json: planted \u202bembedded\u202c
languages/i18n/ur.json: .text-policy line 8: requirements met; the review warns about 2 places (run text-inspect languages/i18n/ur.json)
exit 0
$ # planted under languages/i18n/**: planted \u202egpj.exe
languages/i18n/ang.json: .text-policy line 11: refused: 1 place on the changed lines
languages/i18n/ang.json:1046:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under languages/i18n/**: planted \u2067isolated\u2069
languages/i18n/ang.json: .text-policy line 11: refused: 2 places on the changed lines
languages/i18n/ang.json:1046:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
languages/i18n/ang.json:1046:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
$ # planted under includes/*/i18n/**: planted \u202egpj.exe
includes/Api/i18n/pt-br.json: .text-policy line 12: refused: 1 place on the changed lines
includes/Api/i18n/pt-br.json:1895:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
exit 1
$ # planted under includes/*/i18n/**: planted \u2067isolated\u2069
includes/Api/i18n/pt-br.json: .text-policy line 12: refused: 2 places on the changed lines
includes/Api/i18n/pt-br.json:1895:9: error[direction-isolates]: U+2067 RIGHT-TO-LEFT ISOLATE
includes/Api/i18n/pt-br.json:1895:18: error[direction-isolates]: U+2069 POP DIRECTIONAL ISOLATE
exit 1
```
<!-- END WITNESS: mediawiki -->

## Rerun the check

The repositories, their pinned commits and the rules that chose them are in [sources.toml](../../../tools/repo-corpus/sources.toml); no repository data is kept here. The steps that check text build `text-inspect` and its C library from the checkout they run from, and refuse a build of any commit but the one `sources.toml` names under `text_inspect`, so run them from a checkout of that commit; `tables` reads their results with this checkout's [classes.toml](../../../tools/repo-corpus/classes.toml). From the top of this checkout, with 30 GB free in `ROOT`:

```sh
git worktree add ../pinned "$(sed -n 's/^text_inspect = "\(.*\)"/\1/p' text-policy/tools/repo-corpus/sources.toml)"
pinned=../pinned/text-policy/tools/repo-corpus/repo_corpus.py
tool=text-policy/tools/repo-corpus/repo_corpus.py
sources=text-policy/tools/repo-corpus/sources.toml
uv run --offline --no-project python -I $pinned run --sources $sources --root ROOT
uv run --offline --no-project python -I $pinned values --sources $sources --root ROOT
uv run --offline --no-project python -I $tool controls --sources $sources --root ROOT
uv run --offline --no-project python -I $tool accommodate --sources $sources --root ROOT --allow-any-version \
    --only gcc.gnu.org_git_gcc --policy-file text-policy/tools/repo-corpus/accommodations/gcc.text-policy \
    --page text-policy/docs/evidence/repos/repositories.md
uv run --offline --no-project python -I $tool tables --sources $sources --root ROOT \
    --page text-policy/docs/evidence/repos/repositories.md
```

`run` clones each repository under `ROOT/clones` with the history its range needs, checks it into `ROOT/results`, and resumes where an earlier run with the same build stopped. It reads the clones with git plumbing and never checks out, builds or runs anything from them. `values` checks the extracted values, `controls` confirms that the real defects listed below are still found, `accommodate` replays a repository under a `.text-policy` with this checkout's build, whose engine is the pinned one's, and writes its block above (`php_php-src` with `php-src.text-policy`, `mozilla-l10n_firefox-l10n` with `firefox-l10n.text-policy`, `LibreOffice_translations` with `libreoffice-translations.text-policy`, `wikimedia_mediawiki` with `mediawiki.text-policy`), `tables` rewrites the tables on this page, and `findings --out FILE` groups every refused place by rule, character and surrounding script for review. The commands on this page name a clone as `ROOT/clones/NAME.git`, as `run` creates it.

## What was checked

**Flagship repositories.** For each of the ten languages GitHub's Octoverse 2025 ranks highest by contributors, the repository where its reference compiler, interpreter or runtime is developed, or its most-used implementation where there is no reference one, plus git, since every repository's changes pass through it. Each is pinned at the first final tags of its two most recent feature releases published by 2026-12-24. JavaScript has no reference implementation and V8 publishes no releases, so Node.js stands for it; C++ has none either, so GCC does, the compiler 70% of C++ developers use. [Octoverse 2025](https://github.blog/news-insights/octoverse/octoverse-a-new-developer-joins-github-every-second-as-ai-leads-typescript-to-1/), [JetBrains State of C++ 2025](https://lp.jetbrains.com/the-state-of-cpp-2025/)

**Unicode-spanning repositories.** The candidates came from four categories: projects that keep their translations in git, language-data repositories, text libraries for particular writing systems, and emoji and font repositories. 50 were chosen from the four categories by hand and 40 came from a research report's catalogue; each was measured on a shallow clone before it could count, and `sources.toml` marks which came from where. A file counts as text in a script when it holds at least 100 characters of that script and at most four scripts do, which keeps code charts and test tables from counting. The greedy choice repeatedly added the candidate covering the most new scripts and (script, feature) pairs, until no candidate added one; it chose 24. This set is a stress grid for the rules, not a sample: its counts say where the rules meet real text, never how often a repository has a problem.

**Pull-request replays.** Every non-merge commit is checked as a pull request: `git --attr-source=COMMIT diff -U0 PARENT COMMIT` with `--changed-lines`, on the files the commit adds or modifies, as committed. Passing `--attr-source=COMMIT` makes bare clones read each commit's `.gitattributes` just as a checkout does, so a file it marks binary, such as Nextcloud's `/dist/*`, is diffed as binary, as on a CI runner. The check then probes each binary entry as `--skip-binary` does: one with a NUL byte in its first 8,000 bytes, such as an image, a font or a DLL, is named as not checked, and one without, such as Nextcloud's bundles, is checked on every line. A refused commit is one where the policy refuses a place on a line the commit adds, or where a changed file is not UTF-8, even if its non-UTF-8 byte is on an unchanged line, since decoding stops before rules run. Flagship repositories replay every non-merge commit between their two tags with `source`; Unicode-spanning repositories replay every commit since 2025-12-24T00:00Z with `source`.

**Whole-tree scans.** Every regular file of the pinned tree is checked with `source`, `prose` and the default review. A file with a NUL byte or bytes that are not UTF-8 is skipped, and one over the 8 MiB input cap is not evaluated; the tables count both separately.

**Extracted values.** For the Unicode-spanning repositories, the human-readable values were also extracted and admitted one by one, each under `prose`, the policy of a [translated message](../../recipes.md#what-each-field-needs): CLDR and SIL locale data, gettext `msgstr`, JSON message files, Android strings, Fluent and properties files, and Google Fonts language data. Exemplar sets and other character lists count as character inventories, and keyboard definitions are kept apart, since neither is text a person wrote. 22,553,680 values, 8,247,772 of them distinct, were admitted through the C library.

## Flagship repositories

Commits counts the commits checked, without those that only delete files or change nothing a text check reads. Refused and Stopped count commits, Stopped meaning a check that ended on a cap; no replay failed. Files, Files refused and Too large count the files of the tree at the later tag under `source`, which a whole-tree scan checks up to 8 MiB each.

<!-- BEGIN TABLE: flagship -->
| Language | Repository | Release tags | Commits | Refused | Stopped | Files | Files refused | Too large |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TypeScript | [microsoft/TypeScript](https://github.com/microsoft/TypeScript) | v7.0.2 to v7.1.2 | 732 | 40 | 0 | 69,747 | 824 | 0 |
| Python | [python/cpython](https://github.com/python/cpython) | v3.14.0 to v3.15.0 | 5,619 | 2 | 0 | 5,454 | 30 | 0 |
| JavaScript | [nodejs/node](https://github.com/nodejs/node) | v25.0.0 to v26.0.0 | 1,213 | 9 | 0 | 46,953 | 136 | 2 |
| Java | [openjdk/jdk](https://github.com/openjdk/jdk) | jdk-26-ga to jdk-27-ga | 2,349 | 1 | 0 | 69,460 | 92 | 0 |
| C# | [dotnet/roslyn](https://github.com/dotnet/roslyn) | v10.0.4 to v11.0.0 | 3,329 | 5 | 0 | 20,294 | 43 | 1 |
| PHP | [php/php-src](https://github.com/php/php-src) | php-8.5.0 to php-8.6.0 | 3,548 | 21 | 0 | 28,027 | 298 | 2 |
| Shell | [bash](https://git.savannah.gnu.org/git/bash) | bash-5.2 to bash-5.3 | 40 | 2 | 0 | 1,550 | 37 | 0 |
| C++ | [gcc](https://gcc.gnu.org/git/gcc) | releases/gcc-15.1.0 to releases/gcc-16.1.0 | 8,818 | 17 | 0 | 157,880 | 246 | 1 |
| HCL | [hashicorp/hcl](https://github.com/hashicorp/hcl) | v2.25.0 to v2.26.0 | 38 | 0 | 0 | 383 | 0 | 0 |
| Go | [golang/go](https://github.com/golang/go) | go1.26.0 to go1.27.0 | 1,723 | 5 | 0 | 14,843 | 33 | 0 |
| git | [git/git](https://github.com/git/git) | v2.56.0 to v2.98.0 | 704 | 2 | 0 | 4,859 | 16 | 0 |
<!-- END TABLE: flagship -->

TypeScript's range from v7.0.2 to v7.1.2 has 736 commits once the clone reaches far enough back; a clone cut at 2025 made 380 older commits look new, which `run` now refuses. Roslyn's range holds 1,119 commits from 2018 to 2024 that a merged-in history brought into the release, among them root commits, which are replayed against the empty tree.

## Unicode-spanning repositories

<!-- BEGIN TABLE: unicode -->
| Step | Repository | Pinned commit | Commits checked | Refused | Stopped at a cap | Files in the tree | Refused by `source` | Refused by `prose` |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | [unicode-org/cldr](https://github.com/unicode-org/cldr) | `c8f03665aafd` | 764 | 50 | 0 | 7,277 | 274 | 529 |
| 2 | [virtualvinodh/aksharamukha-python](https://github.com/virtualvinodh/aksharamukha-python) | `09df29813a7a` | 12 | 8 | 0 | 855 | 30 | 65 |
| 3 | [keymanapp/keyboards](https://github.com/keymanapp/keyboards) | `4f5c68440d57` | 1,262 | 53 | 0 | 14,965 | 547 | 1,356 |
| 4 | [googlefonts/lang](https://github.com/googlefonts/lang) | `732e9ed80b57` | 32 | 0 | 0 | 2,164 | 62 | 60 |
| 5 | [LibreOffice/translations](https://github.com/LibreOffice/translations) | `da48e72c3146` | 63 | 44 | 0 | 25,867 | 788 | 517 |
| 6 | [unicode-org/cldr-json](https://github.com/unicode-org/cldr-json) | `7d2b9cb11cec` | 25 | 6 | 0 | 26,846 | 1,519 | 360 |
| 7 | [wikimedia/mediawiki](https://github.com/wikimedia/mediawiki) | `22b01e67d253` | 4,081 | 104 | 0 | 12,960 | 244 | 150 |
| 8 | [hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) | `525f9b560de4` | 0 | 0 | 0 | 363 | 59 | 79 |
| 9 | [unicode-org/unicodetools](https://github.com/unicode-org/unicodetools) | `243a758f24ad` | 354 | 78 | 0 | 6,953 | 290 | 355 |
| 10 | [hailaykidu/MoVoC](https://github.com/hailaykidu/MoVoC) | `380a02a6a57b` | 148 | 8 | 0 | 269 | 18 | 18 |
| 11 | [google/language-resources](https://github.com/google/language-resources) | `a90601024f07` | 0 | 0 | 0 | 1,925 | 26 | 127 |
| 12 | [silnrsi/sldr](https://github.com/silnrsi/sldr) | `6ce8c0702dc6` | 33 | 4 | 0 | 4,129 | 857 | 916 |
| 13 | [milesj/emojibase](https://github.com/milesj/emojibase) | `eccb5b07e696` | 8 | 2 | 0 | 647 | 12 | 43 |
| 14 | [silnrsi/font-padauk](https://github.com/silnrsi/font-padauk) | `306e1a9b8334` | 3 | 0 | 0 | 2,024 | 7 | 14 |
| 15 | [kaunghtetsan275/ricelang](https://github.com/kaunghtetsan275/ricelang) | `21305d824714` | 64 | 8 | 0 | 86 | 29 | 35 |
| 16 | [nextcloud/server](https://github.com/nextcloud/server) | `b5c60d1dc021` | 6,171 | 368 | 0 | 17,996 | 84 | 27 |
| 17 | [mozilla-l10n/firefox-l10n](https://github.com/mozilla-l10n/firefox-l10n) | `10e318a3a5ae` | 17,203 | 239 | 0 | 45,794 | 952 | 261 |
| 18 | [gege-mn/gege-converter](https://github.com/gege-mn/gege-converter) | `20fb6b8c3398` | 20 | 1 | 0 | 98 | 5 | 4 |
| 19 | [PyThaiNLP/pythainlp](https://github.com/PyThaiNLP/pythainlp) | `ed01f9add341` | 1,283 | 7 | 0 | 477 | 5 | 55 |
| 20 | [Ezhil-Language-Foundation/open-tamil](https://github.com/Ezhil-Language-Foundation/open-tamil) | `5ce20bd727a6` | 0 | 0 | 0 | 1,081 | 16 | 40 |
| 21 | [Sefaria/Sefaria-Project](https://github.com/Sefaria/Sefaria-Project) | `02751e3f2f57` | 1,801 | 21 | 0 | 3,802 | 26 | 25 |
| 22 | [open-korean-text/open-korean-text](https://github.com/open-korean-text/open-korean-text) | `74cc4ae7d3da` | 0 | 0 | 0 | 98 | 2 | 2 |
| 23 | [rosettatype/hyperglot](https://github.com/rosettatype/hyperglot) | `12d0c093c800` | 121 | 6 | 0 | 1,670 | 63 | 48 |
| 24 | [organicmaps/organicmaps](https://github.com/organicmaps/organicmaps) | `7af3aab267f6` | 2,156 | 22 | 0 | 11,620 | 17 | 10 |
<!-- END TABLE: unicode -->

## Extracted values

Groups of at least 20 distinct values that `prose`, the policy of a translated message, refuses, by class and kind of value.

<!-- BEGIN TABLE: values -->
| Class | Kind | Rule | Kind of value | Distinct values | Repositories |
| --- | --- | --- | --- | ---: | ---: |
| Hidden characters with no role | a | `invisibles` | localization | 1,711 | 5 |
| Hidden characters with no role | a | `invisibles` | locale data | 751 | 3 |
| Unassigned code points | a | `unassigned` | localization | 721 | 1 |
| Mark with no letter | a | `detached-marks` | locale data | 657 | 3 |
| Mark with no letter | a | `detached-marks` | localization | 314 | 5 |
| Mark with no letter | a | `detached-marks` | language data | 126 | 1 |
| Hidden characters with no role | a | `controls-except-tab-lf` | localization | 89 | 2 |
| Hidden characters with no role | a | `invisibles` | language data | 46 | 1 |
| Replacement characters | a | `replacement-characters` | localization | 39 | 2 |
| Embeddings in translations | c | `direction-embeddings` | localization | 1,871 | 3 |
| Character lists and data | c | `detached-marks` | locale data | 827 | 1 |
| Vowel separator before a suffix | c | `invisibles` | language data | 113 | 1 |
| Vowel separator before a suffix | c | `invisibles` | locale data | 102 | 2 |
| Vowel separator before a suffix | c | `invisibles` | localization | 34 | 1 |
<!-- END TABLE: values -->

## File census

Text files in the scanned trees, by case. `source` accepts a leading byte order mark unless it comes before `#!` or the file has another refusal, and a form feed alone on its line.

Byte order marks, as files: a leading one and whether `source` accepts the file, a doubled one, one before `#!`, and one inside the file:

<!-- BEGIN TABLE: census-bom -->
| Repository | Leading BOM | Accepted | Refused | Doubled | Before `#!` | Inside |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| microsoft/TypeScript | 832 | 825 | 7 | 0 | 0 | 13 |
| python/cpython | 164 | 164 | 0 | 0 | 0 | 0 |
| nodejs/node | 18 | 15 | 3 | 1 | 2 | 6 |
| openjdk/jdk | 1 | 1 | 0 | 0 | 0 | 0 |
| dotnet/roslyn | 19,176 | 19,142 | 34 | 0 | 1 | 6 |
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
- **Command:** `git -C ROOT/clones/microsoft_TypeScript.git show 715a8bf8d11b6ffac48be74167ea8caefa09e7a7:tsc/internal/diagnostics/loc/pl-PL.generated.json | text-inspect --policy source --stdin-filename pl-PL.generated.json -`

### A doubled zero-width space across projects

- **Where:** git/git `po/ga.po` line 18198 at v2.98.0 (`dec13ab65fd1479d0d70a320aeac692fd289dcf2`); GNU Bash `po/pt_BR.po` line 4656 at bash-5.3 (`b8c60bc9ca365f8261fa97900b6fa939f6ebc303`); GCC `gcc/po/sv.po` and a comment in `gcc/config/xtensa/xtensa.cc`; dotnet/roslyn Portuguese `.xlf` files; CLDR Lao and Marathi annotations.
- **What:** U+200B U+200B in the middle of an ordinary sentence, in Irish, Portuguese, Swedish, Korean and English text alike. The pair has no role in any of these languages.
- **Command:** `git -C ROOT/clones/git_git.git show dec13ab65fd1479d0d70a320aeac692fd289dcf2:po/ga.po | text-inspect --policy source --stdin-filename ga.po -`

### A Cyrillic letter in a file name

- **Where:** microsoft/TypeScript `tsc/internal/diagnostics/loc/ru-RU.generated.json` line 567 at v7.1.2.
- **What:** the Russian message names "tsconfig.js" followed by U+0441 CYRILLIC SMALL LETTER ES where "on" belongs, so the file name it tells the user to create does not exist. The review reports it as a mixed-script word.
- **Command:** `git -C ROOT/clones/microsoft_TypeScript.git show 715a8bf8d11b6ffac48be74167ea8caefa09e7a7:tsc/internal/diagnostics/loc/ru-RU.generated.json | text-inspect --detail --stdin-filename ru-RU.generated.json -`

### Akan spelled with Greek and Cyrillic letters

- **Where:** unicode-org/cldr `common/annotations/ak.xml`, for example lines 17 and 149, at `c8f03665aafde887915b11c43f249acab9af3758`.
- **What:** Akan emoji names write the open e as U+03B5 GREEK SMALL LETTER EPSILON or U+0511 CYRILLIC SMALL LETTER REVERSED ZE instead of U+025B LATIN SMALL LETTER OPEN E. They look the same and sort, search and spell-check differently. `label` refuses each as a mixed-script word. Akan's three CLDR files have 8,669 places where such a letter touches a Latin one, most of the Greek and Cyrillic mixed-script groups in the values table; Kabyle has 32 more.
- **Command:** `git -C ROOT/clones/unicode-org_cldr.git show c8f03665aafde887915b11c43f249acab9af3758:common/annotations/ak.xml | sed -n 17p | sed -E 's/.*>([^<]*)<.*/\1/' | tr -d '\n' | text-inspect --policy label -`

### An unassigned code point in Odia messages

- **Where:** LibreOffice/translations `source/or/`, for example `source/or/basctl/messages.po` line 41, at `da48e72c31464c0c6193df2502a680aedc086bcc`.
- **What:** 718 distinct Odia messages end sentences with U+0B64, which is unassigned in the Oriya block, instead of U+0964 DEVANAGARI DANDA, which Odia uses. Fonts show nothing or a box.
- **Command:** `git -C ROOT/clones/LibreOffice_translations.git show da48e72c31464c0c6193df2502a680aedc086bcc:source/or/basctl/messages.po | text-inspect --policy source --stdin-filename messages.po -`

### Stray joiners and selectors in CLDR

- **Where:** unicode-org/cldr at `c8f03665aafde887915b11c43f249acab9af3758`: `common/annotations/my.xml` line 737, `common/main/mn_Mong_MN.xml` line 61, `docs/ldml/tr35-collation.md` line 209, `common/annotations/ne.xml` line 265 and `common/annotations/si.xml` line 1680.
- **What:** U+FFFC OBJECT REPLACEMENT CHARACTER at the end of a Burmese annotation; a doubled U+180B MONGOLIAN FREE VARIATION SELECTOR ONE; a doubled U+FE0F VARIATION SELECTOR-16 in the collation specification; U+200D ZERO WIDTH JOINER between a Nepali vowel sign and a letter, and after a Sinhala independent vowel, where no joining is defined.
- **Command:** `git -C ROOT/clones/unicode-org_cldr.git show c8f03665aafde887915b11c43f249acab9af3758:common/annotations/my.xml | text-inspect --policy source --stdin-filename my.xml -`

### Other defects in text

- **Where:** python/cpython `Doc/glossary.rst` line 326 at v3.15.0 (`d220409a13b77de7a6c30abe16ea90db01528edc`); git/git `Documentation/RelNotes/2.3.0.adoc` line 98 at v2.98.0; CLDR `common/main/mzn.xml` line 30 and `common/main/bqi.xml` line 2677.
- **What:** "key U+00AD value" in the glossary, which renders as "keyvalue"; U+3000 IDEOGRAPHIC SPACE at the end of an English line; an Arabic kasra after a space in Mazanderani, with no letter to sit on; a doubled U+200C ZERO WIDTH NON-JOINER in Bakhtiari.
- **Command:** `git -C ROOT/clones/python_cpython.git show d220409a13b77de7a6c30abe16ea90db01528edc:Doc/glossary.rst | text-inspect --policy source --stdin-filename glossary.rst -`

### A byte order mark before #! and inside files

- **Where:** nodejs/node `deps/v8/third_party/ittapi/buildall.py` at v26.0.0 (`1eaf8a9bd9b665c104bc49f1890e962dddc87d8c`); dotnet/roslyn `eng/snap.cs` at v11.0.0 (`3a38d0c1ca5f8d11dcbb01400ec26eff6d51f609`); keymanapp/keyboards `legacy/a/amazigh_lat/source/help/amazigh_lat.php` line 7 at `4f5c68440d57f6df93837e12f9e29fd70b71874a`.
- **What:** a signature before `#!` stops the kernel from recognising the script, so running it directly fails or hands it to the wrong interpreter; `source` refuses it and the review names it `bom-before-shebang`. The Keyman help page has a second U+FEFF at line 7, inside the file, where it does nothing but hide.
- **Command:** `git -C ROOT/clones/nodejs_node.git show 1eaf8a9bd9b665c104bc49f1890e962dddc87d8c:deps/v8/third_party/ittapi/buildall.py | text-inspect --stdin-filename buildall.py -`

## Since the previous measurement

The previous measurement used a build in which `bidi-controls` matched every direction control and `invisibles` matched them too, so a place with one counted under both rules and no path line could admit embeddings alone. Its pull-request check also left out every file git records as binary and checked no file name. On the same commits:

- **Totals:** 104 flagship commits refused of 28,113, from 103, and 1,029 Unicode-spanning commits of 35,604, from 680. The defects are the same but one: a directory name in Keyman with two right-to-left marks, which only the name check sees.
- **Binary entries:** a file git records as binary is now checked when it reads as text. 345 Nextcloud commits change bundles in `dist/`, which `.gitattributes` marks binary and which hold the hidden characters of the libraries they bundle; PHP's PEAR installer and Organic Maps' drawing rules, which have no NUL byte in their first 8,000 bytes, are refused as text that is not UTF-8. Fonts, icons, DLLs, compiled keyboards and shaders whose first bytes happen to look like UTF-16 are named as not checked, as they were before.
- **Embeddings:** each is now `direction-embeddings` alone, and the translation lines of Firefox, LibreOffice and MediaWiki admit them for the locales that hold them; Firefox's translations, which refused 7 commits that rewrote old embeddings under the previous file, now refuse none of them.
- **Extracted values:** the 21 values with an override counted under `invisibles` as well before; they now count once, under `direction-overrides`, below the table's threshold of 20.
- **Accommodations:** Firefox's file left out every Hunspell dictionary, which hid a zero-width space in the English dictionary, a byte order mark in the Tamil one and joiners in the Persian one, all in UTF-8 files. Its `skip` lines now name the ten dictionaries in ISO-8859 encodings alone.

## How the tool behaved

- **Caps:** a pull-request check streams a file of any size, so no replay stopped; the whole-tree scans pass `--input-bytes 8388608`, and a file over it, such as SQLite's amalgamation in Node.js (`deps/sqlite/sqlite3.c`, 9.4 MB), is counted as too large rather than checked. Nextcloud's `.gitattributes` marks `/dist/* binary`, so a checkout's `git diff` leaves `dist/core-common.js.map` out.
- **Submodules:** `--changed-lines` names a submodule bump as not checked, since a gitlink has no text, and checks the other files; TypeScript `988210480d4d87b1de176a28974ef4a7292ab4d1` is one.
- **Shallow clones:** a range is only as complete as the clone. `run` refuses a range that reaches the clone's shallow boundary, and clones far enough back for TypeScript and Roslyn.
