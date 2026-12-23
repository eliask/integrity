//! Reports: the output buffer and its cap, the head every report starts with, the one way a
//! report longer than the cap is cut, and the reports of inspect, measure, a policy check,
//! terminal and compare.

use std::ffi::OsStr;
use std::fmt::{self, Write};
use std::io;

use text_policy::inspection::{CharacterInfo, Inspection};
use text_policy::{
    Accepted, Admission, Attribution, BomMode, CheckPoint, Counts, Direction, Edition,
    EncodingFailure, LimitBounds, Location, MatchKind, OffsetUnit, OperationError, Policy, Reason,
    Refused, Repair, Resource, RuleId, Subject, Unit, Violation, escape,
};

use super::records::{self, Style};
use super::{Args, Check, Status, names};

/// The version of the JSON report format.
const SCHEMA: u32 = 7;

/// A report under construction, never longer than its cap.
pub(super) struct Output {
    text: String,
    cap: usize,
    /// Set when a write would pass the cap.
    exhausted: bool,
}

impl Output {
    pub(super) const fn new(cap: usize) -> Self {
        Self {
            text: String::new(),
            cap,
            exhausted: false,
        }
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    fn clear(&mut self) {
        self.text.clear();
        self.exhausted = false;
    }

    /// Replace the report with `text`, whatever the cap: for the one report too small to cut.
    fn replace_uncapped(&mut self, text: &str) {
        self.clear();
        self.text.push_str(text);
    }
}

impl Write for Output {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if s.len() > self.cap.saturating_sub(self.text.len()) {
            self.exhausted = true;
            return Err(fmt::Error);
        }
        self.text.try_reserve(s.len()).map_err(|_| fmt::Error)?;
        self.text.push_str(s);
        Ok(())
    }
}

/// What a report leaves out to fit the output cap. A full report keeps everything. A cut one
/// leaves out every optional field (texts, the policy's decoded rules, edition metadata) and
/// lists at most `items` entries of each list beyond the entries it must keep.
#[derive(Clone, Copy)]
pub(super) struct Cut {
    detail: bool,
    items: usize,
}

impl Cut {
    const FULL: Self = Self {
        detail: true,
        items: usize::MAX,
    };

    /// Whether optional fields are written.
    pub(super) const fn detail(self) -> bool {
        self.detail
    }

    /// How many of a list's `available` entries to write: `listed`, the entries the request asks
    /// for, within this cut, but never fewer than the `mandatory` first entries.
    pub(super) fn keep(self, available: usize, listed: usize, mandatory: usize) -> usize {
        available.min(mandatory.max(listed.min(self.items)))
    }
}

/// The start of a report: the operation, the policy or target it ran, and its outcome.
#[derive(Clone, Copy)]
pub(super) struct Head<'a> {
    /// The JSON `operation`: `inspect`, `measure`, `anatomy`, `explain`, `admit`, `compare` or
    /// `target`.
    operation: &'static str,
    /// The JSON `label`: what a policy check or target checked, such as `prose@1`, `Custom` or
    /// `code-bidi`.
    label: Option<&'a str>,
    /// The first word of the human headline.
    name: &'a str,
    pub(super) status: Status,
    /// The input a stopped report is about, with its JSON key: the one over the input cap.
    pub(super) subject: Option<(&'a str, &'a OsStr)>,
}

impl<'a> Head<'a> {
    /// An operation without a label, named by its operation.
    pub(super) const fn plain(operation: &'static str, status: Status) -> Self {
        Self {
            operation,
            label: None,
            name: operation,
            status,
            subject: None,
        }
    }

    /// An operation named by its label: a policy check or a target.
    pub(super) const fn labelled(operation: &'static str, label: &'a str, status: Status) -> Self {
        Self {
            operation,
            label: Some(label),
            name: label,
            status,
            subject: None,
        }
    }

    /// `explain`, which names the policy's label in its policy line.
    pub(super) const fn explain(label: &'a str, status: Status) -> Self {
        Self {
            operation: "explain",
            label: Some(label),
            name: "explain",
            status,
            subject: None,
        }
    }

    pub(super) const fn with_status(self, status: Status) -> Self {
        Self { status, ..self }
    }

    pub(super) const fn with_subject(self, subject: (&'a str, &'a OsStr)) -> Self {
        Self {
            subject: Some(subject),
            ..self
        }
    }

    /// The first word of the human headline.
    pub(super) const fn name(&self) -> &'a str {
        self.name
    }
}

/// Write a report of `head`, its input `paths` and what `body` writes after them, within the
/// output cap, and return the status it reports.
///
/// A report longer than the cap is cut: first every optional field goes, then list entries
/// beyond those that must stay, and the report says it was cut. When even the mandatory parts
/// do not fit, the result is the output capacity error instead; when that does not fit either,
/// its headline goes to standard error.
pub(super) fn report(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    paths: &[(&str, &OsStr)],
    body: impl Fn(&mut Output, Cut) -> fmt::Result,
) -> Result<Status, (u8, String)> {
    // `None` writes the head and paths alone.
    let attempt = |out: &mut Output, head: Head<'_>, cut: Option<Cut>| {
        out.clear();
        let marked = cut.is_some_and(|cut| !cut.detail);
        let written = write_head(out, args, head, marked)
            .and_then(|()| write_paths(out, args, paths))
            .and_then(|()| match cut {
                Some(cut) => body(out, cut),
                None if args.json => Ok(()),
                None => out.write_char('\n'),
            })
            .and_then(|()| write_end(out, args, marked));
        match written {
            Ok(()) => Ok(true),
            Err(_) if out.exhausted => Ok(false),
            Err(_) => Err((2, "cannot write output (allocation failed)".to_owned())),
        }
    };
    let cut = |items| {
        Some(Cut {
            detail: false,
            items,
        })
    };
    if attempt(out, head, Some(Cut::FULL))? || attempt(out, head, cut(usize::MAX))? {
        return Ok(head.status);
    }
    if attempt(out, head, cut(0))? {
        // The most entries that fit: double until a cut no longer fits, then halve the gap. The
        // doubling ends, since a cut keeping every entry did not fit.
        let (mut fits, mut over) = (0, 1);
        while attempt(out, head, cut(over))? {
            fits = over;
            over = over.saturating_mul(2);
        }
        while over - fits > 1 {
            let middle = fits + (over - fits) / 2;
            if attempt(out, head, cut(middle))? {
                fits = middle;
            } else {
                over = middle;
            }
        }
        attempt(out, head, cut(fits))?;
        return Ok(head.status);
    }
    let status = Status::Stopped(OperationError::Capacity {
        resource: Resource::Output,
        limit: u64::try_from(out.cap).unwrap_or(u64::MAX),
    });
    let stopped = head.with_status(status);
    if !attempt(out, stopped, None)? {
        let mut line = String::new();
        if args.json {
            // A program reading JSON always gets a document: the error alone, past the cap.
            let _ = write!(
                line,
                "{{\"schema\":{SCHEMA},\"operation\":\"{}\",\"outcome\":\"{}\"",
                stopped.operation,
                status.outcome_id()
            )
            .and_then(|()| json_error(&mut line, error_of(status)))
            .and_then(|()| line.write_str("}\n"));
            out.replace_uncapped(&line);
        } else {
            out.clear();
            let _ = write!(line, "{}: ", stopped.name).and_then(|()| verdict(&mut line, stopped));
            super::warn(line);
        }
    }
    Ok(status)
}

/// The error of a stopped status.
const fn error_of(status: Status) -> OperationError {
    match status {
        Status::Stopped(error) => error,
        _ => OperationError::Internal,
    }
}

/// Report an operation that gave no result: its headline, and in JSON its error, limit and
/// input paths.
pub(super) fn stopped(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    paths: &[(&str, &OsStr)],
) -> Result<Status, (u8, String)> {
    report(out, args, head, paths, |out, _| {
        if args.json {
            Ok(())
        } else {
            out.write_char('\n')
        }
    })
}

fn write_head(out: &mut Output, args: &Args, head: Head<'_>, cut: bool) -> fmt::Result {
    if !args.json {
        write!(out, "{}: ", head.name)?;
        return verdict(out, head);
    }
    write!(
        out,
        "{{\"schema\":{SCHEMA},\"operation\":\"{}\"",
        head.operation
    )?;
    if let Some(label) = head.label {
        out.write_str(",\"label\":")?;
        records::string(out, label, true)?;
    }
    write!(out, ",\"outcome\":\"{}\"", head.status.outcome_id())?;
    if let Status::Stopped(error) = head.status {
        json_error(out, error)?;
    }
    if cut {
        out.write_str(",\"cut\":true")?;
    }
    Ok(())
}

/// Each input name as a JSON string. A name that is not UTF-8 is written lossily, with U+FFFD
/// for each malformed sequence, and its exact bytes follow in hex as `KEY_bytes_hex`.
fn write_paths(out: &mut Output, args: &Args, paths: &[(&str, &OsStr)]) -> fmt::Result {
    if args.json {
        for (key, path) in paths {
            write!(out, ",\"{key}\":")?;
            let bytes = path.as_encoded_bytes();
            records::string(out, &String::from_utf8_lossy(bytes), true)?;
            if std::str::from_utf8(bytes).is_err() {
                write!(out, ",\"{key}_bytes_hex\":\"")?;
                for byte in bytes {
                    write!(out, "{byte:02x}")?;
                }
                out.write_char('"')?;
            }
        }
    }
    Ok(())
}

fn write_end(out: &mut Output, args: &Args, cut: bool) -> fmt::Result {
    if args.json {
        out.write_str("}\n")
    } else if cut {
        let cap = out.cap;
        writeln!(out, "  (report cut to the {cap}-byte output cap)")
    } else {
        Ok(())
    }
}

/// The human verdict of a report.
fn verdict(out: &mut impl Write, head: Head<'_>) -> fmt::Result {
    let explain = head.operation == "explain";
    let word = match head.status {
        Status::Pass => match head.operation {
            "inspect" | "measure" => "valid UTF-8",
            "compare" => "identical bytes",
            "anatomy" => "complete",
            "explain" => "PASS",
            _ => "pass",
        },
        Status::Refuse if explain => "REFUSE",
        Status::Refuse => "refused",
        Status::Different => "bytes differ",
        Status::Attention => "attention needed",
        Status::Invalid if head.operation == "anatomy" => "decode failed",
        Status::Invalid => "malformed UTF-8",
        Status::Stopped(error) => {
            let word = match (error, explain) {
                (OperationError::InputTooLarge { .. }, false) => "not evaluated",
                (OperationError::InputTooLarge { .. }, true) => "NOT EVALUATED",
                (_, false) => "stopped",
                (_, true) => "STOPPED",
            };
            write!(out, "{word} (")?;
            match (error, head.subject) {
                (OperationError::InputTooLarge { limit }, Some((key, path))) => {
                    if key != "path" {
                        write!(out, "{key} ")?;
                    }
                    if path == "-" {
                        out.write_str("standard input")?;
                    } else {
                        out.write_str(&super::quote(path))?;
                    }
                    write!(
                        out,
                        " is longer than the {limit}-byte input cap; to check it, raise the cap \
                         with --input-bytes N"
                    )?;
                }
                (OperationError::InputTooLarge { limit }, None) => {
                    write!(out, "input longer than the {limit}-byte input cap")?;
                }
                (other, _) => write!(out, "{other}")?,
            }
            return out.write_char(')');
        }
    };
    out.write_str(word)
}

/// The JSON outcome of an operation that gave no result: `not-evaluated` for an input over its
/// cap, otherwise `stopped`.
pub(super) const fn stop_outcome(error: OperationError) -> &'static str {
    match error {
        OperationError::InputTooLarge { .. } => "not-evaluated",
        _ => "stopped",
    }
}

/// The JSON identifier of an operation error.
pub(super) const fn error_id(error: OperationError) -> &'static str {
    match error {
        OperationError::InputTooLarge { .. } => "input_too_large",
        OperationError::Capacity {
            resource: Resource::Output,
            ..
        } => "output_capacity",
        OperationError::Capacity {
            resource: Resource::Storage,
            ..
        } => "storage_capacity",
        OperationError::AllocationFailed => "allocation_failed",
        OperationError::Internal => "internal",
        _ => "unknown",
    }
}

/// The `"error"` and `"limit"` fields of a JSON report that gave no result. An input over its
/// cap needs no error: its outcome is `not-evaluated`.
pub(super) fn json_error(out: &mut (impl Write + ?Sized), error: OperationError) -> fmt::Result {
    if !matches!(error, OperationError::InputTooLarge { .. }) {
        write!(out, ",\"error\":\"{}\"", error_id(error))?;
    }
    match error {
        OperationError::InputTooLarge { limit } | OperationError::Capacity { limit, .. } => {
            write!(out, ",\"limit\":{limit}")
        }
        _ => Ok(()),
    }
}

/// Run a formatting writer against an I/O stream.
pub(super) fn to_io(
    out: &mut impl io::Write,
    write: impl FnOnce(&mut dyn Write) -> fmt::Result,
) -> io::Result<()> {
    struct Adapter<'a, W> {
        out: &'a mut W,
        error: Option<io::Error>,
    }
    impl<W: io::Write> Write for Adapter<'_, W> {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            self.out.write_all(s.as_bytes()).map_err(|error| {
                self.error = Some(error);
                fmt::Error
            })
        }
    }
    let mut adapter = Adapter { out, error: None };
    write(&mut adapter).map_err(|fmt::Error| {
        adapter
            .error
            .take()
            .unwrap_or_else(|| io::Error::other("formatting failed"))
    })
}

/// The plural ending for `count` things.
pub(super) fn s(count: impl TryInto<u64>) -> &'static str {
    if count.try_into().ok() == Some(1) {
        ""
    } else {
        "s"
    }
}

pub(super) fn human_counts(out: &mut impl Write, counts: &Counts) -> fmt::Result {
    write!(
        out,
        "{} byte{}, {} scalar{}, {} UTF-16 unit{}, {} grapheme cluster{}",
        counts.bytes,
        s(counts.bytes),
        counts.scalars,
        s(counts.scalars),
        counts.utf16_units,
        s(counts.utf16_units),
        counts.graphemes,
        s(counts.graphemes)
    )
}

/// Bytes as a JSON string in the escaped notation of the human report, which shows malformed
/// bytes too: `\u{202E}`, `\xFF`.
pub(super) fn json_escaped(out: &mut impl Write, bytes: &[u8]) -> fmt::Result {
    struct Quoted<'a, W>(&'a mut W);
    impl<W: Write> Write for Quoted<'_, W> {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            for c in s.chars() {
                if matches!(c, '"' | '\\') {
                    self.0.write_char('\\')?;
                }
                self.0.write_char(c)?;
            }
            Ok(())
        }
    }
    out.write_char('"')?;
    write!(Quoted(out), "{}", escape(bytes))?;
    out.write_char('"')
}

/// `,"KEY":"..."`: source bytes in the escaped notation.
pub(super) fn json_source(out: &mut impl Write, key: &str, bytes: &[u8]) -> fmt::Result {
    write!(out, ",\"{key}\":")?;
    json_escaped(out, bytes)
}

pub(super) fn comma(out: &mut impl Write, i: usize) -> fmt::Result {
    if i > 0 { out.write_char(',') } else { Ok(()) }
}

/// `,"edition":"ID"` and, as optional detail, its digest and data versions.
pub(super) fn json_edition(out: &mut impl Write, edition: Edition, cut: Cut) -> fmt::Result {
    write!(out, ",\"edition\":\"{}\"", edition.id())?;
    if cut.detail() {
        write!(
            out,
            ",\"edition_digest\":\"{}\",\"unicode\":\"{}\",\"emoji\":\"{}\",\"cldr\":\"{}\"",
            edition.digest(),
            edition.unicode_version(),
            edition.emoji_version(),
            edition.cldr_version()
        )?;
    }
    Ok(())
}

/// The label a reader sees for a policy: the preset whose rules it has exactly, or `Custom`.
pub(super) fn policy_label(policy: &Policy) -> &'static str {
    policy.preset().map_or("Custom", |preset| preset.as_str())
}

/// `,"policy":{"edition":"ID","policy_string":"tp1:..."}`, with the edition's data versions and
/// the decoded repertoire, rules, limits and BOM handling as optional detail.
fn json_policy(out: &mut impl Write, policy: &Policy, cut: Cut) -> fmt::Result {
    let ed = policy.edition();
    write!(
        out,
        ",\"policy\":{{\"edition\":\"{}\",\"policy_string\":",
        ed.id()
    )?;
    records::string(out, policy.as_str(), true)?;
    if cut.detail() {
        write!(
            out,
            ",\"semantics\":\"core@1\",\"edition_digest\":\"{}\",\"unicode\":\"{}\",\"emoji\":\"{}\",\"cldr\":\"{}\",\"repertoire\":",
            ed.digest(),
            ed.unicode_version(),
            ed.emoji_version(),
            ed.cldr_version()
        )?;
        if let Some(packs) = policy.repertoire().pack_set() {
            out.write_str("{\"mode\":\"packs\",\"packs\":[")?;
            for (i, pack) in packs.iter().enumerate() {
                comma(out, i)?;
                write!(out, "\"{}\"", pack.as_str())?;
            }
            out.write_str("]}")?;
        } else {
            out.write_str("{\"mode\":\"unrestricted\"}")?;
        }
        out.write_str(",\"rules\":[")?;
        for (i, (rule, action)) in policy.rules().enumerate() {
            comma(out, i)?;
            write!(
                out,
                "{{\"id\":\"{}\",\"action\":\"{}\"}}",
                rule.as_str(),
                action.as_str()
            )?;
        }
        out.write_str("],\"limits\":[")?;
        for (i, (unit, bounds)) in policy_limits(policy).enumerate() {
            comma(out, i)?;
            write!(out, "{{\"unit\":\"{}\",\"min\":", unit.id())?;
            match bounds.min {
                Some(min) => write!(out, "{min}")?,
                None => out.write_str("null")?,
            }
            out.write_str(",\"max\":")?;
            match bounds.max {
                Some(max) => write!(out, "{max}")?,
                None => out.write_str("null")?,
            }
            out.write_char('}')?;
        }
        write!(out, "],\"bom\":\"{}\"", policy.bom().as_str())?;
    }
    out.write_char('}')
}

/// The units the policy bounds, in unit order.
fn policy_limits(policy: &Policy) -> impl Iterator<Item = (Unit, LimitBounds)> + '_ {
    [
        Unit::Bytes,
        Unit::Scalars,
        Unit::Utf16Units,
        Unit::Graphemes,
    ]
    .into_iter()
    .map(|unit| (unit, policy.limit(unit)))
    .filter(|(_, bounds)| !bounds.is_empty())
}

/// The policy of a human report: label, repertoire, edition, limits and BOM handling.
pub(super) fn write_policy_human(out: &mut impl Write, policy: &Policy) -> fmt::Result {
    write!(out, " | {} (", policy_label(policy))?;
    if let Some(packs) = policy.repertoire().pack_set() {
        for (i, pack) in packs.iter().enumerate() {
            comma(out, i)?;
            out.write_str(pack.as_str())?;
        }
    } else {
        out.write_str("unrestricted")?;
    }
    write!(out, ") | {}", policy.edition().id())?;
    for (unit, bounds) in policy_limits(policy) {
        write!(out, " | {} ", unit.id())?;
        if let Some(min) = bounds.min {
            write!(out, "{min}")?;
        }
        out.write_str("..")?;
        if let Some(max) = bounds.max {
            write!(out, "{max}")?;
        }
    }
    if policy.bom() == BomMode::StripEncodedSignature {
        out.write_str(" | strips a byte-order mark")?;
    }
    Ok(())
}

/// What a reason says, naming a scalar with its code point and explaining the context rules of
/// `invisibles@1`, `nonstandard-separators@1` and the repertoire.
pub(super) struct ReasonText<'a>(pub(super) &'a Reason, pub(super) Edition);

impl fmt::Display for ReasonText<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, rule, kind) = match *self.0 {
            Reason::Rule { id, kind } => (id.as_str(), Some(id), kind),
            Reason::OutsideRepertoire { kind } => ("repertoire@1", None, kind),
            ref other => return write!(out, "{}", other.describe(self.1)),
        };
        let invisibles = rule == Some(RuleId::INVISIBLES_V1);
        write!(out, "{name} matched ")?;
        if kind == MatchKind::TagPayload {
            return out.write_str(if invisibles {
                "tag payload outside a valid flag that covers the whole grapheme cluster"
            } else {
                "tag payload outside a flag or legacy language tag"
            });
        }
        if let Some(scalar) = kind.scalar() {
            let tag = match kind {
                MatchKind::StyledCompatibility { tag, .. } => Some(tag),
                _ => None,
            };
            let cp = u32::from(scalar);
            match (names::opt_name(self.1, scalar), tag) {
                (Some(sname), Some(tag)) => write!(out, "{sname} (U+{cp:04X}, {})", tag.name())?,
                (Some(sname), None) => write!(out, "{sname} (U+{cp:04X})")?,
                (None, Some(tag)) => write!(out, "U+{cp:04X} ({})", tag.name())?,
                (None, None) => write!(out, "U+{cp:04X}")?,
            }
        } else {
            out.write_str(&kind.label(self.1))?;
        }
        match kind {
            MatchKind::OutsideRepertoire { .. } => {
                out.write_str(" outside the selected repertoire")?;
            }
            MatchKind::IdeographicSpaceContext => {
                out.write_str(" without an adjacent CJK letter or listed CJK punctuation")?;
            }
            MatchKind::Scalar {
                scalar: scalar @ ('\u{200C}' | '\u{200D}'),
                ..
            } if invisibles => {
                out.write_str(concat!(
                    " (requires a listed emoji spelling covering the whole grapheme cluster",
                    " or an immediately preceding character with Canonical_Combining_Class=Virama (9)",
                ))?;
                if scalar == '\u{200C}' {
                    out.write_str(concat!(
                        " or letters of one cursive script on both sides,",
                        " and no space, punctuation or end of text beside it",
                    ))?;
                }
                out.write_char(')')?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// The unit of original locations, as a reader names it.
pub(super) const fn unit_words(unit: OffsetUnit) -> &'static str {
    match unit {
        OffsetUnit::Utf16Units => "UTF-16 units",
        _ => "bytes",
    }
}

/// Where a violation is: `bytes 2..5`, `bytes 3..4, 7..9`, `bytes 0..7 (covering)` or
/// `the whole text`.
pub(super) fn human_location(
    out: &mut impl Write,
    unit: OffsetUnit,
    location: &Location<'_>,
) -> fmt::Result {
    match location {
        Location::Exact(span) => write!(out, "{} {}..{}", unit_words(unit), span.start, span.end),
        Location::Disjoint(spans) => {
            out.write_str(unit_words(unit))?;
            for (i, span) in spans.iter().enumerate() {
                let sep = if i == 0 { " " } else { ", " };
                write!(out, "{sep}{}..{}", span.start, span.end)?;
            }
            Ok(())
        }
        Location::Covering(span) => write!(
            out,
            "{} {}..{} (covering)",
            unit_words(unit),
            span.start,
            span.end
        ),
        Location::WholeField => out.write_str("the whole text"),
    }
}

/// Where a repair's original source is.
fn human_attribution(
    out: &mut impl Write,
    unit: OffsetUnit,
    source: &Attribution<'_>,
) -> fmt::Result {
    match source {
        Attribution::Exact(span) => human_location(out, unit, &Location::Exact(span.clone())),
        Attribution::Covering(span) => human_location(out, unit, &Location::Covering(span.clone())),
        Attribution::Disjoint(spans) => human_location(out, unit, &Location::Disjoint(*spans)),
    }
}

/// The stage of admission, as a reader names it.
pub(super) fn stage_words(out: &mut impl Write, at: CheckPoint) -> fmt::Result {
    match at {
        CheckPoint::Ingress => out.write_str("ingress"),
        CheckPoint::Repair(rule) => write!(out, "the {rule} repair"),
        CheckPoint::Candidate => out.write_str("the candidate check"),
        CheckPoint::Output => out.write_str("the output check"),
        _ => out.write_str("an unknown stage"),
    }
}

fn subject_words(out: &mut impl Write, subject: Subject) -> fmt::Result {
    match subject {
        Subject::Rule(rule) => out.write_str(rule.as_str()),
        Subject::Repertoire => out.write_str("repertoire@1"),
        Subject::Limit {
            unit,
            direction: Direction::Min,
        } => write!(out, "{} minimum", unit.id()),
        Subject::Limit { unit, .. } => write!(out, "{} maximum", unit.id()),
        Subject::Encoding => out.write_str("encoding"),
        _ => out.write_str("unknown"),
    }
}

/// `the candidate check: 2 violations (controls@1 1; bidi-controls@1 1)`: where admission
/// failed, and the exact count of violations per subject. A length limit gives the measured
/// length and the bound instead, `graphemes: 31, maximum 20`, since it counts once.
pub(super) fn human_refusal_counts(out: &mut impl Write, refused: &Refused) -> fmt::Result {
    stage_words(out, refused.at())?;
    write!(
        out,
        ": {} violation{} (",
        refused.total(),
        s(refused.total())
    )?;
    for (i, (subject, count)) in refused.counts().enumerate() {
        if i > 0 {
            out.write_str("; ")?;
        }
        let Subject::Limit { unit, direction } = subject else {
            subject_words(out, subject)?;
            write!(out, " {count}")?;
            continue;
        };
        let bound = match direction {
            Direction::Min => "minimum",
            _ => "maximum",
        };
        let measured =
            refused
                .violations()
                .iter()
                .find_map(|violation| match *violation.reason() {
                    Reason::Limit {
                        unit: found,
                        direction: way,
                        bound,
                        actual,
                    } if found == unit && way == direction => Some((actual, bound)),
                    _ => None,
                });
        match measured {
            Some((actual, limit)) => write!(out, "{}: {actual}, {bound} {limit}", unit.id())?,
            None => write!(out, "{}: outside the {bound}", unit.id())?,
        }
    }
    out.write_char(')')
}

/// ` (REASON at LOCATION)`: the first violation, for a headline.
pub(super) fn human_first_violation(
    out: &mut impl Write,
    edition: Edition,
    refused: &Refused,
) -> fmt::Result {
    let Some(first) = refused.violations().first() else {
        return Ok(());
    };
    write!(out, " ({}", ReasonText(first.reason(), edition))?;
    if !matches!(first.location(), Location::WholeField) {
        out.write_str(" at ")?;
        human_location(out, refused.ingress().offset_unit(), &first.location())?;
    }
    out.write_char(')')
}

fn human_violation(
    out: &mut impl Write,
    edition: Edition,
    unit: OffsetUnit,
    violation: &Violation,
) -> fmt::Result {
    out.write_str("  ")?;
    human_location(out, unit, &violation.location())?;
    writeln!(out, "  {}", ReasonText(violation.reason(), edition))
}

/// `  N further ITEMs not listed`, when `shown` of `total` were listed.
pub(super) fn further(out: &mut impl Write, shown: usize, total: u64, item: &str) -> fmt::Result {
    let rest = total.saturating_sub(u64::try_from(shown).unwrap_or(u64::MAX));
    if rest > 0 {
        writeln!(out, "  {rest} further {item}{} not listed", s(rest))?;
    }
    Ok(())
}

/// [`further`] for the violations of a refusal, `shown` of them listed where `requested` were
/// asked for. When a refusal keeps fewer than were asked for, its ceiling is the reason.
pub(super) fn further_violations(
    out: &mut impl Write,
    shown: usize,
    refused: &Refused,
    requested: usize,
) -> fmt::Result {
    let rest = refused
        .total()
        .saturating_sub(u64::try_from(shown).unwrap_or(u64::MAX));
    if rest == 0 {
        return Ok(());
    }
    write!(out, "  {rest} further violation{} not listed", s(rest))?;
    if shown == refused.violations().len() && requested > shown {
        write!(
            out,
            " (a refusal keeps its first {})",
            text_policy::WITNESSES
        )?;
    }
    out.write_char('\n')
}

/// `  looks like UTF-16LE (byte-order mark); ...` for input that starts with a UTF-16 byte-order
/// mark, which only anatomy and explain decode.
pub(super) fn utf16_hint(out: &mut impl Write, input: &[u8]) -> fmt::Result {
    let (name, id) = match input {
        [0xFF, 0xFE, ..] => ("UTF-16LE", "utf16le"),
        [0xFE, 0xFF, ..] => ("UTF-16BE", "utf16be"),
        _ => return Ok(()),
    };
    writeln!(
        out,
        "  looks like {name} (byte-order mark); use anatomy or explain with --encoding {id}"
    )
}

/// The refused value at the failing stage, which `--detail` asks for. It is never accepted text.
pub(super) fn human_diagnostic(out: &mut impl Write, refused: &Refused) -> fmt::Result {
    if let Some(diagnostic) = refused.diagnostic() {
        out.write_str("  Refused value at ")?;
        stage_words(out, diagnostic.at())?;
        writeln!(out, "  {}", escape(diagnostic.text().as_bytes()))?;
    }
    Ok(())
}

fn human_repair(out: &mut impl Write, unit: OffsetUnit, record: Repair<'_>) -> fmt::Result {
    out.write_str("  ")?;
    human_attribution(out, unit, &record.source())?;
    write!(
        out,
        "  {} -> \"{}\"",
        record.rule().as_str(),
        escape(record.replacement().as_bytes()),
    )?;
    if let Some(impact) = record.rule().repair_impact() {
        write!(out, " ({})", records::impact_id(impact))?;
    }
    out.write_char('\n')
}

/// The JSON fields of an admission: the policy, then the number of repairs and the accepted
/// record, or the ingress and the refusal. With `output`, the accepted text follows as optional
/// detail.
pub(super) fn json_admission(
    out: &mut impl Write,
    args: &Args,
    cut: Cut,
    policy: &Policy,
    admission: &Admission<'_>,
    output: bool,
) -> fmt::Result {
    let style = Style {
        edition: policy.edition(),
        ascii: true,
    };
    json_policy(out, policy, cut)?;
    match admission {
        Admission::Pass(accepted) => {
            let repairs = accepted.repairs().len();
            write!(out, ",\"repair_count\":{repairs},\"accepted\":")?;
            let kept = cut.keep(repairs, args.findings_cap, 0);
            records::accepted_kept(out, style, accepted, kept)?;
            if output && cut.detail() {
                out.write_str(",\"output\":")?;
                records::string(out, accepted.as_str(), true)?;
            }
        }
        Admission::Refuse(refused) => {
            out.write_str(",\"ingress\":")?;
            records::ingress(out, refused.ingress())?;
            out.write_str(",\"refusal\":")?;
            let kept = cut.keep(refused.violations().len(), args.findings_cap, 1);
            records::refusal_kept(out, style, refused, kept, cut.detail())?;
        }
    }
    Ok(())
}

/// The report of a policy check or of `target code-bidi`.
pub(super) fn admission(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    file: &OsStr,
    input: &[u8],
    policy: &Policy,
    admission: &Admission<'_>,
) -> Result<Status, (u8, String)> {
    let edition = policy.edition();
    report(out, args, head, &[("path", file)], |out, cut| {
        if args.json {
            json_admission(out, args, cut, policy, admission, args.detail)?;
            if args.detail && cut.detail() {
                json_source(out, "source", input)?;
            }
            return Ok(());
        }
        match admission {
            Admission::Pass(accepted) => human_pass(out, args, cut, edition, accepted)?,
            Admission::Refuse(refused) => {
                human_first_violation(out, edition, refused)?;
                writeln!(out, " | edition {}", edition.id())?;
                if refused.at() == CheckPoint::Ingress {
                    utf16_hint(out, input)?;
                }
                out.write_str("  Refused at ")?;
                human_refusal_counts(out, refused)?;
                out.write_char('\n')?;
                if args.detail {
                    let unit = refused.ingress().offset_unit();
                    let violations = refused.violations();
                    let kept = cut.keep(violations.len(), args.findings_cap, 0);
                    for violation in violations.iter().take(kept) {
                        human_violation(out, edition, unit, violation)?;
                    }
                    further_violations(out, kept, refused, args.findings_cap)?;
                }
                if args.detail && cut.detail() {
                    human_diagnostic(out, refused)?;
                }
            }
        }
        if args.detail && cut.detail() {
            writeln!(out, "  Source {}  {}", super::quote(file), escape(input))?;
            if let Admission::Pass(accepted) = admission {
                writeln!(out, "  Output  {}", escape(accepted.as_str().as_bytes()))?;
            }
        }
        Ok(())
    })
}

fn human_pass(
    out: &mut Output,
    args: &Args,
    cut: Cut,
    edition: Edition,
    accepted: &Accepted<'_>,
) -> fmt::Result {
    let repairs = accepted.repairs();
    out.write_str(" | output ")?;
    human_counts(out, accepted.counts())?;
    match repairs.len() {
        0 => out.write_str(" | no repairs")?,
        n => write!(out, " | {n} repair{}", s(n))?,
    }
    writeln!(out, " | edition {}", edition.id())?;
    let unit = accepted.ingress().offset_unit();
    let kept = cut.keep(repairs.len(), args.findings_cap, 0);
    for record in repairs.iter().take(kept) {
        human_repair(out, unit, record)?;
    }
    further(
        out,
        kept,
        u64::try_from(repairs.len()).unwrap_or(u64::MAX),
        "repair",
    )
}

/// The report of `inspect` or `measure`: an inspection, or the input's encoding failure.
pub(super) fn inspection(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    edition: Edition,
    file: &OsStr,
    input: &[u8],
    inspection: Result<&Inspection, &EncodingFailure>,
) -> Result<Status, (u8, String)> {
    let style = Style {
        edition,
        ascii: true,
    };
    let measure = head.operation == "measure";
    report(out, args, head, &[("path", file)], |out, cut| {
        if args.json {
            json_edition(out, edition, cut)?;
            match inspection {
                Ok(inspection) if measure => {
                    out.write_str(",\"counts\":")?;
                    records::counts(out, inspection.counts())?;
                }
                Ok(inspection) => {
                    out.write_str(",\"inspection\":")?;
                    let kept = cut.keep(usize::MAX, args.findings_cap, 0);
                    records::inspection_kept(out, style, inspection, kept)?;
                }
                Err(failure) => {
                    out.write_str(",\"failure\":{\"location\":")?;
                    records::location(out, &Location::Exact(failure.location()))?;
                    out.write_str(",\"reason\":")?;
                    records::reason(out, style, &Reason::InvalidEncoding(failure.kind()))?;
                    out.write_char('}')?;
                }
            }
            if args.detail && cut.detail() {
                json_source(out, "source", input)?;
            }
            return Ok(());
        }
        match inspection {
            Ok(inspection) => {
                out.write_str(" | input ")?;
                human_counts(out, inspection.counts())?;
                writeln!(out, " | edition {}", edition.id())?;
                if !measure {
                    let characters = inspection.characters();
                    let listed = if args.detail { args.findings_cap } else { 1 };
                    let kept = cut.keep(characters.items().len(), listed, 0);
                    let unit = inspection.ingress().offset_unit();
                    for character in characters.items().iter().take(kept) {
                        human_character(out, edition, unit, character)?;
                    }
                    further(out, kept, characters.total(), "character")?;
                }
            }
            Err(failure) => {
                let span = failure.location();
                writeln!(
                    out,
                    " ({} at bytes {}..{}) | edition {}",
                    failure.kind(),
                    span.start,
                    span.end,
                    edition.id()
                )?;
                if span.start == 0 {
                    utf16_hint(out, input)?;
                }
            }
        }
        if args.detail && cut.detail() {
            writeln!(out, "  Source {}  {}", super::quote(file), escape(input))?;
        }
        Ok(())
    })
}

/// `  bytes 2..5  RIGHT-TO-LEFT OVERRIDE (U+202E, Cf, Bidi_Control, ...)`
fn human_character(
    out: &mut impl Write,
    edition: Edition,
    unit: OffsetUnit,
    character: &CharacterInfo,
) -> fmt::Result {
    let span = character.location();
    let scalar = character.scalar();
    write!(
        out,
        "  {} {}..{}  {} (U+{:04X}",
        unit_words(unit),
        span.start,
        span.end,
        names::name(edition, scalar),
        u32::from(scalar)
    )?;
    for class in character.classes().iter() {
        write!(out, ", {}", class.name())?;
    }
    out.write_str(")\n")
}

/// The report of `target terminal`.
pub(super) fn terminal(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    edition: Edition,
    file: &OsStr,
    bytes: &[u8],
    check: &Check,
) -> Result<Status, (u8, String)> {
    let total = u64::try_from(check.findings.len() + check.omitted).unwrap_or(u64::MAX);
    report(out, args, head, &[("path", file)], |out, cut| {
        let kept = cut.keep(check.findings.len(), usize::MAX, 0);
        if args.json {
            let omitted = check.omitted + (check.findings.len() - kept);
            write!(
                out,
                ",\"edition\":\"{}\",\"rules_version\":{},\"scanned\":[0,{}],\"omitted_findings\":{omitted},\"findings\":[",
                edition.id(),
                super::terminal::RULES_VERSION,
                bytes.len(),
            )?;
            for (i, finding) in check.findings.iter().take(kept).enumerate() {
                comma(out, i)?;
                write!(
                    out,
                    "{{\"rule\":\"{}\",\"stage\":\"{}\",\"source\":",
                    finding.rule,
                    finding.stage.id()
                )?;
                match &finding.source {
                    Some(span) => write!(out, "[{},{}]", span.start, span.end)?,
                    None => out.write_str("null")?,
                }
                out.write_str(",\"message\":")?;
                records::string(out, &finding.message, true)?;
                out.write_char('}')?;
            }
            out.write_char(']')?;
            if args.detail && cut.detail() {
                json_source(out, "source", bytes)?;
            }
            return Ok(());
        }
        if let Some((rule, span)) = &check.deciding {
            write!(out, " ({rule}")?;
            if let Some(span) = span {
                write!(out, " at bytes {}..{}", span.start, span.end)?;
            }
            out.write_char(')')?;
        }
        writeln!(out, " | edition {}", edition.id())?;
        let listed = if args.detail { kept } else { kept.min(1) };
        for finding in check.findings.iter().take(listed) {
            write!(out, "  {}", finding.stage.id())?;
            if let Some(span) = &finding.source {
                write!(out, " bytes {}..{}", span.start, span.end)?;
            }
            writeln!(out, "  {}", escape(finding.message.as_bytes()))?;
        }
        further(out, listed, total, "finding")?;
        if args.detail && cut.detail() {
            writeln!(out, "  Source {}  {}", super::quote(file), escape(bytes))?;
        }
        Ok(())
    })
}

/// The report of `compare`.
#[allow(clippy::too_many_arguments)]
pub(super) fn compare(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    before: &OsStr,
    after: &OsStr,
    a: &[u8],
    b: &[u8],
    difference: Option<usize>,
) -> Result<Status, (u8, String)> {
    let paths = [("before", before), ("after", after)];
    report(out, args, head, &paths, |out, cut| {
        // Where one input is a prefix of the other, the shorter one ended there.
        let ended = match difference {
            Some(offset) if offset == a.len().min(b.len()) && a.len() != b.len() => {
                Some(if a.len() < b.len() {
                    ("before", "after", b.len())
                } else {
                    ("after", "before", a.len())
                })
            }
            _ => None,
        };
        if args.json {
            if let Some(offset) = difference {
                write!(out, ",\"first_difference\":{offset}")?;
            }
            if let Some((shorter, _, _)) = ended {
                write!(out, ",\"ended\":\"{shorter}\"")?;
            }
            if args.detail && cut.detail() {
                json_source(out, "before_source", a)?;
                json_source(out, "after_source", b)?;
            }
            return Ok(());
        }
        if let Some(offset) = difference {
            write!(out, " at byte {offset}")?;
        }
        if let Some((shorter, longer, length)) = ended {
            write!(
                out,
                " ({shorter} ends there; {longer} is {length} byte{})",
                s(length)
            )?;
        }
        out.write_char('\n')?;
        if args.detail && cut.detail() {
            writeln!(out, "  Before {}  {}", super::quote(before), escape(a))?;
            writeln!(out, "  After  {}  {}", super::quote(after), escape(b))?;
        }
        Ok(())
    })
}
