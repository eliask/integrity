//! `changes()`: applying the changes in order to the original gives the accepted text exactly,
//! over admission alone and over a transform followed by admission, including ledgers whose
//! repairs overlap in the original.
#![cfg(all(feature = "edition-u18", feature = "emoji-data"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use text_policy::changes::{Changes, Precision, changes, cleaned_changes, proposed_changes};
use text_policy::transform::{Operation, Recipe, Selector, clean, transform};
use text_policy::{Admission, Attribution, Edition, Options, Policy, PolicyBuilder, PresetId};

const EDITION: Edition = Edition::U18_0_2026;

/// The field developer's pool (f-bindings F6): spaces, NO-BREAK SPACE, invisibles, a soft
/// hyphen, a combining accent, hyphens, CR, LF, BOM, joiners, TAB, IDEOGRAPHIC SPACE, a
/// precomposed letter and an emoji.
const POOL: [&str; 20] = [
    "a",
    "b",
    " ",
    "\u{00A0}",
    "\u{200B}",
    "\u{00AD}",
    "e",
    "\u{0301}",
    "\u{2010}",
    "-",
    "\r",
    "\n",
    "\u{FEFF}",
    "\u{200C}",
    "\u{200D}",
    "\t",
    "\u{3000}",
    "\u{00E9}",
    "\u{1F600}",
    "x",
];

/// More scalars for the transforms: controls, U+2028, direction controls and marks, tags,
/// fullwidth and halfwidth forms, a ligature, curly quotes, dashes and the ellipsis.
const EXTRA: [&str; 16] = [
    "\u{0003}",
    "\u{000C}",
    "\u{000B}",
    "\u{2028}",
    "\u{202E}",
    "\u{200F}",
    "\u{E0041}",
    "\u{E007F}",
    "\u{FF21}",
    "\u{FF76}",
    "\u{FF9E}",
    "\u{FB01}",
    "\u{201C}",
    "\u{2014}",
    "\u{2026}",
    "  ",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }

    fn text(&mut self, pools: &[&[&str]]) -> String {
        let len = self.below(10);
        (0..len)
            .map(|_| {
                let pool = pools[self.below(pools.len())];
                pool[self.below(pool.len())]
            })
            .collect()
    }
}

fn preset(id: PresetId) -> Policy {
    PolicyBuilder::new(EDITION).preset(id).build().unwrap()
}

fn options() -> Options {
    Options::for_max_input(4096)
}

/// Apply the changes to their original independently, checking order and extents.
fn apply(changes: &Changes<'_>) -> String {
    let original = changes.original();
    let mut out = String::new();
    let mut at = 0;
    for change in changes.iter() {
        let range = change.original_range();
        assert!(
            range.start >= at && range.start < range.end,
            "{range:?} after {at}"
        );
        assert_eq!(&original[range.clone()], change.removed());
        out.push_str(&original[at..range.start]);
        assert_eq!(out.len(), change.output_range().start);
        out.push_str(change.replacement());
        assert!(change.rules().next().is_some() || change.operations().next().is_some());
        at = range.end;
    }
    out.push_str(&original[at..]);
    out
}

/// Whether two repairs' sources overlap in the original.
fn sources_overlap(admission: &Admission<'_>) -> bool {
    let Admission::Pass(accepted) = admission else {
        return false;
    };
    let mut ranges: Vec<_> = accepted
        .repairs()
        .iter()
        .flat_map(|repair| match repair.source() {
            Attribution::Exact(range) | Attribution::Covering(range) => vec![range],
            Attribution::Disjoint(spans) => spans.iter().collect(),
        })
        .collect();
    ranges.sort_by_key(|r| (r.start, r.end));
    ranges.windows(2).any(|w| w[1].start < w[0].end)
}

#[test]
fn the_field_developers_overlapping_ledger_reconstructs() {
    // f-bindings F6: three rules claim overlapping sources.
    let text = "\u{FEFF}\r\u{200C}e";
    let admission = preset(PresetId::LABEL_V1).admit(text, &options()).unwrap();
    assert!(sources_overlap(&admission));
    let Admission::Pass(accepted) = &admission else {
        panic!("refused");
    };
    let view = changes(text, accepted, &options()).unwrap();
    assert_eq!(apply(&view), "e");
    let items: Vec<_> = view
        .iter()
        .map(|c| (c.original_range(), c.replacement(), c.precision()))
        .collect();
    // The BOM and U+200C are each one repair; the CR became LF (cr@1) and that LF was trimmed
    // (outer-whitespace@1), which compose into one change.
    assert_eq!(
        items,
        [
            (0..3, "", Precision::Exact),
            (3..4, "", Precision::Composed),
            (4..7, "", Precision::Exact)
        ]
    );
    let cr: Vec<_> = view
        .iter()
        .nth(1)
        .unwrap()
        .rules()
        .map(|r| r.as_str())
        .collect();
    assert_eq!(cr, ["cr@1", "outer-whitespace@1"]);
}

#[test]
fn admission_changes_reconstruct_over_twenty_thousand_strings() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for id in [PresetId::LABEL_V1, PresetId::PROSE_V1] {
        let policy = preset(id);
        let (mut repaired, mut overlapping) = (0, 0);
        for _ in 0..20_000 {
            let text = rng.text(&[&POOL]);
            let admission = policy.admit(text.as_str(), &options()).unwrap();
            let Admission::Pass(accepted) = &admission else {
                continue;
            };
            if accepted.repairs().is_empty() {
                continue;
            }
            repaired += 1;
            overlapping += usize::from(sources_overlap(&admission));
            let view = changes(&text, accepted, &options()).unwrap();
            assert_eq!(apply(&view), accepted.as_str(), "{text:?} under {id:?}");
        }
        println!("{id:?}: {repaired} repaired, {overlapping} with overlapping sources");
        assert!(repaired > 1000, "{repaired}");
        if id == PresetId::LABEL_V1 {
            assert!(overlapping > 1000, "{overlapping}");
        }
    }
}

fn random_recipe(rng: &mut Rng) -> Recipe {
    let choices = [
        Operation::Remove(Selector::ControlsExceptTabAndLineEndings),
        Operation::Remove(Selector::ControlsExceptLineEndings),
        Operation::Remove(Selector::Controls),
        Operation::Replace(
            Selector::scalars(['\u{2028}', '\u{000B}']).unwrap(),
            "\n".into(),
        ),
        Operation::Replace(Selector::scalars(['\t']).unwrap(), " ".into()),
        Operation::Remove(Selector::DirectionControls),
        Operation::Remove(Selector::DirectionMarks),
        Operation::Remove(Selector::InvalidTags),
        Operation::Remove(Selector::UnexpectedInvisibles),
        Operation::Replace(Selector::UnexpectedInvisibles, "<>".into()),
        Operation::CollapseSpaces,
        Operation::FoldWidth,
        Operation::Nfkc,
        Operation::AsciiPunctuation,
    ];
    let len = 1 + rng.below(4);
    let operations = (0..len)
        .map(|_| choices[rng.below(choices.len())].clone())
        .collect();
    Recipe::new(EDITION, operations).unwrap()
}

#[test]
fn transform_and_admission_changes_reconstruct_over_twenty_thousand_strings() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let policies = [preset(PresetId::LABEL_V1), preset(PresetId::PROSE_V1)];
    let (mut accepted_count, mut composed) = (0, 0);
    for _ in 0..20_000 {
        let text = rng.text(&[&POOL, &EXTRA]);
        let recipe = random_recipe(&mut rng);
        let policy = &policies[rng.below(2)];

        let proposed = transform(&recipe, text.as_str(), &options()).unwrap();
        let view = proposed_changes(&proposed, &options()).unwrap();
        assert_eq!(apply(&view), proposed.as_str(), "{text:?} {recipe}");

        let cleaned = clean(&recipe, policy, text.as_str(), &options()).unwrap();
        assert_eq!(cleaned.transformed().as_str(), proposed.as_str());
        let Some(view) = cleaned_changes(&cleaned, &options()) else {
            assert!(cleaned.refused().is_some());
            continue;
        };
        let view = view.unwrap();
        accepted_count += 1;
        composed += view
            .iter()
            .filter(|c| c.precision() == Precision::Composed)
            .count();
        assert_eq!(
            apply(&view),
            cleaned.accepted().unwrap().as_str(),
            "{text:?} {recipe} {policy}"
        );
    }
    println!("{accepted_count} accepted, {composed} composed changes");
    assert!(
        accepted_count > 5000 && composed > 0,
        "{accepted_count} {composed}"
    );
}

#[test]
fn a_storage_cap_too_small_for_the_precise_view_gives_one_coarse_change() {
    let text = "a\u{00A0}b\u{00A0}c\u{00A0}d";
    let policy = preset(PresetId::LABEL_V1);
    let Admission::Pass(accepted) = policy.admit(text, &options()).unwrap() else {
        panic!("refused");
    };
    let tight = options().with_storage_bytes(64);
    let view = changes(text, &accepted, &tight).unwrap();
    let items: Vec<_> = view
        .iter()
        .map(|c| (c.original_range(), c.replacement(), c.precision()))
        .collect();
    assert_eq!(items, [(1..9, " b c ", Precision::Coarse)]);
    assert_eq!(apply(&view), "a b c d");
}

#[test]
fn a_wrong_original_is_a_mismatch() {
    let policy = preset(PresetId::PROSE_V1);
    let Admission::Pass(accepted) = policy.admit("a\r\nb", &options()).unwrap() else {
        panic!("refused");
    };
    assert_eq!(
        changes("a\r\nc", &accepted, &options()).unwrap_err(),
        text_policy::changes::ChangesError::Mismatch
    );
}
