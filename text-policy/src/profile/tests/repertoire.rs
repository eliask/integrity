use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::*;

macro_rules! ucd {
    ($name:literal) => {
        include_str!(concat!("../../../tools/ucd-18.0.0/", $name))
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

struct Reference {
    latin: Vec<bool>,
    marks: Vec<bool>,
    marked_latin: BTreeSet<String>,
    decomposition: BTreeMap<char, Vec<char>>,
    combining_class: Vec<u8>,
}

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
    let mut scripts = vec!["Unknown"; LIMIT];
    for (range, script) in properties(ucd!("Scripts.txt")) {
        scripts[*range.start() as usize..=*range.end() as usize].fill(script);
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

    let mut letters = vec![false; LIMIT];
    let mut shared = vec![false; LIMIT];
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
            marks[i] = category == b'M';
            shared[i] = value <= 0x7F
                && (matches!(category, b'N' | b'P' | b'S')
                    || (matches!(value, 0x0A | 0x20) && whitespace.contains(&value)));
            letters[i] = category == b'L'
                && scripts[i] == "Latin"
                && !ignorables.contains(&value)
                && (matches!(value, 0xAA | 0xBA)
                    || !matches!(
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
                    ));
        }
    }
    for ch in "‘’‚“”„«»‹›–—…¿¡€£°§·".chars() {
        shared[ch as usize] = true;
    }
    let latin = letters.iter().zip(shared).map(|(&l, s)| l || s).collect();
    let mut reference = Reference {
        latin,
        marks,
        marked_latin: BTreeSet::new(),
        decomposition: canonical,
        combining_class,
    };
    reference.marked_latin = reference
        .decomposition
        .keys()
        .copied()
        .filter(|&ch| letters[ch as usize])
        .filter_map(|ch| {
            let spelling = reference.nfd(std::iter::once(ch));
            let mut chars = spelling.chars();
            let base = chars.next().unwrap();
            let allowed = letters[base as usize]
                && !chars.as_str().is_empty()
                && chars.all(|mark| {
                    let i = mark as usize;
                    reference.marks[i]
                        && !ignorables.contains(&(mark as u32))
                        && extensions.get(&i).map_or_else(
                            || matches!(scripts[i], "Latin" | "Common" | "Inherited"),
                            |scripts| scripts.split_whitespace().any(|script| script == "Latn"),
                        )
                });
            allowed.then_some(spelling)
        })
        .collect();
    reference
});

pub(super) fn matches(packs: PackSet, input: &str) -> Vec<(Range<usize>, Kind)> {
    assert_eq!(packs, Pack::Latin.into());
    let mut findings = Vec::new();
    for cluster in super::clusters(input) {
        let mut chars = input[cluster.clone()].char_indices().peekable();
        while let Some((at, scalar)) = chars.next() {
            let start = cluster.start + at;
            let mark = REFERENCE.marks[scalar as usize];
            let scalar_end = start + scalar.len_utf8();
            if !mark && !REFERENCE.latin[scalar as usize] {
                findings.push((start..scalar_end, Kind::OutsideRepertoire { scalar }));
                continue;
            }
            let mut end = scalar_end;
            while let Some((at, next)) = chars.next_if(|&(_, ch)| REFERENCE.marks[ch as usize]) {
                end = cluster.start + at + next.len_utf8();
            }
            if mark
                || (end > scalar_end
                    && !REFERENCE
                        .marked_latin
                        .contains(&REFERENCE.nfd(input[start..end].chars())))
            {
                findings.push((start..end, Kind::InvalidMarkSequence));
            }
        }
    }
    findings
}

#[test]
fn generated_membership_agrees_with_pinned_inputs_for_every_scalar() {
    for scalar in (0..=0x10FFFF).filter_map(char::from_u32) {
        assert_eq!(
            super::super::repertoire::is_mark(scalar),
            REFERENCE.marks[scalar as usize],
            "{scalar:?}"
        );
        assert_eq!(
            Pack::Latin.contains(scalar),
            REFERENCE.latin[scalar as usize],
            "{scalar:?}"
        );
    }
    assert_eq!(
        Pack::Latin
            .marked_spellings()
            .iter()
            .copied()
            .collect::<BTreeSet<_>>(),
        REFERENCE.marked_latin.iter().map(String::as_str).collect(),
    );
    let profile = Profile::builder()
        .allow(Pack::Latin)
        .repair(Rule::NonNfc)
        .build()
        .unwrap();
    for spelling in REFERENCE.marked_latin.iter() {
        let result = profile.apply(spelling.as_str(), FULL).unwrap();
        assert_eq!(result.verdict, Verdict::Pass, "{spelling:?}");
        let nfc: String = spelling.nfc().collect();
        assert_eq!(result.output.as_deref(), Some(nfc.as_str()));
    }
}
