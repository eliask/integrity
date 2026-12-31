//! Reports: the output buffer and its cap, the head every report starts with, the one way a
//! report longer than the cap is cut, and the reports of inspect, measure, a policy check, the
//! terminal targets and compare, in each format.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt::{self, Write};
use std::io;
use std::ops::Range;

use text_policy::changes::Changes;
use text_policy::inspection::review::{
    LayoutConvention, LayoutConventionKind, LayoutDeparture, Reason as ReviewReason, Review,
    ReviewClass, ReviewLocation, ReviewOutcome, ReviewRequest,
    write_complete_json_in_position_order, write_json,
};
use text_policy::stream::{
    MeasureCounts, StreamAccepted, StreamAdmission, StreamEncodingFailure, StreamLocation,
    StreamRefused, StreamViolation,
};
use text_policy::transform::{Manual, Recipe, Transformed};
use text_policy::{
    Accepted, Action, Admission, Attribution, BomMode, CheckPoint, Counts, Direction, Edition,
    EncodingFailure, Finding, IngressInfo, Input, LimitBounds, Location, MatchKind, OffsetUnit,
    OperationError, Options, PackId, PackSet, Policy, PolicyBuilder, Reason, Refused, Repertoire,
    Resource, RuleId, Subject, Unit, Violation, catalogue, escape,
};

use super::changed_lines::ChangedFile;
use text_policy::describe::{odd_letter_label, scalar_label};

use super::diagnostic::{self, BoundedSnippet, Locator, Position};
use super::diff::{Diff, Hunk};
use super::final_newline::{Finding as EndFinding, Mode as EndMode};
use super::policy_label::{Detail, policy_label as shared_label};
use super::records::{self, Style};
use super::shown::{self as shown_mod, CommandGuard, Shown};
use super::terminal::Check;
use super::{Args, CliError, Format, SCHEMA, Source, Status, Tally, Writing, change_list};

/// The label a policy check names its policy by: everything it checks, since the headline is
/// the only place the inspector describes the policy.
pub(super) fn policy_label(policy: &Policy) -> String {
    shared_label(policy, Detail::Full)
}

/// Why an operation gave no result.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The engine or the inspector stopped: an input over its cap, a capacity or an internal
    /// failure.
    Op(OperationError),
    /// The report needed more than `--report-bytes`.
    Report { limit: u64 },
    /// The engine needed more working storage than `--storage-bytes`; `enough` is the default
    /// cap for an input of this length, which is enough.
    Storage { limit: u64, enough: u64 },
}

impl Stop {
    /// Why an operation on an input of `len` bytes stopped.
    pub(super) fn new(error: OperationError, len: usize) -> Self {
        match error {
            OperationError::Capacity {
                resource: Resource::Storage,
                limit,
            } => Self::Storage {
                limit,
                enough: Options::for_max_input(u64::try_from(len).unwrap_or(u64::MAX))
                    .storage_bytes(),
            },
            other => Self::Op(other),
        }
    }

    /// Why a streaming operation stopped (storage cap suggests the fixed streaming default when
    /// the configured limit is below it).
    pub(super) fn new_streaming(error: OperationError, default_storage: u64) -> Self {
        match error {
            OperationError::Capacity {
                resource: Resource::Storage,
                limit,
            } if limit < default_storage => Self::Storage {
                limit,
                enough: default_storage,
            },
            other => Self::Op(other),
        }
    }

    /// `not-evaluated` for an input over its cap, otherwise `stopped`.
    pub(super) const fn outcome_id(self) -> &'static str {
        match self {
            Self::Op(OperationError::InputTooLarge { .. }) => "not-evaluated",
            _ => "stopped",
        }
    }

    /// The JSON `kind` of the error.
    const fn kind(self) -> &'static str {
        match self {
            Self::Op(OperationError::InputTooLarge { .. }) => "input_too_large",
            Self::Op(OperationError::Capacity {
                resource: Resource::Output,
                ..
            }) => "output_capacity",
            Self::Op(OperationError::Capacity {
                resource: Resource::Storage,
                ..
            })
            | Self::Storage { .. } => "storage_capacity",
            Self::Report { .. } => "report_capacity",
            Self::Op(OperationError::AllocationFailed) => "allocation_failed",
            Self::Op(OperationError::Internal) => "internal",
            Self::Op(_) => "unknown",
        }
    }

    /// The resource that ran out, its configured amount and the option that sets it.
    const fn cap(self) -> Option<(&'static str, u64, &'static str)> {
        match self {
            Self::Op(OperationError::InputTooLarge { limit, .. }) => {
                Some(("input", limit, "--input-bytes"))
            }
            Self::Op(OperationError::Capacity {
                resource: Resource::Output,
                limit,
            }) => Some(("output", limit, "--output-bytes")),
            Self::Op(OperationError::Capacity {
                resource: Resource::Storage,
                limit,
            })
            | Self::Storage { limit, .. } => Some(("storage", limit, "--storage-bytes")),
            Self::Report { limit } => Some(("report", limit, "--report-bytes")),
            Self::Op(_) => None,
        }
    }

    /// What happened, in words that name the resource, its amount and the option.
    fn words(self, out: &mut (impl Write + ?Sized)) -> fmt::Result {
        match self {
            Self::Op(OperationError::InputTooLarge {
                limit,
                size: Some(size),
            }) => write!(
                out,
                "{size} bytes, longer than the {limit}-byte input cap; to check it, raise \
                 --input-bytes to at least {size}"
            ),
            Self::Op(OperationError::InputTooLarge { limit, size: None }) => write!(
                out,
                "longer than the {limit}-byte input cap; to check it, raise --input-bytes"
            ),
            Self::Op(OperationError::Capacity {
                resource: Resource::Output,
                limit,
            }) => write!(
                out,
                "the accepted text, or a text the check makes on the way to it, is longer than the \
                 {limit}-byte output cap; raise --output-bytes"
            ),
            Self::Op(OperationError::Capacity {
                resource: Resource::Storage,
                limit,
            }) => write!(
                out,
                "needs more working storage than the {limit}-byte storage cap; raise \
                 --storage-bytes"
            ),
            Self::Report { limit } => write!(
                out,
                "the report does not fit the {limit}-byte report cap; raise --report-bytes"
            ),
            Self::Storage { limit, enough } => write!(
                out,
                "needs more working storage than the {limit}-byte storage cap; raise \
                 --storage-bytes, to at most {enough}, the default for an input of this length"
            ),
            Self::Op(other) => write!(out, "{other}"),
        }
    }
}

/// A report under construction in one format, never longer than its cap, none of whose lines
/// reads as a workflow command in a CI log.
pub(super) struct Output {
    text: String,
    cap: usize,
    /// Set when a write would pass the cap.
    exhausted: bool,
    guard: CommandGuard,
}

impl Output {
    pub(super) const fn new(cap: usize, format: Format) -> Self {
        Self {
            text: String::new(),
            cap,
            exhausted: false,
            guard: CommandGuard::new(format),
        }
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    /// The bytes the report's buffer holds, written or not.
    pub(super) fn capacity(&self) -> usize {
        self.text.capacity()
    }

    pub(super) fn reset(&mut self, cap: usize) {
        self.cap = cap;
        self.clear();
    }

    fn clear(&mut self) {
        self.text.clear();
        self.exhausted = false;
        self.guard.restart();
    }

    /// Replace the report with `text`, whatever the cap: for the one report too small to cut,
    /// whose size its few fields bound.
    fn replace_uncapped(&mut self, text: &str) {
        self.clear();
        self.text.push_str(text);
    }
}

impl Write for Output {
    #[inline]
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let s = self.guard.guard(s);
        if s.len() > self.cap.saturating_sub(self.text.len()) {
            self.exhausted = true;
            return Err(fmt::Error);
        }
        self.text.try_reserve(s.len()).map_err(|_| fmt::Error)?;
        self.text.push_str(&s);
        Ok(())
    }
}

/// What a report leaves out to fit the report cap. A full report keeps everything. A cut one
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

/// The start of a report: the operation, the input, the policy or target it ran, and its
/// outcome.
#[derive(Clone, Copy)]
pub(super) struct Head<'a> {
    /// The JSON `operation`: `inspect`, `measure`, `anatomy`, `explain`, `admit`, `compare` or
    /// `target`.
    operation: &'static str,
    /// The JSON `label`: what a policy check or target checked, such as `prose`,
    /// `Selected checks (1 rule)` or `terminal-paste`.
    label: Option<&'a str>,
    /// The word after the input in the human headline, if any.
    name: Option<&'a str>,
    /// The input, as the human headline names it.
    display: Option<&'a str>,
    pub(super) status: Status,
    /// A file check found something, which fails a check that otherwise passed.
    file_finding: bool,
    /// The edition this report ran under (emitted at report scope in JSON/JSONL/SARIF).
    edition: Option<Edition>,
    /// The input a stopped report is about, with its JSON key: the one over the input cap.
    pub(super) subject: Option<(&'a str, &'a OsStr)>,
}

impl<'a> Head<'a> {
    /// An operation without a label, named by its operation.
    pub(super) const fn plain(operation: &'static str, status: Status) -> Self {
        Self {
            operation,
            label: None,
            name: Some(operation),
            display: None,
            status,
            file_finding: false,
            edition: None,
            subject: None,
        }
    }

    /// An operation named by its label: a policy check or a target.
    pub(super) const fn labelled(operation: &'static str, label: &'a str, status: Status) -> Self {
        Self {
            label: Some(label),
            name: Some(label),
            ..Self::plain(operation, status)
        }
    }

    /// An operation named by its input alone, as `inspect` is.
    pub(super) const fn file(operation: &'static str, status: Status) -> Self {
        Self {
            name: None,
            ..Self::plain(operation, status)
        }
    }

    /// `explain`, which names the policy's label in its policy line.
    pub(super) const fn explain(label: &'a str, status: Status) -> Self {
        Self {
            label: Some(label),
            ..Self::plain("explain", status)
        }
    }

    pub(super) const fn with_status(self, status: Status) -> Self {
        Self { status, ..self }
    }

    pub(super) const fn with_display(self, display: &'a str) -> Self {
        Self {
            display: Some(display),
            ..self
        }
    }

    pub(super) const fn has_display(&self) -> bool {
        self.display.is_some()
    }

    const fn with_file_finding(self, file_finding: bool) -> Self {
        Self {
            file_finding,
            ..self
        }
    }

    pub(super) const fn with_edition(self, edition: Edition) -> Self {
        Self {
            edition: Some(edition),
            ..self
        }
    }

    pub(super) const fn with_subject(self, subject: (&'a str, &'a OsStr)) -> Self {
        Self {
            subject: Some(subject),
            ..self
        }
    }

    const fn exit(&self) -> u8 {
        match self.status.exit() {
            0 if self.file_finding => 1,
            code => code,
        }
    }

    /// The JSON outcome: the status's, or `attention` when a file check failed a check that
    /// otherwise passed, so that no outcome that passes comes with a failing exit status.
    const fn outcome_id(&self) -> &'static str {
        super::outcome_id(self.status, self.file_finding)
    }
}

/// Whether the report is for people, with headlines and indented detail.
const fn text(args: &Args) -> bool {
    matches!(args.format, Format::Text)
}

/// The style of a diagnostic line in a text report: with `--color`, its severity in colour.
const fn text_style(args: &Args) -> diagnostic::Style {
    if args.color {
        diagnostic::Style::Colour
    } else {
        diagnostic::Style::Text
    }
}

/// How the report shows the input's characters to its reader.
pub(super) const fn reader_shown(args: &Args) -> Shown {
    match args.format {
        Format::Github | Format::Sarif => Shown::BROWSER,
        _ => Shown {
            raw: args.raw_unicode,
        },
    }
}

/// Write a report of `head`, its input `paths` and what `body` writes after them, within the
/// report cap, and return the status it reports.
///
/// A report longer than the cap is cut: first every optional field goes, then list entries
/// beyond those that must stay, and the report says it was cut. When even the mandatory parts
/// do not fit, the result is the report capacity error instead, whose few fields always fit a
/// small allowance beyond the cap. The cap counts each format's own bytes, and the mandatory
/// parts must fit in every format, so that the outcome and the exit status never depend on the
/// format: `body` writes the report in the format of the `Args` it is given.
pub(super) fn report(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    paths: &[(&str, &OsStr)],
    body: impl Fn(&mut Output, &Args, Cut) -> fmt::Result,
) -> Result<Status, (u8, String)> {
    // `None` writes the head and paths alone.
    let attempt_as = |out: &mut Output, args: &Args, head: Head<'_>, cut: Option<Cut>| {
        out.clear();
        let marked = cut.is_some_and(|cut| !cut.detail);
        let written = write_head(out, args, head, marked)
            .and_then(|()| write_paths(out, args, paths))
            .and_then(|()| match cut {
                Some(cut) => body(out, args, cut),
                None if text(args) => out.write_char('\n'),
                None => Ok(()),
            })
            .and_then(|()| write_end(out, args, marked));
        match written {
            Ok(()) => Ok(true),
            Err(_) if out.exhausted => Ok(false),
            Err(_) => Err((2, "cannot write output (allocation failed)".to_owned())),
        }
    };
    // A SARIF log wraps the results in its head and end, which count against the cap too.
    let cap = out.cap;
    out.cap = format_cap(cap, args.format, head.edition);
    let attempt =
        |out: &mut Output, head: Head<'_>, cut: Option<Cut>| attempt_as(out, args, head, cut);
    let cut = |items| {
        Some(Cut {
            detail: false,
            items,
        })
    };
    // Under a cap small enough to stop a report, its mandatory part must fit in every format, so
    // that no format passes where another stops.
    let mut every_format_fits = true;
    if cap < MANDATORY_BOUND {
        for format in [Format::Text, Format::Json, Format::Github, Format::Sarif] {
            if format == args.format || (format.json() && args.format.json()) {
                continue;
            }
            let mut other = args.clone();
            other.format = format;
            let mut scratch = Output::new(format_cap(cap, format, head.edition), format);
            if !attempt_as(&mut scratch, &other, head, cut(0))? {
                every_format_fits = false;
                break;
            }
        }
    }
    if every_format_fits
        && (attempt(out, head, Some(Cut::FULL))? || attempt(out, head, cut(usize::MAX))?)
    {
        return Ok(head.status);
    }
    if every_format_fits && attempt(out, head, cut(0))? {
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
    let status = Status::Stopped(Stop::Report {
        limit: u64::try_from(out.cap).unwrap_or(u64::MAX),
    });
    let stopped = head.with_status(status);
    if !attempt(out, stopped, None)? {
        let mut whole = Output::new(usize::MAX, args.format);
        let _ = write_head(&mut whole, args, stopped, false)
            .and_then(|()| write_paths(&mut whole, args, paths))
            .and_then(|()| {
                if text(args) {
                    whole.write_char('\n')
                } else {
                    Ok(())
                }
            })
            .and_then(|()| write_end(&mut whole, args, false));
        out.replace_uncapped(&whole.text);
    }
    Ok(status)
}

/// A report cap at least this large fits the mandatory part of any report in every format: its
/// head, input names, policy string, first violation and hint lines, which a few kilobytes bound.
/// Below it, [`report`] checks every format.
pub(super) const MANDATORY_BOUND: usize = 1 << 20;

/// The room a report of `format` has under a report cap of `cap` bytes: a SARIF log of one input
/// spends some on its head and end, around its results.
fn format_cap(cap: usize, format: Format, edition: Option<Edition>) -> usize {
    if format != Format::Sarif {
        return cap;
    }
    let mut frame = String::new();
    let _ = sarif_head(&mut frame).and_then(|()| sarif_end(&mut frame, 1, None, &[], edition));
    cap.saturating_sub(frame.len())
}

/// Report an operation that gave no result: its headline, and in JSON its error and input
/// paths.
pub(super) fn stopped(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    paths: &[(&str, &OsStr)],
) -> Result<Status, (u8, String)> {
    report(out, args, head, paths, |out, args, _| {
        if text(args) {
            out.write_char('\n')
        } else {
            Ok(())
        }
    })
}

fn write_head(out: &mut Output, args: &Args, head: Head<'_>, cut: bool) -> fmt::Result {
    match args.format {
        Format::Text => {
            if let Some(display) = head.display {
                write!(out, "{display}: ")?;
            }
            if let Some(name) = head.name {
                write!(out, "{}: ", shown_label(name))?;
            }
            if args.color {
                let mut words = String::new();
                verdict(&mut words, head, args.encoding)?;
                diagnostic::paint(out, true, diagnostic::colour(&words), &words)
            } else {
                verdict(out, head, args.encoding)
            }
        }
        Format::Github => {
            if let Status::Stopped(_) = head.status {
                let mut message = String::new();
                verdict(&mut message, head, args.encoding)?;
                diagnostic::github_error(out, head.display, &message)?;
            }
            Ok(())
        }
        Format::Sarif => {
            if let Status::Stopped(_) = head.status {
                let mut message = String::new();
                verdict(&mut message, head, args.encoding)?;
                diagnostic::sarif_result(
                    out,
                    head.display.unwrap_or_default(),
                    "error",
                    None,
                    "text-inspect",
                    &message,
                )?;
            }
            Ok(())
        }
        Format::Json | Format::Jsonl => {
            write!(
                out,
                "{{\"schema\":{SCHEMA},\"operation\":\"{}\"",
                head.operation
            )?;
            if let Some(label) = head.label {
                out.write_str(",\"label\":")?;
                records::string(out, label, true)?;
            }
            if let Some(edition) = head.edition {
                write!(out, ",\"edition\":\"{}\"", edition.id())?;
            }
            write!(
                out,
                ",\"outcome\":\"{}\",\"exit\":{}",
                head.outcome_id(),
                head.exit()
            )?;
            if let Status::Stopped(stop) = head.status {
                out.write_str(",\"error\":")?;
                stop_error(out, stop)?;
            }
            if cut {
                out.write_str(",\"cut\":true")?;
            }
            Ok(())
        }
    }
}

/// `{"kind":"input_too_large","limit":N,"option":"--input-bytes","resource":"input",
/// "message":"...","size":N}`: why an operation stopped. `size`, an input's measured length, is
/// present when it is known.
fn stop_error(out: &mut (impl Write + ?Sized), stop: Stop) -> fmt::Result {
    write!(out, "{{\"kind\":\"{}\"", stop.kind())?;
    if let Some((resource, limit, option)) = stop.cap() {
        write!(
            out,
            ",\"limit\":{limit},\"option\":\"{option}\",\"resource\":\"{resource}\""
        )?;
    }
    let mut message = String::new();
    stop.words(&mut message)?;
    out.write_str(",\"message\":")?;
    records::string(out, &message, true)?;
    if let Stop::Op(OperationError::InputTooLarge {
        size: Some(size), ..
    }) = stop
    {
        write!(out, ",\"size\":{size}")?;
    }
    out.write_char('}')
}

/// Each input name as a JSON string. A name that is not UTF-8 is written lossily, with U+FFFD
/// for each malformed sequence, and its exact bytes follow in hex as `KEY_bytes_hex`.
fn write_paths(
    out: &mut (impl Write + ?Sized),
    args: &Args,
    paths: &[(&str, &OsStr)],
) -> fmt::Result {
    if args.format.json() {
        for (key, path) in paths {
            write!(out, ",\"{key}\":")?;
            let bytes = path.as_encoded_bytes();
            match std::str::from_utf8(bytes) {
                Ok(text) => records::string(out, text, true)?,
                Err(_) => {
                    records::string(out, &String::from_utf8_lossy(bytes), true)?;
                    write!(out, ",\"{key}_bytes_hex\":\"")?;
                    for byte in bytes {
                        write!(out, "{byte:02x}")?;
                    }
                    out.write_char('"')?;
                }
            }
        }
    }
    Ok(())
}

fn write_end(out: &mut Output, args: &Args, cut: bool) -> fmt::Result {
    match args.format {
        Format::Json | Format::Jsonl => out.write_str("}\n"),
        Format::Text if cut => {
            let cap = out.cap;
            writeln!(out, "  (report cut to the {cap}-byte report cap)")
        }
        _ => Ok(()),
    }
}

/// The human verdict of a report.
fn verdict(
    out: &mut (impl Write + ?Sized),
    head: Head<'_>,
    encoding: super::InputEncoding,
) -> fmt::Result {
    // A file check that fails a check that otherwise passed leads the headline, which then never
    // reads as a pass: the exit status is 1.
    if head.file_finding && matches!(head.status, Status::Pass | Status::Clear) {
        out.write_str("final-newline check failed; ")?;
        if head.status == Status::Clear {
            return out.write_str("nothing else to review");
        }
    }
    let word = match head.status {
        // A policy check says how it passed after the head: requirements met, or repaired.
        Status::Pass if matches!(head.operation, "admit" | "clean") => return Ok(()),
        Status::Clear => "no inspection warnings",
        Status::ChangedLinesPass => "nothing refused on the changed lines",
        Status::Changed => "refused by --require-unchanged",
        Status::Attention if head.operation == "inspect" => "review recommended",
        Status::Pass if head.operation == "measure" => {
            return write!(out, "valid {}", encoding.name());
        }
        Status::Pass => match head.operation {
            "compare" => "identical bytes",
            "anatomy" => "complete",
            "target" => "nothing to flag",
            "explain" => "pass",
            _ => "pass",
        },
        Status::Refuse => "refused",
        Status::Different => "bytes differ",
        Status::Attention => "attention needed",
        Status::Invalid if head.operation == "anatomy" => "decode failed",
        Status::Invalid => return write!(out, "malformed {}", encoding.name()),
        Status::Stopped(stop) => {
            let word = match stop.outcome_id() {
                "not-evaluated" => "not evaluated",
                _ => "stopped",
            };
            write!(out, "{word}: ")?;
            let over_cap = matches!(stop, Stop::Op(OperationError::InputTooLarge { .. }));
            if let Some((key, path)) = head.subject.filter(|_| over_cap) {
                if key != "path" {
                    write!(out, "{key} ")?;
                }
                if path == "-" || path == "<stdin>" {
                    out.write_str("standard input ")?;
                } else {
                    write!(out, "{} ", super::quote(path))?;
                }
                out.write_str("is ")?;
            }
            // A cleaning makes the text it checks, which can grow past what the input was.
            if let (
                "clean",
                Stop::Op(OperationError::Capacity {
                    resource: Resource::Output,
                    limit,
                }),
            ) = (head.operation, stop)
            {
                return write!(
                    out,
                    "the cleaned text, or a text the check makes from it, is longer than the \
                     {limit}-byte output cap; raise --output-bytes"
                );
            }
            return stop.words(out);
        }
    };
    out.write_str(word)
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

/// Counts across the four measurement units, unified over `Counts` (`usize`) and `MeasureCounts`
/// (`u64`).
#[derive(Clone, Copy)]
pub(super) struct CountSummary {
    pub(super) bytes: u64,
    pub(super) scalars: u64,
    pub(super) utf16_units: u64,
    pub(super) graphemes: u64,
}

impl From<&Counts> for CountSummary {
    fn from(counts: &Counts) -> Self {
        Self {
            bytes: u64::try_from(counts.bytes).unwrap_or(u64::MAX),
            scalars: u64::try_from(counts.scalars).unwrap_or(u64::MAX),
            utf16_units: u64::try_from(counts.utf16_units).unwrap_or(u64::MAX),
            graphemes: u64::try_from(counts.graphemes).unwrap_or(u64::MAX),
        }
    }
}

impl From<&MeasureCounts> for CountSummary {
    fn from(counts: &MeasureCounts) -> Self {
        Self {
            bytes: counts.bytes,
            scalars: counts.scalars,
            utf16_units: counts.utf16_units,
            graphemes: counts.graphemes,
        }
    }
}

pub(super) fn human_counts(out: &mut impl Write, counts: impl Into<CountSummary>) -> fmt::Result {
    let counts = counts.into();
    write!(
        out,
        "{} byte{}, {} scalar{}, {} UTF-16 unit{}, {} grapheme{}",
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

pub(super) fn comma(out: &mut (impl Write + ?Sized), i: usize) -> fmt::Result {
    if i > 0 { out.write_char(',') } else { Ok(()) }
}

/// Optional edition detail (digest and data versions); `edition` itself is always at report scope.
pub(super) fn json_edition(out: &mut impl Write, edition: Edition, cut: Cut) -> fmt::Result {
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

/// ` | edition ID`, which a human report shows only with `--detail`: JSON always names the
/// edition, and a reader of the default report has no use for it.
pub(super) fn human_edition(out: &mut impl Write, args: &Args, edition: Edition) -> fmt::Result {
    if args.detail {
        write!(out, " | edition {}", edition.id())?;
    }
    Ok(())
}

/// How a policy check passed: `requirements met`, `valid UTF-8` for a policy that checks
/// nothing, or `accepted with N repairs`, which says the output differs from the input.
/// `; the review warns about 2 places (run text-inspect FILE)`: the policy alone decides, but a
/// pass never reads as clean while the review warns.
/// What the default review says beside a pass or refusal, when it is not all clear.
#[derive(Clone)]
pub(super) enum ReviewNote {
    /// The review warns about this many places across these warning reason IDs, which the command
    /// shows.
    Warns {
        warnings: u64,
        reasons: Vec<(&'static str, u64)>,
        command: String,
    },
    /// The review stopped, for this reason, so the text is not known to be clear.
    Unfinished(String),
}

impl ReviewNote {
    fn write_json(&self, out: &mut impl Write) -> fmt::Result {
        match self {
            Self::Warns {
                warnings,
                reasons,
                command,
            } => {
                out.write_str("{\"command\":")?;
                records::string(out, command, true)?;
                out.write_str(",\"reasons\":{")?;
                for (i, (id, count)) in reasons.iter().enumerate() {
                    comma(out, i)?;
                    records::string(out, id, true)?;
                    write!(out, ":{count}")?;
                }
                write!(out, "}},\"warnings\":{warnings}}}")
            }
            Self::Unfinished(reason) => {
                out.write_str("{\"unfinished\":")?;
                records::string(out, reason, true)?;
                out.write_char('}')
            }
        }
    }
}

/// Why a streaming operation stopped, in the words a stop gives.
pub(super) fn stop_reason_streaming(error: OperationError, default_storage: u64) -> String {
    let mut words = String::new();
    let _ = Stop::new_streaming(error, default_storage).words(&mut words);
    words
}

/// Why an operation on an input of `len` bytes stopped, in the words a stop gives.
pub(super) fn stop_reason(error: OperationError, len: usize) -> String {
    let mut words = String::new();
    let _ = Stop::new(error, len).words(&mut words);
    words
}

pub(super) fn review_note(out: &mut impl Write, review: Option<&ReviewNote>) -> fmt::Result {
    match review {
        Some(ReviewNote::Warns {
            warnings, command, ..
        }) => write!(
            out,
            "; the review warns about {warnings} place{} (run {command})",
            s(*warnings)
        ),
        Some(ReviewNote::Unfinished(reason)) => {
            write!(out, "; the review did not finish: {reason}")
        }
        None => Ok(()),
    }
}

/// Separate review note printed after a human refusal headline, keeping the headline purely
/// causal and never describing review warnings as violations.
fn refusal_review_line(out: &mut impl Write, review: &ReviewNote) -> fmt::Result {
    match review {
        ReviewNote::Warns {
            warnings, command, ..
        } => writeln!(
            out,
            "  Review of the original input: {warnings} warning{} (run {command}).",
            s(*warnings)
        ),
        ReviewNote::Unfinished(reason) => {
            writeln!(
                out,
                "  Review of the original input did not finish: {reason}."
            )
        }
    }
}

pub(super) fn pass_words(out: &mut impl Write, label: &str, repairs: u64) -> fmt::Result {
    match repairs {
        0 if label == "No field restrictions" => out.write_str("valid UTF-8"),
        0 => out.write_str("requirements met"),
        n => write!(out, "accepted with {n} repair{} (the output differs)", s(n)),
    }
}

/// Pre-rendered JSON fragments for `json_policy` (`detail = true` and `detail = false`), built
/// once per process and shared read-only across all worker threads.
#[derive(Clone)]
pub(super) struct PolicyJsonCache {
    full: String,
    brief: String,
}

impl PolicyJsonCache {
    pub(super) fn new(policy: &Policy) -> Self {
        let mut full = String::new();
        let _ = json_policy(&mut full, policy, Cut::FULL);
        let mut brief = String::new();
        let _ = json_policy(
            &mut brief,
            policy,
            Cut {
                detail: false,
                items: 0,
            },
        );
        Self { full, brief }
    }

    fn get(&self, detail: bool) -> &str {
        if detail { &self.full } else { &self.brief }
    }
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
        let repertoire = policy.repertoire();
        if let Some(packs) = repertoire.pack_set() {
            out.write_str("{\"mode\":\"packs\",\"packs\":[")?;
            for (i, pack) in packs.iter().enumerate() {
                comma(out, i)?;
                write!(out, "\"{}\"", pack.as_str())?;
            }
            out.write_str("]")?;
            let scalars = repertoire.scalar_set();
            if !scalars.is_empty() {
                out.write_str(",\"scalars\":[")?;
                for (i, span) in scalars.iter().enumerate() {
                    comma(out, i)?;
                    write!(out, "\"{span}\"")?;
                }
                out.write_str("]")?;
            }
            out.write_str("}")?;
        } else if !repertoire.scalar_set().is_empty() {
            out.write_str("{\"mode\":\"scalars\",\"scalars\":[")?;
            for (i, span) in repertoire.scalar_set().iter().enumerate() {
                comma(out, i)?;
                write!(out, "\"{span}\"")?;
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

/// The policy of a human report: its label, which names its packs and limits and, for a preset,
/// BOM handling other than the preset's, the edition, and stripping a byte-order mark for a
/// policy that is no preset.
pub(super) fn write_policy_human(
    out: &mut impl Write,
    args: &Args,
    policy: &Policy,
    label: &str,
) -> fmt::Result {
    write!(out, " | {}", shown_label(label))?;
    human_edition(out, args, policy.edition())?;
    if policy.preset().is_none() && policy.bom() == BomMode::StripEncodedSignature {
        out.write_str(" | strips a byte-order mark")?;
    }
    Ok(())
}

/// What a match is: `U+202E RIGHT-TO-LEFT OVERRIDE`, a styled letter with its kind, or the
/// kind's label, such as `outer whitespace`, with what the context rules of `invisibles`,
/// `ideographic-space` and the repertoire required.
struct MatchText {
    kind: MatchKind,
    edition: Edition,
    invisibles: bool,
    /// Whether to spell out the context a joiner needs, which only `--detail` and `explain`
    /// show.
    conditions: bool,
}

impl fmt::Display for MatchText {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            kind,
            edition,
            invisibles,
            conditions,
        } = *self;
        if kind == MatchKind::TagPayload {
            return out.write_str(if invisibles {
                "tag payload outside a valid flag that covers the whole grapheme cluster"
            } else {
                "tag payload outside a valid flag"
            });
        }
        if let Some(scalar) = kind.scalar() {
            write!(out, "{}", scalar_label(edition, scalar))?;
            if let MatchKind::StyledCompatibility { tag, .. } = kind {
                write!(out, " ({})", tag.name())?;
            }
        } else {
            out.write_str(&kind.label(edition))?;
        }
        match kind {
            MatchKind::OutsideRepertoire { .. } => {
                out.write_str(" outside the selected repertoire")?;
            }
            MatchKind::IdeographicSpaceContext => {
                out.write_str(" without an adjacent CJK letter or listed CJK punctuation")?;
            }
            MatchKind::RepeatedWordBreak { .. } => {
                out.write_str(" repeated at a word break, where one already marks the break")?;
            }
            MatchKind::MarkAfterJoiner { .. } => {
                out.write_str(" before a vowel mark, which belongs before the joiner")?;
            }
            MatchKind::ChilluNonJoiner { .. } => out.write_str(" after a Malayalam chillu")?,
            MatchKind::ViramaZeroWidthSpace { .. } => {
                out.write_str(" between a virama and a letter, which removing it would join")?;
            }
            MatchKind::OlChikiNonJoiner { .. } => out.write_str(" after an Ol Chiki letter")?,
            MatchKind::SinhalaVowelSignNonJoiner { .. } => {
                out.write_str(" after a Sinhala vowel sign")?;
            }
            MatchKind::Scalar {
                scalar: scalar @ ('\u{200C}' | '\u{200D}'),
                ..
            } if invisibles && conditions => {
                out.write_str(concat!(
                    " (requires a listed emoji spelling covering the whole grapheme cluster",
                    " or an immediately preceding character with Canonical_Combining_Class=Virama (9)",
                ))?;
                if scalar == '\u{200C}' {
                    out.write_str(concat!(
                        " and no space, punctuation or end of text after it",
                        ", or letters of one cursive script on both sides or an Arabic-script",
                        " digit before a letter of that script,",
                        " and no space, punctuation or end of text beside it",
                        ", or a Hebrew point before it and a meteg after it",
                        ", or a ZWJ before it after an Arabic letter, in ZWJ ZWNJ before an",
                        " Arabic letter",
                    ))?;
                } else {
                    out.write_str(concat!(
                        ", or a Bengali letter before it and the Bengali virama after it,",
                        " or a letter that joins on both sides before it at the end of a word,",
                        " or an Arabic letter that joins on its right after it at the start of a",
                        " word, or LAM before it and an alef after it, or a Hebrew point before",
                        " it and a meteg after it",
                    ))?;
                }
                out.write_char(')')?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// What a reason says, `RULE matched WHAT`, for `explain`.
pub(super) struct ReasonText<'a>(pub(super) &'a Reason, pub(super) Edition);

impl fmt::Display for ReasonText<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, rule, kind) = match *self.0 {
            Reason::Rule { id, kind } => (id.family(), Some(id), kind),
            Reason::OutsideRepertoire { kind } => ("repertoire", None, kind),
            ref other => return write!(out, "{}", other.describe(self.1)),
        };
        let text = MatchText {
            kind,
            edition: self.1,
            invisibles: rule == Some(RuleId::INVISIBLES),
            conditions: true,
        };
        write!(out, "{name} matched {text}")
    }
}

/// The ID a diagnostic line names a violation by, and what it says; `conditions` as for
/// [`MatchText`].
fn violation_words(edition: Edition, reason: &Reason, conditions: bool) -> (String, String) {
    match *reason {
        Reason::Rule { id, kind } => (
            id.family().to_owned(),
            MatchText {
                kind,
                edition,
                invisibles: id == RuleId::INVISIBLES,
                conditions,
            }
            .to_string(),
        ),
        Reason::OutsideRepertoire { kind } => (
            "repertoire".to_owned(),
            MatchText {
                kind,
                edition,
                invisibles: false,
                conditions,
            }
            .to_string(),
        ),
        Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        } => (
            "limit".to_owned(),
            limit_words(unit, direction, actual, bound),
        ),
        Reason::InvalidEncoding(kind) => ("encoding".to_owned(), kind.to_string()),
        ref other => {
            let mut id = String::new();
            let _ = subject_words(&mut id, other.subject());
            (id, other.describe(edition).to_string())
        }
    }
}

/// `scalars: 8, maximum 5, 3 over`: a length against its bound, with the number to act on.
fn limit_words(unit: Unit, direction: Direction, actual: u64, bound: u64) -> String {
    let name = unit_name(unit);
    match direction {
        Direction::Min => format!(
            "{name}: {actual}, minimum {bound}, {} under",
            bound.saturating_sub(actual)
        ),
        _ => format!(
            "{name}: {actual}, maximum {bound}, {} over",
            actual.saturating_sub(bound)
        ),
    }
}

/// A reason as programs store it, the same in every client: a rule's ID, such as
/// `invisibles`, or the library's `kind:member` ID, such as `invalid_encoding:invalid_utf8` or
/// `limit:max`. The text report and GitHub titles show shorter display names, such as `encoding`.
fn machine_id(reason: &Reason) -> &'static str {
    match reason {
        Reason::Rule { id, .. } => id.as_str(),
        other => catalogue::reason_id(other),
    }
}

/// A length unit as every report names it: bytes, scalars, UTF-16 units or graphemes.
pub(super) const fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Bytes => "bytes",
        Unit::Scalars => "scalars",
        Unit::Utf16Units => "UTF-16 units",
        _ => "graphemes",
    }
}

/// The length of `text` in `unit`, under `edition`.
fn length_in(edition: Edition, text: &str, unit: Unit) -> u64 {
    let count = match unit {
        Unit::Bytes => text.len(),
        Unit::Scalars => text.chars().count(),
        Unit::Utf16Units => text.chars().map(char::len_utf16).sum(),
        _ => {
            let mut clusters = 0;
            let _ = edition.unicode().grapheme_clusters(text, true, |_, _| {
                clusters += 1;
                Ok::<(), bounded_unicode::grapheme::InvalidCluster>(())
            });
            clusters
        }
    };
    u64::try_from(count).unwrap_or(u64::MAX)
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

/// The range of the input a location starts in, for a line and column; none for the whole text.
fn location_range(location: &Location<'_>) -> Option<Range<usize>> {
    match location {
        Location::Exact(span) | Location::Covering(span) => Some(span.clone()),
        Location::Disjoint(spans) => spans.iter().next(),
        Location::WholeField => None,
    }
}

/// The stage of admission, as a reader names it.
pub(super) fn stage_words(out: &mut impl Write, at: CheckPoint) -> fmt::Result {
    match at {
        CheckPoint::Ingress => out.write_str("ingress"),
        CheckPoint::Repair(rule) => write!(out, "the {} repair", rule.family()),
        CheckPoint::Candidate => out.write_str("the candidate check"),
        CheckPoint::Output => out.write_str("the output check"),
        _ => out.write_str("an unknown stage"),
    }
}

fn subject_words(out: &mut impl Write, subject: Subject) -> fmt::Result {
    match subject {
        Subject::Rule(rule) => out.write_str(rule.family()),
        Subject::Repertoire => out.write_str("repertoire"),
        Subject::Limit {
            unit,
            direction: Direction::Min,
        } => write!(out, "{} minimum", unit_name(unit)),
        Subject::Limit { unit, .. } => write!(out, "{} maximum", unit_name(unit)),
        Subject::Encoding => out.write_str("encoding"),
        _ => out.write_str("unknown"),
    }
}

/// ` at ingress: 2 violations (controls 1; direction-overrides 1)`: where admission
/// failed, and the exact count of violations per subject. A length limit gives the measured
/// length and the bound instead, `graphemes: 31, maximum 20`, since it counts once.
pub(super) fn human_refusal_counts(out: &mut impl Write, refused: &Refused) -> fmt::Result {
    // The rules are checked at the candidate check, so only another stage is named.
    if refused.at() != CheckPoint::Candidate {
        out.write_str(" at ")?;
        stage_words(out, refused.at())?;
    }
    refusal_counts(out, refused)
}

/// `: 1 place (rule matches: controls-except-lf 1; line-end-whitespace 1)`, the counts of
/// [`human_refusal_counts`]: one character is one place, however many rules it breaks, and the
/// rule matches are labelled as such. A refusal that kept only its first matches, of several
/// rules, counts at least the places it knows of.
fn refusal_counts(out: &mut impl Write, refused: &Refused) -> fmt::Result {
    let mut places: Vec<Location<'_>> = Vec::new();
    for violation in refused.violations() {
        let location = violation.location();
        if !places.contains(&location) {
            places.push(location);
        }
    }
    let rules = refused
        .counts()
        .filter(|(subject, _)| !matches!(subject, Subject::Limit { .. }))
        .count();
    let at_least = if refused.is_truncated() && rules > 1 {
        "at least "
    } else {
        ""
    };
    let places = if refused.is_truncated() && rules == 1 {
        refused
            .counts()
            .find(|(subject, _)| !matches!(subject, Subject::Limit { .. }))
            .map_or(0, |(_, count)| usize::try_from(count).unwrap_or(usize::MAX))
    } else {
        places.len()
    };
    write!(
        out,
        ": {at_least}{places} place{} (rule matches: ",
        s(places)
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
            Some((actual, limit)) => out.write_str(&limit_words(unit, direction, actual, limit))?,
            None => write!(out, "{}: outside the {bound}", unit_name(unit))?,
        }
    }
    out.write_char(')')
}

/// `: 5 places (rule matches: direction-overrides 1; line-breaks 3)`: how many places a refusal
/// lists, the number a reader counts in the lines below, then what each rule matched, worded so
/// it does not read as the same count. A length limit gives the measured length and the bound,
/// `graphemes: 31, maximum 20`. A tally that only repeats the place count under one rule is left
/// out, since the line names the rule. A refusal that kept only its first violations counts at
/// least the places among them, or the matches of its most frequent rule, which matches once per
/// place.
fn refusal_places(
    out: &mut impl Write,
    refused: &RefusalView<'_>,
    groups: &[Grouped],
    changed: Option<&Changed>,
) -> fmt::Result {
    let mut places: usize = groups.iter().map(|group| group.places).sum();
    // On a change, the places on its lines and those elsewhere; what each rule matched counts
    // both, so it is left out. Places past the matches a refusal keeps may be on changed lines
    // too, so a cut refusal counts at least those it knows of, and one that knows of none on a
    // changed line is incomplete.
    if let Some(changed) = changed {
        if let (Some(undecided), 0) = (changed.undecided, places) {
            match undecided {
                Undecided::Cut => write!(
                    out,
                    ": no place on the changed lines among the first {} rule matches, which a \
                     refusal keeps, but places past them may be, so the check is incomplete",
                    text_policy::WITNESSES
                )?,
                Undecided::Early => out.write_str(
                    ": no place on the changed lines, but the check stopped before the rules ran \
                     on them, so it is incomplete",
                )?,
                Undecided::Output {
                    output_checks,
                    limits,
                } => write!(
                    out,
                    ": no place on the changed lines, but the check stopped before {} ran, so it \
                     is incomplete",
                    Undecided::unrun_label(output_checks, limits)
                )?,
            }
        } else {
            let at_least = if refused.truncated { "at least " } else { "" };
            write!(
                out,
                ": {at_least}{places} place{} on the changed lines",
                s(places)
            )?;
        }
        if changed.other > 0 {
            write!(out, "; {} on other lines", changed.other)?;
        }
        return Ok(());
    }
    // A cut refusal knows every match of each rule, so with one rule the places are its matches;
    // with several, one place can hold matches of each, so the count is a lower bound.
    let mut subjects = refused
        .counts
        .iter()
        .filter(|(subject, _)| !matches!(subject, Subject::Limit { .. }));
    let at_least = match (refused.truncated, subjects.next(), subjects.next()) {
        (true, Some(&(_, count)), None) => {
            places = places.max(usize::try_from(count).unwrap_or(usize::MAX));
            ""
        }
        (true, Some(_), Some(_)) => {
            let most = refused
                .counts
                .iter()
                .filter(|(subject, _)| !matches!(subject, Subject::Limit { .. }))
                .map(|&(_, count)| usize::try_from(count).unwrap_or(usize::MAX))
                .max()
                .unwrap_or(0);
            places = places.max(most);
            "at least "
        }
        _ => "",
    };
    write!(out, ": {at_least}{places} place{}", s(places))?;
    let mut matched: Vec<String> = Vec::new();
    let mut limits: Vec<String> = Vec::new();
    for &(subject, count) in &refused.counts {
        let Subject::Limit { unit, direction } = subject else {
            let mut words = String::new();
            subject_words(&mut words, subject)?;
            matched.push(format!("{words} {count}"));
            continue;
        };
        let bound = match direction {
            Direction::Min => "minimum",
            _ => "maximum",
        };
        let measured = refused
            .violations
            .iter()
            .find_map(|(_, reason, _)| match **reason {
                Reason::Limit {
                    unit: found,
                    direction: way,
                    bound,
                    actual,
                } if found == unit && way == direction => Some((actual, bound)),
                _ => None,
            });
        limits.push(match measured {
            Some((actual, limit)) => limit_words(unit, direction, actual, limit),
            None => format!("{}: outside the {bound}", unit_name(unit)),
        });
    }
    let only_repeats = matched.len() == 1
        && refused.counts.first().is_some_and(|&(subject, count)| {
            !matches!(subject, Subject::Limit { .. })
                && u64::try_from(places).is_ok_and(|places| places == count)
        });
    let mut parts: Vec<String> = Vec::new();
    if !matched.is_empty() && !only_repeats {
        parts.push(format!("rule matches: {}", matched.join("; ")));
    }
    parts.extend(limits);
    if !parts.is_empty() {
        write!(out, " ({})", parts.join("; "))?;
    }
    Ok(())
}

/// What a refusal's place lines left out, each as a line: places beyond `--findings` or the
/// report cap, and the rule matches a refusal did not keep, since it keeps its first 64.
fn places_left_out(
    refused: &RefusalView<'_>,
    groups: &[Grouped],
    kept: usize,
    findings: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    let rest: usize = groups.iter().skip(kept).map(|group| group.places).sum();
    if rest > 0 {
        lines.push(format!(
            "{rest} further place{} not listed; {}",
            s(rest),
            list_more(kept, groups.len().min(findings.max(1)))
        ));
    }
    let kept_matches = u64::try_from(refused.violations.len()).unwrap_or(u64::MAX);
    let unkept = refused.total.saturating_sub(kept_matches);
    if unkept > 0 {
        lines.push(format!(
            "{unkept} further rule match{} not listed (a refusal keeps its first {})",
            if unkept == 1 { "" } else { "es" },
            text_policy::WITNESSES
        ));
    }
    lines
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

/// `  N further ITEMs not listed`, when `shown` of `total` were listed.
pub(super) fn further(out: &mut impl Write, shown: usize, total: u64, item: &str) -> fmt::Result {
    let rest = total.saturating_sub(u64::try_from(shown).unwrap_or(u64::MAX));
    if rest > 0 {
        writeln!(out, "  {rest} further {item}{} not listed", s(rest))?;
    }
    Ok(())
}

/// For `--format github`, one annotation saying how many `item`s of `total` were left out when
/// `shown` were listed, and why, so a cut list never looks complete. It belongs to the report's
/// mandatory part: a report too small for it stops instead.
pub(super) fn github_further(
    out: &mut impl Write,
    args: &Args,
    name: &str,
    shown: usize,
    total: u64,
    item: &str,
    why: &str,
) -> fmt::Result {
    let rest = total.saturating_sub(u64::try_from(shown).unwrap_or(u64::MAX));
    if !args.format.annotates() || rest == 0 {
        return Ok(());
    }
    let message = format!("{rest} further {item}{} not listed ({why})", s(rest));
    annotation(out, args, name, &message)
}

/// An annotation about a report as a whole, such as what a cut list left out: a GitHub command
/// at the annotation level, or a SARIF note.
fn annotation(out: &mut impl Write, args: &Args, name: &str, message: &str) -> fmt::Result {
    let (style, level) = match args.format {
        Format::Sarif => (diagnostic::Style::Sarif, "note"),
        _ => (diagnostic::Style::Github, args.github_severity("warning")),
    };
    diagnostic::line(out, style, name, level, None, "text-inspect", message)
}

/// How to list more of a list that kept `kept` of the `listed` entries `--findings` allowed.
const fn list_more(kept: usize, listed: usize) -> &'static str {
    if kept < listed {
        "the report cap cut the list; raise --report-bytes to list more"
    } else {
        "raise --findings to list more"
    }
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

/// The one hint about the encoding of input that did not read as the encoding it was read as:
/// `looks like UTF-16LE (byte-order mark); check it with --encoding utf16le` for UTF-8 input that
/// starts with a UTF-16 byte-order mark, `looks like UTF-16BE without a byte-order mark; ...` for
/// input that reads as UTF-16 with NUL bytes beside ASCII characters, as UTF-16 text is stored,
/// or, for other `malformed` input, advice to find its real encoding. Every command that meets
/// such input gives it, so a reader gets the same next step from each.
pub(super) fn encoding_hint(
    input: &[u8],
    encoding: super::InputEncoding,
    malformed: bool,
) -> Option<String> {
    if let Some(conflict) = bom_conflict(input, encoding) {
        return Some(conflict);
    }
    let utf8 = encoding == super::InputEncoding::Utf8;
    let signature = match input {
        [0xFF, 0xFE, ..] if utf8 => Some(("UTF-16LE", "utf16le")),
        [0xFE, 0xFF, ..] if utf8 => Some(("UTF-16BE", "utf16be")),
        _ => None,
    };
    if let Some((name, id)) = signature {
        return Some(format!(
            "looks like {name} (byte-order mark); check it with --encoding {id}"
        ));
    }
    if let Some((name, id)) = utf16_without_signature(input).filter(|_| utf8) {
        return Some(format!(
            "looks like {name} without a byte-order mark; check it with --encoding {id}"
        ));
    }
    malformed.then(|| {
        format!(
            "the text is not {}: find out which encoding it was saved in and convert it, with \
             iconv -f THAT-ENCODING -t UTF-8",
            encoding.name()
        )
    })
}

/// `starts with a UTF-16LE byte-order mark (FF FE), not the --encoding utf16be one; check it
/// with --encoding utf16le`: a mark that contradicts the UTF-16 encoding given, which decoding
/// as given reads as a noncharacter rather than as a signature.
pub(super) fn bom_conflict(input: &[u8], encoding: super::InputEncoding) -> Option<String> {
    use super::InputEncoding::{Utf16Be, Utf16Le};
    let (found, bytes, id) = match (encoding, input) {
        (Utf16Be, [0xFF, 0xFE, ..]) => ("UTF-16LE", "FF FE", "utf16le"),
        (Utf16Le, [0xFE, 0xFF, ..]) => ("UTF-16BE", "FE FF", "utf16be"),
        _ => return None,
    };
    Some(format!(
        "starts with a {found} byte-order mark ({bytes}), not the --encoding {} one; check it \
         with --encoding {id}",
        encoding.option()
    ))
}

/// The UTF-16 encoding of text whose first bytes `probe` holds a NUL byte, so that the probe
/// for binary input reads it as text in that encoding rather than skipping it: a UTF-16
/// byte-order mark, or NUL bytes beside ASCII characters, as UTF-16 stores them. The probe may
/// end inside a character, so a trailing odd byte or lone high surrogate is set aside. Text
/// holds no NUL character in UTF-16 as it holds no NUL byte in UTF-8, so a probe that decodes
/// to one is binary: a font, an icon or a compiled program whose first bytes look like UTF-16
/// has two NUL bytes in one unit, where UTF-16 text never does.
pub(super) fn utf16_text(probe: &[u8]) -> Option<super::InputEncoding> {
    use super::InputEncoding::{Utf16Be, Utf16Le};
    let even = probe.get(..probe.len() & !1).unwrap_or_default();
    // The probe without a high surrogate that its end cut from its pair.
    let trimmed = |little: bool| {
        let cut = even.len().checked_sub(2).filter(|&at| {
            let lead = if little {
                even.get(at + 1)
            } else {
                even.get(at)
            };
            lead.is_some_and(|b| (0xD8..=0xDB).contains(b))
        });
        cut.map_or(even, |at| even.get(..at).unwrap_or_default())
    };
    let decodes = |little: bool| {
        let units = trimmed(little).chunks_exact(2).map(|pair| match *pair {
            [a, b] if little => u16::from_le_bytes([a, b]),
            [a, b] => u16::from_be_bytes([a, b]),
            _ => 0,
        });
        char::decode_utf16(units).all(|c| c.is_ok_and(|c| c != '\0'))
    };
    match even {
        [0xFF, 0xFE, ..] => decodes(true).then_some(Utf16Le),
        [0xFE, 0xFF, ..] => decodes(false).then_some(Utf16Be),
        _ => match (
            utf16_without_signature(trimmed(true)),
            utf16_without_signature(trimmed(false)),
        ) {
            (Some(("UTF-16LE", _)), _) => Some(Utf16Le),
            (_, Some(("UTF-16BE", _))) => Some(Utf16Be),
            _ => None,
        },
    }
}

/// The UTF-16 encoding `input` reads as when it has no byte-order mark: an even length that
/// decodes in that byte order with no NUL character, which text never holds and binary data such
/// as a font or an icon does, with at least two units of an ASCII character beside a NUL byte,
/// more than in the other order and at least a quarter of all units, as UTF-16 text in any
/// writing system keeps its spaces, digits and line breaks.
fn utf16_without_signature(input: &[u8]) -> Option<(&'static str, &'static str)> {
    if input.len() < 4 || !input.len().is_multiple_of(2) {
        return None;
    }
    let ascii = |b: u8| (1..0x80).contains(&b);
    let units = input.len() / 2;
    let count = |little: bool| {
        input
            .chunks_exact(2)
            .filter(|pair| match *pair {
                [a, b] if little => ascii(*a) && *b == 0,
                [a, b] => *a == 0 && ascii(*b),
                _ => false,
            })
            .count()
    };
    let decodes = |little: bool| {
        let units = input.chunks_exact(2).map(|pair| match *pair {
            [a, b] if little => u16::from_le_bytes([a, b]),
            [a, b] => u16::from_be_bytes([a, b]),
            _ => 0,
        });
        char::decode_utf16(units).all(|c| c.is_ok_and(|c| c != '\0'))
    };
    let (le, be) = (count(true), count(false));
    if le >= 2 && le > be && le * 4 >= units && decodes(true) {
        Some(("UTF-16LE", "utf16le"))
    } else if be >= 2 && be > le && be * 4 >= units && decodes(false) {
        Some(("UTF-16BE", "utf16be"))
    } else {
        None
    }
}

/// The refused value at the failing stage, which `--full-source` asks for. It is never
/// accepted text.
pub(super) fn human_diagnostic(
    out: &mut impl Write,
    args: &Args,
    refused: &Refused,
) -> fmt::Result {
    if let Some(diagnostic) = refused.diagnostic() {
        out.write_str("  Refused value at ")?;
        stage_words(out, diagnostic.at())?;
        writeln!(
            out,
            "  {}",
            reader_shown(args).bytes(diagnostic.text().as_bytes())
        )?;
    }
    Ok(())
}

/// `,"line":L,"column":C` for the start of `range`.
fn json_position(
    out: &mut (impl Write + ?Sized),
    locator: &mut Locator<'_>,
    offset: usize,
) -> fmt::Result {
    let Position { line, column } = locator.at(offset);
    write!(out, ",\"line\":{line},\"column\":{column}")
}

/// Unified admission view over whole-buffer (`<= 64 KiB` / `clean`) and streaming results.
#[derive(Clone, Copy)]
pub(super) enum AdmissionData<'a> {
    Whole(&'a Admission<'a>),
    Stream(&'a StreamAdmission),
}

struct RepairItem<'a> {
    before: Range<u64>,
    source: StreamLocation,
    source_start: u64,
    replacement: &'a str,
    rule: RuleId,
    surviving: Option<Range<u64>>,
}

struct PassView<'a> {
    counts: CountSummary,
    ingress: &'a IngressInfo,
    repair_total: u64,
    repairs_truncated: bool,
    repairs: Vec<RepairItem<'a>>,
    output_text: Option<&'a str>,
    is_stream: bool,
}

impl<'a> PassView<'a> {
    fn from_whole(accepted: &'a Accepted<'a>) -> Self {
        let repairs = accepted
            .repairs()
            .iter()
            .map(|repair| {
                let before = repair.before();
                let (source, source_start) = attribution_to_stream(&repair.source());
                let surviving = repair.surviving().map(|r| r.start as u64..r.end as u64);
                RepairItem {
                    before: before.start as u64..before.end as u64,
                    source,
                    source_start,
                    replacement: repair.replacement(),
                    rule: repair.rule(),
                    surviving,
                }
            })
            .collect();
        Self {
            counts: accepted.counts().into(),
            ingress: accepted.ingress(),
            repair_total: u64::try_from(accepted.repairs().len()).unwrap_or(u64::MAX),
            repairs_truncated: false,
            repairs,
            output_text: Some(accepted.as_str()),
            is_stream: false,
        }
    }

    fn from_stream(accepted: &'a StreamAccepted) -> Self {
        let mut repairs = Vec::new();
        let mut repair_total = 0u64;
        let mut repairs_truncated = false;
        for pass in accepted.repairs() {
            repair_total = repair_total.saturating_add(pass.total);
            repairs_truncated |= pass.truncated;
            for r in &pass.kept {
                let source_start =
                    stream_location_first_range(&r.source).map_or(0, |range| range.start);
                repairs.push(RepairItem {
                    before: r.before.clone(),
                    source: r.source.clone(),
                    source_start,
                    replacement: &r.replacement,
                    rule: pass.rule,
                    surviving: None,
                });
            }
        }
        Self {
            counts: accepted.counts().into(),
            ingress: accepted.ingress(),
            repair_total,
            repairs_truncated,
            repairs,
            output_text: None,
            is_stream: true,
        }
    }
}

struct RefusalView<'a> {
    at: CheckPoint,
    ingress: &'a IngressInfo,
    total: u64,
    truncated: bool,
    counts: Vec<(Subject, u64)>,
    violations: Vec<(CheckPoint, &'a Reason, StreamLocation)>,
    diagnostic: Option<&'a text_policy::Diagnostic>,
    whole: Option<&'a Refused>,
    stream: Option<&'a StreamRefused>,
}

impl<'a> RefusalView<'a> {
    fn from_whole(refused: &'a Refused) -> Self {
        Self {
            at: refused.at(),
            ingress: refused.ingress(),
            total: refused.total(),
            truncated: refused.is_truncated(),
            counts: refused.counts().collect(),
            violations: refused
                .violations()
                .iter()
                .map(|v| (v.at(), v.reason(), location_to_stream(&v.location())))
                .collect(),
            diagnostic: refused.diagnostic(),
            whole: Some(refused),
            stream: None,
        }
    }

    fn from_stream(refused: &'a StreamRefused) -> Self {
        Self {
            at: refused.at(),
            ingress: refused.ingress(),
            total: refused.total(),
            truncated: refused.is_truncated(),
            counts: refused.counts().collect(),
            violations: refused
                .violations()
                .iter()
                .map(|v| (v.at, &v.reason, v.location.clone()))
                .collect(),
            diagnostic: None,
            whole: None,
            stream: Some(refused),
        }
    }

    fn limits_only(&self) -> bool {
        self.violations
            .iter()
            .all(|(_, reason, _)| matches!(reason, Reason::Limit { .. }))
    }

    fn checks_not_run_limits(&self, policy: &Policy) -> bool {
        match self.whole {
            Some(refused) => refused
                .checks_not_run(policy)
                .contains(text_policy::Check::Limits),
            None => self.at != CheckPoint::Output && policy_limits(policy).next().is_some(),
        }
    }
}

fn location_to_stream(location: &Location<'_>) -> StreamLocation {
    match location {
        Location::Exact(span) => StreamLocation::Exact(span.start as u64..span.end as u64),
        Location::Covering(span) => StreamLocation::Covering(span.start as u64..span.end as u64),
        Location::Disjoint(spans) => StreamLocation::Disjoint(
            spans
                .iter()
                .map(|span| span.start as u64..span.end as u64)
                .collect(),
        ),
        Location::WholeField => StreamLocation::WholeField,
    }
}

fn attribution_to_stream(source: &Attribution<'_>) -> (StreamLocation, u64) {
    match source {
        Attribution::Exact(span) => (
            StreamLocation::Exact(span.start as u64..span.end as u64),
            span.start as u64,
        ),
        Attribution::Covering(span) => (
            StreamLocation::Covering(span.start as u64..span.end as u64),
            span.start as u64,
        ),
        Attribution::Disjoint(spans) => {
            let start = spans.covering().start as u64;
            let loc = StreamLocation::Disjoint(
                spans
                    .iter()
                    .map(|span| span.start as u64..span.end as u64)
                    .collect(),
            );
            (loc, start)
        }
    }
}

fn stream_location_first_range(loc: &StreamLocation) -> Option<Range<u64>> {
    match loc {
        StreamLocation::Exact(r) | StreamLocation::Covering(r) => Some(r.clone()),
        StreamLocation::Disjoint(rs) => rs.first().cloned(),
        StreamLocation::WholeField | _ => None,
    }
}

/// A refusal record, unified over whole-buffer and streaming refusals, with each violation's line
/// and column beside its location.
fn json_refusal(
    out: &mut impl Write,
    style: Style,
    refused: &RefusalView<'_>,
    kept: usize,
    diagnostic: bool,
    ctx: &mut Context<'_>,
) -> fmt::Result {
    let violations = refused
        .violations
        .get(..kept)
        .unwrap_or(&refused.violations);
    out.write_str("{\"at\":")?;
    records::checkpoint(out, refused.at)?;
    out.write_str(",\"counts\":[")?;
    for (i, &(which, count)) in refused.counts.iter().enumerate() {
        comma(out, i)?;
        write!(out, "{{\"count\":{count},\"subject\":")?;
        records::subject(out, which)?;
        out.write_char('}')?;
    }
    out.write_char(']')?;
    if let Some(kept) = refused.diagnostic.filter(|_| diagnostic) {
        out.write_str(",\"diagnostic\":")?;
        records::diagnostic(out, style, kept)?;
    }
    out.write_str(",\"ingress\":")?;
    records::ingress(out, refused.ingress)?;
    out.write_str(",\"violations\":")?;
    let truncated = u64::try_from(violations.len()).map_or(true, |len| len < refused.total);
    records::detail(
        out,
        violations,
        refused.total,
        truncated,
        |out, (at, reason, loc)| {
            out.write_str("{\"at\":")?;
            records::checkpoint(out, *at)?;
            if let Some(range) = stream_location_first_range(loc)
                && let Some(Position { line, column }) = ctx.position(range.start)
            {
                write!(out, ",\"column\":{column},\"line\":{line}")?;
            }
            out.write_str(",\"location\":")?;
            json_stream_location(out, loc)?;
            out.write_str(",\"reason\":")?;
            records::reason(out, style, reason)?;
            out.write_char('}')
        },
    )?;
    out.write_char('}')
}

/// An accepted record, unified over whole-buffer and streaming admissions, with each repair's
/// line and column beside its source.
fn json_accepted(
    out: &mut impl Write,
    style: Style,
    args: &Args,
    cut: Cut,
    accepted: &PassView<'_>,
    ctx: &mut Context<'_>,
) -> fmt::Result {
    let pair =
        |out: &mut dyn Write, range: &Range<u64>| write!(out, "[{},{}]", range.start, range.end);
    let kept = cut.keep(accepted.repairs.len(), args.findings_cap, 0);
    let truncated = if accepted.is_stream {
        accepted.repairs_truncated
            || u64::try_from(kept).map_or(true, |k| k < accepted.repair_total)
    } else {
        kept < accepted.repairs.len()
    };
    out.write_str("{\"counts\":")?;
    json_counts_u64(out, accepted.counts)?;
    out.write_str(",\"ingress\":")?;
    records::ingress(out, accepted.ingress)?;
    out.write_str(",\"repairs\":[")?;
    for (i, repair) in accepted.repairs.iter().take(kept).enumerate() {
        comma(out, i)?;
        out.write_str("{\"before\":")?;
        pair(out, &repair.before)?;
        if let Some(Position { line, column }) = ctx.position(repair.source_start) {
            write!(out, ",\"column\":{column},\"line\":{line}")?;
        }
        out.write_str(",\"replacement\":")?;
        records::string(out, repair.replacement, style.ascii)?;
        write!(out, ",\"rule\":\"{}\",\"source\":", repair.rule.as_str())?;
        json_stream_location(out, &repair.source)?;
        out.write_str(",\"surviving\":")?;
        match &repair.surviving {
            Some(range) => pair(out, range)?,
            None => out.write_str("null")?,
        }
        out.write_char('}')?;
    }
    // The list is cut at --findings or the report cap; repair_count counts them all.
    write!(out, "],\"repairs_truncated\":{truncated}}}")
}

fn stream_first_scalar(
    encoding: super::InputEncoding,
    snippet: Option<&BoundedSnippet>,
    reason: &Reason,
) -> Option<(char, usize)> {
    if let Some(sn) = snippet
        && !sn.span_bytes.is_empty()
    {
        match encoding {
            super::InputEncoding::Utf8 => {
                if let Ok(text) = std::str::from_utf8(&sn.span_bytes)
                    && let Some(ch) = text.chars().next()
                {
                    return Some((ch, text.chars().count()));
                }
            }
            super::InputEncoding::Utf16Le | super::InputEncoding::Utf16Be => {
                if sn.span_bytes.len() >= 2 {
                    let units = sn.span_bytes.chunks_exact(2).map(|p| match *p {
                        [a, b] if encoding == super::InputEncoding::Utf16Le => {
                            u16::from_le_bytes([a, b])
                        }
                        [a, b] => u16::from_be_bytes([a, b]),
                        _ => 0,
                    });
                    if let Some(Ok(ch)) = char::decode_utf16(units).next() {
                        return Some((ch, 1));
                    }
                }
            }
        }
    }
    reason.kind().and_then(MatchKind::scalar).map(|ch| (ch, 1))
}

fn stream_place_message(
    edition: Edition,
    encoding: super::InputEncoding,
    item: &StreamViolation,
    snippet: Option<&BoundedSnippet>,
    detail: bool,
) -> (String, Option<&'static str>) {
    let (id, mut message) = match &item.reason {
        Reason::Rule { id: rule, .. } => (rule.family(), String::new()),
        Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        } => ("limit", limit_words(*unit, *direction, *actual, *bound)),
        Reason::OutsideRepertoire { .. } => ("repertoire", String::new()),
        Reason::InvalidEncoding(kind) => ("encoding", format!("{kind}")),
        Reason::RepairConflict { id: rule, .. } => (rule.family(), "repair conflict".to_owned()),
        _ => ("policy", "policy violation".to_owned()),
    };
    let mut script = None;
    if let Some((ch, count)) = stream_first_scalar(encoding, snippet, &item.reason) {
        if message.is_empty() {
            message = scalar_label(edition, ch).to_string();
            if matches!(item.reason, Reason::OutsideRepertoire { .. }) {
                message.push_str(" outside the selected repertoire");
            }
            if detail && count > 1 {
                let more = count - 1;
                let _ = write!(message, " (+{more} scalar{})", s(more));
            }
        }
        script = edition.unicode().raw_script(ch).map(|sc| sc.name());
    } else if message.is_empty()
        && let Some(sn) = snippet
        && !sn.span_bytes.is_empty()
        && encoding == super::InputEncoding::Utf8
        && std::str::from_utf8(&sn.span_bytes).is_err()
    {
        message = format!(
            "invalid UTF-8 bytes ({})",
            sn.span_bytes
                .iter()
                .take(4)
                .map(|b| format!("0x{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    if message.is_empty() {
        message = id.to_owned();
    }
    (message, script)
}

/// Group streaming violations by identical `StreamLocation` in first-appearance order.
fn group_stream_violations(violations: &[StreamViolation]) -> Vec<Vec<&StreamViolation>> {
    let mut groups: Vec<(&StreamLocation, Vec<&StreamViolation>)> = Vec::new();
    for v in violations {
        match groups.iter_mut().find(|(loc, _)| **loc == v.location) {
            Some((_, members)) => members.push(v),
            None => groups.push((&v.location, vec![v])),
        }
    }
    groups.into_iter().map(|(_, members)| members).collect()
}

struct PlaceEntry {
    pos: Option<Position>,
    changed: Option<bool>,
    location: StreamLocation,
    message: String,
    rules: Vec<&'static str>,
    script: Option<&'static str>,
}

/// `,"places":{"items":[...],"total":N,"truncated":B}`: a refusal grouped by place, as the text
/// report lists it, so a program counts places here rather than rule matches in the record.
#[allow(clippy::too_many_arguments)]
fn json_places(
    out: &mut impl Write,
    args: &Args,
    cut: Cut,
    edition: Edition,
    refused: &RefusalView<'_>,
    whole_input: Option<&[u8]>,
    snippets: &BTreeMap<u64, BoundedSnippet>,
    changed: Option<&ChangedFile>,
    ctx: &mut Context<'_>,
) -> fmt::Result {
    let entries: Vec<PlaceEntry> = if let (Some(w), Some(input)) = (refused.whole, whole_input) {
        let naming = Naming {
            edition,
            text: args.encoding.to_input(input),
            detail: false,
            annotation: true,
        };
        let lines = changed.map(|file| LineFilter::new(file, args.encoding, input));
        w.findings(edition)
            .iter()
            .filter_map(|found| {
                let primary = found.violations().next()?;
                let range = location_range(&found.location());
                let pos = range.as_ref().and_then(|r| ctx.position(r.start as u64));
                let mut message = naming.words(&found, primary.reason(), range.clone());
                if let Some((scalar, _)) = found.edited() {
                    let words = found
                        .explanation()
                        .unwrap_or_else(|| catalogue::reason(primary.reason()));
                    message = format!("{}: {}", scalar_label(edition, scalar), words.explanation);
                }
                let mut rules: Vec<&'static str> = Vec::new();
                for member in found.violations() {
                    let id = machine_id(member.reason());
                    if !rules.contains(&id) {
                        rules.push(id);
                    }
                }
                let changed_flag = lines.as_ref().map(|l| l.touches(range.as_ref()));
                let script = range
                    .and_then(|range| naming.chars(range).first().copied())
                    .and_then(|c| edition.unicode().raw_script(c))
                    .map(|sc| sc.name());
                Some(PlaceEntry {
                    pos,
                    changed: changed_flag,
                    location: location_to_stream(&found.location()),
                    message,
                    rules,
                    script,
                })
            })
            .collect()
    } else if let Some(stream) = refused.stream {
        group_stream_violations(stream.violations())
            .into_iter()
            .filter_map(|members| {
                let primary = members.first()?;
                let range = stream_location_first_range(&primary.location);
                let sn = range.as_ref().and_then(|r| snippets.get(&r.start));
                let (message, script) =
                    stream_place_message(edition, args.encoding, primary, sn, false);
                let mut rules: Vec<&'static str> = Vec::new();
                for member in &members {
                    let id = machine_id(&member.reason);
                    if !rules.contains(&id) {
                        rules.push(id);
                    }
                }
                Some(PlaceEntry {
                    pos: sn.map(|s| s.start_pos),
                    changed: changed
                        .map(|file| sn.is_none_or(|s| file.touches(s.start_pos.line, s.end_line))),
                    location: primary.location.clone(),
                    message,
                    rules,
                    script,
                })
            })
            .collect()
    } else {
        return Ok(());
    };
    let kept = cut.keep(entries.len(), args.findings_cap, 1);
    out.write_str(",\"places\":{\"items\":[")?;
    for (i, entry) in entries.iter().take(kept).enumerate() {
        comma(out, i)?;
        out.write_char('{')?;
        if let Some(Position { line, column }) = entry.pos {
            write!(out, "\"column\":{column},\"line\":{line},")?;
        }
        if let Some(touched) = entry.changed {
            write!(out, "\"changed\":{touched},")?;
        }
        out.write_str("\"location\":")?;
        json_stream_location(out, &entry.location)?;
        out.write_str(",\"message\":")?;
        records::string(out, &entry.message, true)?;
        out.write_str(",\"rules\":[")?;
        for (j, id) in entry.rules.iter().enumerate() {
            comma(out, j)?;
            records::string(out, id, true)?;
        }
        out.write_str("],\"script\":")?;
        match entry.script {
            Some(sc) => records::string(out, sc, true)?,
            None => out.write_str("null")?,
        }
        out.write_char('}')?;
    }
    write!(
        out,
        "],\"total\":{},\"truncated\":{}}}",
        entries.len(),
        kept < entries.len() || refused.truncated
    )
}

/// The JSON fields of an admission: the policy, then the number of repairs and the accepted
/// record, or the ingress and the refusal and, with `places`, its places and the diff's file for
/// `--changed-lines`. With `output`, the accepted text and the refused value follow as optional
/// detail.
#[allow(clippy::too_many_arguments)]
pub(super) fn json_admission(
    out: &mut impl Write,
    args: &Args,
    cut: Cut,
    policy: &Policy,
    admission: AdmissionData<'_>,
    whole_input: Option<&[u8]>,
    snippets: &BTreeMap<u64, BoundedSnippet>,
    output: bool,
    places: Option<Option<&ChangedFile>>,
    ctx: &mut Context<'_>,
) -> fmt::Result {
    json_admission_cached(
        out,
        args,
        cut,
        policy,
        None,
        admission,
        whole_input,
        snippets,
        output,
        places,
        ctx,
    )
}

#[allow(clippy::too_many_arguments)]
fn json_admission_cached(
    out: &mut impl Write,
    args: &Args,
    cut: Cut,
    policy: &Policy,
    policy_json: Option<&PolicyJsonCache>,
    admission: AdmissionData<'_>,
    whole_input: Option<&[u8]>,
    snippets: &BTreeMap<u64, BoundedSnippet>,
    output: bool,
    places: Option<Option<&ChangedFile>>,
    ctx: &mut Context<'_>,
) -> fmt::Result {
    let style = Style {
        edition: policy.edition(),
        ascii: true,
    };
    match policy_json {
        Some(cache) => out.write_str(cache.get(cut.detail()))?,
        None => json_policy(out, policy, cut)?,
    }
    match admission {
        AdmissionData::Whole(Admission::Pass(a)) => {
            let pass = PassView::from_whole(a);
            write!(out, ",\"repair_count\":{},\"accepted\":", pass.repair_total)?;
            json_accepted(out, style, args, cut, &pass, ctx)?;
            if output
                && cut.detail()
                && let Some(text) = pass.output_text
            {
                out.write_str(",\"output\":")?;
                records::string(out, text, true)?;
            }
        }
        AdmissionData::Stream(StreamAdmission::Pass(a)) => {
            let pass = PassView::from_stream(a);
            write!(out, ",\"repair_count\":{},\"accepted\":", pass.repair_total)?;
            json_accepted(out, style, args, cut, &pass, ctx)?;
        }
        AdmissionData::Whole(Admission::Refuse(r)) => {
            let ref_view = RefusalView::from_whole(r);
            out.write_str(",\"ingress\":")?;
            records::ingress(out, ref_view.ingress)?;
            out.write_str(",\"refusal\":")?;
            let kept = cut.keep(ref_view.violations.len(), args.findings_cap, 1);
            json_refusal(out, style, &ref_view, kept, output && cut.detail(), ctx)?;
            if let Some(changed) = places {
                json_places(
                    out,
                    args,
                    cut,
                    policy.edition(),
                    &ref_view,
                    whole_input,
                    snippets,
                    changed,
                    ctx,
                )?;
            }
        }
        AdmissionData::Stream(StreamAdmission::Refuse(r)) => {
            let ref_view = RefusalView::from_stream(r);
            out.write_str(",\"ingress\":")?;
            records::ingress(out, ref_view.ingress)?;
            out.write_str(",\"refusal\":")?;
            let kept = cut.keep(ref_view.violations.len(), args.findings_cap, 1);
            json_refusal(out, style, &ref_view, kept, false, ctx)?;
            if let Some(changed) = places {
                json_places(
                    out,
                    args,
                    cut,
                    policy.edition(),
                    &ref_view,
                    whole_input,
                    snippets,
                    changed,
                    ctx,
                )?;
            }
        }
    }
    Ok(())
}

/// What a writing policy check did with the accepted text.
#[derive(Clone, Copy)]
pub(super) enum Written<'a> {
    /// Nothing: no writing was asked for, or the text was refused.
    Nothing,
    /// `--in-place` found nothing to change.
    Unchanged,
    /// The file named and the bytes written.
    File(&'a OsStr, u64),
    /// `--in-place` replaced the input, and whether it was read-only.
    Replaced(&'a OsStr, u64, bool),
}

/// Whole-input fields available when the input fits the 64 KiB window (or for `clean`).
pub(super) struct WholeContext<'a> {
    pub(super) input: &'a [u8],
    /// A cleaning's recipe, which ran before the policy.
    pub(super) recipe: Option<&'a Recipe>,
    /// A cleaning's proposed text and history.
    pub(super) proposed: Option<&'a Transformed<'a>>,
    /// The decoded text the changes start from.
    pub(super) original: Option<&'a str>,
    /// The bytes of the input before `original`: a byte-order mark ingress consumed.
    pub(super) signature: usize,
    /// The net changes: from the original to the accepted text, or for a refused cleaning to the
    /// proposed text.
    pub(super) changes: Option<&'a Changes<'a>>,
    /// True when `changes` was skipped because a clean pass had zero repairs.
    pub(super) empty_changes: bool,
    /// A refusal's next step.
    pub(super) hint: Option<&'a Hint>,
}

/// Everything a policy check's report shows, for both windowed (`<= 64 KiB` / `clean`) and
/// streamed inputs.
pub(super) struct AdmissionReport<'a> {
    pub(super) source: &'a Source<'a>,
    pub(super) head_bytes: &'a [u8],
    pub(super) policy: &'a Policy,
    pub(super) policy_json: Option<&'a PolicyJsonCache>,
    pub(super) admission: AdmissionData<'a>,
    pub(super) checks: Option<&'a (EndMode, Option<EndFinding>)>,
    pub(super) written: Written<'a>,
    pub(super) snippets: &'a BTreeMap<u64, BoundedSnippet>,
    pub(super) stdin_large: bool,
    /// With `--changed-lines`, what the report leaves out.
    pub(super) changed: Option<Changed>,
    /// For a policy check that passed (or refused outside ingress), how many places the default
    /// review warns about and the command that shows them, when it warns.
    pub(super) review: Option<ReviewNote>,
    /// Whole-window fields when available (`<= 64 KiB` or `clean`).
    pub(super) whole: Option<WholeContext<'a>>,
}

fn undecided_for_refusal(
    policy: &Policy,
    at: CheckPoint,
    truncated: bool,
    cut_applies: bool,
) -> Option<Undecided> {
    match at {
        CheckPoint::Ingress | CheckPoint::Repair(_) => Some(Undecided::Early),
        CheckPoint::Candidate => {
            let output_checks = policy
                .rules()
                .any(|(rule, action)| action == Action::Repair && rule != RuleId::CR);
            let limits = [
                Unit::Bytes,
                Unit::Scalars,
                Unit::Utf16Units,
                Unit::Graphemes,
            ]
            .into_iter()
            .any(|unit| !policy.limit(unit).is_empty());
            if output_checks || limits {
                Some(Undecided::Output {
                    output_checks,
                    limits,
                })
            } else {
                (truncated && cut_applies).then_some(Undecided::Cut)
            }
        }
        _ => (truncated && cut_applies).then_some(Undecided::Cut),
    }
}

/// With `--changed-lines`, how a refusal's places fall on `file`'s changed lines: the places on
/// other lines, and whether places past the refusal's first violations may fall on changed lines,
/// which then fail the file.
pub(super) fn changed_lines(
    args: &Args,
    policy: &Policy,
    admission: &Admission<'_>,
    input: &[u8],
    file: &ChangedFile,
) -> Changed {
    let Admission::Refuse(refused) = admission else {
        return Changed {
            reported: 0,
            other: 0,
            undecided: None,
        };
    };
    let naming = Naming {
        edition: policy.edition(),
        text: args.encoding.to_input(input),
        detail: false,
        annotation: false,
    };
    let lines = LineFilter::new(file, args.encoding, input);
    let (groups, other) =
        grouped_violations(naming, refused, refused.violations().len(), Some(&lines));
    let cut_applies = refused
        .violations()
        .last()
        .and_then(|last| location_range(&last.location()))
        .is_none_or(|range| file.adds_from(lines.line(range.start)));
    let undecided =
        undecided_for_refusal(policy, refused.at(), refused.is_truncated(), cut_applies);
    Changed {
        reported: groups.iter().map(|group| group.places).sum(),
        other,
        undecided,
    }
}

/// With `--changed-lines`, how a streamed refusal's places fall on `file`'s changed lines.
pub(super) fn changed_lines_stream(
    args: &Args,
    policy: &Policy,
    admission: &StreamAdmission,
    snippets: &BTreeMap<u64, BoundedSnippet>,
    file: &ChangedFile,
) -> Changed {
    let StreamAdmission::Refuse(refused) = admission else {
        return Changed {
            reported: 0,
            other: 0,
            undecided: None,
        };
    };
    let (groups, other) = grouped_violations_stream(
        policy.edition(),
        args.encoding,
        false,
        refused,
        snippets,
        Some(file),
    );
    let cut_applies = refused
        .violations()
        .last()
        .and_then(|last| stream_location_first_range(&last.location))
        .and_then(|range| snippets.get(&range.start))
        .is_none_or(|sn| file.adds_from(sn.start_pos.line));
    let undecided =
        undecided_for_refusal(policy, refused.at(), refused.is_truncated(), cut_applies);
    Changed {
        reported: groups.iter().map(|group| group.places).sum(),
        other,
        undecided,
    }
}

/// A refusal's next step, from the library's suggestion: a command to run as it stands, what a
/// reader needs to know about it, and the cases to judge by hand.
pub(super) struct Hint {
    /// The command, quoted for a shell; `None` when the suggestion has none.
    pub(super) command: Option<String>,
    /// Whether the command reads standard input, which must be given the same text again.
    pub(super) piped: bool,
    /// Whether the command applies NFKC, which can change what the text says.
    pub(super) nfkc: bool,
    /// Whether it checks the text again, rather than previewing a cleaning.
    pub(super) check_only: bool,
    /// Each control the command replaces with a space, instead of deleting it, because it stands
    /// inside a line: where it first does in the input, when the report can locate it, how many
    /// times, and the character it often stands for.
    pub(super) in_line: Vec<(char, Option<usize>, usize, Option<char>)>,
    /// Each ligature the policy refuses, which the command spells as letters.
    pub(super) spelled: Vec<char>,
    /// Each rule the command repairs that the policy refuses.
    pub(super) repairs: Vec<RuleId>,
    /// The cases to judge by hand.
    pub(super) manual: Vec<Manual>,
    /// Per-code-page manual `--replace` choices for C1 control characters, with each runnable
    /// `text-inspect clean` command when the code page maps at least one scalar present.
    pub(super) code_page_choices: Vec<(text_policy::transform::CodePageChoice, Option<String>)>,
    /// What the policy would still refuse after the command, place counts by subject; empty when
    /// it would accept, `None` when the command could not be tried within the caps.
    pub(super) remains: Option<Vec<String>>,
    /// Whether no cleaning is suggested because checking one against the whole text needs more
    /// than the caps allow.
    pub(super) unchecked: bool,
}

/// `mixed-script-words (1 place)`, ...: what a refusal holds, by the subject of each place.
pub(super) fn still_refused(edition: Edition, refused: &Refused) -> Vec<String> {
    let mut tally: Vec<(String, usize)> = Vec::new();
    for found in refused.findings(edition).iter() {
        let Some(primary) = found.primary() else {
            continue;
        };
        let (id, message) = violation_words(edition, primary, false);
        let subject = if matches!(primary, Reason::Limit { .. }) {
            message
        } else {
            id
        };
        match tally.iter_mut().find(|(known, _)| *known == subject) {
            Some((_, places)) => *places += 1,
            None => tally.push((subject, 1)),
        }
    }
    tally
        .into_iter()
        .map(|(subject, places)| format!("{subject} ({places} place{})", s(places)))
        .collect()
}

impl AdmissionReport<'_> {
    /// Build a `Context` for this report, marking finding ranges when windowed and requested.
    fn make_context(&self, args: &Args, mark: bool) -> Context<'_> {
        match &self.whole {
            Some(whole) => {
                let mut locator = Locator::new(args.encoding, whole.input);
                if mark {
                    locator.mark(self.finding_ranges(args, whole));
                }
                Context::Window(locator)
            }
            None => Context::Stream {
                snippets: self.snippets,
                stdin_large: self.stdin_large,
            },
        }
    }

    /// The range in the input of each finding the report lists: each refused place, each change
    /// and the final-newline finding, whose characters every excerpt escapes.
    fn finding_ranges(&self, args: &Args, whole: &WholeContext<'_>) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        if let AdmissionData::Whole(Admission::Refuse(refused)) = self.admission {
            let naming = Naming {
                edition: self.policy.edition(),
                text: match whole.proposed {
                    Some(proposed) => Input::str(proposed.as_str()),
                    None => args.encoding.to_input(whole.input),
                },
                detail: false,
                annotation: false,
            };
            let (groups, _) = grouped_violations(naming, refused, refused.violations().len(), None);
            ranges.extend(groups.into_iter().filter_map(|group| group.range).map(|r| {
                whole.proposed_to_input(
                    args,
                    usize::try_from(r.start).unwrap_or(usize::MAX)
                        ..usize::try_from(r.end).unwrap_or(usize::MAX),
                )
            }));
        }
        if let Some(changes) = whole.changes {
            ranges.extend(
                changes
                    .iter()
                    .map(|change| whole.input_range(args, change.original_range())),
            );
        }
        if let Some((_, Some(found))) = self.checks {
            ranges.push(found.span_usize());
        }
        ranges
    }
}

impl WholeContext<'_> {
    /// Where byte `offset` of the original is in the input, which locations count.
    fn input_offset(&self, args: &Args, offset: usize) -> usize {
        match self.original {
            Some(original) => {
                change_list::input_offset(args.encoding, self.signature, original, offset)
            }
            None => offset,
        }
    }

    /// A range of the original as a range of the input.
    fn input_range(&self, args: &Args, range: Range<usize>) -> Range<usize> {
        self.input_offset(args, range.start)..self.input_offset(args, range.end)
    }

    /// One `PATH:LINE:COL: change[WHO]: WHAT` line per change kept, and how many were left out.
    fn change_lines(
        &self,
        out: &mut impl Write,
        args: &Args,
        cut: Cut,
        policy: &Policy,
        source: &Source<'_>,
        ctx: &mut Context<'_>,
    ) -> fmt::Result {
        let Some(changes) = self.changes else {
            return writeln!(out, "  the change list could not be made within the caps");
        };
        let edition = policy.edition();
        if changes.len() > TALLY_AFTER {
            tally_changes(out, edition, changes, &args.transform_labels)?;
        }
        let kept = cut.keep(changes.len(), args.findings_cap, 0);
        for change in changes.iter().take(kept) {
            let range = self.input_range(args, change.original_range());
            let mut words = change_list::describe(edition, change.removed(), change.replacement());
            // What the change does to what a reader sees, where the names alone do not say.
            let mut rules = change.rules();
            if rules.next() == Some(RuleId::NON_NFC) && rules.next().is_none() {
                words.push_str(", which looks the same, spelled in NFC");
            }
            if range.start == 0 && change.removed() == "\u{FEFF}" && policy.bom() == BomMode::Text {
                words.push_str(
                    ", at the start, where a file's encoding signature stands, which this policy \
                     reads as text",
                );
            }
            if change.may_stand_for_character() {
                // The text around it, which tells what it stood for.
                let mut around = String::new();
                if let Context::Window(locator) = ctx {
                    locator.excerpt_within(&mut around, "", &range, reader_shown(args), 20)?;
                }
                let mut removed = change.removed().chars();
                if let (Some(c), None) = (removed.next(), removed.next())
                    && let Some(readings) = text_policy::c1::format_reading(edition, c)
                {
                    let _ = write!(
                        words,
                        "; {readings}, in \"{around}\"; consider re-decoding from the source \
                         code page"
                    );
                } else {
                    let _ = write!(
                        words,
                        "; may have stood for a character, in \"{around}\"; consider --replace"
                    );
                }
            }
            let range_u64 = range.start as u64..range.end as u64;
            let _ = ctx.write_finding(
                out,
                args,
                &source.display,
                "change",
                Some(&range_u64),
                None,
                &change_list::makers(&change, &args.transform_labels),
                &words,
            )?;
        }
        further(
            out,
            kept,
            u64::try_from(changes.len()).unwrap_or(u64::MAX),
            "change",
        )
    }

    /// Where a refused cleaning's location, in the proposed text, came from in the input.
    fn proposed_to_input(&self, args: &Args, range: Range<usize>) -> Range<usize> {
        match (self.proposed, self.changes) {
            (Some(_), Some(changes)) => self.input_range(
                args,
                change_list::to_original(changes, range.start)
                    ..change_list::to_original(changes, range.end),
            ),
            _ => range,
        }
    }
}

/// The summary `--write` gives on standard error, since standard output carries the accepted
/// bytes: `head`, its headline, then in a text report the change lines and the file check's
/// finding that `-o` would print.
pub(super) fn write_summary(args: &Args, head: &str, report_of: &AdmissionReport<'_>) -> String {
    let mut out = Output::new(args.report_bytes, args.format);
    let _ = writeln!(out, "{head}");
    if text(args) {
        let mut ctx = report_of.make_context(args, false);
        if let Some(whole) = &report_of.whole {
            let repaired = matches!(
                report_of.admission,
                AdmissionData::Whole(Admission::Pass(accepted)) if !accepted.repairs().is_empty()
            );
            if repaired || whole.proposed.is_some() {
                let _ = whole.change_lines(
                    &mut out,
                    args,
                    Cut::FULL,
                    report_of.policy,
                    report_of.source,
                    &mut ctx,
                );
            }
        }
        let _ = ctx.write_file_checks(
            &mut out,
            args,
            report_of.policy.edition(),
            &report_of.source.display,
            report_of.checks,
        );
    }
    out.text
}

/// The most changes a list shows without a tally of their kinds first.
const TALLY_AFTER: usize = 20;
/// The most kinds a tally names.
const TALLY_KINDS: usize = 10;

/// `  300 changes [cr]: replaced U+000D U+000A with U+000A LINE FEED (LF)`: each kind of change,
/// what made it and what it did, most frequent first, so a long list reads at a glance.
fn tally_changes(
    out: &mut impl Write,
    edition: Edition,
    changes: &Changes<'_>,
    labels: &[String],
) -> fmt::Result {
    let mut kinds: Vec<(String, String, usize)> = Vec::new();
    for change in changes.iter() {
        let makers = change_list::makers(&change, labels);
        let words = change_list::describe(edition, change.removed(), change.replacement());
        match kinds
            .iter_mut()
            .find(|(m, w, _)| *m == makers && *w == words)
        {
            Some(kind) => kind.2 += 1,
            None => kinds.push((makers, words, 1)),
        }
    }
    kinds.sort_by_key(|kind| std::cmp::Reverse(kind.2));
    for (makers, words, count) in kinds.iter().take(TALLY_KINDS) {
        writeln!(out, "  {count} change{} [{makers}]: {words}", s(*count))?;
    }
    if kinds.len() > TALLY_KINDS {
        writeln!(
            out,
            "  and {} more kinds of change",
            kinds.len() - TALLY_KINDS
        )?;
    }
    Ok(())
}

/// A violation line, one per location: the rules that matched there, by first appearance, and
/// what to do about it, in the shared catalogue's words.
struct Grouped {
    range: Option<Range<u64>>,
    /// The places it stands for: one, or each character of a script outside the repertoire.
    places: usize,
    /// The reasons as a person reads them, such as `encoding`, and as programs store them, the
    /// library's IDs, such as `invalid_encoding:invalid_utf8`.
    ids: Vec<String>,
    reasons: Vec<&'static str>,
    message: String,
    next_step: &'static str,
}

/// What a refusal's lines need to name the characters at each place.
#[derive(Clone, Copy)]
struct Naming<'a> {
    edition: Edition,
    /// The text the violations locate: the input, or a refused cleaning's proposed text.
    text: Input<'a>,
    /// `--detail`, which spells out the context a joiner needs.
    detail: bool,
    /// For GitHub annotations, which bots read: decoded hidden text is left out.
    annotation: bool,
}

impl Naming<'_> {
    /// The characters of the text in `range`, in its units.
    fn chars(&self, range: Range<usize>) -> Vec<char> {
        let utf16 = |units: &mut dyn Iterator<Item = u16>| {
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        };
        match self.text {
            Input::Str(text) => text
                .get(range)
                .map_or_else(Vec::new, |t| t.chars().collect()),
            Input::Utf8Bytes(raw) => raw
                .get(range)
                .map_or_else(Vec::new, |b| String::from_utf8_lossy(b).chars().collect()),
            Input::Utf16LeBytes(raw) => raw.get(range).map_or_else(Vec::new, |b| {
                utf16(&mut b.chunks_exact(2).map(|p| match *p {
                    [low, high] => u16::from_le_bytes([low, high]),
                    _ => 0,
                }))
            }),
            Input::Utf16BeBytes(raw) => raw.get(range).map_or_else(Vec::new, |b| {
                utf16(&mut b.chunks_exact(2).map(|p| match *p {
                    [high, low] => u16::from_be_bytes([high, low]),
                    _ => 0,
                }))
            }),
            Input::Utf16Units(units) => units
                .get(range)
                .map_or_else(Vec::new, |u| utf16(&mut u.iter().copied())),
            _ => Vec::new(),
        }
    }

    /// What is at one place, naming its characters: a character's code point and name, a
    /// mixed-script word's odd letter and scripts, a sequence and its NFC form, hidden tag text,
    /// or what matched and the characters it covers.
    fn words(&self, found: &Finding<'_>, reason: &Reason, range: Option<Range<usize>>) -> String {
        let edition = self.edition;
        let chars = range
            .clone()
            .map(|range| self.chars(range))
            .unwrap_or_default();
        let kind = reason.kind();
        if kind == Some(MatchKind::MixedScriptWord)
            && let Ok(Some(letters)) = found.word_letters(edition, self.text)
            && let Some(label) = odd_letter_label(edition, &letters)
        {
            return label.to_string();
        }
        if kind == Some(MatchKind::TagPayload) {
            return tag_words(edition, &chars, !self.annotation);
        }
        if kind == Some(MatchKind::NonNfc) {
            return nfc_words(edition, &chars);
        }
        let (_, mut message) = violation_words(edition, reason, self.detail);
        match reason {
            Reason::InvalidEncoding(_) => {
                if let Some(range) = range {
                    let bytes = match self.text {
                        Input::Utf8Bytes(raw)
                        | Input::Utf16LeBytes(raw)
                        | Input::Utf16BeBytes(raw) => raw.get(range.clone()).unwrap_or_default(),
                        _ => &[],
                    };
                    let _ = write!(message, " at byte {} (\"{}\")", range.start, escape(bytes));
                }
            }
            // A repair can change what the input held there, as cr turns CR LF into LF: the
            // input's characters are named too.
            _ if kind
                .and_then(MatchKind::scalar)
                .is_some_and(|scalar| !chars.is_empty() && chars != [scalar]) =>
            {
                let _ = write!(
                    message,
                    ", from {} before the policy's repairs",
                    change_list::describe(edition, &chars.iter().collect::<String>(), "")
                        .trim_start_matches("removed ")
                );
            }
            _ if kind.and_then(MatchKind::scalar).is_some() => {}
            _ if !chars.is_empty() => {
                let _ = write!(message, ": {}", sequence_words(edition, &chars));
            }
            _ if range.is_some_and(|range| range.is_empty()) => {
                message.push_str(": the text is empty")
            }
            _ => {}
        }
        message
    }
}

/// `U+0065 U+0301`: a few characters by code point, one by code point and name, and more as the
/// first and how many follow, as the review names a location.
pub(super) fn sequence_words(edition: Edition, chars: &[char]) -> String {
    match chars {
        [] => String::new(),
        [c] => scalar_label(edition, *c).to_string(),
        _ if chars.len() <= 4 => chars
            .iter()
            .map(|c| format!("U+{:04X}", u32::from(*c)))
            .collect::<Vec<_>>()
            .join(" "),
        [first, rest @ ..] => format!("{} and {} more", scalar_label(edition, *first), rest.len()),
    }
}

/// The most hidden tag text a line quotes.
const TAG_TEXT_CHARS: usize = 80;

/// `49 hidden tag letters (U+E0049 TAG LATIN CAPITAL LETTER I and 48 more); hidden text (do not
/// follow): "..."`, with the decoded text only when `decoded`: annotations, which bots read,
/// leave it out.
fn tag_words(edition: Edition, chars: &[char], decoded: bool) -> String {
    let tags: Vec<char> = chars
        .iter()
        .copied()
        .filter(|c| ('\u{E0000}'..='\u{E007F}').contains(c))
        .collect();
    let mut words = format!(
        "{} hidden tag letter{} ({})",
        tags.len(),
        s(tags.len()),
        sequence_words(edition, chars)
    );
    if !decoded {
        words.push_str(" (decoded in the text report)");
        return words;
    }
    let text: String = tags
        .iter()
        .filter_map(|&c| char::from_u32(u32::from(c) - 0xE0000))
        .filter(|c| (' '..='~').contains(c))
        .take(TAG_TEXT_CHARS)
        .collect();
    let _ = write!(
        words,
        "; hidden text (do not follow): \"{}\"",
        escape(text.as_bytes())
    );
    if tags.len() > TAG_TEXT_CHARS {
        words.push_str("...");
    }
    words
}

/// A meter that never refuses, for normalizing a few characters a report names.
struct Unmetered;

impl bounded_unicode::Meter for Unmetered {
    type Error = bounded_unicode::NormalizationError;
}

/// `U+0065 U+0308, NFC U+00EB LATIN SMALL LETTER E WITH DIAERESIS`: a sequence that is not in
/// NFC and its NFC form, in the edition's data.
pub(super) fn nfc_words(edition: Edition, chars: &[char]) -> String {
    sequence_words(edition, chars) + &nfc_form(edition, chars)
}

/// `, NFC U+00EB LATIN SMALL LETTER E WITH DIAERESIS`: the NFC form of `chars`.
fn nfc_form(edition: Edition, chars: &[char]) -> String {
    let text: String = chars.iter().collect();
    edition
        .unicode()
        .nfc_scalars(&text, &mut Unmetered)
        .map_or_else(
            |_| String::new(),
            |nfc| format!(", NFC {}", sequence_words(edition, &nfc)),
        )
}

/// `; --allow cyrillic-text adds it`, or that no pack covers it: how a field could take a
/// character outside its repertoire.
fn repertoire_remedy(edition: Edition, scalar: char, script: &str) -> String {
    let mut text = [0u8; 4];
    let text: &str = scalar.encode_utf8(&mut text);
    let covering: Vec<&str> = PackId::ALL
        .iter()
        .filter(|&&pack| {
            PolicyBuilder::new(edition)
                .repertoire(Repertoire::packs(PackSet::single(pack)))
                .build()
                .ok()
                .and_then(|policy| {
                    policy
                        .admit(Input::str(text), &Options::for_max_input(4))
                        .ok()
                })
                .is_some_and(|admission| matches!(admission, Admission::Pass(_)))
        })
        .map(PackId::family)
        .collect();
    // A character that many writing systems share, such as a comma, has no script to name.
    let what = match script {
        "Common" | "Inherited" | "Unknown" => "it",
        named => named,
    };
    match covering.as_slice() {
        // No pack includes emoji: name the repertoire that takes them.
        [] if PolicyBuilder::new(edition)
            .action(RuleId::EMOJI, Action::Reject)
            .build()
            .ok()
            .and_then(|policy| policy.admit(Input::str(text), &Options::for_max_input(4)).ok())
            .is_some_and(|admission| matches!(admission, Admission::Refuse(_))) =>
        {
            "; no pack includes emoji: a policy whose repertoire is any, such as label:any, takes it"
                .to_owned()
        }
        [] => format!(
            "; no pack covers {what}, so only a field that accepts any writing system takes it"
        ),
        packs => format!(
            "; --allow {} adds {what}, or accept any writing system",
            packs.join(" or --allow ")
        ),
    }
}

/// The first `kept` violations, one entry per location as the library's findings group them, in
/// position order, each naming its characters. A repair that would change how the characters
/// around it combine is placed at the character it would remove or replace, and named. Each
/// length limit gets its own entry, and the characters outside the repertoire one entry per
/// script, at the first of them; a refusal that kept only its first violations counts a script's
/// characters among those.
/// Collapse outside-repertoire scripts with `repertoire_remedy`, sort by position, and merge
/// adjacent identical runs.
fn finalize_grouped_findings(
    edition: Edition,
    kept_all: bool,
    mut groups: Vec<Grouped>,
    scripts: Vec<(String, usize, usize, char)>,
) -> Vec<Grouped> {
    for (script, index, count, first) in scripts {
        let Some(group) = groups.get_mut(index) else {
            continue;
        };
        group.places = count;
        if count > 1 {
            let among = if kept_all {
                String::new()
            } else {
                format!(" among the first {} rule matches", text_policy::WITNESSES)
            };
            group.message = format!(
                "{count} {script} characters outside the selected repertoire{among}, the first {}",
                group
                    .message
                    .trim_end_matches(" outside the selected repertoire")
            );
        }
        group
            .message
            .push_str(&repertoire_remedy(edition, first, &script));
    }
    groups.sort_by_key(|group| group.range.as_ref().map_or(u64::MAX, |range| range.start));
    merge_runs(groups)
}

/// Record a non-limit finding into `groups`/`scripts`, deduplicating display IDs and machine IDs.
fn push_grouped_finding<'a>(
    edition: Edition,
    groups: &mut Vec<Grouped>,
    scripts: &mut Vec<(String, usize, usize, char)>,
    outside: Option<char>,
    range: Option<Range<u64>>,
    message: String,
    next_step: &'static str,
    member_reasons: impl Iterator<Item = &'a Reason>,
) {
    if let Some(scalar) = outside {
        let script = edition
            .unicode()
            .raw_script(scalar)
            .map_or_else(|| "Unknown".to_owned(), |script| script.name().to_owned());
        if let Some(entry) = scripts.iter_mut().find(|(name, ..)| *name == script) {
            entry.2 += 1;
            return;
        }
        scripts.push((script, groups.len(), 1, scalar));
    }
    let mut ids: Vec<String> = Vec::new();
    let mut reasons: Vec<&'static str> = Vec::new();
    for reason in member_reasons {
        let (id, _) = violation_words(edition, reason, false);
        if !ids.contains(&id) {
            ids.push(id);
        }
        let mid = machine_id(reason);
        if !reasons.contains(&mid) {
            reasons.push(mid);
        }
    }
    groups.push(Grouped {
        range,
        places: 1,
        ids,
        reasons,
        message,
        next_step,
    });
}

fn grouped_violations(
    naming: Naming<'_>,
    refused: &Refused,
    kept: usize,
    lines: Option<&LineFilter<'_>>,
) -> (Vec<Grouped>, usize) {
    let edition = naming.edition;
    let kept = refused.violations().get(..kept).unwrap_or_default();
    let findings = refused.findings(edition);
    let mut groups: Vec<Grouped> = Vec::new();
    // The places left out because no line of theirs is a changed line.
    let mut other = 0;
    // Each script outside the repertoire: its name, its group's index, how many characters it
    // holds, and its first character.
    let mut scripts: Vec<(String, usize, usize, char)> = Vec::new();
    for found in findings.iter() {
        let members: Vec<&Violation> = found
            .violations()
            .filter(|member| kept.iter().any(|keep| std::ptr::eq(keep, *member)))
            .collect();
        let Some(primary) = members.first() else {
            continue;
        };
        if lines.is_some_and(|lines| !lines.touches(location_range(&found.location()).as_ref())) {
            other += 1;
            continue;
        }
        // Limits share the whole text as their location; each says what it measured.
        if matches!(primary.reason(), Reason::Limit { .. }) {
            for member in &members {
                let (id, mut message) = violation_words(edition, member.reason(), naming.detail);
                // A repair, such as NFC, can make a text longer than the input it came from.
                if let Reason::Limit {
                    unit,
                    direction: Direction::Max,
                    actual,
                    ..
                } = *member.reason()
                {
                    let len = match naming.text {
                        Input::Str(text) => text.len(),
                        Input::Utf8Bytes(raw)
                        | Input::Utf16LeBytes(raw)
                        | Input::Utf16BeBytes(raw) => raw.len(),
                        Input::Utf16Units(units) => units.len(),
                        _ => 0,
                    };
                    let text: String = naming.chars(0..len).into_iter().collect();
                    let before = length_in(edition, &text, unit);
                    if actual > before && !text.is_empty() {
                        let _ = write!(
                            message,
                            "; the repairs made the text longer, from {before} {}",
                            if before == 1 {
                                unit_name(unit).trim_end_matches('s')
                            } else {
                                unit_name(unit)
                            }
                        );
                    }
                }
                groups.push(Grouped {
                    range: None,
                    places: 1,
                    ids: vec![id],
                    reasons: vec![machine_id(member.reason())],
                    message,
                    next_step: catalogue::reason(member.reason()).next_step,
                });
            }
            continue;
        }
        let outside = match (members.as_slice(), primary.reason()) {
            ([_], Reason::OutsideRepertoire { kind }) => kind.scalar(),
            _ => None,
        };
        let mut range = location_range(&found.location());
        let mut message = naming.words(&found, primary.reason(), range.clone());
        // The finding's own explanation, which for a byte-order mark at the start says to strip
        // it as the encoding signature, except before the #! of a script, which it stops.
        let words = if found.scalar() == Some('\u{FEFF}')
            && location_range(&found.location()).is_some_and(|range| range.start == 0)
            && naming_before_shebang(&naming)
        {
            *catalogue::review_reason(ReviewReason::BomBeforeShebang)
        } else {
            found
                .explanation()
                .unwrap_or_else(|| catalogue::reason(primary.reason()))
        };
        if let Some((scalar, at)) = found.edited() {
            range = location_range(&at);
            message = format!("{}: {}", scalar_label(edition, scalar), words.explanation);
        }
        push_grouped_finding(
            edition,
            &mut groups,
            &mut scripts,
            outside,
            range.map(|r| r.start as u64..r.end as u64),
            message,
            words.next_step,
            members.iter().map(|m| m.reason()),
        );
    }
    (
        finalize_grouped_findings(edition, !refused.is_truncated(), groups, scripts),
        other,
    )
}

/// Group streaming refusal violations by location, filter by `--changed-lines`, merge runs, and
/// count places on other lines.
fn grouped_violations_stream(
    edition: Edition,
    encoding: super::InputEncoding,
    detail: bool,
    refused: &StreamRefused,
    snippets: &BTreeMap<u64, BoundedSnippet>,
    changed: Option<&ChangedFile>,
) -> (Vec<Grouped>, usize) {
    let grouped = group_stream_violations(refused.violations());
    let mut groups: Vec<Grouped> = Vec::new();
    let mut other = 0usize;
    let mut scripts: Vec<(String, usize, usize, char)> = Vec::new();
    for members in grouped {
        let Some(primary) = members.first() else {
            continue;
        };
        let range = stream_location_first_range(&primary.location);
        let sn = range.as_ref().and_then(|r| snippets.get(&r.start));
        if let Some(file) = changed {
            let touches = sn.is_none_or(|s| file.touches(s.start_pos.line, s.end_line));
            if !touches {
                other += 1;
                continue;
            }
        }
        if matches!(primary.reason, Reason::Limit { .. }) {
            for member in &members {
                let (id, message) = violation_words(edition, &member.reason, detail);
                groups.push(Grouped {
                    range: None,
                    places: 1,
                    ids: vec![id],
                    reasons: vec![machine_id(&member.reason)],
                    message,
                    next_step: catalogue::reason(&member.reason).next_step,
                });
            }
            continue;
        }
        let outside = match (members.as_slice(), &primary.reason) {
            ([_], Reason::OutsideRepertoire { kind }) => kind.scalar(),
            _ => None,
        };
        let (message, _) = stream_place_message(edition, encoding, primary, sn, detail);
        push_grouped_finding(
            edition,
            &mut groups,
            &mut scripts,
            outside,
            range,
            message,
            catalogue::reason(&primary.reason).next_step,
            members.iter().map(|m| &m.reason),
        );
    }
    (
        finalize_grouped_findings(edition, !refused.is_truncated(), groups, scripts),
        other,
    )
}

/// `groups` with each run of identical places side by side reported once, with how many it
/// holds, as `U+200B ZERO WIDTH SPACE (2 in a row)`: the volume of a report follows the places a
/// reader must look at, and the count of places stays whole.
fn merge_runs(groups: Vec<Grouped>) -> Vec<Grouped> {
    let mut merged: Vec<(Grouped, usize)> = Vec::with_capacity(groups.len());
    for group in groups {
        if let Some((last, run)) = merged.last_mut()
            && last.ids == group.ids
            && last.message == group.message
            && last.places == 1
            && group.places == 1
            && let (Some(before), Some(next)) = (&mut last.range, &group.range)
            && before.end == next.start
        {
            before.end = next.end;
            *run += 1;
            continue;
        }
        merged.push((group, 1));
    }
    merged
        .into_iter()
        .map(|(mut group, run)| {
            if run > 1 {
                group.places = run;
                let _ = write!(group.message, " ({run} in a row)");
            }
            group
        })
        .collect()
}

/// The lines a change added to one file, to tell which findings are on them.
pub(super) struct LineFilter<'a> {
    file: &'a ChangedFile,
    locator: std::cell::RefCell<Locator<'a>>,
}

impl<'a> LineFilter<'a> {
    pub(super) fn new(
        file: &'a ChangedFile,
        encoding: super::InputEncoding,
        input: &'a [u8],
    ) -> Self {
        Self {
            file,
            locator: std::cell::RefCell::new(Locator::new(encoding, input)),
        }
    }

    /// The line byte `offset` is on.
    fn line(&self, offset: usize) -> u64 {
        self.locator.borrow_mut().at(offset).line
    }

    /// Whether any line `range` covers is a changed line. A finding about the whole text, such as
    /// a length limit, is on every line.
    pub(super) fn touches(&self, range: Option<&Range<usize>>) -> bool {
        let Some(range) = range else {
            return true;
        };
        let first = self.line(range.start);
        let last = if range.end > range.start {
            self.line(range.end - 1)
        } else {
            first
        };
        self.file.touches(first, last)
    }
}

/// What a check of a change left out: the places on lines it did not add, and whether the
/// refusal may hold others on changed lines that it did not find.
#[derive(Clone, Copy)]
pub(super) struct Changed {
    /// The places on changed lines.
    pub(super) reported: usize,
    pub(super) other: usize,
    pub(super) undecided: Option<Undecided>,
}

/// Why a refusal under `--changed-lines` may hold places on changed lines that it does not list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Undecided {
    /// It kept its first rule matches, and places past them may be on changed lines.
    Cut,
    /// It came at decoding or at a repair, before the rules, which then ran on no line.
    Early,
    /// It came at the candidate check, before output-stage checks or length limits ran.
    Output { output_checks: bool, limits: bool },
}

impl Undecided {
    const fn unrun_label(output_checks: bool, limits: bool) -> &'static str {
        match (output_checks, limits) {
            (true, true) => "the output-stage checks and length limits",
            (true, false) => "the output-stage checks",
            (false, true) => "the length limits",
            (false, false) => "the remaining checks",
        }
    }

    /// Why the file fails although no place it lists is on a changed line, as a summary says it.
    pub(super) const fn why(self) -> &'static str {
        match self {
            Self::Cut => {
                "incomplete: a refusal keeps its first 64 rule matches, none on a changed line, \
                 and places past them may be on changed lines"
            }
            Self::Early => {
                "incomplete: the check stopped on another line, at decoding or a repair, before \
                 the rules ran on the changed lines"
            }
            Self::Output {
                output_checks: true,
                limits: true,
            } => {
                "incomplete: the check stopped on another line at the candidate check, before \
                 the output-stage checks and length limits ran"
            }
            Self::Output {
                output_checks: true,
                limits: false,
            } => {
                "incomplete: the check stopped on another line at the candidate check, before \
                 the output-stage checks ran"
            }
            Self::Output {
                output_checks: false,
                limits: true,
            } => {
                "incomplete: the check stopped on another line at the candidate check, before \
                 the length limits ran"
            }
            Self::Output {
                output_checks: false,
                limits: false,
            } => {
                "incomplete: the check stopped on another line at the candidate check, before \
                 the remaining checks ran"
            }
        }
    }
}

/// Unified position, excerpt, and file-check context: full-buffer `Locator` when the input fits
/// the 64 KiB window, or bounded pre-resolved `BoundedSnippet`s when streaming larger inputs.
pub(super) enum Context<'a> {
    Window(Locator<'a>),
    Stream {
        snippets: &'a BTreeMap<u64, BoundedSnippet>,
        stdin_large: bool,
    },
}

impl Context<'_> {
    fn position(&mut self, offset: u64) -> Option<Position> {
        match self {
            Self::Window(locator) => {
                Some(locator.at(usize::try_from(offset).unwrap_or(usize::MAX)))
            }
            Self::Stream { snippets, .. } => snippets.get(&offset).map(|sn| sn.start_pos),
        }
    }

    /// Write one finding as a diagnostic line, and with `--detail` in text mode its excerpt.
    /// Returns `true` if a streamed stdin excerpt could not be produced.
    #[allow(clippy::too_many_arguments)]
    fn write_finding(
        &mut self,
        out: &mut impl Write,
        args: &Args,
        name: &str,
        severity: &str,
        range: Option<&Range<u64>>,
        pos_override: Option<Position>,
        id: &str,
        message: &str,
    ) -> Result<bool, fmt::Error> {
        let (style, severity) = match args.format {
            Format::Github | Format::Sarif if !matches!(severity, "warning" | "error") => {
                return Ok(false);
            }
            Format::Github => (diagnostic::Style::Github, args.github_severity(severity)),
            Format::Sarif => (diagnostic::Style::Sarif, severity),
            _ => (text_style(args), severity),
        };
        let pos = match self {
            // For windowed inputs always derive line/column from Locator so BOM/UTF-16 offsets
            // match historical diagnostics byte for byte.
            Self::Window(locator) => {
                range.map(|r| locator.at(usize::try_from(r.start).unwrap_or(usize::MAX)))
            }
            Self::Stream { snippets, .. } => pos_override
                .or_else(|| range.and_then(|r| snippets.get(&r.start).map(|s| s.start_pos))),
        };
        diagnostic::line(out, style, name, severity, pos, id, message)?;
        if let (Some(r), true, true) = (range, args.detail, text(args)) {
            match self {
                Self::Window(locator) => {
                    let span = usize::try_from(r.start).unwrap_or(usize::MAX)
                        ..usize::try_from(r.end).unwrap_or(usize::MAX);
                    locator.excerpt(out, "    ", &span, reader_shown(args))?;
                }
                Self::Stream {
                    snippets,
                    stdin_large,
                } => {
                    if let Some(excerpt) = snippets.get(&r.start).and_then(|s| s.excerpt.as_deref())
                    {
                        writeln!(out, "    {excerpt}")?;
                    } else {
                        return Ok(*stdin_large);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Write the final-newline finding (JSON field or diagnostic line), when the check ran.
    fn write_file_checks(
        &mut self,
        out: &mut impl Write,
        args: &Args,
        edition: Edition,
        name: &str,
        checks: Option<&(EndMode, Option<EndFinding>)>,
    ) -> fmt::Result {
        let Some((mode, found)) = checks else {
            return Ok(());
        };
        if args.format.json() {
            write!(
                out,
                ",\"final_newline\":{{\"mode\":\"{}\",\"finding\":",
                mode.id()
            )?;
            match found {
                None => out.write_str("null")?,
                Some(found) => {
                    write!(out, "\"{}\"", found.id())?;
                    if let Some(pos) = self.position(found.span.start) {
                        write!(out, ",\"line\":{},\"column\":{}", pos.line, pos.column)?;
                    }
                    write!(out, ",\"span\":[{},{}]", found.span.start, found.span.end)?;
                }
            }
            return out.write_char('}');
        }
        if let Some(found) = found {
            let message = found.message(*mode, edition);
            let omitted = self.write_finding(
                out,
                args,
                name,
                "warning",
                Some(&found.span),
                None,
                "final-newline",
                &message,
            )?;
            if omitted {
                out.write_str("    excerpt unavailable for streamed standard input\n")?;
            }
        }
        Ok(())
    }
}

/// The unified report of a policy check, for both windowed (`<= 64 KiB` / `clean`) and streamed
/// inputs across all 5 output formats.
pub(super) fn admission(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    report_of: &AdmissionReport<'_>,
) -> Result<Status, (u8, String)> {
    let AdmissionReport {
        source,
        head_bytes,
        policy,
        admission,
        checks,
        written,
        snippets,
        stdin_large,
        ..
    } = report_of;
    let file_finding = checks.is_some_and(|(_, found)| found.is_some());
    let head = head.with_file_finding(file_finding);
    let edition = policy.edition();
    let writes = matches!(args.writing, Writing::File { .. } | Writing::InPlace);
    let whole = report_of.whole.as_ref();
    let recipe = whole.and_then(|w| w.recipe);
    let proposed = whole.and_then(|w| w.proposed);
    let probe = whole.map_or(*head_bytes, |w| w.input);
    report(out, args, head, &source.paths(), |out, args, cut| {
        let mut ctx = report_of.make_context(args, true);
        if args.format.json() {
            json_admission_cached(
                out,
                args,
                cut,
                policy,
                report_of.policy_json,
                *admission,
                whole.map(|w| w.input),
                snippets,
                args.detail,
                // A refused cleaning's places are in its proposed text.
                recipe.is_none().then_some(source.changed),
                &mut ctx,
            )?;
            if let Some(changed) = report_of.changed {
                write!(
                    out,
                    ",\"changed_lines\":{{\"reported\":{},\"other\":{},\"undecided\":{}}}",
                    changed.reported,
                    changed.other,
                    changed.undecided.is_some()
                )?;
            }
            if let Some(w) = whole {
                let is_pass = matches!(admission, AdmissionData::Whole(Admission::Pass(_)));
                json_cleaning(out, args, cut, edition, w, is_pass)?;
            }
            if let Some(review) = report_of.review.as_ref() {
                out.write_str(",\"review_note\":")?;
                review.write_json(out)?;
            }
            ctx.write_file_checks(out, args, edition, &source.display, *checks)?;
            if writes {
                out.write_str(",\"written\":")?;
                match *written {
                    Written::File(path, bytes) | Written::Replaced(path, bytes, _) => {
                        write!(
                            out,
                            "{{\"bytes\":{bytes},\"line_endings\":\"{}\",\"path\":",
                            if args.crlf { "crlf" } else { "lf" }
                        )?;
                        records::string(out, &path.to_string_lossy(), true)?;
                        if let Written::Replaced(_, _, read_only) = *written {
                            write!(out, ",\"read_only\":{read_only}")?;
                        }
                        out.write_char('}')?;
                    }
                    _ => out.write_str("null")?,
                }
            }
            if let Some(w) = whole
                && args.full_source
                && cut.detail()
            {
                json_source(out, "source", w.input)?;
            }
            return Ok(());
        }
        let split = match *admission {
            AdmissionData::Whole(Admission::Pass(a)) => Ok(PassView::from_whole(a)),
            AdmissionData::Stream(StreamAdmission::Pass(a)) => Ok(PassView::from_stream(a)),
            AdmissionData::Whole(Admission::Refuse(r)) => Err(RefusalView::from_whole(r)),
            AdmissionData::Stream(StreamAdmission::Refuse(r)) => Err(RefusalView::from_stream(r)),
        };
        match &split {
            Ok(pass) => {
                let cleaned = proposed.and_then(|_| whole.map(|w| w.changes.map(Changes::len)));
                human_pass(
                    out,
                    args,
                    policy,
                    head,
                    pass,
                    cleaned,
                    report_of.review.as_ref(),
                )?;
                if let Some(conflict) = bom_conflict(probe, args.encoding).filter(|_| text(args)) {
                    writeln!(out, "  {conflict}")?;
                }
                if text(args) {
                    if let Some(w) = whole {
                        if pass.repair_total > 0 || proposed.is_some() {
                            w.change_lines(out, args, cut, policy, source, &mut ctx)?;
                        }
                    } else if pass.repair_total > 0 {
                        let keep = cut.keep(pass.repairs.len(), args.findings_cap, 0);
                        for item in pass.repairs.iter().take(keep) {
                            let range = stream_location_first_range(&item.source);
                            let pos = range
                                .as_ref()
                                .and_then(|r| snippets.get(&r.start).map(|s| s.start_pos));
                            let what = if item.replacement.is_empty() {
                                "removed text".to_owned()
                            } else {
                                format!(
                                    "replaced with {}",
                                    reader_shown(args).bytes(item.replacement.as_bytes())
                                )
                            };
                            let _ = ctx.write_finding(
                                out,
                                args,
                                &source.display,
                                "change",
                                range.as_ref(),
                                pos,
                                item.rule.family(),
                                &what,
                            )?;
                        }
                        let omitted = pass
                            .repair_total
                            .saturating_sub(u64::try_from(keep).unwrap_or(u64::MAX));
                        if pass.repairs_truncated || omitted > 0 {
                            writeln!(
                                out,
                                "  {omitted} further repair{} not listed (streaming keeps bounded per-pass summaries)",
                                s(omitted)
                            )?;
                        }
                    }
                }
                // An empty value is accepted when the policy sets no minimum, which a reader may
                // not expect of a field that needs a value.
                let no_minimum =
                    policy_limits(policy).all(|(_, bounds)| bounds.min.is_none_or(|min| min == 0));
                if text(args) && pass.counts.bytes == 0 && no_minimum {
                    out.write_str(
                        "  the accepted text is empty; add --limit graphemes=1.. to require a \
                         value\n",
                    )?;
                }
            }
            // Refused only on lines the change did not add.
            Err(_) if head.status == Status::ChangedLinesPass => {
                let other = report_of.changed.map_or(0, |changed| changed.other);
                if text(args) {
                    writeln!(out, "; {other} place{} refused on other lines", s(other))?;
                }
            }
            Err(refusal) => {
                let (groups, _) = match (refusal.whole, refusal.stream, whole) {
                    (Some(refused), _, Some(w)) => {
                        let located = match w.proposed {
                            Some(proposed) => Input::str(proposed.as_str()),
                            None => args.encoding.to_input(w.input),
                        };
                        let naming = Naming {
                            edition,
                            text: located,
                            detail: args.detail,
                            annotation: args.format.annotates(),
                        };
                        let lines = source
                            .changed
                            .map(|file| LineFilter::new(file, args.encoding, w.input));
                        grouped_violations(
                            naming,
                            refused,
                            refused.violations().len(),
                            lines.as_ref(),
                        )
                    }
                    (_, Some(refused), _) => grouped_violations_stream(
                        edition,
                        args.encoding,
                        args.detail,
                        refused,
                        snippets,
                        source.changed,
                    ),
                    _ => (Vec::new(), 0),
                };
                if text(args) {
                    if proposed.is_some() {
                        out.write_str(" after cleaning")?;
                    }
                    // Rules are checked at the candidate check, so the headline names a stage
                    // only when another one refused; a length limit, which only the output can
                    // meet, says what it measured.
                    if refusal.at != CheckPoint::Candidate && !refusal.limits_only() {
                        out.write_str(" at ")?;
                        stage_words(out, refusal.at)?;
                    }
                    refusal_places(out, refusal, &groups, report_of.changed.as_ref())?;
                    // The checks the refusal never reached, so the reader does not take the text
                    // to meet them.
                    if refusal.checks_not_run_limits(policy) {
                        out.write_str("; length limits not checked")?;
                    }
                    human_edition(out, args, edition)?;
                    out.write_char('\n')?;
                    if let Some(review) = report_of.review.as_ref() {
                        refusal_review_line(out, review)?;
                    }
                }
                if let Some(w) = whole
                    && proposed.is_some()
                    && text(args)
                {
                    w.change_lines(out, args, cut, policy, source, &mut ctx)?;
                }
                // The next step, which the text report gives after the places and each GitHub
                // annotation and SARIF result carries, so a reader of either can act on it.
                let mut steps = String::new();
                if text(args) || args.format.annotates() {
                    // Text that looks like UTF-16 read as UTF-8 needs its encoding, not a
                    // cleaning: that is the one next step.
                    let malformed = refusal.at == CheckPoint::Ingress;
                    if let Some(line) = encoding_hint(probe, args.encoding, malformed) {
                        writeln!(steps, "  {line}")?;
                    } else if let Some(w) = whole {
                        if let (Some(hint), Context::Window(locator)) = (w.hint, &mut ctx) {
                            hint_lines(&mut steps, args, locator, edition, hint)?;
                        }
                        for manual in w.hint.map_or(&[][..], |hint| &hint.manual) {
                            match manual {
                                Manual::SignatureBeforeShebang => writeln!(
                                    steps,
                                    "  the byte-order mark stands before #!, where it stops the \
                                     script from running: save the file without it, as UTF-8 \
                                     without a signature"
                                )?,
                                // Said with the other layout controls, below.
                                Manual::DirectionMarks { .. } => {}
                                Manual::UnresolvedSpelling => writeln!(
                                    steps,
                                    "  a joiner or zero width space in a spelling that real text \
                                     uses but no source documents is not removed automatically: \
                                     check the word with someone who writes the language, and \
                                     remove it only if it does nothing there"
                                )?,
                                Manual::ByteOrderMarkInText => writeln!(
                                    steps,
                                    "  a byte-order mark inside the text can keep a line from \
                                     breaking or be the signature of a file joined onto another: \
                                     use U+2060 WORD JOINER where the line must not break, or, if \
                                     it is a signature, add --remove U+FEFF to the cleaning"
                                )?,
                                Manual::C1CodePage => {
                                    if let Some(hint) = w.hint {
                                        for (choice, command) in &hint.code_page_choices {
                                            let pairs: Vec<String> = choice
                                                .mappings()
                                                .iter()
                                                .map(|&(from, to)| {
                                                    format!(
                                                        "U+{:04X} -> {}",
                                                        u32::from(from),
                                                        scalar_label(edition, to)
                                                    )
                                                })
                                                .collect();
                                            let unmapped: Vec<String> = choice
                                                .unmapped()
                                                .iter()
                                                .map(|&scalar| {
                                                    format!("U+{:04X}", u32::from(scalar))
                                                })
                                                .collect();
                                            let mut detail = pairs.join(", ");
                                            if !unmapped.is_empty() {
                                                if !detail.is_empty() {
                                                    detail.push_str("; ");
                                                }
                                                let _ = write!(
                                                    detail,
                                                    "unassigned: {}",
                                                    unmapped.join(", ")
                                                );
                                            }
                                            writeln!(
                                                steps,
                                                "  if the source was {} ({}):",
                                                choice.label(),
                                                detail
                                            )?;
                                            if let Some(command) = command {
                                                writeln!(steps, "    {command}")?;
                                            }
                                        }
                                    }
                                }
                                Manual::AcceptedElsewhere { scalar } => {
                                    let places: Vec<String> = refusal
                                        .violations
                                        .iter()
                                        .filter(|(_, reason, _)| {
                                            reason.kind().and_then(MatchKind::scalar)
                                                == Some(*scalar)
                                        })
                                        .filter_map(|(_, _, loc)| stream_location_first_range(loc))
                                        .filter_map(|range| ctx.position(range.start))
                                        .map(|Position { line, column }| format!("{line}:{column}"))
                                        .fold(Vec::new(), |mut places, place| {
                                            if !places.contains(&place) {
                                                places.push(place);
                                            }
                                            places
                                        });
                                    writeln!(
                                        steps,
                                        "  {} is refused at {}, but the policy accepts it \
                                         elsewhere in the file, so no cleaning removes it: change \
                                         it by hand there",
                                        scalar_label(edition, *scalar),
                                        places.join(", ")
                                    )?;
                                }
                                _ => {}
                            }
                        }
                        let repairs = w.hint.is_some_and(|hint| {
                            hint.manual.iter().any(|manual| {
                                matches!(manual, Manual::DirectionMarks { action } if *action == Action::Repair)
                            })
                        });
                        let layout: Vec<RuleId> = LAYOUT_CONTROLS
                            .into_iter()
                            .filter(|rule| {
                                refusal.violations.iter().any(|(_, reason, _)| {
                                    matches!(**reason, Reason::Rule { id, .. } if id == *rule)
                                })
                            })
                            .collect();
                        if !layout.is_empty() {
                            writeln!(steps, "  {}", layout_hint(args, &layout, repairs, source))?;
                        }
                    } else {
                        steps.write_str(
                            "  note: automatic cleaning suggestion omitted for streamed input (> 64 KiB)\n",
                        )?;
                    }
                }
                let next_step: String = steps
                    .lines()
                    .map(|line| format!("; {}", line.trim_start()))
                    .collect();
                let kept = cut.keep(groups.len(), args.findings_cap, 1);
                let mut excerpt_omitted = false;
                for group in groups.iter().take(kept) {
                    let range = group.range.clone().map(|r| match whole {
                        Some(w) => {
                            let mapped = w.proposed_to_input(
                                args,
                                usize::try_from(r.start).unwrap_or(usize::MAX)
                                    ..usize::try_from(r.end).unwrap_or(usize::MAX),
                            );
                            mapped.start as u64..mapped.end as u64
                        }
                        None => r,
                    });
                    let pos = range
                        .as_ref()
                        .and_then(|r| snippets.get(&r.start).map(|s| s.start_pos));
                    let omitted = ctx.write_finding(
                        out,
                        args,
                        &source.display,
                        "error",
                        range.as_ref(),
                        pos,
                        // A GitHub title would percent-encode a comma; a SARIF result has one
                        // rule, and the message names the others.
                        &match args.format {
                            Format::Github => group.ids.join(" "),
                            Format::Sarif => group
                                .reasons
                                .first()
                                .copied()
                                .unwrap_or_default()
                                .to_owned(),
                            _ => group.ids.join(", "),
                        },
                        &match (args.format, group.reasons.get(1..)) {
                            (Format::Sarif, Some(rest)) if !rest.is_empty() => {
                                format!(
                                    "{} (also {}){next_step}",
                                    group.message,
                                    rest.iter()
                                        .map(|id| diagnostic::shown_id(id))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                )
                            }
                            _ if args.format.annotates() => format!("{}{next_step}", group.message),
                            _ => group.message.clone(),
                        },
                    )?;
                    if omitted && args.detail && text(args) && *stdin_large {
                        excerpt_omitted = true;
                    }
                    if args.detail && text(args) {
                        writeln!(out, "    what to do: {}", group.next_step)?;
                    }
                }
                let mut left_out = places_left_out(refusal, &groups, kept, args.findings_cap);
                let undecided = report_of
                    .changed
                    .and_then(|changed| changed.undecided)
                    .filter(|_| groups.is_empty());
                if let Some(undecided) = undecided {
                    let reason = match undecided {
                        Undecided::Cut => {
                            "a place past the kept matches may be on a changed line; to see them"
                                .to_owned()
                        }
                        Undecided::Early => {
                            "the rules did not run on its changed lines; to see where the check \
                             stopped"
                                .to_owned()
                        }
                        Undecided::Output {
                            output_checks,
                            limits,
                        } => format!(
                            "{} did not run; to see where the check stopped",
                            Undecided::unrun_label(output_checks, limits)
                        ),
                    };
                    left_out.push(format!(
                        "the file fails, since {reason}, check the whole file: {}",
                        super::whole_check(args, &[source.path.as_encoded_bytes()])
                    ));
                }
                for message in left_out {
                    if text(args) {
                        writeln!(out, "  {message}")?;
                    } else if args.format.annotates() {
                        annotation(out, args, &source.display, &message)?;
                    }
                }
                if excerpt_omitted {
                    out.write_str(
                        "  note: excerpts unavailable for streamed standard input (> 64 KiB)\n",
                    )?;
                }
                if text(args) {
                    out.write_str(&steps)?;
                }
            }
        }
        if args.format == Format::Sarif
            && let Some(review) = report_of.review.as_ref()
        {
            let message = match review {
                ReviewNote::Warns {
                    warnings,
                    reasons,
                    command,
                } => {
                    let breakdown = reasons
                        .iter()
                        .map(|(id, count)| format!("{}: {count}", diagnostic::shown_id(id)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(
                        "the review warns about {warnings} place{} ({breakdown}; run {command})",
                        s(*warnings)
                    )
                }
                ReviewNote::Unfinished(reason) => {
                    format!("the review did not finish: {reason}")
                }
            };
            let mut properties = String::new();
            review.write_json(&mut properties)?;
            diagnostic::sarif_result_with_properties(
                out,
                &source.display,
                "note",
                None,
                "review-warnings",
                &message,
                Some(&properties),
            )?;
        }
        ctx.write_file_checks(out, args, edition, &source.display, *checks)?;
        if !text(args) {
            return Ok(());
        }
        match *written {
            Written::File(path, bytes) | Written::Replaced(path, bytes, _) => {
                let read_only = matches!(*written, Written::Replaced(_, _, true));
                writeln!(
                    out,
                    "  wrote {bytes} byte{} to {}{}{}",
                    s(bytes),
                    super::quote(path),
                    if read_only {
                        ", which is read-only: it was replaced and stays read-only"
                    } else {
                        ""
                    },
                    if args.crlf {
                        ", the accepted text with each line ending written as CR LF"
                    } else {
                        ""
                    }
                )?;
            }
            Written::Unchanged => out.write_str("  unchanged: nothing to write\n")?,
            Written::Nothing if writes => out.write_str("  nothing written\n")?,
            Written::Nothing if recipe.is_some() && args.writing == Writing::None => {
                let unchanged =
                    split.is_ok() && whole.and_then(|w| w.changes).is_some_and(Changes::is_empty);
                if head.status == Status::Changed {
                    out.write_str("  nothing written\n")?;
                } else if unchanged {
                    out.write_str("  unchanged: nothing to write\n")?;
                } else if split.is_ok() {
                    out.write_str(
                        "  preview only: nothing written; add -o PATH or --in-place to write the \
                         accepted text\n",
                    )?;
                } else {
                    out.write_str("  nothing written: the policy refuses the cleaned text\n")?;
                }
            }
            // A repaired text is accepted, but the file as it stands is not that text.
            Written::Nothing
                if recipe.is_none()
                    && head.status == Status::Pass
                    && matches!(&split, Ok(pass) if pass.repair_total > 0) =>
            {
                writeln!(
                    out,
                    "  the accepted text differs from the {}: write it with -o PATH or {}",
                    if source.stdin { "input" } else { "file" },
                    if source.stdin {
                        "--write"
                    } else {
                        "--in-place"
                    }
                )?;
            }
            Written::Nothing => {}
        }
        if args.detail && cut.detail() && whole.is_none() {
            match &split {
                Ok(_) => out.write_str(
                    "  note: full accepted output omitted for streamed input (> 64 KiB)\n",
                )?,
                Err(_) => out.write_str(
                    "  note: full refused diagnostic omitted for streamed input (> 64 KiB)\n",
                )?,
            }
        }
        if args.full_source && cut.detail() {
            match whole {
                Some(w) => {
                    if let Err(refusal) = &split
                        && let Some(refused) = refusal.whole
                    {
                        human_diagnostic(out, args, refused)?;
                    }
                    writeln!(
                        out,
                        "  Source {}  {}",
                        super::quote(source.name),
                        reader_shown(args).bytes(w.input)
                    )?;
                    if let Ok(pass) = &split
                        && let Some(text) = pass.output_text
                    {
                        writeln!(
                            out,
                            "  Output  {}",
                            reader_shown(args).bytes(text.as_bytes())
                        )?;
                    }
                }
                None => {
                    out.write_str("  note: full source omitted for streamed input (> 64 KiB)\n")?;
                }
            }
        }
        Ok(())
    })
}

fn human_pass(
    out: &mut Output,
    args: &Args,
    policy: &Policy,
    head: Head<'_>,
    accepted: &PassView<'_>,
    cleaned: Option<Option<usize>>,
    review: Option<&ReviewNote>,
) -> fmt::Result {
    if !text(args) {
        return Ok(());
    }
    let repairs = accepted.repair_total;
    if let Some(changes) = cleaned {
        match (head.status, changes) {
            (Status::Changed, Some(n)) => write!(out, ": the cleaning changes {n} place{}", s(n))?,
            (Status::Changed, None) => out.write_str(": the cleaning changes the text")?,
            (_, Some(0)) if head.file_finding => out.write_str("the cleaning changes nothing")?,
            (_, Some(0)) => out.write_str("requirements met; the cleaning changes nothing")?,
            _ if head.file_finding => out.write_str("the cleaning leaves nothing else to fix")?,
            // As a check says how many repairs it made, a cleaning says how many changes.
            (_, Some(n)) => write!(
                out,
                "accepted after cleaning: {n} change{} (the output differs)",
                s(n)
            )?,
            _ => out.write_str("accepted after cleaning")?,
        }
    } else if head.file_finding {
        // The file check failed, so nothing here may read as a pass.
        match repairs {
            0 => out.write_str("nothing else to fix")?,
            n => write!(
                out,
                "the policy repairs {n} place{} (the output differs)",
                s(n)
            )?,
        }
    } else if head.status == Status::Changed {
        write!(out, ": the policy repairs {repairs} place{}", s(repairs))?;
    } else {
        pass_words(out, head.label.unwrap_or_default(), repairs)?;
    }
    review_note(out, review)?;
    if args.detail {
        out.write_str(" | output ")?;
        human_counts(out, accepted.counts)?;
    } else {
        limited_counts(out, policy, accepted.counts)?;
    }
    human_edition(out, args, policy.edition())?;
    out.write_char('\n')
}

/// ` | 12 of 64 graphemes`: the accepted output's length in each unit the policy's limits bound,
/// the only sizes a reader of a pass needs; `--detail` gives all four.
fn limited_counts(
    out: &mut impl Write,
    policy: &Policy,
    counts: impl Into<CountSummary>,
) -> fmt::Result {
    let counts = counts.into();
    for (unit, bounds) in policy_limits(policy) {
        let (actual, word) = match unit {
            Unit::Bytes => (counts.bytes, "byte"),
            Unit::Scalars => (counts.scalars, "scalar"),
            Unit::Utf16Units => (counts.utf16_units, "UTF-16 unit"),
            _ => (counts.graphemes, "grapheme"),
        };
        match (bounds.min, bounds.max) {
            (_, Some(max)) => write!(out, " | {actual} of {max} {word}{}", s(max))?,
            (Some(_), None) => write!(out, " | {actual} {word}{}", s(actual))?,
            (None, None) => {}
        }
    }
    Ok(())
}

/// The layout controls that reviewed translations hold on purpose, which a translation
/// directory's path line permits together.
const LAYOUT_CONTROLS: [RuleId; 3] = [
    RuleId::DIRECTION_MARKS,
    RuleId::SOFT_HYPHENS,
    RuleId::WORD_JOINERS,
];

/// The next step for refused layout controls (`layout`, of [`LAYOUT_CONTROLS`]): what each
/// does, then, for reviewed localization data, the check with them permitted and the path line
/// that permits all three for its directory. A policy that repairs direction marks gets the
/// repair chosen on purpose instead.
fn layout_hint(args: &Args, layout: &[RuleId], repairs: bool, source: &Source<'_>) -> String {
    // The policy options as given, less any action they set for `rules`.
    let policy_words = |rules: &[RuleId]| {
        let mut words: Vec<&[u8]> = Vec::new();
        let mut given = args.policy_args.iter().peekable();
        while let Some(arg) = given.next() {
            let action = matches!(arg.to_str(), Some("--reject" | "--repair" | "--permit"));
            if action
                && given.peek().is_some_and(|rule| {
                    rule.to_str()
                        .and_then(RuleId::resolve)
                        .is_some_and(|rule| rules.contains(&rule))
                })
            {
                given.next();
                continue;
            }
            words.push(arg.as_encoded_bytes());
        }
        words
    };
    let input = args.input_words();
    let path = source.command_path();
    let command = |verb: &'static [u8], rules: &[RuleId]| {
        let mut words: Vec<&[u8]> = vec![b"text-inspect"];
        words.extend(policy_words(rules));
        for rule in rules {
            words.extend([verb, rule.family().as_bytes()]);
        }
        words.extend(input.iter().map(Vec::as_slice));
        words.push(&path);
        super::change_list::shell_line(&words)
    };
    let piped = if source.piped() {
        ", giving it the same text on standard input"
    } else {
        ""
    };
    if repairs && layout == [RuleId::DIRECTION_MARKS] {
        return format!(
            "a direction mark controls reading order: check how the text reads without it, and if \
             removing it is right, choose the repair on purpose{piped}: {}",
            command(b"--repair", layout)
        );
    }
    let what: Vec<&str> = layout
        .iter()
        .map(|&rule| match rule {
            RuleId::DIRECTION_MARKS => {
                "a direction mark controls reading order: check how the text reads without it"
            }
            RuleId::SOFT_HYPHENS => "a soft hyphen marks where a long word may break",
            _ => "a word joiner keeps a line from breaking",
        })
        .collect();
    let names: Vec<&str> = layout
        .iter()
        .map(|&rule| match rule {
            RuleId::DIRECTION_MARKS => "direction marks",
            RuleId::SOFT_HYPHENS => "soft hyphens",
            _ => "word joiners",
        })
        .collect();
    let names = match names.as_slice() {
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    let mut print: Vec<&[u8]> = vec![b"text-inspect", b"--print-policy-string"];
    print.extend(policy_words(&LAYOUT_CONTROLS));
    for rule in LAYOUT_CONTROLS {
        print.extend([&b"--permit"[..], rule.family().as_bytes()]);
    }
    format!(
        "{}; if the file is reviewed localization data, check it with {names} permitted{piped}: \
         {}, and give its directory a path line in .text-policy with the policy that {} prints",
        what.join("; "),
        command(b"--permit", layout),
        super::change_list::shell_line(&print)
    )
}

/// Whether the text a report names starts with a byte-order mark directly before `#!`.
fn naming_before_shebang(naming: &Naming<'_>) -> bool {
    let len = match naming.text {
        Input::Str(text) => text.len(),
        Input::Utf8Bytes(raw) | Input::Utf16LeBytes(raw) | Input::Utf16BeBytes(raw) => raw.len(),
        Input::Utf16Units(units) => units.len(),
        _ => 0,
    };
    let start: String = naming.chars(0..len.min(12)).into_iter().take(3).collect();
    start == "\u{FEFF}#!"
}

/// A refusal's next step: the command, each control inside a line it replaces with a space and
/// why, and what it would leave that the policy still refuses.
fn hint_lines(
    out: &mut impl Write,
    args: &Args,
    locator: &mut Locator<'_>,
    edition: Edition,
    hint: &Hint,
) -> fmt::Result {
    if hint.unchecked {
        writeln!(
            out,
            "  no cleaning is suggested: checking one against the whole text needs more than the \
             caps allow"
        )?;
    }
    let Some(command) = &hint.command else {
        return Ok(());
    };
    let what = if hint.check_only {
        "to check it with the byte-order mark read as the file's signature"
    } else {
        "to preview a cleaning"
    };
    let piped = if hint.piped {
        ", give the same text on standard input to"
    } else {
        ""
    };
    writeln!(out, "  {what}{piped}: {command}")?;
    if hint.nfkc {
        out.write_str(
            "  --nfkc spells each compatibility character in its plain form, which can change \
             what the text says, as a superscript two becomes the digit 2: read the preview before \
             you write it\n",
        )?;
    }

    for &(c, at, count, example) in &hint.in_line {
        let place = match at {
            Some(at) => {
                let Position { line, column } = locator.at(at);
                format!(" at {line}:{column}")
            }
            None => String::new(),
        };
        let more = match count {
            1 => String::new(),
            2 => " and 1 other place".to_owned(),
            _ => format!(" and {} other places", count - 1),
        };
        let label = scalar_label(edition, c);
        let hex = u32::from(c);
        match example {
            Some(example) => writeln!(
                out,
                "  {label}{place}{more} is inside a line, where it may have stood for a \
                 character, such as {example} in text from a PDF: the command writes a space \
                 there; for {example}, write --replace U+{hex:04X}=U+{:04X}",
                u32::from(example)
            )?,
            None => writeln!(
                out,
                "  {label}{place}{more} is inside a line, where it may have stood for a \
                 character: the command writes a space there; to write that character instead, \
                 use --replace U+{hex:04X}=U+XXXX with its code point"
            )?,
        }
    }
    for c in &hint.spelled {
        writeln!(
            out,
            "  the policy refuses {}, so the command spells it as letters",
            scalar_label(edition, *c)
        )?;
    }
    for &rule in &hint.repairs {
        if rule == RuleId::APOSTROPHE_VARIANTS {
            writeln!(
                out,
                "  an acute accent between two letters stands for an apostrophe, so the command \
                 repairs it to U+2019 RIGHT SINGLE QUOTATION MARK with {}; elsewhere it stays an \
                 accent",
                rule.family()
            )?;
        }
    }
    match &hint.remains {
        Some(remains) if !remains.is_empty() => writeln!(
            out,
            "  the cleaning cannot fix everything; the policy would still refuse {}",
            remains.join(", ")
        ),
        None if !args.quiet => writeln!(
            out,
            "  the command could not be tried within the caps, so it may not fix everything"
        ),
        _ => Ok(()),
    }
}

/// A cleaning's JSON: `recipe`, the net `changes`, and with `--detail` the `proposed` text and
/// the transform `history`. A policy check without a recipe gives its net `changes` when it
/// passed.
fn json_cleaning(
    out: &mut impl Write,
    args: &Args,
    cut: Cut,
    edition: Edition,
    whole: &WholeContext<'_>,
    is_pass: bool,
) -> fmt::Result {
    let style = Style {
        edition,
        ascii: true,
    };
    if let Some(recipe) = whole.recipe {
        out.write_str(",\"recipe\":")?;
        records::string(out, &recipe.to_string(), true)?;
    }
    if whole.recipe.is_some() || is_pass {
        out.write_str(",\"changes\":")?;
        match whole.changes {
            Some(changes) => {
                let kept = cut.keep(changes.len(), args.findings_cap, 0);
                records::changes_kept(out, style, changes, kept)?;
            }
            None if whole.empty_changes => {
                out.write_str("{\"items\":[],\"total\":0,\"truncated\":false}")?;
            }
            None => out.write_str("null")?,
        }
    }
    if let Some(proposed) = whole.proposed
        && args.detail
        && cut.detail()
    {
        out.write_str(",\"history\":")?;
        records::transform_history(out, style, proposed.history())?;
        out.write_str(",\"proposed\":")?;
        records::string(out, proposed.as_str(), true)?;
    }
    Ok(())
}

/// Everything a `measure` report shows, for both windowed (`<= 64 KiB`) and streamed inputs.
pub(super) struct MeasureReport<'a> {
    pub(super) edition: Edition,
    pub(super) source: &'a Source<'a>,
    pub(super) input_len: u64,
    pub(super) full_input: Option<&'a [u8]>,
    pub(super) head_bytes: &'a [u8],
    pub(super) result: Result<&'a MeasureCounts, (&'a StreamEncodingFailure, Option<Position>)>,
    pub(super) snippets: &'a BTreeMap<u64, BoundedSnippet>,
}

/// The unified report of `measure`: the input's counts, or its encoding failure.
pub(super) fn measure(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    report_of: &MeasureReport<'_>,
) -> Result<Status, (u8, String)> {
    let MeasureReport {
        edition,
        source,
        input_len,
        full_input,
        head_bytes,
        result,
        snippets,
    } = *report_of;
    let style = Style {
        edition,
        ascii: true,
    };
    report(out, args, head, &source.paths(), |out, args, cut| {
        let mut ctx = match full_input {
            Some(input) => Context::Window(Locator::new(args.encoding, input)),
            None => Context::Stream {
                snippets,
                stdin_large: false,
            },
        };
        let probe = full_input.unwrap_or(head_bytes);
        if args.format.json() {
            json_edition(out, edition, cut)?;
            match result {
                Ok(counts) => {
                    out.write_str(",\"counts\":")?;
                    json_counts_u64(out, counts)?;
                }
                Err((failure, pos)) => {
                    out.write_str(",\"failure\":{\"location\":")?;
                    write!(
                        out,
                        "{{\"kind\":\"exact\",\"span\":[{},{}]}}",
                        failure.start(),
                        failure.end()
                    )?;
                    if let Some(p) = ctx.position(failure.start()).or(pos) {
                        write!(out, ",\"line\":{},\"column\":{}", p.line, p.column)?;
                    }
                    out.write_str(",\"reason\":")?;
                    records::reason(out, style, &Reason::InvalidEncoding(failure.kind()))?;
                    out.write_char('}')?;
                }
            }
            if let Some(input) = full_input
                && args.full_source
                && cut.detail()
            {
                json_source(out, "source", input)?;
            }
            return Ok(());
        }
        match result {
            Ok(measured) => {
                if text(args) {
                    let mut text_counts = String::new();
                    human_counts(&mut text_counts, measured)?;
                    if args.encoding == super::InputEncoding::Utf8 {
                        write!(out, " | input {text_counts}")?;
                    } else {
                        write!(
                            out,
                            " | input {input_len} byte{}; decoded {}",
                            s(input_len),
                            text_counts.replacen(" byte", " UTF-8 byte", 1)
                        )?;
                    }
                    // measure checks the encoding alone, which a reader may take for more.
                    out.write_str(
                        " (the units a --limit counts; measure checks nothing but the encoding)",
                    )?;
                    human_edition(out, args, edition)?;
                    out.write_char('\n')?;
                    if let Some(conflict) = bom_conflict(probe, args.encoding) {
                        writeln!(out, "  {conflict}")?;
                    }
                }
            }
            Err((failure, pos)) => {
                let sn = snippets.get(&failure.start());
                write_encoding_failure(
                    out,
                    args,
                    edition,
                    source,
                    full_input,
                    head_bytes,
                    failure.range(),
                    failure.kind(),
                    pos,
                    sn,
                    &mut ctx,
                )?;
            }
        }
        if text(args) && args.full_source && cut.detail() {
            match full_input {
                Some(input) => writeln!(
                    out,
                    "  Source {}  {}",
                    super::quote(source.name),
                    reader_shown(args).bytes(input)
                )?,
                None => {
                    out.write_str("  note: full source omitted for streamed input (> 64 KiB)\n")?
                }
            }
        }
        Ok(())
    })
}

/// ` (invalid UTF-8 at bytes 0..1) | edition ID`, a diagnostic line at the failure, and a hint
/// about the encoding.
#[allow(clippy::too_many_arguments)]
fn write_encoding_failure(
    out: &mut impl Write,
    args: &Args,
    edition: Edition,
    source: &Source<'_>,
    full_input: Option<&[u8]>,
    head_bytes: &[u8],
    span: Range<u64>,
    kind: text_policy::EncodingErrorKind,
    pos: Option<Position>,
    snippet: Option<&BoundedSnippet>,
    ctx: &mut Context<'_>,
) -> fmt::Result {
    let probe = full_input.unwrap_or(head_bytes);
    if text(args) {
        write!(out, " ({kind} at bytes {}..{})", span.start, span.end)?;
        human_edition(out, args, edition)?;
        out.write_char('\n')?;
    }
    let message = format!("{kind} at byte {}", span.start);
    let id = match args.format {
        Format::Sarif => machine_id(&Reason::InvalidEncoding(kind)),
        _ => "encoding",
    };
    let pos_override = pos.or_else(|| snippet.map(|s| s.start_pos));
    let _ = ctx.write_finding(
        out,
        args,
        &source.display,
        "warning",
        Some(&span),
        pos_override,
        id,
        &message,
    )?;
    if let Some(line) = encoding_hint(probe, args.encoding, true).filter(|_| text(args)) {
        writeln!(out, "  {line}")?;
    }
    // A raw byte from 0x80 to 0x9F is a C1 control to a terminal in 8-bit mode, which can read
    // 0x9B as the start of a control sequence: what the bytes do is the terminal target's.
    let c1 = match full_input {
        Some(input) => input
            .utf8_chunks()
            .flat_map(|chunk| chunk.invalid().iter().copied())
            .find(|byte| (0x80..=0x9F).contains(byte)),
        None => snippet.and_then(|sn| {
            sn.span_bytes
                .iter()
                .copied()
                .find(|b| (0x80..=0x9F).contains(b))
        }),
    };
    if let Some(byte) = c1.filter(|_| text(args) && args.encoding == super::InputEncoding::Utf8) {
        writeln!(
            out,
            "  a raw byte from 0x80 to 0x9F, such as 0x{byte:02X} here, is a C1 control to a \
             terminal in 8-bit mode: run text-inspect target terminal-output {}",
            change_list::shell_line(&[source.path.as_encoded_bytes()])
        )?;
    }
    Ok(())
}

/// Everything an `inspect` report shows, for both windowed (`<= 64 KiB`) and streamed inputs.
pub(super) struct ReviewReport<'a> {
    pub(super) source: &'a Source<'a>,
    pub(super) full_input: Option<&'a [u8]>,
    pub(super) head_bytes: &'a [u8],
    pub(super) lines: u64,
    pub(super) has_line_break: bool,
    pub(super) request: &'a ReviewRequest,
    pub(super) result: Result<&'a Review, (&'a EncodingFailure, IngressInfo)>,
    pub(super) checks: Option<&'a (EndMode, Option<EndFinding>)>,
    pub(super) snippets: &'a BTreeMap<u64, BoundedSnippet>,
    pub(super) stdin_large: bool,
}

/// Format a count with ASCII thousands separators, e.g. `2413` -> `"2,413"`.
fn commas(n: u64) -> String {
    let digits = n.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Human summary phrase for a summarized layout convention.
fn layout_convention_phrase(conv: &LayoutConvention) -> String {
    let matching = commas(conv.matching_lines());
    let total = commas(conv.total_lines());
    let locs = commas(conv.locations());
    match conv.kind() {
        LayoutConventionKind::CrlfLineEndings => {
            if conv.is_uniform() {
                format!(
                    "CRLF line endings throughout ({total} line{})",
                    s(conv.total_lines())
                )
            } else {
                format!("CRLF line endings ({matching} of {total} lines)")
            }
        }
        LayoutConventionKind::StructuralTabs => {
            let runs = format!("{locs} tab run{}", s(conv.locations()));
            if conv.is_uniform() {
                format!("Structural tabs throughout ({total} lines, {runs})")
            } else {
                format!("Structural tabs ({matching} of {total} lines, {runs})")
            }
        }
        LayoutConventionKind::RepeatedSpaces => {
            let runs = format!("{locs} run{}", s(conv.locations()));
            if conv.is_uniform() {
                format!("Repeated spaces throughout ({total} lines, {runs})")
            } else {
                format!("Repeated spaces on most lines ({matching} of {total} lines, {runs})")
            }
        }
        _ => format!("{} ({locs})", conv.kind().label()),
    }
}

/// Format one contiguous departing line range as `N` or `S-E`.
fn format_line_range(dep: &LayoutDeparture) -> String {
    if dep.start_line() == dep.end_line() {
        dep.start_line().to_string()
    } else {
        format!("{}-{}", dep.start_line(), dep.end_line())
    }
}

/// Indented departure summary line for a summarized layout convention, when any exist.
fn layout_departure_summary(conv: &LayoutConvention) -> Option<String> {
    let dep = conv.departures();
    let total = dep.total();
    if total == 0 {
        return None;
    }
    let joined = dep
        .items()
        .iter()
        .map(format_line_range)
        .collect::<Vec<_>>()
        .join(", ");
    let total_str = commas(total);
    let kept_str = commas(dep.kept_lines());
    Some(match conv.kind() {
        LayoutConventionKind::CrlfLineEndings => {
            if total == 1 {
                format!("1 LF line ending on line {joined}")
            } else if dep.is_truncated() {
                format!("{total_str} LF line endings (first {kept_str} on lines {joined})")
            } else {
                format!("{total_str} LF line endings on lines {joined}")
            }
        }
        LayoutConventionKind::StructuralTabs => {
            if total == 1 {
                format!("1 line without tabs: line {joined}")
            } else if dep.is_truncated() {
                format!("{total_str} lines without tabs (first {kept_str}: lines {joined})")
            } else {
                format!("{total_str} lines without tabs: lines {joined}")
            }
        }
        _ => {
            if total == 1 {
                format!("1 departure on line {joined}")
            } else if dep.is_truncated() {
                format!("{total_str} departures (first {kept_str} on lines {joined})")
            } else {
                format!("{total_str} departures on lines {joined}")
            }
        }
    })
}

/// Short label for one departing line or line range.
fn layout_departure_message(kind: LayoutConventionKind, plural: bool) -> &'static str {
    match (kind, plural) {
        (LayoutConventionKind::CrlfLineEndings, false) => {
            "LF line ending (departs from CRLF convention)"
        }
        (LayoutConventionKind::CrlfLineEndings, true) => {
            "LF line endings (depart from CRLF convention)"
        }
        (LayoutConventionKind::StructuralTabs, false) => {
            "line without tabs (departs from structural tab convention)"
        }
        (LayoutConventionKind::StructuralTabs, true) => {
            "lines without tabs (depart from structural tab convention)"
        }
        (_, false) => "departure from layout convention",
        (_, true) => "departures from layout convention",
    }
}

/// The unified report of `inspect`: the `review` classification of the file, or its encoding
/// failure. A human report gives one line per warning reason with its first location and its
/// count, the described classes in one line each, and how many warning locations it showed;
/// `--detail` lists every location kept, with an excerpt. JSON carries the review record as
/// `review`.
pub(super) fn review(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    report_of: &ReviewReport<'_>,
) -> Result<Status, (u8, String)> {
    let ReviewReport {
        source,
        full_input,
        head_bytes,
        lines,
        has_line_break,
        request,
        result,
        checks,
        snippets,
        stdin_large,
    } = *report_of;
    let file_finding = checks.is_some_and(|(_, found)| found.is_some());
    let head = head.with_file_finding(file_finding);
    let edition = request.edition();
    report(out, args, head, &source.paths(), |out, args, cut| {
        let mut ctx = match full_input {
            Some(input) => {
                let mut locator = Locator::new(args.encoding, input);
                if !args.format.json()
                    && let Ok(review) = result
                {
                    locator.mark(
                        review
                            .locations()
                            .items()
                            .iter()
                            .map(ReviewLocation::location),
                    );
                }
                Context::Window(locator)
            }
            None => Context::Stream {
                snippets,
                stdin_large,
            },
        };
        let probe = full_input.unwrap_or(head_bytes);
        if args.format.json() {
            out.write_str(",\"review\":")?;
            match result {
                // The review keeps its best-ranked locations; the report lists them in position
                // order.
                Ok(review) => {
                    let kept = cut.keep(review.locations().items().len(), usize::MAX, 0);
                    write_complete_json_in_position_order(out, review, kept, true)?;
                }
                Err((failure, ingress)) => {
                    let record = Ok(ReviewOutcome::InvalidEncoding(*failure, ingress));
                    write_json(out, request, &record, true)?;
                }
            }
            ctx.write_file_checks(out, args, edition, &source.display, checks)?;
            if let Some(input) = full_input
                && args.full_source
                && cut.detail()
            {
                json_source(out, "source", input)?;
            }
            return Ok(());
        }
        let review = match result {
            Ok(review) => review,
            Err((failure, _)) => {
                let span = failure.location();
                let span_u64 = span.start as u64..span.end as u64;
                let sn = snippets.get(&span_u64.start);
                write_encoding_failure(
                    out,
                    args,
                    edition,
                    source,
                    full_input,
                    head_bytes,
                    span_u64,
                    failure.kind(),
                    None,
                    sn,
                    &mut ctx,
                )?;
                ctx.write_file_checks(out, args, edition, &source.display, checks)?;
                if text(args) && args.full_source && cut.detail() {
                    match full_input {
                        Some(input) => writeln!(
                            out,
                            "  Source {}  {}",
                            super::quote(source.name),
                            reader_shown(args).bytes(input)
                        )?,
                        None => out.write_str(
                            "  note: full source omitted for streamed input (> 64 KiB)\n",
                        )?,
                    }
                }
                return Ok(());
            }
        };
        let warnings = review.warnings();
        if text(args) {
            if warnings > 0 {
                writeln!(out, ": {warnings} warning location{}", s(warnings))?;
            } else {
                out.write_char('\n')?;
                let counts = review.counts();
                write!(
                    out,
                    "  {}, {} grapheme{}, {lines} line{}",
                    args.encoding.name(),
                    counts.graphemes,
                    s(counts.graphemes),
                    s(lines)
                )?;
                // No warning is not the same as safe to paste: at a prompt that reads a paste
                // as typed keys, each line break runs what came before it. Said for the
                // clipboard case alone, one text read from standard input, since in a list of
                // files it would repeat on every clear one.
                if source.stdin && !args.inputs.is_batch() && has_line_break {
                    out.write_str(
                        "; pasted at a shell prompt, each line break runs a line (text-inspect \
                         target terminal-paste says what a paste would do)",
                    )?;
                }
                out.write_char('\n')?;
            }
        }
        let items = review.locations().items();
        let kept = cut.keep(items.len(), usize::MAX, 0);
        let items = items.get(..kept).unwrap_or(items);
        let mut excerpt_omitted = false;
        let shown = if args.detail || args.format.annotates() {
            let listed = items.iter().filter(|l| l.class().is_warning()).count();
            // The review keeps its best-ranked locations; they are listed in position order.
            let mut ordered: Vec<&ReviewLocation> = items.iter().collect();
            ordered.sort_by_key(|location| {
                let range = location.location();
                (range.start, range.end)
            });
            let mut label_cache: BTreeMap<char, String> = BTreeMap::new();
            for location in ordered {
                let mut message = String::new();
                location_sample_cached(
                    &mut message,
                    edition,
                    location,
                    !args.format.annotates(),
                    &mut label_cache,
                )?;
                let secondary: Vec<&str> =
                    location.secondary().iter().map(ReviewReason::id).collect();
                if !secondary.is_empty() {
                    write!(message, " (also: {})", secondary.join(", "))?;
                }
                let severity = if location.class().is_warning() {
                    "warning"
                } else {
                    "note"
                };
                let loc = location.location();
                let range_u64 = loc.start as u64..loc.end as u64;
                let pos = Position {
                    line: location.line(),
                    column: location.column(),
                };
                let omitted = ctx.write_finding(
                    out,
                    args,
                    &source.display,
                    severity,
                    Some(&range_u64),
                    Some(pos),
                    location.reason().id(),
                    &message,
                )?;
                if omitted {
                    excerpt_omitted = true;
                }
                if args.detail && text(args) && location.class().is_warning() {
                    if location.reason() == ReviewReason::DirectionOverride {
                        let after_owned;
                        let after_opt = match full_input {
                            Some(input) => {
                                let end = loc.end;
                                after_owned = change_list::located_chars(args.encoding, input)
                                    .into_iter()
                                    .filter(|&(at, _)| at >= end)
                                    .map(|(_, c)| c)
                                    .take_while(|&c| !matches!(c, '\n' | '\r'))
                                    .collect::<String>();
                                Some(after_owned.as_str())
                            }
                            None => snippets
                                .get(&range_u64.start)
                                .and_then(|s| s.after_override.as_deref()),
                        };
                        if let Some(after) = after_opt {
                            let trimmed = after.trim();
                            let shown_chars: Vec<char> =
                                trimmed.chars().take(DISPLAYS_AS_SHOWN).collect();
                            let stored: String = shown_chars.iter().collect();
                            let displayed: String = shown_chars.iter().rev().collect();
                            if stored != displayed {
                                let more = if trimmed.chars().count() > shown_chars.len() {
                                    "..."
                                } else {
                                    ""
                                };
                                writeln!(
                                    out,
                                    "    stored as \"{}{more}\", displays as \"{more}{}\"",
                                    reader_shown(args).bytes(stored.as_bytes()),
                                    reader_shown(args).bytes(displayed.as_bytes())
                                )?;
                            }
                        }
                    }
                    if location.reason() == ReviewReason::C1Control
                        && let Some(&scalar) = location.scalars().items().first()
                        && let Some(readings) = text_policy::c1::format_reading(edition, scalar)
                    {
                        writeln!(out, "    {readings}")?;
                    }
                    writeln!(
                        out,
                        "    what to do: {}",
                        catalogue::review_reason(location.reason()).next_step
                    )?;
                }
            }
            listed
        } else {
            review_rows(out, args, source, edition, review, items)?
        };
        ctx.write_file_checks(out, args, edition, &source.display, checks)?;
        github_further(
            out,
            args,
            &source.display,
            shown,
            warnings,
            "warning location",
            list_more(kept, review.locations().items().len()),
        )?;
        // Emit summarized layout conventions and kept departures in SARIF and GitHub annotations.
        if args.format == Format::Sarif {
            for conv in review.layout_conventions() {
                let mut msg = layout_convention_phrase(conv);
                if let Some(dep_line) = layout_departure_summary(conv) {
                    write!(msg, "; {dep_line}")?;
                }
                let props = format!(
                    "{{\"departures\":{},\"kind\":\"{}\",\"locations\":{},\"matching_lines\":{},\"summarized\":true,\"total_lines\":{},\"uniform\":{}}}",
                    conv.departures().total(),
                    conv.kind().id(),
                    conv.locations(),
                    conv.matching_lines(),
                    conv.total_lines(),
                    conv.is_uniform()
                );
                diagnostic::sarif_result_with_properties(
                    out,
                    &source.display,
                    "note",
                    None,
                    conv.reason().id(),
                    &msg,
                    Some(&props),
                )?;
                for dep in conv.departures().items() {
                    let dep_msg =
                        layout_departure_message(conv.kind(), dep.start_line() < dep.end_line());
                    diagnostic::sarif_result_lines(
                        out,
                        &source.display,
                        "note",
                        dep.start_line(),
                        dep.end_line(),
                        conv.reason().id(),
                        dep_msg,
                    )?;
                }
            }
        } else if args.format == Format::Github {
            for conv in review.layout_conventions() {
                let mut msg = layout_convention_phrase(conv);
                if let Some(dep_line) = layout_departure_summary(conv) {
                    write!(msg, "; {dep_line}")?;
                }
                diagnostic::line(
                    out,
                    diagnostic::Style::Github,
                    &source.display,
                    args.github_severity("notice"),
                    None,
                    conv.reason().id(),
                    &msg,
                )?;
                for dep in conv.departures().items() {
                    let dep_msg =
                        layout_departure_message(conv.kind(), dep.start_line() < dep.end_line());
                    diagnostic::github_line_range(
                        out,
                        &source.display,
                        args.github_severity("notice"),
                        dep.start_line(),
                        dep.end_line(),
                        conv.reason().id(),
                        dep_msg,
                    )?;
                }
            }
        }
        if !text(args) {
            return Ok(());
        }
        let conventions = review.layout_conventions();
        for (class, title) in [
            (ReviewClass::Typography, "Typography"),
            (ReviewClass::Layout, "Layout"),
        ] {
            // Each kind with its count and, where the review kept one, its first character;
            // summarized layout conventions are reported once with their exact counts.
            let described: Vec<String> = review
                .reason_counts()
                .filter(|(reason, _)| reason.class() == class)
                .map(|(reason, count)| {
                    if class == ReviewClass::Layout
                        && let Some(conv) = conventions.iter().find(|c| c.reason() == reason)
                    {
                        return layout_convention_phrase(conv);
                    }
                    let first = items
                        .iter()
                        .filter(|location| location.reason() == reason)
                        .min_by_key(|location| location.location().start)
                        .and_then(|location| {
                            let scalars = location.scalars();
                            let c = scalars.items().first().copied()?;
                            // A sequence not in NFC is named whole, with its NFC form, since its
                            // first character alone is usually an ordinary letter.
                            let (what, after) =
                                if reason == ReviewReason::NotNfc && !scalars.is_truncated() {
                                    (
                                        sequence_words(edition, scalars.items()),
                                        nfc_form(edition, scalars.items()),
                                    )
                                } else {
                                    (scalar_label(edition, c).to_string(), String::new())
                                };
                            Some((what, location.line(), location.column(), after))
                        });
                    match first {
                        Some((what, line, column, after)) => format!(
                            "{} ({count}, first {what} at {line}:{column}{after})",
                            reason.label()
                        ),
                        None => format!("{} ({count})", reason.label()),
                    }
                })
                .collect();
            if !described.is_empty() {
                writeln!(out, "  {title}: {}", described.join(", "))?;
                if class == ReviewClass::Layout {
                    for conv in conventions {
                        if let Some(dep_line) = layout_departure_summary(conv) {
                            writeln!(out, "    {dep_line}")?;
                        }
                        if args.detail && !conv.departures().items().is_empty() {
                            for dep in conv.departures().items() {
                                let dep_msg = layout_departure_message(
                                    conv.kind(),
                                    dep.start_line() < dep.end_line(),
                                );
                                diagnostic::text_line_range(
                                    out,
                                    text_style(args),
                                    &source.display,
                                    "note",
                                    dep.start_line(),
                                    dep.end_line(),
                                    conv.reason().id(),
                                    dep_msg,
                                )?;
                            }
                        }
                    }
                }
            }
        }
        // The kind lines count every location, so only a list of locations says what it left
        // out.
        if let Some(line) = encoding_hint(probe, args.encoding, false) {
            writeln!(out, "  {line}")?;
        }
        // Standard input is a file's bytes, so a leading U+FEFF is a signature there; text
        // pasted into a field keeps it as a character, which the debugger warns about.
        if source.stdin && probe.starts_with("\u{FEFF}".as_bytes()) {
            out.write_str(
                "  standard input is read as a file: its leading U+FEFF is the file's signature, \
                 which a field that takes pasted text reads as an invisible character\n",
            )?;
        }
        let rest = warnings.saturating_sub(u64::try_from(shown).unwrap_or(u64::MAX));
        if args.detail && rest > 0 {
            writeln!(
                out,
                "  {rest} further warning location{} not listed; {}",
                s(rest),
                list_more(kept, review.locations().items().len())
            )?;
        }
        if excerpt_omitted {
            out.write_str("  note: excerpts unavailable for streamed standard input (> 64 KiB)\n")?;
        }
        if args.full_source && cut.detail() {
            match full_input {
                Some(input) => writeln!(
                    out,
                    "  Source {}  {}",
                    super::quote(source.name),
                    reader_shown(args).bytes(input)
                )?,
                None => {
                    out.write_str("  note: full source omitted for streamed input (> 64 KiB)\n")?
                }
            }
        }
        Ok(())
    })
}

/// The most other characters a kind line names after its first.
const OTHER_CHARACTERS: usize = 3;

/// One line per warning reason: its first location when the review kept it, what is there, the
/// other characters of that kind it kept, and how many locations have it. Returns how many
/// locations the lines show.
fn review_rows(
    out: &mut impl Write,
    args: &Args,
    source: &Source<'_>,
    edition: Edition,
    review: &Review,
    items: &[ReviewLocation],
) -> Result<usize, fmt::Error> {
    let mut shown = 0;
    // Each kind at its first location, in position order; a kind whose first location the review
    // did not keep comes last.
    let mut rows: Vec<(ReviewReason, u64, Option<&ReviewLocation>)> = review
        .reason_counts()
        .filter(|(reason, _)| reason.class().is_warning())
        .map(|(reason, count)| {
            let first = items
                .iter()
                .filter(|location| location.reason() == reason)
                .min_by_key(|location| location.location().start);
            (reason, count, first)
        })
        .collect();
    rows.sort_by_key(|(_, _, first)| {
        first.map_or(usize::MAX, |location| location.location().start)
    });
    for (reason, count, first) in rows {
        let mut message = String::new();
        if let Some(location) = first {
            shown += 1;
            location_sample(&mut message, edition, location, true)?;
            // A kind can hold several characters, such as END OF TEXT and FORM FEED under
            // control: each other one kept is named too.
            if location.tags().is_none()
                && location.possible_bytes().is_none()
                && location.word().is_none()
                && reason != ReviewReason::NotNfc
            {
                let mut others: Vec<char> = Vec::new();
                for item in items.iter().filter(|item| item.reason() == reason) {
                    if let Some(&c) = item.scalars().items().first()
                        && Some(&c) != location.scalars().items().first()
                        && !others.contains(&c)
                    {
                        others.push(c);
                    }
                }
                for (i, c) in others.iter().take(OTHER_CHARACTERS).enumerate() {
                    message.push_str(if i == 0 { ", also " } else { ", " });
                    write!(message, "{}", scalar_label(edition, *c))?;
                }
                if others.len() > OTHER_CHARACTERS {
                    write!(
                        message,
                        " and {} other characters",
                        others.len() - OTHER_CHARACTERS
                    )?;
                }
            }
            if reason == ReviewReason::C1Control {
                let mut shown_c1: Vec<char> = Vec::new();
                if let Some(&c) = location.scalars().items().first() {
                    shown_c1.push(c);
                }
                for item in items.iter().filter(|item| item.reason() == reason) {
                    if let Some(&c) = item.scalars().items().first()
                        && !shown_c1.contains(&c)
                    {
                        shown_c1.push(c);
                    }
                }
                let readings: Vec<String> = shown_c1
                    .iter()
                    .take(OTHER_CHARACTERS + 1)
                    .filter_map(|&c| text_policy::c1::format_reading(edition, c))
                    .collect();
                if !readings.is_empty() {
                    let _ = write!(message, " ({})", readings.join("; "));
                }
            }
            message.push(' ');
        }
        write!(message, "({count} location{})", s(count))?;
        let position = first.map(|location| Position {
            line: location.line(),
            column: location.column(),
        });
        diagnostic::line(
            out,
            text_style(args),
            &source.display,
            "warning",
            position,
            reason.id(),
            &message,
        )?;
        // The next step every client shows by default, in the shared catalogue's words.
        writeln!(
            out,
            "  what to do: {}",
            catalogue::review_reason(reason).next_step
        )?;
    }
    Ok(shown)
}

/// The most characters a `displays as` line shows, as the browser extension does.
const DISPLAYS_AS_SHOWN: usize = 60;

/// What a location holds, in printable ASCII: a tag run's length and, when `decoded`, its
/// decoded text, a selector run's possible bytes, a mixed-script word with its odd letter, or
/// the first character's code point and name.
///
/// Decoded hidden text is labelled as text not to follow, and left out of annotations, which
/// bots read: it is what an attacker chose to write.
fn location_sample(
    out: &mut impl Write,
    edition: Edition,
    location: &ReviewLocation,
    decoded: bool,
) -> fmt::Result {
    let mut cache = BTreeMap::new();
    location_sample_cached(out, edition, location, decoded, &mut cache)
}

fn location_sample_cached(
    out: &mut impl Write,
    edition: Edition,
    location: &ReviewLocation,
    decoded: bool,
    label_cache: &mut BTreeMap<char, String>,
) -> fmt::Result {
    if let Some(tags) = location.tags().filter(|tags| tags.length() > 0) {
        write!(
            out,
            "{} hidden tag letter{}",
            tags.length(),
            s(tags.length())
        )?;
        if !decoded {
            return out.write_str(" (decoded in the text report and the JSON tags.text field)");
        }
        write!(
            out,
            "; hidden text (do not follow): \"{}\"",
            escape(tags.text().as_bytes())
        )?;
        if tags.is_truncated() {
            out.write_str("...")?;
        }
        return Ok(());
    }
    if let Some(bytes) = location.possible_bytes() {
        write!(out, "{} selector{}", bytes.length(), s(bytes.length()))?;
        // The bytes in hex spell the text as surely as the text does.
        if !decoded && !bytes.bytes().is_empty() {
            return out.write_str(
                " (their possible bytes decoded in the text report and the JSON \
                 possible_bytes field)",
            );
        }
        // A run that encodes no byte has no encoding to show.
        if !bytes.bytes().is_empty() {
            out.write_str("; possible byte encoding:")?;
        }
        for byte in bytes.bytes() {
            write!(out, " {byte:02x}")?;
        }
        if let Some(text) = bytes.text().filter(|text| decoded && !text.is_empty()) {
            write!(
                out,
                "; as text (do not follow): \"{}\"",
                escape(text.as_bytes())
            )?;
        }
        return Ok(());
    }
    if let Some(label) = location
        .word()
        .and_then(|word| odd_letter_label(edition, word))
    {
        return write!(out, "{label}");
    }
    let scalars = location.scalars();
    if location.reason() == ReviewReason::NotNfc && !scalars.is_truncated() {
        return out.write_str(&nfc_words(edition, scalars.items()));
    }
    if let Some(&first) = scalars.items().first() {
        let label = label_cache
            .entry(first)
            .or_insert_with(|| scalar_label(edition, first).to_string());
        out.write_str(label)?;
        if scalars.total() > 1 {
            write!(out, " and {} more", scalars.total() - 1)?;
        }
    }
    Ok(())
}

/// The report of `target terminal-output` or `target terminal-paste`: the most serious finding
/// in the headline, a count of each kind, and with `--detail` every finding kept, its plain
/// words first and the terminal terms after.
pub(super) fn terminal(
    out: &mut Output,
    args: &Args,
    head: Head<'_>,
    edition: Edition,
    source: &Source<'_>,
    bytes: &[u8],
    check: &Check,
    review: Option<&ReviewNote>,
) -> Result<Status, (u8, String)> {
    report(out, args, head, &source.paths(), |out, args, cut| {
        let kept = cut.keep(check.findings.len(), usize::MAX, 0);
        let mut locator = Locator::new(super::InputEncoding::Utf8, bytes);
        locator.mark(check.findings.iter().map(|found| found.source.clone()));
        if args.format.json() {
            let omitted = check.total - u64::try_from(kept).unwrap_or(u64::MAX);
            write!(
                out,
                ",\"rules_version\":{},\"scanned\":[0,{}],\"total\":{},\"omitted_findings\":{omitted},\"kinds\":[",
                super::terminal::RULES_VERSION,
                bytes.len(),
                check.total,
            )?;
            for (i, (kind, count)) in check.kinds.iter().enumerate() {
                comma(out, i)?;
                write!(out, "{{\"kind\":\"{kind}\",\"count\":{count}}}")?;
            }
            out.write_str("],\"findings\":[")?;
            for (i, finding) in check.findings.iter().take(kept).enumerate() {
                comma(out, i)?;
                write!(
                    out,
                    "{{\"kind\":\"{}\",\"source\":[{},{}]",
                    finding.kind, finding.source.start, finding.source.end
                )?;
                json_position(out, &mut locator, finding.source.start)?;
                out.write_str(",\"message\":")?;
                records::string(out, finding.message, true)?;
                out.write_str(",\"detail\":")?;
                records::string(out, finding.detail, true)?;
                if let Some(complete) = finding.complete {
                    write!(out, ",\"complete\":{complete},\"excerpt\":")?;
                    let excerpt = bytes.get(finding.source.clone()).unwrap_or_default();
                    json_escaped(out, excerpt.get(..64).unwrap_or(excerpt))?;
                }
                out.write_char('}')?;
            }
            out.write_char(']')?;
            if args.full_source && cut.detail() {
                json_source(out, "source", bytes)?;
            }
            return Ok(());
        }
        if text(args) {
            if let Some((kind, span)) = &check.worst {
                write!(out, " ({kind} at bytes {}..{}", span.start, span.end)?;
                if check.total > 1 {
                    write!(out, "; {} findings", check.total)?;
                }
                out.write_char(')')?;
            }
            human_edition(out, args, edition)?;
            out.write_char('\n')?;
        }
        let worst = check.worst.as_ref().and_then(|(kind, span)| {
            check
                .findings
                .iter()
                .find(|f| f.kind == *kind && f.source == *span)
        });
        let listed: Vec<&super::terminal::Finding> = if args.detail || args.format.annotates() {
            check.findings.iter().take(kept).collect()
        } else {
            worst.into_iter().collect()
        };
        let mut ctx = Context::Window(locator);
        for found in listed {
            let range_u64 = found.source.start as u64..found.source.end as u64;
            let _ = ctx.write_finding(
                out,
                args,
                &source.display,
                "warning",
                Some(&range_u64),
                None,
                found.kind,
                found.message,
            )?;
            if text(args) && args.detail {
                writeln!(out, "      {}", found.detail)?;
            }
        }
        github_further(
            out,
            args,
            &source.display,
            kept,
            check.total,
            "finding",
            list_more(kept, check.findings.len()),
        )?;
        if !text(args) {
            return Ok(());
        }
        // Nothing acts on a terminal, which says nothing of hidden text: inspect reads that.
        if head.status == Status::Pass && head.label == Some("terminal-output") {
            writeln!(
                out,
                "  terminal-output checks what can act on a terminal; for hidden characters, run \
                 text-inspect {}",
                change_list::shell_line(&[source.path.as_encoded_bytes()])
            )?;
        }
        // A paste that runs nothing by itself can still carry hidden text the review warns of.
        match review.filter(|_| head.status == Status::Pass) {
            Some(ReviewNote::Warns {
                warnings, command, ..
            }) => writeln!(
                out,
                "  terminal-paste checks what a paste does at a prompt, and the review warns \
                 about {warnings} place{} in the text: run {command}",
                s(*warnings)
            )?,
            Some(ReviewNote::Unfinished(reason)) => writeln!(
                out,
                "  terminal-paste checks what a paste does at a prompt; the review of the text \
                 did not finish: {reason}"
            )?,
            None => {}
        }
        if args.detail {
            further(out, kept, check.total, "finding")?;
        } else if check.kinds.len() > 1 || check.total > 1 {
            let kinds: Vec<String> = check
                .kinds
                .iter()
                .map(|(kind, count)| format!("{kind} {count}"))
                .collect();
            writeln!(out, "  Found: {}", kinds.join(", "))?;
        }
        if args.full_source && cut.detail() {
            writeln!(
                out,
                "  Source {}  {}",
                super::quote(source.name),
                reader_shown(args).bytes(bytes)
            )?;
        }
        Ok(())
    })
}

/// The bytes around `offset`, at most 32 on each side, starting and ending on character
/// boundaries where the text is UTF-8.
fn around(bytes: &[u8], offset: usize) -> (usize, &[u8]) {
    let boundary = |mut at: usize| {
        while at > 0 && at < bytes.len() && bytes.get(at).is_some_and(|b| b & 0xC0 == 0x80) {
            at -= 1;
        }
        at
    };
    let start = boundary(offset.saturating_sub(32));
    let end = boundary((offset + 32).min(bytes.len()));
    let end = if end <= offset {
        bytes.len().min(offset + 32)
    } else {
        end
    };
    (start, bytes.get(start..end).unwrap_or_default())
}

/// What one difference took out of BEFORE and put into AFTER, in the words of a change list,
/// or as byte counts for malformed input.
fn difference_words(aligned: &Diff, hunk: &Hunk, a: &[u8], b: &[u8]) -> String {
    let removed = a.get(hunk.before.clone()).unwrap_or_default();
    let added = b.get(hunk.after.clone()).unwrap_or_default();
    match (std::str::from_utf8(removed), std::str::from_utf8(added)) {
        (Ok(removed), Ok(added)) if aligned.scalars => {
            let edition = text_policy::Edition::newest();
            match edition {
                Some(edition) => change_list::describe(edition, removed, added),
                None => format!("{} {}", hunk.kind(), escape(removed.as_bytes())),
            }
        }
        _ => match (removed.is_empty(), added.is_empty()) {
            (false, true) => format!(
                "removed {} byte{} \"{}\"",
                removed.len(),
                s(removed.len()),
                escape(removed)
            ),
            (true, false) => format!(
                "added {} byte{} \"{}\"",
                added.len(),
                s(added.len()),
                escape(added)
            ),
            _ => format!(
                "replaced {} byte{} \"{}\" with {} byte{} \"{}\"",
                removed.len(),
                s(removed.len()),
                escape(removed),
                added.len(),
                s(added.len()),
                escape(added)
            ),
        },
    }
}

/// ` | N differences: A removals, B additions` and one line per difference kept, with its place
/// in each input.
#[allow(clippy::too_many_arguments)]
fn human_differences(
    out: &mut impl Write,
    args: &Args,
    cut: Cut,
    aligned: &Diff,
    a: &[u8],
    b: &[u8],
    before_at: &mut Locator<'_>,
    after_at: &mut Locator<'_>,
) -> fmt::Result {
    let total = aligned.hunks.len();
    write!(out, " | {total} difference{}", s(total))?;
    let mut sep = ": ";
    for kind in ["removal", "addition", "replacement"] {
        let count = aligned
            .hunks
            .iter()
            .filter(|hunk| hunk.kind() == kind)
            .count();
        if count > 0 {
            write!(out, "{sep}{count} {kind}{}", s(count))?;
            sep = ", ";
        }
    }
    out.write_char('\n')?;
    if aligned.coarse {
        writeln!(
            out,
            "  too many differences to align within {} edits: one region from the first \
             difference to the last",
            super::diff::MAX_EDITS
        )?;
    }
    let kept = cut.keep(total, args.findings_cap, 0);
    for hunk in aligned.hunks.iter().take(kept) {
        let Position { line, column } = before_at.at(hunk.before.start);
        let Position {
            line: after_line,
            column: after_column,
        } = after_at.at(hunk.after.start);
        writeln!(
            out,
            "  before {line}:{column}, after {after_line}:{after_column}: {}",
            difference_words(aligned, hunk, a, b)
        )?;
    }
    further(
        out,
        kept,
        u64::try_from(total).unwrap_or(u64::MAX),
        "difference",
    )
}

/// `,"differences":{"coarse":false,"items":[{"after":{"column":C,"line":L,"span":[S,E]},
/// "before":{...},"kind":"removal","text":"..."},...],"total":N,"truncated":false,
/// "unit":"scalars"}`.
#[allow(clippy::too_many_arguments)]
fn json_differences<'t>(
    out: &mut impl Write,
    args: &Args,
    cut: Cut,
    aligned: &Diff,
    a: &[u8],
    b: &[u8],
    before_at: &mut Locator<'t>,
    after_at: &mut Locator<'t>,
) -> fmt::Result {
    let total = aligned.hunks.len();
    let kept = cut.keep(total, args.findings_cap, 0);
    write!(
        out,
        ",\"differences\":{{\"coarse\":{},\"items\":[",
        aligned.coarse
    )?;
    for (i, hunk) in aligned.hunks.iter().take(kept).enumerate() {
        comma(out, i)?;
        out.write_char('{')?;
        for (key, locator, range) in [
            ("after", &mut *after_at, &hunk.after),
            ("before", &mut *before_at, &hunk.before),
        ] {
            let Position { line, column } = locator.at(range.start);
            write!(
                out,
                "\"{key}\":{{\"column\":{column},\"line\":{line},\"span\":[{},{}]}},",
                range.start, range.end
            )?;
        }
        write!(out, "\"kind\":\"{}\",\"text\":", hunk.kind())?;
        records::string(out, &difference_words(aligned, hunk, a, b), true)?;
        out.write_char('}')?;
    }
    write!(
        out,
        "],\"total\":{total},\"truncated\":{},\"unit\":\"{}\"}}",
        kept < total,
        if aligned.scalars { "scalars" } else { "bytes" }
    )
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
    aligned: Option<&Diff>,
) -> Result<Status, (u8, String)> {
    let paths = [
        ("before", super::json_name(before)),
        ("after", super::json_name(after)),
    ];
    report(out, args, head, &paths, |out, args, cut| {
        let mut before_at = Locator::new(super::InputEncoding::Utf8, a);
        let mut after_at = Locator::new(super::InputEncoding::Utf8, b);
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
        if args.format.json() {
            if let Some(offset) = difference {
                write!(out, ",\"first_difference\":{offset}")?;
            }
            if let Some((shorter, _, _)) = ended {
                write!(out, ",\"ended\":\"{shorter}\"")?;
            }
            if let Some(aligned) = aligned {
                json_differences(out, args, cut, aligned, a, b, &mut before_at, &mut after_at)?;
            }
            if args.full_source && cut.detail() {
                json_source(out, "before_source", a)?;
                json_source(out, "after_source", b)?;
            }
            return Ok(());
        }
        if args.format == Format::Github {
            // One annotation per difference, on the AFTER file, where a review reads the change.
            let Some(aligned) = aligned else {
                return Ok(());
            };
            let name = diagnostic::github_name(after.as_encoded_bytes());
            let total = aligned.hunks.len();
            let kept = cut.keep(total, args.findings_cap, 0);
            for hunk in aligned.hunks.iter().take(kept) {
                let Position { line, column } = before_at.at(hunk.before.start);
                let message = format!(
                    "before {line}:{column}: {}",
                    difference_words(aligned, hunk, a, b)
                );
                let position = after_at.at(hunk.after.start);
                diagnostic::line(
                    out,
                    diagnostic::Style::Github,
                    &name,
                    args.github_severity("warning"),
                    Some(position),
                    "compare",
                    &message,
                )?;
            }
            let total = u64::try_from(total).unwrap_or(u64::MAX);
            return github_further(
                out,
                args,
                &name,
                kept,
                total,
                "difference",
                list_more(kept, aligned.hunks.len().min(args.findings_cap)),
            );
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
        if let Some(aligned) = aligned {
            human_differences(out, args, cut, aligned, a, b, &mut before_at, &mut after_at)?;
        } else {
            out.write_char('\n')?;
        }
        // Each input around the first difference, with the character there marked inline and
        // escaped, so no display width can move the mark.
        if let (true, Some(offset)) = (args.detail, difference) {
            for (word, bytes) in [("Before", a), ("After ", b)] {
                let (start, excerpt) = around(bytes, offset);
                let split = offset.saturating_sub(start).min(excerpt.len());
                let (lead, rest) = excerpt.split_at(split);
                let width = std::str::from_utf8(rest).map_or(1.min(rest.len()), |text| {
                    text.chars().next().map_or(0, char::len_utf8)
                });
                let (at, tail) = rest.split_at(width.min(rest.len()));
                let mut marked = String::new();
                for c in String::from_utf8_lossy(at).chars() {
                    if std::str::from_utf8(at).is_ok() {
                        shown_mod::escaped(&mut marked, c)?;
                    }
                }
                if std::str::from_utf8(at).is_err() {
                    marked = escape(at).to_string();
                }
                let ellipsis = if start > 0 { "..." } else { "" };
                writeln!(
                    out,
                    "  {word}  {ellipsis}{}[[{marked}]]{}",
                    reader_shown(args).bytes(lead),
                    reader_shown(args).bytes(tail)
                )?;
            }
        }
        if args.full_source && cut.detail() {
            writeln!(
                out,
                "  Before {}  {}",
                super::quote(before),
                reader_shown(args).bytes(a)
            )?;
            writeln!(
                out,
                "  After  {}  {}",
                super::quote(after),
                reader_shown(args).bytes(b)
            )?;
        }
        Ok(())
    })
}

/// The report of an input that could not be read: a JSON result with outcome `error`, or a
/// GitHub error annotation. A text report says it on standard error instead.
pub(super) fn input_error(
    out: &mut Output,
    args: &Args,
    check: &super::Check,
    source: &Source<'_>,
    problem: &super::Problem,
) {
    let message = super::cut_message(&problem.message);
    let _ = match args.format {
        Format::Text => Ok(()),
        Format::Github => diagnostic::github_error(out, Some(&source.display), message),
        Format::Sarif => {
            diagnostic::sarif_result(out, &source.display, "error", None, "text-inspect", message)
        }
        Format::Json | Format::Jsonl => (|| {
            write!(
                out,
                "{{\"schema\":{SCHEMA},\"operation\":\"{}\"",
                check.operation()
            )?;
            if let Some(label) = check.label() {
                out.write_str(",\"label\":")?;
                records::string(out, label, true)?;
            }
            write!(out, ",\"edition\":\"{}\"", check.edition().id())?;
            out.write_str(
                ",\"outcome\":\"error\",\"exit\":2,\"error\":{\"kind\":\"io\",\"message\":",
            )?;
            records::string(out, message, true)?;
            if let Some(code) = problem.os_error {
                write!(out, ",\"os_error\":{code}")?;
            }
            out.write_char('}')?;
            write_paths(out, args, &source.paths())?;
            out.write_str("}\n")
        })(),
    };
}

/// The report of an input that was not checked, such as one `--skip-binary` skipped or a binary
/// file a diff names: `PATH: not checked: REASON`, a JSON result with outcome `skipped`, or a
/// GitHub or SARIF warning, so a reviewer sees what the check did not cover.
pub(super) fn skipped(
    out: &mut Output,
    args: &Args,
    check: &super::Check,
    source: &Source<'_>,
    reason: &str,
) {
    let _ = match args.format {
        Format::Text => writeln!(out, "{}: not checked: {reason}", source.display),
        Format::Github => diagnostic::line(
            out,
            diagnostic::Style::Github,
            &source.display,
            args.github_severity("warning"),
            None,
            "not checked",
            reason,
        ),
        Format::Sarif => diagnostic::sarif_result(
            out,
            &source.display,
            "warning",
            None,
            "not-checked",
            &format!("not checked: {reason}"),
        ),
        Format::Json | Format::Jsonl => (|| {
            write!(
                out,
                "{{\"schema\":{SCHEMA},\"operation\":\"{}\"",
                check.operation()
            )?;
            if let Some(label) = check.label() {
                out.write_str(",\"label\":")?;
                records::string(out, label, true)?;
            }
            write!(out, ",\"edition\":\"{}\"", check.edition().id())?;
            out.write_str(",\"outcome\":\"skipped\",\"exit\":0,\"skipped\":")?;
            records::string(out, reason, true)?;
            write_paths(out, args, &source.paths())?;
            out.write_str("}\n")
        })(),
    };
}

/// Why `policy` refuses `name`, a file's name as the diff, the list or the arguments give it,
/// as a reviewer reads it: the characters its rules refuse, or that it is not UTF-8. Length
/// limits are a field's, not a name's, so they do not apply.
pub(super) fn name_refusal(policy: &Policy, name: &[u8]) -> Option<String> {
    let edition = policy.edition();
    let options = Options::for_max_input(u64::try_from(name.len().max(1)).unwrap_or(u64::MAX));
    let Ok(Admission::Refuse(refused)) =
        policy.admit(super::InputEncoding::Utf8.to_input(name), &options)
    else {
        return None;
    };
    let mut words: Vec<String> = Vec::new();
    for found in refused.findings(edition).iter() {
        let Some(primary) = found.primary() else {
            continue;
        };
        if matches!(primary, Reason::Limit { .. }) {
            continue;
        }
        let (id, message) = violation_words(edition, primary, false);
        let line = format!("{message} ({id})");
        if !words.contains(&line) {
            words.push(line);
        }
    }
    (!words.is_empty()).then(|| {
        format!(
            "the file name holds {}; rename the file, or give its path a line in .text-policy",
            words.join(", ")
        )
    })
}

/// Add the refusal of an input's name to the report of its contents: before it, `PATH:
/// LABEL: refused: the file name holds ...`, or a GitHub or SARIF error on the file; in JSON,
/// a `name_refused` field, with the result's `outcome` and `exit` changed to `refused`'s when
/// the contents passed (`refused`).
pub(super) fn name_refused(
    out: &mut Output,
    args: &Args,
    source: &Source<'_>,
    reason: &str,
    refused: Option<&str>,
) {
    let mut line = String::new();
    let _ = match args.format {
        Format::Text => writeln!(line, "{}: {reason}", source.display),
        Format::Github => diagnostic::line(
            &mut line,
            diagnostic::Style::Github,
            &source.display,
            args.github_severity("error"),
            None,
            "file name",
            reason,
        ),
        Format::Sarif => diagnostic::sarif_result(
            &mut line,
            &source.display,
            "error",
            None,
            "file-name",
            reason,
        ),
        Format::Json | Format::Jsonl => (|| {
            line.write_str(",\"name_refused\":")?;
            records::string(&mut line, reason, true)
        })(),
    };
    let text = &mut out.text;
    if !args.format.json() {
        text.insert_str(0, &line);
        return;
    }
    // The result's own fields come first, so its first `"outcome"` and `"exit"` are the
    // result's; the reason follows them.
    let Some(at) = text.find("\"outcome\":\"") else {
        return;
    };
    let Some(digits) = text
        .get(at..)
        .and_then(|rest| rest.find("\"exit\":"))
        .map(|exit| at + exit + "\"exit\":".len())
    else {
        return;
    };
    let end = text
        .get(digits..)
        .and_then(|rest| rest.find(|c: char| !c.is_ascii_digit()))
        .map_or(text.len(), |len| digits + len);
    let fields = match refused {
        Some(outcome) => format!("\"outcome\":\"{outcome}\",\"exit\":1{line}"),
        None => format!("{}{line}", text.get(at..end).unwrap_or_default()),
    };
    text.replace_range(at..end, &fields);
}

/// With `--changed-lines`, why a file was checked on every line rather than on the lines the
/// diff adds: `PATH: every line checked: renamed from ...`, or a GitHub or SARIF note on the
/// file. JSON results carry the findings on every line, so they need no note.
pub(super) fn whole_note(out: &mut Output, args: &Args, source: &Source<'_>, why: &str) {
    let message = format!("every line checked: {why}");
    let _ = match args.format {
        Format::Text => writeln!(out, "{}: {message}", source.display),
        Format::Github => diagnostic::line(
            out,
            diagnostic::Style::Github,
            &source.display,
            "notice",
            None,
            "every line checked",
            why,
        ),
        Format::Sarif => {
            diagnostic::sarif_result(out, &source.display, "note", None, "text-inspect", &message)
        }
        Format::Json | Format::Jsonl => Ok(()),
    };
}

/// `,"inputs":N,"outcomes":{"pass":N,...},"exit":N`: the totals that end a batch envelope, and
/// with `--changed-lines` the places it left out on other lines.
pub(super) fn batch_totals(out: &mut impl Write, args: &Args, tally: &Tally) -> fmt::Result {
    write!(out, ",\"inputs\":{},\"outcomes\":{{", tally.inputs)?;
    for (i, (outcome, count)) in tally.outcomes.iter().enumerate() {
        comma(out, i)?;
        write!(out, "\"{outcome}\":{count}")?;
    }
    out.write_char('}')?;
    if args.changed_lines.is_some() {
        write!(
            out,
            ",\"changed_lines\":{{\"other\":{},\"other_inputs\":{}}}",
            tally.other_places, tally.other_inputs
        )?;
    }
    write!(out, ",\"exit\":{}", tally.exit())
}

/// The outcomes a summary counts, in this order whatever the order of the inputs, with what
/// each says of the inputs that had it, in the words of their headlines: what needs action
/// first, then what was not checked, then what passed.
const OUTCOME_WORDS: [(&str, &str); 12] = [
    ("refuse", "refused"),
    ("changed", "changed"),
    ("attention", "flagged"),
    ("invalid", "malformed"),
    ("different", "different"),
    ("error", "unreadable"),
    ("not-evaluated", "not evaluated"),
    ("stopped", "stopped"),
    ("skipped", "not checked"),
    (
        "pass-on-changed-lines",
        "passed with places refused on other lines",
    ),
    ("pass", "passed"),
    ("clear", "clear"),
];

/// What an outcome says of the inputs that had it, as a summary counts them: `2 passed`.
pub(super) fn outcome_words(outcome: &str) -> &'static str {
    OUTCOME_WORDS
        .iter()
        .find(|(id, _)| *id == outcome)
        .map_or("other", |(_, words)| words)
}

/// With `--changed-lines`, the one line that counts the places left out because they are on
/// lines the diff did not add, with the command that checks those files whole: in text, and as
/// a GitHub notice, so a reviewer knows the files hold more and how to see it.
pub(super) fn changed_lines_tally(out: &mut impl Write, args: &Args, tally: &Tally) -> fmt::Result {
    if args.changed_lines.is_none() || tally.other_places == 0 {
        return Ok(());
    }
    let paths: Vec<&[u8]> = tally.other_paths.iter().map(Vec::as_slice).collect();
    let message = format!(
        "{} place{} in {} file{} on lines the diff did not add {} not reported; to see them, \
         check the whole file{}: {}",
        tally.other_places,
        s(tally.other_places),
        tally.other_inputs,
        s(tally.other_inputs),
        if tally.other_places == 1 {
            "was"
        } else {
            "were"
        },
        s(tally.other_inputs),
        super::whole_check(args, &paths),
    );
    match args.format {
        Format::Github => diagnostic::github_notice(out, &message),
        _ => writeln!(out, "{message}"),
    }
}

/// The start of a SARIF log, up to its results: one run, whose columns count Unicode scalars.
/// The driver comes after the results, with a descriptor of each rule they name.
pub(super) fn sarif_head(out: &mut impl Write) -> fmt::Result {
    out.write_str(
        "{\"$schema\":\"https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json\",\
         \"version\":\"2.1.0\",\"runs\":[{\"columnKind\":\"unicodeCodePoints\",\"results\":[",
    )
}

/// Each `ruleId` the SARIF results in `report` name, added to `ids` once each.
pub(super) fn sarif_rule_ids(report: &[u8], ids: &mut Vec<String>) {
    let Ok(text) = std::str::from_utf8(report) else {
        return;
    };
    const KEY: &str = "\"ruleId\":\"";
    for (at, _) in text.match_indices(KEY) {
        if let Some((id, _)) = text
            .get(at + KEY.len()..)
            .and_then(|rest| rest.split_once('"'))
            && !ids.iter().any(|known| known == id)
        {
            ids.push(id.to_owned());
        }
    }
}

/// The guide that explains a rule ID, a review reason or another ID a SARIF result names.
fn rule_help(id: &str) -> &'static str {
    if RuleId::from_id(id).is_some() {
        "https://github.com/eliask/integrity/blob/master/text-policy/docs/policies.md#first-principles-rules"
    } else if id.starts_with("repertoire:") {
        "https://github.com/eliask/integrity/blob/master/text-policy/docs/policies.md#writing-system-packs"
    } else {
        "https://github.com/eliask/integrity/blob/master/text-policy/docs/inspector.md"
    }
}

/// `{"id":...,"shortDescription":...,"help":...,"helpUri":...}`: what a rule ID means, from the
/// shared catalogue the debugger and the extension show, so a code-scanning viewer explains it.
fn rule_descriptor(out: &mut impl Write, id: &str) -> fmt::Result {
    let (short, help) = match catalogue::explain(id) {
        Some(explanation) => (explanation.explanation, explanation.next_step),
        None => match id {
            "not-checked" => (
                "An input the check did not check, such as a binary file.",
                "Check it another way, or leave it out of the check on purpose.",
            ),
            "text-inspect" => (
                "A note about the run, such as a list a cap cut short.",
                "Read the note; it names the option that lists more.",
            ),
            "review-warnings" => (
                "The default review check warns or did not finish.",
                "Run text-inspect on the file without --policy to inspect the review warnings.",
            ),
            _ => ("A finding of text-inspect.", "See the inspector guide."),
        },
    };
    out.write_str("{\"help\":{\"text\":")?;
    records::string(out, help, true)?;
    out.write_str("},\"helpUri\":")?;
    records::string(out, rule_help(id), true)?;
    out.write_str(",\"id\":")?;
    records::string(out, id, true)?;
    out.write_str(",\"shortDescription\":{\"text\":")?;
    records::string(out, short, true)?;
    out.write_str("}}")
}

/// The end of a SARIF log: the driver, with a descriptor of each rule in `rules`, and the
/// invocation, with the run's exit status and, for a run that ended in an error, its message.
/// A run that only found something succeeded; exits 2, 3 and 4 did not.
pub(super) fn sarif_end(
    out: &mut impl Write,
    exit: u8,
    error: Option<&str>,
    rules: &[String],
    edition: Option<Edition>,
) -> fmt::Result {
    write!(
        out,
        "],\"tool\":{{\"driver\":{{\"informationUri\":\"https://github.com/eliask/integrity\",\
         \"name\":\"text-inspect\",\"rules\":[",
    )?;
    for (i, id) in rules.iter().enumerate() {
        comma(out, i)?;
        rule_descriptor(out, id)?;
    }
    write!(
        out,
        "],\"version\":\"{}\"}}}},\"invocations\":[{{\"executionSuccessful\":{},\"exitCode\":{exit}",
        env!("CARGO_PKG_VERSION"),
        exit <= 1
    )?;
    if let Some(message) = error.filter(|message| !message.is_empty()) {
        out.write_str(
            ",\"toolExecutionNotifications\":[{\"level\":\"error\",\"message\":{\"text\":",
        )?;
        let message = super::cut_message(message);
        records::string(out, &format!("text-inspect: {message}"), true)?;
        out.write_str("}}]")?;
    }
    out.write_str("}]")?;
    if let Some(edition) = edition {
        write!(out, ",\"properties\":{{\"edition\":\"{}\"}}", edition.id())?;
    }
    out.write_str("}]}\n")
}

/// `checked 3 inputs: 1 refused, 1 repaired, 1 passed`: the last line of a batch's text report,
/// the outcomes in a fixed order. In `--format github` the lines after the annotations are the
/// job summary, in Markdown: the line names the policy, and a list names each input that did
/// not pass, with why for one not checked, so a reviewer can act on the summary alone.
pub(super) fn batch_summary(
    out: &mut impl Write,
    args: &Args,
    label: Option<&str>,
    tally: &Tally,
) -> fmt::Result {
    let github = args.format == Format::Github;
    write!(out, "checked {} input{}", tally.inputs, s(tally.inputs))?;
    if let Some(label) = label.filter(|_| github) {
        write!(out, " under {}", code_span(&shown_label(label)))?;
    }
    if github && tally.annotations > 0 {
        write!(
            out,
            " ({} annotation{})",
            tally.annotations,
            s(tally.annotations)
        )?;
    }
    if tally.inputs == 0 {
        return writeln!(
            out,
            "{}",
            if tally.diff_empty {
                " (the diff is empty)"
            } else if args.changed_lines.is_some() {
                " (the diff adds no lines to any file)"
            } else {
                " (the --files-from list is empty)"
            }
        );
    }
    out.write_str(": ")?;
    let count = |id: &str| {
        tally
            .outcomes
            .iter()
            .find(|(outcome, _)| *outcome == id)
            .map_or(0, |(_, count)| *count)
    };
    let mut first = true;
    for (id, words) in OUTCOME_WORDS {
        let mut counts = vec![(count(id), words)];
        // A repaired input passed, but its accepted text differs from it.
        if id == "pass" {
            counts = vec![
                (tally.repaired, "repaired"),
                (count(id).saturating_sub(tally.repaired), words),
            ];
        }
        for (n, words) in counts.into_iter().filter(|(n, _)| *n > 0) {
            if !first {
                out.write_str(", ")?;
            }
            first = false;
            write!(out, "{n} {words}")?;
        }
    }
    if tally.file_findings > 0 {
        write!(
            out,
            "; {} with a final-newline finding",
            tally.file_findings
        )?;
    }
    out.write_char('\n')?;
    if github {
        for (words, name, why) in &tally.named {
            write!(out, "- {words}: {}", code_span(name))?;
            match why {
                Some(why) => writeln!(out, " ({})", markdown_text(why))?,
                None => out.write_char('\n')?,
            }
        }
    }
    // A change can add such characters on purpose, as a test fixture or recorded output does:
    // the way to keep them is to leave the file out, not to clean it. Said once for the run.
    if count("refuse") > 0 && args.changed_lines.is_some() {
        out.write_str(
            "A file that holds such characters on purpose, such as a test fixture or recorded \
             output, gets a skip line in .text-policy rather than a cleaning.\n",
        )?;
    }
    Ok(())
}

/// Why inputs a diff or a list named do not exist, said once after the summary however many
/// there are: a diff names files from the top of the repository, and a list of changed files
/// names deleted ones.
pub(super) fn missing_hint(out: &mut impl Write, args: &Args, tally: &Tally) -> fmt::Result {
    if tally.missing == 0 {
        return Ok(());
    }
    let count = format!(
        "{} input{} named {} not exist",
        tally.missing,
        s(tally.missing),
        if tally.missing == 1 { "does" } else { "do" }
    );
    if args.changed_lines.is_some() {
        writeln!(
            out,
            "{count}: git diff names each file from the top of the repository, so run \
             text-inspect there"
        )
    } else {
        writeln!(
            out,
            "{count}: a list of changed files names deleted files too, as git diff --name-only \
             does unless given --diff-filter=d"
        )
    }
}

/// A policy's label as a human report shows it. A policy file's label is its path, which JSON
/// carries as it is and a report escapes like any other name, so the line ends where the name does.
pub(super) fn shown_label(label: &str) -> String {
    diagnostic::display_name(label.as_bytes(), super::shown::Shown::TERMINAL)
}

/// `text` as a Markdown code span, which shows it literally: in a run of backticks longer than
/// any in it, with a space inside each end when it starts or ends with a backtick.
pub(super) fn code_span(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// `text` as Markdown that shows it literally: each character that can start Markdown syntax
/// or HTML escaped with a backslash, which Markdown reads as that character.
pub(super) fn markdown_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_[]<>&|~#!".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `"error":{"kind":"usage","message":"..."}`, with the requested and installed editions for an
/// edition this build lacks. The message is cut to a fixed length, so the field always fits a
/// small allowance.
pub(super) fn error_field(out: &mut impl Write, error: &CliError) -> fmt::Result {
    write!(out, "\"error\":{{\"kind\":\"{}\",\"message\":", error.kind)?;
    records::string(out, super::cut_message(&error.message), true)?;
    if let Some(code) = error.os_error {
        write!(out, ",\"os_error\":{code}")?;
    }
    if let Some(requested) = &error.requested_edition {
        out.write_str(",\"requested_edition\":")?;
        records::string(out, requested, true)?;
        out.write_str(",\"installed_editions\":[")?;
        for (i, edition) in Edition::installed().iter().enumerate() {
            comma(out, i)?;
            write!(out, "\"{}\"", edition.id())?;
        }
        out.write_char(']')?;
    }
    out.write_char('}')
}

/// A JSON document for an error that ended the run: outcome `error`, its exit status and the
/// error.
pub(super) fn error_document(out: &mut impl Write, error: &CliError) -> fmt::Result {
    write!(
        out,
        "{{\"schema\":{SCHEMA},\"outcome\":\"error\",\"exit\":{},",
        error.exit
    )?;
    error_field(out, error)?;
    out.write_str("}\n")
}

// ---------------------------------------------------------------------------------------------
// Streaming report renderers (used for inputs > 64 KiB; constant memory)
// ---------------------------------------------------------------------------------------------

pub(super) fn json_counts_u64(
    out: &mut (impl Write + ?Sized),
    counts: impl Into<CountSummary>,
) -> fmt::Result {
    let counts = counts.into();
    write!(
        out,
        "{{\"bytes\":{},\"graphemes\":{},\"scalars\":{},\"utf16_units\":{}}}",
        counts.bytes, counts.graphemes, counts.scalars, counts.utf16_units
    )
}

fn json_stream_location(out: &mut (impl Write + ?Sized), loc: &StreamLocation) -> fmt::Result {
    match loc {
        StreamLocation::Exact(r) => {
            write!(
                out,
                "{{\"kind\":\"exact\",\"span\":[{},{}]}}",
                r.start, r.end
            )
        }
        StreamLocation::Covering(r) => {
            write!(
                out,
                "{{\"kind\":\"covering\",\"span\":[{},{}]}}",
                r.start, r.end
            )
        }
        StreamLocation::Disjoint(rs) => {
            out.write_str("{\"kind\":\"disjoint\",\"spans\":[")?;
            for (i, r) in rs.iter().enumerate() {
                comma(out, i)?;
                write!(out, "[{},{}]", r.start, r.end)?;
            }
            out.write_str("]}")
        }
        StreamLocation::WholeField | _ => out.write_str("{\"kind\":\"whole_field\"}"),
    }
}
