use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::LazyLock;

use super::*;
use crate::{
    Attribution, DecidingTarget, FieldId, FindingKind, IngressConfig, Limits, Outcome, PackId,
    PolicyBuilder, PolicyMatcher, RefusalClass, RefusalReason, RuleId,
};

macro_rules! ucd {
    ($name:literal) => {
        include_str!(concat!(
            "../../../../bounded-unicode/tools/ucd-18.0.0/",
            $name
        ))
    };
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
    ucd!("Unihan_DictionaryLikeData.txt")
        .lines()
        .filter_map(|line| field(line, "kUnihanCore2020"))
        .chain(
            ucd!("Unihan_OtherMappings.txt")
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
    cjk_letters: Vec<bool>,
    categories: Vec<u8>,
    marks: Vec<bool>,
    admitted_marks: [BTreeSet<char>; 4],
    marked: [BTreeSet<String>; 4],
    hangul: BTreeSet<String>,
    #[cfg_attr(not(feature = "emoji-data"), allow(dead_code))]
    primary: Vec<&'static str>,
    #[cfg_attr(not(feature = "emoji-data"), allow(dead_code))]
    extensions: BTreeMap<usize, &'static str>,
    decomposition: BTreeMap<char, Vec<char>>,
    combining_class: Vec<u8>,
}

const PACKS: [PackId; 4] = [
    PackId::LATIN_V1,
    PackId::GREEK_LIMITED_V1,
    PackId::CYRILLIC_LIMITED_V1,
    PackId::CJK_LIMITED_V1,
];
const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";
const PACK_SCRIPTS: [&[&str]; 4] = [
    &["Latn"],
    &["Grek"],
    &["Cyrl"],
    &["Hani", "Hira", "Kana", "Hang"],
];

impl Reference {
    #[cfg(feature = "emoji-data")]
    fn scripts(&self, ch: char) -> impl Iterator<Item = &'static str> {
        let cp = ch as usize;
        self.extensions
            .get(&cp)
            .copied()
            .unwrap_or(self.primary[cp])
            .split_whitespace()
    }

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
    let mut combining_class = vec![0; LIMIT];
    let mut canonical = BTreeMap::new();
    let mut range_start = None;
    for line in ucd!("UnicodeData.txt").lines() {
        let columns: Vec<_> = line.split(';').collect();
        let cp = u32::from_str_radix(columns[0], 16).unwrap();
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
            shared[i] = value <= 0x7F
                && (matches!(category, b'N' | b'P' | b'S')
                    || (matches!(value, 0x0A | 0x20) && whitespace.contains(&value)));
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
            letters[0][i] = scripts[i] == "Latn" && (!excluded || matches!(value, 0xAA | 0xBA));
            if excluded {
                continue;
            }
            if unified.contains(&value) {
                letters[3][i] = IDENTIFIER_ALLOWED.contains(&value)
                    || HAN_IDEOGRAPHS.contains(&value)
                    || matches!(
                        char::from_u32(value),
                        Some('鿔' | '鿭' | '𫟷' | '鿬' | '鿫')
                    );
            } else if IDENTIFIER_ALLOWED.contains(&value)
                || matches!(
                    char::from_u32(value),
                    Some('ѝ' | 'Ѝ' | 'ѐ' | 'Ѐ' | 'ㄱ'..='ㅣ')
                )
            {
                for (set, wanted) in letters.iter_mut().zip(PACK_SCRIPTS).skip(1) {
                    set[i] = wanted.contains(&scripts[i])
                        || (matches!(scripts[i], "Zyyy" | "Zinh")
                            && extensions.get(&i).is_some_and(|options| {
                                options.split_whitespace().any(|sc| wanted.contains(&sc))
                            }));
                }
            }
        }
    }
    for ch in "‘’‚“”„«»‹›–—…¿¡€£°§·".chars() {
        shared[ch as usize] = true;
    }
    let mut members = std::array::from_fn(|pack| {
        letters[pack]
            .iter()
            .zip(&shared)
            .map(|(&l, &s)| l || s)
            .collect::<Vec<_>>()
    });
    for ch in CJK_PUNCTUATION.chars() {
        members[3][ch as usize] = true;
    }
    let mut reference = Reference {
        members,
        cjk_letters: letters[3].clone(),
        categories,
        marks,
        admitted_marks: std::array::from_fn(|_| BTreeSet::new()),
        marked: std::array::from_fn(|_| BTreeSet::new()),
        hangul: BTreeSet::new(),
        primary: scripts,
        extensions,
        decomposition: canonical,
        combining_class,
    };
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

pub(super) fn matches(packs: &PackSet, input: &str) -> Vec<(Range<usize>, FindingKind)> {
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
    let cjk_scalar = |scalar: char| {
        // The derived CJK letters include admitted Han letter numbers such as 〇.
        REFERENCE.cjk_letters[scalar as usize] || CJK_PUNCTUATION.contains(scalar)
    };
    let mut previous_cjk = false;
    for cluster in super::clusters(input) {
        let mut chars = input[cluster.clone()].char_indices().peekable();
        while let Some((at, scalar)) = chars.next() {
            let start = cluster.start + at;
            let mark = REFERENCE.marks[scalar as usize];
            let hangul = has_cjk.then(|| hangul_end(start, input)).flatten();
            let letter_end = hangul.unwrap_or(start + scalar.len_utf8());
            while chars
                .next_if(|&(at, _)| cluster.start + at < letter_end)
                .is_some()
            {}
            let space = has_cjk && scalar == '\u{3000}';
            if space {
                let next_cjk = input[letter_end..]
                    .chars()
                    .next()
                    .is_some_and(|ch| cjk_scalar(ch) || hangul_end(letter_end, input).is_some());
                if !previous_cjk && !next_cjk {
                    findings.push((start..letter_end, FindingKind::IdeographicSpaceContext));
                    previous_cjk = false;
                    continue;
                }
            }
            previous_cjk = has_cjk && (cjk_scalar(scalar) || hangul.is_some());
            if !mark
                && !space
                && hangul.is_none()
                && !indexes
                    .iter()
                    .any(|&i| REFERENCE.members[i][scalar as usize])
            {
                findings.push((start..letter_end, FindingKind::OutsideRepertoire { scalar }));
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
                previous_cjk = !mark && has_cjk && admitted(3);
                if !mark && indexes.iter().copied().any(admitted) {
                    continue;
                }
                findings.push((start..end, FindingKind::InvalidMarkSequence));
            }
        }
    }
    findings
}

#[cfg(feature = "emoji-data")]
pub(super) fn mixed_script_words(input: &str) -> Vec<(Range<usize>, FindingKind)> {
    let combinations: [&[&str]; 3] = [
        &["Latn", "Hani", "Hira", "Kana"],
        &["Latn", "Hani", "Bopo"],
        &["Latn", "Hani", "Hang"],
    ];
    let word_scalar = |ch: char| matches!(REFERENCE.categories[ch as usize], b'L' | b'M');
    let mut findings = Vec::new();
    let mut cursor = 0;
    for word in input.split(|ch| !word_scalar(ch)) {
        let start = cursor;
        cursor += word.len();
        let scripts: Vec<BTreeSet<_>> = word
            .chars()
            .filter(|&ch| REFERENCE.categories[ch as usize] == b'L')
            .map(|ch| {
                REFERENCE
                    .scripts(ch)
                    .filter(|sc| !matches!(*sc, "Zyyy" | "Zinh"))
                    .collect::<BTreeSet<_>>()
            })
            .filter(|set| !set.is_empty())
            .collect();
        if scripts.first().is_some_and(|first| {
            !first
                .iter()
                .any(|sc| scripts.iter().all(|set| set.contains(sc)))
        }) && !combinations.iter().any(|combo| {
            scripts
                .iter()
                .all(|set| combo.iter().any(|sc| set.contains(sc)))
        }) {
            findings.push((start..cursor, FindingKind::MixedScriptWord));
        }
        cursor += input[cursor..].chars().next().map_or(0, char::len_utf8);
    }
    findings
}

#[test]
fn canonical_spellings_require_admitted_source_scalars() {
    for (pack, input, nfc) in [
        (PackId::GREEK_LIMITED_V1, "α\u{0345}\u{0301}", "ᾴ"),
        (PackId::GREEK_LIMITED_V1, "ϊ\u{0301}", "ΐ"),
        (PackId::LATIN_V1, "a\u{0302}\u{0323}", "ậ"),
        (PackId::LATIN_V1, "â\u{0323}", "ậ"),
        (PackId::LATIN_V1, "Å\u{0301}", "Ǻ"),
    ] {
        assert!(matches(&pack.into(), input).is_empty(), "{input:?}");
        let eval = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .repertoire(Repertoire::packs(pack.into()))
                .repair(&[RuleId::NON_NFC_V1])
                .build()
                .unwrap(),
        )
        .unwrap()
        .evaluate(input, FULL);
        assert!(matches!(eval.outcome(), Outcome::Pass(_)), "{input:?}");
        assert_eq!(eval.accepted().unwrap().as_str(), nfc, "{input:?}");
    }

    for (pack, input, kind) in [
        (
            PackId::GREEK_LIMITED_V1,
            "Ω",
            FindingKind::OutsideRepertoire { scalar: 'Ω' },
        ),
        (
            PackId::LATIN_V1,
            "Å",
            FindingKind::OutsideRepertoire { scalar: 'Å' },
        ),
        (
            PackId::LATIN_V1,
            "K",
            FindingKind::OutsideRepertoire { scalar: 'K' },
        ),
        (
            PackId::LATIN_V1,
            "e\u{0340}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::LATIN_V1,
            "e\u{0341}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::LATIN_V1,
            "i\u{0344}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::GREEK_LIMITED_V1,
            "α\u{0340}\u{0345}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::GREEK_LIMITED_V1,
            "α\u{0341}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::GREEK_LIMITED_V1,
            "Ω\u{0343}\u{0345}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::GREEK_LIMITED_V1,
            "ι\u{0344}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::CYRILLIC_LIMITED_V1,
            "и\u{0340}",
            FindingKind::InvalidMarkSequence,
        ),
        (
            PackId::CYRILLIC_LIMITED_V1,
            "г\u{0341}",
            FindingKind::InvalidMarkSequence,
        ),
    ]
    .into_iter()
    .chain(PACKS.map(|pack| {
        (
            pack,
            ";",
            FindingKind::OutsideRepertoire { scalar: '\u{037e}' },
        )
    })) {
        let nfd = REFERENCE.nfd(input.chars());
        assert!(matches(&pack.into(), &nfd).is_empty(), "{pack:?}: {nfd:?}");
        assert_eq!(matches(&pack.into(), input), [(0..input.len(), kind)]);
        let eval = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .repertoire(Repertoire::packs(pack.into()))
                .repair(&[RuleId::NON_NFC_V1])
                .build()
                .unwrap(),
        )
        .unwrap()
        .evaluate(input, FULL);
        let Outcome::Refuse(refused) = eval.outcome() else {
            panic!("expected refusal for {pack:?}: {input:?}, got {eval:?}");
        };
        assert_eq!(
            refused.deciding_refusal().class(),
            RefusalClass::Rule,
            "{pack:?}: {input:?}"
        );
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Repertoire,
            "{pack:?}: {input:?}"
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Repertoire,
                kind,
            },
            "{pack:?}: {input:?}"
        );
        assert!(
            matches!(
                refused.attribution(),
                Attribution::Exact(s) if s.start() == 0 && u64::try_from(input.len()).ok() == Some(s.end())
            ),
            "{pack:?}: {input:?} -> {:?}",
            refused.attribution()
        );
    }
}

#[test]
fn generated_membership_agrees_with_pinned_inputs_for_every_scalar() {
    for scalar in (0..=0x10FFFF).filter_map(char::from_u32) {
        assert_eq!(
            bounded_unicode::Edition::U18_0_2026.is_mark(scalar),
            REFERENCE.marks[scalar as usize],
            "{scalar:?}"
        );
        for (i, pack) in PACKS.into_iter().enumerate() {
            assert_eq!(
                pack.contains(scalar),
                REFERENCE.members[i][scalar as usize],
                "{pack:?}: {scalar:?}"
            );
        }
    }
}

#[test]
fn pack_membership_matches_snapshots() {
    let fixtures = [
        include_str!("../../../tests/fixtures/latin@1.txt"),
        include_str!("../../../tests/fixtures/greek-limited@1.txt"),
        include_str!("../../../tests/fixtures/cyrillic-limited@1.txt"),
        include_str!("../../../tests/fixtures/cjk-limited@1.txt"),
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
        pack.as_str()
    );
    let mut scalars = (0..=0x10FFFF)
        .filter_map(char::from_u32)
        .filter(|&ch| pack.contains(ch))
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
    for spelling in pack.marked_spellings() {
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
    let profile = Profile::from_field(
        FieldId::PROSE_V1,
        Repertoire::packs(PackSet::MULTILINGUAL_LIMITED),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    for input in ["〇\u{3000}x", "x\u{3000}〇"] {
        assert!(
            matches(&PackSet::MULTILINGUAL_LIMITED, input).is_empty(),
            "{input:?}"
        );
        let eval = profile.evaluate(input, FULL);
        assert!(matches!(eval.outcome(), Outcome::Pass(_)), "{input:?}");
        assert_eq!(eval.accepted().unwrap().as_str(), input);
    }
}

#[test]
fn ideographic_space_context_agrees_for_every_admitted_scalar() {
    for (i, pack) in PACKS.into_iter().enumerate() {
        // Enable the contextual rule even when the neighbour comes from another pack.
        let packs = PackSet::from(pack).union(&PackId::CJK_LIMITED_V1.into());
        let scalars = (0..=0x10FFFF)
            .filter_map(char::from_u32)
            .filter(|&ch| REFERENCE.members[i][ch as usize]);
        for ch in scalars {
            for input in [format!("{ch}\u{3000}!"), format!("!\u{3000}{ch}")] {
                let expected = matches(&packs, &input);
                let mut actual = Vec::new();
                super::super::repertoire::matches(
                    bounded_unicode::Edition::U18_0_2026,
                    &packs,
                    &input,
                    &mut Work::new(u64::MAX),
                    |span, kind, _| {
                        actual.push((span.unwrap(), kind));
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(actual, expected, "{pack:?}: {input:?}");
            }
        }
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
        assert_eq!(
            pack.marked_spellings()
                .iter()
                .copied()
                .collect::<BTreeSet<_>>(),
            expected.iter().map(String::as_str).collect::<BTreeSet<_>>(),
            "{pack:?}"
        );
        let profile = Profile::from_resolved_policy(
            PolicyBuilder::new()
                .repertoire(Repertoire::packs(pack.into()))
                .repair(&[RuleId::NON_NFC_V1])
                .build()
                .unwrap(),
        )
        .unwrap();
        for spelling in expected.iter().chain(
            REFERENCE
                .hangul
                .iter()
                .filter(|_| pack == PackId::CJK_LIMITED_V1),
        ) {
            let eval = profile.evaluate(spelling.as_str(), FULL);
            assert!(
                matches!(eval.outcome(), Outcome::Pass(_)),
                "{pack:?}: {spelling:?}"
            );
            let nfc: String = spelling.nfc().collect();
            assert_eq!(eval.accepted().unwrap().as_str(), nfc.as_str());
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
            assert!(!PackId::CJK_LIMITED_V1.contains(ch), "{ch:?}");
            excluded += 1;
        }
    }
    assert_eq!(excluded, 86);
    // Both letters are unified ideographs in the compatibility block.
    for ch in ['\u{FA11}', '\u{FA1F}'] {
        assert!(PackId::CJK_LIMITED_V1.contains(ch));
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
    let profile = Profile::from_field(
        FieldId::PROSE_V1,
        Repertoire::packs(PackId::CJK_LIMITED_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    )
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
            let eval = profile.evaluate(name.as_str(), FULL);
            assert!(
                matches!(eval.outcome(), Outcome::Pass(_)),
                "element {atomic_number} {name:?}"
            );
            assert_eq!(eval.accepted().unwrap().as_str(), name.as_str());
        }
        assert_eq!(additions, expected_additions);
    }
}
