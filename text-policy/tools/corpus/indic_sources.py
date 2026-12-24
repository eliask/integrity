"""Independent-source check for contested Indic and Ol Chiki joiner spellings.

For each construction defined in constructions.py, finds every word spelling in FLORES-200
dev+devtest and in pinned clones of localization, locale-data, prose and wordlist repositories,
and counts the same-word matches with FLORES per source and per independent lineage. Offline:
it reads the clones with `git grep` at their HEAD commit (no checkout, no code from them runs)
and records the commit it read. Literal controls and the escapes backslash-u XXXX, backslash-u{XXXX}, &#xXXXX; and
&#NNNN; are decoded before matching. Invisible characters are printed as U+XXXX.

Usage: indic_sources.py CORPORA_DIR OUT_DIR
Counts are leads, not a verdict: a same-word match in two lineages never
promotes a spelling to established practice on its own ."""
import bz2, collections, json, pathlib, re, subprocess, sys, unicodedata

# The constructions: a control run is a maximal run of U+200B, U+200C, U+200D, U+2060 and
# U+FEFF, classified by the scalar before it, the run and the scalar after it. A word is the
# maximal run of letters, marks and those controls around the run, in NFC, which keeps joiners.
import unicodedata

CONTROLS = {0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF}
ZWSP, ZWNJ, ZWJ = chr(0x200B), chr(0x200C), chr(0x200D)
CHILLUS = set(range(0x0D54, 0x0D57)) | set(range(0x0D7A, 0x0D80))
VIRAMA_SCRIPTS = {0x0CCD: 'Kannada', 0x0D4D: 'Malayalam', 0x09CD: 'Bengali', 0x0B4D: 'Odia',
                  0x0C4D: 'Telugu', 0x094D: 'Devanagari'}


def script(c):
    try:
        name = unicodedata.name(c)
    except ValueError:
        return None
    for s in ('OL CHIKI', 'KANNADA', 'MALAYALAM', 'BENGALI', 'ORIYA', 'TELUGU', 'DEVANAGARI',
              'SINHALA', 'TAMIL', 'GUJARATI', 'GURMUKHI', 'MYANMAR', 'KHMER', 'THAI', 'TIBETAN',
              'JAVANESE', 'BALINESE', 'SUNDANESE', 'LAO'):
        if name.startswith(s + ' '):
            return {'ORIYA': 'Odia', 'OL CHIKI': 'Ol Chiki'}.get(s, s.title())
    return None


def is_word_char(c):
    return unicodedata.category(c)[0] in 'LM' or ord(c) in CONTROLS


def is_letter(c):
    return c is not None and unicodedata.category(c)[0] == 'L'


def boundary(c):
    """A word boundary after a run: the end, or anything that is not a letter, mark or control."""
    return c is None or not is_word_char(c)


def esc(s):
    """Letters stay; every invisible or non-printing scalar becomes <U+XXXX>."""
    out = []
    for c in s:
        cat = unicodedata.category(c)
        if ord(c) in CONTROLS or cat in ('Cf', 'Cc', 'Zs', 'Zl', 'Zp') and c != ' ':
            out.append(f'<U+{ord(c):04X}>')
        else:
            out.append(c)
    return ''.join(out)


def cps(s):
    return ' '.join(f'{ord(c):04X}' for c in s)


def runs(text):
    """Yield (start, end) of every control run containing U+200B, U+200C or U+200D."""
    i, n = 0, len(text)
    while i < n:
        if ord(text[i]) in CONTROLS:
            j = i
            while j < n and ord(text[j]) in CONTROLS:
                j += 1
            if any(c in (ZWSP, ZWNJ, ZWJ) for c in text[i:j]):
                yield i, j
            i = j
        else:
            i += 1


def word_at(text, i, j):
    b, e = i, j
    while b > 0 and is_word_char(text[b - 1]):
        b -= 1
    while e < len(text) and is_word_char(text[e]):
        e += 1
    return unicodedata.normalize('NFC', text[b:e])


def classify(text, i, j):
    """The construction names a control run at text[i:j] belongs to (possibly several)."""
    run = text[i:j]
    p = text[i - 1] if i > 0 else None
    n = text[j] if j < len(text) else None
    out = []
    if p is None:
        return out
    cp = ord(p)
    if unicodedata.combining(p) == 9:
        sc = script(p)
        if boundary(n) and set(run) <= {ZWNJ, ZWJ}:
            if run == ZWNJ:
                out.append(f'final-virama-zwnj/{sc}')
            elif run == ZWJ:
                out.append(f'final-virama-zwj/{sc}')
            else:
                out.append(f'final-virama-run/{sc}')
    if cp == 0x0CCD and is_letter(n) and script(n) == 'Kannada' and set(run) <= {ZWNJ, ZWJ}:
        if run == ZWJ + ZWNJ:
            out.append('kn-virama-zwj-zwnj-letter')
        elif run == ZWNJ + ZWJ:
            out.append('kn-virama-zwnj-zwj-letter')
        elif len(run) > 2:
            out.append('kn-virama-longer-run-letter')
    if cp in CHILLUS and ZWNJ in run:
        if run == ZWNJ and is_letter(n):
            out.append('ml-chillu-zwnj-letter')
        elif run == ZWNJ and boundary(n):
            out.append('ml-chillu-zwnj-final')
        else:
            out.append('ml-chillu-other-run')
    if cp == 0x0C4D and ZWSP in run and n is not None and 0x0C15 <= ord(n) <= 0x0C39:
        out.append('te-virama-zwsp-consonant' if run == ZWSP else 'te-virama-zwsp-run-consonant')
    if cp == 0x0905 and run == ZWJ and n == chr(0x0945):
        out.append('mr-a-zwj-candra-e')
    if script(p) == 'Ol Chiki' and ZWNJ in run:
        if run == ZWNJ and n is not None and script(n) == 'Ol Chiki':
            out.append('olck-zwnj-interior')
        elif run == ZWNJ and boundary(n):
            out.append('olck-zwnj-final')
        else:
            out.append('olck-zwnj-other')
    if script(p) == 'Sinhala' and ZWNJ in run:
        kind = 'single' if run == ZWNJ else ('repeated' if set(run) == {ZWNJ} else 'mixed')
        after = 'final' if boundary(n) else ('letter' if is_letter(n) else 'mark')
        out.append(f'si-zwnj/{kind}-after-{unicodedata.category(p)}-before-{after}')
    return out


CORPORA = pathlib.Path(sys.argv[1])
OUT = pathlib.Path(sys.argv[2])
POOL = CORPORA / 'repo-corpus/pool/clones'
FULL = CORPORA / 'repo-corpus/clones'
POOL8 = CORPORA / 'repo-corpus/pool/clones8'


def clone(name):
    """The most complete clone of a repository: the full clone, else the one with blobs up to
    8 MiB, else the pool clone (blobs up to 1 MiB). Read errors are counted and reported."""
    for base in (FULL, POOL8, POOL):
        if (base / f'{name}.git').exists():
            return base / f'{name}.git'
    return POOL / f'{name}.git'

# name, git dir, lineage, kind. Kinds: localization (translation project), locale-data, prose,
# wordlist, input-method, orthography-lead, generated, standards. Two repositories share a
# lineage when one derives from the other or they share translation teams.
SOURCES = [
    ('firefox-l10n', clone('mozilla-l10n_firefox-l10n'), 'Mozilla Firefox localization', 'localization'),
    ('libreoffice', clone('LibreOffice_translations'), 'LibreOffice localization', 'localization'),
    ('mediawiki', clone('wikimedia_mediawiki'), 'MediaWiki localization (translatewiki.net)', 'localization'),
    ('cldr', clone('unicode-org_cldr'), 'CLDR', 'locale-data'),
    ('cldr-json', clone('unicode-org_cldr-json'), 'CLDR', 'locale-data'),
    ('nextcloud', clone('nextcloud_server'), 'Nextcloud localization (Transifex)', 'localization'),
    ('organicmaps', clone('organicmaps_organicmaps'), 'Organic Maps localization', 'localization'),
    ('osmand', clone('osmandapp_OsmAnd'), 'OsmAnd localization (Weblate)', 'localization'),
    ('gnome-shell', clone('GNOME_gnome-shell'), 'GNOME translation teams', 'localization'),
    ('gimp', clone('gitlab.gnome.org_GNOME_gimp'), 'GNOME translation teams', 'localization'),
    ('pango', clone('gitlab.gnome.org_GNOME_pango'), 'GNOME translation teams', 'localization'),
    ('vlc', clone('code.videolan.org_videolan_vlc'), 'VLC localization', 'localization'),
    ('gadgetbridge', clone('codeberg.org_Freeyourgadget_Gadgetbridge'), 'Gadgetbridge localization', 'localization'),
    ('forgejo', clone('codeberg.org_forgejo_forgejo'), 'Forgejo localization', 'localization'),
    ('discourse', clone('discourse_discourse'), 'Discourse localization', 'localization'),
    ('django', clone('django_django'), 'Django localization', 'localization'),
    ('fdroid', clone('gitlab.com_fdroid_fdroidclient'), 'F-Droid localization', 'localization'),
    ('inkscape', clone('gitlab.com_inkscape_inkscape'), 'Inkscape localization', 'localization'),
    ('home-assistant-core', clone('home-assistant_core'), 'Home Assistant localization', 'localization'),
    ('home-assistant-frontend', clone('home-assistant_frontend'), 'Home Assistant localization', 'localization'),
    ('mastodon', clone('mastodon_mastodon'), 'Mastodon localization', 'localization'),
    ('vscode-loc', clone('microsoft_vscode-loc'), 'VS Code localization', 'localization'),
    ('signal-android', clone('signalapp_Signal-Android'), 'Signal localization', 'localization'),
    ('wordpress', clone('WordPress_wordpress-develop'), 'WordPress', 'localization'),
    ('iso-codes', clone('salsa.debian.org_iso-codes-team_iso-codes'), 'iso-codes localization', 'localization'),
    ('udhr-eric-muller', clone('eric-muller_udhr'), 'UDHR in Unicode', 'prose'),
    ('udhr-wooorm', clone('wooorm_udhr'), 'UDHR in Unicode', 'prose'),
    ('harfbuzz-wikipedia', clone('harfbuzz_harfbuzz-testing-wikipedia'), 'Wikipedia article text', 'prose'),
    ('frequencywords', clone('hermitdave_FrequencyWords'), 'OpenSubtitles 2018 (FrequencyWords)', 'wordlist'),
    ('google-language-resources', clone('google_language-resources'), 'Google language resources', 'wordlist'),
    ('keyman-keyboards', clone('keymanapp_keyboards'), 'Keyman keyboards', 'input-method'),
    ('keyman-lexical-models', clone('keymanapp_lexical-models'), 'Keyman lexical models', 'wordlist'),
    ('smc-mlmorph', clone('gitlab.com_smc_mlmorph'), 'SMC mlmorph lexicon', 'wordlist'),
    ('indic-nlp-resources', clone('anoopkunchukuttan_indic_nlp_resources'), 'Indic NLP resources', 'wordlist'),
    ('indic-nlp-library', clone('anoopkunchukuttan_indic_nlp_library'), 'Indic NLP library', 'generated'),
    ('sinling', clone('ysenarath_sinling'), 'sinling', 'wordlist'),
    ('bnlp', clone('sagorbrur_bnlp'), 'bnlp', 'wordlist'),
    ('open-tamil', clone('Ezhil-Language-Foundation_open-tamil'), 'Open Tamil', 'wordlist'),
    ('aksharamukha', clone('virtualvinodh_aksharamukha-python'), 'Aksharamukha', 'generated'),
    ('indic-transliteration', clone('indic-transliteration_indic_transliteration_py'), 'indic_transliteration', 'generated'),
    ('sldr', clone('silnrsi_sldr'), 'SIL SLDR', 'orthography-lead'),
    ('hyperglot', clone('rosettatype_hyperglot'), 'Hyperglot', 'orthography-lead'),
    ('googlefonts-lang', clone('googlefonts_lang'), 'Google Fonts language data', 'orthography-lead'),
    ('googlefonts-glyphsets', clone('googlefonts_glyphsets'), 'Google Fonts glyph sets', 'orthography-lead'),
    ('wikimedia-language-data', clone('wikimedia_language-data'), 'Wikimedia language data', 'orthography-lead'),
    ('harfbuzz', clone('harfbuzz_harfbuzz'), 'HarfBuzz tests', 'standards'),
    ('unicodetools', clone('unicode-org_unicodetools'), 'Unicode tools', 'standards'),
]
COUNTED_KINDS = {'localization', 'locale-data', 'prose', 'wordlist', 'input-method'}

PATTERNS = [chr(0x200C), chr(0x200D), chr(0x200B)] + [
    form.format(hex) for hex in ('200c', '200d', '200b', '200C', '200D', '200B')
    for form in ('\\u{0}', '\\u{{{0}}}', '\\x{{{0}}}', '&#x{0};')] + ['&#8204;', '&#8205;', '&#8203;']
ESCAPE = re.compile(r'\\u\{([0-9a-fA-F]{2,6})\}|\\x\{([0-9a-fA-F]{2,6})\}|\\u([0-9a-fA-F]{4})|&#x([0-9a-fA-F]{2,6});|&#([0-9]{2,7});')
TARGET = re.compile('[' + chr(0x0900) + '-' + chr(0x0DFF) + chr(0x1C50) + '-' + chr(0x1C7F) + ']')


def unescape(line):
    def sub(m):
        h = next((g for g in m.groups()[:4] if g), None)
        v = int(h, 16) if h else int(m.group(5))
        if 0xD800 <= v <= 0xDFFF or v > 0x10FFFF:
            return m.group(0)
        return chr(v)
    return ESCAPE.sub(sub, line)


def scan_flores():
    root = CORPORA / 'flores-200/flores200_dataset'
    words = collections.defaultdict(lambda: collections.defaultdict(list))
    for split in ('dev', 'devtest'):
        for f in sorted((root / split).glob(f'*.{split}')):
            for k, line in enumerate(f.read_text(encoding='utf-8').split('\n')[:-1], 1):
                for i, j in runs(line):
                    for c in classify(line, i, j):
                        words[c][word_at(line, i, j)].append(f'{split}/{f.stem}/{k:04d}')
    return words


def scan_bz2_texts(gitdir, head):
    """Hits in the bzip2-compressed text blobs `bz2/*.txt.bz2` (the HarfBuzz test copy of
    Wikipedia article text), which git grep cannot search. The blobs are only decompressed."""
    git = ['git', '--no-lazy-fetch', '--git-dir', str(gitdir)]
    names = subprocess.run(git + ['ls-tree', '-r', '--name-only', head, 'bz2/'], capture_output=True,
                           text=True, check=True).stdout.split()
    hits = collections.defaultdict(lambda: collections.defaultdict(list))
    lines = 0
    for path in names:
        if not path.endswith('.txt.bz2'):
            continue
        blob = subprocess.run(git + ['cat-file', 'blob', f'{head}:{path}'], capture_output=True, check=True).stdout
        for lineno, text in enumerate(bz2.decompress(blob).decode('utf-8', 'replace').split('\n'), 1):
            if not TARGET.search(text) or not any(c in text for c in PATTERNS[:3]):
                continue
            lines += 1
            for i, j in runs(text):
                for c in classify(text, i, j):
                    hits[c][word_at(text, i, j)].append(f'{path}:{lineno}')
    return hits, lines


def scan_repo(gitdir):
    head = subprocess.run(['git', '--no-lazy-fetch', '--git-dir', str(gitdir), 'rev-parse', 'HEAD'],
                          capture_output=True, text=True, check=True).stdout.strip()
    cmd = ['git', '--no-lazy-fetch', '--git-dir', str(gitdir), 'grep', '--threads=2', '-I', '-n',
           '--null', '-F']
    for p in PATTERNS:
        cmd += ['-e', p]
    cmd += [head]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    hits = collections.defaultdict(lambda: collections.defaultdict(list))
    lines = 0
    for raw in proc.stdout:
        try:
            loc, lineno, content = raw.rstrip(b'\n').split(b'\0', 2)
        except ValueError:
            continue
        text = content.decode('utf-8', 'replace')
        text = unescape(text)
        if not TARGET.search(text):
            continue
        lines += 1
        path = loc.decode('utf-8', 'replace').split(':', 1)[1]
        for i, j in runs(text):
            for c in classify(text, i, j):
                hits[c][word_at(text, i, j)].append(f'{path}:{lineno.decode()}')
    if (gitdir / 'objects').exists() and gitdir.name == 'harfbuzz_harfbuzz-testing-wikipedia.git':
        more, n = scan_bz2_texts(gitdir, head)
        lines += n
        for c, words in more.items():
            for w, locs in words.items():
                hits[c][w].extend(locs)
    err = proc.stderr.read().decode('utf-8', 'replace')
    proc.wait()
    read_errors = sum(1 for l in err.splitlines() if 'unable to read' in l)
    if proc.returncode not in (0, 1):
        raise SystemExit(f'git grep failed in {gitdir}: {err[:500]}')
    return head, hits, read_errors, lines


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    flores = scan_flores()
    result = {'note': 'Leads, not verdicts: counts never establish practice on their own.',
              'sources': {}, 'constructions': {}}
    per_source = {}
    for name, gitdir, lineage, kind in SOURCES:
        if not gitdir.exists():
            result['sources'][name] = {'missing': str(gitdir)}
            continue
        head, hits, errors, lines = scan_repo(gitdir)
        result['sources'][name] = {'git_dir': str(gitdir.relative_to(CORPORA)), 'commit': head,
                                   'lineage': lineage, 'kind': kind, 'read_errors': errors,
                                   'target_script_lines_with_controls': lines}
        per_source[name] = hits
        print(f'{name:26} {head[:12]} read_errors={errors} lines={lines}', file=sys.stderr)
    for c in sorted(set(flores) | {c for h in per_source.values() for c in h}):
        fw = flores.get(c, {})
        entry = {'flores_spellings': len(fw), 'flores_sentences': len({s for v in fw.values() for s in v}),
                 'sources': {}, 'matches': {}}
        lineages_any, lineages_match = set(), set()
        for name, hits in per_source.items():
            sw = hits.get(c, {})
            if not sw:
                continue
            meta = result['sources'][name]
            same = sorted(w for w in sw if w in fw)
            entry['sources'][name] = {'spellings': len(sw), 'same_word_matches': len(same)}
            if meta['kind'] in COUNTED_KINDS:
                lineages_any.add(meta['lineage'])
                if same:
                    lineages_match.add(meta['lineage'])
            for w in same:
                m = entry['matches'].setdefault(cps(w), {'word': esc(w), 'flores': fw[w][:20], 'sources': {}})
                m['sources'][name] = sw[w][:20]
            entry['sources'][name]['examples'] = [{'word': esc(w), 'codepoints': cps(w), 'at': sw[w][:3]}
                                                  for w in sorted(sw)[:10]]
        entry['counted_lineages_with_construction'] = sorted(lineages_any)
        entry['counted_lineages_with_same_word'] = sorted(lineages_match)
        result['constructions'][c] = entry
    (OUT / 'sources.json').write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding='utf-8')


main()
