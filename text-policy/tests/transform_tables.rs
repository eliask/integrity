//! The `nfkc` and `fold-width` transforms: `nfkc` against the independent
//! `unicode-normalization` crate for every scalar. `tools/generate_policy.py` generates their
//! tables, and generated_reproducibility.rs reproduces them.
#![cfg(feature = "edition-u18")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use text_policy::transform::{Operation, Recipe, transform};
use text_policy::{Edition, Options};
use unicode_normalization::UnicodeNormalization;

const EDITION: Edition = Edition::U18_0_2026;

fn escaped(text: &str) -> String {
    text.chars()
        .map(|c| format!("\\u{{{:04X}}}", u32::from(c)))
        .collect()
}

fn run(operation: Operation, text: &str) -> String {
    let recipe = Recipe::new(EDITION, vec![operation]).unwrap();
    transform(&recipe, text, &Options::for_max_input(1 << 20))
        .unwrap()
        .as_str()
        .to_owned()
}

/// Every scalar, in chunks joined by LF, which neither composes nor reorders with anything.
#[test]
fn nfkc_matches_an_independent_implementation_for_every_scalar() {
    let scalars: Vec<char> = (0..=0x10FFFF)
        .filter_map(char::from_u32)
        .filter(|&c| c != '\n')
        .collect();
    for chunk in scalars.chunks(4096) {
        let text: String = chunk.iter().flat_map(|&c| [c, '\n']).collect();
        let expected: String = text.nfkc().collect();
        let got = run(Operation::Nfkc, &text);
        if got != expected {
            let got: Vec<&str> = got.split('\n').collect();
            let want: Vec<&str> = expected.split('\n').collect();
            let (c, g, w) = chunk
                .iter()
                .zip(got.iter().zip(&want))
                .find(|(_, (g, w))| g != w)
                .map(|(c, (g, w))| (*c, *g, *w))
                .unwrap();
            panic!(
                "U+{:04X}: got {} want {}",
                u32::from(c),
                escaped(g),
                escaped(w)
            );
        }
    }
}

#[test]
fn fold_width_maps_only_wide_and_narrow_forms_then_composes() {
    // Fullwidth Latin, a halfwidth katakana with its halfwidth voiced mark, and what NFKC
    // folds but fold-width leaves: IDEOGRAPHIC SPACE, a ligature and a superscript.
    assert_eq!(
        run(
            Operation::FoldWidth,
            "\u{FF21}\u{FF42}\u{FF11}\u{3000}\u{FF76}\u{FF9E} \u{FB01}\u{00B2}"
        ),
        "Ab1\u{3000}\u{30AC} \u{FB01}\u{00B2}"
    );
    assert_eq!(
        run(
            Operation::Nfkc,
            "\u{FF21}\u{3000}\u{FF76}\u{FF9E} \u{FB01}\u{00B2}"
        ),
        "A \u{30AC} fi2"
    );
}
