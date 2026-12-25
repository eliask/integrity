//! What every rule, writing-system pack and named field does to a fixed set of probe texts, as
//! one SHA-256 per subject and probe group, committed in
//! `coverage/u18.0.0-e18.0-cldr49-r1/behaviour.txt`. A behaviour change changes a digest, and
//! each committed digest needs a line in `behaviour-changes.txt` saying why it is what it is, so
//! no behaviour changes silently.
//!
//! When a digest changes on purpose, regenerate the file, then add one line per changed digest
//! to the log, `SUBJECT GROUP=FIRST-12-HEX-DIGITS REASON`:
//!
//! ```sh
//! TEXT_POLICY_WRITE_DIGESTS=1 cargo test --release -p text-policy --test behaviour_digests -- --ignored
//! ```
//!
//! To see what changed, run with `TEXT_POLICY_DIGEST_LISTINGS=DIR` on both commits: each run
//! writes every listing it digests to `DIR/SUBJECT.GROUP.txt` (`/` in the subject becomes `_`),
//! ready to diff, and `sha256sum` of a listing gives its digest. All groups take about 1.6 GB.
//!
//! # Probe groups
//!
//! - `scalars`: every scalar value alone, in scalar order.
//! - `contexts`: for each of the twelve [`CONTEXTS`] in turn, every assigned scalar
//!   (`General_Category` other than `Cn`) in scalar order between two copies of it. These
//!   3,724,092 probes take about 12 seconds in release, so only the ignored
//!   `behaviour_digests_with_contexts` digests them; `scripts/gate.sh --full` runs it.
//! - `texts`: the `text` of every example in `catalogue.toml` in file order, then every corpus
//!   fixture in `tools/corpus/fixtures/attention-1.jsonl` in file order.
//! - `spellings`: the code points of every case in `tests/fixtures/invisibles/audit-cases.txt`
//!   whose writing system is listed in [`SPELLING_GROUPS`], the Indic scripts, Sinhala, Ol Chiki
//!   and Mongolian, in file order; each alone, then followed by a space and its own first scalar,
//!   so a joiner the case ends with is also probed before the next word.
//!
//! # Subjects and listings
//!
//! A listing has one line per probe with a result, in probe order, and the digest is the
//! SHA-256 of the listing in UTF-8. The count beside each digest is its number of lines. A line
//! starts with the probe text escaped: each scalar from U+0021 to U+007E other than `\` stands
//! for itself, and every other scalar is written `\u{X}` with at least four uppercase hex
//! digits. Spans are `START..END` in UTF-8 bytes of the probe. Tokens are separated by one space.
//!
//! - `rule/ID`: the matches of the rule that inspection reports, as spans sorted by start and
//!   end. `rule/invisibles@1` adds each exemption it reports as `NAME=START..END`, after its
//!   matches, by exemption in inspection-vocabulary order and then by span. A probe with neither
//!   has no line.
//! - `repertoire/ID`: the matches of the pack selected alone, as spans.
//! - `field/FIELD:REPERTOIRE`: the decisions of admission by the named field with an
//!   unrestricted repertoire (`any`) or with `latin-text@1`. A probe accepted unchanged has no line.
//!   Otherwise the line goes on with `repair` and the accepted text escaped, or with `refuse`.
//! - `review`: what the review, `review@1`, gives a probe read as a string, with no line when it
//!   finds nothing: `clear` or `attention`, then each reason with a location in rank order as
//!   `ID=COUNT`. Only the `texts` and `spellings` groups have it.
//! - `refusal/FIELD:REPERTOIRE`: why that field refuses. A probe it does not refuse has no
//!   line. Otherwise the line goes on with the failing stage (`repair:RULE` for a preliminary
//!   repair) and every kept violation in order, each `SUBJECT@LOCATION`. The subject is a rule
//!   ID, `repertoire@1`, `invalid-encoding`, or `max-UNIT=BOUND:ACTUAL` or
//!   `min-UNIT=BOUND:ACTUAL` for a limit; a repair conflict adds its cause, such as
//!   `:still-matches`. The location is `START..END` (exact), `~START..END` (covering), spans
//!   joined by `+` (disjoint) or `field`. A refusal with more violations than it keeps ends with
//!   `of TOTAL`.
//!
//! Only behaviour enters: rule and pack IDs as strings, spans in bytes of the probe, verdicts
//! and accepted text. An API change that keeps behaviour keeps every digest.
#![allow(
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
use json::{JcsValue, ParseLimits};
#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;
use sha256::{Sha256, hex_digest};

use bounded_unicode::GeneralCategory;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use text_policy::Edition;
use text_policy::inspection::review::{Medium, ReviewOutcome, ReviewRequest, review};
use text_policy::inspection::{
    DetailRequest, FeatureKind, InspectionOutcome, InspectionRequest, Vocabulary, inspect,
};
use text_policy::{
    Admission, CheckPoint, ConflictCause, Direction, Location, Options, PackId, PackSet, Policy,
    PolicyBuilder, PresetId, Reason, Repertoire, Violation,
};

const COVERAGE: &str = "coverage/u18.0.0-e18.0-cldr49-r1";
/// The two files, as the repository names them in messages.
const DIGESTS_FILE: &str = "text-policy/coverage/u18.0.0-e18.0-cldr49-r1/behaviour.txt";
const LOG_FILE: &str = "text-policy/coverage/u18.0.0-e18.0-cldr49-r1/behaviour-changes.txt";

/// Context scalars: Latin, Cyrillic, Arabic and Thai letters, a Devanagari virama, a CJK
/// ideograph, space, line feed, carriage return, a combining mark, a zero-width joiner and an
/// emoji that joins sequences and takes skin tones.
const CONTEXTS: [char; 12] = [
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

/// The writing systems of the audit cases the `spellings` group probes: the scripts whose joiner
/// and zero-width-space spellings rounds 4C and 5 decided case by case.
const SPELLING_GROUPS: [&str; 12] = [
    "Bengali",
    "Devanagari",
    "Gujarati",
    "Gurmukhi",
    "Kannada",
    "Malayalam",
    "Mongolian",
    "Ol Chiki",
    "Oriya",
    "Sinhala",
    "Tamil",
    "Telugu",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Scalars,
    Contexts,
    Texts,
    Spellings,
}

impl Group {
    const ALL: [Self; 4] = [Self::Scalars, Self::Contexts, Self::Texts, Self::Spellings];

    const fn name(self) -> &'static str {
        match self {
            Self::Scalars => "scalars",
            Self::Contexts => "contexts",
            Self::Texts => "texts",
            Self::Spellings => "spellings",
        }
    }
}

/// Every probe is far below this.
const OPTIONS: Options = Options::for_max_input(1 << 16);

/// Write `text` escaped as the module documentation describes.
fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        if ('\u{21}'..='\u{7E}').contains(&c) && c != '\\' {
            out.push(c);
        } else {
            let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
        }
    }
}

/// One subject's listing over one group, digested as it is written.
struct Listing {
    hasher: Sha256,
    lines: u64,
    dump: Option<BufWriter<File>>,
}

impl Listing {
    fn new(subject: &str, group: Group) -> Self {
        let dump = std::env::var_os("TEXT_POLICY_DIGEST_LISTINGS").map(|dir| {
            let dir = PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let name = format!("{}.{}.txt", subject.replace('/', "_"), group.name());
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

/// A digest line of `behaviour.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Digest {
    subject: String,
    group: Group,
    lines: u64,
    hex: String,
}

impl Digest {
    fn line(&self) -> String {
        format!(
            "{} {} {} {}",
            self.subject,
            self.group.name(),
            self.lines,
            self.hex
        )
    }
}

/// Calls its argument with each probe text of a group, in order.
type ProbeSource<'a> = dyn FnMut(&mut dyn FnMut(&str)) + 'a;

/// A rule or pack subject and the plan features its listing shows.
struct Subject {
    id: String,
    feature: usize,
    /// Exemptions the rule reports, by name.
    exemptions: Vec<(String, usize)>,
}

/// Rule and pack subjects, read from one inspection of each probe.
struct Matchers {
    request: InspectionRequest,
    /// The vocabulary index of each feature with occurrences.
    indices: Vec<(FeatureKind, usize)>,
    features: usize,
    subjects: Vec<Subject>,
}

impl Matchers {
    fn new() -> Self {
        let plan = Vocabulary::new(Edition::U18_0_2026).unwrap();
        let request = InspectionRequest::new(Edition::U18_0_2026)
            .unwrap()
            .detail(DetailRequest::NONE.occurrences(usize::MAX, 1 << 16));
        let indices = plan
            .features()
            .iter()
            .enumerate()
            .filter(|(_, feature)| feature.kind().has_occurrences())
            .map(|(index, feature)| (feature.kind(), index))
            .collect();
        let mut subjects = Vec::new();
        for (index, feature) in plan.features().iter().enumerate() {
            let id = feature.id();
            if id.starts_with("rule/") || id.starts_with("repertoire/") {
                let exemptions = plan
                    .features()
                    .iter()
                    .enumerate()
                    .filter_map(|(index, exempt)| {
                        let name = exempt.id().strip_prefix("exempt/")?;
                        let name = name.strip_prefix(id.strip_prefix("rule/")?)?;
                        Some((name.strip_prefix('/')?.to_owned(), index))
                    })
                    .collect();
                subjects.push(Subject {
                    id: id.to_owned(),
                    feature: index,
                    exemptions,
                });
            }
        }
        Self {
            request,
            indices,
            features: plan.features().len(),
            subjects,
        }
    }

    fn digest(&self, group: Group, probes: &mut ProbeSource<'_>) -> Vec<Digest> {
        let mut listings: Vec<Listing> = self
            .subjects
            .iter()
            .map(|subject| Listing::new(&subject.id, group))
            .collect();
        let mut spans: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.features];
        let mut touched: Vec<usize> = Vec::new();
        let mut line = String::new();
        let mut escaped = String::new();
        probes(&mut |text| {
            let InspectionOutcome::Complete(inspection) =
                inspect(text, &self.request, &OPTIONS).unwrap()
            else {
                panic!("inspection of {text:?} did not complete");
            };
            assert!(
                !inspection.occurrences().is_truncated(),
                "spans of {text:?} were cut"
            );
            for &feature in &touched {
                spans[feature].clear();
            }
            touched.clear();
            for occurrence in inspection.occurrences().items() {
                let location = occurrence.location();
                let feature = self
                    .indices
                    .iter()
                    .find(|(kind, _)| *kind == occurrence.feature())
                    .map(|&(_, index)| index)
                    .unwrap();
                spans[feature].push((location.start, location.end));
                touched.push(feature);
            }
            for &feature in &touched {
                spans[feature].sort_unstable();
            }
            escaped.clear();
            for (subject, listing) in self.subjects.iter().zip(&mut listings) {
                let Subject {
                    feature,
                    exemptions,
                    ..
                } = subject;
                if spans[*feature].is_empty()
                    && exemptions.iter().all(|(_, i)| spans[*i].is_empty())
                {
                    continue;
                }
                if escaped.is_empty() {
                    escape(&mut escaped, text);
                }
                line.clear();
                line.push_str(&escaped);
                for (start, end) in &spans[*feature] {
                    let _ = write!(line, " {start}..{end}");
                }
                for (name, index) in exemptions {
                    for (start, end) in &spans[*index] {
                        let _ = write!(line, " {name}={start}..{end}");
                    }
                }
                listing.line(&line);
            }
        });
        self.subjects
            .iter()
            .zip(listings)
            .map(|(subject, listing)| {
                let (lines, hex) = listing.finish();
                Digest {
                    subject: subject.id.clone(),
                    group,
                    lines,
                    hex,
                }
            })
            .collect()
    }
}

/// The named fields with an unrestricted repertoire and with `latin-text@1`.
fn fields() -> Vec<(String, Policy)> {
    let mut fields = Vec::new();
    for &field in PresetId::ALL {
        for (name, repertoire) in [
            ("any", Repertoire::unrestricted()),
            (
                "latin-text@1",
                Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)),
            ),
        ] {
            let profile = PolicyBuilder::new(Edition::U18_0_2026)
                .preset(field)
                .repertoire(repertoire)
                .build()
                .unwrap();
            fields.push((format!("field/{field}:{name}"), profile));
        }
    }
    fields
}

/// A violation as `SUBJECT@LOCATION`.
fn violation(out: &mut String, violation: &Violation) {
    let _ = match *violation.reason() {
        Reason::Rule { id, .. } => write!(out, "{id}"),
        Reason::OutsideRepertoire { .. } => write!(out, "repertoire@1"),
        Reason::RepairConflict { id, cause } => {
            let cause = match cause {
                ConflictCause::StillMatches => "still-matches",
                ConflictCause::ChangesGraphemeSegmentation => "changes-grapheme-segmentation",
                other => panic!("unknown repair conflict {other:?}"),
            };
            write!(out, "{id}:{cause}")
        }
        Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        } => {
            let direction = match direction {
                Direction::Max => "max",
                Direction::Min => "min",
                other => panic!("unknown direction {other:?}"),
            };
            write!(out, "{direction}-{}={bound}:{actual}", unit.id())
        }
        Reason::InvalidEncoding(_) => write!(out, "invalid-encoding"),
        ref other => panic!("unknown reason {other:?}"),
    };
    out.push('@');
    let _ = match violation.location() {
        Location::Exact(span) => write!(out, "{}..{}", span.start, span.end),
        Location::Covering(span) => write!(out, "~{}..{}", span.start, span.end),
        Location::Disjoint(spans) => {
            for (i, span) in spans.iter().enumerate() {
                if i > 0 {
                    out.push('+');
                }
                let _ = write!(out, "{}..{}", span.start, span.end);
            }
            Ok(())
        }
        Location::WholeField => write!(out, "field"),
    };
}

/// The decision listing and the refusal listing of one field.
fn field_digests(
    subject: &str,
    policy: &Policy,
    group: Group,
    probes: &mut ProbeSource<'_>,
) -> Vec<Digest> {
    let refusal_subject = refusal_subject(subject);
    let mut decisions = Listing::new(subject, group);
    let mut refusals = Listing::new(&refusal_subject, group);
    let mut line = String::new();
    probes(&mut |text| {
        line.clear();
        match policy.admit(text, &OPTIONS).unwrap() {
            Admission::Pass(accepted) if accepted.as_str() == text => {}
            Admission::Pass(accepted) => {
                escape(&mut line, text);
                line.push_str(" repair ");
                escape(&mut line, accepted.as_str());
                decisions.line(&line);
            }
            Admission::Refuse(refused) => {
                escape(&mut line, text);
                let text_end = line.len();
                line.push_str(" refuse");
                decisions.line(&line);
                line.truncate(text_end);
                let _ = match refused.at() {
                    CheckPoint::Repair(rule) => write!(line, " repair:{rule}"),
                    other => write!(line, " {}", other.id()),
                };
                for kept in refused.violations() {
                    line.push(' ');
                    violation(&mut line, kept);
                }
                if refused.is_truncated() {
                    let _ = write!(line, " of {}", refused.total());
                }
                refusals.line(&line);
            }
        }
    });
    [(subject.to_owned(), decisions), (refusal_subject, refusals)]
        .into_iter()
        .map(|(subject, listing)| {
            let (lines, hex) = listing.finish();
            Digest {
                subject,
                group,
                lines,
                hex,
            }
        })
        .collect()
}

/// The `review` listing: each probe the review finds something in, its outcome and reasons.
fn review_digest(group: Group, probes: &mut ProbeSource<'_>) -> Digest {
    let request = ReviewRequest::new(Edition::U18_0_2026, Medium::String).unwrap();
    let mut listing = Listing::new(REVIEW, group);
    let mut line = String::new();
    probes(&mut |text| {
        let ReviewOutcome::Complete(review) = review(text, &request, &OPTIONS).unwrap() else {
            panic!("review of {text:?} did not complete");
        };
        let mut reasons = review.reason_counts().peekable();
        if reasons.peek().is_none() {
            return;
        }
        line.clear();
        escape(&mut line, text);
        let _ = write!(line, " {}", review.outcome().id());
        for (reason, count) in reasons {
            let _ = write!(line, " {}={count}", reason.id());
        }
        listing.line(&line);
    });
    let (lines, hex) = listing.finish();
    Digest {
        subject: REVIEW.to_owned(),
        group,
        lines,
        hex,
    }
}

/// The subject of the review listing.
const REVIEW: &str = "review";

/// `refusal/FIELD:REPERTOIRE` for `field/FIELD:REPERTOIRE`.
fn refusal_subject(field: &str) -> String {
    format!("refusal/{}", field.strip_prefix("field/").unwrap())
}

/// Decode a TOML basic string body, as `catalogue.toml` writes example texts.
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

/// The `texts` group: catalogue example texts, then corpus fixture texts.
fn texts() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalogue = std::fs::read_to_string(root.join("catalogue.toml")).unwrap();
    let mut texts = Vec::new();
    for line in catalogue.lines() {
        if let Some(value) = line.strip_prefix("text = ") {
            let body = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap_or_else(|| panic!("example text is not a one-line basic string: {line}"));
            texts.push(toml_basic_string(body));
        }
    }
    assert!(
        texts.len() >= 70,
        "found only {} example texts",
        texts.len()
    );
    let fixtures = root.join("tools/corpus/fixtures/attention-1.jsonl");
    for line in std::fs::read_to_string(fixtures).unwrap().lines() {
        let limits = ParseLimits::new(line.len(), 8, 1 << 20, 1 << 20);
        let record = JcsValue::parse_with_limits(line.as_bytes(), limits).unwrap();
        let text = record.as_object().unwrap().get("text").unwrap().as_str();
        texts.push(text.unwrap().to_owned());
    }
    texts
}

/// The `spellings` group: each audit case of [`SPELLING_GROUPS`] alone, then followed by a space
/// and its own first scalar.
fn spellings() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases =
        std::fs::read_to_string(root.join("tests/fixtures/invisibles/audit-cases.txt")).unwrap();
    let mut texts = Vec::new();
    for line in cases.lines() {
        let columns: Vec<&str> = line.split('|').collect();
        if line.starts_with('#') || columns.len() < 7 || !SPELLING_GROUPS.contains(&columns[3]) {
            continue;
        }
        let text: String = columns[6]
            .split(' ')
            .map(|hex| char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap())
            .collect();
        let next_word = format!("{text} {}", text.chars().next().unwrap());
        texts.extend([text, next_word]);
    }
    assert!(
        texts.len() >= 160,
        "found only {} spelling probes",
        texts.len()
    );
    texts
}

/// Compute the digests of `groups`, with a thread for the matchers, one for the review and one
/// for each field per group.
fn compute(groups: &[Group]) -> Vec<Digest> {
    let matchers = Matchers::new();
    let fields = fields();
    let texts = texts();
    let spellings = spellings();
    let probe = |group: Group| {
        let texts = &texts;
        let spellings = &spellings;
        move |visit: &mut dyn FnMut(&str)| match group {
            Group::Scalars => {
                let mut buffer = [0; 4];
                for scalar in (0..=0x10_FFFFu32).filter_map(char::from_u32) {
                    visit(scalar.encode_utf8(&mut buffer));
                }
            }
            Group::Contexts => {
                let edition = Edition::U18_0_2026;
                let assigned: Vec<char> = (0..=0x10_FFFFu32)
                    .filter_map(char::from_u32)
                    .filter(|&scalar| {
                        edition.unicode().general_category(scalar) != Some(GeneralCategory::Cn)
                    })
                    .collect();
                let mut text = String::new();
                for &context in &CONTEXTS {
                    for &scalar in &assigned {
                        text.clear();
                        text.extend([context, scalar, context]);
                        visit(&text);
                    }
                }
            }
            Group::Texts => {
                for text in texts {
                    visit(text);
                }
            }
            Group::Spellings => {
                for text in spellings {
                    visit(text);
                }
            }
        }
    };
    let mut digests = std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for &group in groups {
            let probe = &probe;
            let matchers = &matchers;
            workers.push(scope.spawn(move || matchers.digest(group, &mut probe(group))));
            if matches!(group, Group::Texts | Group::Spellings) {
                workers.push(scope.spawn(move || vec![review_digest(group, &mut probe(group))]));
            }
            for (subject, profile) in &fields {
                workers.push(
                    scope.spawn(move || field_digests(subject, profile, group, &mut probe(group))),
                );
            }
        }
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    // Subjects in vocabulary order, each with its groups in order.
    let order: Vec<String> = matchers
        .subjects
        .iter()
        .map(|subject| subject.id.clone())
        .chain([REVIEW.to_owned()])
        .chain(
            fields
                .iter()
                .flat_map(|(subject, _)| [subject.clone(), refusal_subject(subject)]),
        )
        .collect();
    digests.sort_by_key(|digest| {
        (
            order.iter().position(|s| *s == digest.subject).unwrap(),
            digest.group,
        )
    });
    digests
}

fn digests_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(COVERAGE)
        .join("behaviour.txt")
}

fn log_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(COVERAGE)
        .join("behaviour-changes.txt")
}

const HEADER: &str = "\
# Behaviour digests under u18.0.0-e18.0-cldr49-r1: SUBJECT GROUP LINES SHA256.
# text-policy/tests/behaviour_digests.rs defines them and how to update this file;
# behaviour-changes.txt gives the reason for each.
";

fn committed() -> Vec<Digest> {
    let text = std::fs::read_to_string(digests_path()).unwrap();
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields.len(), 4, "malformed digest line {line:?}");
            let group = Group::ALL
                .into_iter()
                .find(|group| group.name() == fields[1])
                .unwrap_or_else(|| panic!("unknown group in {line:?}"));
            Digest {
                subject: fields[0].to_owned(),
                group,
                lines: fields[2].parse().unwrap(),
                hex: fields[3].to_owned(),
            }
        })
        .collect()
}

/// Every committed digest needs a log line naming its subject, group and first 12 hex digits.
fn unexplained(digests: &[Digest]) -> Vec<String> {
    let log = std::fs::read_to_string(log_path()).unwrap();
    let mut explained: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for line in log.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut words = line.split(' ');
        let subject = words.next().unwrap();
        let mut reason = false;
        for word in words {
            match word.split_once('=') {
                Some((group, prefix))
                    if !reason
                        && prefix.len() == 12
                        && Group::ALL.iter().any(|g| g.name() == group) =>
                {
                    explained
                        .entry((subject.to_owned(), group.to_owned()))
                        .or_default()
                        .push(prefix.to_owned());
                }
                _ => reason = true,
            }
        }
        assert!(reason, "log line without a reason: {line:?}");
    }
    digests
        .iter()
        .filter(|digest| {
            !explained
                .get(&(digest.subject.clone(), digest.group.name().to_owned()))
                .is_some_and(|prefixes| prefixes.iter().any(|p| digest.hex.starts_with(p)))
        })
        .map(|digest| {
            format!(
                "{} {}={} REASON",
                digest.subject,
                digest.group.name(),
                &digest.hex[..12]
            )
        })
        .collect()
}

fn diff_digests(fresh: &[Digest], expected: &[&Digest]) -> Vec<String> {
    let mut differences = Vec::new();
    for digest in fresh {
        match expected
            .iter()
            .find(|e| e.subject == digest.subject && e.group == digest.group)
        {
            Some(old) if old.hex == digest.hex && old.lines == digest.lines => {}
            Some(old) => differences.push(format!(
                "{} {}: committed {} lines {}, now {} lines {}",
                digest.subject,
                digest.group.name(),
                old.lines,
                &old.hex[..12],
                digest.lines,
                &digest.hex[..12]
            )),
            None => differences.push(format!("{} not committed", digest.line())),
        }
    }
    for old in expected {
        if !fresh
            .iter()
            .any(|d| d.subject == old.subject && d.group == old.group)
        {
            differences.push(format!("{} committed but no longer computed", old.line()));
        }
    }
    differences
}

/// Compare freshly computed digests of `groups` with the committed ones, or write them.
fn check(groups: &[Group]) {
    let fresh = compute(groups);
    if std::env::var_os("TEXT_POLICY_WRITE_DIGESTS").is_some() {
        // Only the run with every group writes the file.
        if groups != Group::ALL {
            return;
        }
        let mut text = String::from(HEADER);
        for digest in &fresh {
            text.push_str(&digest.line());
            text.push('\n');
        }
        std::fs::write(digests_path(), text).unwrap();
        let missing = unexplained(&fresh);
        assert!(
            missing.is_empty(),
            "wrote {DIGESTS_FILE}; add these lines to {LOG_FILE}, each with its reason:\n{}",
            missing.join("\n")
        );
        return;
    }
    let committed = committed();
    let expected: Vec<&Digest> = committed
        .iter()
        .filter(|digest| groups.contains(&digest.group))
        .collect();
    let differences = diff_digests(&fresh, &expected);
    assert!(
        differences.is_empty(),
        "behaviour digests differ from {DIGESTS_FILE}:\n{}\n\
         If the change is intended, regenerate the file with\n  \
         TEXT_POLICY_WRITE_DIGESTS=1 cargo test --release -p text-policy --test behaviour_digests \
         -- --ignored\n\
         and give each changed digest a line in {LOG_FILE}.",
        differences.join("\n"),
    );
    let missing = unexplained(&committed);
    assert!(
        missing.is_empty(),
        "digests without a line in {LOG_FILE}; add each with its reason:\n{}",
        missing.join("\n")
    );
}

#[test]
fn digest_comparison_rejects_drift_and_unexplained_entries() {
    let base = Digest {
        subject: "rule/synthetic@1".to_owned(),
        group: Group::Scalars,
        lines: 10,
        hex: "0".repeat(64),
    };
    let changed = Digest {
        hex: "1".repeat(64),
        ..base.clone()
    };
    let extra = Digest {
        subject: "rule/extra@1".to_owned(),
        ..base.clone()
    };
    assert!(diff_digests(std::slice::from_ref(&base), &[&base]).is_empty());
    let drift = diff_digests(std::slice::from_ref(&changed), &[&base]);
    assert!(
        drift
            .iter()
            .any(|line| line.contains("committed") && line.contains("now")),
        "expected drift message, got {drift:?}"
    );
    let missing = diff_digests(std::slice::from_ref(&extra), &[&base]);
    assert!(
        missing.iter().any(|line| line.contains("not committed")),
        "expected missing message, got {missing:?}"
    );
    let stale = diff_digests(&[], &[&base]);
    assert!(
        stale
            .iter()
            .any(|line| line.contains("committed but no longer computed")),
        "expected stale message, got {stale:?}"
    );
    let unlogged = unexplained(&[base]);
    assert_eq!(unlogged.len(), 1);
    assert!(unlogged[0].contains("rule/synthetic@1"));
}

#[test]
fn behaviour_digests() {
    check(&[Group::Scalars, Group::Texts, Group::Spellings]);
}

#[test]
#[ignore = "about 12 seconds in release; scripts/gate.sh --full runs it"]
fn behaviour_digests_with_contexts() {
    check(&Group::ALL);
}
