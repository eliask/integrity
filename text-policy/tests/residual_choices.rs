//! The admission view of `docs/residual-choices.md`: which spellings that can display the same as
//! a plain spelling survive `prose`, `label` and `source`.
//!
//! `fixtures/residual-choices.txt` holds each pair and its expected outcome under each preset,
//! written by hand from the presets' documented behaviour. This test admits both spellings of every
//! pair, fails on any outcome that differs from the expected one, and only then renders the page's
//! table between `<!-- BEGIN GENERATED: admission -->` and `<!-- END GENERATED: admission -->`.
//! With `TEXT_POLICY_WRITE_TABLES` set, a run whose outcomes all match rewrites that block; nothing
//! writes the fixture. Rendering results are measured separately, by
//! `tools/residual/measure.py`, since a browser or font upgrade changes them.
#![cfg(all(
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-latin-text"
))]
#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use text_policy::{
    Admission, Edition, Input, Options, Policy, PolicyBuilder, PresetId, Reason, Repertoire,
};

const FIXTURE: &str = include_str!("fixtures/residual-choices.txt");
const PAGE: &str = "text-policy/docs/residual-choices.md";
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
const EDITION: Edition = Edition::U18;
const OPTIONS: Options = Options::for_max_input(4096);
const PRESETS: [PresetId; 3] = [PresetId::PROSE, PresetId::LABEL, PresetId::SOURCE];

struct Pair<'a> {
    id: &'a str,
    choice: &'a str,
    plain: String,
    variant: String,
    expected: [&'a str; 3],
}

fn text(code_points: &str, id: &str) -> String {
    code_points
        .split(' ')
        .map(|hex| {
            let value = u32::from_str_radix(hex, 16)
                .unwrap_or_else(|_| panic!("{id}: {hex:?} is not a hexadecimal code point"));
            char::from_u32(value).unwrap_or_else(|| panic!("{id}: U+{hex} is not a scalar"))
        })
        .collect()
}

fn pairs() -> Vec<Pair<'static>> {
    let mut seen = HashSet::new();
    FIXTURE
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let cols: Vec<&str> = line.split('|').collect();
            assert_eq!(cols.len(), 7, "{line:?}: seven columns");
            assert!(
                seen.insert(cols[0]),
                "{}: a second row with this id",
                cols[0]
            );
            for outcome in &cols[4..7] {
                let known = ["kept", "kept-repaired", "plain-refused"].contains(outcome)
                    || outcome.starts_with("closed:")
                    || outcome.starts_with("closed-both:")
                    || outcome.starts_with("refused:");
                assert!(known, "{}: unknown outcome {outcome:?}", cols[0]);
            }
            let pair = Pair {
                id: cols[0],
                choice: cols[1],
                plain: text(cols[2], cols[0]),
                variant: text(cols[3], cols[0]),
                expected: [cols[4], cols[5], cols[6]],
            };
            assert_ne!(
                pair.plain, pair.variant,
                "{}: the variant is the plain spelling",
                pair.id
            );
            pair
        })
        .collect()
}

fn policies() -> Vec<Policy> {
    PRESETS
        .iter()
        .map(|&preset| {
            PolicyBuilder::new(EDITION)
                .preset(preset)
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap()
        })
        .collect()
}

fn joined(rules: BTreeSet<String>) -> String {
    rules.into_iter().collect::<Vec<_>>().join("+")
}

/// The accepted text and the rules that repaired it, or the rules that refused it.
fn admit(policy: &Policy, text: &str) -> Result<(String, BTreeSet<String>), BTreeSet<String>> {
    match policy
        .admit(Input::utf8_bytes(text.as_bytes()), &OPTIONS)
        .unwrap()
    {
        Admission::Pass(accepted) => Ok((
            accepted.as_str().to_owned(),
            accepted
                .repairs()
                .iter()
                .map(|repair| repair.rule().as_str().to_owned())
                .collect(),
        )),
        Admission::Refuse(refused) => Err(refused
            .violations()
            .iter()
            .map(|violation| match violation.reason() {
                Reason::Rule { id, .. } => id.as_str().to_owned(),
                Reason::RepairConflict { id, .. } => format!("conflict:{}", id.as_str()),
                other => format!("{other:?}"),
            })
            .collect()),
    }
}

/// The outcome in the fixture's vocabulary.
fn outcome(policy: &Policy, pair: &Pair<'_>) -> String {
    match (admit(policy, &pair.plain), admit(policy, &pair.variant)) {
        (Err(_), _) => "plain-refused".to_owned(),
        (Ok(_), Err(rules)) => format!("refused:{}", joined(rules)),
        (Ok((plain, plain_repairs)), Ok((variant, variant_repairs))) => {
            if plain == variant && plain_repairs.is_empty() {
                format!("closed:{}", joined(variant_repairs))
            } else if plain == variant {
                // The plain spelling is repaired too, so the repair does not turn the variant
                // into it: both become a third spelling.
                format!("closed-both:{}", joined(variant_repairs))
            } else if plain_repairs.is_empty() && variant_repairs.is_empty() {
                "kept".to_owned()
            } else {
                "kept-repaired".to_owned()
            }
        }
    }
}

fn escaped(text: &str) -> String {
    text.chars()
        .map(|c| {
            if (' '..='~').contains(&c) && c != '`' && c != '|' {
                c.to_string()
            } else {
                format!("\\u{{{:04X}}}", u32::from(c))
            }
        })
        .collect()
}

fn cell(outcome: &str) -> String {
    let rules = |list: &str| {
        list.split('+')
            .map(|rule| format!("`{}`", rule.split('@').next().unwrap_or(rule)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if outcome == "kept" {
        "**Kept**".to_owned()
    } else if outcome == "kept-repaired" {
        "**Kept** after a repair".to_owned()
    } else if outcome == "plain-refused" {
        "Refuses both".to_owned()
    } else if let Some(list) = outcome.strip_prefix("closed-both:") {
        format!("Repairs both to one spelling ({})", rules(list))
    } else if let Some(list) = outcome.strip_prefix("closed:") {
        format!("Repairs to the plain spelling ({})", rules(list))
    } else if let Some(list) = outcome.strip_prefix("refused:") {
        format!("Refuses ({})", rules(list))
    } else {
        panic!("unknown outcome {outcome}")
    }
}

fn render(pairs: &[Pair<'_>], ran: &[[String; 3]]) -> String {
    // One entry per choice: a GitHub table would give its prose cells narrow strips.
    let mut out = String::new();
    for (pair, outcomes) in pairs.iter().zip(ran) {
        writeln!(
            out,
            "- **{}**: plain `{}`, variant `{}`\n  - **Presets.** `prose`: {}. `label`: {}. `source`: {}.",
            pair.choice,
            escaped(&pair.plain),
            escaped(&pair.variant),
            cell(&outcomes[0]),
            cell(&outcomes[1]),
            cell(&outcomes[2]),
        )
        .unwrap();
    }
    let kept: Vec<usize> = (0..3)
        .map(|p| ran.iter().filter(|o| o[p].starts_with("kept")).count())
        .collect();
    write!(
        out,
        "\nOf these {} choices, `prose` keeps {}, `label` keeps {} and `source` keeps {}.",
        pairs.len(),
        kept[0],
        kept[1],
        kept[2]
    )
    .unwrap();
    out
}

fn with_block(page: &str, name: &str, body: &str) -> String {
    let begin = format!("<!-- BEGIN GENERATED: {name} -->\n");
    let end = format!("<!-- END GENERATED: {name} -->");
    assert_eq!(page.matches(&begin).count(), 1, "{PAGE}: one {begin:?}");
    assert_eq!(page.matches(&end).count(), 1, "{PAGE}: one {end:?}");
    let start = page.find(&begin).unwrap() + begin.len();
    let stop = page.find(&end).unwrap();
    assert!(start <= stop, "{PAGE}: {name} ends before it begins");
    let mut out = page.to_owned();
    out.replace_range(start..stop, &format!("{body}\n"));
    out
}

#[test]
fn with_block_detects_edited_generated_block() {
    let edited = "<!-- BEGIN GENERATED: sample -->\nstale\n<!-- END GENERATED: sample -->\n";
    let expected = with_block(edited, "sample", "fresh");
    assert_ne!(expected, edited);
    assert!(expected.contains("\nfresh\n"));
}

#[test]
fn the_page_shows_what_each_preset_does_with_each_choice() {
    let pairs = pairs();
    let policies = policies();
    let ran: Vec<[String; 3]> = pairs
        .iter()
        .map(|pair| [0, 1, 2].map(|p| outcome(&policies[p], pair)))
        .collect();
    let failures: Vec<String> = pairs
        .iter()
        .zip(&ran)
        .flat_map(|(pair, outcomes)| {
            (0..3)
                .filter(move |&p| outcomes[p] != pair.expected[p])
                .map(move |p| {
                    format!(
                        "{} under {}: expected {}, ran {}",
                        pair.id,
                        PRESETS[p].as_str(),
                        pair.expected[p],
                        outcomes[p]
                    )
                })
        })
        .collect();
    assert!(
        failures.is_empty(),
        "the outcomes differ from the expected ones, so the table is not rendered:\n{}",
        failures.join("\n")
    );
    let file = Path::new(ROOT).join(PAGE);
    let page = std::fs::read_to_string(&file).unwrap();
    let expected = with_block(&page, "admission", &render(&pairs, &ran));
    if expected != page {
        assert!(
            std::env::var_os("TEXT_POLICY_WRITE_TABLES").is_some(),
            "{PAGE} differs from the table the expected outcomes give. Rerun with \
             TEXT_POLICY_WRITE_TABLES=1 to rewrite its generated block, and review the change."
        );
        std::fs::write(&file, expected).unwrap();
    }
}
