//! Every example of the policy string specification, read from the page itself and checked
//! against the reader, so the page cannot drift from the code.
//!
//! - Each entry of the two error lists, pinned strings under "Negative examples" and short forms
//!   under "Short forms", must give the stated error kind over the stated byte range, and the
//!   range must select the bytes the entry quotes, or the whole input where it says so. A
//!   pinned entry whose explanation does not mention the checksum must carry the correct checksum
//!   of its body, so that the body error is the one that wins.
//! - Every pinned string the page shows elsewhere must read back to itself.
//! - The byte lengths the page gives for the presets spelled out must hold.
//!
//! An entry that does not have the expected shape, or repeats another entry's input, fails the test
//! rather than being skipped.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;

use std::collections::HashSet;
use std::ops::Range;

use text_policy::{Edition, Policy, PolicyBuilder, PolicyStringError, PresetId, Repertoire};

const PAGE: &str = include_str!("../spec/policy-string-1.md");

/// One entry of an error list.
struct Row {
    line: usize,
    input: String,
    kind: String,
    range: Range<usize>,
    /// The bytes the range selects, or `None` where the row says it is the whole input.
    selected: Option<String>,
    why: String,
}

/// The text of a cell that is exactly one code span.
fn code(cell: &str, line: usize) -> String {
    let inner = cell
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .unwrap_or_else(|| panic!("line {line}: expected one code span, found {cell:?}"));
    assert!(
        !inner.contains('`'),
        "line {line}: expected one code span, found {cell:?}"
    );
    inner.to_owned()
}

/// `[S,E)` followed by the selected bytes as a code span, or by `, the whole input`.
fn range_cell(cell: &str, line: usize) -> (Range<usize>, Option<String>) {
    let parsed = (|| {
        let (pair, rest) = cell.strip_prefix("`[")?.split_once(")`")?;
        let (start, end) = pair.split_once(',')?;
        let number = |digits: &str| -> Option<usize> {
            let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| digits.parse().ok()).flatten()
        };
        let range = number(start)?..number(end)?;
        let selected = if rest == ", the whole input" {
            None
        } else {
            Some(code(rest.strip_prefix(' ')?, line))
        };
        Some((range, selected))
    })();
    parsed.unwrap_or_else(|| {
        panic!("line {line}: expected `[S,E)` and the bytes it selects, found {cell:?}")
    })
}

/// The entries of the list under `heading`, up to the first line that is not an entry. Each is
/// ``- `INPUT`: `KIND` at `[S,E)` `BYTES`. WHY`` or ``- `INPUT`: `KIND` at `[S,E)`, the whole input.
/// WHY``.
fn table(heading: &str) -> Vec<Row> {
    let lines: Vec<&str> = PAGE.lines().collect();
    let at = lines
        .iter()
        .position(|line| *line == heading)
        .unwrap_or_else(|| panic!("no heading {heading:?}"));
    let start = (at..lines.len())
        .find(|&i| lines[i].starts_with("- `"))
        .unwrap_or_else(|| panic!("no list under {heading:?}"));
    let mut rows = Vec::new();
    for (i, text) in lines.iter().enumerate().skip(start) {
        if !text.starts_with("- `") {
            break;
        }
        let line = i + 1;
        macro_rules! shape {
            () => {
                || panic!("line {line}: not an example entry: {text:?}")
            };
        }
        let rest = text.strip_prefix("- ").unwrap_or_else(shape!());
        let (input, rest) = rest.split_once(": `").unwrap_or_else(shape!());
        let (kind, rest) = rest.split_once("` at ").unwrap_or_else(shape!());
        // The range cell ends at ", the whole input" or at the closing backtick of the bytes.
        let (pair, after) = rest.split_once(")`").unwrap_or_else(shape!());
        let (cell, why) = if let Some(why) = after.strip_prefix(", the whole input. ") {
            (format!("{pair})`, the whole input"), why)
        } else {
            let after = after.strip_prefix(" `").unwrap_or_else(shape!());
            let (bytes, why) = after.split_once("`. ").unwrap_or_else(shape!());
            (format!("{pair})` `{bytes}`"), why)
        };
        let (range, selected) = range_cell(&cell, line);
        let why = why.to_owned();
        assert!(!why.is_empty(), "line {line}: no reason");
        rows.push(Row {
            line,
            input: code(input, line),
            kind: kind.to_owned(),
            range,
            selected,
            why,
        });
    }
    assert!(!rows.is_empty(), "the list under {heading:?} is empty");
    let mut seen = HashSet::new();
    for row in &rows {
        assert!(
            seen.insert(row.input.clone()),
            "line {}: {:?} repeats an earlier row",
            row.line,
            row.input
        );
    }
    rows
}

/// The error kind's name, as the page and the vectors spell it.
fn kind_name(error: &PolicyStringError) -> String {
    let debug = format!("{:?}", error.kind());
    debug
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap()
        .to_owned()
}

/// Check one row's error against `read`, the reader of its table.
fn check(row: &Row, read: impl Fn(&str) -> Result<Policy, PolicyStringError>) {
    let Err(error) = read(&row.input) else {
        panic!(
            "line {}: {:?} was accepted, but the page gives {}",
            row.line, row.input, row.kind
        );
    };
    assert_eq!(
        kind_name(&error),
        row.kind,
        "line {}: {:?}",
        row.line,
        row.input
    );
    assert_eq!(
        error.span(),
        row.range,
        "line {}: {:?}",
        row.line,
        row.input
    );
    let bytes = row.input.get(row.range.clone()).unwrap_or_else(|| {
        panic!(
            "line {}: {:?} has no bytes {:?}",
            row.line, row.input, row.range
        )
    });
    match &row.selected {
        Some(quoted) => assert_eq!(
            bytes, quoted,
            "line {}: the bytes the range selects",
            row.line
        ),
        None => assert_eq!(
            row.range,
            0..row.input.len(),
            "line {}: the whole input",
            row.line
        ),
    }
}

#[test]
fn every_negative_pinned_example_gives_its_error_and_range() {
    let rows = table("### Negative examples");
    for row in &rows {
        check(row, |input| Policy::parse(input));
        // The checksum is correct unless the reason says otherwise, so the body error shows.
        if row.why.contains("checksum") {
            continue;
        }
        let (body, checksum) = row.input.rsplit_once(':').unwrap();
        assert_eq!(
            checksum,
            &sha256::sha256_hex(body.as_bytes())[..16],
            "line {}: {:?} should carry its body's checksum",
            row.line,
            row.input
        );
    }
    assert_eq!(rows.len(), 38);
}

#[test]
fn every_negative_short_form_example_gives_its_error_and_range() {
    let rows = table("## Short forms");
    for row in &rows {
        check(row, |input| {
            Policy::parse_or_expand(input, Edition::U18_0_2026)
        });
    }
    assert_eq!(rows.len(), 8);
}

/// Pinned strings outside the error lists: in code spans and fenced blocks, a `tp1:` string
/// that ends in a checksum.
fn shown_pinned_strings() -> Vec<String> {
    let mut found = Vec::new();
    let mut fenced = false;
    for line in PAGE.lines() {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if line.contains("` at `[") {
            continue;
        }
        let candidates: Vec<&str> = if fenced {
            vec![line.trim()]
        } else {
            line.split('`').skip(1).step_by(2).collect()
        };
        for candidate in candidates {
            let ends_in_checksum = candidate.rsplit_once(':').is_some_and(|(_, check)| {
                check.len() == 16
                    && check
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            });
            if candidate.starts_with("tp1:") && ends_in_checksum {
                found.push(candidate.to_owned());
            }
        }
    }
    found
}

#[test]
fn every_pinned_string_the_page_shows_reads_back_to_itself() {
    let shown = shown_pinned_strings();
    assert!(shown.len() >= 2, "found only {shown:?}");
    for pinned in &shown {
        let policy = Policy::parse(pinned).unwrap_or_else(|error| panic!("{pinned:?}: {error}"));
        assert_eq!(policy.as_str(), pinned);
    }
}

#[test]
fn the_presets_spelled_out_have_the_lengths_the_page_gives() {
    let sentence = PAGE
        .lines()
        .find(|line| line.starts_with("Spelled out, "))
        .unwrap_or_else(|| panic!("no sentence giving the presets' lengths"));
    let numbers: Vec<usize> = sentence
        .split(|c: char| !c.is_ascii_digit())
        .filter(|digits| !digits.is_empty())
        .map(|digits| digits.parse().unwrap())
        .collect();
    // "Spelled out, `prose@1` with `any` is N bytes, `label@1` with `any` is M, and `source@1` with `any` is K."
    let [_, prose, _, label, _, source] = numbers[..] else {
        panic!("expected three lengths in {sentence:?}");
    };
    let spelled = |preset| {
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap()
            .as_str()
            .len()
    };
    assert_eq!(spelled(PresetId::PROSE_V1), prose);
    assert_eq!(spelled(PresetId::LABEL_V1), label);
    assert_eq!(spelled(PresetId::SOURCE_V1), source);
}
