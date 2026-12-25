//! The Location column of the policy catalogue, read from the page itself and checked against
//! the engine, so the page cannot drift from what a violation or a repair covers.
//!
//! Each row of the generated rule table gives one example input and the UTF-8 range of its match.
//! With only that rule rejected, under an unrestricted repertoire (the repertoire's own row under
//! `latin-text@1`), the input must be refused with exactly that one violation, located exactly there.
//! A rule with a repair must, repaired alone, pass the input with one record of that rule that
//! replaces the same range of the decoded input and comes from the same range of the original.
//!
//! A row that does not have the expected shape, or a rule without a row, fails the test.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::collections::HashSet;
use std::ops::Range;

use text_policy::{
    Action, Admission, Attribution, Edition, Location, Options, PackId, PolicyBuilder, Reason,
    Repertoire, RuleId,
};

const PAGE: &str = include_str!("../docs/policies.md");

/// One row: the rule (`None` for the repertoire), the example input, its range, and whether the
/// rule repairs.
struct Row {
    line: usize,
    rule: Option<RuleId>,
    input: String,
    range: Range<usize>,
    repairs: bool,
}

/// The text a Rust string literal body spells: `\u{XXXX}`, `\n`, `\r`, `\t`, `\"` and `\\`.
fn unescape(shown: &str, line: usize) -> String {
    let mut out = String::new();
    let mut chars = shown.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(c @ ('"' | '\\')) => out.push(c),
            Some('u') => {
                let rest = chars.as_str();
                let hex = rest
                    .strip_prefix('{')
                    .and_then(|rest| rest.split_once('}'))
                    .map(|(hex, _)| hex)
                    .unwrap_or_else(|| panic!("line {line}: bad \\u escape in {shown:?}"));
                let scalar = u32::from_str_radix(hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or_else(|| panic!("line {line}: bad scalar {hex:?}"));
                out.push(scalar);
                chars = rest[hex.len() + 2..].chars();
            }
            other => panic!("line {line}: unknown escape {other:?} in {shown:?}"),
        }
    }
    out
}

/// `... For example, `"INPUT"` at `[S,E)`.`: the input and its range.
fn example(cell: &str, line: usize) -> (String, Range<usize>) {
    let parsed = (|| {
        let (_, rest) = cell.rsplit_once(" For example, `\"")?;
        let (input, rest) = rest.split_once("\"` at `[")?;
        let (pair, rest) = rest.split_once(")`")?;
        if rest != "." {
            return None;
        }
        let (start, end) = pair.split_once(',')?;
        Some((input, start.parse().ok()?..end.parse().ok()?))
    })();
    let (input, range) = parsed.unwrap_or_else(|| {
        panic!("line {line}: expected a location ending in For example, `\"INPUT\"` at `[S,E)`.")
    });
    (unescape(input, line), range)
}

type Open = (usize, Option<RuleId>, Option<(String, Range<usize>)>, bool);

fn finish(open: &mut Option<Open>, rows: &mut Vec<Row>) {
    if let Some((line, rule, location, repairs)) = open.take() {
        let (input, range) =
            location.unwrap_or_else(|| panic!("line {line}: the entry has no Location"));
        rows.push(Row {
            line,
            rule,
            input,
            range,
            repairs,
        });
    }
}

fn rows() -> Vec<Row> {
    let lines: Vec<&str> = PAGE.lines().collect();
    let begin = lines
        .iter()
        .position(|line| *line == "<!-- BEGIN TABLE: first-principles-rules -->")
        .unwrap();
    let mut rows: Vec<Row> = Vec::new();
    // The entry being read: its line, rule, Location example and whether it has a Repair bullet.
    let mut open: Option<Open> = None;
    for (i, text) in lines.iter().enumerate().skip(begin + 1) {
        let line = i + 1;
        if *text == "<!-- END TABLE: first-principles-rules -->" {
            break;
        }
        if let Some(rest) = text.strip_prefix("- **`") {
            finish(&mut open, &mut rows);
            let (id, _) = rest
                .split_once("`**")
                .unwrap_or_else(|| panic!("line {line}: expected the rule ID as code: {text:?}"));
            let rule = (id != "repertoire@1").then(|| {
                RuleId::from_id(id).unwrap_or_else(|| panic!("line {line}: no rule {id}"))
            });
            open = Some((line, rule, None, false));
        } else if let Some(rest) = text.strip_prefix("  - **Location.** ") {
            let entry = open
                .as_mut()
                .unwrap_or_else(|| panic!("line {line}: Location outside an entry"));
            entry.2 = Some(example(rest, line));
        } else if text.starts_with("  - **Repair.**") {
            let entry = open
                .as_mut()
                .unwrap_or_else(|| panic!("line {line}: Repair outside an entry"));
            entry.3 = true;
        } else if !text.starts_with("  - **Data.**") && !text.is_empty() {
            panic!("line {line}: not a rule entry: {text:?}");
        }
    }
    finish(&mut open, &mut rows);
    rows
}

fn verify_row(row: &Row) -> Result<(), String> {
    let at = |what: &str| format!("line {} ({what})", row.line);
    let caps = Options::for_max_input(1024);
    let builder = PolicyBuilder::new(Edition::U18_0_2026);
    let rejected = match row.rule {
        Some(rule) => builder
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Reject),
        None => builder.repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into())),
    }
    .build()
    .map_err(|error| format!("{}: {error}", at("rejected")))?;
    let Admission::Refuse(refused) = rejected
        .admit(row.input.as_str(), &caps)
        .map_err(|error| format!("{}: {error}", at("rejected")))?
    else {
        return Err(format!("{}: {:?} passed", at("rejected"), row.input));
    };
    let violations = refused.violations();
    if violations.len() != 1 {
        return Err(format!("{}: {violations:?}", at("rejected")));
    }
    let violation = &violations[0];
    match (row.rule, violation.reason()) {
        (Some(rule), Reason::Rule { id, .. }) if *id == rule => {}
        (None, Reason::OutsideRepertoire { .. }) => {}
        (_, reason) => return Err(format!("{}: {reason:?}", at("rejected"))),
    }
    let expected_location = Location::Exact(row.range.clone());
    if violation.location() != expected_location {
        return Err(format!(
            "{}: location {:?}, expected {expected_location:?}",
            at("rejected"),
            violation.location()
        ));
    }
    let can_repair = row.rule.is_some_and(|rule| rule.repair_impact().is_some());
    if row.repairs != can_repair {
        return Err(format!(
            "{}: the Repair bullet is {}, expected {can_repair}",
            at("repaired"),
            row.repairs
        ));
    }
    let Some(rule) = row.rule.filter(|_| row.repairs) else {
        return Ok(());
    };
    let repaired = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(rule, Action::Repair)
        .build()
        .map_err(|error| format!("{}: {error}", at("repaired")))?;
    let Admission::Pass(accepted) = repaired
        .admit(row.input.as_str(), &caps)
        .map_err(|error| format!("{}: {error}", at("repaired")))?
    else {
        return Err(format!("{}: {:?} was refused", at("repaired"), row.input));
    };
    let records: Vec<_> = accepted.repairs().iter().collect();
    if records.len() != 1 {
        return Err(format!("{}: {records:?}", at("repaired")));
    }
    if records[0].rule() != rule {
        return Err(format!(
            "{}: repaired by {:?}, expected {rule:?}",
            at("repaired"),
            records[0].rule()
        ));
    }
    if records[0].before() != row.range {
        return Err(format!(
            "{}: before {:?}, expected {:?}",
            at("repaired"),
            records[0].before(),
            row.range
        ));
    }
    let expected_source = Attribution::Exact(row.range.clone());
    if records[0].source() != expected_source {
        return Err(format!(
            "{}: source {:?}, expected {expected_source:?}",
            at("repaired"),
            records[0].source()
        ));
    }
    Ok(())
}

#[test]
fn every_rule_has_a_location_whose_example_the_engine_reproduces() {
    let rows = rows();
    let named: HashSet<Option<RuleId>> = rows.iter().map(|row| row.rule).collect();
    assert_eq!(named.len(), rows.len(), "a rule has two rows");
    for &rule in RuleId::ALL {
        assert!(named.contains(&Some(rule)), "no row for {rule}");
    }
    assert!(named.contains(&None), "no row for the repertoire");

    for row in &rows {
        if let Err(error) = verify_row(row) {
            panic!("{error}");
        }
    }
}

#[test]
fn verify_row_rejects_wrong_span() {
    let rows = rows();
    let first = &rows[0];
    let bad = Row {
        line: first.line,
        rule: first.rule,
        input: first.input.clone(),
        range: (first.range.start + 1)..(first.range.end + 1),
        repairs: first.repairs,
    };
    let err = verify_row(&bad).unwrap_err();
    assert!(err.contains("location"), "unexpected error: {err}");
}

/// The two edges of `excessive-marks@1` the Location column names: the run starts at the scalar
/// holding its first mark, a precomposed letter included, and six marks are not a match.
#[test]
fn an_excessive_mark_run_starts_at_the_scalar_holding_its_first_mark() {
    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::EXCESSIVE_MARKS_V1, Action::Reject)
        .build()
        .unwrap();
    let caps = Options::for_max_input(1024);
    let marks = "\u{0301}".repeat(6);
    let precomposed = format!("x\u{00E9}{marks}y");
    let Admission::Refuse(refused) = policy.admit(precomposed.as_str(), &caps).unwrap() else {
        panic!("seven marks in NFD passed");
    };
    assert_eq!(refused.violations().len(), 1);
    assert_eq!(refused.violations()[0].location(), Location::Exact(1..15));
    assert!(matches!(
        policy.admit(format!("xe{marks}y").as_str(), &caps).unwrap(),
        Admission::Pass(_)
    ));
}
