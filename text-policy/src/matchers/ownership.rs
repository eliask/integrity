//! Which rules can match the same scalar occurrence, checked against the reviewed list in
//! `coverage/rule-overlaps.txt`.
//!
//! A `permit` or `repair` on one rule does what it says only if no other rule matches the same
//! character: an override that both `direction-overrides` and `invisibles` matched could never be
//! admitted by a path line that permits one of them. So each scalar should have one owning rule,
//! and every exception is written down with its reason.
//!
//! Rules come in two kinds. A character rule matches characters for what they are, perhaps
//! narrowed by their neighbours, as `invisibles` passes a joiner between Persian letters. An
//! arrangement rule matches where characters stand or how a sequence is spelled, such as a space
//! at the end of a line or a word that mixes scripts; it shares characters with the character
//! rules by design and is listed once in the file with its reason.
//!
//! The check probes every scalar that two character rules could match, by the dispatcher's
//! trigger tables, which `step3_trigger_tables_are_conservative_over_all_scalars` holds
//! conservative, in a fixed set of contexts through the real inspection engine. Two rules overlap
//! at a scalar when matches of both cover the same occurrence of it in one probe. The pairs and
//! their scalars must equal the file's, so an undeclared overlap, and a declared one that no
//! longer occurs, fails.

#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::core::{ScalarFacts, rule_bit};
use super::dispatcher::{STEP3_STATEFUL_MASK, stateful_trigger_mask};
use super::scalars::{STATELESS_RULES_MASK, stateless_hits};
use crate::inspection::{
    DetailRequest, FeatureKind, InspectionOutcome, InspectionRequest, inspect,
};
use crate::{Edition, Options, RuleId};

const DECLARED: &str = include_str!("../../coverage/rule-overlaps.txt");

/// Neighbours a probe puts on both sides of the scalar: Latin, Cyrillic, Arabic and Thai
/// letters, a Devanagari virama, a CJK ideograph, space, line feed, carriage return, a combining
/// mark, a zero-width joiner and an emoji, as the behaviour digests use.
const AROUND: [char; 12] = [
    'a',
    '\u{430}',
    '\u{628}',
    '\u{E01}',
    '\u{94D}',
    '\u{4E00}',
    ' ',
    '\n',
    '\r',
    '\u{301}',
    '\u{200D}',
    '\u{1F468}',
];

/// What a probe puts after the scalar alone: a presentation selector, a keycap, a skin tone.
const AFTER: [char; 4] = ['\u{FE0E}', '\u{FE0F}', '\u{20E3}', '\u{1F3FB}'];

/// The probe texts for `c`, each with the byte ranges where `c` stands.
fn probes(c: char) -> Vec<(String, Vec<(usize, usize)>)> {
    let mut out = Vec::new();
    let mut push = |parts: &[Option<char>]| {
        let mut text = String::new();
        let mut at = Vec::new();
        for part in parts {
            match part {
                Some(x) => text.push(*x),
                None => {
                    let start = text.len();
                    text.push(c);
                    at.push((start, text.len()));
                }
            }
        }
        out.push((text, at));
    };
    push(&[None]);
    push(&[None, None]);
    push(&[Some('a'), None, None, Some('a')]);
    push(&[Some('a'), None]);
    push(&[None, Some('a')]);
    push(&[Some('a'), None, Some(' ')]);
    push(&[Some(' '), None, Some('a')]);
    for x in AROUND {
        push(&[Some(x), None, Some(x)]);
    }
    for x in AFTER {
        push(&[None, Some(x)]);
    }
    out
}

/// A parsed `rule-overlaps.txt`.
struct Declared {
    arrangement: Vec<RuleId>,
    pairs: BTreeMap<(RuleId, RuleId), Vec<(u32, u32)>>,
}

fn rule(id: &str) -> RuleId {
    RuleId::resolve(id).unwrap_or_else(|| panic!("rule-overlaps.txt: unknown rule {id}"))
}

fn ranges(tokens: &[&str]) -> Vec<(u32, u32)> {
    tokens
        .iter()
        .map(|t| {
            let (a, b) = t.split_once("..").unwrap_or((t, t));
            let parse = |h: &str| {
                u32::from_str_radix(h, 16)
                    .unwrap_or_else(|_| panic!("rule-overlaps.txt: bad range {t}"))
            };
            (parse(a), parse(b))
        })
        .collect()
}

fn parse() -> Declared {
    let mut arrangement = Vec::new();
    let mut pairs = BTreeMap::new();
    let mut reason_due: Option<String> = None;
    for line in DECLARED.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if line.starts_with(' ') {
            reason_due = None;
            continue;
        }
        assert!(
            reason_due.is_none(),
            "rule-overlaps.txt: {} has no reason",
            reason_due.unwrap_or_default()
        );
        let tokens: Vec<&str> = line.split_whitespace().collect();
        match tokens.as_slice() {
            ["arrangement", rules @ ..] => arrangement.extend(rules.iter().map(|r| rule(r))),
            [a, b, scalars @ ..] => {
                let (a, b) = (rule(a), rule(b));
                assert!(a < b, "rule-overlaps.txt: write {a} {b} in catalogue order");
                assert!(
                    pairs.insert((a, b), ranges(scalars)).is_none(),
                    "rule-overlaps.txt: {a} {b} twice"
                );
            }
            _ => panic!("rule-overlaps.txt: cannot read {line:?}"),
        }
        reason_due = Some(line.to_owned());
    }
    assert!(
        reason_due.is_none(),
        "rule-overlaps.txt: {} has no reason",
        reason_due.unwrap_or_default()
    );
    Declared { arrangement, pairs }
}

fn ranges_of(scalars: &[u32]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &s in scalars {
        match out.last_mut() {
            Some(last) if last.1 + 1 == s => last.1 = s,
            _ => out.push((s, s)),
        }
    }
    out
}

fn write_ranges(out: &mut String, ranges: &[(u32, u32)]) {
    for &(a, b) in ranges {
        if a == b {
            let _ = write!(out, " {a:04X}");
        } else {
            let _ = write!(out, " {a:04X}..{b:04X}");
        }
    }
}

#[test]
fn rules_share_scalars_only_where_rule_overlaps_txt_says() {
    let edition = Edition::U18;
    let declared = parse();
    let mut arrangement_mask = 0u64;
    for &r in &declared.arrangement {
        arrangement_mask |= rule_bit(r);
    }
    let character_rules: Vec<RuleId> = RuleId::ALL
        .iter()
        .copied()
        .filter(|&r| rule_bit(r) & arrangement_mask == 0)
        .collect();
    let mut character_mask = 0u64;
    for &r in &character_rules {
        character_mask |= rule_bit(r);
        assert_ne!(
            rule_bit(r) & (STATELESS_RULES_MASK | STEP3_STATEFUL_MASK),
            0,
            "{r} has no trigger table, so the probe cannot choose its scalars"
        );
    }

    let request = InspectionRequest::new(edition)
        .unwrap()
        .detail(DetailRequest::NONE.occurrences(usize::MAX, 1 << 12));
    let options = Options::for_max_input(1 << 12);
    let mut found: BTreeMap<(RuleId, RuleId), Vec<u32>> = BTreeMap::new();
    for c in '\0'..=char::MAX {
        let facts = ScalarFacts::of(edition, c);
        let could = (stateless_hits(edition, c, facts, STATELESS_RULES_MASK)
            | stateful_trigger_mask(edition, c, facts, STEP3_STATEFUL_MASK))
            & character_mask;
        if could.count_ones() < 2 {
            continue;
        }
        let mut pairs_here: Vec<(RuleId, RuleId)> = Vec::new();
        for (text, at) in probes(c) {
            let InspectionOutcome::Complete(inspection) =
                inspect(text.as_str(), &request, &options).unwrap()
            else {
                panic!("inspection of {text:?} did not complete");
            };
            for &(start, end) in &at {
                let mut rules: Vec<RuleId> = inspection
                    .occurrences()
                    .items()
                    .iter()
                    .filter_map(|o| match o.feature() {
                        FeatureKind::Rule(r) if rule_bit(r) & character_mask != 0 => {
                            let span = o.location();
                            (span.start <= start && end <= span.end).then_some(r)
                        }
                        _ => None,
                    })
                    .collect();
                rules.sort();
                rules.dedup();
                for (i, &a) in rules.iter().enumerate() {
                    for &b in &rules[i + 1..] {
                        if !pairs_here.contains(&(a, b)) {
                            pairs_here.push((a, b));
                        }
                    }
                }
            }
        }
        for pair in pairs_here {
            found.entry(pair).or_default().push(u32::from(c));
        }
    }

    let mut report = String::new();
    for (&(a, b), scalars) in &found {
        let actual = ranges_of(scalars);
        if declared.pairs.get(&(a, b)) != Some(&actual) {
            let _ = write!(report, "\n{} {}", a.family(), b.family());
            write_ranges(&mut report, &actual);
            if declared.pairs.contains_key(&(a, b)) {
                report.push_str("    (declared with other scalars)");
            }
        }
    }
    for &(a, b) in declared.pairs.keys() {
        if !found.contains_key(&(a, b)) {
            let _ = write!(
                report,
                "\n{} {}    (declared, no longer found)",
                a.family(),
                b.family()
            );
        }
    }
    assert!(
        report.is_empty(),
        "rule overlaps differ from coverage/rule-overlaps.txt; give each a single owning rule \
         or declare it there with its reason:{report}"
    );
}
