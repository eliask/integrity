//! The S3 engine against the S3 baseline (`s3_record`): the same probes and policies, admitted
//! with every violation kept.
//!
//! - The decision listing is written in the baseline's format, to compare with `cmp`.
//! - Each refusal is checked against the baseline line for the same probe and policy: the stage
//!   is the one that decided, the deciding refusal is among the violations, the rule and
//!   repertoire matches are exactly the findings at that stage, the limits are every bound the
//!   measured lengths violate, and the diagnostic is the old refused candidate. Structural
//!   conflicts the old engine stopped before are written out for review.
//! - The production refusal is checked against an independent sort of every violation: the
//!   first 64, the total, the truncation mark and the counts per subject.
//!
//! ```sh
//! TEXT_POLICY_S3_RECORD_DIR=target/step6/baseline TEXT_POLICY_S3_COMPARE_DIR=target/step6/new \
//!   cargo test --release -p text-policy --lib s3_compare -- --ignored --nocapture
//! ```
#![allow(
    clippy::cast_possible_truncation,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    clippy::unwrap_used
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::admission::admit_unbounded;
use crate::s3_record::{
    Group, Probe, Writer, debug, escape, explicit_policies, for_each_probe, location, policies,
    record_dir, texts,
};
use crate::{
    Admission, CheckPoint, Direction, Location, Options, Policy, Reason, RepairConflictCause,
    Subject, Unit, Violation, WITNESSES,
};

const OPTIONS: Options = Options::for_max_input(1 << 16).with_diagnostic(true);

fn compare_dir() -> PathBuf {
    std::env::var_os("TEXT_POLICY_S3_COMPARE_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/step6/new"),
        PathBuf::from,
    )
}

fn location_token(out: &mut String, location: &Location) {
    match location {
        Location::Exact(span) => {
            let _ = write!(out, "E[{},{})", span.start(), span.end());
        }
        Location::Covering(span) => {
            let _ = write!(out, "C[{},{})", span.start(), span.end());
        }
        Location::Disjoint(set) => {
            out.push('D');
            for span in set.spans() {
                let _ = write!(out, "[{},{})", span.start(), span.end());
            }
        }
        Location::WholeField => out.push('W'),
    }
}

fn token(violation: &Violation) -> String {
    let mut out = String::new();
    match *violation.reason() {
        Reason::Rule { id, kind } => {
            let _ = write!(out, "M:{id}:");
            debug(&mut out, &kind);
        }
        Reason::OutsideRepertoire { kind } => {
            out.push_str("M:repertoire:");
            debug(&mut out, &kind);
        }
        Reason::RepairConflict {
            id,
            cause: RepairConflictCause::StillMatches,
        } => {
            let _ = write!(out, "S:{id}");
        }
        Reason::RepairConflict { id, cause } => {
            let cause = match cause {
                RepairConflictCause::ChangesGraphemeSegmentation => "changes-grapheme-segmentation",
                _ => "splits-grapheme",
            };
            let _ = write!(out, "X:{id}:{cause}");
        }
        Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        } => {
            let _ = write!(out, "L:{}:{}:{bound}:{actual}", unit.id(), direction.id());
            return out;
        }
        Reason::InvalidEncoding(kind) => {
            let _ = write!(out, "E:{kind:?}");
        }
    }
    out.push('@');
    location_token(&mut out, violation.location());
    out
}

fn stage_token(at: CheckPoint) -> String {
    match at {
        CheckPoint::Repair(rule) => format!("repair:{rule}"),
        other => other.id().to_owned(),
    }
}

/// The catalogue position of each rule, read from `catalogue.toml`, with the repertoire before
/// `mixed-script-words@1`: the sort the refusal promises, computed apart from the engine's.
fn catalogue_positions() -> BTreeMap<String, usize> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalogue = std::fs::read_to_string(root.join("catalogue.toml")).unwrap();
    let mut positions = BTreeMap::new();
    let mut lines = catalogue.lines();
    while let Some(line) = lines.next() {
        if line == "[[rules]]" {
            let id = lines
                .next()
                .unwrap()
                .strip_prefix("id = \"")
                .unwrap()
                .strip_suffix('"')
                .unwrap();
            if id == "mixed-script-words@1" {
                positions.insert("repertoire".to_owned(), positions.len() + 1);
            }
            positions.insert(id.to_owned(), positions.len() + 1);
        }
    }
    assert_eq!(positions.len(), 25);
    positions
}

/// The independent sort key of a violation.
fn sort_key(
    violation: &Violation,
    found: usize,
    positions: &BTreeMap<String, usize>,
) -> (u8, u64, u64, usize, usize) {
    let (start, end) = match violation.location() {
        Location::Exact(span) | Location::Covering(span) => (span.start(), span.end()),
        Location::Disjoint(set) => (
            set.spans().first().unwrap().start(),
            set.spans().last().unwrap().end(),
        ),
        Location::WholeField => {
            let Reason::Limit {
                unit, direction, ..
            } = *violation.reason()
            else {
                panic!("whole field without a limit");
            };
            let d = match direction {
                Direction::Max => 0,
                _ => 1,
            };
            return (1, d, unit as u64, 0, found);
        }
    };
    let position = match violation.reason().subject() {
        Subject::Encoding => 0,
        Subject::Rule(rule) => positions[rule.as_str()],
        Subject::Repertoire => positions["repertoire"],
        _ => panic!("located limit"),
    };
    (0, start, end, position, found)
}

#[derive(Default)]
struct Stats {
    refusals: u64,
    single: u64,
    first_is_deciding: u64,
    more_members: u64,
    truncated: u64,
    extra_conflicts: u64,
    limit_sets: u64,
    by_stage: BTreeMap<String, u64>,
    reorders: BTreeMap<String, u64>,
    max_violations: u64,
}

/// Split `text` on `sep` outside `{}`/`()`/`[]`, which `Debug` kinds contain.
fn tokens(field: &str) -> Vec<String> {
    if field.is_empty() {
        return Vec::new();
    }
    field.split(' ').map(str::to_owned).collect()
}

fn multiset(items: impl IntoIterator<Item = String>) -> BTreeMap<String, usize> {
    let mut set = BTreeMap::new();
    for item in items {
        *set.entry(item).or_insert(0) += 1;
    }
    set
}

/// The limits the measured lengths `UNIT:MIN:MAX:ACTUAL` violate.
fn violated_limits(field: &str) -> Vec<String> {
    let mut violated = Vec::new();
    for limit in tokens(field) {
        let parts: Vec<&str> = limit.split(':').collect();
        let [unit, min, max, actual] = parts[..] else {
            panic!("{limit}");
        };
        let Ok(actual) = actual.parse::<u64>() else {
            continue;
        };
        if let Ok(max) = max.parse::<u64>()
            && actual > max
        {
            violated.push(format!("L:{unit}:max:{max}:{actual}"));
        }
        if let Ok(min) = min.parse::<u64>()
            && actual < min
        {
            violated.push(format!("L:{unit}:min:{min}:{actual}"));
        }
    }
    violated
}

#[allow(clippy::too_many_arguments)]
fn compare_refusal(
    probe: &Probe,
    name: &str,
    policy: &Policy,
    refused: &crate::admission::Refused,
    all: &[Violation],
    baseline: &str,
    positions: &BTreeMap<String, usize>,
    stats: &mut Stats,
    review: &mut Writer,
) {
    let fields: Vec<&str> = baseline.split('\t').collect();
    let [
        probe_text,
        policy_name,
        stage,
        deciding,
        findings,
        limits,
        candidate,
    ] = fields[..]
    else {
        panic!("baseline line {baseline}");
    };
    let mut probe_line = String::new();
    probe.write(&mut probe_line);
    assert_eq!(
        (probe_text, policy_name),
        (probe_line.as_str(), name),
        "baseline out of step"
    );
    let context = || format!("{probe_line} | {name}");
    assert!(!all.is_empty(), "{}: no violations", context());

    // The stage that decided.
    assert_eq!(stage_token(refused.at()), stage, "{}", context());
    *stats.by_stage.entry(stage.to_owned()).or_insert(0) += 1;

    // The deciding refusal is among the violations.
    let new_tokens: Vec<String> = all.iter().map(token).collect();
    assert!(
        new_tokens.iter().any(|t| t == deciding),
        "{}: deciding {deciding} not among {new_tokens:?}",
        context()
    );

    // Matches are exactly the findings at that stage.
    let matches = |tokens: &[String]| {
        multiset(
            tokens
                .iter()
                .filter(|t| t.starts_with("M:") || t.starts_with("S:"))
                .cloned(),
        )
    };
    let old_findings = tokens(findings);
    assert_eq!(
        matches(&new_tokens),
        matches(&old_findings),
        "{}: matches differ from the findings",
        context()
    );

    // Limits: every violated bound at the output, none elsewhere.
    let new_limits = multiset(new_tokens.iter().filter(|t| t.starts_with("L:")).cloned());
    let expected = if refused.at() == CheckPoint::Output {
        multiset(violated_limits(limits))
    } else {
        BTreeMap::new()
    };
    assert_eq!(new_limits, expected, "{}: limits", context());
    if new_limits.values().sum::<usize>() > 1 {
        stats.limit_sets += 1;
    }

    // Encoding: the one first malformed sequence.
    let encodings: Vec<&String> = new_tokens.iter().filter(|t| t.starts_with("E:")).collect();
    if refused.at() == CheckPoint::Ingress {
        assert_eq!(encodings, [deciding], "{}", context());
    } else {
        assert!(encodings.is_empty(), "{}", context());
    }

    // Conflicts beyond the one the old engine stopped at go to review.
    let conflicts: Vec<&String> = new_tokens.iter().filter(|t| t.starts_with("X:")).collect();
    if conflicts.len() > 1 || (conflicts.len() == 1 && conflicts[0] != deciding) {
        stats.extra_conflicts += 1;
        review.line(&format!(
            "conflicts\t{probe_line}\t{name}\told {deciding}\tnew {}",
            conflicts
                .iter()
                .map(|t| t.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }

    // The diagnostic is the old refused candidate.
    let mut diagnostic = String::new();
    match refused.diagnostic() {
        Some(d) => {
            assert_eq!(d.at(), refused.at(), "{}", context());
            escape(&mut diagnostic, d.text());
        }
        None => diagnostic.push('-'),
    }
    assert_eq!(diagnostic, candidate, "{}: diagnostic", context());

    // The production refusal against an independent sort of every violation.
    let mut sorted: Vec<(usize, &Violation)> = all.iter().enumerate().collect();
    sorted.sort_by_key(|&(found, v)| sort_key(v, found, positions));
    let expected: Vec<&Violation> = sorted.iter().take(WITNESSES).map(|&(_, v)| v).collect();
    let production = policy.admit(probe.input(), &OPTIONS).unwrap();
    let Admission::Refuse(production) = production else {
        panic!("{}: production passes", context());
    };
    let kept: Vec<&Violation> = production.violations().iter().collect();
    assert_eq!(kept, expected, "{}: witnesses", context());
    assert_eq!(production.total(), all.len() as u64, "{}", context());
    assert_eq!(
        production.is_truncated(),
        all.len() > WITNESSES,
        "{}",
        context()
    );
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    for violation in all {
        *counts
            .entry(format!("{:?}", violation.reason().subject()))
            .or_insert(0) += 1;
    }
    let production_counts: BTreeMap<String, u64> = production
        .counts()
        .map(|(subject, count)| (format!("{subject:?}"), count))
        .collect();
    assert_eq!(production_counts, counts, "{}: counts", context());
    for (subject, count) in production.counts() {
        assert_eq!(production.count(subject), count);
    }
    assert_eq!(production.diagnostic(), refused.diagnostic());
    assert_eq!(production.at(), refused.at());
    assert_eq!(production.ingress(), refused.ingress());

    stats.refusals += 1;
    stats.max_violations = stats.max_violations.max(all.len() as u64);
    if all.len() == 1 {
        stats.single += 1;
    } else {
        stats.more_members += 1;
    }
    if production.is_truncated() {
        stats.truncated += 1;
    }
    let first = token(&production.violations()[0]);
    if first == deciding {
        stats.first_is_deciding += 1;
    } else {
        let kind = |t: &str| t.split(['@', ':']).take(2).collect::<Vec<_>>().join(":");
        let key = format!("{} before {}", kind(&first), kind(deciding));
        let entry = stats.reorders.entry(key).or_insert(0);
        if *entry < 3 {
            review.line(&format!(
                "reorder\t{probe_line}\t{name}\told {deciding}\tnew {}",
                production
                    .violations()
                    .iter()
                    .map(token)
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
        *entry += 1;
    }
}

fn decision_line(
    policies: &[(String, Policy)],
    probe: &Probe,
    decisions: &mut String,
    baseline: &mut impl Iterator<Item = String>,
    positions: &BTreeMap<String, usize>,
    stats: &mut Stats,
    review: &mut Writer,
) {
    for (name, policy) in policies {
        let (admission, all) = admit_unbounded(policy, probe.input(), &OPTIONS).unwrap();
        match &admission {
            Admission::Pass(accepted) => {
                let unchanged = accepted.repairs().is_empty()
                    && matches!(probe, Probe::Text(text) if text == accepted.as_str());
                if unchanged && accepted.ingress().consumed_signature().is_none() {
                    continue;
                }
                let _ = write!(decisions, " | {name} pass ");
                escape(decisions, accepted.as_str());
                for record in accepted.repairs().records() {
                    let range = record.pass_input_range();
                    let _ = write!(
                        decisions,
                        " {} {}..{}>",
                        record.rule(),
                        range.start,
                        range.end
                    );
                    escape(decisions, record.replacement());
                    decisions.push(' ');
                    location(decisions, record.attribution());
                    match record.final_span() {
                        Some(span) => {
                            let _ = write!(decisions, " [{},{})", span.start(), span.end());
                        }
                        None => decisions.push_str(" -"),
                    }
                }
                if let Some(sig) = accepted.ingress().consumed_signature() {
                    let _ = write!(decisions, " sig=[{},{})", sig.start(), sig.end());
                }
            }
            Admission::Refuse(refused) => {
                let _ = write!(decisions, " | {name} refuse");
                if let Some(sig) = refused.ingress().consumed_signature() {
                    let _ = write!(decisions, " sig=[{},{})", sig.start(), sig.end());
                }
                let line = baseline.next().expect("baseline has fewer refusals");
                compare_refusal(
                    probe, name, policy, refused, &all, &line, positions, stats, review,
                );
            }
        }
    }
}

#[test]
#[ignore = "takes minutes in release; run with --ignored after s3_record on the baseline"]
fn s3_compare() {
    let baseline_dir = record_dir();
    let dir = compare_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let texts = texts();
    let policies = policies();
    let explicit = explicit_policies();
    let positions = catalogue_positions();
    let only = std::env::var("TEXT_POLICY_S3_GROUPS").ok();
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for group in Group::ALL {
            if only
                .as_deref()
                .is_some_and(|only| !only.split(',').any(|name| name == group.name()))
            {
                continue;
            }
            let (texts, dir, baseline_dir, positions) = (&texts, &dir, &baseline_dir, &positions);
            let policies = if group == Group::Explicit {
                &explicit
            } else {
                &policies
            };
            handles.push(scope.spawn(move || {
                let started = std::time::Instant::now();
                let mut decisions = Writer::new(dir, &format!("decisions.{}.txt", group.name()));
                let mut review = Writer::new(dir, &format!("review.{}.txt", group.name()));
                let refusals = std::fs::File::open(
                    baseline_dir.join(format!("refusals.{}.txt", group.name())),
                )
                .unwrap();
                let mut baseline = BufReader::new(refusals).lines().map(Result::unwrap);
                let mut stats = Stats::default();
                let mut line = String::new();
                for_each_probe(group, texts, &mut |probe| {
                    line.clear();
                    probe.write(&mut line);
                    let empty = line.len();
                    decision_line(
                        policies,
                        probe,
                        &mut line,
                        &mut baseline,
                        positions,
                        &mut stats,
                        &mut review,
                    );
                    if line.len() > empty {
                        decisions.line(&line);
                    }
                });
                assert!(baseline.next().is_none(), "baseline has more refusals");
                std::io::Write::flush(&mut decisions.out).unwrap();
                std::io::Write::flush(&mut review.out).unwrap();
                eprintln!(
                    "{}: {} decision lines in {:.1?}; {} refusals: {} by stage {:?}; \
                     {} with one violation, {} with more (most {}), {} truncated; first \
                     violation is the old deciding refusal in {}; {} with extra conflicts; {} \
                     with several limits; reorders {:?}",
                    group.name(),
                    decisions.lines,
                    started.elapsed(),
                    stats.refusals,
                    stats.refusals,
                    stats.by_stage,
                    stats.single,
                    stats.more_members,
                    stats.max_violations,
                    stats.truncated,
                    stats.first_is_deciding,
                    stats.extra_conflicts,
                    stats.limit_sets,
                    stats.reorders,
                );
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
    });
}

#[test]
fn units_and_directions_are_distinct_subjects() {
    let mut seen = std::collections::BTreeSet::new();
    for unit in Unit::ALL {
        for direction in [Direction::Max, Direction::Min] {
            assert!(seen.insert(format!("{:?}", Subject::Limit { unit, direction })));
        }
    }
}
