//! The reference tables: what `prose@1`, `label@1` and `source@1` do with each hand-reviewed case,
//! executed here and shown on three pages.
//!
//! Two fixtures hold the cases and their expected outcomes, written by hand from the reviewed
//! decisions: `fixtures/invisibles/audit-cases.txt`, the invisible characters writing systems use
//! and their near misses, and `fixtures/preset-matrix.txt`, the text that has led to inconsistent
//! descriptions of the presets. This test runs every case, fails on any outcome that differs from
//! the reviewed one, and only then renders the tables of `docs/legitimate-invisibles.md`,
//! `docs/policies.md` and the repository's `docs/hidden-text-techniques.md` from what it ran. Each
//! page must show exactly those tables, between `<!-- BEGIN GENERATED: NAME -->` and
//! `<!-- END GENERATED: NAME -->`. With `TEXT_POLICY_WRITE_TABLES` set, a run whose outcomes all
//! match rewrites those blocks; nothing ever writes the fixtures.
#![cfg(all(
    feature = "edition-u18",
    feature = "anatomy",
    feature = "scalar-names",
    feature = "emoji-data"
))]
#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;

use text_policy::inspection::review::{Medium, ReviewOutcome, ReviewRequest, review};
use text_policy::inspection::{
    DetailRequest, FeatureKind, InspectionOutcome, InspectionRequest, InvisibleExemption, inspect,
};
use text_policy::{
    Action, Admission, Edition, Input, Options, Policy, PolicyBuilder, PresetId, Reason,
    Repertoire, RuleId,
};

const CASES: &str = include_str!("fixtures/invisibles/audit-cases.txt");
const MATRIX: &str = include_str!("fixtures/preset-matrix.txt");
const INCIDENCE: &str = include_str!("fixtures/invisibles/incidence.tsv");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
const EDITION: Edition = Edition::U18_0_2026;
const OPTIONS: Options = Options::for_max_input(4096);
const PRESETS: [PresetId; 3] = [PresetId::PROSE_V1, PresetId::LABEL_V1, PresetId::SOURCE_V1];
const KINDS: [&str; 5] = ["documented", "practice", "observed", "restricted", "not"];
const FLORES_SENTENCES: u64 = 409_836;

/// A group of the fixture, the FLORES-200 script codes of its varieties, and how a count names them.
type WritingSystem = (&'static str, &'static [&'static str], &'static str);

/// The page's sections in the owner's priority order, each with its writing systems: the
/// fixture's groups, with the FLORES-200 script codes of each and how a count names them.
const SECTIONS: &[(&str, &[WritingSystem])] = &[
    (
        "Western and CJK",
        &[
            ("Western", &["Latn"], "Latin-script"),
            (
                "CJK",
                &["Jpan", "Hang", "Hans", "Hant"],
                "Chinese, Japanese and Korean",
            ),
        ],
    ),
    (
        "Persian, Arabic and Hebrew",
        &[
            ("Persian", &["Arab"], "Arabic-script"),
            ("Arabic", &["Arab"], "Arabic-script"),
            ("Hebrew", &["Hebr"], "Hebrew"),
        ],
    ),
    (
        "Indic and Southeast Asian",
        &[
            ("Devanagari", &["Deva"], "Devanagari"),
            ("Bengali", &["Beng"], "Bengali"),
            ("Gurmukhi", &["Guru"], "Gurmukhi"),
            ("Gujarati", &["Gujr"], "Gujarati"),
            ("Oriya", &["Orya"], "Oriya"),
            ("Tamil", &["Taml"], "Tamil"),
            ("Telugu", &["Telu"], "Telugu"),
            ("Kannada", &["Knda"], "Kannada"),
            ("Malayalam", &["Mlym"], "Malayalam"),
            ("Sinhala", &["Sinh"], "Sinhala"),
            ("Thai", &["Thai"], "Thai"),
            ("Lao", &["Laoo"], "Lao"),
            ("Khmer", &["Khmr"], "Khmer"),
            ("Myanmar", &["Mymr"], "Myanmar"),
        ],
    ),
    (
        "Other writing systems and emoji",
        &[
            ("Mongolian", &["Mong"], "Mongolian-script"),
            ("Syriac", &["Syrc"], "Syriac"),
            ("Tifinagh", &["Tfng"], "Tifinagh"),
            ("Ol Chiki", &["Olck"], "Ol Chiki"),
            ("Emoji", &[], ""),
        ],
    ),
];

/// What each exemption of `invisibles@1` keeps, in the words of the policy guide.
fn exemption_context(exemption: InvisibleExemption) -> &'static str {
    match exemption {
        InvisibleExemption::ViramaJoiner => {
            "a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama"
        }
        InvisibleExemption::JoiningZwnj => {
            "a ZWNJ between two letters of one cursive script, or after an Arabic-script digit before a letter"
        }
        InvisibleExemption::WordBreakZwsp => {
            "the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana"
        }
        InvisibleExemption::RegisteredVariation => {
            "a variation selector directly after its registered base"
        }
        InvisibleExemption::EmojiSequence => {
            "a listed emoji spelling or flag, or one U+FE0E or U+FE0F after an emoji"
        }
        InvisibleExemption::JoiningFormZwj => {
            "a ZWJ after a dual-joining letter at a word end, or before a right-joining Arabic letter at a word start"
        }
        InvisibleExemption::JamoSeparator => "a ZWSP or WJ between two Hangul compatibility jamo",
        InvisibleExemption::ReorderingCgj => {
            "a CGJ between two combining marks whose combining classes descend"
        }
        InvisibleExemption::MetegJoiner => "a ZWJ or ZWNJ between a Hebrew point and a meteg",
        InvisibleExemption::IndicLigatureControl => {
            "a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature"
        }
        InvisibleExemption::VowelSeparator => {
            "an MVS between a Hudum letter, optionally with a free variation selector, and a word-final a or e"
        }
        InvisibleExemption::ArabicLigatureControl => {
            "a ZWJ between an Arabic letter that joins on both sides and one that joins on its right, or ZWJ ZWNJ (ZWJ) between two Arabic letters"
        }
        other => panic!("no description for the exemption {}", other.id()),
    }
}

/// Rules that decide an invisible character by a rule of its own, with what each matches, in the
/// words of the policy guide.
const OWN_RULES: [(&str, &str); 4] = [
    (
        "word-joiners@1",
        "a WJ between two visible characters, or both WJs bracketing a thin space",
    ),
    ("soft-hyphens@1", "every soft hyphen"),
    ("direction-marks@1", "every direction mark"),
    ("space-variants@1", "every no-break or width space"),
];

struct Case<'a> {
    id: &'a str,
    kind: &'a str,
    pair: &'a str,
    group: &'a str,
    use_: &'a str,
    source: &'a str,
    scalars: Vec<char>,
    expected: [&'a str; 3],
    later: &'a str,
}

struct Row<'a> {
    id: &'a str,
    pages: &'a str,
    text: &'a str,
    scalars: Vec<char>,
    expected: [&'a str; 3],
    change: &'a str,
}

/// What running one input gave.
struct Run {
    outcomes: [String; 3],
    review: String,
    exemptions: Vec<InvisibleExemption>,
    own_rules: Vec<&'static str>,
}

fn scalars(code_points: &str, id: &str) -> Vec<char> {
    code_points
        .split_whitespace()
        .map(|hex| {
            u32::from_str_radix(hex, 16)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or_else(|| panic!("{id}: bad code point {hex}"))
        })
        .collect()
}

fn data_lines(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.split('|').collect())
}

fn cases() -> Vec<Case<'static>> {
    data_lines(CASES)
        .map(|cols| {
            assert_eq!(cols.len(), 11, "{cols:?}: expected 11 columns");
            Case {
                id: cols[0],
                kind: cols[1],
                pair: cols[2],
                group: cols[3],
                use_: cols[4],
                source: cols[5],
                scalars: scalars(cols[6], cols[0]),
                expected: [cols[7], cols[8], cols[9]],
                later: cols[10],
            }
        })
        .collect()
}

fn rows() -> Vec<Row<'static>> {
    data_lines(MATRIX)
        .map(|cols| {
            assert_eq!(cols.len(), 8, "{cols:?}: expected 8 columns");
            Row {
                id: cols[0],
                pages: cols[1],
                text: cols[2],
                scalars: scalars(cols[3], cols[0]),
                expected: [cols[4], cols[5], cols[6]],
                change: cols[7],
            }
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

fn hex(text: &str) -> String {
    text.chars()
        .map(|c| format!("{:04X}", u32::from(c)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The outcome in the fixtures' vocabulary, for the input read as a file's UTF-8 bytes.
fn outcome(policy: &Policy, text: &str) -> String {
    match policy
        .admit(Input::utf8_bytes(text.as_bytes()), &OPTIONS)
        .unwrap()
    {
        Admission::Pass(accepted) => {
            let rules: BTreeSet<&str> = accepted
                .repairs()
                .iter()
                .map(|repair| repair.rule().as_str())
                .collect();
            if rules.is_empty() {
                if accepted.ingress().consumed_signature().is_some() {
                    return "signature".to_owned();
                }
                assert_eq!(
                    accepted.as_str(),
                    text,
                    "a pass without repairs changed the text"
                );
                return "pass".to_owned();
            }
            format!(
                "repair:{}={}",
                rules.into_iter().collect::<Vec<_>>().join("+"),
                hex(accepted.as_str())
            )
        }
        Admission::Refuse(refused) => {
            let subjects: BTreeSet<String> = refused
                .violations()
                .iter()
                .map(|violation| match violation.reason() {
                    Reason::Rule { id, .. } => id.as_str().to_owned(),
                    Reason::RepairConflict { id, .. } => format!("conflict:{}", id.as_str()),
                    other => format!("{other:?}"),
                })
                .collect();
            format!(
                "refuse:{}",
                subjects.into_iter().collect::<Vec<_>>().join("+")
            )
        }
    }
}

/// What `review@1`, the review plain `text-inspect` gives, says about a file with this text.
fn review_cell(text: &str) -> String {
    let request = ReviewRequest::new(EDITION, Medium::File).unwrap();
    let ReviewOutcome::Complete(review) =
        review(Input::utf8_bytes(text.as_bytes()), &request, &OPTIONS).unwrap()
    else {
        panic!("{text:?}: the review did not complete");
    };
    let mut warns = Vec::new();
    let mut notes = Vec::new();
    for location in review.locations().items() {
        let reason = location.reason();
        let list = if reason.class().is_warning() {
            &mut warns
        } else {
            &mut notes
        };
        let label = lower_first(reason.label());
        if !list.contains(&label) {
            list.push(label);
        }
    }
    match (warns.is_empty(), notes.is_empty()) {
        (true, true) => "Nothing".to_owned(),
        (false, true) => format!("Warns: {}", warns.join(", ")),
        (true, false) => format!("Notes: {}", notes.join(", ")),
        (false, false) => format!("Warns: {}; notes: {}", warns.join(", "), notes.join(", ")),
    }
}

/// `Unjustified joiner` as `unjustified joiner`, keeping `CRLF line ending` and `NFC` as they are.
fn lower_first(label: &str) -> String {
    let mut chars = label.chars();
    match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if second.is_ascii_lowercase() => {
            format!("{}{}", first.to_ascii_lowercase(), &label[1..])
        }
        _ => label.to_owned(),
    }
}

/// The exemptions of `invisibles@1` and the rules of `OWN_RULES` that inspection counts in a text.
fn contexts(text: &str) -> (Vec<InvisibleExemption>, Vec<&'static str>) {
    let request = InspectionRequest::new(EDITION)
        .unwrap()
        .detail(DetailRequest::NONE);
    let InspectionOutcome::Complete(inspection) =
        inspect(Input::utf8_bytes(text.as_bytes()), &request, &OPTIONS).unwrap()
    else {
        panic!("{text:?}: inspection did not complete");
    };
    let mut exemptions = Vec::new();
    let mut rules = Vec::new();
    for feature in inspection.features() {
        if feature.count() == 0 {
            continue;
        }
        match feature.kind() {
            FeatureKind::InvisiblesExemption(exemption) => exemptions.push(exemption),
            FeatureKind::Rule(rule) => {
                if let Some((own, _)) = OWN_RULES.iter().find(|(own, _)| *own == rule.as_str()) {
                    rules.push(*own);
                }
            }
            _ => {}
        }
    }
    (exemptions, rules)
}

fn run(policies: &[Policy], scalars: &[char]) -> Run {
    let text: String = scalars.iter().collect();
    let (exemptions, own_rules) = contexts(&text);
    Run {
        outcomes: [0, 1, 2].map(|index| outcome(&policies[index], &text)),
        review: review_cell(&text),
        exemptions,
        own_rules,
    }
}

/// Every case and row run, with each difference from its reviewed outcome.
struct Results {
    cases: Vec<Run>,
    rows: Vec<Run>,
    case_failures: Vec<String>,
    row_failures: Vec<String>,
}

fn results() -> Results {
    let policies = policies();
    let mut out = Results {
        cases: Vec::new(),
        rows: Vec::new(),
        case_failures: Vec::new(),
        row_failures: Vec::new(),
    };
    for case in cases() {
        let ran = run(&policies, &case.scalars);
        differences(case.id, &case.expected, &ran, &mut out.case_failures);
        out.cases.push(ran);
    }
    for row in rows() {
        let ran = run(&policies, &row.scalars);
        differences(row.id, &row.expected, &ran, &mut out.row_failures);
        out.rows.push(ran);
    }
    out
}

fn differences(id: &str, expected: &[&str; 3], ran: &Run, failures: &mut Vec<String>) {
    for ((preset, expected), got) in PRESETS.iter().zip(expected).zip(&ran.outcomes) {
        if got != expected {
            failures.push(format!(
                "{id} under {preset}: expected {expected}, got {got}"
            ));
        }
    }
}

#[test]
fn the_case_list_is_well_formed() {
    let cases = cases();
    let kinds: HashMap<&str, &str> = cases.iter().map(|case| (case.id, case.kind)).collect();
    assert_eq!(kinds.len(), cases.len(), "duplicate case ids");
    let groups: Vec<&str> = SECTIONS
        .iter()
        .flat_map(|(_, groups)| groups.iter().map(|(group, _, _)| *group))
        .collect();
    for case in &cases {
        assert!(
            KINDS.contains(&case.kind),
            "{}: kind {}",
            case.id,
            case.kind
        );
        assert!(
            groups.contains(&case.group),
            "{}: group {} has no place on the page",
            case.id,
            case.group
        );
        assert!(
            matches!(case.later, "" | "keep" | "decide"),
            "{}: later is empty, keep or decide",
            case.id
        );
        if matches!(case.kind, "documented" | "practice") {
            assert_eq!(
                kinds.get(case.pair).copied(),
                Some("not"),
                "{}: a legitimate case names a nearby case that does not qualify",
                case.id
            );
        } else {
            assert!(
                case.pair.is_empty(),
                "{}: only a legitimate case has a pair",
                case.id
            );
        }
        if !case.later.is_empty() {
            // A spelling the decision keeps, or has not decided, is never deleted meanwhile.
            assert_eq!(
                case.kind, "documented",
                "{}: later needs a documented case",
                case.id
            );
            assert!(
                case.expected.iter().all(|e| !e.starts_with("repair:")),
                "{}: interim outcome deletes a documented spelling",
                case.id
            );
        }
    }
    let rows = rows();
    let ids: BTreeSet<&str> = rows.iter().map(|row| row.id).collect();
    assert_eq!(ids.len(), rows.len(), "duplicate matrix row ids");
    for row in &rows {
        assert!(
            matches!(row.pages, "policies" | "techniques" | "both"),
            "{}: pages {}",
            row.id,
            row.pages
        );
        assert_eq!(
            row.pages == "techniques",
            row.change.is_empty(),
            "{}: a row on the policy page says how to change it",
            row.id
        );
    }
    for exemption in InvisibleExemption::ALL {
        exemption_context(exemption);
    }
}

#[test]
fn every_case_has_its_reviewed_outcome() {
    let results = results();
    assert!(
        results.case_failures.is_empty(),
        "{}",
        results.case_failures.join("\n")
    );
}

#[test]
fn every_matrix_row_has_its_reviewed_outcome() {
    let results = results();
    assert!(
        results.row_failures.is_empty(),
        "{}",
        results.row_failures.join("\n")
    );
}

// Rendering.

/// A text as the docs write it in code: ASCII as it is, everything else as `\u{XXXX}`.
fn escaped(scalars: impl IntoIterator<Item = char>) -> String {
    let mut out = String::new();
    for c in scalars {
        if c.is_ascii_graphic() && !matches!(c, '`' | '|' | '\\') || c == ' ' {
            out.push(c);
        } else {
            write!(out, "\\u{{{:04X}}}", u32::from(c)).unwrap();
        }
    }
    out
}

fn code(scalars: impl IntoIterator<Item = char>) -> String {
    format!("`{}`", escaped(scalars))
}

/// The scalars of a fixture outcome's repaired text.
fn repaired(outcome: &str) -> Vec<char> {
    scalars(outcome.split_once('=').unwrap().1, outcome)
}

/// Scalars of `before` that the longest common subsequence with `after` leaves out, and scalars
/// of `after` it leaves out.
fn difference(before: &[char], after: &[char]) -> (Vec<char>, Vec<char>) {
    let (n, m) = (before.len(), after.len());
    let mut table = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if before[i] == after[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    while i < n || j < m {
        if i < n && j < m && before[i] == after[j] {
            i += 1;
            j += 1;
        } else if j == m || (i < n && table[i + 1][j] >= table[i][j + 1]) {
            removed.push(before[i]);
            i += 1;
        } else {
            added.push(after[j]);
            j += 1;
        }
    }
    (removed, added)
}

fn rule_list(rules: &str) -> String {
    rules
        .split('+')
        .map(|rule| format!("`{rule}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A preset's outcome in words, from the outcome the test ran.
fn outcome_cell(input: &[char], outcome: &str) -> String {
    if outcome == "pass" {
        return "Passes".to_owned();
    }
    if outcome == "signature" {
        return "Passes, reading U+FEFF as the encoding".to_owned();
    }
    if let Some(subjects) = outcome.strip_prefix("refuse:") {
        if let Some(rule) = subjects.strip_prefix("conflict:") {
            return format!(
                "Refuses: removing it would join letters ({})",
                rule_list(rule)
            );
        }
        return format!("Refuses ({})", rule_list(subjects));
    }
    let rules = outcome
        .strip_prefix("repair:")
        .and_then(|rest| rest.split_once('='))
        .unwrap()
        .0;
    let output = repaired(outcome);
    let (removed, added) = difference(input, &output);
    if added.is_empty() {
        let mut counts: BTreeMap<char, usize> = BTreeMap::new();
        for c in &removed {
            *counts.entry(*c).or_default() += 1;
        }
        let what: Vec<String> = counts
            .iter()
            .map(|(c, n)| {
                let name = format!("U+{:04X}", u32::from(*c));
                if *n == 1 { name } else { format!("{n} {name}") }
            })
            .collect();
        return format!("Removes {} ({})", what.join(" and "), rule_list(rules));
    }
    format!("Repairs to {} ({})", code(output), rule_list(rules))
}

/// FLORES-200 counts from `fixtures/invisibles/incidence.tsv`.
struct Incidence {
    varieties: BTreeMap<String, u64>,
    features: HashMap<(String, String), u64>,
    sequences: HashMap<String, Vec<(String, u64)>>,
    scalars: Vec<(char, u64, u64)>,
}

fn incidence() -> Incidence {
    let mut out = Incidence {
        varieties: BTreeMap::new(),
        features: HashMap::new(),
        sequences: HashMap::new(),
        scalars: Vec::new(),
    };
    for line in INCIDENCE.lines().filter(|line| !line.starts_with('#')) {
        let cols: Vec<&str> = line.split('\t').collect();
        match cols[..] {
            ["variety", variety, n] => {
                out.varieties.insert(variety.to_owned(), n.parse().unwrap());
            }
            ["feature", variety, feature, n, _] => {
                out.features
                    .insert((variety.to_owned(), feature.to_owned()), n.parse().unwrap());
            }
            ["sequence", case, variety, n] => out
                .sequences
                .entry(case.to_owned())
                .or_default()
                .push((variety.to_owned(), n.parse().unwrap())),
            ["scalar", scalar, sentences, occurrences] => {
                let value = u32::from_str_radix(scalar.strip_prefix("U+").unwrap(), 16).unwrap();
                out.scalars.push((
                    char::from_u32(value).unwrap(),
                    sentences.parse().unwrap(),
                    occurrences.parse().unwrap(),
                ));
            }
            _ => panic!("incidence.tsv: unexpected line {line:?}"),
        }
    }
    assert_eq!(
        out.varieties.values().sum::<u64>(),
        FLORES_SENTENCES,
        "incidence.tsv: the varieties must add up to FLORES-200 dev and devtest"
    );
    out
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Where FLORES-200 has this context and this sequence.
fn incidence_cell(
    counts: &Incidence,
    case: &Case<'_>,
    ran: &Run,
    scripts: &[&str],
    name: &str,
) -> String {
    let in_scope = |variety: &str| {
        scripts.is_empty()
            || scripts
                .iter()
                .any(|script| variety.ends_with(&format!("_{script}")))
    };
    let denominator: u64 = counts
        .varieties
        .iter()
        .filter(|(variety, _)| in_scope(variety))
        .map(|(_, n)| n)
        .sum();
    if denominator == 0 {
        return format!("No {name} text");
    }
    let mut parts = Vec::new();
    let features = ran
        .exemptions
        .iter()
        .map(|exemption| {
            (
                format!("exempt/invisibles@1/{}", exemption.id()),
                format!("`{}`", exemption.id()),
            )
        })
        .chain(
            ran.own_rules
                .iter()
                .map(|rule| (format!("rule/{rule}"), format!("`{rule}`"))),
        );
    let scope = if scripts.is_empty() {
        String::new()
    } else {
        format!(" {name}")
    };
    for (feature, label) in features {
        let n: u64 = counts
            .features
            .iter()
            .filter(|((variety, id), _)| *id == feature && in_scope(variety))
            .map(|(_, n)| n)
            .sum();
        parts.push(format!(
            "{label}: {} of {}{scope} sentences",
            thousands(n),
            thousands(denominator)
        ));
    }
    let mut found = counts.sequences.get(case.id).cloned().unwrap_or_default();
    found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let total: u64 = found.iter().map(|(_, n)| n).sum();
    if total == 0 {
        parts.push("this sequence: none".to_owned());
    } else {
        let top: Vec<String> = found
            .iter()
            .take(3)
            .map(|(variety, n)| format!("{variety} {}", thousands(*n)))
            .collect();
        let more = if found.len() > 3 { ", ..." } else { "" };
        parts.push(format!(
            "this sequence: {} ({}{more})",
            thousands(total),
            top.join(", ")
        ));
    }
    parts.join("; ")
}

fn evidence_cell(case: &Case<'_>) -> String {
    let level = match case.kind {
        "documented" => "Documented spelling",
        "practice" => "Established practice",
        "observed" => "Observed usage",
        "restricted" => "Deliberate restriction",
        _ => "Not a documented use",
    };
    match case.later {
        "keep" => format!("{level}; its context is not implemented yet"),
        "decide" => format!("{level}; no decision covers it yet"),
        _ => level.to_owned(),
    }
}

fn context_cell(case: &Case<'_>, ran: &Run) -> String {
    let mut parts: Vec<String> = ran
        .exemptions
        .iter()
        .map(|exemption| format!("`{}`: {}", exemption.id(), exemption_context(*exemption)))
        .collect();
    parts.extend(ran.own_rules.iter().map(|rule| {
        let (_, matches) = OWN_RULES.iter().find(|(own, _)| own == rule).unwrap();
        format!("`{rule}`: {matches}")
    }));
    if !parts.is_empty() && ran.outcomes[2].contains("invisibles@1") {
        // Some invisible characters have a context and the others are refused.
        parts.push("none for the others".to_owned());
    }
    if parts.is_empty() {
        return if case.scalars.iter().any(|c| is_invisible(*c)) {
            "None".to_owned()
        } else {
            "None needed: no invisible character".to_owned()
        };
    }
    parts.join("; ")
}

/// Whether `invisibles@1` alone, with no context, refuses the scalar.
fn is_invisible(c: char) -> bool {
    let policy = PolicyBuilder::new(EDITION)
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    !matches!(
        policy.admit(Input::str(&c.to_string()), &OPTIONS).unwrap(),
        Admission::Pass(_)
    )
}

/// A source with each cited Unicode document linked at its pinned version.
fn source_cell(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("TUS ") {
            let section: String = after
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let chapter = section.split('.').next().unwrap();
            write!(
                out,
                "[TUS {section}](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-{chapter}/)"
            )
            .unwrap();
            rest = &after[section.len()..];
            continue;
        }
        let documents: [(&str, &str); 5] = [
            (
                "UAX 9",
                "[UAX #9](https://www.unicode.org/reports/tr9/tr9-52.html)",
            ),
            (
                "UTS 51",
                "[UTS #51](https://www.unicode.org/reports/tr51/tr51-31.html)",
            ),
            (
                "UTN 61",
                "[UTN #61](https://www.unicode.org/notes/tn61/tn61-2.html)",
            ),
            ("FLORES-200", "FLORES-200"),
            ("U+", "U+"),
        ];
        if let Some((prefix, link)) = documents
            .iter()
            .find(|(prefix, _)| rest.starts_with(prefix))
        {
            out.push_str(link);
            rest = &rest[prefix.len()..];
            continue;
        }
        let word: String = rest
            .chars()
            .take_while(|c| !c.is_whitespace() && !matches!(c, ';' | ',' | '(' | ')'))
            .collect();
        if word.ends_with(".txt") {
            write!(
                out,
                "[{word}](../../bounded-unicode/tools/ucd-18.0.0/{word})"
            )
            .unwrap();
            rest = &rest[word.len()..];
            continue;
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn what_cell(case: &Case<'_>) -> String {
    match case.source.strip_prefix("near miss of ") {
        Some(of) => format!("{}, near miss of {of}", case.use_),
        None => case.use_.to_owned(),
    }
}

/// The order of the rows in a group: each case, then the near misses whose source names it first
/// ("near miss of P6 and P7" follows P6), or failing that that it names as its pair, then the
/// cases of kind `not` that nothing places.
fn group_order<'a>(cases: &[&'a Case<'a>]) -> Vec<&'a Case<'a>> {
    let ids: BTreeSet<&str> = cases.iter().map(|case| case.id).collect();
    let anchor = |miss: &'a Case<'a>| -> Option<&'a str> {
        let named = miss
            .source
            .strip_prefix("near miss of ")
            .and_then(|of| of.split([' ', ',']).next())
            .filter(|id| ids.contains(id) && *id != miss.id);
        named.or_else(|| {
            cases
                .iter()
                .find(|case| case.pair == miss.id)
                .map(|case| case.id)
        })
    };
    let anchors: HashMap<&str, &str> = cases
        .iter()
        .filter(|case| case.kind == "not")
        .filter_map(|miss| anchor(miss).map(|at| (miss.id, at)))
        .collect();
    let mut out = Vec::new();
    for case in cases {
        if anchors.contains_key(case.id) {
            continue;
        }
        out.push(*case);
        out.extend(
            cases
                .iter()
                .filter(|miss| anchors.get(miss.id) == Some(&case.id)),
        );
    }
    assert_eq!(
        out.len(),
        cases.len(),
        "a near miss placed after another near miss"
    );
    out
}

/// The text as a sentence: with a full stop unless it already ends in one.
fn stop(text: impl AsRef<str>) -> String {
    let text = text.as_ref();
    if text.ends_with('.') {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

fn render_invisibles(cases: &[Case<'_>], runs: &[Run], counts: &Incidence) -> String {
    let ran: HashMap<&str, &Run> = cases.iter().map(|case| case.id).zip(runs).collect();
    let mut out = String::new();
    for (section, groups) in SECTIONS {
        writeln!(out, "## {section}\n").unwrap();
        for (group, scripts, name) in *groups {
            let members: Vec<&Case<'_>> =
                cases.iter().filter(|case| case.group == *group).collect();
            if members.is_empty() {
                continue;
            }
            writeln!(out, "### {group}\n").unwrap();
            // A GitHub table gives each cell of prose a narrow strip, so each case is a list entry.
            for case in group_order(&members) {
                let run = ran[case.id];
                writeln!(
                    out,
                    "- **{}** {}: {}\n  - **Presets.** `prose@1`: {} `label@1`: {} `source@1`: {} Review: {}",
                    case.id,
                    code(case.scalars.iter().copied()),
                    what_cell(case),
                    stop(outcome_cell(&case.scalars, &run.outcomes[0])),
                    stop(outcome_cell(&case.scalars, &run.outcomes[1])),
                    stop(outcome_cell(&case.scalars, &run.outcomes[2])),
                    stop(&run.review),
                )
                .unwrap();
                if !case.source.starts_with("near miss of ") {
                    writeln!(
                        out,
                        "  - **Evidence.** {} **Implemented context.** {} **Source.** {} **FLORES-200.** {}",
                        stop(evidence_cell(case)),
                        stop(context_cell(case, run)),
                        stop(source_cell(case.source)),
                        stop(incidence_cell(counts, case, run, scripts, name)),
                    )
                    .unwrap();
                }
            }
            writeln!(out).unwrap();
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn render_scalar_counts(counts: &Incidence) -> String {
    let names = EDITION.unicode();
    let mut out = String::from("| Character | Sentences | Occurrences |\n| --- | --- | --- |\n");
    let mut rows = counts.scalars.clone();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for (c, sentences, occurrences) in rows {
        let name = names
            .scalar_name(c)
            .map_or_else(String::new, |name| format!(" {name}"));
        writeln!(
            out,
            "| U+{:04X}{name} | {} | {} |",
            u32::from(c),
            thousands(sentences),
            thousands(occurrences)
        )
        .unwrap();
    }
    out.truncate(out.trim_end().len());
    out
}

fn render_matrix(rows: &[Row<'_>], runs: &[Run], page: &str) -> String {
    let policies = page == "policies";
    let mut out = String::new();
    for (row, run) in rows.iter().zip(runs) {
        if row.pages != page && row.pages != "both" {
            continue;
        }
        // One entry per text: three preset outcomes and a review do not fit a GitHub table's width.
        write!(
            out,
            "- **{}**: {}\n  - **Presets.** `prose@1`: {} `label@1`: {} `source@1`: {}\n  - **Review.** {}",
            row.text,
            code(row.scalars.iter().copied()),
            stop(outcome_cell(&row.scalars, &run.outcomes[0])),
            stop(outcome_cell(&row.scalars, &run.outcomes[1])),
            stop(outcome_cell(&row.scalars, &run.outcomes[2])),
            stop(&run.review),
        )
        .unwrap();
        if policies {
            write!(out, "\n  - **To change it.** {}", stop(row.change)).unwrap();
        }
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    out
}

/// The page with each generated block replaced, failing on a block the page lacks or repeats.
fn with_blocks(path: &str, page: &str, blocks: &[(&str, String)]) -> String {
    let mut out = page.to_owned();
    for (name, body) in blocks {
        let begin = format!("<!-- BEGIN GENERATED: {name} -->\n");
        let end = format!("<!-- END GENERATED: {name} -->");
        assert_eq!(out.matches(&begin).count(), 1, "{path}: one {begin:?}");
        assert_eq!(out.matches(&end).count(), 1, "{path}: one {end:?}");
        let start = out.find(&begin).unwrap() + begin.len();
        let stop = out.find(&end).unwrap();
        assert!(start <= stop, "{path}: {name} ends before it begins");
        out.replace_range(start..stop, &format!("{body}\n"));
    }
    out
}

#[test]
fn with_blocks_detects_edited_generated_table() {
    let edited = "<!-- BEGIN GENERATED: sample -->\nstale\n<!-- END GENERATED: sample -->\n";
    let expected = with_blocks("sample.md", edited, &[("sample", "fresh".to_owned())]);
    assert_ne!(expected, edited);
    assert!(expected.contains("\nfresh\n"));
}

#[test]
fn the_pages_show_the_executed_tables() {
    let results = results();
    let failures: Vec<&String> = results
        .case_failures
        .iter()
        .chain(&results.row_failures)
        .collect();
    assert!(
        failures.is_empty(),
        "the outcomes differ from the reviewed ones, so no table is rendered:\n{}",
        failures
            .iter()
            .map(|failure| failure.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let cases = cases();
    let rows = rows();
    let counts = incidence();
    let pages: [(&str, Vec<(&str, String)>); 3] = [
        (
            "text-policy/docs/legitimate-invisibles.md",
            vec![
                (
                    "invisibles-by-writing-system",
                    render_invisibles(&cases, &results.cases, &counts),
                ),
                ("invisibles-per-character", render_scalar_counts(&counts)),
            ],
        ),
        (
            "text-policy/docs/policies.md",
            vec![(
                "preset-matrix",
                render_matrix(&rows, &results.rows, "policies"),
            )],
        ),
        (
            "docs/hidden-text-techniques.md",
            vec![(
                "preset-results",
                render_matrix(&rows, &results.rows, "techniques"),
            )],
        ),
    ];
    let write = std::env::var_os("TEXT_POLICY_WRITE_TABLES").is_some();
    let mut stale = Vec::new();
    for (path, blocks) in pages {
        let file = Path::new(ROOT).join(path);
        let page = std::fs::read_to_string(&file).unwrap();
        let expected = with_blocks(path, &page, &blocks);
        if expected != page {
            if write {
                std::fs::write(&file, expected).unwrap();
            } else {
                stale.push(path);
            }
        }
    }
    assert!(
        stale.is_empty(),
        "these pages differ from the tables the reviewed cases give: {}. Rerun with \
         TEXT_POLICY_WRITE_TABLES=1 to rewrite their generated blocks, and review the change.",
        stale.join(", ")
    );
}

/// A reader finds a language by its name, so each writing-system pack row of the policy page
/// names the languages the pack covers.
#[test]
fn every_pack_row_names_its_languages() {
    let page =
        std::fs::read_to_string(Path::new(ROOT).join("text-policy/docs/policies.md")).unwrap();
    let packs = page
        .split("\n## Writing-system packs\n")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .unwrap_or_else(|| panic!("policies.md has a Writing-system packs section"));
    for pack in text_policy::PackId::ALL {
        let heading = format!("- **`{}`", pack.as_str());
        let row = packs
            .split("\n- **")
            .find(|row| format!("- **{row}").starts_with(&heading))
            .unwrap_or_else(|| panic!("no row for {}", pack.as_str()));
        assert!(
            row.contains("\n  - **Languages.** "),
            "the row for {} does not name its languages",
            pack.as_str()
        );
    }
}
