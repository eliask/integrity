use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::LazyLock;

use super::*;
#[cfg(feature = "emoji-data")]
use crate::PresetId;
use crate::{
    Accepted, Action, Admission, CheckPoint, Location, MatchKind, PackId, Policy, PolicyBuilder,
    Reason, RuleId,
};

macro_rules! ucd {
    ($name:literal) => {
        include_str!(concat!(
            "../../../../bounded-unicode/tools/ucd-18.0.0/",
            $name
        ))
    };
}

/// The text `policy` accepts, or a panic naming `input`.
fn accept<'a>(policy: &Policy, input: &'a str) -> Accepted<'a> {
    match policy.admit(input, &FULL).unwrap() {
        Admission::Pass(accepted) => accepted,
        Admission::Refuse(refused) => panic!("{input:?}: {:?}", refused.violations()),
    }
}

fn properties(input: &str) -> impl Iterator<Item = (std::ops::RangeInclusive<u32>, &str)> {
    input.lines().filter_map(|line| {
        let (range, value) = line.split('#').next().unwrap().split_once(';')?;
        let range = range.trim();
        let (first, last) = range.split_once("..").unwrap_or((range, range));
        Some((
            u32::from_str_radix(first, 16).unwrap()..=u32::from_str_radix(last, 16).unwrap(),
            value.trim(),
        ))
    })
}

static HAN_IDEOGRAPHS: LazyLock<BTreeSet<u32>> = LazyLock::new(|| {
    let field = |line: &'static str, property: &str| {
        let mut columns = line.strip_prefix("U+")?.split('\t');
        let code = columns.next()?;
        (columns.next()? == property).then(|| u32::from_str_radix(code, 16).unwrap())
    };
    ucd!("Unihan_Selected.txt")
        .lines()
        .filter_map(|line| field(line, "kUnihanCore2020"))
        .chain(
            ucd!("Unihan_Selected.txt")
                .lines()
                .filter_map(|line| field(line, "kJIS0213")),
        )
        .collect()
});

static IDENTIFIER_ALLOWED: LazyLock<BTreeSet<u32>> = LazyLock::new(|| {
    properties(ucd!("IdentifierStatus.txt"))
        .filter(|&(_, status)| status == "Allowed")
        .flat_map(|(range, _)| range)
        .collect()
});

struct Reference {
    members: [Vec<bool>; 4],
    categories: Vec<u8>,
    marks: Vec<bool>,
    delegated: Vec<bool>,
    admitted_marks: [BTreeSet<char>; 4],
    marked: [BTreeSet<String>; 4],
    hangul: BTreeSet<String>,
    decomposition: BTreeMap<char, Vec<char>>,
    combining_class: Vec<u8>,
}

const PACKS: [PackId; 4] = [
    PackId::LATIN_TEXT,
    PackId::GREEK_TEXT,
    PackId::CYRILLIC_TEXT,
    PackId::EAST_ASIAN_TEXT,
];
const PACK_SCRIPTS: [&[&str]; 4] = [
    &["Latn"],
    &["Grek"],
    &["Cyrl"],
    &["Hani", "Hira", "Kana", "Hang"],
];

impl Reference {
    fn nfd(&self, input: impl Iterator<Item = char>) -> String {
        fn expand(ch: char, data: &BTreeMap<char, Vec<char>>, output: &mut Vec<char>) {
            if let Some(mapping) = data.get(&ch) {
                for &part in mapping {
                    expand(part, data, output);
                }
            } else {
                output.push(ch);
            }
        }
        let mut output = Vec::new();
        for ch in input {
            expand(ch, &self.decomposition, &mut output);
        }
        let class = |ch: char| self.combining_class[ch as usize];
        for run in output.split_mut(|&ch| class(ch) == 0) {
            run.sort_by_key(|&ch| class(ch));
        }
        output.into_iter().collect()
    }
}

static REFERENCE: LazyLock<Reference> = LazyLock::new(|| {
    const LIMIT: usize = 0x110000;
    let aliases: BTreeMap<_, _> = ucd!("PropertyValueAliases.txt")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('#').next().unwrap().split(';').map(str::trim);
            (fields.next()? == "sc").then(|| {
                let short = fields.next().unwrap();
                (fields.next().unwrap(), short)
            })
        })
        .collect();
    let mut scripts = vec!["Zzzz"; LIMIT];
    for (range, script) in properties(ucd!("Scripts.txt")) {
        scripts[*range.start() as usize..=*range.end() as usize].fill(aliases[script]);
    }
    let extensions: BTreeMap<_, _> = properties(ucd!("ScriptExtensions.txt"))
        .flat_map(|(range, scripts)| range.map(move |cp| (cp as usize, scripts)))
        .collect();
    let ignorables: BTreeSet<_> = properties(ucd!("DerivedCoreProperties.txt"))
        .filter(|&(_, p)| p == "Default_Ignorable_Code_Point")
        .flat_map(|(range, _)| range)
        .collect();
    let whitespace: BTreeSet<_> = properties(ucd!("PropList.txt"))
        .filter(|&(_, p)| p == "White_Space")
        .flat_map(|(range, _)| range)
        .collect();
    let pcm: BTreeSet<_> = properties(ucd!("PropList.txt"))
        .filter(|&(_, p)| p == "Prepended_Concatenation_Mark")
        .flat_map(|(range, _)| range)
        .collect();
    let unified: BTreeSet<_> = properties(ucd!("PropList.txt"))
        .filter(|&(_, p)| p == "Unified_Ideograph")
        .flat_map(|(range, _)| range)
        .collect();
    let non_nfc: BTreeSet<_> = properties(ucd!("DerivedNormalizationProps.txt"))
        .filter(|&(_, p)| p == "NFC_QC; N")
        .flat_map(|(range, _)| range)
        .collect();

    let mut letters = PACKS.map(|_| vec![false; LIMIT]);
    let mut shared = vec![false; LIMIT];
    let mut categories = vec![0; LIMIT];
    let mut marks = vec![false; LIMIT];
    let mut delegated = vec![false; LIMIT];
    let mut combining_class = vec![0; LIMIT];
    let mut canonical = BTreeMap::new();
    let mut uppercase = BTreeMap::new();
    let mut range_start = None;
    for line in ucd!("UnicodeData.txt").lines() {
        let columns: Vec<_> = line.split(';').collect();
        let cp = u32::from_str_radix(columns[0], 16).unwrap();
        if !columns[12].is_empty() {
            uppercase.insert(
                char::from_u32(cp).unwrap(),
                char::from_u32(u32::from_str_radix(columns[12], 16).unwrap()).unwrap(),
            );
        }
        if columns[1].ends_with(", First>") {
            range_start = Some(cp);
            continue;
        }
        let category = columns[2].as_bytes()[0];
        let is_letter_number = columns[2] == "Nl";
        let decomposition = columns[5];
        if !decomposition.is_empty() && !decomposition.starts_with('<') {
            canonical.insert(
                char::from_u32(cp).unwrap(),
                decomposition
                    .split_whitespace()
                    .map(|part| char::from_u32(u32::from_str_radix(part, 16).unwrap()).unwrap())
                    .collect(),
            );
        }
        for value in range_start.take().unwrap_or(cp)..=cp {
            let i = value as usize;
            combining_class[i] = columns[3].parse().unwrap();
            categories[i] = category;
            marks[i] = category == b'M';
            delegated[i] = columns[2] == "Cc"
                || whitespace.contains(&value)
                || (columns[2] == "Cf" && !pcm.contains(&value));
            // ASCII digits, punctuation, symbols, space and LF.
            shared[i] = value <= 0x7F
                && (matches!(category, b'N' | b'P' | b'S')
                    || (matches!(value, 0x0A | 0x20) && whitespace.contains(&value)));
            // Every currency sign but the <wide>, <narrow> and <small> forms.
            shared[i] |= columns[2] == "Sc"
                && !matches!(
                    decomposition.split_whitespace().next(),
                    Some("<wide>" | "<narrow>" | "<small>")
                );
            if (category != b'L' && !is_letter_number)
                || ignorables.contains(&value)
                || non_nfc.contains(&value)
            {
                continue;
            }
            let excluded = matches!(
                decomposition.split_whitespace().next(),
                Some(
                    "<font>"
                        | "<super>"
                        | "<sub>"
                        | "<circle>"
                        | "<square>"
                        | "<wide>"
                        | "<narrow>"
                )
            );
            if is_letter_number {
                letters[3][i] = scripts[i] == "Hani"
                    && !unified.contains(&value)
                    && IDENTIFIER_ALLOWED.contains(&value)
                    && !excluded;
                continue;
            }
            letters[0][i] = (scripts[i] == "Latn" && (!excluded || matches!(value, 0xAA | 0xBA)))
                || (!excluded
                    && ((matches!(scripts[i], "Zyyy" | "Zinh")
                        && IDENTIFIER_ALLOWED.contains(&value)
                        && extensions.get(&i).is_some_and(|options| {
                            options.split_whitespace().any(|sc| sc == "Latn")
                        }))
                        || value == 0x02BB))
                // The romanized Cyrillic soft and hard signs (ALA-LC).
                || matches!(value, 0x02B9 | 0x02BA);
            if excluded {
                continue;
            }
            if unified.contains(&value) {
                letters[3][i] = IDENTIFIER_ALLOWED.contains(&value)
                    || HAN_IDEOGRAPHS.contains(&value)
                    || matches!(
                        char::from_u32(value),
                        Some('鿔' | '鿭' | '𫟷' | '鿬' | '鿫' | '\u{7CE5}')
                    );
            } else if IDENTIFIER_ALLOWED.contains(&value)
                || matches!(
                    char::from_u32(value),
                    Some('ѝ' | 'Ѝ' | 'ѐ' | 'Ѐ' | 'ㄱ'..='ㅣ')
                )
                // Polytonic Greek: the Greek Extended block.
                || (0x1F00..=0x1FFF).contains(&value)
            {
                for (set, wanted) in letters.iter_mut().zip(PACK_SCRIPTS).skip(1).take(3) {
                    set[i] = wanted.contains(&scripts[i])
                        || (matches!(scripts[i], "Zyyy" | "Zinh")
                            && extensions.get(&i).is_some_and(|options| {
                                options.split_whitespace().any(|sc| wanted.contains(&sc))
                            }));
                }
            }
        }
    }
    // The listed quotes, dashes, signs of arithmetic, measurement and publishing, primes,
    // superscript and subscript digits, fractions, arrows, bullets, box-drawing lines, check
    // marks and music signs, and the hyphens U+2010 and U+2011. U+2194, U+2195 and U+25AA are
    // Extended_Pictographic, so emoji decides them.
    let listed = concat!(
        "‘’‚“”„«»‹›–—\u{2015}…¿¡·×÷±©®™¼½¾•†‡‰←→°§¶\u{2264}\u{2265}\u{2010}\u{2011}",
        "\u{2212}\u{2248}\u{2243}\u{2260}\u{2261}\u{221E}\u{221A}\u{22C5}\u{2208}\u{2206}",
        "\u{2234}\u{2032}\u{2033}¹²³⁰⁴⁵⁶⁷⁸⁹₀₁₂₃₄₅₆₇₈₉⅐⅑⅒⅓⅔⅕⅖⅗⅘⅙⅚⅛⅜⅝⅞\u{2044}µ℃℉№‱⟨⟩",
        "↑↓⇐⇒⇔●◦‣⁃─│┌┐└┘├┤┬┴┼✓✗♭♮♯¦",
    );
    for ch in listed.chars() {
        shared[ch as usize] = true;
    }
    let mut members = std::array::from_fn(|pack| {
        letters[pack]
            .iter()
            .zip(&shared)
            .map(|(&l, &s)| l || s)
            .collect::<Vec<_>>()
    });
    // Fullwidth ASCII forms, halfwidth katakana, the postal mark and the eighth note; the
    // halfwidth voicing marks U+FF9E and U+FF9F count only after a kana that takes them.
    for cp in (0xFF01..=0xFF5E)
        .chain(0xFF61..=0xFF9D)
        .chain([0x3012, 0x266A])
    {
        members[3][cp] = true;
    }
    let mut reference = Reference {
        members,
        categories,
        marks,
        delegated,
        admitted_marks: std::array::from_fn(|_| BTreeSet::new()),
        marked: std::array::from_fn(|_| BTreeSet::new()),
        hangul: BTreeSet::new(),
        decomposition: canonical,
        combining_class,
    };
    // CLDR 49 (tools/cldr/exemplars.txt): the letters of the main and numbers exemplars of the
    // locales each pack serves, with their simple uppercase, are members, and their letters with
    // marks are spellings; so are the non-ASCII punctuation, symbols and numbers of every
    // exemplar and number symbol, but east-asian-text's vertical and small forms U+FE30 to
    // U+FE6F, which tools/cldr/exclusions.toml leaves out.
    let mut cldr_spellings: [BTreeSet<String>; 4] = Default::default();
    let cldr_packs = [
        "latin-text",
        "greek-text",
        "cyrillic-text",
        "east-asian-text",
    ];
    for line in include_str!("../../../tools/cldr/exemplars.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields: Vec<_> = line.split('\t').collect();
        let pack = cldr_packs.iter().position(|&p| p == fields[0]).unwrap();
        let item: String = fields[2]
            .split(' ')
            .map(|token| char::from_u32(u32::from_str_radix(&token[2..], 16).unwrap()).unwrap())
            .collect();
        // The superscript ordinal suffixes of Anii and Sicilian, which exclusions.toml leaves out.
        let excluded =
            pack == 0 && matches!(fields[2], "U+02B2 U+1D43" | "U+1D4F U+1D43" | "U+1D58");
        if matches!(fields[1], "main" | "numbers") && !excluded {
            let mut clusters: Vec<Vec<char>> = Vec::new();
            for ch in reference.nfd(item.chars()).chars() {
                match clusters.last_mut() {
                    Some(cluster) if reference.marks[ch as usize] => cluster.push(ch),
                    _ => clusters.push(vec![ch]),
                }
            }
            for cluster in clusters {
                if reference.categories[cluster[0] as usize] != b'L' {
                    continue;
                }
                for base in [
                    cluster[0],
                    *uppercase.get(&cluster[0]).unwrap_or(&cluster[0]),
                ] {
                    letters[pack][base as usize] = true;
                    reference.members[pack][base as usize] = true;
                    if cluster.len() > 1 {
                        let spelling = std::iter::once(base).chain(cluster[1..].iter().copied());
                        cldr_spellings[pack].insert(spelling.collect());
                    }
                }
            }
        }
        for ch in item.chars() {
            if ch > '\u{7F}'
                && matches!(reference.categories[ch as usize], b'P' | b'S' | b'N')
                && !(pack == 3 && ('\u{FE30}'..='\u{FE6F}').contains(&ch))
            {
                reference.members[pack][ch as usize] = true;
            }
        }
    }
    for (pack, letters) in letters.iter().enumerate() {
        reference.marked[pack] = reference
            .decomposition
            .keys()
            .copied()
            .filter(|&ch| letters[ch as usize])
            .map(|ch| {
                let spelling = reference.nfd(std::iter::once(ch));
                let mut chars = spelling.chars();
                let base = chars.next().unwrap();
                assert!(letters[base as usize]);
                assert!(!chars.as_str().is_empty());
                assert!(chars.all(|mark| reference.marks[mark as usize]));
                spelling
            })
            .collect();
        if PACKS[pack] == PackId::CYRILLIC_TEXT {
            // Russian stress: a vowel followed by U+0301.
            reference.marked[pack].extend(
                "аеиоуыэюяАЕИОУЫЭЮЯ"
                    .chars()
                    .map(|vowel| format!("{vowel}\u{0301}")),
            );
        }
        if PACKS[pack] == PackId::LATIN_TEXT {
            // SpecialCasing.txt: U+0130 lowercased, and under lt i, j and i with ogonek keep
            // U+0307 before a grave, acute or tilde.
            reference.marked[pack].insert("i\u{0307}".to_owned());
            // Guarani g with tilde, upper and lower case.
            reference.marked[pack].extend(["g\u{0303}".to_owned(), "G\u{0303}".to_owned()]);
            for base in ["i", "j", "i\u{0328}"] {
                for accent in ['\u{0300}', '\u{0301}', '\u{0303}'] {
                    reference.marked[pack].insert(format!("{base}\u{0307}{accent}"));
                }
            }
        }
        reference.marked[pack].extend(std::mem::take(&mut cldr_spellings[pack]));
        reference.admitted_marks[pack] = reference.marked[pack]
            .iter()
            .flat_map(|spelling| spelling.chars().skip(1))
            .collect();
    }
    for syllable in ('\u{AC00}'..='\u{D7A3}').filter(|&ch| letters[3][ch as usize]) {
        reference
            .hangul
            .insert(std::iter::once(syllable).nfd().collect());
        reference.hangul.insert(hangul_partial(syllable));
    }
    reference
});

fn hangul_partial(syllable: char) -> String {
    let spelling: Vec<_> = std::iter::once(syllable).nfd().collect();
    let mut partial: String = spelling[..2].iter().copied().nfc().collect();
    partial.extend(&spelling[2..]);
    partial
}

pub(super) fn matches(packs: &PackSet, input: &str) -> Vec<(Range<usize>, MatchKind)> {
    let mut findings = Vec::new();
    let indexes: Vec<_> = packs
        .iter()
        .map(|pack| PACKS.iter().position(|&p| p == pack).unwrap())
        .collect();
    let has_cjk = indexes.contains(&3);
    let hangul_end = |start: usize, input: &str| {
        input[start..]
            .char_indices()
            .skip(1)
            .chain([(input.len() - start, '\0')])
            .take(3)
            .map(|(at, _)| start + at)
            .filter(|&end| REFERENCE.hangul.contains(&input[start..end]))
            .last()
    };
    for cluster in super::clusters(input) {
        let mut chars = input[cluster.clone()].char_indices().peekable();
        while let Some((at, scalar)) = chars.next() {
            let start = cluster.start + at;
            let mark = REFERENCE.marks[scalar as usize];
            let delegated = REFERENCE.delegated[scalar as usize];
            let hangul = has_cjk.then(|| hangul_end(start, input)).flatten();
            let letter_end = hangul.unwrap_or(start + scalar.len_utf8());
            while chars
                .next_if(|&(at, _)| cluster.start + at < letter_end)
                .is_some()
            {}
            if has_cjk && matches!(scalar, '\u{FF9E}' | '\u{FF9F}') {
                let base = input[..start].chars().next_back();
                let voiced = base.is_some_and(|base| {
                    let dakuten = "ｳｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾊﾋﾌﾍﾎﾜｦ";
                    if scalar == '\u{FF9E}' {
                        dakuten.contains(base)
                    } else {
                        "ﾊﾋﾌﾍﾎ".contains(base)
                    }
                });
                if !voiced {
                    match base.filter(|&base| {
                        !matches!(base, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
                    }) {
                        Some(base) => findings.push((
                            start - base.len_utf8()..letter_end,
                            MatchKind::UnsupportedSpelling,
                        )),
                        None => findings.push((start..letter_end, MatchKind::InvalidMarkSequence)),
                    }
                }
                continue;
            }
            if !mark
                && !delegated
                && hangul.is_none()
                && !indexes
                    .iter()
                    .any(|&i| REFERENCE.members[i][scalar as usize])
            {
                // The marks attached to the letter belong to its violation.
                let mut end = letter_end;
                while let Some((at, next)) = chars.next_if(|&(_, ch)| REFERENCE.marks[ch as usize])
                {
                    end = cluster.start + at + next.len_utf8();
                }
                findings.push((start..end, MatchKind::OutsideRepertoire { scalar }));
                continue;
            }
            let mut end = letter_end;
            while let Some((at, next)) = chars.next_if(|&(_, ch)| REFERENCE.marks[ch as usize]) {
                end = cluster.start + at + next.len_utf8();
            }
            if mark || end > letter_end {
                let spelling = &input[start..end];
                let nfd = REFERENCE.nfd(spelling.chars());
                let admitted = |pack: usize| {
                    spelling.chars().all(|ch| {
                        REFERENCE.members[pack][ch as usize]
                            || REFERENCE.admitted_marks[pack].contains(&ch)
                    }) && REFERENCE.marked[pack].contains(&nfd)
                };
                if !mark && indexes.iter().copied().any(admitted) {
                    continue;
                }
                findings.push((
                    start..end,
                    if mark {
                        MatchKind::InvalidMarkSequence
                    } else {
                        MatchKind::UnsupportedSpelling
                    },
                ));
            }
        }
    }
    findings
}

#[test]
fn canonical_spellings_require_admitted_source_scalars() {
    for (pack, input, nfc) in [
        (PackId::GREEK_TEXT, "α\u{0345}\u{0301}", "ᾴ"),
        (PackId::GREEK_TEXT, "ϊ\u{0301}", "ΐ"),
        (PackId::LATIN_TEXT, "a\u{0302}\u{0323}", "ậ"),
        (PackId::LATIN_TEXT, "â\u{0323}", "ậ"),
        (PackId::LATIN_TEXT, "Å\u{0301}", "Ǻ"),
    ] {
        assert!(matches(&pack.into(), input).is_empty(), "{input:?}");
        let policy = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(pack.into()))
            .action(RuleId::NON_NFC, Action::Repair)
            .build()
            .unwrap();
        assert_eq!(accept(&policy, input).as_str(), nfc, "{input:?}");
    }

    for (pack, input, kind) in [
        (
            PackId::GREEK_TEXT,
            "Ω",
            MatchKind::OutsideRepertoire { scalar: 'Ω' },
        ),
        (
            PackId::LATIN_TEXT,
            "Å",
            MatchKind::OutsideRepertoire { scalar: 'Å' },
        ),
        (
            PackId::LATIN_TEXT,
            "K",
            MatchKind::OutsideRepertoire { scalar: 'K' },
        ),
        (
            PackId::LATIN_TEXT,
            "e\u{0340}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::LATIN_TEXT,
            "e\u{0341}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::LATIN_TEXT,
            "i\u{0344}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::GREEK_TEXT,
            "α\u{0340}\u{0345}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::GREEK_TEXT,
            "α\u{0341}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::GREEK_TEXT,
            "Ω\u{0343}\u{0345}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::GREEK_TEXT,
            "ι\u{0344}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::CYRILLIC_TEXT,
            "и\u{0340}",
            MatchKind::UnsupportedSpelling,
        ),
        (
            PackId::CYRILLIC_TEXT,
            "г\u{0341}",
            MatchKind::UnsupportedSpelling,
        ),
    ]
    .into_iter()
    .chain(PACKS.map(|pack| {
        (
            pack,
            ";",
            MatchKind::OutsideRepertoire { scalar: '\u{037e}' },
        )
    })) {
        let nfd = REFERENCE.nfd(input.chars());
        assert!(matches(&pack.into(), &nfd).is_empty(), "{pack:?}: {nfd:?}");
        assert_eq!(matches(&pack.into(), input), [(0..input.len(), kind)]);
        let admission = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(pack.into()))
            .action(RuleId::NON_NFC, Action::Repair)
            .build()
            .unwrap()
            .admit(input, &FULL)
            .unwrap();
        let Admission::Refuse(refused) = &admission else {
            panic!("expected refusal for {pack:?}: {input:?}, got {admission:?}");
        };
        // The candidate fails before NFC, with the whole input as its one violation.
        assert_eq!(refused.at(), CheckPoint::Candidate, "{pack:?}: {input:?}");
        let [violation] = refused.violations() else {
            panic!("{pack:?}: {input:?} -> {:?}", refused.violations());
        };
        assert_eq!(
            violation.reason(),
            &Reason::OutsideRepertoire { kind },
            "{pack:?}: {input:?}"
        );
        assert!(
            matches!(
                violation.location(),
                Location::Exact(s) if s == (0..input.len())
            ),
            "{pack:?}: {input:?} -> {:?}",
            violation.location()
        );
    }
}

#[test]
fn generated_membership_agrees_with_pinned_inputs_for_every_scalar() {
    for scalar in (0..=0x10FFFF).filter_map(char::from_u32) {
        assert_eq!(
            Edition::U18.unicode().is_mark(scalar),
            REFERENCE.marks[scalar as usize],
            "{scalar:?}"
        );
        for (i, pack) in PACKS.into_iter().enumerate() {
            assert_eq!(
                pack.contains(Edition::U18, scalar),
                REFERENCE.members[i][scalar as usize],
                "{pack:?}: {scalar:?}"
            );
        }
    }
}

#[test]
fn pack_membership_matches_snapshots() {
    let fixtures = [
        include_str!("../../../tests/fixtures/latin-text.txt"),
        include_str!("../../../tests/fixtures/greek-text.txt"),
        include_str!("../../../tests/fixtures/cyrillic-text.txt"),
        include_str!("../../../tests/fixtures/east-asian-text.txt"),
    ];
    let mut delta = String::new();
    for (pack, expected) in PACKS.into_iter().zip(fixtures) {
        let actual = membership_snapshot(pack);
        if actual != expected {
            let actual_entries = snapshot_entries(&actual);
            let expected_entries = snapshot_entries(expected);
            writeln!(delta, "{} membership snapshot differs", pack.as_str()).unwrap();
            let start = delta.len();
            for entry in actual_entries.difference(&expected_entries) {
                writeln!(delta, "+ {entry}").unwrap();
            }
            for entry in expected_entries.difference(&actual_entries) {
                writeln!(delta, "- {entry}").unwrap();
            }
            if delta.len() == start {
                delta.push_str(
                    "Membership is unchanged. Check the header, order and range formatting.\n",
                );
            }
        }
    }
    assert!(delta.is_empty(), "{delta}");
}

fn membership_snapshot(pack: PackId) -> String {
    let mut snapshot = format!(
        "# {} membership only\n\
         # Scalar ranges include shared punctuation. Context checks for U+3000 and\n\
         # algorithmic Hangul composition are covered by separate tests.\n\
         # Marked spellings include NFD and other admitted forms.\n",
        pack.family()
    );
    let mut scalars = (0..=0x10FFFF)
        .filter_map(char::from_u32)
        .filter(|&ch| pack.contains(Edition::U18, ch))
        .map(u32::from)
        .peekable();
    while let Some(first) = scalars.next() {
        let mut last = first;
        while let Some(next) = scalars.next_if_eq(&(last + 1)) {
            last = next;
        }
        write!(snapshot, "U+{first:04X}").unwrap();
        if last != first {
            write!(snapshot, "..U+{last:04X}").unwrap();
        }
        snapshot.push('\n');
    }
    snapshot.push_str("\n# Marked spellings\n");
    for spelling in pack.marked_spellings(Edition::U18) {
        for (i, ch) in spelling.chars().enumerate() {
            if i != 0 {
                snapshot.push(' ');
            }
            write!(snapshot, "U+{:04X}", u32::from(ch)).unwrap();
        }
        snapshot.push('\n');
    }
    snapshot
}

fn snapshot_entries(snapshot: &str) -> BTreeSet<String> {
    let mut entries = BTreeSet::new();
    let scalar = |code: &str| u32::from_str_radix(code.strip_prefix("U+").unwrap(), 16).unwrap();
    for line in snapshot.lines().filter(|line| line.starts_with("U+")) {
        if let Some((first, last)) = line.split_once("..") {
            entries.extend((scalar(first)..=scalar(last)).map(|ch| format!("U+{ch:04X}")));
        } else {
            entries.insert(line.to_owned());
        }
    }
    entries
}

#[cfg(feature = "emoji-data")]
#[test]
fn prose_ideographic_space_beside_ideographic_zero_agrees_with_reference() {
    let multilingual = PackSet::new([
        PackId::LATIN_TEXT,
        PackId::GREEK_TEXT,
        PackId::CYRILLIC_TEXT,
        PackId::EAST_ASIAN_TEXT,
    ])
    .unwrap();
    let profile = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(multilingual))
        .build()
        .unwrap();
    for input in ["〇\u{3000}x", "x\u{3000}〇"] {
        assert!(matches(&multilingual, input).is_empty(), "{input:?}");
        assert_eq!(accept(&profile, input).as_str(), input);
    }
}

#[cfg(feature = "emoji-data")]
#[test]
fn repertoire_delegates_controls_whitespace_and_non_pcm_format_characters() {
    let edition = Edition::U18;
    let tab_policy = PolicyBuilder::new(edition)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::CONTROLS_EXCEPT_LF, Action::Permit)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(accept(&tab_policy, "a\tb\n").as_str(), "a\tb\n");

    let source_latin = PolicyBuilder::new(edition)
        .preset(PresetId::SOURCE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    assert_eq!(
        accept(&source_latin, "a\tb\n\u{000C}\nc").as_str(),
        "a\tb\n\u{000C}\nc"
    );

    let prose_cjk = PolicyBuilder::new(edition)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT.into()))
        .build()
        .unwrap();
    assert_eq!(
        accept(&prose_cjk, "日本語\u{200B}の").as_str(),
        "日本語\u{200B}の"
    );

    let prose_latin = PolicyBuilder::new(edition)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    assert_eq!(
        accept(&prose_latin, "base\u{2060}+delta").as_str(),
        "base\u{2060}+delta"
    );

    // Variation selectors and Prepended_Concatenation_Marks stay under repertoire.
    for refused_ch in ['\u{FE0F}', '\u{E0100}', '\u{0600}'] {
        let input = format!("a{refused_ch}");
        let Admission::Refuse(refused) = prose_latin.admit(input.as_str(), &FULL).unwrap() else {
            panic!("expected refusal for U+{:04X}", u32::from(refused_ch));
        };
        assert!(
            refused.violations().iter().any(|v| {
                matches!(
                    v.reason(),
                    Reason::OutsideRepertoire {
                        kind: MatchKind::OutsideRepertoire { .. } | MatchKind::UnsupportedSpelling
                    }
                )
            }),
            "U+{:04X}: {:?}",
            u32::from(refused_ch),
            refused.violations()
        );
    }
}

#[cfg(feature = "emoji-data")]
#[test]
fn repertoire_delegates_only_when_policy_governs_class() {
    let edition = Edition::U18;
    let assert_outside = |policy: &Policy, input: &str, expected: char| {
        let Admission::Refuse(refused) = policy.admit(input, &FULL).unwrap() else {
            panic!(
                "expected refusal for U+{:04X} under {policy}",
                u32::from(expected)
            );
        };
        assert_eq!(
            refused.violations().len(),
            1,
            "{policy} {input:?}: {refused:?}"
        );
        assert_eq!(
            refused.violations()[0].reason(),
            &Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar: expected }
            },
            "{policy} {input:?}"
        );
    };
    let assert_rule_only = |policy: &Policy, input: &str, rule: RuleId| {
        let Admission::Refuse(refused) = policy.admit(input, &FULL).unwrap() else {
            panic!("expected refusal for {input:?} under {policy}");
        };
        assert_eq!(
            refused.violations().len(),
            1,
            "{policy} {input:?}: {refused:?}"
        );
        assert!(
            matches!(refused.violations()[0].reason(), Reason::Rule { id, .. } if *id == rule),
            "{policy} {input:?}: {:?}",
            refused.violations()
        );
    };

    // Minimal policy (latin-text with no controls, separator or invisibles rule) refuses
    // U+180E, a tag character and U+0007 as outside the repertoire.
    let minimal = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::UNASSIGNED, Action::Reject)
        .build()
        .unwrap();
    for ch in ['\u{180E}', '\u{E0061}', '\u{0007}'] {
        assert_outside(&minimal, &format!("a{ch}b"), ch);
    }

    // Edition-matrix custom policy (no controls, separator or invisibles rule) refuses U+180E,
    // a tag character, U+0007, and interior U+2028/U+3000 as outside the repertoire.
    let custom = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::CYRILLIC_TEXT, PackId::LATIN_TEXT]).unwrap(),
        ))
        .action(RuleId::EMOJI, Action::Reject)
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .action(RuleId::OUTER_WHITESPACE, Action::Repair)
        .action(RuleId::REPEATED_SPACES, Action::Reject)
        .action(RuleId::UNASSIGNED, Action::Reject)
        .limit(
            crate::Unit::Bytes,
            crate::LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .build()
        .unwrap();
    for ch in ['\u{180E}', '\u{E0061}', '\u{0007}', '\u{2028}', '\u{3000}'] {
        assert_outside(&custom, &format!("a{ch}b"), ch);
    }

    // Presets with latin-text still delegate all three classes with no duplicate repertoire
    // refusals.
    for preset in [PresetId::LABEL, PresetId::PROSE, PresetId::SOURCE] {
        let policy = PolicyBuilder::new(edition)
            .preset(preset)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
            .build()
            .unwrap();
        for ch in ['\u{180E}', '\u{E0061}', '\u{0007}', '\u{202E}', '\u{2028}'] {
            let input = format!("a{ch}b");
            let Admission::Refuse(refused) = policy.admit(input.as_str(), &FULL).unwrap() else {
                panic!(
                    "expected refusal for U+{:04X} under {preset}",
                    u32::from(ch)
                );
            };
            assert!(
                refused
                    .violations()
                    .iter()
                    .all(|v| !matches!(v.reason(), Reason::OutsideRepertoire { .. })),
                "{preset} U+{:04X}: {:?}",
                u32::from(ch),
                refused.violations()
            );
        }
    }
    let prose_latin = PolicyBuilder::new(edition)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    for kept in ["base\u{2060}+delta", "hand\u{00AD}book", "10\u{00A0}000"] {
        assert_eq!(accept(&prose_latin, kept).as_str(), kept);
    }

    // controls-except-tab-lf with latin-text admits TAB and refuses U+0007 once by the rule.
    let except_tab_lf = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(accept(&except_tab_lf, "a\tb\n").as_str(), "a\tb\n");
    assert_rule_only(&except_tab_lf, "a\u{0007}b", RuleId::CONTROLS_EXCEPT_TAB_LF);

    // controls with latin-text refuses TAB once, by the rule.
    let all_controls = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::CONTROLS, Action::Reject)
        .build()
        .unwrap();
    assert_rule_only(&all_controls, "a\tb", RuleId::CONTROLS);

    // Narrow rules delegate only the exact subset they govern and do not leak other classes.
    let single_rule = |rule: RuleId| {
        PolicyBuilder::new(edition)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
            .action(rule, Action::Reject)
            .build()
            .unwrap()
    };

    let bidi = single_rule(RuleId::DIRECTION_OVERRIDES);
    assert_rule_only(&bidi, "a\u{202E}b", RuleId::DIRECTION_OVERRIDES);
    for ch in ['\u{180E}', '\u{E0061}', '\u{0007}'] {
        assert_outside(&bidi, &format!("a{ch}b"), ch);
    }

    let dir_marks = single_rule(RuleId::DIRECTION_MARKS);
    assert_rule_only(&dir_marks, "a\u{200F}b", RuleId::DIRECTION_MARKS);
    assert_outside(&dir_marks, "a\u{180E}b", '\u{180E}');

    let soft_hyphens = single_rule(RuleId::SOFT_HYPHENS);
    assert_rule_only(&soft_hyphens, "a\u{00AD}b", RuleId::SOFT_HYPHENS);
    for ch in ['\u{202E}', '\u{180E}'] {
        assert_outside(&soft_hyphens, &format!("a{ch}b"), ch);
    }

    let word_joiners = single_rule(RuleId::WORD_JOINERS);
    assert_rule_only(&word_joiners, "a\u{2060}b", RuleId::WORD_JOINERS);
    assert_outside(&word_joiners, "a\u{180E}b", '\u{180E}');

    let tag_payloads = single_rule(RuleId::TAG_PAYLOADS);
    assert_rule_only(&tag_payloads, "a\u{E0061}b", RuleId::TAG_PAYLOADS);
    for ch in ['\u{202E}', '\u{180E}', '\u{E007F}'] {
        assert_outside(&tag_payloads, &format!("a{ch}b"), ch);
    }

    let space_variants = single_rule(RuleId::SPACE_VARIANTS);
    assert_rule_only(&space_variants, "a\u{00A0}b", RuleId::SPACE_VARIANTS);
    for ch in ['\u{2028}', '\u{0009}'] {
        assert_outside(&space_variants, &format!("a{ch}b"), ch);
    }

    let line_breaks = single_rule(RuleId::LINE_BREAKS);
    assert_rule_only(&line_breaks, "a\u{2028}b", RuleId::LINE_BREAKS);
    for ch in ['\u{3000}', '\u{0009}'] {
        assert_outside(&line_breaks, &format!("a{ch}b"), ch);
    }

    let separators = single_rule(RuleId::NONSTANDARD_SEPARATORS);
    assert_rule_only(&separators, "a\u{2028}b", RuleId::NONSTANDARD_SEPARATORS);
    assert_eq!(
        accept(&separators, "10\u{00A0}000").as_str(),
        "10\u{00A0}000"
    );
    // Cc precedence over White_Space: U+0009 and U+000B are refused by repertoire.
    for ch in ['\u{0009}', '\u{000B}'] {
        assert_outside(&separators, &format!("a{ch}b"), ch);
    }
}

fn enumerate_marked_spellings(pack: usize) -> BTreeSet<String> {
    let mut composed_starters = BTreeMap::<_, Vec<_>>::new();
    for &ch in REFERENCE.decomposition.keys() {
        if REFERENCE.members[pack][ch as usize] && REFERENCE.categories[ch as usize] == b'L' {
            let nfd = REFERENCE.nfd(std::iter::once(ch));
            let mut parts = nfd.chars();
            let starter = parts.next().unwrap();
            composed_starters
                .entry(starter)
                .or_default()
                .push((ch, parts.count()));
        }
    }

    // Enumerate the sources in each NFD class. The initial letter supplies the
    // starter and possibly some marks. Each remaining scalar is a literal NFD
    // mark from this class, so its alphabet and the suffix length are bounded.
    // Try all suffixes of that length and keep the ones with the target NFD.
    let mut spellings = BTreeSet::new();
    for nfd in &REFERENCE.marked[pack] {
        let mut parts = nfd.chars();
        let starter = parts.next().unwrap();
        let mark_count = parts.clone().count();
        let alphabet: BTreeSet<_> = parts.collect();
        let bases = std::iter::once((starter, 0)).chain(
            composed_starters
                .get(&starter)
                .into_iter()
                .flatten()
                .copied(),
        );
        for (base, composed_marks) in bases {
            if composed_marks >= mark_count {
                continue;
            }
            let mut candidates = vec![base.to_string()];
            for _ in composed_marks..mark_count {
                candidates = candidates
                    .into_iter()
                    .flat_map(|prefix| {
                        alphabet.iter().map(move |&mark| {
                            let mut spelling = prefix.clone();
                            spelling.push(mark);
                            spelling
                        })
                    })
                    .collect();
            }
            spellings.extend(
                candidates
                    .into_iter()
                    .filter(|spelling| REFERENCE.nfd(spelling.chars()) == *nfd),
            );
        }
    }
    spellings
}

#[test]
fn generated_spellings_agree_with_pinned_inputs() {
    for (i, pack) in PACKS.into_iter().enumerate() {
        let expected = enumerate_marked_spellings(i);
        let spellings = pack.marked_spellings(Edition::U18);
        assert_eq!(
            spellings
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            expected.iter().map(String::as_str).collect::<BTreeSet<_>>(),
            "{pack:?}"
        );
        let profile = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(pack.into()))
            .action(RuleId::NON_NFC, Action::Repair)
            .build()
            .unwrap();
        for spelling in expected.iter().chain(
            REFERENCE
                .hangul
                .iter()
                .filter(|_| pack == PackId::EAST_ASIAN_TEXT),
        ) {
            let nfc: String = spelling.nfc().collect();
            assert_eq!(
                accept(&profile, spelling).as_str(),
                nfc.as_str(),
                "{pack:?}"
            );
        }
    }
}

#[test]
fn cjk_pack_excludes_unihan_compatibility_variants_with_singleton_decompositions() {
    let mut excluded = 0;
    for ch in HAN_IDEOGRAPHS
        .iter()
        .copied()
        .filter_map(char::from_u32)
        .filter(|ch| matches!(ch, '\u{F900}'..='\u{FAFF}' | '\u{2F800}'..='\u{2FA1F}'))
    {
        if let Some(mapping) = REFERENCE.decomposition.get(&ch) {
            assert_eq!(mapping.len(), 1, "{ch:?}");
            assert!(
                !PackId::EAST_ASIAN_TEXT.contains(Edition::U18, ch),
                "{ch:?}"
            );
            excluded += 1;
        }
    }
    assert_eq!(excluded, 86);
    // Both letters are unified ideographs in the compatibility block.
    for ch in ['\u{FA11}', '\u{FA1F}'] {
        assert!(PackId::EAST_ASIAN_TEXT.contains(Edition::U18, ch));
        assert!(!REFERENCE.decomposition.contains_key(&ch));
    }
}

#[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
#[test]
fn cjk_prose_accepts_all_standard_chinese_element_names() {
    // Names in atomic-number order, grouped by period.
    // Chinese Chemical Society: https://www.chemsoc.org.cn/a2613.html
    let simplified = concat!(
        "氢氦",
        "锂铍硼碳氮氧氟氖",
        "钠镁铝硅磷硫氯氩",
        "钾钙钪钛钒铬锰铁钴镍铜锌镓锗砷硒溴氪",
        "铷锶钇锆铌钼锝钌铑钯银镉铟锡锑碲碘氙",
        "铯钡镧铈镨钕钷钐铕钆铽镝钬铒铥镱镥铪钽钨铼锇铱铂金汞铊铅铋钋砹氡",
        "钫镭锕钍镤铀镎钚镅锔锫锎锿镄钔锘铹𬬻𬭊𬭳𬭛𬭶鿏𫟼𬬭鿔鿭𫓧镆𫟷鿬鿫",
    );
    // Taiwan's National Academy for Educational Research: https://data.gov.tw/en/datasets/14843
    let traditional = concat!(
        "氫氦",
        "鋰鈹硼碳氮氧氟氖",
        "鈉鎂鋁矽磷硫氯氬",
        "鉀鈣鈧鈦釩鉻錳鐵鈷鎳銅鋅鎵鍺砷硒溴氪",
        "銣鍶釔鋯鈮鉬鎝釕銠鈀銀鎘銦錫銻碲碘氙",
        "銫鋇鑭鈰鐠釹鉕釤銪釓鋱鏑鈥鉺銩鐿鎦鉿鉭鎢錸鋨銥鉑金汞鉈鉛鉍釙砈氡",
        "鍅鐳錒釷鏷鈾錼鈽鋂鋦鉳鉲鑀鐨鍆鍩鐒鑪𨧀𨭎𨨏𨭆䥑鐽錀鎶鉨鈇鏌鉝鿬鿫",
    );
    let profile = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT.into()))
        .build()
        .unwrap();
    for (names, expected_additions) in [
        (
            simplified,
            &[
                (112, '鿔'),
                (113, '鿭'),
                (116, '𫟷'),
                (117, '鿬'),
                (118, '鿫'),
            ][..],
        ),
        (traditional, &[(117, '鿬'), (118, '鿫')][..]),
    ] {
        assert_eq!(names.chars().count(), 118);
        let mut additions = Vec::new();
        for (index, ch) in names.chars().enumerate() {
            let atomic_number = index + 1;
            let cp = ch as u32;
            if !IDENTIFIER_ALLOWED.contains(&cp) && !HAN_IDEOGRAPHS.contains(&cp) {
                additions.push((atomic_number, ch));
            }
            let name = ch.to_string();
            assert_eq!(
                accept(&profile, &name).as_str(),
                name.as_str(),
                "element {atomic_number}"
            );
        }
        assert_eq!(additions, expected_additions);
    }
}

#[test]
fn shared_includes_minus_sign_and_leaves_extended_pictographic_to_emoji() {
    for &pack in PackId::ALL {
        for ch in [
            '\u{2015}', '\u{2264}', '\u{2212}', '\u{00B2}', '\u{20B9}', '\u{2500}',
        ] {
            assert!(
                pack.contains(Edition::U18, ch),
                "{pack:?} should admit U+{:04X}",
                u32::from(ch)
            );
        }
        for ch in ['\u{2194}', '\u{2195}', '\u{25AA}', '\u{00B4}', '\u{FFE5}'] {
            assert!(
                !pack.contains(Edition::U18, ch),
                "{pack:?} must leave U+{:04X} out",
                u32::from(ch)
            );
        }
    }
}

#[test]
fn arabic_script_v1_matches_snapshot_and_membership_rules() {
    let expected = include_str!("../../../tests/fixtures/arabic-script.txt");
    let actual = membership_snapshot(PackId::ARABIC_SCRIPT);
    assert_eq!(
        actual, expected,
        "arabic-script membership snapshot differs"
    );

    // Exactly 155 Arabic Lo letters beyond shared + 20 digits + 7 section 9.2 punctuation.
    let shared_count = (0..=0x10FFFF)
        .filter_map(char::from_u32)
        .filter(|&c| {
            matches!(c, '\n' | ' '..='@' | '['..='`' | '{'..='~' | '\u{2010}' | '\u{2011}')
                || crate::range_value(Edition::U18.tables().pack_symbols, c) == 31
        })
        .count();
    let arabic_count = (0..=0x10FFFF)
        .filter_map(char::from_u32)
        .filter(|&c| PackId::ARABIC_SCRIPT.contains(Edition::U18, c))
        .count();
    assert_eq!(arabic_count, shared_count + 155 + 20 + 7);

    let policy = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::ARABIC_SCRIPT.into()))
        .build()
        .unwrap();
    let options = Options::for_max_input(4096);

    // Basic Arabic text, combining marks (including stacked shadda + fatha), digits, punctuation.
    for ok in [
        "\u{0645}\u{064E}\u{0631}\u{0652}\u{062D}\u{064E}\u{0628}\u{064B}\u{0627}",
        "\u{0634}\u{062F}\u{0651}\u{064E}\u{0629}",
        "\u{0660}\u{0669}\u{06F0}\u{06F9}",
        "\u{060C}\u{061B}\u{061F}\u{06D4}\u{066A}\u{066B}\u{066C}",
        "\u{0627}\u{0654}", // decomposes/composes to U+0623
    ] {
        assert_eq!(accept(&policy, ok).as_str(), ok, "{ok:?}");
    }

    // Excluded: detached Arabic mark, mark on Latin/digit base, tatweel, presentation form,
    // Quranic mark U+06D6, Sindhi U+06FD.
    for bad in [
        "\u{064E}",
        "a\u{064E}",
        "\u{0660}\u{064E}",
        "\u{0640}",
        "\u{FEE0}",
        "\u{0628}\u{06D6}",
        "\u{06FD}",
    ] {
        assert!(
            matches!(policy.admit(bad, &options).unwrap(), Admission::Refuse(_)),
            "expected refusal for {bad:?}"
        );
    }

    // Tatweel opted in explicitly via +u0640.
    let with_tatweel = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::ARABIC_SCRIPT.into()))
        .repertoire_scalar('\u{0640}')
        .build()
        .unwrap();
    assert_eq!(
        accept(&with_tatweel, "\u{0644}\u{0640}\u{0627}").as_str(),
        "\u{0644}\u{0640}\u{0627}"
    );
}

#[test]
fn latin_v1_admits_okina_and_modifier_letter_apostrophe() {
    assert!(PackId::LATIN_TEXT.contains(Edition::U18, '\u{02BB}'));
    assert!(PackId::LATIN_TEXT.contains(Edition::U18, '\u{02BC}'));

    let latin = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    for word in ["Hawai\u{02BB}i", "O\u{02BB}ahu", "a\u{02BC}b"] {
        assert_eq!(accept(&latin, word).as_str(), word);
    }
}

#[cfg(feature = "emoji-data")]
#[test]
fn conditional_delegation_with_zs_edge_whitespace_rules() {
    let edition = Edition::U18;
    let assert_outside = |policy: &Policy, input: &str, expected: char| {
        let Admission::Refuse(refused) = policy.admit(input, &FULL).unwrap() else {
            panic!(
                "expected refusal for U+{:04X} under {policy}",
                u32::from(expected)
            );
        };
        assert_eq!(
            refused.violations().len(),
            1,
            "{policy} {input:?}: {refused:?}"
        );
        assert_eq!(
            refused.violations()[0].reason(),
            &Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar: expected }
            },
            "{policy} {input:?}"
        );
    };
    let assert_rules_only = |policy: &Policy, input: &str, expected: &[RuleId]| {
        let Admission::Refuse(refused) = policy.admit(input, &FULL).unwrap() else {
            panic!("expected refusal for {input:?} under {policy}");
        };
        let mut actual = Vec::new();
        for violation in refused.violations() {
            match violation.reason() {
                Reason::Rule { id, .. } => actual.push(*id),
                other => panic!("unexpected non-rule violation for {input:?}: {other:?}"),
            }
        }
        assert_eq!(actual.as_slice(), expected, "{policy} {input:?}");
    };

    // Edge-only whitespace rules repair edge Zs (except U+1680) in preliminary repair, so they
    // pass repertoire, while leaving interior Zs and edge controls/separators undelegated.
    let line_end_only = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
        .build()
        .unwrap();
    let outer_only = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::OUTER_WHITESPACE, Action::Repair)
        .build()
        .unwrap();
    for edge_trimmed in ["a\u{00A0}", "a\u{2009}", "a\u{3000}"] {
        assert_eq!(accept(&line_end_only, edge_trimmed).as_str(), "a");
        assert_eq!(accept(&outer_only, edge_trimmed).as_str(), "a");
    }
    assert_eq!(accept(&outer_only, "\u{00A0}a\u{3000}").as_str(), "a");
    for interior in [("a\u{00A0}b", '\u{00A0}'), ("a\u{3000}b", '\u{3000}')] {
        assert_outside(&line_end_only, interior.0, interior.1);
        assert_outside(&outer_only, interior.0, interior.1);
    }
    for ch in [
        '\u{000B}', '\u{000C}', '\u{0085}', '\u{1680}', '\u{2028}', '\u{2029}',
    ] {
        let input = format!("a{ch}");
        assert_outside(&line_end_only, &input, ch);
        assert_outside(&outer_only, &input, ch);
    }

    // Adding nonstandard-separators delegates non-Cc, non-Cf White_Space (U+1680, U+2028,
    // U+2029), while Cc precedence keeps U+000B/U+000C/U+0085 under repertoire until a controls
    // rule is active.
    let with_sep = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
        .action(RuleId::NONSTANDARD_SEPARATORS, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(accept(&with_sep, "a\u{00A0}").as_str(), "a");
    assert_eq!(accept(&with_sep, "a\u{2009}").as_str(), "a");
    assert_eq!(accept(&with_sep, "a\u{3000}").as_str(), "a");
    for ch in ['\u{1680}', '\u{2028}', '\u{2029}'] {
        assert_rules_only(
            &with_sep,
            &format!("a{ch}"),
            &[RuleId::NONSTANDARD_SEPARATORS],
        );
    }
    for ch in ['\u{000B}', '\u{000C}', '\u{0085}'] {
        assert_outside(&with_sep, &format!("a{ch}"), ch);
    }

    let with_sep_and_ctrl = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .action(RuleId::OUTER_WHITESPACE, Action::Repair)
        .action(RuleId::NONSTANDARD_SEPARATORS, Action::Reject)
        .action(RuleId::CONTROLS_EXCEPT_LF, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        accept(&with_sep_and_ctrl, "\u{00A0}a\u{3000}").as_str(),
        "a"
    );
    for ch in ['\u{1680}', '\u{2028}', '\u{2029}'] {
        assert_rules_only(
            &with_sep_and_ctrl,
            &format!("a{ch}"),
            &[RuleId::NONSTANDARD_SEPARATORS],
        );
    }
    for ch in ['\u{000B}', '\u{000C}', '\u{0085}'] {
        assert_rules_only(
            &with_sep_and_ctrl,
            &format!("a{ch}"),
            &[RuleId::CONTROLS_EXCEPT_LF],
        );
    }

    // Presets with latin-text: no duplicate repertoire refusals at edges.
    let prose_latin = PolicyBuilder::new(edition)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    let label_latin = PolicyBuilder::new(edition)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    for trimmed in ["a\u{00A0}", "a\u{2009}", "a\u{3000}"] {
        assert_eq!(accept(&prose_latin, trimmed).as_str(), "a");
        assert_eq!(accept(&label_latin, trimmed).as_str(), "a");
    }
    for ch in ['\u{1680}', '\u{2028}', '\u{2029}'] {
        assert_rules_only(
            &prose_latin,
            &format!("a{ch}"),
            &[RuleId::NONSTANDARD_SEPARATORS],
        );
    }
    for ch in ['\u{2028}', '\u{2029}'] {
        assert_rules_only(
            &label_latin,
            &format!("a{ch}"),
            &[RuleId::LINE_BREAKS, RuleId::NONSTANDARD_SEPARATORS],
        );
    }
    assert_rules_only(&label_latin, "a\u{1680}", &[RuleId::NONSTANDARD_SEPARATORS]);
    for ch in ['\u{000B}', '\u{000C}', '\u{0085}'] {
        assert_rules_only(
            &prose_latin,
            &format!("a{ch}"),
            &[RuleId::CONTROLS_EXCEPT_TAB_LF],
        );
        assert_rules_only(
            &label_latin,
            &format!("a{ch}"),
            &[RuleId::CONTROLS_EXCEPT_LF, RuleId::LINE_BREAKS],
        );
    }
}

#[cfg(feature = "emoji-data")]
#[test]
fn rgi_only_flag_tags_with_explicit_scalar_additions() {
    let edition = Edition::U18;
    // Tag characters are non-PCM Cf, so Gate 4 rejects explicit additions via both builder and
    // policy-string parsing.
    assert!(matches!(
        PolicyBuilder::new(edition)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
            .repertoire_scalar_range('\u{E0020}', '\u{E007F}')
            .build(),
        Err(BuildError::IneligibleRepertoireScalar('\u{E0020}'))
    ));
    for single in ['\u{E0061}', '\u{E007F}'] {
        assert!(matches!(
            PolicyBuilder::new(edition)
                .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
                .repertoire_scalar(single)
                .build(),
            Err(BuildError::IneligibleRepertoireScalar(c)) if c == single
        ));
    }
    assert_eq!(
        Policy::parse_or_expand("prose:latin-text+ue0020..ue007f", edition)
            .unwrap_err()
            .kind(),
        crate::PolicyStringErrorKind::InvalidRepertoireScalar
    );

    // Adding U+1F3F4 (waving black flag base) succeeds; RGI subdivision flags pass under
    // prose while non-RGI CLDR flags are refused by tag-payloads and invisibles (with no
    // duplicate repertoire refusal on U+1F3F4 or delegated Cf tags).
    let flag = |id: &str| {
        let mut s = String::from("\u{1F3F4}");
        for b in id.bytes() {
            s.push(char::from_u32(0xE0000 + u32::from(b)).unwrap());
        }
        s.push('\u{E007F}');
        s
    };
    let prose_flag = Policy::parse_or_expand("prose:latin-text+u1f3f4", edition).unwrap();
    for rgi in ["gbeng", "gbsct", "gbwls"] {
        let text = flag(rgi);
        assert_eq!(accept(&prose_flag, &text).as_str(), text, "{rgi}");
    }
    for non_rgi in ["usca", "001"] {
        let text = flag(non_rgi);
        let Admission::Refuse(refused) = prose_flag.admit(text.as_str(), &FULL).unwrap() else {
            panic!("expected refusal for non-RGI flag {non_rgi}");
        };
        let rules: Vec<RuleId> = refused
            .violations()
            .iter()
            .map(|v| match v.reason() {
                Reason::Rule { id, .. } => *id,
                other => panic!("unexpected violation for {non_rgi}: {other:?}"),
            })
            .collect();
        assert!(
            rules.contains(&RuleId::TAG_PAYLOADS),
            "{non_rgi}: {rules:?}"
        );
        assert!(rules.contains(&RuleId::INVISIBLES), "{non_rgi}: {rules:?}");
    }

    // Under label:latin-text+u1f3f4 (which omits emoji), RGI flags pass while non-RGI flags
    // are refused by tag-payloads and invisibles. Adding emoji=reject refuses RGI flags via
    // emoji and non-RGI flags via emoji (on U+1F3F4), tag-payloads, and invisibles.
    let label_flag = Policy::parse_or_expand("label:latin-text+u1f3f4", edition).unwrap();
    let rgi_text = flag("gbeng");
    assert_eq!(accept(&label_flag, rgi_text.as_str()).as_str(), rgi_text);
    let label_emoji_flag =
        Policy::parse_or_expand("label:latin-text+u1f3f4:emoji=reject", edition).unwrap();
    let Admission::Refuse(refused_rgi) = label_emoji_flag.admit(rgi_text.as_str(), &FULL).unwrap()
    else {
        panic!("expected emoji refusal for RGI flag under label with emoji=reject");
    };
    assert_eq!(refused_rgi.violations().len(), 1);
    assert!(matches!(
        refused_rgi.violations()[0].reason(),
        Reason::Rule { id, .. } if *id == RuleId::EMOJI
    ));

    let usca_text = flag("usca");
    let Admission::Refuse(refused_usca) =
        label_emoji_flag.admit(usca_text.as_str(), &FULL).unwrap()
    else {
        panic!("expected refusal for usca under label with emoji=reject");
    };
    let usca_rules: Vec<RuleId> = refused_usca
        .violations()
        .iter()
        .map(|v| match v.reason() {
            Reason::Rule { id, .. } => *id,
            other => panic!("unexpected violation for usca under label: {other:?}"),
        })
        .collect();
    assert!(usca_rules.contains(&RuleId::EMOJI), "{usca_rules:?}");
    assert!(usca_rules.contains(&RuleId::TAG_PAYLOADS), "{usca_rules:?}");
    assert!(usca_rules.contains(&RuleId::INVISIBLES), "{usca_rules:?}");
}
