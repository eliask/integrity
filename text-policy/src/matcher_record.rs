//! What every matcher reports, what each repair pass writes and what inspection and admission
//! make of them, over a fixed set of probe texts, compared with the digests in
//! `matcher_record.txt`. The behaviour digests leave out finding kinds and single replacements,
//! so this record keeps them: a change to a matcher's events, a repair's edits or a decision
//! changes a digest here.
//!
//! Run it in release; it takes a few minutes:
//!
//! ```sh
//! cargo test --release -p text-policy --lib matcher_record -- --ignored --nocapture
//! ```
//!
//! `TEXT_POLICY_MATCHER_LISTINGS=DIR` also writes each listing to `DIR/LISTING.GROUP.txt`, ready to
//! diff. `TEXT_POLICY_WRITE_MATCHER_RECORD=1` rewrites `matcher_record.txt` instead of comparing.
//!
//! # Probe groups
//!
//! - `scalars`: every scalar value alone.
//! - `contexts`: for each of [`CONTEXTS`], every assigned scalar between two copies of it.
//! - `alphabet`: every string of one to three scalars from [`ALPHABET`], then every string of
//!   four scalars from [`SHORT_ALPHABET`].
//! - `texts`: catalogue examples, corpus fixtures, the inputs of the `core@1` vectors, the
//!   single-check counterexamples, the inspection samples and every marked spelling of each pack,
//!   alone and between letters.
//!
//! # Listings
//!
//! A line starts with the probe escaped as in the behaviour digests. Spans are UTF-8 bytes of the
//! probe. A probe with nothing to report has no line.
//!
//! - `events`: per matcher, its completed matches in the order it reports them, `C START..END
//!   KIND`, and the exemptions it names, `E START..END ID`. The repertoire is reported once per
//!   pack alone and once with every pack.
//! - `repairs`: per repairable rule run as one pass over the probe, each edit before coalescing,
//!   `START..END>REPLACEMENT`, with its changed core where that is narrower, or the conflict.
//! - `inspection`: every nonzero count and every span, with complete detail.
//! - `decisions`: per policy, the outcome when it is not an unchanged pass: the accepted text and
//!   ledger, or the deciding refusal, its reason and attribution; then every finding in order.
#![allow(
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    clippy::unwrap_used
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use crate::accounting::{Accounting, MatchControl};
use crate::inspection::{InspectionOutcome, InspectionPlan, Probes, for_each_probe};
use crate::json::{JcsValue, ParseLimits};
use crate::profile::{repertoire, rewrite};
use crate::sha256::{Sha256, hex_digest};
use crate::{
    Action, Edition, FindingKind, Options, Outcome, PackId, PackSet, Policy, PolicyBuilder,
    PresetId, RefusalReason, Repertoire, ReportOptions, RuleId, checks, scan,
};

const EDITION: Edition = Edition::U18_0_2026;
const RECORD: &str = "src/matcher_record.txt";
const OPTIONS: Options = Options::for_max_input(1 << 16);

/// Context scalars: those of the behaviour digests, then a non-joiner, a zero-width space, two
/// variation selectors, a soft hyphen, an ideographic space, a Thai tone mark, a Hangul leading
/// consonant, a digit, a tag letter, a black flag, a no-break space, a tatweel, a Katakana
/// letter, an Ogham letter, a full stop and a Devanagari letter.
const CONTEXTS: [char; 29] = [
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
    '\u{200C}',
    '\u{200B}',
    '\u{FE0F}',
    '\u{FE00}',
    '\u{AD}',
    '\u{3000}',
    '\u{E48}',
    '\u{1100}',
    '0',
    '\u{E0041}',
    '\u{1F3F4}',
    '\u{A0}',
    '\u{640}',
    '\u{30A2}',
    '\u{1681}',
    '.',
    '\u{915}',
];

/// The 56 scalars of the single-check probe.
const ALPHABET: [char; 56] = [
    '\u{AD}', '\u{200B}', '\u{2060}', '\u{FEFF}', '\u{200C}', '\u{200D}', ' ', '\u{A0}',
    '\u{2000}', '\u{2009}', '\u{3000}', '\u{1680}', '\t', '\n', '\u{C}', '\r', '\u{85}',
    '\u{2028}', '\u{2029}', '\u{301}', '\u{316}', '\u{345}', '\u{303}', '\u{308}', '\u{344}',
    '\u{94D}', '\u{334}', '\u{E48}', '\u{37E}', '\u{1FEF}', '\u{212B}', '\u{2126}', '\u{212A}',
    '\u{2329}', '\u{387}', 'a', 'e', '\u{E9}', '\u{C5}', '\u{3B1}', '\u{3AC}', '\u{430}',
    '\u{E01}', '\u{628}', '\u{915}', '\u{4E00}', '\u{1100}', '\u{1161}', '\u{11A8}', '\u{AC00}',
    '\u{2764}', '\u{FE0F}', '\u{202E}', '-', ';', '\u{2010}',
];

/// Scalars whose context the exemptions and repairs read, for every string of four.
const SHORT_ALPHABET: [char; 20] = [
    'a', '\u{E01}', '\u{E48}', '\u{628}', '\u{915}', '\u{94D}', '\u{200D}', '\u{200C}', '\u{200B}',
    '\u{AD}', '\u{FEFF}', ' ', '\n', '\r', '\u{301}', '\u{303}', '\u{FE0F}', '\u{2764}',
    '\u{3000}', '\u{4E00}',
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Scalars,
    Contexts,
    Alphabet,
    Texts,
}

impl Group {
    const ALL: [Self; 4] = [Self::Scalars, Self::Contexts, Self::Alphabet, Self::Texts];

    const fn name(self) -> &'static str {
        match self {
            Self::Scalars => "scalars",
            Self::Contexts => "contexts",
            Self::Alphabet => "alphabet",
            Self::Texts => "texts",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Events,
    Repairs,
    Inspection,
    Decisions,
}

impl Kind {
    const ALL: [Self; 4] = [
        Self::Events,
        Self::Repairs,
        Self::Inspection,
        Self::Decisions,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Events => "events",
            Self::Repairs => "repairs",
            Self::Inspection => "inspection",
            Self::Decisions => "decisions",
        }
    }
}

/// Write `text` escaped as the behaviour digests do: U+0021..U+007E other than `\` stand for
/// themselves, every other scalar is `\u{X}`.
fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        if ('\u{21}'..='\u{7E}').contains(&c) && c != '\\' {
            out.push(c);
        } else {
            let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
        }
    }
}

/// `Debug` output with every scalar outside printable ASCII written `\u{X}`.
fn debug(out: &mut String, value: &impl std::fmt::Debug) {
    for c in format!("{value:?}").chars() {
        if (' '..='\u{7E}').contains(&c) {
            out.push(c);
        } else {
            let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
        }
    }
}

struct Listing {
    hasher: Sha256,
    lines: u64,
    dump: Option<BufWriter<File>>,
}

impl Listing {
    fn new(kind: Kind, group: Group) -> Self {
        let dump = std::env::var_os("TEXT_POLICY_MATCHER_LISTINGS").map(|dir| {
            let dir = PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let name = format!("{}.{}.txt", kind.name(), group.name());
            BufWriter::new(File::create(dir.join(name)).unwrap())
        });
        Self {
            hasher: Sha256::new(),
            lines: 0,
            dump,
        }
    }

    fn line(&mut self, line: &str) {
        self.hasher.update(line.as_bytes());
        self.hasher.update(b"\n");
        self.lines += 1;
        if let Some(dump) = &mut self.dump {
            writeln!(dump, "{line}").unwrap();
        }
    }

    fn finish(self) -> (u64, String) {
        if let Some(mut dump) = self.dump {
            dump.flush().unwrap();
        }
        (self.lines, hex_digest(&self.hasher.finalize()))
    }
}

const fn pack_selections() -> [(&'static str, PackSet); 5] {
    [
        ("cjk-limited@1", PackSet::single(PackId::CJK_LIMITED_V1)),
        (
            "cyrillic-limited@1",
            PackSet::single(PackId::CYRILLIC_LIMITED_V1),
        ),
        ("greek-limited@1", PackSet::single(PackId::GREEK_LIMITED_V1)),
        ("latin@1", PackSet::single(PackId::LATIN_V1)),
        ("all", PackSet::MULTILINGUAL_LIMITED),
    ]
}

fn repairable() -> impl Iterator<Item = RuleId> {
    RuleId::ALL
        .iter()
        .copied()
        .filter(|rule| rule.descriptor().is_repairable())
}

// ---------------------------------------------------------------------------------------------
// Matcher events and repair passes: these read the crate's matchers directly.
// ---------------------------------------------------------------------------------------------

fn complete(out: &mut String, span: std::ops::Range<usize>, kind: FindingKind) {
    let _ = write!(out, " C {}..{} ", span.start, span.end);
    debug(out, &kind);
}

/// Each matcher's events on `text`, as ` MATCHER EVENT...` per matcher with events.
fn events(text: &str, line: &mut String) {
    let mut events = String::new();
    for &rule in RuleId::ALL {
        events.clear();
        match rule {
            RuleId::NON_NFC_V1 => {
                let mut acct = Accounting::new(None);
                scan::run_non_nfc(EDITION, text, &mut acct, |span, _| {
                    complete(&mut events, span, FindingKind::NonNfc);
                    Ok(MatchControl::Continue)
                })
                .unwrap();
            }
            RuleId::INVISIBLES_V1 => {
                let shared = std::cell::RefCell::new(&mut events);
                checks::invisible(
                    EDITION,
                    text,
                    |span, kind| {
                        complete(&mut shared.borrow_mut(), span, kind);
                        Ok(MatchControl::Continue)
                    },
                    |span, exemption| {
                        let _ = write!(
                            shared.borrow_mut(),
                            " E {}..{} {}",
                            span.start,
                            span.end,
                            exemption.id()
                        );
                        Ok(())
                    },
                )
                .unwrap();
            }
            _ => {
                scan::run_rule(EDITION, text, rule, |span, kind| {
                    if let Some(span) = span {
                        complete(&mut events, span, kind);
                    }
                    Ok(MatchControl::Continue)
                })
                .unwrap();
            }
        }
        if !events.is_empty() {
            let _ = write!(line, " | {}", rule.as_str());
            line.push_str(&events);
        }
    }
    for (name, packs) in pack_selections() {
        events.clear();
        repertoire::matches(EDITION, &packs, text, |span, kind| {
            if let Some(span) = span {
                complete(&mut events, span, kind);
            }
            Ok(MatchControl::Continue)
        })
        .unwrap();
        if !events.is_empty() {
            let _ = write!(line, " | repertoire:{name}");
            line.push_str(&events);
        }
    }
}

/// Each repairable rule's pass over `text`, as ` RULE EDIT...` per pass that changes or conflicts.
fn repairs(text: &str, line: &mut String) {
    for rule in repairable() {
        let mut output = String::new();
        let mut output_cap = 0;
        let mut acct = Accounting::new(None);
        match rewrite::apply_repair(
            EDITION,
            rule,
            text,
            &mut output,
            &mut output_cap,
            u64::MAX,
            &mut acct,
        )
        .unwrap()
        {
            rewrite::PassOutcome::Unchanged => {}
            rewrite::PassOutcome::Changed { pass, .. } => {
                let _ = write!(line, " | {}", rule.as_str());
                for edit in pass.edits() {
                    let before = edit.record_before();
                    let after = edit.record_after();
                    let _ = write!(line, " {}..{}>", before.start, before.end);
                    escape(line, &output[after.start as usize..after.end as usize]);
                    if edit.before() != before || edit.after() != after {
                        let (b, a) = (edit.before(), edit.after());
                        let _ = write!(line, "[{}..{}>{}..{}]", b.start, b.end, a.start, a.end);
                    }
                }
            }
            rewrite::PassOutcome::Conflict { cause, sources } => {
                let _ = write!(line, " | {} conflict {cause:?}", rule.as_str());
                for source in &sources.vec {
                    let _ = write!(line, " {}..{}", source.start, source.end);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Inspection and admission: these use the public interface only.
// ---------------------------------------------------------------------------------------------

fn inspection(plan: &InspectionPlan, text: &str, line: &mut String) {
    let InspectionOutcome::Complete(inspection) = plan.inspect(text, OPTIONS).unwrap() else {
        panic!("inspection of {text:?} did not complete");
    };
    assert!(inspection.detail_complete(), "spans of {text:?} were cut");
    for (feature, &count) in plan.features().iter().zip(inspection.counts()) {
        if count > 0 {
            let _ = write!(line, " {}={count}", feature.id());
        }
    }
    for span in inspection.spans() {
        let range = span.span();
        let _ = write!(
            line,
            " {}@{}..{}",
            plan.features()[span.feature()].id(),
            range.start,
            range.end
        );
    }
}

fn policies() -> Vec<(String, Policy)> {
    let any = || PolicyBuilder::new(EDITION).repertoire(Repertoire::unrestricted());
    let with = |builder: PolicyBuilder, rules: &[(RuleId, Action)]| {
        rules.iter().fold(builder, |builder, &(rule, action)| {
            builder.action(rule, action)
        })
    };
    let all_repairs: Vec<(RuleId, Action)> = repairable().map(|r| (r, Action::Repair)).collect();
    let mut policies = Vec::new();
    for &rule in RuleId::ALL {
        policies.push((
            format!("reject:{rule}"),
            with(any(), &[(rule, Action::Reject)]),
        ));
    }
    for (name, packs) in pack_selections() {
        policies.push((
            format!("pack:{name}"),
            PolicyBuilder::new(EDITION).repertoire(Repertoire::packs(packs)),
        ));
    }
    for rule in repairable() {
        policies.push((
            format!("repair:{rule}"),
            with(any(), &[(rule, Action::Repair)]),
        ));
    }
    policies.push(("repair:all".to_owned(), with(any(), &all_repairs)));
    for &rule in RuleId::ALL {
        if !rule.descriptor().is_repairable() {
            policies.push((
                format!("repair:all+reject:{rule}"),
                with(with(any(), &all_repairs), &[(rule, Action::Reject)]),
            ));
        }
    }
    for (name, packs) in pack_selections() {
        policies.push((
            format!("repair:all+pack:{name}"),
            with(
                PolicyBuilder::new(EDITION).repertoire(Repertoire::packs(packs)),
                &all_repairs,
            ),
        ));
    }
    policies.push((
        "repair:non-nfc@1+reject:invisibles@1".to_owned(),
        with(
            any(),
            &[
                (RuleId::NON_NFC_V1, Action::Repair),
                (RuleId::INVISIBLES_V1, Action::Reject),
            ],
        ),
    ));
    policies.push((
        "repair:paste-debris@1+non-nfc@1".to_owned(),
        with(
            any(),
            &[
                (RuleId::PASTE_DEBRIS_V1, Action::Repair),
                (RuleId::NON_NFC_V1, Action::Repair),
            ],
        ),
    ));
    for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
        for (name, repertoire) in [
            ("any", Repertoire::unrestricted()),
            (
                "latin@1",
                Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
            ),
        ] {
            policies.push((
                format!("{preset}:{name}"),
                PolicyBuilder::new(EDITION)
                    .preset(preset)
                    .repertoire(repertoire),
            ));
        }
    }
    policies
        .into_iter()
        .map(|(name, builder)| (name, builder.build().unwrap()))
        .collect()
}

fn decisions(policies: &[(String, Policy)], text: &str, line: &mut String) {
    let report = ReportOptions::new()
        .counts(false)
        .findings(1 << 16)
        .refused_candidate(true);
    for (name, policy) in policies {
        let evaluation = policy
            .evaluate_with_options(text, OPTIONS, &report)
            .unwrap();
        let findings = evaluation.report().findings();
        let start = line.len();
        let _ = write!(line, " | {name}");
        match evaluation.outcome() {
            Outcome::Pass(accepted) => {
                if accepted.ledger().is_empty() && findings.is_empty() {
                    line.truncate(start);
                    continue;
                }
                line.push_str(" pass ");
                escape(line, accepted.as_str());
                for record in accepted.ledger().records() {
                    let range = record.pass_input_range();
                    let _ = write!(line, " {} {}..{}>", record.rule(), range.start, range.end);
                    escape(line, record.replacement());
                    line.push(' ');
                    debug(line, record.attribution());
                    line.push(' ');
                    debug(line, &record.final_span());
                }
            }
            Outcome::Refuse(refused) => {
                line.push_str(" refuse ");
                debug(line, refused.deciding_refusal());
                line.push(' ');
                match refused.reason() {
                    RefusalReason::Rule { matcher, kind } => {
                        debug(line, matcher);
                        line.push(' ');
                        debug(line, kind);
                    }
                    other => debug(line, other),
                }
                line.push(' ');
                debug(line, refused.attribution());
                if let Some(candidate) = refused.diagnostic_candidate() {
                    line.push_str(" candidate ");
                    escape(line, candidate);
                }
            }
        }
        for finding in findings {
            line.push_str(" / ");
            debug(line, &finding.matcher());
            line.push(' ');
            debug(line, &finding.kind());
            line.push(' ');
            debug(line, finding.attribution());
        }
        let _ = write!(line, " omitted={}", evaluation.report().omitted_findings());
    }
}

// ---------------------------------------------------------------------------------------------
// Probes
// ---------------------------------------------------------------------------------------------

fn toml_basic_string(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let hex = |chars: &mut std::str::Chars<'_>, digits: usize| {
            let code: String = chars.take(digits).collect();
            char::from_u32(u32::from_str_radix(&code, 16).unwrap()).unwrap()
        };
        out.push(match chars.next().unwrap() {
            'b' => '\u{8}',
            't' => '\t',
            'n' => '\n',
            'f' => '\u{C}',
            'r' => '\r',
            '"' => '"',
            '\\' => '\\',
            'e' => '\u{1B}',
            'u' => hex(&mut chars, 4),
            'U' => hex(&mut chars, 8),
            other => panic!("unknown TOML escape \\{other}"),
        });
    }
    out
}

fn parse_json(bytes: &[u8]) -> JcsValue {
    let limits = ParseLimits::new(bytes.len(), 32, 1 << 20, 1 << 20);
    JcsValue::parse_with_limits(bytes, limits).unwrap()
}

/// Every input text of a vector file: hex, byte and UTF-16 inputs that decode, and texts.
fn vector_inputs(value: &JcsValue, kind: Option<&str>, texts: &mut Vec<String>) {
    match value {
        JcsValue::Object(object) => {
            let kind = object.get("kind").and_then(JcsValue::as_str).or(kind);
            for (key, value) in object.iter() {
                match (key.as_str(), value) {
                    (key, JcsValue::String(hex)) if key.ends_with("_hex") => {
                        let bytes: Vec<u8> = (0..hex.len())
                            .step_by(2)
                            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                            .collect();
                        if let Ok(text) = String::from_utf8(bytes) {
                            texts.push(text);
                        }
                    }
                    ("text", JcsValue::String(text)) => texts.push(text.clone()),
                    ("bytes" | "units", JcsValue::Array(items)) => {
                        let values: Vec<u64> = items
                            .iter()
                            .map(|item| match item {
                                JcsValue::Integer(int) => int.value(),
                                other => panic!("{other:?}"),
                            })
                            .collect();
                        let decoded = match kind {
                            Some("utf8_bytes") => {
                                let bytes = values.iter().map(|&v| v as u8).collect();
                                String::from_utf8(bytes).ok()
                            }
                            Some("utf16_units") => {
                                let units: Vec<u16> = values.iter().map(|&v| v as u16).collect();
                                String::from_utf16(&units).ok()
                            }
                            Some("utf16le_bytes" | "utf16be_bytes") => {
                                let bytes: Vec<u8> = values.iter().map(|&v| v as u8).collect();
                                let units: Vec<u16> = bytes
                                    .chunks_exact(2)
                                    .map(|pair| {
                                        if kind == Some("utf16le_bytes") {
                                            u16::from_le_bytes([pair[0], pair[1]])
                                        } else {
                                            u16::from_be_bytes([pair[0], pair[1]])
                                        }
                                    })
                                    .collect();
                                String::from_utf16(&units).ok()
                            }
                            _ => None,
                        };
                        texts.extend(decoded);
                    }
                    (_, value) => vector_inputs(value, kind, texts),
                }
            }
        }
        JcsValue::Array(items) => {
            for item in items {
                vector_inputs(item, kind, texts);
            }
        }
        _ => {}
    }
}

/// The inputs of the 34 single-check counterexamples in `tests/core_rules.rs`.
const SINGLE_CHECK: [&str; 21] = [
    "\u{0301}\u{094D}\u{200D}",
    "\u{0303}\u{094D}\u{200D}",
    "\u{0308}\u{094D}\u{200D}",
    "\u{0316}\u{094D}\u{200D}",
    "\u{0344}\u{094D}\u{200D}",
    "\u{0345}\u{094D}\u{200D}",
    "\u{0E48}\u{094D}\u{200D}",
    "\u{0DD9}\u{0DCA}\u{200D}",
    "a\u{0303}\u{200B}\u{0E01}",
    "e\u{0303}\u{200B}\u{0E01}",
    "\u{0301}\u{0E48}\u{200B}\u{0E01}",
    "\u{0308}\u{0E48}\u{200B}\u{0E01}",
    "\u{0316}\u{0E48}\u{200B}\u{0E01}",
    "\u{0344}\u{0E48}\u{200B}\u{0E01}",
    "\u{0345}\u{0E48}\u{200B}\u{0E01}",
    "\u{0345}\u{0303}\u{200B}\u{0E01}",
    "\u{0915}\u{0301}\u{094D}\u{200D}",
    "\u{0915}\u{0301}\u{094D}\u{200C}\u{0915}",
    "\u{0D9A}\u{0DD9}\u{0DCA}\u{200D}",
    "\u{0E01}\u{0300}\u{0E48}\u{200B}\u{0E01}",
    "a\u{0303}\u{200B}\u{0E01}",
];

/// Texts that exercise context in inspection, from `tests/inspection.rs`.
const SAMPLES: &[&str] = &[
    "",
    "plain ASCII text.",
    "a\u{200B}b",
    "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{200B}\u{0E44}\u{0E17}\u{0E22}",
    "\u{0E01}\u{200B}\u{200B}\u{0E02}",
    "\u{0E01}\u{00AD}\u{200B}\u{0E02}",
    "0\u{FE00} a\u{FE00} \u{FE00}",
    "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645} \u{200C}a",
    "\u{0915}\u{094D}\u{200D}\u{0937} \u{200D}",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
    "tag \u{E0041}\u{E0042} run",
    "\u{E0001}\u{E0065}\u{E006E}\u{E002D}\u{E0075}\u{E0073} legacy",
    "5 m\u{00B2} and \u{1D400}\u{2460}",
    "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}b",
    "e\u{0301} caf\u{00E9} \u{0301}x",
    "word \u{00A0}\t",
    " leading\r\nCRLF\rCR\nLF\u{2028}LS\u{0085}",
    "  \u{3000}\n \n\t ",
    "a  b\u{2003}\u{2003}c \u{0301} d",
    "\u{FDD0}\u{0378}\u{E000}",
    "pay p\u{0430}ypal \u{30C6}\u{30B9}\u{30C8}test \u{0442}\u{0435}\u{0441}\u{0442}",
    "\u{0644}\u{0640}a \u{0E01}\u{1000}\u{0E02} a\u{1000}b",
    "\u{3000}\u{65E5}\u{672C} a\u{3000}b \u{1680}\u{169B}",
    "co\u{2010}op 10\u{00A0}000 \u{202E}evil\u{202C}",
    "\u{FEFF}bom \u{2060}joiner \u{00AD}soft",
    "\u{2800}\u{2800}",
    "\u{3164}",
    "\u{00C0}\u{0300}\u{0323} y\u{0323}\u{0301} \u{1EB9}\u{0301}",
    "\u{7A7A}\u{3000}\u{3000}\u{6D77} \u{3000}\u{3000}",
    "\u{AC00}\u{11A8} \u{1100}\u{1161}",
    "1\u{FE0F}\u{20E3} #\u{20E3} *\u{FE0E}\u{20E3} 1\u{0301}",
    "\u{2764}\u{FE0F}\u{200C} \u{2764}\u{FE0F}",
    "a \u{200D} \na\u{0020}\u{200D}\u{0020}",
];

fn texts() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalogue = std::fs::read_to_string(root.join("catalogue.toml")).unwrap();
    let mut texts = Vec::new();
    for line in catalogue.lines() {
        if let Some(value) = line.strip_prefix("text = ") {
            let body = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap();
            texts.push(toml_basic_string(body));
        }
    }
    let fixtures = root.join("tools/corpus/fixtures/attention-1.jsonl");
    for line in std::fs::read_to_string(fixtures).unwrap().lines() {
        let record = parse_json(line.as_bytes());
        let JcsValue::Object(object) = record else {
            panic!("{line}");
        };
        texts.push(object.get("text").unwrap().as_str().unwrap().to_owned());
    }
    for vectors in ["core-1-baseline.json", "semantic-core-1.json"] {
        let path = root.join("spec/vectors").join(vectors);
        vector_inputs(&parse_json(&std::fs::read(path).unwrap()), None, &mut texts);
    }
    texts.extend(SINGLE_CHECK.iter().map(|&text| text.to_owned()));
    texts.extend(SAMPLES.iter().map(|&text| text.to_owned()));
    for &pack in PackId::ALL {
        for spelling in pack.marked_spellings(EDITION) {
            texts.push(spelling.clone());
            texts.push(format!("a{spelling} {spelling}\u{0301}"));
        }
    }
    texts
}

fn for_each_text(group: Group, texts: &[String], visit: &mut dyn FnMut(&str)) {
    match group {
        Group::Scalars | Group::Contexts => {
            let plan = InspectionPlan::new(EDITION).unwrap();
            let probes = if group == Group::Scalars {
                Probes::Scalars
            } else {
                Probes::Contexts(&CONTEXTS)
            };
            let _: ControlFlow<()> = for_each_probe(&plan, probes, |text| {
                visit(text);
                ControlFlow::Continue(())
            });
        }
        Group::Alphabet => {
            let mut text = String::new();
            for &a in &ALPHABET {
                text.clear();
                text.push(a);
                visit(&text);
            }
            for &a in &ALPHABET {
                for &b in &ALPHABET {
                    text.clear();
                    text.extend([a, b]);
                    visit(&text);
                }
            }
            for &a in &ALPHABET {
                for &b in &ALPHABET {
                    for &c in &ALPHABET {
                        text.clear();
                        text.extend([a, b, c]);
                        visit(&text);
                    }
                }
            }
            for &a in &SHORT_ALPHABET {
                for &b in &SHORT_ALPHABET {
                    for &c in &SHORT_ALPHABET {
                        for &d in &SHORT_ALPHABET {
                            text.clear();
                            text.extend([a, b, c, d]);
                            visit(&text);
                        }
                    }
                }
            }
        }
        Group::Texts => {
            for text in texts {
                visit(text);
            }
        }
    }
}

/// Which listings a group records: decisions cost about 60 evaluations a probe, so the contexts
/// group, with more than nine million probes, records matcher events, repairs and inspection only.
const fn records(group: Group, kind: Kind) -> bool {
    !matches!((group, kind), (Group::Contexts, Kind::Decisions))
}

fn compute() -> BTreeMap<(Kind, Group), (u64, String)> {
    let texts = texts();
    let policies = policies();
    let plan = InspectionPlan::new(EDITION)
        .unwrap()
        .with_spans_per_feature(usize::MAX);
    let mut digests = BTreeMap::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for group in Group::ALL {
            for kind in Kind::ALL {
                if !records(group, kind) {
                    continue;
                }
                let (texts, policies, plan) = (&texts, &policies, &plan);
                handles.push(scope.spawn(move || {
                    let started = std::time::Instant::now();
                    let mut listing = Listing::new(kind, group);
                    let mut line = String::new();
                    for_each_text(group, texts, &mut |text| {
                        line.clear();
                        escape(&mut line, text);
                        let empty = line.len();
                        match kind {
                            Kind::Events => events(text, &mut line),
                            Kind::Repairs => repairs(text, &mut line),
                            Kind::Inspection => inspection(plan, text, &mut line),
                            Kind::Decisions => decisions(policies, text, &mut line),
                        }
                        if line.len() > empty {
                            listing.line(&line);
                        }
                    });
                    let result = listing.finish();
                    eprintln!(
                        "{}.{}: {} lines in {:.1?}",
                        kind.name(),
                        group.name(),
                        result.0,
                        started.elapsed()
                    );
                    ((kind, group), result)
                }));
            }
        }
        for handle in handles {
            let (key, value) = handle.join().unwrap();
            digests.insert(key, value);
        }
    });
    digests
}

fn record_text(digests: &BTreeMap<(Kind, Group), (u64, String)>) -> String {
    let mut out = String::new();
    for ((kind, group), (lines, hex)) in digests {
        let _ = writeln!(out, "{} {} {lines} {hex}", kind.name(), group.name());
    }
    out
}

#[test]
#[ignore = "takes minutes in release; run with --ignored"]
fn matcher_record() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORD);
    let actual = record_text(&compute());
    if std::env::var_os("TEXT_POLICY_WRITE_MATCHER_RECORD").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap();
    assert_eq!(actual, expected, "matcher record differs from {RECORD}");
}
