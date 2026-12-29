//! The `nfkc` and `fold-width` transforms: `nfkc` against the independent
//! `unicode-normalization` crate for every scalar. `tools/generate_policy.py` generates their
//! tables, and generated_reproducibility.rs reproduces them.
#![cfg(feature = "edition-u18")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use text_policy::transform::{Operation, Recipe, transform};
use text_policy::{Edition, Options};
use unicode_normalization::UnicodeNormalization;

const EDITION: Edition = Edition::U18;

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
fn fold_width_maps_only_width_vertical_and_small_forms_then_composes() {
    // Fullwidth Latin, a halfwidth katakana with its halfwidth voiced mark, and what NFKC
    // folds but fold-width leaves: IDEOGRAPHIC SPACE, a ligature and a superscript.
    assert_eq!(
        run(
            Operation::FoldWidth,
            "\u{FF21}\u{FF42}\u{FF11}\u{3000}\u{FF76}\u{FF9E} \u{FB01}\u{00B2}"
        ),
        "Ab1\u{3000}\u{30AC} \u{FB01}\u{00B2}"
    );
    // Vertical and small punctuation becomes the ordinary punctuation its mapping names. The
    // sesame dots have no mapping, the dashed overlines are `<compat>`, and the vertical kana
    // digraph U+309F maps to two letters: fold-width leaves them.
    assert_eq!(
        run(
            Operation::FoldWidth,
            "\u{FE35}\u{5C71}\u{FE36}\u{FE10}\u{FE59}a\u{FE5A}\u{FE45}\u{FE49}\u{309F}"
        ),
        "(\u{5C71}),(a)\u{FE45}\u{FE49}\u{309F}"
    );
    for scalar in (0xFE10..=0xFE6B).filter_map(char::from_u32) {
        let folded = run(Operation::FoldWidth, &scalar.to_string());
        let nfkc: String = scalar.to_string().nfkc().collect();
        let tagged = matches!(scalar, '\u{FE10}'..='\u{FE19}' | '\u{FE30}'..='\u{FE44}' | '\u{FE47}'..='\u{FE48}' | '\u{FE50}'..='\u{FE6B}')
            && nfkc != scalar.to_string();
        // The mapping names one scalar, which fold-width keeps even where NFKC folds it further:
        // the vertical ellipsis and two-dot leader become U+2026 and U+2025, not dots.
        let expected = match scalar {
            '\u{FE19}' => "\u{2026}".to_owned(),
            '\u{FE30}' => "\u{2025}".to_owned(),
            _ if tagged => nfkc,
            _ => scalar.to_string(),
        };
        assert_eq!(folded, expected, "U+{:04X}", u32::from(scalar));
    }
    assert_eq!(
        run(
            Operation::Nfkc,
            "\u{FF21}\u{3000}\u{FF76}\u{FF9E} \u{FB01}\u{00B2}"
        ),
        "A \u{30AC} fi2"
    );
}
