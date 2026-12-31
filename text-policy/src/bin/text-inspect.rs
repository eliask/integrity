//! Inspect bytes, measure text, apply a `core` publication policy, or compare originals.
#![forbid(unsafe_code)]
#![cfg_attr(all(target_arch = "wasm32", target_os = "unknown"), no_main)]
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

use bounded_unicode::anatomy::RawSource;
use text_policy::changes::{Changes, changes, cleaned_changes, proposed_changes};
use text_policy::inspection::review::{Medium, ReviewOutcome, ReviewRequest, ReviewStream, review};
use text_policy::stream::{
    AdmitStream, MeasureStream, StreamAdmission, StreamEncoding, StreamLocation, StreamOptions,
};
use text_policy::transform::{self, Recipe, TransformError, Trial};
use text_policy::{
    Action, Admission, BomMode, Edition, Input, LimitBounds, OperationError, Options, PackId,
    PackSet, Policy, PolicyBuilder, PolicyStringError, PolicyStringErrorKind, PresetId, Repertoire,
    RuleId, ScalarSpan, Unit, repertoire_warnings,
};

use help::Topic;
use render::{Head, Stop};

#[path = "inspector/anatomy.rs"]
mod anatomy;
#[path = "inspector/change_list.rs"]
mod change_list;
#[path = "inspector/changed_lines.rs"]
mod changed_lines;
#[path = "inspector/diagnostic.rs"]
mod diagnostic;
#[path = "inspector/diff.rs"]
mod diff;
#[path = "inspector/explain.rs"]
mod explain;
#[path = "inspector/facts.rs"]
mod facts;
#[path = "inspector/filter.rs"]
mod filter;
#[path = "inspector/final_newline.rs"]
mod final_newline;
#[path = "inspector/help.rs"]
mod help;
#[path = "inspector/inventory.rs"]
mod inventory;
// Shared with the library, which keeps them out of its public API.
#[allow(dead_code)]
#[path = "../json.rs"]
mod json;
// Shared with the debugger, so a policy gets one label in both; each uses one detail level.
#[allow(dead_code)]
#[path = "../policy_label.rs"]
mod policy_label;
#[allow(dead_code)]
#[path = "../records.rs"]
mod records;
#[path = "inspector/render.rs"]
mod render;
#[allow(dead_code)]
#[path = "../sha256.rs"]
mod sha256;
#[path = "inspector/shown.rs"]
mod shown;
#[path = "inspector/terminal.rs"]
mod terminal;
#[path = "inspector/write.rs"]
mod write;

type ByteSpan = Range<usize>;

/// The version of the JSON report format.
const SCHEMA: u32 = 10;

const DEFAULT_FINDINGS: usize = 100;

/// The longest policy file read. A pinned string with every rule and limit set is under 1 KiB.
const POLICY_FILE_BYTES: usize = 65_536;

/// The default input cap, 8 MiB: above every text file of a sample of 12 repositories, whose
/// largest was 5.4 MB. A policy check of a 16 MiB file peaked at 21 to 85 MB of memory.
const DEFAULT_INPUT_BYTES: u64 = 8_388_608;
/// The default report cap per byte of the input cap.
const REPORT_BYTES_PER_INPUT_BYTE: u64 = 16;
/// The smallest default report cap, whatever the input cap.
const REPORT_BYTES_FLOOR: u64 = 2_097_152;
/// Fixed default working-storage cap (4 MiB) for streaming operations regardless of input size.
const DEFAULT_STREAM_STORAGE_BYTES: u64 = 4 * 1024 * 1024;
/// Fixed default report cap (128 MiB) for streaming operations when `--input-bytes` is unset.
const DEFAULT_STREAM_REPORT_BYTES: u64 = 128 * 1024 * 1024;
/// Reused per-worker streaming read chunk size (64 KiB) for the first read.
const STREAM_CHUNK_BYTES: usize = 64 * 1024;
/// Grown per-worker read chunk size (256 KiB) after the first chunk on larger streams.
const LARGE_STREAM_CHUNK_BYTES: usize = 256 * 1024;
/// Standard output buffer size for batch report emission.
const STDOUT_BUF_BYTES: usize = 64 * 1024;
/// Bounded prefix kept from chunk 0 on streamed inputs for encoding/BOM hints.
const HEAD_PREFIX_BYTES: usize = 8_000;

/// The longest entry a `--files-from` list may hold, far beyond any path a system accepts.
const LIST_ENTRY_BYTES: usize = 65_536;

/// The longest message an error document carries, so an error always fits a small fixed
/// allowance whatever the values it quotes.
const ERROR_MESSAGE_BYTES: usize = 2_048;

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl InputEncoding {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "utf8" | "utf-8" => Some(Self::Utf8),
            "utf16le" | "utf-16le" => Some(Self::Utf16Le),
            "utf16be" | "utf-16be" => Some(Self::Utf16Be),
            _ => None,
        }
    }

    /// The encoding as a reader names it: `UTF-8`, `UTF-16LE` or `UTF-16BE`.
    const fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Le => "UTF-16LE",
            Self::Utf16Be => "UTF-16BE",
        }
    }

    /// The value of `--encoding` that selects it.
    const fn option(self) -> &'static str {
        match self {
            Self::Utf8 => "utf8",
            Self::Utf16Le => "utf16le",
            Self::Utf16Be => "utf16be",
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
        }
    }

    const fn to_raw_source(self, bytes: &[u8]) -> RawSource<'_> {
        match self {
            Self::Utf8 => RawSource::utf8(bytes),
            Self::Utf16Le => RawSource::utf16_le(bytes),
            Self::Utf16Be => RawSource::utf16_be(bytes),
        }
    }

    const fn to_stream_encoding(self) -> StreamEncoding {
        match self {
            Self::Utf8 => StreamEncoding::Utf8,
            Self::Utf16Le => StreamEncoding::Utf16Le,
            Self::Utf16Be => StreamEncoding::Utf16Be,
        }
    }

    const fn to_input(self, bytes: &[u8]) -> Input<'_> {
        match self {
            Self::Utf8 => Input::utf8_bytes(bytes),
            Self::Utf16Le => Input::utf16_le_bytes(bytes),
            Self::Utf16Be => Input::utf16_be_bytes(bytes),
        }
    }
}

/// How reports are written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    /// For people: a headline per input and `PATH:LINE:COL: warning[ID]: ...` lines.
    Text,
    /// One JSON document: a report, or for several inputs an envelope holding one per input.
    Json,
    /// One JSON report per line, one per input.
    Jsonl,
    /// GitHub workflow commands that annotate each finding.
    Github,
    /// One SARIF 2.1.0 log for the whole run, with a result per finding, for code scanning.
    Sarif,
}

impl Format {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "text" => Some(Self::Text),
            "json" => Some(Self::Json),
            "jsonl" => Some(Self::Jsonl),
            "github" => Some(Self::Github),
            "sarif" => Some(Self::Sarif),
            _ => None,
        }
    }

    const fn json(self) -> bool {
        matches!(self, Self::Json | Self::Jsonl)
    }

    /// Whether the format annotates each finding for a CI system: GitHub commands or SARIF.
    const fn annotates(self) -> bool {
        matches!(self, Self::Github | Self::Sarif)
    }
}

/// Where accepted text goes, for a policy check that writes.
#[derive(Clone, PartialEq, Eq)]
enum Writing {
    None,
    /// `--write`: the accepted bytes on standard output.
    Stdout,
    /// `-o PATH`: a new file, or with `--overwrite` a replaced one.
    File {
        path: OsString,
        overwrite: bool,
    },
    /// `--in-place`: the input file, replaced atomically.
    InPlace,
}

/// An error that ends the run, with its exit status and its JSON `kind`.
#[derive(Debug)]
struct CliError {
    exit: u8,
    kind: &'static str,
    message: String,
    /// The edition asked for, when it is not installed.
    requested_edition: Option<String>,
    /// The platform's number for an I/O failure, which JSON gives as `os_error`.
    os_error: Option<i32>,
}

impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            exit: 2,
            kind: "usage",
            message: message.into(),
            requested_edition: None,
            os_error: None,
        }
    }

    fn policy(message: impl Into<String>) -> Self {
        Self {
            kind: "policy",
            ..Self::usage(message)
        }
    }

    fn io(message: impl Into<String>) -> Self {
        Self {
            kind: "io",
            ..Self::usage(message)
        }
    }

    fn edition(requested: &str, message: impl Into<String>) -> Self {
        Self {
            exit: 4,
            kind: "edition_unavailable",
            message: message.into(),
            requested_edition: Some(requested.to_owned()),
            os_error: None,
        }
    }
}

/// A message for a person about a file or stream that failed, and the platform's number for the
/// failure, which differs between systems and means nothing to a reader, so only JSON gives it,
/// as `os_error`.
#[derive(Debug)]
pub(crate) struct Problem {
    pub(crate) message: String,
    pub(crate) os_error: Option<i32>,
    /// The input does not exist, which a batch explains once for all such inputs.
    pub(crate) missing: bool,
}

impl Problem {
    pub(crate) fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            os_error: None,
            missing: false,
        }
    }

    /// `WHAT (REASON)`, as `cannot read "x.txt" (No such file or directory)`.
    pub(crate) fn io(what: impl std::fmt::Display, error: &io::Error) -> Self {
        Self {
            message: format!("{what} ({})", io_words(error)),
            os_error: error.raw_os_error(),
            missing: error.kind() == io::ErrorKind::NotFound,
        }
    }
}

impl From<Problem> for CliError {
    fn from(problem: Problem) -> Self {
        Self {
            os_error: problem.os_error,
            ..Self::io(problem.message)
        }
    }
}

/// What an I/O error says, without the platform's number: `No such file or directory`, not
/// `No such file or directory (os error 2)`.
pub(crate) fn io_words(error: &io::Error) -> String {
    let text = error.to_string();
    match error.raw_os_error() {
        Some(code) => text
            .strip_suffix(&format!(" (os error {code})"))
            .map_or_else(|| text.clone(), str::to_owned),
        None => text,
    }
}

impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self::usage(message)
    }
}

impl From<&str> for CliError {
    fn from(message: &str) -> Self {
        Self::usage(message)
    }
}

/// Why an operation on one input gave no report.
enum Failure {
    /// The run stops: a usage error found late, or output that cannot be written.
    Fatal(CliError),
    /// This input could not be read; the others are still checked.
    Input(Problem),
    /// `--skip-binary` skipped this input, which is not text, for the reason given.
    Skipped(String),
    /// The input's name is refused under its policy, for the reason given, so its contents
    /// were not checked.
    Name(String),
}

impl Failure {
    /// The failure as one that ends the run: for an operation on a single input.
    fn fatal(self) -> Self {
        match self {
            Self::Input(problem) => Self::Fatal(problem.into()),
            Self::Skipped(message) => Self::Fatal(CliError::io(message)),
            Self::Name(message) => Self::Fatal(CliError::policy(message)),
            fatal @ Self::Fatal(_) => fatal,
        }
    }
}

impl From<(u8, String)> for Failure {
    fn from((exit, message): (u8, String)) -> Self {
        Self::Fatal(CliError {
            exit,
            kind: "internal",
            message,
            requested_edition: None,
            os_error: None,
        })
    }
}

impl From<CliError> for Failure {
    fn from(error: CliError) -> Self {
        Self::Fatal(error)
    }
}

#[derive(Clone)]
struct Args {
    operation: Operation,
    /// The inputs of a batch operation.
    inputs: Inputs,
    caps: Options,
    /// Explicit cap flags when given on the command line (streaming operations choose different
    /// defaults from whole-input operations when omitted).
    explicit_input_bytes: Option<u64>,
    explicit_storage_bytes: Option<u64>,
    explicit_output_bytes: Option<u64>,
    /// The cap on each report.
    report_bytes: usize,
    findings_cap: usize,
    format: Format,
    detail: bool,
    full_source: bool,
    quiet: bool,
    final_newline: Option<final_newline::Mode>,
    encoding: InputEncoding,
    writing: Writing,
    /// A policy check that repairs the input fails.
    require_unchanged: bool,
    /// The name standard input is reported under.
    stdin_name: Option<OsString>,
    /// The options that selected the policy, as given, for a command a report suggests.
    policy_args: Vec<OsString>,
    /// Each `clean` transform as the user typed it, such as `--replace U+0003=U+005D`, in recipe
    /// order: what a change line names its maker by.
    transform_labels: Vec<String>,
    /// `--github-level`: the one command `--format github` annotates every finding with, or by
    /// default each finding's own severity, `error` for a refusal and `warning` for a review
    /// finding.
    github_level: Option<&'static str>,
    /// Skip an input whose first 8,000 bytes hold a NUL byte (git's definition of binary), or
    /// that is not a regular file, rather than check it.
    skip_binary: bool,
    /// `--changed-lines DIFF`: the inputs are the files the diff changes, and only findings on
    /// the lines it adds are reported.
    changed_lines: Option<OsString>,
    /// `--raw-unicode`: the text format shows combining marks, emoji and right-to-left letters
    /// as they are.
    raw_unicode: bool,
    /// `--color`, resolved: whether a text report colours its severities and verdicts.
    color: bool,
    /// `--line-endings crlf`: the written text ends each line in CR LF.
    crlf: bool,
    /// `--jobs N`: parallel worker threads for multi-file batches (1 = sequential).
    jobs: usize,
}

impl Args {
    /// Input cap for streaming operations: explicit `--input-bytes` when set; otherwise
    /// `u32::MAX` for `inspect` (`review` uses 32-bit spans) and unbounded for `measure` and
    /// policy checks.
    const fn stream_input_limit(&self, is_inspect: bool) -> u64 {
        match self.explicit_input_bytes {
            Some(limit) => limit,
            None if is_inspect => u32::MAX as u64,
            None => u64::MAX,
        }
    }

    /// Working-storage cap for streaming operations: 4 MiB unless `--storage-bytes` is given.
    const fn stream_storage_bytes(&self) -> u64 {
        match self.explicit_storage_bytes {
            Some(limit) => limit,
            None => DEFAULT_STREAM_STORAGE_BYTES,
        }
    }

    /// Output cap for streaming policy checks: unbounded when not writing or when neither
    /// `--input-bytes` nor `--output-bytes` is given; `4 * input_bytes` when `--input-bytes` is
    /// given without `--output-bytes`.
    const fn stream_output_limit(&self) -> u64 {
        if matches!(self.writing, Writing::None) {
            return u64::MAX;
        }
        if let Some(limit) = self.explicit_output_bytes {
            return limit;
        }
        match self.explicit_input_bytes {
            Some(input) => input.saturating_mul(4),
            None => u64::MAX,
        }
    }

    /// `StreamOptions` for streaming `AdmitStream`.
    fn stream_options(&self) -> StreamOptions {
        let kept = self.findings_cap.clamp(100, 10_000);
        StreamOptions::new()
            .with_storage_bytes(self.stream_storage_bytes())
            .with_input_bytes(self.stream_input_limit(false))
            .with_output_bytes(self.stream_output_limit())
            .with_kept_repairs_cap(kept)
    }

    /// `Options` for streaming `ReviewStream`.
    const fn review_stream_options(&self) -> Options {
        Options::for_max_input(self.stream_input_limit(true))
            .with_storage_bytes(self.stream_storage_bytes())
            .with_output_bytes(u32::MAX as u64)
    }

    /// Whether the current operation uses streaming evaluation on inputs over 64 KiB.
    const fn is_streaming_op(&self) -> bool {
        matches!(
            &self.operation,
            Operation::Batch(
                Check::Measure(_) | Check::Inspect(_) | Check::Policy { recipe: None, .. }
            )
        )
    }
}

/// What each input is checked by.
#[derive(Clone)]
enum Check {
    Inspect(Edition),
    Measure(Edition),
    /// A policy check, or with a recipe a cleaning: the recipe's transforms, then the policy.
    Policy {
        policy: Box<Policy>,
        label: String,
        recipe: Option<Box<Recipe>>,
        json_cache: Box<render::PolicyJsonCache>,
        /// A policy file's path lines, in order; the first that matches an input's path
        /// decides its policy, and the policy above applies where none does.
        paths: Vec<PathPolicy>,
    },
    Target(terminal::Direction, Edition),
}

/// A path line of a policy file: the paths its pattern matches get its policy, or with `skip`
/// are left out.
#[derive(Clone)]
struct PathPolicy {
    pattern: Vec<u8>,
    /// Where the line is, as a report names it: `FILE line N`.
    label: String,
    checked: Option<PathCheck>,
}

#[derive(Clone)]
struct PathCheck {
    policy: Box<Policy>,
    json_cache: Box<render::PolicyJsonCache>,
}

/// The first path line whose pattern matches `name`, a path as the diff or the list gives it.
fn path_policy<'p>(paths: &'p [PathPolicy], name: &OsStr) -> Option<&'p PathPolicy> {
    let name = name.as_encoded_bytes();
    let name = name.strip_prefix(b"./").unwrap_or(name);
    paths.iter().find(|path| path_matches(&path.pattern, name))
}

/// Whether `path` matches `pattern` whole, segment by segment: a `**` segment matches any
/// number of segments, `*` any run of bytes within a segment and `?` one byte, as in a git
/// `:(glob)` pathspec; every other byte matches itself.
fn path_matches(pattern: &[u8], path: &[u8]) -> bool {
    let pattern: Vec<&[u8]> = pattern.split(|&b| b == b'/').collect();
    let path: Vec<&[u8]> = path.split(|&b| b == b'/').collect();
    segments_match(&pattern, &path)
}

fn segments_match(pattern: &[&[u8]], path: &[&[u8]]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&b"**", rest)) => (0..=path.len()).any(|skip| {
            path.get(skip..)
                .is_some_and(|tail| segments_match(rest, tail))
        }),
        Some((first, rest)) => path.split_first().is_some_and(|(segment, others)| {
            segment_matches(first, segment) && segments_match(rest, others)
        }),
    }
}

/// `*` and `?` within one segment, by the usual backtracking to the last `*`, which takes time
/// proportional to the product of the lengths at worst.
fn segment_matches(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while let Some(&c) = text.get(t) {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&b) if b == b'?' || b == c => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    p = at + 1;
                    t = from + 1;
                    star = Some((at, from + 1));
                }
                None => return false,
            },
        }
    }
    pattern
        .get(p..)
        .is_some_and(|tail| tail.iter().all(|&b| b == b'*'))
}

impl Check {
    fn edition(&self) -> Edition {
        match self {
            Self::Inspect(edition) | Self::Measure(edition) | Self::Target(_, edition) => *edition,
            Self::Policy { policy, .. } => policy.edition(),
        }
    }

    const fn operation(&self) -> &'static str {
        match self {
            Self::Inspect(_) => "inspect",
            Self::Measure(_) => "measure",
            Self::Policy { recipe: None, .. } => "admit",
            Self::Policy { .. } => "clean",
            Self::Target(..) => "target",
        }
    }

    /// The JSON `label`: the policy's or the target's.
    fn label(&self) -> Option<&str> {
        match self {
            Self::Policy { label, .. } => Some(label),
            Self::Target(direction, _) => Some(direction.id()),
            _ => None,
        }
    }
}

#[derive(Clone)]
enum Operation {
    Batch(Check),
    Anatomy {
        path: OsString,
        edition: Edition,
        range: Option<ByteSpan>,
    },
    Explain {
        policy: Box<Policy>,
        label: String,
        path: OsString,
        range: Option<ByteSpan>,
    },
    Compare(OsString, OsString),
    PrintPolicyString(String),
    Help(Topic),
    Version,
}

/// The inputs of a batch: paths given as arguments, then those a list names.
#[derive(Clone, Default)]
struct Inputs {
    paths: Vec<OsString>,
    /// `--files-from PATH`, and whether its entries end in NUL rather than LF.
    list: Option<(OsString, bool)>,
}

impl Inputs {
    /// Whether the report is a batch: a list, or more than one path.
    fn is_batch(&self) -> bool {
        self.list.is_some() || self.paths.len() > 1
    }
}

impl Args {
    /// The GitHub command for a finding of `severity`: its own, unless `--github-level` sets one.
    fn github_severity<'s>(&self, severity: &'s str) -> &'s str {
        self.github_level.unwrap_or(severity)
    }

    /// The options a suggested command repeats so that it reads the input as the check did.
    fn input_words(&self) -> Vec<Vec<u8>> {
        match self.encoding {
            InputEncoding::Utf8 => Vec::new(),
            encoding => vec![
                b"--encoding".to_vec(),
                encoding.option().as_bytes().to_vec(),
            ],
        }
    }

    /// Whether the report is a batch: a list of inputs, a diff's files or more than one path.
    fn is_batch(&self) -> bool {
        self.inputs.is_batch() || self.changed_lines.is_some()
    }
}

/// `s` in double quotes, escaped for a terminal, with a quote inside it escaped too, so the name
/// ends where the closing quote stands.
fn quote(s: &OsStr) -> String {
    let shown = shown::Shown::TERMINAL.bytes(s.as_encoded_bytes());
    format!("\"{}\"", shown.replace('"', "\\\""))
}

/// The arguments with each `--option=value` split in two where `takes_value` names the option,
/// up to a `--` that ends the options.
fn split_option_values(
    args: impl Iterator<Item = OsString>,
    takes_value: impl Fn(&str) -> bool,
) -> Vec<OsString> {
    let mut split = Vec::new();
    let mut options = true;
    for arg in args {
        if options {
            if arg == "--" {
                options = false;
            } else if let Some((name, value)) = arg.to_str().and_then(|s| s.split_once('='))
                && name.starts_with("--")
                && takes_value(name)
            {
                split.push(name.into());
                split.push(value.into());
                continue;
            }
        }
        split.push(arg);
    }
    split
}

/// The nonnegative decimal integer `raw` given to `option`.
fn parse_count(option: &str, raw: &OsStr) -> Result<u64, String> {
    let digits = raw
        .to_str()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
    match digits.map(str::parse::<u64>) {
        Some(Ok(count)) => Ok(count),
        Some(Err(_)) => Err(format!(
            "invalid value {} for \"{option}\": the largest accepted is {}",
            quote(raw),
            u64::MAX
        )),
        None => Err(format!(
            "invalid value {} for \"{option}\": expected a whole number in decimal digits, \
             without a sign or a suffix such as K or M",
            quote(raw)
        )),
    }
}

fn parse_range(raw: &OsStr) -> Result<ByteSpan, String> {
    let invalid = || {
        format!(
            "invalid value {} for \"--range\" (expected START..END)",
            quote(raw)
        )
    };
    let s = raw.to_str().ok_or_else(invalid)?;
    let (start_s, end_s) = s.split_once("..").ok_or_else(invalid)?;
    if start_s.is_empty()
        || end_s.is_empty()
        || !start_s.bytes().all(|b| b.is_ascii_digit())
        || !end_s.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    let start = start_s.parse::<usize>().map_err(|_| invalid())?;
    let end = end_s.parse::<usize>().map_err(|_| invalid())?;
    if start > end {
        return Err(format!(
            "invalid range {}..{}: start exceeds end",
            start, end
        ));
    }
    Ok(start..end)
}

/// `edition "ID" is not installed in this build (installed: ...)`.
fn not_installed(id: &str) -> String {
    let installed: Vec<&str> = Edition::installed().iter().map(|ed| ed.id()).collect();
    format!(
        "edition \"{}\" is not installed in this build (installed: {})",
        text_policy::escape(id.as_bytes()),
        installed.join(", ")
    )
}

/// The edition named by `--edition`, or the newest edition this build installs. Typed selectors
/// (`u18`, `u18.0`, `u18.0r1`) resolve to the latest matching installed edition. An edition the
/// build does not install is an error, never replaced by another.
fn select_edition(id: Option<&OsStr>) -> Result<Edition, CliError> {
    let Some(raw) = id else {
        return Edition::newest()
            .ok_or_else(|| CliError::edition("", "this build installs no Unicode edition"));
    };
    let text = raw.to_string_lossy();
    raw.to_str()
        .and_then(Edition::resolve)
        .ok_or_else(|| CliError::edition(&text, not_installed(&text)))
}

/// Every long option, and whether it takes a value. `--final-newline` takes one only after `=`.
const OPTIONS: &[(&str, bool)] = &[
    ("--format", true),
    ("--github-level", true),
    ("--detail", false),
    ("--full-source", false),
    ("--quiet", false),
    ("--write", false),
    ("--output", true),
    ("--overwrite", false),
    ("--in-place", false),
    ("--require-unchanged", false),
    ("--print-policy-string", false),
    ("--help", false),
    ("--version", false),
    ("--final-newline", false),
    ("--files-from", true),
    ("--changed-lines", true),
    ("--null", false),
    ("--skip-binary", false),
    ("--raw-unicode", false),
    ("--color", true),
    ("--line-endings", true),
    ("--stdin-filename", true),
    ("--range", true),
    ("--encoding", true),
    ("--policy", true),
    ("--policy-string", true),
    ("--edition", true),
    ("--allow", true),
    ("--reject", true),
    ("--refuse-hidden-deletions", false),
    ("--repair", true),
    ("--permit", true),
    ("--limit", true),
    ("--bom", true),
    ("--input-bytes", true),
    ("--storage-bytes", true),
    ("--output-bytes", true),
    ("--report-bytes", true),
    ("--findings", true),
    ("--jobs", true),
    ("--remove", true),
    ("--replace", true),
    ("--collapse-spaces", false),
    ("--fold-width", false),
    ("--nfkc", false),
    ("--ascii-punctuation", false),
];

/// The options that add a transform to a `clean` recipe, in the order given.
const CLEAN_OPTIONS: &[&str] = &[
    "--remove",
    "--replace",
    "--collapse-spaces",
    "--fold-width",
    "--nfkc",
    "--ascii-punctuation",
];

/// The short options and the long option each stands for.
const SHORT: &[(&str, &str)] = &[
    ("-h", "--help"),
    ("-V", "--version"),
    ("-q", "--quiet"),
    ("-o", "--output"),
];

/// The options that select or change a policy.
const POLICY_OPTIONS: &[&str] = &[
    "--policy",
    "--policy-string",
    "--allow",
    "--reject",
    "--refuse-hidden-deletions",
    "--repair",
    "--permit",
    "--limit",
    "--bom",
];

/// The operations a first word can name.
const OPERATIONS: &[&str] = &[
    "inspect", "measure", "anatomy", "explain", "compare", "target", "filter", "facts", "clean",
    "help",
];

/// The long name of `arg` when it is a short option.
fn long_name(arg: &str) -> &str {
    SHORT
        .iter()
        .find(|&&(short, _)| short == arg)
        .map_or(arg, |&(_, long)| long)
}

fn takes_value(name: &str) -> bool {
    let name = long_name(name);
    OPTIONS
        .iter()
        .any(|&(option, value)| value && option == name)
}

/// The number of single-character insertions, deletions and substitutions between `a` and `b`.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut row = Vec::with_capacity(previous.len());
        row.push(i + 1);
        for (&cb, (&diagonal, &above)) in b.iter().zip(previous.iter().zip(previous.iter().skip(1)))
        {
            let left = row.last().copied().unwrap_or(0);
            row.push(
                (diagonal + usize::from(ca != cb))
                    .min(above + 1)
                    .min(left + 1),
            );
        }
        previous = row;
    }
    previous.last().copied().unwrap_or(0)
}

/// The candidate `word` most likely misspells: one it starts with three or more letters of, or
/// one at most two edits away (one for a candidate of up to four letters), ignoring case.
fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let word = word.to_ascii_lowercase();
    let letters = word.trim_start_matches('-').len();
    candidates
        .into_iter()
        .filter_map(|candidate| {
            let prefix = candidate.starts_with(word.as_str());
            let distance = if letters >= 3 && prefix {
                0
            } else {
                edit_distance(&word, candidate)
            };
            let allowed = if candidate.len() > 4 { 2 } else { 1 };
            (distance <= allowed).then_some((distance, candidate))
        })
        .min_by_key(|&(distance, _)| distance)
        .map(|(_, candidate)| candidate)
}

/// `; did you mean X?`, naming the candidate `word` most likely misspells.
fn did_you_mean<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
    closest(word, candidates).map_or_else(String::new, |found| format!("; did you mean {found}?"))
}

fn unknown_option(arg: &OsStr) -> String {
    // Short options do not combine, as -qh, or take their value joined, as -ofile.
    if let Some(letters) = arg
        .to_str()
        .and_then(|text| text.strip_prefix('-'))
        .filter(|rest| rest.len() > 1 && !rest.starts_with('-'))
    {
        let first = format!("-{}", letters.chars().next().unwrap_or('-'));
        if SHORT.iter().any(|&(short, _)| short == first) && !Path::new(arg).exists() {
            // The value is the user's, so it is quoted and escaped like any other.
            let rest = letters.get(1..).unwrap_or_default();
            let advice = if first == "-o" {
                let path = rest.strip_prefix('=').unwrap_or(rest);
                format!(
                    "give the path after a space, as -o {}",
                    change_list::shell_line(&[path.as_bytes()])
                )
            } else {
                let each: Vec<Vec<u8>> = letters
                    .chars()
                    .map(|c| format!("-{c}").into_bytes())
                    .collect();
                let each: Vec<&[u8]> = each.iter().map(Vec::as_slice).collect();
                format!(
                    "give each on its own, as {}",
                    change_list::shell_line(&each)
                )
            };
            return format!(
                "unknown option {}: short options do not combine; {advice}",
                quote(arg)
            );
        }
    }
    // A file whose name starts with a dash reads as an option unless -- comes first.
    if Path::new(arg).exists() {
        return format!(
            "unknown option {}; for the file of that name, put -- before it: text-inspect -- {}",
            quote(arg),
            change_list::shell_line(&[arg.as_encoded_bytes()])
        );
    }
    let suggestion = arg.to_str().map_or_else(String::new, |name| {
        let name = name.split_once('=').map_or(name, |(name, _)| name);
        did_you_mean(name, OPTIONS.iter().map(|&(option, _)| option))
    });
    format!(
        "unknown option {}{suggestion} (text-inspect --help lists the options; put -- before a \
         file name that starts with -)",
        quote(arg)
    )
}

/// What a value-taking `option` is missing.
fn missing_value(option: &str) -> String {
    let what = match option {
        "--format" => "text, json, jsonl, github or sarif",
        "--github-level" => "warning or error",
        "--color" => "auto, always or never",
        "--line-endings" => "lf or crlf",
        "--output" => "a path",
        "--files-from" => "a path, or - for standard input",
        "--changed-lines" => "a diff file, or - for standard input",
        "--stdin-filename" => "a name",
        "--range" => "START..END",
        "--encoding" => "utf8, utf16le or utf16be",
        "--policy" => "a preset ID or a policy file",
        "--policy-string" => "a policy string",
        "--edition" => "an edition ID",
        "--allow" => "a pack ID or scalar span (uXXXX or uXXXX..uYYYY)",
        "--reject" | "--repair" | "--permit" => "a rule ID",
        "--limit" => "UNIT=BOUND",
        "--bom" => "text or strip",
        "--remove" => "a selector, such as U+0003 or controls",
        "--replace" => "SELECTOR=WITH, such as U+2028=LF",
        _ => "a number",
    };
    format!("{option} requires {what}")
}

/// `invalid value "VALUE" for "OPTION": WHY`.
fn invalid_value(option: &str, value: &OsStr, why: impl std::fmt::Display) -> String {
    format!("invalid value {} for \"{option}\": {why}", quote(value))
}

/// `a, b or c`.
fn list_or(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

fn is_positive_version(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes.next().is_some_and(|b| matches!(b, b'1'..=b'9')) && bytes.all(|b| b.is_ascii_digit())
}

fn parse_rule(option: &str, value: &OsStr) -> Result<RuleId, String> {
    let id = value.to_str().unwrap_or_default();
    RuleId::resolve(id).ok_or_else(|| {
        if let Some((family, ver)) = id.split_once('@')
            && is_positive_version(ver)
            && let Some(latest) = RuleId::resolve(family)
        {
            return invalid_value(
                option,
                value,
                format!(
                    "rule version {id} is not available in this build (available: {})",
                    latest.as_str()
                ),
            );
        }
        let suggestion = did_you_mean(id, RuleId::ALL.iter().map(RuleId::family));
        invalid_value(
            option,
            value,
            format!("not a rule ID{suggestion} (text-inspect --help lists the rules)"),
        )
    })
}

enum AllowItem {
    Pack(PackId),
    Span(ScalarSpan),
}

fn parse_allow_scalar(text: &str) -> Result<char, String> {
    let hex = text
        .strip_prefix('u')
        .ok_or_else(|| "scalar must start with lowercase u".to_owned())?;
    let bytes = hex.as_bytes();
    let ok = match bytes {
        [_, _, _, _] => bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        [first, ..] if bytes.len() == 5 => {
            *first != b'0' && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }
        [b'1', b'0', ..] if bytes.len() == 6 => {
            bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }
        _ => false,
    };
    if !ok {
        return Err(
            "expected lowercase uXXXX (4 to 6 hex digits, no leading zero past 4 digits)"
                .to_owned(),
        );
    }
    let cp = u32::from_str_radix(hex, 16).map_err(|_| "invalid hex scalar".to_owned())?;
    char::from_u32(cp).ok_or_else(|| "surrogate or out-of-range scalar".to_owned())
}

fn parse_allow(value: &OsStr) -> Result<AllowItem, String> {
    let text = value.to_str().ok_or_else(|| {
        let ids: Vec<&str> = PackId::ALL.iter().map(PackId::family).collect();
        invalid_value(
            "--allow",
            value,
            format!("expected {} or uXXXX[..uYYYY]", list_or(&ids)),
        )
    })?;
    if let Some(pack) = PackId::resolve(text) {
        return Ok(AllowItem::Pack(pack));
    }
    if let Some((family, ver)) = text.split_once('@')
        && is_positive_version(ver)
        && let Some(latest) = PackId::resolve(family)
    {
        return Err(invalid_value(
            "--allow",
            value,
            format!(
                "pack version {text} is not available in this build (available: {})",
                latest.as_str()
            ),
        ));
    }
    if text.contains("..")
        || text.strip_prefix('u').is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
    {
        let span = if let Some((lo_s, hi_s)) = text.split_once("..") {
            let lo = parse_allow_scalar(lo_s).map_err(|e| invalid_value("--allow", value, e))?;
            let hi = parse_allow_scalar(hi_s).map_err(|e| invalid_value("--allow", value, e))?;
            ScalarSpan::new(lo, hi).map_err(|e| invalid_value("--allow", value, e.to_string()))?
        } else {
            ScalarSpan::single(
                parse_allow_scalar(text).map_err(|e| invalid_value("--allow", value, e))?,
            )
        };
        return Ok(AllowItem::Span(span));
    }
    let ids: Vec<&str> = PackId::ALL.iter().map(PackId::family).collect();
    let suggestion = did_you_mean(text, ids.iter().copied());
    Err(invalid_value(
        "--allow",
        value,
        format!("expected {} or uXXXX[..uYYYY]{suggestion}", list_or(&ids)),
    ))
}

/// `UNIT=MAX`, `UNIT=MIN..MAX`, `UNIT=MIN..` or `UNIT=..MAX`, the bounds of a short form.
fn parse_limit(value: &OsStr) -> Result<(Unit, LimitBounds), String> {
    let invalid = || {
        invalid_value(
            "--limit",
            value,
            "expected UNIT=MAX, UNIT=MIN..MAX, UNIT=MIN.. or UNIT=..MAX, with UNIT one of bytes, \
             scalars, utf16 or graphemes and each bound in decimal digits",
        )
    };
    let text = value.to_str().ok_or_else(invalid)?;
    let (unit, bound) = text.split_once('=').ok_or_else(invalid)?;
    let unit = unit.parse::<Unit>().map_err(|_| invalid())?;
    let number = |digits: &str| {
        if digits.is_empty() {
            Ok(None)
        } else if digits.bytes().all(|b| b.is_ascii_digit()) {
            digits.parse::<u64>().map(Some).map_err(|_| invalid())
        } else {
            Err(invalid())
        }
    };
    let bounds = match bound.split_once("..") {
        Some((min, max)) => LimitBounds {
            min: number(min)?,
            max: number(max)?,
        },
        None => LimitBounds {
            min: None,
            max: Some(number(bound)?.ok_or_else(invalid)?),
        },
    };
    if bounds.is_empty() {
        return Err(invalid_value(
            "--limit",
            value,
            "names no bound; give a minimum, a maximum or both",
        ));
    }
    Ok((unit, bounds))
}

/// The `--format` the arguments ask for, read before anything else so that an error in the
/// other arguments is reported in it. An invalid value is reported as text.
fn requested_format(args: &[OsString]) -> Format {
    let mut format = Format::Text;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else { continue };
        if text == "--" {
            break;
        }
        let value = match text.strip_prefix("--format") {
            Some("") => args.next().and_then(|value| value.to_str()),
            Some(rest) => rest.strip_prefix('='),
            None => {
                if takes_value(text) {
                    args.next();
                }
                continue;
            }
        };
        format = value.and_then(Format::parse).unwrap_or(Format::Text);
    }
    format
}

/// The help or version page the arguments ask for: `-h`, `--help`, `-V` or `--version` anywhere
/// before `--`, or a first word `help`. A help page is about the operation the first word names,
/// or a policy check when a policy option is given.
fn requested_page(args: &[OsString]) -> Result<Option<Operation>, String> {
    let (mut help, mut version, mut policy) = (false, false, false);
    let mut words: Vec<&OsStr> = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str().map(long_name) {
            Some("--") => break,
            Some("--help") => help = true,
            Some("--version") => version = true,
            Some(name) if name.starts_with('-') && name != "-" => {
                policy |= POLICY_OPTIONS.contains(&name);
                if takes_value(name) {
                    args.next();
                }
            }
            _ => words.push(arg),
        }
    }
    let first = words.first().and_then(|word| word.to_str());
    if first == Some("help") {
        let topic = match words.get(1) {
            None => Topic::Reference,
            Some(name) if *name == "help" => Topic::Reference,
            Some(name) => name.to_str().and_then(Topic::named).ok_or_else(|| {
                format!(
                    "no help page for {} (pages: {})",
                    quote(name),
                    Topic::names()
                )
            })?,
        };
        return Ok(Some(Operation::Help(topic)));
    }
    if help {
        let topic = first.and_then(Topic::named).unwrap_or(if policy {
            Topic::Policy
        } else {
            Topic::Reference
        });
        return Ok(Some(Operation::Help(topic)));
    }
    Ok(version.then_some(Operation::Version))
}

/// The one base a policy starts from.
enum Base {
    Preset(PresetId),
    /// `--policy-string`: a short form, or a pinned `tp1:` string.
    String(OsString),
    /// `--policy FILE`.
    File(OsString),
}

/// The policy selected on the command line, before it is built or read: an edition, one base,
/// and the modifiers applied to it in a fixed order whatever the order of the options.
#[derive(Default)]
struct PolicySelectors {
    base: Option<Base>,
    refuse_hidden_deletions: bool,
    actions: Vec<(RuleId, Action)>,
    packs: Option<PackSet>,
    scalars: Vec<ScalarSpan>,
    limits: Vec<(Unit, LimitBounds)>,
    bom: Option<BomMode>,
    edition: Option<OsString>,
}

/// A policy and the label a reader sees for it, with a policy file's path lines.
struct Selected {
    policy: Box<Policy>,
    label: String,
    paths: Vec<PathPolicy>,
}

/// A refused policy string, naming the bytes at fault and, where the parser's words leave it
/// unclear, the cause.
fn policy_string_error(what: &str, text: &[u8], error: &PolicyStringError) -> CliError {
    let span = error.span();
    let token = text.get(span.clone()).unwrap_or_default();
    let at = |token: &[u8]| {
        if token.is_empty() {
            format!("at byte {}", span.start)
        } else {
            format!(
                "at \"{}\" (bytes {}..{})",
                text_policy::escape(token),
                span.start,
                span.end
            )
        }
    };
    let hex = |b: &u8| b.is_ascii_digit() || (b'a'..=b'f').contains(b);
    let message = match error.kind() {
        _ if text.is_empty() => format!(
            "invalid {what}: it is empty; expected a pinned tp1: string or a short form such as \
             prose:any"
        ),
        PolicyStringErrorKind::UnsupportedEdition => {
            let id = String::from_utf8_lossy(token);
            return CliError::edition(
                &id,
                format!(
                    "invalid {what}: {} (bytes {}..{})",
                    not_installed(&id),
                    span.start,
                    span.end
                ),
            );
        }
        kind @ PolicyStringErrorKind::FeatureDisabled { feature, .. }
            if feature.starts_with("edition-") =>
        {
            return CliError::edition(
                &String::from_utf8_lossy(token),
                format!("invalid {what}: {kind} {}", at(token)),
            );
        }
        PolicyStringErrorKind::InvalidSyntax { expected }
            if expected.contains("checksum") && !token.iter().all(hex) =>
        {
            // The parser read the last segment as the checksum; show only how it ends.
            let tail = token.len().saturating_sub(24);
            let ellipsis = if tail > 0 { "..." } else { "" };
            format!(
                "invalid {what}: it has no checksum at its end, so it may be cut short: a tp1: \
                 string ends with \":\" and 16 lowercase hex digits, but this one ends with \
                 \"{ellipsis}{}\" (byte {})",
                text_policy::escape(token.get(tail..).unwrap_or_default()),
                span.end
            )
        }
        PolicyStringErrorKind::ChecksumMismatch => {
            // The checksum is the first 8 bytes of SHA-256 over everything before the last
            // colon, as the policy-string specification defines it.
            let body = text.get(..span.start.saturating_sub(1)).unwrap_or_default();
            let expected: String = sha256::sha256(body)
                .iter()
                .take(8)
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!(
                "invalid {what}: its checksum \"{}\" (bytes {}..{}) does not match the rest of \
                 the string, whose checksum is \"{expected}\", so the string or its checksum \
                 changed after it was pinned; pin the policy again with --print-policy-string",
                text_policy::escape(token),
                span.start,
                span.end
            )
        }
        // The message names the whitespace or byte-order mark itself.
        kind @ PolicyStringErrorKind::InvalidSyntax { .. }
            if matches!(token, b"\n" | b"\r" | b" " | b"\xEF\xBB\xBF") =>
        {
            format!(
                "invalid {what}: {kind} (bytes {}..{})",
                span.start, span.end
            )
        }
        // A misspelled action, as `emoji=rejet`.
        kind @ PolicyStringErrorKind::InvalidSyntax { expected }
            if expected.contains("reject") && !token.is_empty() =>
        {
            let suggestion = did_you_mean(
                &String::from_utf8_lossy(token),
                ["reject", "repair", "permit"],
            );
            format!("invalid {what}: {kind} {}{suggestion}", at(token))
        }
        PolicyStringErrorKind::UnknownId => {
            let pinned = text.starts_with(b"tp1:");
            let presets = PresetId::ALL
                .iter()
                .map(|id| if pinned { id.as_str() } else { id.family() });
            let rules = RuleId::ALL
                .iter()
                .map(|id| if pinned { id.as_str() } else { id.family() });
            let packs = PackId::ALL
                .iter()
                .map(|id| if pinned { id.as_str() } else { id.family() });
            // A setting's key, before `=` or `@`, names a rule; anywhere else the ID is a preset
            // or a pack, so those come first among equally close candidates.
            let ids: Vec<&str> = if matches!(text.get(span.end), Some(b'=' | b'@')) {
                rules.chain(presets).chain(packs).collect()
            } else {
                presets.chain(packs).chain(rules).collect()
            };
            let suggestion = did_you_mean(&String::from_utf8_lossy(token), ids);
            format!(
                "invalid {what}: {} {}{suggestion}",
                PolicyStringErrorKind::UnknownId,
                at(token)
            )
        }
        // Settings joined by colons, as `any:a@1=reject:b@1=reject`: the colon before the second.
        _ if !text.starts_with(b"tp") && settings_colon(text).is_some() => {
            let at = settings_colon(text).unwrap_or_default();
            format!(
                "invalid {what}: settings are joined by commas, not colons, but a colon joins two \
                 at byte {at}; write prose:any:emoji=reject,bidi-controls=reject"
            )
        }
        // A second repertoire section, as `prose:latin-text:greek-text`.
        PolicyStringErrorKind::InvalidSyntax { expected }
            if expected.contains("KEY=VALUE")
                && std::str::from_utf8(token).is_ok_and(|id| PackId::resolve(id).is_some()) =>
        {
            format!(
                "invalid {what}: {} {} is a second repertoire section; join packs with +, as \
                 latin-text+greek-text",
                String::from_utf8_lossy(token),
                at(token)
            )
        }
        // A setting the base already has, as `prose:any:cr=repair`.
        kind @ PolicyStringErrorKind::RedundantSetting if !text.starts_with(b"tp") => {
            format!(
                "invalid {what}: {kind} {}: the start already has that action, and a short form \
                 names a setting only where it changes the start (the options, such as \
                 --repair, may repeat it)",
                at(token)
            )
        }
        // Sections out of order, or settings joined by colons as `any:a@1=reject:b@1=reject`.
        kind @ PolicyStringErrorKind::InvalidSyntax { .. }
            if !text.starts_with(b"tp")
                && (token.contains(&b'=')
                    || text
                        .split(|&b| b == b':')
                        .filter(|s| s.contains(&b'='))
                        .count()
                        > 1) =>
        {
            format!(
                "invalid {what}: {kind} {}; a short form is PRESET:REPERTOIRE:SETTINGS in that \
                 order, with packs joined by + and settings by commas, as in \
                 prose:latin-text:emoji=reject,bidi-controls=reject",
                at(token)
            )
        }
        kind => format!("invalid {what}: {kind} {}", at(token)),
    };
    CliError::policy(message)
}

/// The byte of the colon that joins two settings in a short form, such as the second colon of
/// `any:a@1=reject:b@1=reject`, if any.
fn settings_colon(text: &[u8]) -> Option<usize> {
    let mut at: usize = 0;
    let mut settings = 0;
    for segment in text.split(|&b| b == b':') {
        if segment.contains(&b'=') {
            settings += 1;
            if settings == 2 {
                return at.checked_sub(1);
            }
        }
        at += segment.len() + 1;
    }
    None
}

/// A path line's number, pattern and pinned policy (`None` for `skip`).
type PathLine<'b> = (usize, &'b [u8], Option<&'b [u8]>);
type PolicyLines<'b> = ((usize, &'b [u8]), Vec<PathLine<'b>>);

/// The lines of a policy file: the policy line and its number, then each path line. The file
/// holds one pinned `tp1:` string on a line of its own, and may add path lines, a pattern,
/// spaces or tabs, and a pinned string or `skip`; blank lines; and lines whose first character
/// other than a space or tab is `#`. Lines end in LF, CRLF or nothing.
fn policy_file_lines(bytes: &[u8]) -> Result<PolicyLines<'_>, String> {
    let blank = |b: &u8| matches!(b, b' ' | b'\t');
    let mut found: Option<(usize, &[u8])> = None;
    let mut paths = Vec::new();
    for (index, raw) in bytes.split(|&b| b == b'\n').enumerate() {
        let number = index + 1;
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let start = line.iter().position(|b| !blank(b)).unwrap_or(line.len());
        if line.get(start).is_none_or(|&b| b == b'#') {
            continue;
        }
        let cause = if number == 1 && line.starts_with("\u{FEFF}".as_bytes()) {
            Some("a byte-order mark before the policy string; save the file without one")
        } else if start > 0 {
            Some("white space before the policy string")
        } else if line.ends_with(b" ") || line.ends_with(b"\t") {
            Some("white space after the policy string")
        } else if line.contains(&b'\r') {
            Some("a carriage return inside the line")
        } else if line.contains(&b'#') {
            Some("a comment after the policy string; put comments on lines of their own")
        } else {
            None
        };
        if let Some(cause) = cause {
            return Err(format!("line {number}: {cause}"));
        }
        if let Some((pattern, rest)) = line
            .iter()
            .position(blank)
            .and_then(|gap| line.split_at_checked(gap))
        {
            let value = rest
                .iter()
                .position(|b| !blank(b))
                .and_then(|at| rest.get(at..))
                .unwrap_or_default();
            if value.iter().any(blank) {
                return Err(format!(
                    "line {number}: more than a pattern and a policy; a path line holds a \
                     pattern, then a pinned tp1: string or skip"
                ));
            }
            if let Some(cause) = pattern_problem(pattern) {
                return Err(format!("line {number}: {cause}"));
            }
            paths.push((number, pattern, (value != b"skip").then_some(value)));
            continue;
        }
        if let Some((first, _)) = found {
            return Err(format!(
                "line {number}: a second policy string; a policy file holds one, here on line \
                 {first}"
            ));
        }
        found = Some((number, line));
    }
    let found = found.ok_or_else(|| "it holds no policy string".to_owned())?;
    Ok((found, paths))
}

/// What a path line's pattern cannot be: patterns name paths from the top of the repository
/// with `*`, `?` and whole `**` segments only, so each reads the same in every tool.
fn pattern_problem(pattern: &[u8]) -> Option<&'static str> {
    if pattern.starts_with(b"/") || pattern.ends_with(b"/") {
        Some("a pattern starting or ending with /; name paths from the top, as dir/**")
    } else if pattern
        .split(|&b| b == b'/')
        .any(|s| s.is_empty() || s == b"." || s == b"..")
    {
        Some("an empty, . or .. segment in the pattern")
    } else if pattern
        .split(|&b| b == b'/')
        .any(|s| s != b"**" && s.windows(2).any(|w| w == b"**"))
    {
        Some("** inside a segment; ** stands for whole segments, as dir/**/name")
    } else if pattern
        .iter()
        .any(|b| matches!(b, b'[' | b']' | b'{' | b'}' | b'\\' | b'!'))
    {
        Some("a [, ], {, }, \\ or ! in the pattern; patterns take *, ? and ** only")
    } else {
        None
    }
}

/// Why `--policy TEXT`, which names no file, was more likely meant as a preset or a policy
/// string than as a path: a policy string or short form, a versioned ID such as `prose@2`, or a
/// bare word such as `prose`. `None` for what looks like a path.
fn not_a_policy_file(text: &str) -> Option<String> {
    let ids: Vec<&str> = PresetId::ALL.iter().map(PresetId::family).collect();
    let first = text.split(':').next().unwrap_or_default();
    if text.contains(':')
        && (first.starts_with("tp")
            || first == "any"
            || PresetId::resolve(first).is_some()
            || PackId::resolve(first).is_some()
            || looks_like_id(first))
    {
        return Some(
            "a policy string, not a preset or a file; give it with --policy-string".to_owned(),
        );
    }
    let word = text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !looks_like_id(text) && !word {
        return None;
    }
    if let Some((family, ver)) = text.split_once('@')
        && is_positive_version(ver)
        && let Some(latest) = PresetId::resolve(family)
    {
        return Some(format!(
            "preset version {text} is not available in this build (available: {})",
            latest.as_str()
        ));
    }
    let suggestion = did_you_mean(text, ids.iter().copied());
    Some(format!(
        "not a preset{suggestion} (presets: {}) and no file of that name",
        list_or(&ids)
    ))
}

/// Whether `text` looks like a versioned ID, such as `prose@2`, rather than a path.
fn looks_like_id(text: &str) -> bool {
    text.split_once('@').is_some_and(|(name, version)| {
        !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !version.is_empty()
            && version.bytes().all(|b| b.is_ascii_digit())
    })
}

impl PolicySelectors {
    fn any(&self) -> bool {
        self.base.is_some()
            || self.refuse_hidden_deletions
            || !self.actions.is_empty()
            || self.packs.is_some()
            || !self.scalars.is_empty()
            || !self.limits.is_empty()
            || self.bom.is_some()
    }

    /// Build the selected policy: the edition, the base, then the modifiers.
    fn build(self) -> Result<Selected, CliError> {
        let pinned = match &self.base {
            Some(Base::File(_)) => true,
            Some(Base::String(text)) => text.as_encoded_bytes().starts_with(b"tp"),
            _ => false,
        };
        if pinned && self.edition.is_some() {
            return Err(CliError::usage(
                "--edition cannot be combined with a pinned policy, which names its edition; \
                 --edition selects the edition of a preset, a short form or rules given as options",
            ));
        }
        let edition = || select_edition(self.edition.as_deref());
        // A policy file is named by its file, which says more to its reader than a list of rules;
        // changed by modifiers, it is a policy of its own, labelled by what it checks.
        let modified = self.refuse_hidden_deletions
            || !self.actions.is_empty()
            || self.packs.is_some()
            || !self.scalars.is_empty()
            || !self.limits.is_empty()
            || self.bom.is_some();
        let file_label = match &self.base {
            Some(Base::File(path)) if path != "-" && !modified => {
                Some(path.to_string_lossy().into_owned())
            }
            _ => None,
        };
        let mut existing_scalars: Vec<ScalarSpan> = Vec::new();
        let mut paths = Vec::new();
        let builder = match &self.base {
            None => PolicyBuilder::new(edition()?),
            Some(Base::Preset(preset)) => PolicyBuilder::new(edition()?).preset(*preset),
            Some(Base::String(text)) => {
                let edition = if pinned { Edition::newest() } else { None };
                let edition = match edition {
                    Some(edition) => edition,
                    None => select_edition(self.edition.as_deref())?,
                };
                let parsed =
                    Policy::parse_or_expand(text.as_encoded_bytes(), edition).map_err(|error| {
                        policy_string_error("policy string", text.as_encoded_bytes(), &error)
                    })?;
                existing_scalars = parsed.repertoire().scalar_set().spans().to_vec();
                parsed.into_builder()
            }
            Some(Base::File(path)) => {
                let (parsed, lines) = read_policy_file(path)?;
                paths = lines;
                existing_scalars = parsed.repertoire().scalar_set().spans().to_vec();
                parsed.into_builder()
            }
        };
        let policy = self.modify(builder, existing_scalars)?;
        // Modifiers change the policy each path gets, so a report's command that adds one, such
        // as --permit direction-marks, checks that path's policy changed.
        if modified {
            for line in &mut paths {
                if let Some(checked) = &mut line.checked {
                    let spans = checked.policy.repertoire().scalar_set().spans().to_vec();
                    let changed =
                        self.modify(checked.policy.as_ref().clone().into_builder(), spans)?;
                    line.label = render::policy_label(&changed);
                    *checked.json_cache = render::PolicyJsonCache::new(&changed);
                    *checked.policy = changed;
                }
            }
        }
        for warning in repertoire_warnings(policy.edition(), policy.repertoire()) {
            let _ = writeln!(io::stderr(), "warning: {}", warning.message());
        }
        Ok(Selected {
            label: file_label.unwrap_or_else(|| render::policy_label(&policy)),
            policy: Box::new(policy),
            paths,
        })
    }

    /// The modifiers applied to a base: `existing` are its explicit scalar spans, which a
    /// changed set of packs keeps.
    fn modify(
        &self,
        mut builder: PolicyBuilder,
        existing: Vec<ScalarSpan>,
    ) -> Result<Policy, CliError> {
        if self.refuse_hidden_deletions {
            builder = builder.refuse_hidden_deletions();
        }
        if let Some(packs) = self.packs {
            let mut repertoire = Repertoire::packs(packs);
            for span in existing.into_iter().chain(self.scalars.iter().copied()) {
                repertoire = repertoire
                    .with_scalar_range(span.start(), span.end())
                    .map_err(|error| CliError::policy(error.to_string()))?;
            }
            builder = builder.repertoire(repertoire);
        } else {
            for span in &self.scalars {
                builder = builder.repertoire_scalar_range(span.start(), span.end());
            }
        }
        for &(rule, action) in &self.actions {
            builder = builder.action(rule, action);
        }
        for &(unit, bounds) in &self.limits {
            builder = builder.limit(unit, bounds);
        }
        if let Some(bom) = self.bom {
            builder = builder.bom(bom);
        }
        builder
            .build()
            .map_err(|error| CliError::policy(error.to_string()))
    }
}

/// The pinned policy of a policy file, and its path lines with their policies.
fn read_policy_file(path: &OsStr) -> Result<(Policy, Vec<PathPolicy>), CliError> {
    let bytes = read_input(path, POLICY_FILE_BYTES).map_err(|error| {
        let missing = error.kind() == io::ErrorKind::NotFound;
        let mut error = CliError::from(Problem::io(
            format_args!("cannot read {}", quote(path)),
            &error,
        ));
        // A hook or a scan set up for a repository's policy file, run where there is none.
        if missing {
            error.message.push_str(&format!(
                "; write one with text-inspect --print-policy-string --policy source > {}, or \
                 check with a preset, such as --policy source",
                change_list::shell_line(&[path.as_encoded_bytes()])
            ));
        }
        error
    })?;
    if bytes.len() > POLICY_FILE_BYTES {
        return Err(CliError::policy(format!(
            "policy file {} exceeds {POLICY_FILE_BYTES} bytes",
            quote(path)
        )));
    }
    let file = quote(path);
    let ((number, pinned), lines) = policy_file_lines(&bytes)
        .map_err(|cause| CliError::policy(format!("invalid policy file {file}: {cause}")))?;
    let parse = |number: usize, pinned: &[u8]| {
        Policy::parse(pinned).map_err(|error| {
            let what = format!("policy file {file}, line {number}");
            // A short form names no edition, so a stored file holds the pinned string it
            // expands to, which this command writes.
            if matches!(error.kind(), PolicyStringErrorKind::InvalidSyntax { expected }
                if expected.contains("this is a short form"))
            {
                let command = change_list::shell_line(&[
                    b"text-inspect",
                    b"--print-policy-string",
                    b"--policy-string",
                    pinned,
                ]);
                return CliError::policy(format!(
                    "invalid {what}: \"{}\" is a short form, which names no edition; a policy \
                     file holds pinned tp1: strings, so write the one {command} prints",
                    text_policy::escape(pinned)
                ));
            }
            let mut error = policy_string_error(&what, pinned, &error);
            if !pinned.starts_with(b"tp") {
                error.message.push_str(
                    "; a policy file holds a pinned tp1: string, which --print-policy-string \
                     prints for a preset or a short form",
                );
            }
            error
        })
    };
    let policy = parse(number, pinned)?;
    let mut paths = Vec::with_capacity(lines.len());
    for (line, pattern, pinned) in lines {
        let checked = match pinned {
            None => None,
            Some(pinned) => Some(parse(line, pinned)?),
        };
        // One edition per batch: reports name characters by the edition's data.
        if let Some(other) = &checked
            && other.edition() != policy.edition()
        {
            return Err(CliError::policy(format!(
                "policy file {file}, line {line}: a policy of another edition than line \
                 {number}'s; every policy in a file names the same edition"
            )));
        }
        paths.push(PathPolicy {
            pattern: pattern.to_vec(),
            label: format!("{} line {line}", path.to_string_lossy()),
            checked: checked.map(|policy| PathCheck {
                json_cache: Box::new(render::PolicyJsonCache::new(&policy)),
                policy: Box::new(policy),
            }),
        });
    }
    Ok((policy, paths))
}

/// The default report cap: [`REPORT_BYTES_PER_INPUT_BYTE`] per byte of the input cap, never
/// less than [`REPORT_BYTES_FLOOR`].
const fn default_report_bytes(input_bytes: u64) -> u64 {
    let scaled = input_bytes.saturating_mul(REPORT_BYTES_PER_INPUT_BYTE);
    if scaled > REPORT_BYTES_FLOOR {
        scaled
    } else {
        REPORT_BYTES_FLOOR
    }
}

/// Why `operation`, which works without storage the engine counts, does not take
/// `--storage-bytes`.
fn no_storage(operation: &str, bounded_by: &str) -> String {
    format!(
        "{operation} does not take --storage-bytes: it uses none of the engine's working storage, \
         and {bounded_by} what it holds"
    )
}

/// `OPTION requires a policy: ...`, for an option that only a policy check takes.
fn requires_policy(option: &str) -> String {
    format!(
        "{option} requires a policy: --policy PRESET|FILE, --policy-string STRING, or rules from \
         --reject, --repair, --allow or --limit (text-inspect help policy)"
    )
}

#[allow(clippy::too_many_lines)]
fn parse(args: Vec<OsString>) -> Result<Args, CliError> {
    let args = split_option_values(args.into_iter(), takes_value);
    let mut options = Args {
        operation: Operation::Help(Topic::Reference),
        inputs: Inputs::default(),
        caps: Options::for_max_input(DEFAULT_INPUT_BYTES),
        explicit_input_bytes: None,
        explicit_storage_bytes: None,
        explicit_output_bytes: None,
        report_bytes: 0,
        findings_cap: DEFAULT_FINDINGS,
        format: Format::Text,
        detail: false,
        full_source: false,
        quiet: false,
        final_newline: None,
        encoding: InputEncoding::Utf8,
        writing: Writing::None,
        require_unchanged: false,
        stdin_name: None,
        policy_args: Vec::new(),
        transform_labels: Vec::new(),
        github_level: None,
        skip_binary: false,
        changed_lines: None,
        raw_unicode: false,
        color: false,
        crlf: false,
        jobs: 1,
    };
    if let Some(page) = requested_page(&args)? {
        options.operation = page;
        return Ok(options);
    }
    let mut selectors = PolicySelectors::default();
    let mut print_policy_string = false;
    let mut range: Option<ByteSpan> = None;
    let mut encoding: Option<InputEncoding> = None;
    let mut input_bytes: Option<u64> = None;
    let mut output_bytes: Option<u64> = None;
    let mut storage_bytes: Option<u64> = None;
    let mut report_bytes: Option<u64> = None;
    let mut findings: Option<u64> = None;
    let mut jobs: Option<u64> = None;
    let mut format: Option<Format> = None;
    let mut github_level: Option<&'static str> = None;
    let mut color: Option<&'static str> = None;
    let mut line_endings: Option<&'static str> = None;
    let mut write = false;
    let mut output: Option<OsString> = None;
    let (mut overwrite, mut in_place, mut null) = (false, false, false);
    let mut files_from: Option<OsString> = None;
    // The first policy option given, which an operation that takes no policy names.
    let mut policy_option: Option<&str> = None;
    let mut positional = false;
    let mut transforms: Vec<transform::Operation> = Vec::new();
    let mut words = Vec::new();
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        if positional || arg == "-" || !arg.as_encoded_bytes().starts_with(b"-") {
            words.push((arg, positional));
            continue;
        }
        if arg == "--" {
            positional = true;
            continue;
        }
        if let Some(mode) = arg
            .to_str()
            .and_then(|text| text.strip_prefix("--final-newline="))
        {
            if options.final_newline.is_some() {
                return Err("--final-newline is given twice; give it once".into());
            }
            options.final_newline = Some(final_newline::Mode::parse(mode).ok_or_else(|| {
                invalid_value(
                    "--final-newline",
                    OsStr::new(mode),
                    "expected one, optional or none",
                )
            })?);
            continue;
        }
        let name = arg.to_str().map(long_name);
        let Some(&(option, needs_value)) =
            OPTIONS.iter().find(|&&(option, _)| name == Some(option))
        else {
            if let Some((name, _)) = arg.to_str().and_then(|s| s.split_once('='))
                && OPTIONS
                    .iter()
                    .any(|&(option, value)| !value && option == name)
            {
                return Err(format!("{name} takes no value").into());
            }
            return Err(unknown_option(&arg).into());
        };
        let value = if needs_value {
            args.next().ok_or_else(|| missing_value(option))?
        } else {
            OsString::new()
        };
        if POLICY_OPTIONS.contains(&option) {
            policy_option.get_or_insert(option);
        }
        if POLICY_OPTIONS.contains(&option) || option == "--edition" {
            options.policy_args.push(OsString::from(option));
            if needs_value {
                options.policy_args.push(value.clone());
            }
        }
        if CLEAN_OPTIONS.contains(&option) {
            let text = value
                .to_str()
                .ok_or_else(|| invalid_value(option, &value, "not UTF-8"))?;
            transforms.push(
                change_list::operation(option, text)
                    .map_err(|why| invalid_value(option, &value, why))?,
            );
            options.transform_labels.push(if needs_value {
                format!("{option} {text}")
            } else {
                option.to_owned()
            });
            continue;
        }
        let once = |given: bool| {
            if given {
                Err(format!("{option} is given twice; give it once"))
            } else {
                Ok(())
            }
        };
        match option {
            "--format" => {
                once(format.is_some())?;
                format = Some(value.to_str().and_then(Format::parse).ok_or_else(|| {
                    invalid_value(
                        option,
                        &value,
                        "expected text, json, jsonl, github or sarif",
                    )
                })?);
            }
            "--github-level" => {
                once(github_level.is_some())?;
                github_level = Some(match value.to_str() {
                    Some("warning") => "warning",
                    Some("error") => "error",
                    _ => {
                        return Err(
                            invalid_value(option, &value, "expected warning or error").into()
                        );
                    }
                });
            }
            "--color" => {
                once(color.is_some())?;
                color = Some(match value.to_str() {
                    Some("auto") => "auto",
                    Some("always") => "always",
                    Some("never") => "never",
                    _ => {
                        return Err(invalid_value(
                            option,
                            &value,
                            "expected auto, always or never",
                        )
                        .into());
                    }
                });
            }
            "--line-endings" => {
                once(line_endings.is_some())?;
                line_endings = Some(match value.to_str() {
                    Some("lf") => "lf",
                    Some("crlf") => "crlf",
                    _ => return Err(invalid_value(option, &value, "expected lf or crlf").into()),
                });
            }
            "--detail" => options.detail = true,
            "--full-source" => options.full_source = true,
            "--quiet" => options.quiet = true,
            "--write" => write = true,
            "--output" => {
                once(output.is_some())?;
                if value == "-" {
                    return Err(
                        "-o - would write a file named \"-\"; to put the accepted text on \
                         standard output, use --write, and for a file of that name, write \
                         -o ./-"
                            .into(),
                    );
                }
                output = Some(value);
            }
            "--overwrite" => overwrite = true,
            "--in-place" => in_place = true,
            "--require-unchanged" => options.require_unchanged = true,
            "--print-policy-string" => print_policy_string = true,
            "--final-newline" => {
                once(options.final_newline.is_some())?;
                // A mode after a space reads as a file; it was meant as the mode.
                if let Some(mode) = args.peek().and_then(|next| next.to_str())
                    && final_newline::Mode::parse(mode).is_some()
                    && !Path::new(mode).exists()
                {
                    return Err(format!(
                        "--final-newline takes its mode after =, as --final-newline={mode}; \
                         alone it means --final-newline=optional"
                    )
                    .into());
                }
                options.final_newline = Some(final_newline::Mode::Optional);
            }
            "--files-from" => {
                once(files_from.is_some())?;
                files_from = Some(value);
            }
            "--changed-lines" => {
                once(options.changed_lines.is_some())?;
                options.changed_lines = Some(value);
            }
            "--null" => null = true,
            "--skip-binary" => options.skip_binary = true,
            "--raw-unicode" => options.raw_unicode = true,
            "--stdin-filename" => {
                once(options.stdin_name.is_some())?;
                if value.is_empty() {
                    return Err(
                        "--stdin-filename names standard input in reports, but its name \
                         is empty"
                            .into(),
                    );
                }
                options.stdin_name = Some(value);
            }
            "--range" => {
                once(range.is_some())?;
                range = Some(parse_range(&value)?);
            }
            "--encoding" => {
                once(encoding.is_some())?;
                let parsed = value.to_str().and_then(InputEncoding::parse);
                encoding = Some(parsed.ok_or_else(|| {
                    invalid_value(option, &value, "expected utf8, utf16le or utf16be, also written utf-8, utf-16le and utf-16be, in lower case")
                })?);
            }
            "--policy" | "--policy-string" => {
                if let Some(given) = selectors.base.as_ref() {
                    let first = match given {
                        Base::String(_) => "--policy-string",
                        _ => "--policy",
                    };
                    return Err(format!(
                        "{first} and {option} both give a base policy; give one, and change it \
                         with --allow, --reject, --repair, --permit, --limit or --bom"
                    )
                    .into());
                }
                selectors.base = Some(if option == "--policy-string" {
                    Base::String(value)
                } else if let Some(preset) = value.to_str().and_then(PresetId::resolve) {
                    Base::Preset(preset)
                } else {
                    if let Some(why) = value
                        .to_str()
                        .filter(|_| !Path::new(&value).exists())
                        .and_then(not_a_policy_file)
                    {
                        return Err(invalid_value(option, &value, why).into());
                    }
                    Base::File(value)
                });
            }
            "--edition" => {
                once(selectors.edition.is_some())?;
                selectors.edition = Some(value);
            }
            "--allow" => match parse_allow(&value)? {
                AllowItem::Pack(pack) => match &mut selectors.packs {
                    Some(set) => set.insert(pack),
                    None => selectors.packs = Some(PackSet::single(pack)),
                },
                AllowItem::Span(span) => selectors.scalars.push(span),
            },
            "--limit" => {
                let (unit, bounds) = parse_limit(&value)?;
                if selectors.limits.iter().any(|&(used, _)| used == unit) {
                    return Err(format!(
                        "repeated {} limit; give both bounds in one --limit {}=MIN..MAX",
                        unit.id(),
                        unit.id()
                    )
                    .into());
                }
                selectors.limits.push((unit, bounds));
            }
            "--bom" => {
                once(selectors.bom.is_some())?;
                selectors.bom = Some(match value.to_str() {
                    Some("text") => BomMode::Text,
                    Some("strip") => BomMode::StripEncodedSignature,
                    _ => {
                        return Err(invalid_value(option, &value, "expected text or strip").into());
                    }
                });
            }
            "--refuse-hidden-deletions" => {
                selectors.refuse_hidden_deletions = true;
            }
            "--reject" | "--repair" | "--permit" => {
                let rule = parse_rule(option, &value)?;
                let action = match option {
                    "--reject" => Action::Reject,
                    "--repair" => Action::Repair,
                    _ => Action::Permit,
                };
                match selectors.actions.iter().find(|&&(used, _)| used == rule) {
                    Some(&(_, used)) if used == action => {}
                    Some(&(_, used)) => {
                        return Err(format!(
                            "--{} {} and {option} {} contradict each other; give one",
                            used.as_str(),
                            rule.family(),
                            rule.family(),
                        )
                        .into());
                    }
                    None => selectors.actions.push((rule, action)),
                }
            }
            "--input-bytes" => {
                once(input_bytes.is_some())?;
                input_bytes = Some(parse_count(option, &value)?);
            }
            "--output-bytes" => {
                once(output_bytes.is_some())?;
                output_bytes = Some(parse_count(option, &value)?);
            }
            "--storage-bytes" => {
                once(storage_bytes.is_some())?;
                storage_bytes = Some(parse_count(option, &value)?);
            }
            "--report-bytes" => {
                once(report_bytes.is_some())?;
                report_bytes = Some(parse_count(option, &value)?);
            }
            "--jobs" => {
                once(jobs.is_some())?;
                let count = parse_count(option, &value)?;
                if count == 0 {
                    return Err(invalid_value(
                        option,
                        &value,
                        "expected a positive integer, 1 or more",
                    )
                    .into());
                }
                jobs = Some(count);
            }
            _ => {
                once(findings.is_some())?;
                findings = Some(parse_count(option, &value)?);
            }
        }
    }
    options.format = format.unwrap_or(Format::Text);
    options.explicit_input_bytes = input_bytes;
    options.explicit_storage_bytes = storage_bytes;
    options.explicit_output_bytes = output_bytes;
    let input_bytes = input_bytes.unwrap_or(DEFAULT_INPUT_BYTES);
    if let Some(count) = findings {
        options.findings_cap = usize::try_from(count).unwrap_or(usize::MAX);
    }
    if let Some(count) = jobs {
        options.jobs = usize::try_from(count).unwrap_or(usize::MAX).max(1);
    }
    if let Some(level) = github_level {
        if options.format != Format::Github {
            return Err("--github-level sets the annotation command of --format github".into());
        }
        options.github_level = Some(level);
    }
    options.writing = match (write, output, in_place) {
        (false, None, false) => Writing::None,
        (true, None, false) => Writing::Stdout,
        (false, Some(path), false) => Writing::File { path, overwrite },
        (false, None, true) => Writing::InPlace,
        _ => return Err("give one of --write, -o PATH and --in-place".into()),
    };
    if overwrite && !matches!(options.writing, Writing::File { .. }) {
        return Err("--overwrite applies only to -o PATH".into());
    }
    let writes = options.writing != Writing::None;
    let caps = Options::for_max_input(input_bytes);
    // The output cap bounds text the run writes; a check that writes nothing is not bounded by
    // a copy it never asked for.
    // A cleaning makes its text before it writes any, so a preview is bounded by it too.
    let cleaning = words.first().is_some_and(|(word, _)| word == "clean");
    let caps = match output_bytes {
        Some(_) if !writes && !cleaning => {
            return Err(
                "--output-bytes bounds the accepted text that --write, -o or --in-place writes, \
                 and the text a cleaning makes; give one of them, or --report-bytes to bound the \
                 report"
                    .into(),
            );
        }
        Some(bytes) => caps.with_output_bytes(bytes),
        None => caps,
    };
    options.caps = match storage_bytes {
        Some(bytes) => caps.with_storage_bytes(bytes),
        None => caps,
    };
    let explicit_report_bytes = report_bytes;
    options.report_bytes =
        usize::try_from(report_bytes.unwrap_or_else(|| default_report_bytes(input_bytes)))
            .unwrap_or(usize::MAX);
    // Colour only when asked, or by default when standard output is a terminal and NO_COLOR is
    // unset or empty. It is resolved here, the same for every format, so a report cap stops a
    // coloured report where it stops the others.
    options.color = match color {
        Some("always") => true,
        Some("never") => false,
        _ => {
            io::IsTerminal::is_terminal(&io::stdout())
                && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
        }
    };
    if line_endings.is_some() && !writes {
        return Err(
            "--line-endings sets the line endings of the text --write, -o or --in-place writes"
                .into(),
        );
    }
    options.crlf = line_endings == Some("crlf");
    if options.raw_unicode && options.format != Format::Text {
        return Err(
            "--raw-unicode changes how the text format shows the input; JSON escapes \
                    every character it must, and GitHub annotations show these raw already"
                .into(),
        );
    }
    if options.quiet && options.format != Format::Text {
        return Err("--quiet reports nothing, so it cannot be combined with --format".into());
    }
    if options.writing == Writing::Stdout {
        let report = [
            (options.format.json(), "--format json"),
            (options.format == Format::Github, "--format github"),
            (options.format == Format::Sarif, "--format sarif"),
            (options.detail, "--detail"),
            (options.full_source, "--full-source"),
        ];
        if let Some((_, given)) = report.into_iter().find(|&(given, _)| given) {
            return Err(format!(
                "--write cannot be combined with {given}: --write puts only the accepted bytes on \
                 standard output; to keep a report, write the text with -o PATH instead"
            )
            .into());
        }
    }
    if null && files_from.is_none() {
        return Err("--null applies only to --files-from".into());
    }
    if print_policy_string {
        if let Some((word, _)) = words.first() {
            // A preset after the flag reads as the usage line does; name the form that works.
            let example = word
                .to_str()
                .filter(|word| looks_like_id(word))
                .unwrap_or("prose");
            return Err(format!(
                "--print-policy-string takes no input path or operation; give the policy with \
                 --policy or --policy-string, as text-inspect --print-policy-string --policy {}",
                change_list::shell_line(&[example.as_bytes()])
            )
            .into());
        }
        let unrelated = [
            (options.format != Format::Text, "--format"),
            (options.detail, "--detail"),
            (writes, "--write, -o or --in-place"),
            (range.is_some(), "--range"),
            (encoding.is_some(), "--encoding"),
            (files_from.is_some(), "--files-from"),
            (jobs.is_some(), "--jobs"),
        ];
        if let Some((_, given)) = unrelated.into_iter().find(|&(given, _)| given) {
            return Err(format!("--print-policy-string cannot be combined with {given}").into());
        }
        if !selectors.any() {
            return Err(requires_policy("--print-policy-string").into());
        }
        let selected = selectors.build()?;
        if !selected.paths.is_empty() {
            return Err(
                "--print-policy-string prints one policy, and this policy file has path lines"
                    .into(),
            );
        }
        let policy_string = selected.policy.as_str().to_owned();
        options.operation = Operation::PrintPolicyString(policy_string);
        return Ok(options);
    }

    // The operation the first word names, and the words after it.
    let (operation, paths) = match words.split_first() {
        Some(((word, false), rest)) if word.to_str().is_some_and(|w| OPERATIONS.contains(&w)) => {
            (word.to_str().unwrap_or_default(), rest)
        }
        _ => ("", words.as_slice()),
    };
    let mut paths: Vec<OsString> = paths.iter().map(|(path, _)| path.clone()).collect();
    let takes_policy = matches!(operation, "" | "explain" | "clean");
    if operation != "clean" && !transforms.is_empty() {
        return Err(
            "--remove, --replace, --collapse-spaces, --fold-width, --nfkc and --ascii-punctuation \
             transform text for clean: text-inspect clean --policy PRESET ... FILE"
                .into(),
        );
    }
    if !takes_policy && let Some(given) = policy_option {
        return Err(format!(
            "{operation} does not take a policy, but {given} was given; to check the input \
             against the policy, leave out \"{operation}\" (text-inspect help policy)"
        )
        .into());
    }
    if range.is_some() && !matches!(operation, "anatomy" | "explain") {
        return Err("--range is only supported with anatomy or explain".into());
    }
    let has_policy = policy_option.is_some();
    let policy_stdin = matches!(&selectors.base, Some(Base::File(path)) if path == "-");
    let batch = matches!(operation, "" | "inspect" | "measure" | "target" | "clean");
    if !batch && (files_from.is_some() || options.stdin_name.is_some() || jobs.is_some()) {
        let given = if files_from.is_some() {
            "--files-from"
        } else if options.stdin_name.is_some() {
            "--stdin-filename"
        } else {
            "--jobs"
        };
        return Err(format!(
            "{given} applies to inspect, measure, target and policy checks, which take many \
             inputs; {operation} takes its own"
        )
        .into());
    }
    if options.changed_lines.is_some() {
        let refused = if !operation.is_empty() {
            Some(format!(
                "applies to a policy check, not {operation}: text-inspect --policy source \
                 --changed-lines DIFF"
            ))
        } else if !has_policy {
            Some(
                "needs a policy, since it reports what a policy refuses on the lines the diff \
                 adds: text-inspect --policy source --changed-lines DIFF"
                    .to_owned(),
            )
        } else if !paths.is_empty() || files_from.is_some() {
            Some(
                "takes its inputs from the diff, so it takes no FILE and no --files-from"
                    .to_owned(),
            )
        } else if writes {
            Some("checks files where they are and writes nothing".to_owned())
        } else if options.require_unchanged {
            Some(
                "reports what the policy refuses on the added lines; --require-unchanged would fail \
                 on repairs anywhere in the file"
                    .to_owned(),
            )
        } else {
            None
        };
        if let Some(why) = refused {
            return Err(format!("--changed-lines {why}").into());
        }
    }
    if options.skip_binary {
        let refused = if !batch {
            Some(format!("{operation} takes its own input"))
        } else if options.writing != Writing::None {
            Some("--write, -o and --in-place write the inputs they are given, so give text files only".to_owned())
        } else if encoding.is_some_and(|encoding| encoding != InputEncoding::Utf8) {
            Some("UTF-16 text holds NUL bytes".to_owned())
        } else {
            None
        };
        if let Some(why) = refused {
            return Err(format!(
                "--skip-binary skips binary inputs of a batch (NUL in the first 8,000 bytes), but {why}"
            )
            .into());
        }
    }
    if encoding.is_some() && matches!(operation, "compare" | "target") {
        return Err(format!(
            "--encoding does not apply to {operation}, which reads bytes as they are"
        )
        .into());
    }
    options.encoding = encoding.unwrap_or(InputEncoding::Utf8);
    if writes && !(matches!(operation, "" | "clean") && has_policy) {
        return Err(if operation.is_empty() {
            requires_policy("--write, -o and --in-place each")
        } else {
            format!("{operation} does not write text; --write, -o and --in-place write the result of a policy check")
        }
        .into());
    }
    if options.require_unchanged && !(matches!(operation, "" | "clean") && has_policy) {
        return Err(requires_policy("--require-unchanged").into());
    }
    if options.final_newline.is_some() && !matches!(operation, "" | "inspect") {
        return Err(format!(
            "--final-newline applies to inspect and policy checks, not {operation}"
        )
        .into());
    }
    if options.format == Format::Sarif && matches!(operation, "anatomy" | "explain" | "compare") {
        return Err(format!(
            "{operation} writes no SARIF results; --format sarif applies to inspect, measure, \
             target, policy checks and clean"
        )
        .into());
    }
    if options.format == Format::Github && matches!(operation, "anatomy" | "explain") {
        return Err(format!(
            "{operation} shows one input in detail and writes no annotations; use --format text, \
             json or jsonl"
        )
        .into());
    }
    if options.full_source && operation == "facts" {
        return Err("facts takes its options after it: text-inspect facts --help".into());
    }
    // Standard input can be read once, which is checked before the policy file is read.
    let implicit_stdin = paths.len() <= usize::from(operation == "target")
        && files_from.is_none()
        && options.changed_lines.is_none();
    let stdin_uses = paths.iter().filter(|path| *path == "-").count()
        + usize::from(implicit_stdin && operation != "compare")
        + usize::from(files_from.as_ref().is_some_and(|path| path == "-"))
        + usize::from(
            options
                .changed_lines
                .as_ref()
                .is_some_and(|path| path == "-"),
        )
        + usize::from(policy_stdin);
    if stdin_uses > 1 && operation != "compare" {
        return Err(
            "standard input can be read once: as one input, as the --files-from list, as the \
             --changed-lines diff or as the policy file"
                .into(),
        );
    }
    let selected_edition = || select_edition(selectors.edition.as_deref());
    let one_path = |name: &str, paths: &[OsString]| match paths {
        [] => Ok(OsString::from("-")),
        [path] => Ok(path.clone()),
        more => Err(CliError::usage(format!(
            "{name} reads one input, but got {}; inspect, measure, target and policy checks take \
             several",
            more.len()
        ))),
    };
    options.operation = match operation {
        "anatomy" => {
            if storage_bytes.is_some() {
                return Err(no_storage("anatomy", "--input-bytes and --findings bound").into());
            }
            Operation::Anatomy {
                path: one_path("anatomy", &paths)?,
                edition: selected_edition()?,
                range,
            }
        }
        "explain" => {
            if !has_policy {
                return Err(requires_policy("explain").into());
            }
            let path = one_path("explain", &paths)?;
            let Selected {
                policy,
                label,
                paths: lines,
            } = selectors.build()?;
            // The policy the batch check would give this path, so its report's command explains
            // the same refusal.
            let name = match &options.stdin_name {
                Some(name) if path == "-" => name.as_os_str(),
                _ => path.as_os_str(),
            };
            let (policy, label) = match path_policy(&lines, name) {
                None => (policy, label),
                Some(line) => match &line.checked {
                    Some(checked) => (checked.policy.clone(), line.label.clone()),
                    None => {
                        return Err(CliError::usage(format!(
                            "{} leaves {} out (skip)",
                            line.label,
                            quote(name)
                        )));
                    }
                },
            };
            Operation::Explain {
                policy,
                label,
                path,
                range,
            }
        }
        "compare" => {
            let [before, after] = paths.as_slice() else {
                return Err(format!(
                    "compare requires two paths, BEFORE and AFTER, but got {}",
                    paths.len()
                )
                .into());
            };
            if selectors.edition.is_some() {
                return Err("compare compares bytes and takes no --edition".into());
            }
            if storage_bytes.is_some() {
                return Err(no_storage("compare", "--input-bytes bounds").into());
            }
            if *before == "-" && *after == "-" {
                return Err("only one comparison input can be stdin".into());
            }
            Operation::Compare(before.clone(), after.clone())
        }
        "facts" => {
            return Err("facts takes its options after it: text-inspect facts --help".into());
        }
        "filter" => {
            return Err("filter takes its options after it: text-inspect help filter".into());
        }
        "target" => {
            let target = match paths.first().and_then(|id| id.to_str()) {
                Some("terminal-output") => terminal::Direction::Output,
                Some("terminal-paste") => terminal::Direction::Paste,
                Some(_) => {
                    return Err(format!(
                        "unknown target {} (targets: terminal-output, terminal-paste)",
                        quote(paths.first().map_or(OsStr::new(""), OsString::as_os_str))
                    )
                    .into());
                }
                None => {
                    return Err(
                        "target requires terminal-output or terminal-paste and a FILE \
                                (- for standard input)"
                            .into(),
                    );
                }
            };
            paths.remove(0);
            if storage_bytes.is_some() {
                return Err(no_storage(
                    &format!("target {}", target.id()),
                    "--input-bytes and --findings bound",
                )
                .into());
            }
            Operation::Batch(Check::Target(target, selected_edition()?))
        }
        "clean" => {
            if !has_policy {
                return Err(requires_policy("clean").into());
            }
            let Selected {
                policy,
                label,
                paths,
            } = selectors.build()?;
            let json_cache = Box::new(render::PolicyJsonCache::new(&policy));
            let recipe = Recipe::new(policy.edition(), std::mem::take(&mut transforms))
                .map_err(|error| CliError::usage(format!("clean: {error}")))?;
            Operation::Batch(Check::Policy {
                policy,
                label,
                recipe: Some(Box::new(recipe)),
                json_cache,
                paths,
            })
        }
        "measure" => {
            if storage_bytes.is_some() {
                return Err(no_storage("measure", "a fixed set of counters bounds").into());
            }
            Operation::Batch(Check::Measure(selected_edition()?))
        }
        "inspect" => Operation::Batch(Check::Inspect(selected_edition()?)),
        _ if has_policy => {
            let Selected {
                policy,
                label,
                paths,
            } = selectors.build()?;
            let json_cache = Box::new(render::PolicyJsonCache::new(&policy));
            Operation::Batch(Check::Policy {
                policy,
                label,
                recipe: None,
                json_cache,
                paths,
            })
        }
        _ => {
            // A first word that names no file and looks like a word, not a path, was meant as
            // an operation.
            if let Some((first, false)) = words.first()
                && let Err(missing) = Path::new(first).metadata()
                && first
                    .to_str()
                    .is_some_and(|word| !word.contains(['.', '/', '\\']) && word != "-")
            {
                let word = first.to_str().unwrap_or_default();
                // A preset where the operation goes: the policy needs its option.
                if PresetId::resolve(word).is_some() {
                    return Err(format!(
                        "{} is a preset, not an operation; give it with --policy: text-inspect \
                         --policy {word} FILE...",
                        quote(first)
                    )
                    .into());
                }
                let suggestion = did_you_mean(word, OPERATIONS.iter().copied());
                return Err(format!(
                    "cannot read {} ({}), and it is not an operation either{suggestion} \
                     (operations: {})",
                    quote(first),
                    io_words(&missing),
                    OPERATIONS.join(", ")
                )
                .into());
            }
            Operation::Batch(Check::Inspect(selected_edition()?))
        }
    };
    if let Operation::Batch(_) = options.operation {
        if explicit_report_bytes.is_none()
            && options.explicit_input_bytes.is_none()
            && options.is_streaming_op()
        {
            options.report_bytes =
                usize::try_from(DEFAULT_STREAM_REPORT_BYTES).unwrap_or(usize::MAX);
        }
        if paths.is_empty() && files_from.is_none() && options.changed_lines.is_none() {
            paths.push(OsString::from("-"));
        }
        options.inputs = Inputs {
            paths,
            list: files_from.map(|path| (path, null)),
        };
        if options.stdin_name.is_some() && !options.inputs.paths.iter().any(|path| path == "-") {
            return Err("--stdin-filename names standard input, which is not an input here".into());
        }
        let single = !options.inputs.is_batch();
        let input = options
            .inputs
            .paths
            .first()
            .map_or(OsStr::new("-"), OsString::as_os_str);
        match &options.writing {
            Writing::None => {}
            // Each input is replaced on its own, so --in-place takes several.
            Writing::InPlace if options.inputs.paths.iter().any(|path| path == "-") => {
                return Err(
                    "--in-place replaces a file, so it needs a FILE, not standard input".into(),
                );
            }
            Writing::InPlace => {}
            _ if !single => {
                return Err(
                    "--write and -o write the result for one input; --in-place replaces each of \
                     several"
                        .into(),
                );
            }
            Writing::File { path, overwrite } => {
                write::check_destination(
                    "-o",
                    path,
                    *overwrite,
                    input,
                    "is the input file; to replace the input, use --in-place",
                )?;
            }
            Writing::Stdout => {}
        }
    }
    Ok(options)
}

/// Git's binary-buffer probe size: a NUL byte in the first 8,000 bytes marks a file as binary.
const BINARY_PROBE_BYTES: usize = 8_000;
/// First read target: large enough for git's 8,000-byte binary probe and most repository files.
const FIRST_READ_BYTES: usize = 65_536;
/// Upper bound on pre-allocation from `stat.len()`, avoiding huge allocations on sparse files.
const MAX_SIZE_HINT_BYTES: usize = 16 * 1024 * 1024;

#[cfg(any(target_os = "linux", target_os = "android"))]
const OPEN_NONBLOCK_FLAG: Option<i32> = Some(0x800);

#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
))]
const OPEN_NONBLOCK_FLAG: Option<i32> = Some(0x4);

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
)))]
const OPEN_NONBLOCK_FLAG: Option<i32> = None;

fn read_bounded(reader: impl Read, limit: usize, size_hint: Option<usize>) -> io::Result<Vec<u8>> {
    let cap = limit.saturating_add(1);
    let cap_u64 = u64::try_from(cap).unwrap_or(u64::MAX);
    let prealloc = size_hint.map_or(0, |h| h.min(cap).min(MAX_SIZE_HINT_BYTES));
    let mut bytes = Vec::with_capacity(prealloc);
    reader.take(cap_u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn read_input(path: &OsStr, limit: usize) -> io::Result<Vec<u8>> {
    if path == "-" {
        // With no file named, a run waiting on the terminal looks frozen.
        if io::IsTerminal::is_terminal(&io::stdin()) {
            warn(
                "text-inspect: reading the text from the terminal: type or paste it, then press \
                 Ctrl+D at the start of a line; to check a file, give its name",
            );
        }
        read_bounded(io::stdin().lock(), limit, None)
    } else {
        let file = File::open(Path::new(path))?;
        let size_hint = file
            .metadata()
            .ok()
            .filter(std::fs::Metadata::is_file)
            .and_then(|meta| usize::try_from(meta.len()).ok())
            .filter(|&len| len > 0);
        read_bounded(file, limit, size_hint)
    }
}

enum Probed {
    /// Text, and the UTF-16 encoding it reads as when it holds NUL bytes as UTF-16 does.
    Text(Vec<u8>, Option<InputEncoding>),
    Binary {
        at: usize,
        probe: Vec<u8>,
    },
}

/// Find the first NUL byte in `bytes` using endian-safe SWAR `u64` probing.
fn find_nul_byte(bytes: &[u8]) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let mut offset = 0usize;
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        if let Ok(arr) = <[u8; 8]>::try_from(chunk) {
            let w = u64::from_le_bytes(arr);
            let m = w.wrapping_sub(LO) & !w & HI;
            if m != 0 {
                return Some(offset + (m.trailing_zeros() as usize / 8));
            }
        }
        offset += 8;
    }
    chunks
        .remainder()
        .iter()
        .position(|&b| b == 0)
        .map(|i| offset + i)
}

/// Read the first chunk (at least `BINARY_PROBE_BYTES`, up to `FIRST_READ_BYTES`) in one buffer;
/// if a NUL byte appears in the first `BINARY_PROBE_BYTES` bytes, return immediately without
/// reading the rest. Otherwise continue reading up to `limit + 1` bytes total.
fn probe_and_read(
    mut reader: impl Read,
    limit: usize,
    size_hint: Option<usize>,
    detect_utf16: bool,
) -> io::Result<Probed> {
    let cap = limit.saturating_add(1);
    let first_cap = cap.clamp(BINARY_PROBE_BYTES, FIRST_READ_BYTES);
    let mut filled = 0usize;
    let mut checked = 0usize;
    let mut hit_eof = false;
    let mut utf16 = None;
    let mut bytes = Vec::new();
    let target_init = size_hint.map_or(first_cap, |h| h.saturating_add(1).clamp(1, first_cap));
    bytes.resize(target_init, 0);

    while filled < first_cap {
        if filled == bytes.len() {
            let grow = (first_cap - filled).min(FIRST_READ_BYTES);
            bytes.resize(filled + grow, 0);
        }
        let Some(dst) = bytes.get_mut(filled..) else {
            break;
        };
        match reader.read(dst) {
            Ok(0) => {
                hit_eof = true;
                break;
            }
            Ok(n) => {
                filled += n;
                let probe_end = filled.min(BINARY_PROBE_BYTES);
                if checked < probe_end && utf16.is_none() {
                    if let Some(rel) = bytes.get(checked..probe_end).and_then(find_nul_byte) {
                        let at = checked + rel;
                        let probe = bytes.get(..probe_end).unwrap_or_default();
                        utf16 = render::utf16_text(probe).filter(|_| detect_utf16);
                        if utf16.is_none() {
                            bytes.truncate(probe_end);
                            return Ok(Probed::Binary { at, probe: bytes });
                        }
                    }
                    checked = probe_end;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    bytes.truncate(filled);

    if bytes.len() > cap {
        bytes.truncate(cap);
    } else if !hit_eof && bytes.len() < cap {
        if let Some(h) = size_hint {
            let want = h.min(cap).min(MAX_SIZE_HINT_BYTES);
            if want > bytes.len() {
                bytes.reserve(want - bytes.len());
            }
        }
        let remaining = u64::try_from(cap - bytes.len()).unwrap_or(u64::MAX);
        reader.take(remaining).read_to_end(&mut bytes)?;
    }
    Ok(Probed::Text(bytes, utf16))
}

fn open_for_read(path: &OsStr, nonblock: bool) -> io::Result<File> {
    #[cfg(unix)]
    if nonblock && let Some(flags) = OPEN_NONBLOCK_FLAG {
        use std::os::unix::fs::OpenOptionsExt;
        return std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(Path::new(path));
    }
    let _ = nonblock;
    File::open(Path::new(path))
}

/// What a report concludes. Each conclusion has its own JSON outcome and human verdict.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    /// The policy accepts the input, the inputs are equal, a terminal check found nothing, or
    /// measure or anatomy read valid input.
    Pass,
    /// `inspect` completed and found nothing that warns.
    Clear,
    /// With `--changed-lines`, the policy refuses the input only on lines the diff did not add.
    ChangedLinesPass,
    /// The policy accepts the input only with repairs, and `--require-unchanged` forbids them.
    Changed,
    /// The policy refuses the input, including malformed input it refuses at ingress.
    Refuse,
    /// `compare` found a differing byte.
    Different,
    /// `inspect` found something that warns, or a terminal check found bytes that can act on
    /// a terminal or its reader.
    Attention,
    /// `inspect`, `measure`, `anatomy` or a terminal check read malformed input.
    Invalid,
    /// The operation gave no result: its input was over the input cap, or it or its report
    /// needed more of a resource than its cap, or it failed.
    Stopped(Stop),
}

impl Status {
    const fn exit(self) -> u8 {
        match self {
            Self::Pass | Self::Clear | Self::ChangedLinesPass => 0,
            Self::Refuse | Self::Changed | Self::Different | Self::Attention | Self::Invalid => 1,
            Self::Stopped(_) => 3,
        }
    }

    const fn outcome_id(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Clear => "clear",
            Self::ChangedLinesPass => "pass-on-changed-lines",
            Self::Changed => "changed",
            Self::Refuse => "refuse",
            Self::Different => "different",
            Self::Attention => "attention",
            Self::Invalid => "invalid",
            Self::Stopped(stop) => stop.outcome_id(),
        }
    }
}

/// The outcome of a report with `status`: `attention` when a file check found something in a
/// file whose check otherwise passed.
const fn outcome_id(status: Status, file_finding: bool) -> &'static str {
    match status.exit() {
        0 if file_finding => "attention",
        _ => status.outcome_id(),
    }
}

/// `Err` when an input of `len` bytes is longer than the input cap. Operations the CLI runs
/// itself check this before they examine the input; library operations check it themselves.
fn admit(len: usize, caps: Options) -> Result<(), OperationError> {
    match u64::try_from(len) {
        Ok(len) if len <= caps.input_bytes() => Ok(()),
        _ => Err(OperationError::InputTooLarge {
            limit: caps.input_bytes(),
            size: None,
        }),
    }
}

/// The length of the file at `path`, which the CLI never reads past the input cap: from its
/// metadata for a regular file, and unknown for standard input, a pipe or a device.
fn file_size(path: &OsStr) -> Option<u64> {
    if path == "-" {
        return None;
    }
    std::fs::metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)
        .map(|metadata| metadata.len())
}

/// `error` with an input's real length: the library measured only what the CLI read, at most
/// one byte past the cap.
fn with_size(error: OperationError, size: Option<u64>) -> OperationError {
    match error {
        // A size within the cap is not the input's: a file in /proc says 0 and is longer, so
        // the report leaves the size out rather than state a false one.
        OperationError::InputTooLarge { limit, .. } => OperationError::InputTooLarge {
            limit,
            size: size.filter(|&size| size > limit),
        },
        other => other,
    }
}

/// The input cap as a read limit.
fn input_cap(caps: Options) -> usize {
    usize::try_from(caps.input_bytes()).unwrap_or(usize::MAX)
}

fn read(path: &OsStr, limit: usize) -> Result<Vec<u8>, Failure> {
    read_input(path, limit).map_err(|error| {
        Failure::Input(Problem::io(
            format_args!("cannot read {}", quote(path)),
            &error,
        ))
    })
}

fn output_error(error: io::Error) -> Failure {
    Failure::Fatal(Problem::io("cannot write output", &error).into())
}

/// Write `line` to standard error, as a line of the text format. A standard error that cannot
/// be written has no reader to tell, so the failure is ignored and the exit status still reports
/// the outcome.
fn warn(line: impl std::fmt::Display) {
    let line = format!("{line}\n");
    let _ = io::stderr()
        .lock()
        .write_all(shown::guarded(Format::Text, &line).as_bytes());
}

/// Standard output, written through a descriptor of its own so that a closed or read-only
/// standard output is an error, which `io::stdout` hides. When the reader stops reading, as
/// `head -c1` does, the rest of the output is dropped quietly and `reader_left` is set.
pub(crate) struct Stdout {
    #[cfg(unix)]
    file: File,
    #[cfg(not(unix))]
    file: io::Stdout,
    buf: Vec<u8>,
    reader_left: bool,
    /// Standard output was closed when the program started, so nothing written reaches anyone.
    closed: bool,
}

/// Whether standard output was closed at start. The Rust runtime opens `/dev/null` read-write
/// on a standard descriptor that is closed when a program starts, so that no file it opens
/// takes that number; a shell's `> /dev/null` opens it write-only. So standard output was closed
/// when it is `/dev/null` and reads: a write-only descriptor refuses a read, on Linux and macOS
/// alike, and reading `/dev/null` takes nothing from anyone.
#[cfg(unix)]
fn closed_at_start() -> bool {
    use std::os::fd::AsFd;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let Ok(descriptor) = io::stdout().as_fd().try_clone_to_owned() else {
        return false;
    };
    let mut stdout = File::from(descriptor);
    let null = match (stdout.metadata(), std::fs::metadata("/dev/null")) {
        (Ok(out), Ok(null)) => out.file_type().is_char_device() && out.rdev() == null.rdev(),
        _ => false,
    };
    null && stdout.read(&mut [0u8; 1]).is_ok()
}

#[cfg(not(unix))]
const fn closed_at_start() -> bool {
    false
}

impl Stdout {
    fn open() -> io::Result<Self> {
        #[cfg(unix)]
        let file = {
            use std::os::fd::AsFd;
            File::from(io::stdout().as_fd().try_clone_to_owned()?)
        };
        #[cfg(not(unix))]
        let file = io::stdout();
        Ok(Self {
            file,
            buf: Vec::new(),
            reader_left: false,
            closed: closed_at_start(),
        })
    }

    /// The device and inode of the regular file standard output writes to, if it is one.
    #[cfg(unix)]
    fn file_identity(&self) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let meta = self.file.metadata().ok()?;
        meta.is_file().then(|| (meta.dev(), meta.ino()))
    }

    /// Whether the reader stopped reading before the output ended.
    const fn reader_left(&self) -> bool {
        self.reader_left
    }

    /// `result`, with a broken pipe recorded as the reader leaving.
    fn note<T>(&mut self, result: io::Result<T>, done: T) -> io::Result<T> {
        match result {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
                self.reader_left = true;
                Ok(done)
            }
            result => result,
        }
    }

    /// Buffer `bytes` for batch output, flushing automatically at [`STDOUT_BUF_BYTES`].
    fn write_buffered(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        if bytes.is_empty() || self.reader_left {
            return Ok(());
        }
        if self.closed {
            return Err(output_error(io::Error::other("standard output is closed")));
        }
        if bytes.len() >= STDOUT_BUF_BYTES {
            self.flush_all()?;
            return self.write_all(bytes).map_err(output_error);
        }
        if self.buf.len().saturating_add(bytes.len()) > STDOUT_BUF_BYTES {
            self.flush_all()?;
        }
        if self.buf.capacity() == 0 {
            self.buf.reserve(STDOUT_BUF_BYTES);
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    /// Flush buffered batch bytes to the underlying output descriptor.
    fn flush_all(&mut self) -> Result<(), Failure> {
        if !self.buf.is_empty() {
            let pending = std::mem::take(&mut self.buf);
            let res = self.write_all(&pending).map_err(output_error);
            self.buf = pending;
            self.buf.clear();
            res?;
        }
        self.flush().map_err(output_error)
    }

    /// Write `bytes` and flush them immediately.
    fn send(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.flush_all()?;
        self.write_all(bytes)
            .and_then(|()| self.flush())
            .map_err(output_error)
    }
}

impl Write for Stdout {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.reader_left {
            return Ok(bytes.len());
        }
        if self.closed && !bytes.is_empty() {
            return Err(io::Error::other("standard output is closed"));
        }
        let result = self.file.write(bytes);
        self.note(result, bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.reader_left {
            return Ok(());
        }
        let result = self.file.flush();
        self.note(result, ())
    }
}

/// Report an operation that gave no result, and return its status.
fn stop(
    out: &mut render::Output,
    args: &Args,
    head: Head<'_>,
    paths: &[(&str, &OsStr)],
    error: OperationError,
    len: usize,
) -> Result<Status, Failure> {
    // A report that names no input in its headline names the one over the cap: the first unless
    // the caller named another.
    // A comparison names both inputs, so it says which one was over the cap.
    let head = match (head.subject, paths.first()) {
        (None, Some(&first)) if !head.has_display() || paths.len() > 1 => head.with_subject(first),
        _ => head,
    };
    let status = render::stopped(
        out,
        args,
        head.with_status(Status::Stopped(Stop::new(error, len))),
        paths,
    )?;
    Ok(status)
}

/// Whether byte `offset` of `input` falls inside a scalar in `encoding`, after its first byte.
fn inside_scalar(encoding: InputEncoding, input: &[u8], offset: usize) -> bool {
    if offset == 0 || offset >= input.len() {
        return false;
    }
    let unit = |offset: usize| match (input.get(offset), input.get(offset + 1)) {
        (Some(&a), Some(&b)) if encoding == InputEncoding::Utf16Le => u16::from_le_bytes([a, b]),
        (Some(&a), Some(&b)) => u16::from_be_bytes([a, b]),
        _ => 0,
    };
    match encoding {
        InputEncoding::Utf8 => input.get(offset).is_some_and(|b| b & 0xC0 == 0x80),
        // Mid-unit, or at the low surrogate of a pair.
        _ => offset % 2 == 1 || (0xDC00..=0xDFFF).contains(&unit(offset)),
    }
}

/// `starts`, `ends` or `starts and ends` when `range` starts or ends inside a scalar of `input`.
fn range_inside_scalar(
    encoding: InputEncoding,
    input: &[u8],
    range: &ByteSpan,
) -> Option<&'static str> {
    match (
        inside_scalar(encoding, input, range.start),
        inside_scalar(encoding, input, range.end),
    ) {
        (true, true) => Some("starts and ends"),
        (true, false) => Some("starts"),
        (false, true) => Some("ends"),
        (false, false) => None,
    }
}

/// What `path` is when it is no file to read: a directory, or a symbolic link to one or to
/// nothing.
fn not_a_file(path: &OsStr) -> Option<&'static str> {
    let link = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() && link => Some("a symbolic link to a directory"),
        Ok(meta) if meta.is_dir() => Some("a directory"),
        Err(error) if link && error.kind() == io::ErrorKind::NotFound => {
            Some("a symbolic link to a file that does not exist")
        }
        _ => None,
    }
}

/// What `kind` is when it is neither a regular file nor a directory, such as a named pipe or a
/// device, which `--skip-binary` leaves unread: a pipe with no writer would wait for ever.
#[cfg(unix)]
fn file_type_non_regular(kind: std::fs::FileType) -> Option<&'static str> {
    use std::os::unix::fs::FileTypeExt;
    if kind.is_fifo() {
        Some("a named pipe")
    } else if kind.is_char_device() || kind.is_block_device() {
        Some("a device")
    } else if kind.is_socket() {
        Some("a socket")
    } else {
        None
    }
}

#[cfg(not(unix))]
fn file_type_non_regular(_: std::fs::FileType) -> Option<&'static str> {
    None
}

/// What `path` is when it is neither a regular file nor a directory, by `stat`.
#[cfg(unix)]
fn not_a_regular_file(path: &OsStr) -> Option<&'static str> {
    file_type_non_regular(std::fs::metadata(path).ok()?.file_type())
}

#[cfg(not(unix))]
fn not_a_regular_file(_: &OsStr) -> Option<&'static str> {
    None
}

fn dir_failure(path: &OsStr, skip_binary: bool) -> Failure {
    let link = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
    let what = if link {
        "a symbolic link to a directory"
    } else {
        "a directory"
    };
    if skip_binary {
        Failure::Skipped(format!("not a file ({what})"))
    } else {
        Failure::Input(Problem::plain(format!(
            "cannot read {} ({what}); text-inspect reads files and does not search directories: \
             list the files with git ls-files -z or find -type f -print0 and give the list to \
             --files-from - --null, or add --skip-binary to skip what is not a file",
            quote(path)
        )))
    }
}

/// One input of a batch: the path it was given as, the name reports give it and the name a
/// reader sees.
pub(crate) struct Source<'a> {
    path: &'a OsStr,
    /// Whether the input is standard input: `-` given as an argument, never a list entry.
    stdin: bool,
    /// The JSON `path`: the path, or for standard input the `--stdin-filename`, if any.
    name: &'a OsStr,
    /// The path in the human report and annotations.
    display: String,
    /// Whether an input that is not text is skipped: `--skip-binary`.
    skip_binary: bool,
    /// With `--changed-lines`, the input's entry in the diff.
    changed: Option<&'a changed_lines::ChangedFile>,
}

impl<'a> Source<'a> {
    /// An input given as `path`; `listed` when a `--files-from` list named it, so that `-` is a
    /// file of that name.
    fn new(
        path: &'a OsStr,
        listed: bool,
        stdin_name: Option<&'a OsStr>,
        skip_binary: bool,
        changed: Option<&'a changed_lines::ChangedFile>,
        (format, raw_unicode): (Format, bool),
    ) -> Self {
        let stdin = !listed && path == "-";
        let name = match stdin_name {
            Some(stdin_name) if stdin => stdin_name,
            _ => path,
        };
        let display = if stdin && name == "-" && format == Format::Sarif {
            diagnostic::sarif_uri(b"<stdin>")
        } else if stdin && name == "-" {
            "<stdin>".to_owned()
        } else if format == Format::Github {
            diagnostic::github_name(name.as_encoded_bytes())
        } else if format == Format::Sarif {
            diagnostic::sarif_uri(name.as_encoded_bytes())
        } else {
            diagnostic::display_name(name.as_encoded_bytes(), shown::Shown { raw: raw_unicode })
        };
        Self {
            path,
            stdin,
            name,
            display,
            // A file git diff records as binary gets the probe `--skip-binary` makes.
            skip_binary: skip_binary || changed.is_some_and(|file| file.binary),
            changed,
        }
    }

    /// The input's bytes, at most `limit + 1` of them, or with `--skip-binary` why it was
    /// skipped: a NUL byte in the first 8,000 bytes (git's definition of binary), or not a
    /// regular file. With `detect_utf16`, the probe takes a UTF-16 byte-order mark, or NUL
    /// bytes beside ASCII characters as UTF-16 stores them, for text, and gives its encoding.
    fn read(
        &self,
        limit: usize,
        detect_utf16: bool,
    ) -> Result<(Vec<u8>, Option<InputEncoding>), Failure> {
        let path: &OsStr = if !self.stdin && self.path == "-" {
            OsStr::new("./-")
        } else {
            self.path
        };
        // What the diff names but has no lines of text to check: a link, whose lines are the
        // name it points to, a binary file or a submodule.
        if let Some(why) = self.changed.and_then(|file| file.left_out) {
            return Err(Failure::Skipped(why.to_owned()));
        }
        if self.changed.is_some()
            && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        {
            return Err(Failure::Skipped(changed_lines::SYMLINK.to_owned()));
        }
        if self.stdin {
            if io::IsTerminal::is_terminal(&io::stdin()) {
                warn(
                    "text-inspect: reading the text from the terminal: type or paste it, then \
                     press Ctrl+D at the start of a line; to check a file, give its name",
                );
            }
            return if self.skip_binary {
                match probe_and_read(io::stdin().lock(), limit, None, detect_utf16) {
                    Ok(Probed::Text(bytes, utf16)) => Ok((bytes, utf16)),
                    Ok(Probed::Binary { at, probe }) => {
                        let hint = render::encoding_hint(&probe, InputEncoding::Utf8, false)
                            .map_or_else(String::new, |hint| format!("; {hint}"));
                        Err(Failure::Skipped(format!(
                            "not text (a NUL byte at byte {at}){hint}"
                        )))
                    }
                    Err(error) => Err(Failure::Input(Problem::io(
                        format_args!("cannot read {}", quote(path)),
                        &error,
                    ))),
                }
            } else {
                read_bounded(io::stdin().lock(), limit, None)
                    .map(|bytes| (bytes, None))
                    .map_err(|error| {
                        Failure::Input(Problem::io(
                            format_args!("cannot read {}", quote(path)),
                            &error,
                        ))
                    })
            };
        }
        // On platforms without a static O_NONBLOCK flag, probe non-regular files before open.
        if OPEN_NONBLOCK_FLAG.is_none()
            && self.skip_binary
            && let Some(what) = not_a_regular_file(path)
        {
            return Err(Failure::Skipped(format!("not a regular file ({what})")));
        }
        let file = match open_for_read(path, self.skip_binary) {
            Ok(file) => file,
            Err(error) => {
                if let Some(what) = not_a_file(path) {
                    if self.skip_binary {
                        return Err(Failure::Skipped(format!("not a file ({what})")));
                    }
                    let advice = if what.ends_with("directory") {
                        "text-inspect reads files and does not search directories: list the files \
                         with git ls-files -z or find -type f -print0 and give the list to \
                         --files-from - --null, or add --skip-binary to skip what is not a file"
                    } else {
                        "add --skip-binary to skip what is not a file"
                    };
                    return Err(Failure::Input(Problem::plain(format!(
                        "cannot read {} ({what}); {advice}",
                        quote(path)
                    ))));
                }
                if self.skip_binary
                    && let Some(what) = not_a_regular_file(path)
                {
                    return Err(Failure::Skipped(format!("not a regular file ({what})")));
                }
                // Why a listed input may not exist is said once, after the batch's summary.
                return Err(Failure::Input(Problem::io(
                    format_args!("cannot read {}", quote(path)),
                    &error,
                )));
            }
        };
        let meta = file.metadata().map_err(|error| {
            Failure::Input(Problem::io(
                format_args!("cannot read {}", quote(path)),
                &error,
            ))
        })?;
        if meta.is_dir() {
            return Err(dir_failure(path, self.skip_binary));
        }
        if self.skip_binary
            && let Some(what) = file_type_non_regular(meta.file_type())
        {
            return Err(Failure::Skipped(format!("not a regular file ({what})")));
        }
        let size_hint = meta
            .is_file()
            .then(|| usize::try_from(meta.len()).ok())
            .flatten()
            .filter(|&len| len > 0);
        if self.skip_binary {
            return match probe_and_read(file, limit, size_hint, detect_utf16) {
                Ok(Probed::Text(bytes, utf16)) => Ok((bytes, utf16)),
                Ok(Probed::Binary { at, probe }) => {
                    let hint = render::encoding_hint(&probe, InputEncoding::Utf8, false)
                        .map_or_else(String::new, |hint| format!("; {hint}"));
                    Err(Failure::Skipped(format!(
                        "not text (a NUL byte at byte {at}){hint}"
                    )))
                }
                Err(error) => Err(Failure::Input(Problem::io(
                    format_args!("cannot read {}", quote(path)),
                    &error,
                ))),
            };
        }
        read_bounded(file, limit, size_hint)
            .map(|bytes| (bytes, None))
            .map_err(|error| {
                Failure::Input(Problem::io(
                    format_args!("cannot read {}", quote(path)),
                    &error,
                ))
            })
    }

    /// `error` with this input's real length, when it is a regular file.
    fn measured(&self, error: OperationError) -> OperationError {
        with_size(
            error,
            if self.stdin {
                None
            } else {
                file_size(self.path)
            },
        )
    }

    /// Whether the input is standard input with no name, so a suggested command reads it from
    /// standard input again.
    fn piped(&self) -> bool {
        self.stdin && self.name == "-"
    }

    /// The input as a word of a suggested command, so it reads what the check read: the path, or
    /// for standard input the name `--stdin-filename` gave it, the file it came from, else `-`.
    fn command_path(&self) -> Vec<u8> {
        if !self.stdin {
            path_word(self.path.as_encoded_bytes())
        } else if self.name != "-" {
            path_word(self.name.as_encoded_bytes())
        } else {
            b"-".to_vec()
        }
    }

    /// The JSON `path`: the name every format gives the input, `<stdin>` for standard input
    /// that `--stdin-filename` did not name.
    fn paths(&self) -> [(&'static str, &'a OsStr); 1] {
        if self.piped() {
            return [("path", OsStr::new("<stdin>"))];
        }
        [("path", self.name)]
    }
}

/// What one input of a batch gave: its status, whether a file check found something, and with
/// `--changed-lines` the places it left out because they are on other lines.
struct Checked {
    status: Status,
    file_finding: bool,
    other: usize,
    /// With `--changed-lines`, why a refusal that lists no place on a changed line may hold one
    /// there, so the check is incomplete.
    undecided: Option<render::Undecided>,
    /// Whether the policy accepted the input only with repairs, so the accepted text differs.
    repaired: bool,
    /// Whether the headline includes a review warning or unfinished-review note.
    has_review_note: bool,
}

impl Checked {
    const fn exit(&self) -> u8 {
        match self.status.exit() {
            0 if self.file_finding => 1,
            code => code,
        }
    }
}

/// The final-newline check of one input, run only on input that was read whole.
fn file_check(
    args: &Args,
    input: &[u8],
) -> Option<(final_newline::Mode, Option<final_newline::Finding>)> {
    let mode = args.final_newline?;
    Some((mode, final_newline::check(mode, args.encoding, input)))
}

/// Stop a streaming operation, suggesting the fixed streaming storage default when applicable.
fn stop_streaming(
    out: &mut render::Output,
    args: &Args,
    head: Head<'_>,
    paths: &[(&str, &OsStr)],
    error: OperationError,
) -> Result<Status, Failure> {
    let head = match (head.subject, paths.first()) {
        (None, Some(&first)) if !head.has_display() || paths.len() > 1 => head.with_subject(first),
        _ => head,
    };
    let status = render::stopped(
        out,
        args,
        head.with_status(Status::Stopped(Stop::new_streaming(
            error,
            DEFAULT_STREAM_STORAGE_BYTES,
        ))),
        paths,
    )?;
    Ok(status)
}

/// Small state machine matching `StreamDecoder`'s BOM-before-`#!` rule so streaming writers know
/// whether a leading BOM was consumed as an encoding signature before emitting output bytes.
struct BomDetector {
    prefix: &'static [u8],
    sig_len: usize,
    buf: [u8; 6],
    len: usize,
    done: bool,
    stripped: bool,
}

impl BomDetector {
    const fn new(encoding: InputEncoding, strip: bool) -> Self {
        let (prefix, sig_len): (&'static [u8], usize) = match encoding {
            InputEncoding::Utf8 => (&[0xEF, 0xBB, 0xBF, b'#', b'!'], 3),
            InputEncoding::Utf16Le => (&[0xFF, 0xFE, 0x23, 0x00, 0x21, 0x00], 2),
            InputEncoding::Utf16Be => (&[0xFE, 0xFF, 0x00, 0x23, 0x00, 0x21], 2),
        };
        Self {
            prefix,
            sig_len,
            buf: [0; 6],
            len: 0,
            done: !strip,
            stripped: false,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        if self.done {
            return;
        }
        for &b in bytes {
            if self.prefix.get(self.len).copied() == Some(b) {
                if let Some(slot) = self.buf.get_mut(self.len) {
                    *slot = b;
                }
                self.len += 1;
                if self.len == self.prefix.len() {
                    // Full BOM + "#!": keep BOM as text.
                    self.done = true;
                    self.stripped = false;
                    return;
                }
            } else {
                self.done = true;
                self.stripped = self.len >= self.sig_len;
                return;
            }
        }
    }

    fn finish(&mut self) -> bool {
        if !self.done {
            self.done = true;
            self.stripped = self.len >= self.sig_len;
        }
        self.stripped
    }
}

/// Fast byte-level line count & line-break tracker for `inspect` text reports on streamed inputs.
struct StreamLineStats {
    encoding: InputEncoding,
    feeds: u64,
    open_line: bool,
    has_line_break: bool,
    odd_byte: Option<u8>,
}

impl StreamLineStats {
    const fn new(encoding: InputEncoding) -> Self {
        Self {
            encoding,
            feeds: 0,
            open_line: false,
            has_line_break: false,
            odd_byte: None,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        match self.encoding {
            InputEncoding::Utf8 => {
                // Count LF bytes with branchless SWAR u64 lane accumulation (flushed every 255
                // qwords via exact 16-bit lane sum, max 2,040 per block): ~0.61 Ir/B under
                // baseline x86-64 SSE2 with zero unsafe code, vs 7.05 Ir/B for the byte loop.
                let mut chunk_feeds = 0u64;
                let (super_blocks, rem) = bytes.as_chunks::<{ 8 * 255 }>();
                for sb in super_blocks {
                    let mut acc = 0u64;
                    let (qwords, _) = sb.as_chunks::<8>();
                    for q in qwords {
                        let w = u64::from_ne_bytes(*q);
                        let x = w ^ 0x0A0A_0A0A_0A0A_0A0A;
                        let m = x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080;
                        acc = acc.wrapping_add(m >> 7);
                    }
                    let lo = acc & 0x00FF_00FF_00FF_00FF;
                    let hi = (acc >> 8) & 0x00FF_00FF_00FF_00FF;
                    chunk_feeds = chunk_feeds
                        .saturating_add((lo + hi).wrapping_mul(0x0001_0001_0001_0001) >> 48);
                }
                let mut acc = 0u64;
                let (qwords, tail) = rem.as_chunks::<8>();
                for q in qwords {
                    let w = u64::from_ne_bytes(*q);
                    let x = w ^ 0x0A0A_0A0A_0A0A_0A0A;
                    let m = x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080;
                    acc = acc.wrapping_add(m >> 7);
                }
                let lo = acc & 0x00FF_00FF_00FF_00FF;
                let hi = (acc >> 8) & 0x00FF_00FF_00FF_00FF;
                chunk_feeds =
                    chunk_feeds.saturating_add((lo + hi).wrapping_mul(0x0001_0001_0001_0001) >> 48);
                for &b in tail {
                    chunk_feeds = chunk_feeds.saturating_add(u64::from(b == b'\n'));
                }
                if chunk_feeds > 0 {
                    self.feeds = self.feeds.saturating_add(chunk_feeds);
                    self.has_line_break = true;
                } else if !self.has_line_break && bytes.contains(&b'\r') {
                    self.has_line_break = true;
                }
                self.open_line = bytes.last() != Some(&b'\n');
            }
            InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
                let le = self.encoding == InputEncoding::Utf16Le;
                let mut i = 0usize;
                if let Some(prev) = self.odd_byte.take()
                    && let Some(&next) = bytes.first()
                {
                    let unit = if le {
                        u16::from_le_bytes([prev, next])
                    } else {
                        u16::from_be_bytes([prev, next])
                    };
                    self.push_unit(unit);
                    i = 1;
                }
                while i + 1 < bytes.len() {
                    let a = bytes.get(i).copied().unwrap_or(0);
                    let b = bytes.get(i + 1).copied().unwrap_or(0);
                    let unit = if le {
                        u16::from_le_bytes([a, b])
                    } else {
                        u16::from_be_bytes([a, b])
                    };
                    self.push_unit(unit);
                    i += 2;
                }
                if i < bytes.len() {
                    self.odd_byte = bytes.get(i).copied();
                }
            }
        }
    }

    fn push_unit(&mut self, unit: u16) {
        if unit == 0x000A {
            self.feeds = self.feeds.saturating_add(1);
            self.open_line = false;
            self.has_line_break = true;
        } else {
            self.open_line = true;
            if unit == 0x000D {
                self.has_line_break = true;
            }
        }
    }

    fn finish(self) -> (u64, bool) {
        let open = self.open_line || self.odd_byte.is_some();
        (
            self.feeds.saturating_add(u64::from(open)),
            self.has_line_break,
        )
    }
}

/// First chunk opened for a streaming-capable batch operation.
enum StreamSource {
    Stdin(io::StdinLock<'static>),
    File(File),
}

impl Read for StreamSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Stdin(stdin) => stdin.read(buf),
            Self::File(file) => file.read(buf),
        }
    }
}

struct OpenedStream {
    reader: StreamSource,
    first_len: usize,
    hit_eof: bool,
    over_limit: bool,
    guard: Option<write::InPlaceGuard>,
    /// The UTF-16 encoding the probe found the input in, when it holds NUL bytes as UTF-16 does.
    utf16: Option<InputEncoding>,
}

impl OpenedStream {
    /// `args`, or for input the probe found in UTF-16 a copy that reads it in that encoding,
    /// kept in `slot`.
    fn args<'a>(&self, args: &'a Args, slot: &'a mut Option<Args>) -> &'a Args {
        match self.utf16 {
            Some(encoding) => slot.insert(Args {
                encoding,
                ..args.clone()
            }),
            None => args,
        }
    }
}

/// Open `source` once, validate directory/`--skip-binary`/`--in-place`, read up to
/// `min(STREAM_CHUNK_BYTES + 1, input_limit + 1)` bytes into the reused `read_buf`, and probe
/// the first `BINARY_PROBE_BYTES` for NUL when `--skip-binary` is set.
fn open_and_read_first(
    source: &Source<'_>,
    input_limit: u64,
    in_place: bool,
    detect_utf16: bool,
    read_buf: &mut Vec<u8>,
) -> Result<OpenedStream, Failure> {
    if read_buf.len() < STREAM_CHUNK_BYTES + 1 {
        read_buf.resize(STREAM_CHUNK_BYTES + 1, 0);
    }
    let path: &OsStr = if !source.stdin && source.path == "-" {
        OsStr::new("./-")
    } else {
        source.path
    };
    if let Some(why) = source.changed.and_then(|file| file.left_out) {
        return Err(Failure::Skipped(why.to_owned()));
    }
    if source.changed.is_some()
        && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Err(Failure::Skipped(changed_lines::SYMLINK.to_owned()));
    }

    let (mut reader, guard) = if source.stdin {
        if io::IsTerminal::is_terminal(&io::stdin()) {
            warn(
                "text-inspect: reading the text from the terminal: type or paste it, then \
                 press Ctrl+D at the start of a line; to check a file, give its name",
            );
        }
        (StreamSource::Stdin(io::stdin().lock()), None)
    } else if in_place {
        let (file, guard) = write::open_in_place(source.path).map_err(Failure::Input)?;
        (StreamSource::File(file), Some(guard))
    } else {
        if OPEN_NONBLOCK_FLAG.is_none()
            && source.skip_binary
            && let Some(what) = not_a_regular_file(path)
        {
            return Err(Failure::Skipped(format!("not a regular file ({what})")));
        }
        let file = match open_for_read(path, source.skip_binary) {
            Ok(file) => file,
            Err(error) => {
                if let Some(what) = not_a_file(path) {
                    if source.skip_binary {
                        return Err(Failure::Skipped(format!("not a file ({what})")));
                    }
                    let advice = if what.ends_with("directory") {
                        "text-inspect reads files and does not search directories: list the files \
                         with git ls-files -z or find -type f -print0 and give the list to \
                         --files-from - --null, or add --skip-binary to skip what is not a file"
                    } else {
                        "add --skip-binary to skip what is not a file"
                    };
                    return Err(Failure::Input(Problem::plain(format!(
                        "cannot read {} ({what}); {advice}",
                        quote(path)
                    ))));
                }
                if source.skip_binary
                    && let Some(what) = not_a_regular_file(path)
                {
                    return Err(Failure::Skipped(format!("not a regular file ({what})")));
                }
                return Err(Failure::Input(Problem::io(
                    format_args!("cannot read {}", quote(path)),
                    &error,
                )));
            }
        };
        let meta = file.metadata().map_err(|error| {
            Failure::Input(Problem::io(
                format_args!("cannot read {}", quote(path)),
                &error,
            ))
        })?;
        if meta.is_dir() {
            return Err(dir_failure(path, source.skip_binary));
        }
        if source.skip_binary
            && let Some(what) = file_type_non_regular(meta.file_type())
        {
            return Err(Failure::Skipped(format!("not a regular file ({what})")));
        }
        (StreamSource::File(file), None)
    };

    let cap_plus_one = usize::try_from(input_limit.saturating_add(1)).unwrap_or(usize::MAX);
    let target = if source.skip_binary {
        cap_plus_one.clamp(BINARY_PROBE_BYTES, STREAM_CHUNK_BYTES + 1)
    } else {
        cap_plus_one.min(STREAM_CHUNK_BYTES + 1)
    };
    let mut filled = 0usize;
    let mut checked = 0usize;
    let mut hit_eof = false;
    let mut utf16 = None;
    while filled < target {
        let Some(dst) = read_buf.get_mut(filled..target) else {
            break;
        };
        match reader.read(dst) {
            Ok(0) => {
                hit_eof = true;
                break;
            }
            Ok(n) => {
                filled += n;
                if source.skip_binary && utf16.is_none() {
                    let probe_end = filled.min(BINARY_PROBE_BYTES);
                    if checked < probe_end {
                        if let Some(rel) = read_buf.get(checked..probe_end).and_then(find_nul_byte)
                        {
                            let at = checked + rel;
                            let probe = read_buf.get(..probe_end).unwrap_or(&[]);
                            utf16 = render::utf16_text(probe).filter(|_| detect_utf16);
                            if utf16.is_some() {
                                checked = probe_end;
                                continue;
                            }
                            let hint = render::encoding_hint(probe, InputEncoding::Utf8, false)
                                .map_or_else(String::new, |hint| format!("; {hint}"));
                            return Err(Failure::Skipped(format!(
                                "not text (a NUL byte at byte {at}){hint}"
                            )));
                        }
                        checked = probe_end;
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                return Err(Failure::Input(Problem::io(
                    format_args!("cannot read {}", quote(path)),
                    &error,
                )));
            }
        }
    }
    let over_limit = u64::try_from(filled).map_or(true, |len| len > input_limit);
    Ok(OpenedStream {
        reader,
        first_len: filled,
        hit_eof,
        over_limit,
        guard,
        utf16,
    })
}

fn read_next_chunk(
    reader: &mut StreamSource,
    source: &Source<'_>,
    buf: &mut Vec<u8>,
) -> Result<usize, Failure> {
    let path: &OsStr = if !source.stdin && source.path == "-" {
        OsStr::new("./-")
    } else {
        source.path
    };
    if buf.len() < LARGE_STREAM_CHUNK_BYTES {
        buf.resize(LARGE_STREAM_CHUNK_BYTES, 0);
    }
    let target = if buf.len() > LARGE_STREAM_CHUNK_BYTES {
        buf.get_mut(..LARGE_STREAM_CHUNK_BYTES).unwrap_or_default()
    } else {
        buf.as_mut_slice()
    };
    loop {
        match reader.read(target) {
            Ok(n) => return Ok(n),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                return Err(Failure::Input(Problem::io(
                    format_args!("cannot read {}", quote(path)),
                    &error,
                )));
            }
        }
    }
}

/// Format a completed `ReviewStream` outcome into a `render::ReviewNote`.
fn review_note_from_outcome(
    args: &Args,
    source: &Source<'_>,
    outcome: Result<ReviewOutcome, OperationError>,
    default_storage: u64,
) -> Option<render::ReviewNote> {
    let found = match outcome {
        Ok(ReviewOutcome::Complete(found)) => found,
        Ok(ReviewOutcome::InvalidEncoding(..)) => {
            return Some(render::ReviewNote::Unfinished(
                "the text is not valid in its encoding".to_owned(),
            ));
        }
        Err(error) => {
            return Some(render::ReviewNote::Unfinished(
                render::stop_reason_streaming(error, default_storage),
            ));
        }
    };
    let warnings = found.warnings();
    if warnings == 0 {
        return None;
    }
    let mut reasons: Vec<(&'static str, u64)> = found
        .reason_counts()
        .filter(|(reason, _)| reason.class().is_warning())
        .map(|(reason, count)| (reason.id(), count))
        .collect();
    reasons.sort_unstable_by_key(|&(id, _)| id);
    let mut words: Vec<Vec<u8>> = vec![b"text-inspect".to_vec()];
    words.extend(args.input_words());
    words.push(source.command_path());
    let words: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    Some(render::ReviewNote::Warns {
        warnings,
        reasons,
        command: change_list::shell_line(&words),
    })
}

/// Returns `true` iff every byte in `bytes` belongs to `{TAB, LF, 0x20..=0x7E}` or forms a
/// complete `CR LF` pair (carrying a trailing `CR` in `prev_cr`). On such text, `review`
/// guarantees zero class 1..=4 warnings (only typography/layout classes 5..=6 can match).
fn is_review_warning_free_ascii(bytes: &[u8], prev_cr: &mut bool) -> bool {
    let mut start = 0usize;
    if *prev_cr {
        if bytes.is_empty() {
            return true;
        }
        if bytes.first() != Some(&b'\n') {
            return false;
        }
        *prev_cr = false;
        start = 1;
    }
    let rest = bytes.get(start..).unwrap_or(&[]);
    let (blocks, tail) = rest.as_chunks::<32>();
    for block in blocks {
        let mut ok = !*prev_cr;
        for &b in block {
            ok &= (0x20..=0x7E).contains(&b) | (b == b'\n') | (b == b'\t');
        }
        if !ok {
            for &b in block {
                if *prev_cr {
                    if b != b'\n' {
                        return false;
                    }
                    *prev_cr = false;
                } else if b == b'\r' {
                    *prev_cr = true;
                } else if !((0x20..=0x7E).contains(&b) || b == b'\n' || b == b'\t') {
                    return false;
                }
            }
        }
    }
    for &b in tail {
        if *prev_cr {
            if b != b'\n' {
                return false;
            }
            *prev_cr = false;
        } else if b == b'\r' {
            *prev_cr = true;
        } else if !((0x20..=0x7E).contains(&b) || b == b'\n' || b == b'\t') {
            return false;
        }
    }
    true
}

/// Stream a regular file on disk through `ReviewStream` to produce a `render::ReviewNote`.
fn review_note_stream_file(
    args: &Args,
    edition: Edition,
    source: &Source<'_>,
    read_buf: &mut [u8],
) -> Option<render::ReviewNote> {
    review_note_stream_file_mode(args, edition, source, read_buf, Medium::File, 0)
}

fn review_note_stream_file_mode(
    args: &Args,
    edition: Edition,
    source: &Source<'_>,
    read_buf: &mut [u8],
    medium: Medium,
    skip_bytes: usize,
) -> Option<render::ReviewNote> {
    let path = if !source.stdin && source.path == "-" {
        OsStr::new("./-")
    } else {
        source.path
    };
    let mut file = File::open(Path::new(path)).ok()?;
    let request = match ReviewRequest::new(edition, medium) {
        Ok(req) => req.shown(0),
        Err(err) => return Some(render::ReviewNote::Unfinished(err.to_string())),
    };
    let opts = args.review_stream_options();
    let mut rev = ReviewStream::new(request, args.encoding.to_stream_encoding(), opts);
    let mut to_skip = skip_bytes;
    loop {
        let n = match file.read(read_buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Some(render::ReviewNote::Unfinished(io_words(&err))),
        };
        let Some(mut chunk) = read_buf.get(..n) else {
            continue;
        };
        if to_skip > 0 {
            let cut = to_skip.min(chunk.len());
            to_skip -= cut;
            chunk = chunk.get(cut..).unwrap_or(&[]);
            if chunk.is_empty() {
                continue;
            }
        }
        if let Err(err) = rev.feed(chunk) {
            return review_note_from_outcome(args, source, Err(err), DEFAULT_STREAM_STORAGE_BYTES);
        }
    }
    review_note_from_outcome(args, source, rev.finish(), DEFAULT_STREAM_STORAGE_BYTES)
}

/// Replay `AdmitStream` over a regular file strictly to compute `pass_review` when a
/// repaired stream turned out to contain non-safe ASCII after chunk 0.
fn review_note_replay_admitted(
    args: &Args,
    policy: &Policy,
    source: &Source<'_>,
    stream_opts: StreamOptions,
    read_buf: &mut [u8],
) -> Option<render::ReviewNote> {
    let path = if !source.stdin && source.path == "-" {
        OsStr::new("./-")
    } else {
        source.path
    };
    let mut file = File::open(Path::new(path)).ok()?;
    let request = match ReviewRequest::new(policy.edition(), Medium::String) {
        Ok(req) => req.shown(0),
        Err(err) => return Some(render::ReviewNote::Unfinished(err.to_string())),
    };
    let mut rev = ReviewStream::utf8(request, args.review_stream_options());
    let mut rev_err: Option<OperationError> = None;
    let mut cb = |text: &str| -> Result<(), OperationError> {
        if rev_err.is_none()
            && let Err(err) = rev.feed_str(text)
        {
            rev_err = Some(err);
        }
        Ok(())
    };
    let mut stream = AdmitStream::new(
        policy,
        args.encoding.to_stream_encoding(),
        stream_opts.with_output_bytes(u64::MAX),
        &mut cb,
    );
    loop {
        let n = match file.read(read_buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Some(render::ReviewNote::Unfinished(io_words(&err))),
        };
        if let Some(chunk) = read_buf.get(..n)
            && let Err(err) = stream.feed(chunk)
        {
            return review_note_from_outcome(args, source, Err(err), DEFAULT_STREAM_STORAGE_BYTES);
        }
    }
    if let Err(err) = stream.finish() {
        return review_note_from_outcome(args, source, Err(err), DEFAULT_STREAM_STORAGE_BYTES);
    }
    let outcome = match rev_err {
        Some(err) => Err(err),
        None => rev.finish(),
    };
    review_note_from_outcome(args, source, outcome, DEFAULT_STREAM_STORAGE_BYTES)
}

/// Check `file` against `policy`, after `recipe`'s transforms for a cleaning: write the accepted
/// bytes where asked, and report.
fn discard_report(args: &Args) -> bool {
    args.quiet && args.report_bytes >= render::MANDATORY_BOUND && args.writing != Writing::Stdout
}

fn can_skip_clean_text(args: &Args, is_measure: bool) -> bool {
    !is_measure
        && args.format == Format::Text
        && args.is_batch()
        && !args.quiet
        && args.report_bytes >= render::MANDATORY_BOUND
        && args.writing == Writing::None
}

#[allow(clippy::too_many_arguments)]
fn run_admission(
    out: &mut render::Output,
    args: &Args,
    label: &str,
    policy: &Policy,
    policy_json: &render::PolicyJsonCache,
    recipe: Option<&Recipe>,
    source: &Source<'_>,
    stdout: Option<&mut Stdout>,
    read_buf: &mut Vec<u8>,
) -> Result<Checked, Failure> {
    if recipe.is_none() {
        return run_admission_maybe_stream(
            out,
            args,
            label,
            policy,
            policy_json,
            source,
            stdout,
            read_buf,
        );
    }
    run_admission_whole(
        out,
        args,
        label,
        policy,
        policy_json,
        recipe,
        source,
        stdout,
        None,
    )
}

/// Open once in the reused 64 KiB buffer: files <= 64 KiB use the whole-slice `AdmitEngine`
/// (`Policy::admit`) for full diagnostic fidelity (`changes`, `surviving`, `output`, `diagnostic`,
/// `suggest_cleaning`, `--full-source`); files > 64 KiB stream in constant memory via
/// `AdmitStream` and `StagedWriter`.
#[allow(clippy::too_many_arguments)]
fn run_admission_maybe_stream(
    out: &mut render::Output,
    args: &Args,
    label: &str,
    policy: &Policy,
    policy_json: &render::PolicyJsonCache,
    source: &Source<'_>,
    stdout: Option<&mut Stdout>,
    read_buf: &mut Vec<u8>,
) -> Result<Checked, Failure> {
    let head = Head::labelled("admit", label, Status::Pass)
        .with_edition(policy.edition())
        .with_display(&source.display);
    let input_limit = args.stream_input_limit(false);
    let opened = open_and_read_first(
        source,
        input_limit,
        args.writing == Writing::InPlace,
        args.encoding == InputEncoding::Utf8,
        read_buf,
    )?;
    let mut utf16_args = None;
    let args = opened.args(args, &mut utf16_args);
    if opened.over_limit {
        let status = stop_streaming(
            out,
            args,
            head,
            &source.paths(),
            source.measured(OperationError::InputTooLarge {
                limit: input_limit,
                size: None,
            }),
        )?;
        return Ok(Checked {
            status,
            file_finding: false,
            other: 0,
            undecided: None,
            repaired: false,
            has_review_note: false,
        });
    }
    if opened.hit_eof {
        let input = read_buf.get(..opened.first_len).unwrap_or(&[]);
        let identity = opened.guard.as_ref().map(|g| g.identity);
        return run_admission_whole(
            out,
            args,
            label,
            policy,
            policy_json,
            None,
            source,
            stdout,
            Some((input, identity)),
        );
    }
    run_admission_stream(
        out,
        args,
        label,
        policy,
        policy_json,
        source,
        stdout,
        opened,
        read_buf,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn run_admission_stream(
    out: &mut render::Output,
    args: &Args,
    label: &str,
    policy: &Policy,
    policy_json: &render::PolicyJsonCache,
    source: &Source<'_>,
    stdout: Option<&mut Stdout>,
    mut opened: OpenedStream,
    read_buf: &mut Vec<u8>,
) -> Result<Checked, Failure> {
    let head = Head::labelled("admit", label, Status::Pass)
        .with_edition(policy.edition())
        .with_display(&source.display);
    let input_limit = args.stream_input_limit(false);
    let output_limit = args.stream_output_limit();
    let stream_opts = args.stream_options().with_output_bytes(
        if args.crlf || args.encoding != InputEncoding::Utf8 {
            // Serialized output is bounded by StagedSerializer; avoid prematurely tripping on
            // unserialized UTF-8 when CRLF or UTF-16 expansion differs.
            u64::MAX
        } else {
            output_limit
        },
    );
    let head_len = opened.first_len.min(HEAD_PREFIX_BYTES);
    let head_bytes = read_buf.get(..head_len).unwrap_or(&[]).to_vec();
    let strip_bom = policy.bom() == BomMode::StripEncodedSignature;
    let mut bom_detector = BomDetector::new(args.encoding, strip_bom);
    let mut end_scanner = args
        .final_newline
        .map(|_| final_newline::FinalNewlineScanner::new(args.encoding));
    let mut input_hasher = matches!(args.writing, Writing::InPlace).then(sha256::Sha256::new);
    let want_pass_review = !args.quiet
        && (matches!(
            args.format,
            Format::Text | Format::Json | Format::Jsonl | Format::Sarif
        ) || args.report_bytes < render::MANDATORY_BOUND);
    let defer_pass_review = want_pass_review
        && !source.stdin
        && args.encoding == InputEncoding::Utf8
        && args.explicit_storage_bytes.is_none();
    let mut pass_review = (want_pass_review && !defer_pass_review)
        .then(|| {
            ReviewRequest::new(policy.edition(), Medium::String)
                .ok()
                .map(|req| ReviewStream::utf8(req.shown(0), args.review_stream_options()))
        })
        .flatten();
    let mut pass_review_err: Option<OperationError> = None;
    let mut pass_ascii_safe = true;
    let mut pass_prev_cr = false;
    let mut pass_emitted_bytes = 0u64;
    let mut need_late_pass_review = false;

    let want_refuse_review_stdin = source.stdin
        && !args.quiet
        && (matches!(
            args.format,
            Format::Text | Format::Json | Format::Jsonl | Format::Sarif
        ) || args.report_bytes < render::MANDATORY_BOUND);
    let mut refuse_review_stdin = want_refuse_review_stdin
        .then(|| {
            ReviewRequest::new(policy.edition(), Medium::File)
                .ok()
                .map(|req| {
                    ReviewStream::new(
                        req.shown(0),
                        args.encoding.to_stream_encoding(),
                        args.review_stream_options(),
                    )
                })
        })
        .flatten();
    let mut refuse_review_stdin_err: Option<OperationError> = None;

    let mut in_place_read_only = false;
    let mut stage_writer_init = match &args.writing {
        Writing::None => None,
        Writing::Stdout => Some(write::StagedWriter::new_stdout()),
        Writing::File { path, overwrite } => Some(write::StagedWriter::new_file(path, *overwrite)),
        Writing::InPlace => {
            let guard = opened
                .guard
                .take()
                .ok_or_else(|| CliError::io("lost the input's identity"))?;
            in_place_read_only = guard.read_only;
            Some(write::StagedWriter::new_in_place(source.path, guard))
        }
    };
    let mut serializer: Option<write::StagedSerializer> = None;
    let mut stage_io_err: Option<io::Error> = None;
    let mut stage_cap_err: Option<OperationError> = None;
    let mut total_bytes = 0u64;
    let crlf = args.crlf;
    let enc = args.encoding;

    let has_bom_cell = std::cell::Cell::new(false);
    let review_edition = policy.edition();
    let review_opts = args.review_stream_options();
    let mut feed_cb = |text: &str| -> Result<(), OperationError> {
        if defer_pass_review
            && pass_review.is_none()
            && pass_ascii_safe
            && !is_review_warning_free_ascii(text.as_bytes(), &mut pass_prev_cr)
        {
            pass_ascii_safe = false;
            if pass_emitted_bytes == 0 {
                if let Ok(req) = ReviewRequest::new(review_edition, Medium::String) {
                    pass_review = Some(ReviewStream::utf8(req.shown(0), review_opts));
                }
            } else {
                need_late_pass_review = true;
            }
        }
        pass_emitted_bytes = pass_emitted_bytes.saturating_add(text.len() as u64);
        if let Some(rev) = pass_review.as_mut()
            && pass_review_err.is_none()
            && let Err(err) = rev.feed_str(text)
        {
            pass_review_err = Some(err);
        }
        if let Some(ser) = serializer.as_mut() {
            if let Err(err) = ser.write_utf8(text) {
                match err {
                    write::StageError::Capacity(op) => {
                        stage_cap_err = Some(op);
                        return Err(op);
                    }
                    write::StageError::Io(io_err) => {
                        stage_io_err = Some(io_err);
                        return Err(OperationError::Internal);
                    }
                }
            }
        } else if let Some(w) = stage_writer_init.take() {
            let mut ser =
                write::StagedSerializer::new(w, enc, crlf, output_limit, has_bom_cell.get());
            if let Err(err) = ser.write_utf8(text) {
                match err {
                    write::StageError::Capacity(op) => {
                        stage_cap_err = Some(op);
                        return Err(op);
                    }
                    write::StageError::Io(io_err) => {
                        stage_io_err = Some(io_err);
                        return Err(OperationError::Internal);
                    }
                }
            }
            serializer = Some(ser);
        }
        Ok(())
    };

    let mut stream = AdmitStream::new(policy, enc.to_stream_encoding(), stream_opts, &mut feed_cb);
    let mut feed_error: Option<OperationError> = None;
    let mut chunk_len = opened.first_len;
    let mut first = true;
    loop {
        if !first {
            chunk_len = read_next_chunk(&mut opened.reader, source, read_buf)?;
            if chunk_len == 0 {
                break;
            }
        }
        first = false;
        let chunk = read_buf.get(..chunk_len).unwrap_or(&[]);
        let next_total = total_bytes.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if next_total > input_limit {
            feed_error = Some(OperationError::InputTooLarge {
                limit: input_limit,
                size: None,
            });
            break;
        }
        total_bytes = next_total;
        bom_detector.feed(chunk);
        if bom_detector.done {
            has_bom_cell.set(bom_detector.stripped);
        }
        if let Some(scanner) = end_scanner.as_mut() {
            scanner.feed(chunk);
        }
        if let Some(hasher) = input_hasher.as_mut() {
            hasher.update(chunk);
        }
        if let Some(rev) = refuse_review_stdin.as_mut()
            && refuse_review_stdin_err.is_none()
            && let Err(err) = rev.feed(chunk)
        {
            refuse_review_stdin_err = Some(err);
        }
        if let Err(err) = stream.feed(chunk) {
            feed_error = Some(err);
            break;
        }
    }

    let admission = match feed_error {
        Some(err) => {
            drop(stream);
            if let Some(io_err) = stage_io_err {
                return Err(Failure::Input(Problem::io(
                    format_args!("cannot write output for {}", quote(source.path)),
                    &io_err,
                )));
            }
            let op_err = stage_cap_err.unwrap_or(err);
            let status = stop_streaming(out, args, head, &source.paths(), source.measured(op_err))?;
            return Ok(Checked {
                status,
                file_finding: false,
                other: 0,
                undecided: None,
                repaired: false,
                has_review_note: false,
            });
        }
        None => match stream.finish() {
            Ok(adm) => adm,
            Err(err) => {
                if let Some(io_err) = stage_io_err {
                    return Err(Failure::Input(Problem::io(
                        format_args!("cannot write output for {}", quote(source.path)),
                        &io_err,
                    )));
                }
                let op_err = stage_cap_err.unwrap_or(err);
                let status =
                    stop_streaming(out, args, head, &source.paths(), source.measured(op_err))?;
                return Ok(Checked {
                    status,
                    file_finding: false,
                    other: 0,
                    undecided: None,
                    repaired: false,
                    has_review_note: false,
                });
            }
        },
    };

    // Ensure BOM-only files still emit their BOM when accepted.
    if let StreamAdmission::Pass(_) = &admission
        && args.writing != Writing::None
    {
        if let Some(w) = stage_writer_init.take() {
            let has_bom = bom_detector.finish();
            serializer = Some(write::StagedSerializer::new(
                w,
                enc,
                crlf,
                output_limit,
                has_bom,
            ));
        }
        if let Some(ser) = serializer.as_mut()
            && let Err(err) = ser.flush_bom()
        {
            match err {
                write::StageError::Capacity(op) => {
                    let status =
                        stop_streaming(out, args, head, &source.paths(), source.measured(op))?;
                    return Ok(Checked {
                        status,
                        file_finding: false,
                        other: 0,
                        undecided: None,
                        repaired: false,
                        has_review_note: false,
                    });
                }
                write::StageError::Io(io_err) => {
                    return Err(Failure::Input(Problem::io(
                        format_args!("cannot write output for {}", quote(source.path)),
                        &io_err,
                    )));
                }
            }
        }
    }

    let mut checks = args
        .final_newline
        .zip(end_scanner)
        .map(|(mode, scanner)| (mode, scanner.finish(mode)));
    let mut repair_total = 0u64;
    let mut targets: Vec<std::ops::Range<u64>> = Vec::new();
    let mut marked: Vec<std::ops::Range<u64>> = Vec::new();
    let mut want_excerpt = false;

    match &admission {
        StreamAdmission::Pass(accepted) => {
            repair_total = accepted
                .repairs()
                .iter()
                .fold(0u64, |acc, p| acc.saturating_add(p.total));
            if repair_total > 0 && !args.quiet {
                for pass in accepted.repairs() {
                    for r in &pass.kept {
                        if let Some(range) = match &r.source {
                            StreamLocation::Exact(x) | StreamLocation::Covering(x) => {
                                Some(x.clone())
                            }
                            StreamLocation::Disjoint(xs) => {
                                xs.first().zip(xs.last()).map(|(a, b)| a.start..b.end)
                            }
                            _ => None,
                        } {
                            targets.push(range);
                        }
                    }
                }
            }
        }
        StreamAdmission::Refuse(refused) => {
            want_excerpt = args.detail && args.format == Format::Text;
            for item in refused.violations() {
                if let Some(range) = match &item.location {
                    StreamLocation::Exact(x) | StreamLocation::Covering(x) => Some(x.clone()),
                    StreamLocation::Disjoint(xs) => {
                        xs.first().zip(xs.last()).map(|(a, b)| a.start..b.end)
                    }
                    _ => None,
                } {
                    marked.push(range.clone());
                    targets.push(range);
                }
            }
        }
    }
    if let Some((_, Some(found))) = &checks {
        targets.push(found.span.clone());
        if !found.span.is_empty() {
            marked.push(found.span.clone());
        }
        if args.detail && args.format == Format::Text {
            want_excerpt = true;
        }
    }

    let snippets = if !source.stdin
        && !targets.is_empty()
        && (!discard_report(args) || source.changed.is_some())
    {
        let shown_mode = match args.format {
            Format::Github | Format::Sarif => shown::Shown::BROWSER,
            _ => shown::Shown {
                raw: args.raw_unicode,
            },
        };
        diagnostic::resolve_snippets(
            source.path,
            args.encoding,
            &targets,
            &marked,
            want_excerpt,
            &[],
            shown_mode,
            read_buf,
        )
    } else {
        std::collections::BTreeMap::new()
    };

    // Apply --changed-lines filtering on streamed refusals and final-newline findings.
    let changed = source
        .changed
        .map(|file| render::changed_lines_stream(args, policy, &admission, &snippets, file));
    let mut other_count = changed.map_or(0, |c| c.other);
    if let (Some(file), Some((mode, Some(found)))) = (source.changed, &checks) {
        let touches = snippets
            .get(&found.span.start)
            .is_none_or(|sn| file.touches(sn.start_pos.line, sn.end_line));
        if !touches {
            checks = Some((*mode, None));
            other_count += 1;
        }
    }
    let file_finding = checks.as_ref().is_some_and(|(_, f)| f.is_some());

    // CRLF expansion check against policy Unit::Bytes max before publishing output.
    let mut crlf_over_max = false;
    if let (StreamAdmission::Pass(_), Some(ser)) = (&admission, serializer.as_ref())
        && args.crlf
        && let Some(max) = policy.limit(Unit::Bytes).max
        && ser.utf8_crlf_len() > max
    {
        crlf_over_max = true;
    }

    let mut status = match &admission {
        StreamAdmission::Pass(_) if args.require_unchanged && repair_total > 0 => Status::Changed,
        StreamAdmission::Pass(_) if crlf_over_max => Status::Refuse,
        StreamAdmission::Pass(_) => Status::Pass,
        StreamAdmission::Refuse(_)
            if changed.is_some_and(|c| c.reported == 0 && c.undecided.is_none()) =>
        {
            Status::ChangedLinesPass
        }
        StreamAdmission::Refuse(_) => Status::Refuse,
    };

    // Resolve review_note without extra work on clean files.
    let review_note = match &admission {
        StreamAdmission::Pass(_) if !crlf_over_max && want_pass_review => {
            if let Some(err) = pass_review_err {
                review_note_from_outcome(args, source, Err(err), DEFAULT_STREAM_STORAGE_BYTES)
            } else if let Some(rev) = pass_review.take() {
                review_note_from_outcome(args, source, rev.finish(), DEFAULT_STREAM_STORAGE_BYTES)
            } else if defer_pass_review {
                if pass_ascii_safe
                    && !pass_prev_cr
                    && pass_emitted_bytes <= args.stream_input_limit(true)
                {
                    None
                } else if need_late_pass_review || pass_prev_cr {
                    if repair_total == 0 {
                        let skip = if bom_detector.stripped { 3 } else { 0 };
                        review_note_stream_file_mode(
                            args,
                            policy.edition(),
                            source,
                            read_buf,
                            Medium::String,
                            skip,
                        )
                    } else {
                        review_note_replay_admitted(args, policy, source, stream_opts, read_buf)
                    }
                } else {
                    review_note_replay_admitted(args, policy, source, stream_opts, read_buf)
                }
            } else {
                None
            }
        }
        StreamAdmission::Refuse(refused)
            if refused.at() != text_policy::CheckPoint::Ingress
                && !args.quiet
                && (matches!(
                    args.format,
                    Format::Text | Format::Json | Format::Jsonl | Format::Sarif
                ) || args.report_bytes < render::MANDATORY_BOUND) =>
        {
            if source.stdin {
                if let Some(err) = refuse_review_stdin_err {
                    review_note_from_outcome(args, source, Err(err), DEFAULT_STREAM_STORAGE_BYTES)
                } else if let Some(rev) = refuse_review_stdin.take() {
                    review_note_from_outcome(
                        args,
                        source,
                        rev.finish(),
                        DEFAULT_STREAM_STORAGE_BYTES,
                    )
                } else {
                    None
                }
            } else {
                review_note_stream_file(args, policy.edition(), source, read_buf)
            }
        }
        _ => None,
    };

    if crlf_over_max {
        drop(serializer);
        status = Status::Refuse;
        // Report refusal clearly via text or JSON stop? Fall through with Refuse headline.
        let mut msg = format!(
            "CRLF line endings expand output past the {} byte limit",
            policy.limit(Unit::Bytes).max.unwrap_or(0)
        );
        if args.format == Format::Text {
            let line = format!(
                "{}: {}: refused ({msg})\n  nothing written\n",
                source.display,
                render::shown_label(label)
            );
            std::fmt::Write::write_str(out, &line).unwrap_or(());
        } else if args.format.json() {
            let line = format!(
                "{{\"schema\":{SCHEMA},\"operation\":\"admit\",\"edition\":\"{}\",\"outcome\":\"refuse\",\"exit\":1,\"error\":{{\"kind\":\"policy\",\"message\":\"{msg}\"}}}}\n",
                policy.edition().id()
            );
            std::fmt::Write::write_str(out, &line).unwrap_or(());
            msg.clear();
        } else {
            let _ = diagnostic::line(
                out,
                match args.format {
                    Format::Github => diagnostic::Style::Github,
                    Format::Sarif => diagnostic::Style::Sarif,
                    _ => diagnostic::Style::Text,
                },
                &source.display,
                "error",
                None,
                "limit:max",
                &msg,
            );
        }
        return Ok(Checked {
            status,
            file_finding,
            other: other_count,
            undecided: None,
            repaired: false,
            has_review_note: false,
        });
    }

    let mut written = render::Written::Nothing;
    if status == Status::Pass
        && args.writing != Writing::None
        && let Some(ser) = serializer.take()
    {
        let emitted = ser.emitted_bytes();
        let writer = ser.into_writer().map_err(|err| match err {
            write::StageError::Capacity(op) => Failure::Fatal(CliError::io(
                render::stop_reason_streaming(op, DEFAULT_STREAM_STORAGE_BYTES),
            )),
            write::StageError::Io(io_err) => Failure::Input(Problem::io(
                format_args!("cannot write output for {}", quote(source.path)),
                &io_err,
            )),
        })?;
        match &args.writing {
            Writing::None => {}
            Writing::Stdout => {
                let Some(stdout) = stdout else {
                    return Err(Failure::Fatal(CliError::io(
                        "internal error: missing standard output handle",
                    )));
                };
                let left = writer
                    .finish_stdout(stdout, read_buf)
                    .map_err(|problem| Failure::Fatal(problem.into()))?;
                if left {
                    return Err(Failure::Fatal(CliError::io("")));
                }
                if !args.quiet {
                    let mut line = format!("{}: {}: ", source.display, render::shown_label(label));
                    if file_finding {
                        line.push_str("final-newline check failed; ");
                        if repair_total == 0 {
                            line.push_str("nothing else to fix");
                        } else {
                            line.push_str(&format!(
                                "the policy repairs {repair_total} place{} (the output differs)",
                                render::s(repair_total)
                            ));
                        }
                    } else {
                        match repair_total {
                            0 if label == "No field restrictions" => line.push_str("valid UTF-8"),
                            0 => line.push_str("requirements met"),
                            n => line.push_str(&format!(
                                "accepted with {n} repair{} (the output differs)",
                                render::s(n)
                            )),
                        }
                        let _ = render::review_note(&mut line, review_note.as_ref());
                    }
                    let line = format!(
                        "{line} | wrote {emitted} byte{} to standard output{}",
                        render::s(emitted),
                        if args.crlf {
                            ", with each line ending written as CR LF"
                        } else {
                            ""
                        }
                    );
                    let rep = render::AdmissionReport {
                        source,
                        head_bytes: &head_bytes,
                        policy,
                        policy_json: Some(policy_json),
                        admission: render::AdmissionData::Stream(&admission),
                        checks: checks.as_ref(),
                        written: render::Written::Nothing,
                        snippets: &snippets,
                        stdin_large: source.stdin,
                        changed,
                        review: review_note.clone(),
                        whole: None,
                    };
                    let summary = render::write_summary(args, &line, &rep);
                    let _ = io::stderr().lock().write_all(summary.as_bytes());
                }
                return Ok(Checked {
                    status,
                    file_finding,
                    other: 0,
                    undecided: None,
                    repaired: false,
                    has_review_note: review_note.is_some(),
                });
            }
            Writing::File { path, .. } => {
                let bytes = writer
                    .finish_file()
                    .map_err(|problem| Failure::Fatal(problem.into()))?;
                written = render::Written::File(path, bytes);
            }
            Writing::InPlace => {
                let in_sha = input_hasher
                    .map(sha256::Sha256::finalize)
                    .unwrap_or([0; 32]);
                let replaced = writer
                    .finish_in_place(total_bytes, &in_sha, read_buf)
                    .map_err(Failure::Input)?;
                written = if replaced {
                    render::Written::Replaced(source.name, emitted, in_place_read_only)
                } else {
                    render::Written::Unchanged
                };
            }
        }
    } else {
        // Explicit drop guarantees no staged temp file survives a refusal or --require-unchanged.
        drop(serializer);
    }

    let has_review_note = review_note.is_some();
    let repaired = status == Status::Pass && repair_total > 0;
    let skip_render = discard_report(args)
        || (can_skip_clean_text(args, false)
            && status == Status::Pass
            && !file_finding
            && !repaired
            && !has_review_note);
    let status = if skip_render {
        status
    } else {
        let head = head.with_status(status);
        let rep = render::AdmissionReport {
            source,
            head_bytes: &head_bytes,
            policy,
            policy_json: Some(policy_json),
            admission: render::AdmissionData::Stream(&admission),
            checks: checks.as_ref(),
            written,
            snippets: &snippets,
            stdin_large: source.stdin,
            changed,
            review: review_note,
            whole: None,
        };
        render::admission(out, args, head, &rep)?
    };
    Ok(Checked {
        status,
        file_finding,
        other: other_count,
        undecided: changed
            .filter(|c| c.reported == 0)
            .and_then(|c| c.undecided),
        repaired: status == Status::Pass && repair_total > 0,
        has_review_note,
    })
}

/// Whole-buffer admission path (used for `clean` and for policy checks on inputs <= 64 KiB).
#[allow(clippy::too_many_arguments)]
fn run_admission_whole(
    out: &mut render::Output,
    args: &Args,
    label: &str,
    policy: &Policy,
    policy_json: &render::PolicyJsonCache,
    recipe: Option<&Recipe>,
    source: &Source<'_>,
    stdout: Option<&mut Stdout>,
    preloaded: Option<(&[u8], Option<write::Identity>)>,
) -> Result<Checked, Failure> {
    let operation = if recipe.is_some() { "clean" } else { "admit" };
    let mut utf16_args = None;
    let head = Head::labelled(operation, label, Status::Pass)
        .with_edition(policy.edition())
        .with_display(&source.display);
    let (input, identity): (std::borrow::Cow<'_, [u8]>, Option<write::Identity>) = match preloaded {
        Some((bytes, id)) => (std::borrow::Cow::Borrowed(bytes), id),
        None => match args.writing {
            Writing::InPlace => {
                let (bytes, identity) = write::read_in_place(source.path, input_cap(args.caps))
                    .map_err(Failure::Input)?;
                (std::borrow::Cow::Owned(bytes), Some(identity))
            }
            _ => {
                let (bytes, utf16) =
                    source.read(input_cap(args.caps), args.encoding == InputEncoding::Utf8)?;
                if let Some(encoding) = utf16 {
                    utf16_args = Some(Args {
                        encoding,
                        ..args.clone()
                    });
                }
                (std::borrow::Cow::Owned(bytes), None)
            }
        },
    };
    let args = utf16_args.as_ref().unwrap_or(args);
    let options = args.caps.with_diagnostic(args.detail || args.full_source);
    let stopped = |out: &mut render::Output, error: OperationError| {
        let status = stop(
            out,
            args,
            head,
            &source.paths(),
            source.measured(error),
            input.len(),
        )?;
        Ok(Checked {
            status,
            file_finding: false,
            other: 0,
            undecided: None,
            repaired: false,
            has_review_note: false,
        })
    };
    // --input-bytes bounds the input alone: a cleaning that grows the text is bounded by the
    // output and storage caps, so the cleaned text is checked under the output cap.
    if recipe.is_some() && admit(input.len(), args.caps).is_err() {
        return stopped(
            out,
            OperationError::InputTooLarge {
                limit: args.caps.input_bytes(),
                size: None,
            },
        );
    }
    let grown = options.with_input_bytes(options.input_bytes().max(options.output_bytes()));
    let cleaned_slot;
    let plain_slot;
    let crlf_refusal_slot;
    let written_bytes_slot;
    let (mut admission, cleaned) = match recipe
        .map(|recipe| transform::clean(recipe, policy, args.encoding.to_input(&input), &grown))
    {
        Some(Ok(result)) => {
            cleaned_slot = result;
            (cleaned_slot.admission(), Some(&cleaned_slot))
        }
        Some(Err(TransformError::Operation(error))) => return stopped(out, error),
        Some(Err(TransformError::Unavailable { operation })) => {
            let operation = recipe
                .and_then(|recipe| recipe.operations().get(operation))
                .map_or_else(String::new, ToString::to_string);
            return Err(Failure::Fatal(CliError::usage(format!(
                "clean: {operation} needs Unicode data this build lacks for edition {}",
                policy.edition().id()
            ))));
        }
        // Malformed input is refused at decoding, before any transform, as a policy check
        // refuses it.
        Some(Err(TransformError::InvalidEncoding(..))) | None => {
            match policy.admit(args.encoding.to_input(&input), &options) {
                Ok(admission) => {
                    plain_slot = admission;
                    (&plain_slot, None)
                }
                Err(error) => return stopped(out, error),
            }
        }
        Some(Err(error)) => return Err(Failure::Fatal(CliError::usage(error.to_string()))),
    };
    // The text the changes start from, and the bytes of the input before it.
    let decoded_slot;
    let (original, signature) = match (cleaned, admission) {
        (Some(cleaned), _) => {
            let transformed = cleaned.transformed();
            let signature = transformed
                .consumed_signature()
                .map_or(0, |range| range.end);
            (Some(transformed.original()), signature)
        }
        (None, Admission::Pass(accepted)) => {
            let signature = accepted.ingress().consumed_signature();
            let end = signature.as_ref().map_or(0, |range| range.end);
            if accepted.repairs().is_empty() {
                (Some(accepted.as_str()), end)
            } else if args.quiet && args.writing == Writing::None {
                (None, end)
            } else {
                decoded_slot = change_list::decode(args.encoding, &input, signature);
                (decoded_slot.as_deref(), end)
            }
        }
        (None, Admission::Refuse(_)) => (None, 0),
    };
    let empty_changes = recipe.is_none()
        && matches!(admission, Admission::Pass(accepted) if accepted.repairs().is_empty());
    let net: Option<Changes<'_>> = match (cleaned, admission, original) {
        (Some(cleaned), Admission::Pass(_), _) => {
            cleaned_changes(cleaned, &options).and_then(Result::ok)
        }
        (Some(cleaned), Admission::Refuse(_), _) => {
            proposed_changes(cleaned.transformed(), &options).ok()
        }
        (None, Admission::Pass(accepted), Some(original)) => {
            if accepted.repairs().is_empty() {
                None
            } else {
                changes(original, accepted, &options).ok()
            }
        }
        _ => None,
    };
    // Whether the accepted text differs from the input: by a repair, or for a cleaning by any
    // change.
    let differs = |accepted: &text_policy::Accepted<'_>| match cleaned {
        Some(_) => original.is_none_or(|original| original != accepted.as_str()),
        None => !accepted.repairs().is_empty(),
    };
    let changed = source
        .changed
        .map(|file| render::changed_lines(args, policy, admission, &input, file));
    let mut status = match admission {
        Admission::Pass(accepted) if args.require_unchanged && differs(accepted) => Status::Changed,
        Admission::Pass(_) => Status::Pass,
        Admission::Refuse(_)
            if changed
                .is_some_and(|changed| changed.reported == 0 && changed.undecided.is_none()) =>
        {
            Status::ChangedLinesPass
        }
        Admission::Refuse(_) => Status::Refuse,
    };
    // A policy decides alone, but reports say when the default review warns or did not finish,
    // so no pass or refusal hides warnings (such as U+FFFD alongside another refusal). A pass's
    // accepted text has its signature consumed, so it is reviewed as a string: a U+FEFF left at
    // its start is text. A refusal other than an encoding failure reviews the raw input as a
    // file, matching standalone `text-inspect FILE`.
    let mut review_note = match admission {
        Admission::Pass(accepted)
            if recipe.is_none()
                && (matches!(
                    args.format,
                    Format::Text | Format::Json | Format::Jsonl | Format::Sarif
                ) || args.report_bytes < render::MANDATORY_BOUND)
                && !args.quiet =>
        {
            let mut prev_cr = false;
            let safe_ascii = args.explicit_storage_bytes.is_none()
                && u64::try_from(accepted.as_str().len())
                    .is_ok_and(|n| n <= args.caps.input_bytes())
                && is_review_warning_free_ascii(accepted.as_str().as_bytes(), &mut prev_cr)
                && !prev_cr;
            if safe_ascii {
                None
            } else {
                review_note(
                    args,
                    policy.edition(),
                    source,
                    Input::str(accepted.as_str()),
                    accepted.as_str().len(),
                    Medium::String,
                )
            }
        }
        Admission::Refuse(refused)
            if recipe.is_none()
                && refused.at() != text_policy::CheckPoint::Ingress
                && (matches!(
                    args.format,
                    Format::Text | Format::Json | Format::Jsonl | Format::Sarif
                ) || args.report_bytes < render::MANDATORY_BOUND)
                && !args.quiet =>
        {
            review_note(
                args,
                policy.edition(),
                source,
                args.encoding.to_input(&input),
                input.len(),
                Medium::File,
            )
        }
        _ => None,
    };
    let mut checks = file_check(args, &input);
    let mut other = changed.map_or(0, |changed| changed.other);
    // On a change, a finding about how the file ends counts only on a changed line.
    if let (Some(file), Some((mode, Some(found)))) = (source.changed, &checks)
        && !render::LineFilter::new(file, args.encoding, &input).touches(Some(&found.span_usize()))
    {
        checks = Some((*mode, None));
        other += 1;
    }
    let file_finding = checks.as_ref().is_some_and(|(_, found)| found.is_some());
    let mut written = render::Written::Nothing;
    if status == Status::Pass
        && args.writing != Writing::None
        && let Admission::Pass(accepted) = admission
    {
        // The bytes written, which the output cap counts.
        written_bytes_slot = serialized(args, signature > 0, accepted.as_str());
        let written_bytes = &written_bytes_slot;
        if u64::try_from(written_bytes.len()).map_or(true, |len| len > args.caps.output_bytes()) {
            return stopped(
                out,
                OperationError::Capacity {
                    resource: text_policy::Resource::Output,
                    limit: args.caps.output_bytes(),
                },
            );
        }
        // Check the converted UTF-8 byte length against the policy's bytes maximum before
        // writing, reusing the policy's own limit refusal if CRLF expansion exceeds it.
        let mut crlf_refused = false;
        if args.crlf
            && args.writing != Writing::None
            && let Some(max) = policy.limit(Unit::Bytes).max
            && u64::try_from(crlf_utf8_len(accepted.as_str())).is_ok_and(|len| len > max)
        {
            let limit_policy = match PolicyBuilder::new(policy.edition())
                .repertoire(Repertoire::unrestricted())
                .bom(if signature > 0 {
                    BomMode::StripEncodedSignature
                } else {
                    BomMode::Text
                })
                .limit(Unit::Bytes, policy.limit(Unit::Bytes))
                .build()
            {
                Ok(policy) => policy,
                Err(error) => return Err(Failure::Fatal(CliError::usage(error.to_string()))),
            };
            let len = u64::try_from(written_bytes.len()).unwrap_or(u64::MAX);
            let limit_options = options
                .with_input_bytes(options.input_bytes().max(len))
                .with_output_bytes(options.output_bytes().max(len));
            match limit_policy.admit(args.encoding.to_input(written_bytes), &limit_options) {
                Ok(refused @ Admission::Refuse(_)) => {
                    crlf_refusal_slot = refused;
                    admission = &crlf_refusal_slot;
                    status = Status::Refuse;
                    review_note = None;
                    crlf_refused = true;
                }
                Ok(Admission::Pass(_)) => {}
                Err(error) => return stopped(out, error),
            }
        }
        let bytes = written_bytes.as_slice();
        if !crlf_refused {
            match &args.writing {
                Writing::None => {}
                Writing::Stdout => {
                    let Some(stdout) = stdout else {
                        return Err(Failure::Fatal(CliError::io(
                            "internal error: missing standard output handle",
                        )));
                    };
                    stdout.send(bytes)?;
                    if stdout.reader_left() {
                        // The accepted bytes were not delivered: an error, but the reader left, so
                        // quietly.
                        return Err(Failure::Fatal(CliError::io("")));
                    }
                    if !args.quiet {
                        let mut line =
                            format!("{}: {}: ", source.display, render::shown_label(label));
                        let repairs = accepted.repairs().len();
                        // A failed file check makes the exit status 1, so the line never reads as a
                        // pass.
                        if file_finding {
                            line.push_str("final-newline check failed; ");
                        }
                        // A cleaning's words are the report's, as -o gives them.
                        let changes = net.as_ref().map(Changes::len);
                        match (recipe.is_some(), file_finding) {
                            (true, false) => match changes {
                                Some(0) => {
                                    line.push_str("requirements met; the cleaning changes nothing")
                                }
                                Some(n) => line.push_str(&format!(
                                    "accepted after cleaning: {n} change{} (the output differs)",
                                    render::s(n)
                                )),
                                None => line.push_str("accepted after cleaning"),
                            },
                            (true, true) if changes == Some(0) => {
                                line.push_str("the cleaning changes nothing");
                            }
                            (true, true) => {
                                line.push_str("the cleaning leaves nothing else to fix")
                            }
                            (false, true) if repairs == 0 => line.push_str("nothing else to fix"),
                            (false, true) => line.push_str(&format!(
                                "the policy repairs {repairs} place{} (the output differs)",
                                render::s(repairs)
                            )),
                            (false, false) => {
                                let _ = render::pass_words(
                                    &mut line,
                                    label,
                                    u64::try_from(repairs).unwrap_or(u64::MAX),
                                );
                                let _ = render::review_note(&mut line, review_note.as_ref());
                            }
                        }
                        let line = format!(
                            "{line} | wrote {} byte{} to standard output{}",
                            bytes.len(),
                            render::s(bytes.len()),
                            if args.crlf {
                                ", with each line ending written as CR LF"
                            } else {
                                ""
                            }
                        );
                        // Standard output carries the accepted bytes, so the change lines that -o
                        // prints go to standard error with the headline.
                        let empty_snippets = std::collections::BTreeMap::new();
                        let report = render::AdmissionReport {
                            source,
                            head_bytes: &input,
                            policy,
                            policy_json: Some(policy_json),
                            admission: render::AdmissionData::Whole(admission),
                            checks: checks.as_ref(),
                            written: render::Written::Nothing,
                            snippets: &empty_snippets,
                            stdin_large: false,
                            changed: None,
                            review: review_note.clone(),
                            whole: Some(render::WholeContext {
                                input: &input,
                                recipe,
                                proposed: cleaned.map(|cleaned| cleaned.transformed()),
                                original,
                                signature,
                                changes: net.as_ref(),
                                empty_changes,
                                hint: None,
                            }),
                        };
                        let summary = render::write_summary(args, &line, &report);
                        let _ = io::stderr().lock().write_all(summary.as_bytes());
                    }
                    return Ok(Checked {
                        status,
                        file_finding,
                        other: 0,
                        undecided: None,
                        repaired: false,
                        has_review_note: review_note.is_some(),
                    });
                }
                Writing::File { path, overwrite } => {
                    write::to_file(path, bytes, *overwrite)
                        .map_err(|problem| Failure::Fatal(problem.into()))?;
                    written =
                        render::Written::File(path, u64::try_from(bytes.len()).unwrap_or(u64::MAX));
                }
                Writing::InPlace if bytes == input.as_ref() => {
                    written = render::Written::Unchanged;
                }
                Writing::InPlace => {
                    let identity =
                        identity.ok_or_else(|| CliError::io("lost the input's identity"))?;
                    // A read-only file is replaced too, keeping its mode, and the report says so.
                    let read_only = std::fs::metadata(source.path)
                        .is_ok_and(|metadata| metadata.permissions().readonly());
                    // Each input is replaced on its own: one that cannot be leaves the others.
                    write::in_place(source.path, &input, identity, bytes)
                        .map_err(Failure::Input)?;
                    written = render::Written::Replaced(
                        source.name,
                        u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                        read_only,
                    );
                }
            }
        }
    }
    let repaired = status == Status::Pass
        && matches!(admission, Admission::Pass(accepted) if differs(accepted));
    let has_review_note = review_note.is_some();
    let skip_render = discard_report(args)
        || (can_skip_clean_text(args, false)
            && status == Status::Pass
            && !file_finding
            && !repaired
            && !has_review_note);
    let status = if skip_render {
        status
    } else {
        let head = head.with_status(status);
        let hint = match admission {
            // The text report and each GitHub annotation and SARIF result give the hint, and
            // under a small report cap every format must know the text report's size.
            Admission::Refuse(refused)
                if matches!(args.format, Format::Text | Format::Github | Format::Sarif)
                    || args.report_bytes < render::MANDATORY_BOUND =>
            {
                suggest(args, policy, refused, source, &input, recipe)
            }
            _ => None,
        };
        let empty_snippets = std::collections::BTreeMap::new();
        let report = render::AdmissionReport {
            source,
            head_bytes: &input,
            policy,
            policy_json: Some(policy_json),
            admission: render::AdmissionData::Whole(admission),
            checks: checks.as_ref(),
            written,
            snippets: &empty_snippets,
            stdin_large: false,
            changed,
            review: review_note,
            whole: Some(render::WholeContext {
                input: &input,
                recipe,
                proposed: cleaned.map(|cleaned| cleaned.transformed()),
                original,
                signature,
                changes: net.as_ref(),
                empty_changes,
                hint: hint.as_ref(),
            }),
        };
        render::admission(out, args, head, &report)?
    };
    Ok(Checked {
        status,
        file_finding,
        other,
        undecided: changed
            .filter(|changed| changed.reported == 0)
            .and_then(|changed| changed.undecided),
        repaired,
        has_review_note,
    })
}

/// What the default review of `input`, `len` bytes long, says for a headline: how many places it
/// warns about, with the command that shows them, or why it did not finish; nothing when it warns
/// about none.
fn review_note(
    args: &Args,
    edition: Edition,
    source: &Source<'_>,
    input: Input<'_>,
    len: usize,
    medium: Medium,
) -> Option<render::ReviewNote> {
    let request = match ReviewRequest::new(edition, medium) {
        Ok(request) => request.shown(0),
        Err(error) => return Some(render::ReviewNote::Unfinished(error.to_string())),
    };
    let found = match review(input, &request, &args.caps) {
        Ok(ReviewOutcome::Complete(found)) => found,
        Ok(ReviewOutcome::InvalidEncoding(..)) => {
            return Some(render::ReviewNote::Unfinished(
                "the text is not valid in its encoding".to_owned(),
            ));
        }
        Err(error) => {
            return Some(render::ReviewNote::Unfinished(render::stop_reason(
                error, len,
            )));
        }
    };
    let warnings = found.warnings();
    if warnings == 0 {
        return None;
    }
    let mut reasons: Vec<(&'static str, u64)> = found
        .reason_counts()
        .filter(|(reason, _)| reason.class().is_warning())
        .map(|(reason, count)| (reason.id(), count))
        .collect();
    reasons.sort_unstable_by_key(|&(id, _)| id);
    let mut words: Vec<Vec<u8>> = vec![b"text-inspect".to_vec()];
    words.extend(args.input_words());
    words.push(source.command_path());
    let words: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    Some(render::ReviewNote::Warns {
        warnings,
        reasons,
        command: change_list::shell_line(&words),
    })
}

/// What `-o`, `--write` and `--in-place` write: the accepted `text` in the input's encoding,
/// after the signature the policy read as the input's encoding when `signature` says it had one,
/// since a signature is encoding, not text, with each line ending as CR LF under
/// `--line-endings crlf`. A file the policy accepts unchanged is written as it was.
fn serialized(args: &Args, signature: bool, text: &str) -> Vec<u8> {
    let mut whole = String::with_capacity(text.len() + 3);
    if signature {
        whole.push('\u{FEFF}');
    }
    if args.crlf {
        with_crlf(&mut whole, text);
    } else {
        whole.push_str(text);
    }
    match args.encoding {
        InputEncoding::Utf8 => whole.into_bytes(),
        InputEncoding::Utf16Le => whole.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        InputEncoding::Utf16Be => whole.encode_utf16().flat_map(u16::to_be_bytes).collect(),
    }
}

/// The UTF-8 byte length of `text` after [`with_crlf`] writes each LF not following a CR as CR LF.
fn crlf_utf8_len(text: &str) -> usize {
    let mut added = 0usize;
    let mut previous = b'\0';
    for &byte in text.as_bytes() {
        if byte == b'\n' && previous != b'\r' {
            added += 1;
        }
        previous = byte;
    }
    text.len().saturating_add(added)
}

/// `text` onto `out` with each LF that does not follow a CR written as CR LF: a serialization
/// after acceptance, which changes nothing else.
fn with_crlf(out: &mut String, text: &str) {
    out.reserve(text.len() / 16);
    let mut previous = '\0';
    for c in text.chars() {
        if c == '\n' && previous != '\r' {
            out.push('\r');
        }
        out.push(c);
        previous = c;
    }
}

/// The next step a refusal suggests, from the library's suggestion: a command to run as it
/// stands, a cleaning preview or a check that reads a leading U+FEFF as the file's signature,
/// with what the suggestion says about it, and the cases to judge by hand. After a refused
/// cleaning, `prior` holds its recipe, and the command keeps its transforms, as typed, before the
/// ones it adds.
fn suggest(
    args: &Args,
    policy: &Policy,
    refused: &text_policy::Refused,
    source: &Source<'_>,
    input: &[u8],
    prior: Option<&Recipe>,
) -> Option<render::Hint> {
    let suggestion = transform::suggest_cleaning(
        policy,
        args.encoding.to_input(input),
        refused,
        prior,
        &args.caps,
    )
    .ok()?;
    if suggestion.is_empty() && !matches!(suggestion.trial(), Trial::Unchecked(_)) {
        return None;
    }
    let edition = policy.edition();
    let repairs = suggestion.repairs();
    let runs =
        suggestion.recipe().is_some() || suggestion.ingress().is_some() || !repairs.is_empty();
    let check_only = suggestion.recipe().is_none() && prior.is_none() && repairs.is_empty();
    // The policy options as given, with --bom changed when the suggestion reads the signature
    // and each rule the suggestion repairs set to repair.
    let policy_words = || {
        let mut words: Vec<Vec<u8>> = Vec::new();
        let mut given = args.policy_args.iter();
        while let Some(arg) = given.next() {
            let replaced = if arg == "--bom" {
                suggestion.ingress().is_some()
            } else if arg == "--reject" || arg == "--repair" || arg == "--permit" {
                given.clone().next().is_some_and(|value| {
                    value
                        .to_str()
                        .and_then(RuleId::resolve)
                        .is_some_and(|rule| repairs.contains(&rule))
                })
            } else {
                false
            };
            if replaced {
                given.next();
                continue;
            }
            words.push(arg.as_encoded_bytes().to_vec());
        }
        if suggestion.ingress() == Some(BomMode::StripEncodedSignature) {
            words.extend([b"--bom".to_vec(), b"strip".to_vec()]);
        }
        for rule in repairs {
            words.extend([b"--repair".to_vec(), rule.family().as_bytes().to_vec()]);
        }
        words
    };
    let command = runs.then(|| {
        let mut words: Vec<Vec<u8>> = vec![b"text-inspect".to_vec()];
        if !check_only {
            words.push(b"clean".to_vec());
        }
        words.extend(policy_words());
        // The input options, so the command reads the input as the check did.
        words.extend(args.input_words());
        if prior.is_some() {
            for label in &args.transform_labels {
                match label.split_once(' ') {
                    Some((option, value)) => {
                        words.extend([option.as_bytes().to_vec(), value.as_bytes().to_vec()]);
                    }
                    None => words.push(label.as_bytes().to_vec()),
                }
            }
        }
        for operation in suggestion.added() {
            words.extend(
                change_list::options(operation)
                    .into_iter()
                    .map(String::into_bytes),
            );
        }
        words.push(source.command_path());
        let words: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
        change_list::shell_line(&words)
    });
    // Where each control inside a line first stands in the input; after a cleaning its places
    // are in the proposed text, which the report does not locate.
    let signature = refused.ingress().consumed_signature();
    let decoded = change_list::decode(args.encoding, input, signature.clone());
    let in_line = suggestion
        .in_line()
        .iter()
        .map(|found| {
            let at = match (&decoded, prior) {
                (Some(decoded), None) => Some(change_list::input_offset(
                    args.encoding,
                    signature.as_ref().map_or(0, |range| range.end),
                    decoded,
                    found.first().start,
                )),
                _ => None,
            };
            (found.scalar(), at, found.count(), found.example())
        })
        .collect();
    let code_page_choices = suggestion
        .code_page_choices()
        .iter()
        .map(|choice| {
            let command = (!choice.mappings().is_empty()).then(|| {
                let mut words: Vec<Vec<u8>> = vec![b"text-inspect".to_vec(), b"clean".to_vec()];
                words.extend(policy_words());
                words.extend(args.input_words());
                if prior.is_some() {
                    for label in &args.transform_labels {
                        match label.split_once(' ') {
                            Some((option, value)) => {
                                words.extend([
                                    option.as_bytes().to_vec(),
                                    value.as_bytes().to_vec(),
                                ]);
                            }
                            None => words.push(label.as_bytes().to_vec()),
                        }
                    }
                }
                for operation in suggestion.added() {
                    words.extend(
                        change_list::options(operation)
                            .into_iter()
                            .map(String::into_bytes),
                    );
                }
                for &(from, to) in choice.mappings() {
                    words.push(b"--replace".to_vec());
                    words.push(
                        format!("U+{:04X}=U+{:04X}", u32::from(from), u32::from(to)).into_bytes(),
                    );
                }
                words.push(source.command_path());
                let words: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
                change_list::shell_line(&words)
            });
            (choice.clone(), command)
        })
        .collect();
    Some(render::Hint {
        command,
        piped: source.piped(),
        nfkc: suggestion.added().contains(&transform::Operation::Nfkc),
        check_only,
        in_line,
        spelled: suggestion.spelled().to_vec(),
        repairs: repairs.to_vec(),
        manual: suggestion.manual().to_vec(),
        code_page_choices,
        remains: match suggestion.trial() {
            Trial::Nothing | Trial::Accepted => Some(Vec::new()),
            Trial::Refused(still) => Some(render::still_refused(edition, still)),
            _ => None,
        },
        unchecked: matches!(suggestion.trial(), Trial::Unchecked(_)),
    })
}

/// Review what in `file` deserves attention: `review` over the file as it is.
/// Inputs <= 64 KiB use the whole-buffer report; inputs > 64 KiB stream in constant memory.
fn run_review(
    out: &mut render::Output,
    args: &Args,
    source: &Source<'_>,
    edition: Edition,
    read_buf: &mut Vec<u8>,
) -> Result<Checked, Failure> {
    let head = Head::file("inspect", Status::Clear)
        .with_edition(edition)
        .with_display(&source.display);
    let input_limit = args.stream_input_limit(true);
    let mut opened = open_and_read_first(
        source,
        input_limit,
        false,
        args.encoding == InputEncoding::Utf8,
        read_buf,
    )?;
    let mut utf16_args = None;
    let args = opened.args(args, &mut utf16_args);
    if opened.over_limit {
        let status = stop_streaming(
            out,
            args,
            head,
            &source.paths(),
            source.measured(OperationError::InputTooLarge {
                limit: input_limit,
                size: None,
            }),
        )?;
        return Ok(Checked {
            status,
            file_finding: false,
            other: 0,
            undecided: None,
            repaired: false,
            has_review_note: false,
        });
    }
    let request = ReviewRequest::new(edition, Medium::File)
        .map_err(|error| CliError::usage(error.to_string()))?
        .shown(args.findings_cap);
    if opened.hit_eof {
        let input = read_buf.get(..opened.first_len).unwrap_or(&[]);
        let checks = file_check(args, input);
        let file_finding = checks.as_ref().is_some_and(|(_, found)| found.is_some());
        let (lines, has_line_break) = if args.format == Format::Text && !args.quiet {
            let mut line_stats = StreamLineStats::new(args.encoding);
            line_stats.feed(input);
            line_stats.finish()
        } else {
            (0, false)
        };
        let empty_snippets = std::collections::BTreeMap::new();
        let opts = args.review_stream_options();
        let status = match review(args.encoding.to_input(input), &request, &opts) {
            Ok(ReviewOutcome::Complete(review)) => {
                let status = match review.outcome() {
                    text_policy::inspection::review::Outcome::Clear => Status::Clear,
                    _ => Status::Attention,
                };
                if discard_report(args)
                    || (can_skip_clean_text(args, false)
                        && status == Status::Clear
                        && !file_finding)
                {
                    status
                } else {
                    let report = render::ReviewReport {
                        source,
                        full_input: Some(input),
                        head_bytes: input,
                        lines,
                        has_line_break,
                        request: &request,
                        result: Ok(&review),
                        checks: checks.as_ref(),
                        snippets: &empty_snippets,
                        stdin_large: false,
                    };
                    render::review(out, args, head.with_status(status), &report)?
                }
            }
            Ok(ReviewOutcome::InvalidEncoding(failure, ingress)) => {
                if discard_report(args) {
                    Status::Invalid
                } else {
                    let report = render::ReviewReport {
                        source,
                        full_input: Some(input),
                        head_bytes: input,
                        lines,
                        has_line_break,
                        request: &request,
                        result: Err((&failure, ingress)),
                        checks: checks.as_ref(),
                        snippets: &empty_snippets,
                        stdin_large: false,
                    };
                    render::review(out, args, head.with_status(Status::Invalid), &report)?
                }
            }
            Err(error) => {
                return Ok(Checked {
                    status: stop_streaming(
                        out,
                        args,
                        head,
                        &source.paths(),
                        source.measured(error),
                    )?,
                    file_finding: false,
                    other: 0,
                    undecided: None,
                    repaired: false,
                    has_review_note: false,
                });
            }
        };
        return Ok(Checked {
            status,
            file_finding,
            other: 0,
            undecided: None,
            repaired: false,
            has_review_note: false,
        });
    }

    // Streaming path (> 64 KiB).
    let head_len = opened.first_len.min(HEAD_PREFIX_BYTES);
    let head_bytes = read_buf.get(..head_len).unwrap_or(&[]).to_vec();
    let opts = args.review_stream_options();
    let mut rev = ReviewStream::new(request, args.encoding.to_stream_encoding(), opts);
    let mut end_scanner = args
        .final_newline
        .map(|_| final_newline::FinalNewlineScanner::new(args.encoding));
    let mut line_stats =
        (args.format == Format::Text && !args.quiet).then(|| StreamLineStats::new(args.encoding));
    let mut chunk_len = opened.first_len;
    let mut total = 0u64;
    let mut first = true;
    let mut feed_err: Option<OperationError> = None;
    loop {
        if !first {
            chunk_len = read_next_chunk(&mut opened.reader, source, read_buf)?;
            if chunk_len == 0 {
                break;
            }
        }
        first = false;
        let chunk = read_buf.get(..chunk_len).unwrap_or(&[]);
        let next = total.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if next > input_limit {
            feed_err = Some(OperationError::InputTooLarge {
                limit: input_limit,
                size: None,
            });
            break;
        }
        total = next;
        if let Some(scanner) = end_scanner.as_mut() {
            scanner.feed(chunk);
        }
        if let Some(stats) = line_stats.as_mut() {
            stats.feed(chunk);
        }
        if let Err(err) = rev.feed(chunk) {
            feed_err = Some(err);
            break;
        }
    }
    let outcome = match feed_err {
        Some(err) => Err(err),
        None => rev.finish(),
    };
    let checks = args
        .final_newline
        .zip(end_scanner)
        .map(|(mode, scanner)| (mode, scanner.finish(mode)));
    let file_finding = checks.as_ref().is_some_and(|(_, f)| f.is_some());
    let (lines, has_line_break) = line_stats.map_or((0, false), StreamLineStats::finish);
    let status = match outcome {
        Ok(ReviewOutcome::Complete(review)) => {
            let status = match review.outcome() {
                text_policy::inspection::review::Outcome::Clear => Status::Clear,
                _ => Status::Attention,
            };
            if discard_report(args)
                || (can_skip_clean_text(args, false) && status == Status::Clear && !file_finding)
            {
                status
            } else {
                let mut targets = Vec::new();
                let mut marked = Vec::new();
                let mut after_starts = Vec::new();
                let want_excerpt = args.detail && args.format == Format::Text;
                if want_excerpt {
                    for loc in review.locations().items() {
                        let r = loc.location();
                        let range = (r.start as u64)..(r.end as u64);
                        if loc.reason()
                            == text_policy::inspection::review::Reason::DirectionOverride
                        {
                            after_starts.push(range.start);
                        }
                        marked.push(range.clone());
                        targets.push(range);
                    }
                }
                if let Some((_, Some(found))) = &checks {
                    targets.push(found.span.clone());
                    if !found.span.is_empty() {
                        marked.push(found.span.clone());
                    }
                }
                let snippets = if !source.stdin
                    && !targets.is_empty()
                    && (!discard_report(args) || source.changed.is_some())
                {
                    let shown_mode = match args.format {
                        Format::Github | Format::Sarif => shown::Shown::BROWSER,
                        _ => shown::Shown {
                            raw: args.raw_unicode,
                        },
                    };
                    diagnostic::resolve_snippets(
                        source.path,
                        args.encoding,
                        &targets,
                        &marked,
                        want_excerpt,
                        &after_starts,
                        shown_mode,
                        read_buf,
                    )
                } else {
                    std::collections::BTreeMap::new()
                };
                let rep = render::ReviewReport {
                    source,
                    full_input: None,
                    head_bytes: &head_bytes,
                    lines,
                    has_line_break,
                    request: &request,
                    result: Ok(&review),
                    checks: checks.as_ref(),
                    snippets: &snippets,
                    stdin_large: source.stdin,
                };
                render::review(out, args, head.with_status(status), &rep)?
            }
        }
        Ok(ReviewOutcome::InvalidEncoding(failure, ingress)) => {
            if discard_report(args) {
                Status::Invalid
            } else {
                let mut targets = Vec::new();
                let mut marked = Vec::new();
                let fail_range = (failure.location().start as u64)..(failure.location().end as u64);
                targets.push(fail_range.clone());
                marked.push(fail_range);
                if let Some((_, Some(found))) = &checks {
                    targets.push(found.span.clone());
                }
                let snippets = if !source.stdin {
                    diagnostic::resolve_snippets(
                        source.path,
                        args.encoding,
                        &targets,
                        &marked,
                        args.detail && args.format == Format::Text,
                        &[],
                        shown::Shown {
                            raw: args.raw_unicode,
                        },
                        read_buf,
                    )
                } else {
                    std::collections::BTreeMap::new()
                };
                let rep = render::ReviewReport {
                    source,
                    full_input: None,
                    head_bytes: &head_bytes,
                    lines,
                    has_line_break,
                    request: &request,
                    result: Err((&failure, ingress)),
                    checks: checks.as_ref(),
                    snippets: &snippets,
                    stdin_large: source.stdin,
                };
                render::review(out, args, head.with_status(Status::Invalid), &rep)?
            }
        }
        Err(error) => {
            return Ok(Checked {
                status: stop_streaming(out, args, head, &source.paths(), source.measured(error))?,
                file_finding: false,
                other: 0,
                undecided: None,
                repaired: false,
                has_review_note: false,
            });
        }
    };
    Ok(Checked {
        status,
        file_finding,
        other: 0,
        undecided: None,
        repaired: false,
        has_review_note: false,
    })
}

/// Check that `file` is valid in its encoding and count it via [`MeasureStream`] in reused 64 KiB
/// buffers.
fn run_measure(
    out: &mut render::Output,
    args: &Args,
    source: &Source<'_>,
    edition: Edition,
    read_buf: &mut Vec<u8>,
) -> Result<Status, Failure> {
    let head = Head::plain("measure", Status::Pass)
        .with_edition(edition)
        .with_display(&source.display);
    let input_limit = args.stream_input_limit(false);
    let mut opened = open_and_read_first(
        source,
        input_limit,
        false,
        args.encoding == InputEncoding::Utf8,
        read_buf,
    )?;
    let mut utf16_args = None;
    let args = opened.args(args, &mut utf16_args);
    if opened.over_limit {
        return stop_streaming(
            out,
            args,
            head,
            &source.paths(),
            source.measured(OperationError::InputTooLarge {
                limit: input_limit,
                size: None,
            }),
        );
    }
    let encoding = args.encoding.to_stream_encoding();
    if opened.hit_eof {
        let input = read_buf.get(..opened.first_len).unwrap_or(&[]);
        let mut measurer = MeasureStream::new(edition, encoding, BomMode::Text);
        let result = measurer.feed(input).and_then(|()| measurer.finish());
        let empty_snippets = std::collections::BTreeMap::new();
        return match result {
            Ok(counts) => {
                if discard_report(args) {
                    return Ok(Status::Pass);
                }
                let rep = render::MeasureReport {
                    edition,
                    source,
                    input_len: u64::try_from(input.len()).unwrap_or(u64::MAX),
                    full_input: Some(input),
                    head_bytes: input,
                    result: Ok(&counts),
                    snippets: &empty_snippets,
                };
                Ok(render::measure(out, args, head, &rep)?)
            }
            Err(failure) => {
                if discard_report(args) {
                    return Ok(Status::Invalid);
                }
                let head = head.with_status(Status::Invalid);
                let rep = render::MeasureReport {
                    edition,
                    source,
                    input_len: u64::try_from(input.len()).unwrap_or(u64::MAX),
                    full_input: Some(input),
                    head_bytes: input,
                    result: Err((&failure, None)),
                    snippets: &empty_snippets,
                };
                Ok(render::measure(out, args, head, &rep)?)
            }
        };
    }

    // Streaming path (> 64 KiB).
    let head_len = opened.first_len.min(HEAD_PREFIX_BYTES);
    let head_bytes = read_buf.get(..head_len).unwrap_or(&[]).to_vec();
    let mut measurer = MeasureStream::new(edition, encoding, BomMode::Text);
    let mut stdin_tracker = source
        .stdin
        .then(|| diagnostic::StdinLineTracker::new(args.encoding));
    let mut chunk_len = opened.first_len;
    let mut total = 0u64;
    let mut first = true;
    let mut enc_err = None;
    loop {
        if !first {
            chunk_len = read_next_chunk(&mut opened.reader, source, read_buf)?;
            if chunk_len == 0 {
                break;
            }
        }
        first = false;
        let chunk = read_buf.get(..chunk_len).unwrap_or(&[]);
        let next = total.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if next > input_limit {
            return stop_streaming(
                out,
                args,
                head,
                &source.paths(),
                source.measured(OperationError::InputTooLarge {
                    limit: input_limit,
                    size: None,
                }),
            );
        }
        match measurer.feed(chunk) {
            Ok(()) => {
                if let Some(tracker) = stdin_tracker.as_mut() {
                    tracker.feed_up_to(chunk);
                }
                total = next;
            }
            Err(failure) => {
                if let Some(tracker) = stdin_tracker.as_mut() {
                    let rel = usize::try_from(failure.start().saturating_sub(total)).unwrap_or(0);
                    tracker.feed_up_to(chunk.get(..rel).unwrap_or(&[]));
                }
                enc_err = Some(failure);
                break;
            }
        }
    }
    let result = match enc_err {
        Some(failure) => Err(failure),
        None => measurer.finish(),
    };
    match result {
        Ok(counts) => {
            if discard_report(args) {
                return Ok(Status::Pass);
            }
            let empty_snippets = std::collections::BTreeMap::new();
            let rep = render::MeasureReport {
                edition,
                source,
                input_len: total,
                full_input: None,
                head_bytes: &head_bytes,
                result: Ok(&counts),
                snippets: &empty_snippets,
            };
            Ok(render::measure(out, args, head, &rep)?)
        }
        Err(failure) => {
            if discard_report(args) {
                return Ok(Status::Invalid);
            }
            let range = failure.range();
            let snippets = if !source.stdin {
                diagnostic::resolve_snippets(
                    source.path,
                    args.encoding,
                    std::slice::from_ref(&range),
                    std::slice::from_ref(&range),
                    args.detail && args.format == Format::Text,
                    &[],
                    shown::Shown {
                        raw: args.raw_unicode,
                    },
                    read_buf,
                )
            } else {
                std::collections::BTreeMap::new()
            };
            let pos = stdin_tracker.map(|t| t.position());
            let head = head.with_status(Status::Invalid);
            let rep = render::MeasureReport {
                edition,
                source,
                input_len: total,
                full_input: None,
                head_bytes: &head_bytes,
                result: Err((&failure, pos)),
                snippets: &snippets,
            };
            Ok(render::measure(out, args, head, &rep)?)
        }
    }
}

/// Check what `file` can do to a terminal.
fn run_target(
    out: &mut render::Output,
    args: &Args,
    source: &Source<'_>,
    direction: terminal::Direction,
    edition: Edition,
) -> Result<Checked, Failure> {
    let head = Head::labelled("target", direction.id(), Status::Pass)
        .with_edition(edition)
        .with_display(&source.display);
    // A terminal reads bytes, not decoded text, so the probe gives no encoding here.
    let (bytes, _) = source.read(input_cap(args.caps), false)?;
    match admit(bytes.len(), args.caps) {
        Ok(()) => {
            let check = terminal::check(direction, edition, &bytes, args.findings_cap);
            let head = head.with_status(check.status);
            let review = (direction.id() == "terminal-paste"
                && check.status == Status::Pass
                && args.format == Format::Text)
                .then(|| {
                    review_note(
                        args,
                        edition,
                        source,
                        Input::utf8_bytes(&bytes),
                        bytes.len(),
                        Medium::File,
                    )
                })
                .flatten();
            let has_review_note = review.is_some();
            let status = render::terminal(
                out,
                args,
                head,
                edition,
                source,
                &bytes,
                &check,
                review.as_ref(),
            )?;
            Ok(Checked {
                status,
                file_finding: false,
                other: 0,
                undecided: None,
                repaired: false,
                has_review_note,
            })
        }
        Err(error) => {
            let status = stop(
                out,
                args,
                head,
                &source.paths(),
                source.measured(error),
                bytes.len(),
            )?;
            Ok(Checked {
                status,
                file_finding: false,
                other: 0,
                undecided: None,
                repaired: false,
                has_review_note: false,
            })
        }
    }
}

/// Run `check` over one input into `out`. Callers must set `shown::use_edition` once per batch
/// or worker thread before calling `run_one`.
fn run_one(
    out: &mut render::Output,
    args: &Args,
    check: &Check,
    source: &Source<'_>,
    stdout: Option<&mut Stdout>,
    read_buf: &mut Vec<u8>,
) -> Result<Checked, Failure> {
    let plain = |status| Checked {
        status,
        file_finding: false,
        other: 0,
        undecided: None,
        repaired: false,
        has_review_note: false,
    };
    if let Some(file) = source.changed {
        compare_with_diff(source.path, file)?;
    }
    let checked = match check {
        Check::Inspect(edition) => run_review(out, args, source, *edition, read_buf),
        Check::Measure(edition) => run_measure(out, args, source, *edition, read_buf).map(plain),
        Check::Policy {
            policy,
            label,
            recipe,
            json_cache,
            paths,
        } => {
            let (label, policy, json_cache) = match path_policy(paths, source.name) {
                None => (label, policy, json_cache),
                Some(line) => match &line.checked {
                    Some(checked) => (&line.label, &checked.policy, &checked.json_cache),
                    None => {
                        let pattern = String::from_utf8_lossy(&line.pattern);
                        return Err(Failure::Skipped(format!(
                            "left out by {} ({pattern} skip)",
                            line.label
                        )));
                    }
                },
            };
            // A name is text a reviewer reads too: a new one is checked under the policy that
            // judges the file. A diff's file keeps an old name unjudged, as it does old lines.
            if recipe.is_none()
                && !source.piped()
                && source.changed.is_none_or(|file| file.new_name)
                && let Some(why) = render::name_refusal(policy, source.name.as_encoded_bytes())
            {
                return Err(Failure::Name(format!(
                    "{}: refused: {why}",
                    render::shown_label(label)
                )));
            }
            run_admission(
                out,
                args,
                label,
                policy,
                json_cache,
                recipe.as_deref(),
                source,
                stdout,
                read_buf,
            )
        }
        Check::Target(direction, edition) => run_target(out, args, source, *direction, *edition),
    }?;
    if let Some(why) = source.changed.and_then(|file| file.whole.as_deref()) {
        render::whole_note(out, args, source, why);
    }
    Ok(checked)
}

/// With `--changed-lines`, whether `path` holds on each added line what the diff adds there,
/// so the check judges the change the diff describes: a file edited after the diff, or a
/// checkout of another commit, such as the base, is refused before any finding is reported.
fn compare_with_diff(path: &OsStr, file: &changed_lines::ChangedFile) -> Result<(), Failure> {
    if file.left_out.is_some() || file.added.is_empty() {
        return Ok(());
    }
    // What cannot be opened as a regular file is reported by the read that follows.
    let Ok(opened) = File::open(path) else {
        return Ok(());
    };
    if !opened.metadata().is_ok_and(|meta| meta.is_file())
        || std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Ok(());
    }
    match file.differs(opened) {
        Ok(Some(line)) => Err(Failure::Input(Problem::plain(format!(
            "{} differs from the diff's result at line {line}, so the check would judge other \
             text than the change; check out the diff's head commit, with no edits after it",
            quote(path)
        )))),
        _ => Ok(()),
    }
}

/// The exit status of a batch: the first present of 2, 4, 3, 1 and 0.
#[derive(Default)]
struct Tally {
    inputs: u64,
    /// Each outcome and how many inputs had it, in order of first appearance.
    outcomes: Vec<(&'static str, u64)>,
    file_findings: u64,
    exit: Option<u8>,
    /// With `--changed-lines`, the places left out because they are on other lines, the inputs
    /// that had any, and their paths, for the command that checks them whole.
    other_places: u64,
    other_inputs: u64,
    other_paths: Vec<Vec<u8>>,
    /// The inputs that passed only with repairs, so the accepted text differs from them.
    repaired: u64,
    /// The findings `--format github` annotated, so a reader of the summary can tell when a
    /// viewer shows only some of them.
    annotations: u64,
    /// The inputs a list or a diff named that do not exist.
    missing: u64,
    /// With `--changed-lines`, whether the diff was empty, which the summary says.
    diff_empty: bool,
    /// The rule IDs a SARIF log's results name, and the bytes the log has written.
    sarif_rules: Vec<String>,
    sarif_bytes: usize,
    /// Each input that did not pass, with its outcome in words and, for an input not checked or
    /// a check that may be incomplete, why: what the summary of `--format github` names.
    named: Vec<(&'static str, String, Option<String>)>,
}

impl Tally {
    const PRECEDENCE: [u8; 5] = [2, 4, 3, 1, 0];

    fn rank(exit: u8) -> usize {
        Self::PRECEDENCE
            .iter()
            .position(|&code| code == exit)
            .unwrap_or(0)
    }

    fn add(&mut self, outcome: &'static str, exit: u8, file_finding: bool) {
        self.inputs += 1;
        self.file_findings += u64::from(file_finding);
        match self.outcomes.iter_mut().find(|(id, _)| *id == outcome) {
            Some((_, count)) => *count += 1,
            None => self.outcomes.push((outcome, 1)),
        }
        self.exit = Some(match self.exit {
            Some(current) if Self::rank(current) <= Self::rank(exit) => current,
            _ => exit,
        });
    }

    fn exit(&self) -> u8 {
        self.exit.unwrap_or(0)
    }
}

/// Each path of the inputs, in order: the paths given, then the entries of the list, read as
/// they are needed so a long list is never held whole.
struct Paths<'a> {
    given: std::slice::Iter<'a, OsString>,
    list: Option<(Box<dyn BufRead + Send>, u8, OsString)>,
}

impl<'a> Paths<'a> {
    fn open(inputs: &'a Inputs) -> Result<Self, CliError> {
        let list = match &inputs.list {
            None => None,
            Some((path, null)) => {
                let reader: Box<dyn BufRead + Send> = if path == "-" {
                    Box::new(BufReader::new(io::stdin()))
                } else {
                    Box::new(BufReader::new(File::open(path).map_err(|error| {
                        CliError::from(Problem::io(
                            format_args!("cannot read --files-from {}", quote(path)),
                            &error,
                        ))
                    })?))
                };
                Some((reader, if *null { 0 } else { b'\n' }, path.clone()))
            }
        };
        Ok(Self {
            given: inputs.paths.iter(),
            list,
        })
    }

    fn next(&mut self) -> Option<Result<(OsString, bool), CliError>> {
        if let Some(path) = self.given.next() {
            return Some(Ok((path.clone(), false)));
        }
        let mut entry = Vec::new();
        match self.next_list_entry_into(&mut entry)? {
            Ok(()) => Some(entry_path(entry).map(|path| (path, true)).map_err(|entry| {
                let name = self
                    .list
                    .as_ref()
                    .map_or(OsStr::new(""), |(_, _, n)| n.as_os_str());
                CliError::usage(format!(
                    "--files-from {}: the entry {} is not UTF-8, which this platform's paths need",
                    quote(name),
                    text_policy::escape(&entry)
                ))
            })),
            Err(err) => Some(Err(err)),
        }
    }

    fn next_list_entry_into(&mut self, entry: &mut Vec<u8>) -> Option<Result<(), CliError>> {
        let (reader, separator, name) = self.list.as_mut()?;
        entry.clear();
        let limit = u64::try_from(LIST_ENTRY_BYTES + 1).unwrap_or(u64::MAX);
        // An empty entry, such as a blank line, names no file and is passed over.
        while entry.is_empty() {
            match reader.by_ref().take(limit).read_until(*separator, entry) {
                Ok(0) => return None,
                Ok(_) => {
                    if entry.last() == Some(separator) {
                        entry.pop();
                        // A line of a list made on Windows ends in CR LF.
                        if *separator == b'\n' && entry.last() == Some(&b'\r') {
                            entry.pop();
                        }
                    } else if entry.len() > LIST_ENTRY_BYTES {
                        return Some(Err(CliError::usage(format!(
                            "--files-from {}: an entry is longer than {LIST_ENTRY_BYTES} bytes, \
                         longer than any path; is the list NUL-separated (--null) or not a list?",
                            quote(name)
                        ))));
                    }
                }
                Err(error) => {
                    return Some(Err(CliError::from(Problem::io(
                        format_args!("cannot read --files-from {}", quote(name)),
                        &error,
                    ))));
                }
            }
        }
        Some(Ok(()))
    }

    fn next_given(&mut self) -> Option<&'a OsStr> {
        self.given.next().map(OsString::as_os_str)
    }

    fn list_name(&self) -> &OsStr {
        self.list
            .as_ref()
            .map_or(OsStr::new(""), |(_, _, n)| n.as_os_str())
    }
}

/// Borrow a list entry as a path without allocating on Unix.
#[cfg(unix)]
fn borrow_entry_path(entry: &[u8]) -> Result<&OsStr, &[u8]> {
    use std::os::unix::ffi::OsStrExt;
    Ok(OsStr::from_bytes(entry))
}

#[cfg(not(unix))]
fn borrow_entry_path(entry: &[u8]) -> Result<&OsStr, &[u8]> {
    std::str::from_utf8(entry)
        .map(OsStr::new)
        .map_err(|_| entry)
}

/// A list entry as a path, byte for byte.
#[cfg(unix)]
fn entry_path(entry: Vec<u8>) -> Result<OsString, Vec<u8>> {
    use std::os::unix::ffi::OsStringExt;
    Ok(OsString::from_vec(entry))
}

#[cfg(not(unix))]
fn entry_path(entry: Vec<u8>) -> Result<OsString, Vec<u8>> {
    String::from_utf8(entry)
        .map(OsString::from)
        .map_err(std::string::FromUtf8Error::into_bytes)
}

/// Outcome of checking one input in a batch (used identically by sequential and `--jobs N`).
struct SlotResult {
    path: OsString,
    listed: bool,
    source_name: OsString,
    out: render::Output,
    outcome: &'static str,
    exit: u8,
    file_finding: bool,
    other: usize,
    why: Option<String>,
    repaired: bool,
    has_review_note: bool,
    missing_listed: bool,
    stderr_line: Option<String>,
    fatal: Option<CliError>,
}

fn finalize_slot(
    args: &Args,
    check: &Check,
    source: &Source<'_>,
    path: OsString,
    listed: bool,
    mut out: render::Output,
    res: Result<Checked, Failure>,
) -> SlotResult {
    let want_names = args.format == Format::Github;
    let source_name = if want_names {
        source.name.to_os_string()
    } else {
        OsString::new()
    };
    match res {
        Ok(checked) => {
            let why = checked.undecided.map(|u| u.why().to_owned());
            let outcome = outcome_id(checked.status, checked.file_finding);
            let exit = checked.exit();
            let file_finding = checked.file_finding;
            let other = checked.other;
            let repaired = checked.repaired;
            let has_review_note = checked.has_review_note;
            SlotResult {
                path,
                listed,
                source_name,
                out,
                outcome,
                exit,
                file_finding,
                other,
                why,
                repaired,
                has_review_note,
                missing_listed: false,
                stderr_line: None,
                fatal: None,
            }
        }
        Err(Failure::Skipped(reason)) => {
            if !discard_report(args) {
                out = render::Output::new(usize::MAX, args.format);
                render::skipped(&mut out, args, check, source, &reason);
            }
            SlotResult {
                path,
                listed,
                source_name,
                out,
                outcome: "skipped",
                exit: 0,
                file_finding: false,
                other: 0,
                why: Some(reason),
                repaired: false,
                has_review_note: false,
                missing_listed: false,
                stderr_line: None,
                fatal: None,
            }
        }
        Err(Failure::Name(reason)) => {
            if !discard_report(args) {
                out = render::Output::new(usize::MAX, args.format);
                render::name_refused(&mut out, args, check, source, &reason);
            }
            SlotResult {
                path,
                listed,
                source_name,
                out,
                outcome: "refuse",
                exit: 1,
                file_finding: false,
                other: 0,
                why: Some(reason),
                repaired: false,
                has_review_note: false,
                missing_listed: false,
                stderr_line: None,
                fatal: None,
            }
        }
        Err(Failure::Input(problem)) => {
            if !discard_report(args) {
                out = render::Output::new(usize::MAX, args.format);
                render::input_error(&mut out, args, check, source, &problem);
            }
            let stderr_line = (args.format == Format::Text)
                .then(|| format!("{}: {}", source.display, cut_message(&problem.message)));
            let missing_listed = problem.missing && listed;
            SlotResult {
                path,
                listed,
                source_name,
                out,
                outcome: "error",
                exit: 2,
                file_finding: false,
                other: 0,
                why: None,
                repaired: false,
                has_review_note: false,
                missing_listed,
                stderr_line,
                fatal: None,
            }
        }
        Err(Failure::Fatal(error)) => SlotResult {
            path,
            listed,
            source_name,
            out,
            outcome: "error",
            exit: error.exit,
            file_finding: false,
            other: 0,
            why: None,
            repaired: false,
            has_review_note: false,
            missing_listed: false,
            stderr_line: None,
            fatal: Some(error),
        },
    }
}

fn slot_bytes(slot: &SlotResult) -> usize {
    slot.out
        .as_bytes()
        .len()
        .max(slot.out.capacity())
        .saturating_add(slot.path.as_encoded_bytes().len())
        .saturating_add(slot.source_name.as_encoded_bytes().len())
        .saturating_add(slot.why.as_deref().map_or(0, str::len))
        .saturating_add(slot.stderr_line.as_deref().map_or(0, str::len))
}

#[allow(clippy::too_many_arguments)]
fn emit_batch_slot_reuse(
    args: &Args,
    check: &Check,
    stdout: &mut Stdout,
    tally: &mut Tally,
    envelope: bool,
    sarif: bool,
    results_written: &mut bool,
    mut slot: SlotResult,
    recycle_out: &mut Option<render::Output>,
) -> Result<bool, CliError> {
    let fatal = |error: Failure| match error {
        Failure::Fatal(error) => error,
        Failure::Input(problem) => problem.into(),
        Failure::Skipped(message) => CliError::io(message),
        Failure::Name(message) => CliError::policy(message),
    };
    if let Some(err) = slot.fatal.take() {
        return Err(err);
    }
    if let Some(line) = slot.stderr_line.take() {
        warn(line);
    }
    let other = u64::try_from(slot.other).unwrap_or(u64::MAX);
    tally.other_places = tally.other_places.saturating_add(other);
    tally.other_inputs += u64::from(other > 0);
    if other > 0 {
        tally
            .other_paths
            .push(slot.path.as_encoded_bytes().to_vec());
    }
    tally.repaired += u64::from(slot.repaired);
    tally.missing += u64::from(slot.missing_listed);
    let _ = slot.listed;
    if envelope && tally.inputs > 0 {
        stdout.write_buffered(b",").map_err(fatal)?;
    }
    tally.add(slot.outcome, slot.exit, slot.file_finding);
    if args.format == Format::Github && (slot.repaired || !matches!(slot.outcome, "pass" | "clear"))
    {
        let name =
            diagnostic::display_name(slot.source_name.as_encoded_bytes(), shown::Shown::BROWSER);
        let words = if slot.repaired {
            "repaired"
        } else {
            render::outcome_words(slot.outcome)
        };
        tally.named.push((words, name, slot.why));
    }
    let suppress_clean = args.format == Format::Text
        && args.is_batch()
        && !matches!(check, Check::Measure(_))
        && matches!(slot.outcome, "pass" | "clear")
        && !slot.repaired
        && !slot.has_review_note;
    let deliver = match (&args.writing, args.quiet || suppress_clean) {
        (_, true) => false,
        (Writing::Stdout, _) => {
            let _ = io::stderr().lock().write_all(slot.out.as_bytes());
            false
        }
        _ => true,
    };
    if args.format == Format::Github {
        let annotated = slot
            .out
            .as_bytes()
            .split(|&b| b == b'\n')
            .filter(|line| line.starts_with(b"::error ") || line.starts_with(b"::warning "))
            .count();
        tally.annotations += u64::try_from(annotated).unwrap_or(u64::MAX);
        let bytes = slot.source_name.as_encoded_bytes();
        let escaped = slot
            .source_name
            .to_str()
            .is_none_or(|raw| raw != diagnostic::github_name(bytes));
        if annotated > 0 && escaped {
            let _ = diagnostic::github_notice(
                &mut slot.out,
                &format!(
                    "the name {} holds characters that act or hide, so its annotations name \
                     it escaped and may not attach to the file",
                    diagnostic::display_name(bytes, shown::Shown::BROWSER)
                ),
            );
        }
    }
    if sarif {
        render::sarif_rule_ids(slot.out.as_bytes(), &mut tally.sarif_rules);
        tally.sarif_bytes += slot.out.as_bytes().len();
    }
    if deliver {
        let bytes = slot.out.as_bytes();
        let bytes = if envelope {
            bytes.strip_suffix(b"\n").unwrap_or(bytes)
        } else if sarif && !*results_written && !bytes.is_empty() {
            *results_written = true;
            bytes.strip_prefix(b",").unwrap_or(bytes)
        } else {
            bytes
        };
        stdout.write_buffered(bytes).map_err(fatal)?;
        if stdout.reader_left() {
            *recycle_out = Some(slot.out);
            return Ok(true);
        }
    }
    *recycle_out = Some(slot.out);
    Ok(false)
}

/// Check every input with `check`, write each report as it is made, and return the batch's
/// exit status. With `--jobs N` (> 1) on multi-file batches, checks run in parallel with one
/// reused 64 KiB buffer per worker and emit results strictly in input order.
#[allow(clippy::too_many_lines)]
fn run_batch(args: &Args, check: &Check, stdout: &mut Stdout) -> Result<u8, CliError> {
    let envelope = args.format == Format::Json && args.is_batch();
    // A SARIF log is one document whatever the number of inputs; its results start empty.
    let sarif = args.format == Format::Sarif;
    let mut results_written = false;
    let mut diff_empty = false;
    let changed = match &args.changed_lines {
        Some(diff) => {
            let changes = changed_lines::read(diff)?;
            diff_empty = changes.empty;
            Some(judge_moves(check, changes.files))
        }
        None => None,
    };
    let paths = if changed.is_none() {
        Some(Paths::open(&args.inputs)?)
    } else {
        None
    };
    let mut tally = Tally {
        diff_empty,
        ..Tally::default()
    };
    let fatal = |error: Failure| match error {
        Failure::Fatal(error) => error,
        Failure::Input(problem) => problem.into(),
        Failure::Skipped(message) => CliError::io(message),
        Failure::Name(message) => CliError::policy(message),
    };
    let edition = check.edition();
    if envelope {
        stdout
            .write_buffered(
                format!(
                    "{{\"schema\":{SCHEMA},\"edition\":\"{}\",\"results\":[",
                    edition.id()
                )
                .as_bytes(),
            )
            .map_err(fatal)?;
    }
    if sarif {
        let mut head = String::new();
        let _ = render::sarif_head(&mut head);
        tally.sarif_bytes += head.len();
        stdout.write_buffered(head.as_bytes()).map_err(fatal)?;
    }

    let can_parallel = args.jobs > 1
        && args.writing != Writing::Stdout
        && !args.inputs.paths.iter().any(|p| p == "-")
        && (changed.as_ref().is_some_and(|c| c.len() > 1)
            || (changed.is_none() && (args.inputs.list.is_some() || args.inputs.paths.len() > 1)));

    shown::use_edition(edition);
    let mut stopped: Option<CliError> = None;

    if can_parallel {
        use std::collections::BTreeMap;
        use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
        use std::sync::{Condvar, Mutex};

        const MAX_PENDING_BYTES: usize = 16 * 1024 * 1024;
        const MAX_PENDING_SLOTS: usize = 8_192;
        // The results a worker holds before it hands them over, and the largest report buffer
        // kept for reuse.
        const LOCAL_RESULT_BYTES: usize = 64 * 1024;
        const WRITER_DRAIN_MAX: usize = 64;
        const WRITER_DRAIN_BYTES: usize = 1024 * 1024;

        struct Intake<'a> {
            paths: Option<Paths<'a>>,
            changed: Option<&'a [changed_lines::ChangedFile]>,
            changed_idx: usize,
            next_seq: u64,
            eof: bool,
            path_err: Option<CliError>,
        }

        struct Results {
            pending: BTreeMap<u64, SlotResult>,
            pending_bytes: usize,
            writer_bytes: usize,
            peak_pending_bytes: usize,
            peak_buffered_bytes: usize,
            peak_pending_slots: usize,
            emit_seq: u64,
            total_seq: Option<u64>,
            path_err: Option<CliError>,
            space_waiters: usize,
            stop: bool,
            free_outputs: Vec<render::Output>,
        }

        let batch_max = if changed
            .as_ref()
            .is_some_and(|c| c.len() <= args.jobs.saturating_mul(4))
            || (changed.is_none()
                && args.inputs.list.is_none()
                && args.inputs.paths.len() <= args.jobs.saturating_mul(4))
        {
            1usize
        } else {
            8usize
        };
        let free_outputs_cap = args.jobs.saturating_mul(16).max(32);

        let stop_flag = AtomicBool::new(false);
        let total_held_bytes = AtomicUsize::new(0);
        let peak_held_bytes = AtomicUsize::new(0);
        let buffered_bytes_approx = AtomicUsize::new(0);
        let pending_slots_approx = AtomicUsize::new(0);
        let max_slot_bytes = AtomicUsize::new(0);
        let total_slots = AtomicU64::new(0);
        let intake = Mutex::new(Intake {
            paths,
            changed: changed.as_deref(),
            changed_idx: 0,
            next_seq: 0,
            eof: false,
            path_err: None,
        });
        let results = Mutex::new(Results {
            pending: BTreeMap::new(),
            pending_bytes: 0,
            writer_bytes: 0,
            peak_pending_bytes: 0,
            peak_buffered_bytes: 0,
            peak_pending_slots: 0,
            emit_seq: 0,
            total_seq: None,
            path_err: None,
            space_waiters: 0,
            stop: false,
            free_outputs: Vec::new(),
        });
        let space_ready = Condvar::new();
        let result_ready = Condvar::new();

        std::thread::scope(|scope| {
            for _ in 0..args.jobs {
                scope.spawn(|| {
                    shown::use_edition(edition);
                    let flush_into = |r: &mut Results, done: &mut Vec<(u64, SlotResult)>| -> bool {
                        let mut hit_emit = false;
                        for (seq, slot) in done.drain(..) {
                            r.pending_bytes = r.pending_bytes.saturating_add(slot_bytes(&slot));
                            hit_emit |= seq == r.emit_seq;
                            r.pending.insert(seq, slot);
                        }
                        let buffered = r.pending_bytes.saturating_add(r.writer_bytes);
                        r.peak_pending_bytes = r.peak_pending_bytes.max(r.pending_bytes);
                        r.peak_pending_slots = r.peak_pending_slots.max(r.pending.len());
                        r.peak_buffered_bytes = r.peak_buffered_bytes.max(buffered);
                        buffered_bytes_approx.store(buffered, Ordering::Relaxed);
                        pending_slots_approx.store(r.pending.len(), Ordering::Relaxed);
                        hit_emit
                    };
                    // Move finished results into the reorder buffer, with the end of the inputs
                    // when this worker found it, and wake the writer when it can emit.
                    let commit =
                        |done: &mut Vec<(u64, SlotResult)>,
                         eof: Option<(u64, Option<CliError>)>| {
                            let Ok(mut r) = results.lock() else {
                                return;
                            };
                            let mut hit_emit = flush_into(&mut r, done);
                            if let Some((total, perr)) = eof {
                                r.total_seq = Some(total);
                                if perr.is_some() {
                                    r.path_err = perr;
                                }
                                hit_emit = true;
                            }
                            if hit_emit {
                                result_ready.notify_one();
                            }
                        };
                    let mut read_buf = vec![0u8; STREAM_CHUNK_BYTES + 1];
                    let mut local_outs: Vec<render::Output> = Vec::with_capacity(batch_max);
                    let mut local_batch: Vec<(
                        u64,
                        OsString,
                        bool,
                        Option<&changed_lines::ChangedFile>,
                    )> = Vec::with_capacity(batch_max);
                    let mut local_done: Vec<(u64, SlotResult)> = Vec::with_capacity(batch_max);

                    loop {
                        // 1. Back-pressure on reorder buffer + grab recycled Output buffers.
                        {
                            let Ok(mut r) = results.lock() else {
                                break;
                            };
                            while !r.stop
                                && (r.pending.len() >= MAX_PENDING_SLOTS
                                    || r.pending_bytes.saturating_add(r.writer_bytes)
                                        >= MAX_PENDING_BYTES)
                            {
                                r.space_waiters += 1;
                                r = match space_ready.wait(r) {
                                    Ok(guard) => guard,
                                    Err(_) => return,
                                };
                                r.space_waiters = r.space_waiters.saturating_sub(1);
                            }
                            if r.stop {
                                break;
                            }
                            while local_outs.len() < batch_max {
                                if let Some(out) = r.free_outputs.pop() {
                                    local_outs.push(out);
                                } else {
                                    break;
                                }
                            }
                        }

                        // 2. Pull up to `batch_max` inputs from the decoupled intake mutex.
                        local_batch.clear();
                        let mut eof_info: Option<(u64, Option<CliError>)> = None;
                        {
                            let Ok(mut state) = intake.lock() else {
                                break;
                            };
                            if stop_flag.load(Ordering::Acquire) || state.eof {
                                break;
                            }
                            for _ in 0..batch_max {
                                if let Some(files) = state.changed {
                                    if let Some(file) = files.get(state.changed_idx) {
                                        let seq = state.next_seq;
                                        state.next_seq += 1;
                                        state.changed_idx += 1;
                                        local_batch.push((
                                            seq,
                                            file.path.clone(),
                                            true,
                                            Some(file),
                                        ));
                                    } else {
                                        state.eof = true;
                                        eof_info = Some((state.next_seq, state.path_err.take()));
                                        break;
                                    }
                                } else {
                                    let next = state.paths.as_mut().and_then(Paths::next);
                                    match next {
                                        Some(Ok((path, listed))) => {
                                            let seq = state.next_seq;
                                            state.next_seq += 1;
                                            local_batch.push((seq, path, listed, None));
                                        }
                                        Some(Err(err)) => {
                                            state.path_err = Some(err);
                                            state.eof = true;
                                            eof_info =
                                                Some((state.next_seq, state.path_err.take()));
                                            break;
                                        }
                                        None => {
                                            state.eof = true;
                                            eof_info =
                                                Some((state.next_seq, state.path_err.take()));
                                            break;
                                        }
                                    }
                                }
                            }
                        }

                        // 3. Publish EOF immediately when nothing was pulled.
                        if local_batch.is_empty() {
                            if let Some((total, perr)) = eof_info
                                && let Ok(mut r) = results.lock()
                            {
                                r.total_seq = Some(total);
                                if perr.is_some() {
                                    r.path_err = perr;
                                }
                                result_ready.notify_one();
                            }
                            break;
                        }

                        // 4. Process batch lock-free, pausing between items if the reorder buffer
                        // is full so a single worker never accumulates a whole batch past the cap.
                        local_done.clear();
                        let mut local_bytes = 0usize;
                        let mut stopped_early = false;
                        for (seq, path, listed, file) in local_batch.drain(..) {
                            if stop_flag.load(Ordering::Acquire) {
                                stopped_early = true;
                                break;
                            }
                            if buffered_bytes_approx.load(Ordering::Relaxed) >= MAX_PENDING_BYTES
                                || pending_slots_approx.load(Ordering::Relaxed) >= MAX_PENDING_SLOTS
                            {
                                let Ok(mut r) = results.lock() else {
                                    stopped_early = true;
                                    break;
                                };
                                if !local_done.is_empty() {
                                    let hit_emit = flush_into(&mut r, &mut local_done);
                                    local_bytes = 0;
                                    if hit_emit {
                                        result_ready.notify_one();
                                    }
                                }
                                while !r.stop
                                    && seq != r.emit_seq
                                    && (r.pending.len() >= MAX_PENDING_SLOTS
                                        || r.pending_bytes.saturating_add(r.writer_bytes)
                                            >= MAX_PENDING_BYTES)
                                {
                                    r.space_waiters += 1;
                                    r = match space_ready.wait(r) {
                                        Ok(guard) => guard,
                                        Err(_) => return,
                                    };
                                    r.space_waiters = r.space_waiters.saturating_sub(1);
                                }
                                if r.stop {
                                    stopped_early = true;
                                    break;
                                }
                            }
                            let source = Source::new(
                                &path,
                                listed,
                                args.stdin_name.as_deref(),
                                args.skip_binary,
                                file,
                                (args.format, args.raw_unicode),
                            );
                            let mut out = match local_outs.pop() {
                                Some(mut recycled) => {
                                    recycled.reset(args.report_bytes);
                                    recycled
                                }
                                None => render::Output::new(args.report_bytes, args.format),
                            };
                            let res = run_one(&mut out, args, check, &source, None, &mut read_buf);
                            let mut slot = finalize_slot(
                                args,
                                check,
                                &source,
                                OsString::new(),
                                listed,
                                out,
                                res,
                            );
                            drop(source);
                            slot.path = path;
                            let sb = slot_bytes(&slot);
                            max_slot_bytes.fetch_max(sb, Ordering::Relaxed);
                            total_slots.fetch_add(1, Ordering::Relaxed);
                            let held = total_held_bytes.fetch_add(sb, Ordering::Relaxed) + sb;
                            peak_held_bytes.fetch_max(held, Ordering::Relaxed);
                            local_bytes = local_bytes.saturating_add(sb);
                            local_done.push((seq, slot));
                            // Large results go to the reorder buffer at once, where its budget
                            // counts them, so a worker never holds a batch of them.
                            if local_bytes >= LOCAL_RESULT_BYTES {
                                commit(&mut local_done, None);
                                local_bytes = 0;
                            }
                        }
                        if stopped_early {
                            for (_, slot) in local_done.drain(..) {
                                total_held_bytes.fetch_sub(slot_bytes(&slot), Ordering::Relaxed);
                            }
                            break;
                        }

                        // 5. Commit the rest of the batch under a single results lock acquisition.
                        let saw_eof = eof_info.is_some();
                        commit(&mut local_done, eof_info);
                        if saw_eof {
                            break;
                        }
                    }
                });
            }

            let mut ready: Vec<(SlotResult, usize)> = Vec::with_capacity(WRITER_DRAIN_MAX);
            let mut recycled: Vec<render::Output> = Vec::with_capacity(WRITER_DRAIN_MAX);
            loop {
                ready.clear();
                let mut drained_bytes = 0usize;
                {
                    let Ok(mut r) = results.lock() else {
                        break;
                    };
                    loop {
                        while ready.len() < WRITER_DRAIN_MAX
                            && (ready.is_empty() || drained_bytes < WRITER_DRAIN_BYTES)
                        {
                            let emit = r.emit_seq;
                            if let Some(slot) = r.pending.remove(&emit) {
                                let sb = slot_bytes(&slot);
                                r.pending_bytes = r.pending_bytes.saturating_sub(sb);
                                r.writer_bytes = r.writer_bytes.saturating_add(sb);
                                drained_bytes = drained_bytes.saturating_add(sb);
                                r.emit_seq += 1;
                                ready.push((slot, sb));
                            } else {
                                break;
                            }
                        }
                        pending_slots_approx.store(r.pending.len(), Ordering::Relaxed);
                        buffered_bytes_approx.store(
                            r.pending_bytes.saturating_add(r.writer_bytes),
                            Ordering::Relaxed,
                        );
                        if !ready.is_empty() {
                            break;
                        }
                        if r.stop {
                            break;
                        }
                        if r.total_seq.is_some_and(|total| r.emit_seq >= total) {
                            if let Some(err) = r.path_err.take() {
                                stopped = Some(err);
                            }
                            break;
                        }
                        r = match result_ready.wait(r) {
                            Ok(guard) => guard,
                            Err(_) => break,
                        };
                    }
                }
                if ready.is_empty() {
                    break;
                }
                let mut abort = false;
                for (slot, sb) in ready.drain(..) {
                    let mut back = None;
                    let emit_res = emit_batch_slot_reuse(
                        args,
                        check,
                        stdout,
                        &mut tally,
                        envelope,
                        sarif,
                        &mut results_written,
                        slot,
                        &mut back,
                    );
                    if let Some(out) = back {
                        if out.capacity() <= LOCAL_RESULT_BYTES {
                            recycled.push(out);
                        } else {
                            drop(out);
                        }
                    }
                    total_held_bytes.fetch_sub(sb, Ordering::Relaxed);
                    match emit_res {
                        Ok(true) => {
                            abort = true;
                            break;
                        }
                        Ok(false) => {}
                        Err(err) => {
                            stopped = Some(err);
                            abort = true;
                            break;
                        }
                    }
                }
                for (_, sb) in ready.drain(..) {
                    total_held_bytes.fetch_sub(sb, Ordering::Relaxed);
                }
                {
                    let Ok(mut r) = results.lock() else {
                        break;
                    };
                    r.writer_bytes = r.writer_bytes.saturating_sub(drained_bytes);
                    buffered_bytes_approx.store(
                        r.pending_bytes.saturating_add(r.writer_bytes),
                        Ordering::Relaxed,
                    );
                    // A buffer that grew for a large report is freed, not kept for the next.
                    for out in recycled.drain(..) {
                        if r.free_outputs.len() < free_outputs_cap
                            && out.capacity() <= LOCAL_RESULT_BYTES
                        {
                            r.free_outputs.push(out);
                        }
                    }
                    if abort {
                        stop_flag.store(true, Ordering::Release);
                        r.stop = true;
                        space_ready.notify_all();
                        result_ready.notify_one();
                        break;
                    }
                    if r.space_waiters > 0 {
                        space_ready.notify_all();
                    }
                }
            }
        });
        // Test builds only: a release binary never writes to a path named by its environment.
        if cfg!(debug_assertions)
            && let Some(stats_path) = std::env::var_os("INTEGRITY_REORDER_STATS_FILE")
            && let Ok(r) = results.lock()
        {
            let body = format!(
                "max_pending_bytes={MAX_PENDING_BYTES}\n\
                 max_pending_slots={MAX_PENDING_SLOTS}\n\
                 local_result_bytes={LOCAL_RESULT_BYTES}\n\
                 batch_max={batch_max}\n\
                 jobs={}\n\
                 peak_pending_bytes={}\n\
                 peak_buffered_bytes={}\n\
                 peak_held_bytes={}\n\
                 peak_pending_slots={}\n\
                 max_slot_bytes={}\n\
                 total_slots={}\n",
                args.jobs,
                r.peak_pending_bytes,
                r.peak_buffered_bytes,
                peak_held_bytes.load(Ordering::Relaxed),
                r.peak_pending_slots,
                max_slot_bytes.load(Ordering::Relaxed),
                total_slots.load(Ordering::Relaxed),
            );
            let _ = std::fs::write(stats_path, body);
        }
    } else {
        let mut changed_files = changed.iter().flatten();
        let mut paths = paths;
        let mut read_buf = vec![0u8; STREAM_CHUNK_BYTES + 1];
        let mut entry_buf = Vec::new();
        let mut reused_out = render::Output::new(args.report_bytes, args.format);
        loop {
            let (path_ref, listed, file): (&OsStr, bool, Option<&changed_lines::ChangedFile>) =
                match &changed {
                    Some(_) => match changed_files.next() {
                        Some(file) => (&file.path, true, Some(file)),
                        None => break,
                    },
                    None => match paths.as_mut() {
                        Some(p) => {
                            if let Some(given) = p.next_given() {
                                (given, false, None)
                            } else {
                                match p.next_list_entry_into(&mut entry_buf) {
                                    Some(Ok(())) => match borrow_entry_path(&entry_buf) {
                                        Ok(os) => (os, true, None),
                                        Err(bad) => {
                                            stopped = Some(CliError::usage(format!(
                                                "--files-from {}: the entry {} is not UTF-8, \
                                                 which this platform's paths need",
                                                quote(p.list_name()),
                                                text_policy::escape(bad)
                                            )));
                                            break;
                                        }
                                    },
                                    Some(Err(error)) => {
                                        stopped = Some(error);
                                        break;
                                    }
                                    None => break,
                                }
                            }
                        }
                        None => break,
                    },
                };
            let source = Source::new(
                path_ref,
                listed,
                args.stdin_name.as_deref(),
                args.skip_binary,
                file,
                (args.format, args.raw_unicode),
            );
            reused_out.reset(args.report_bytes);
            let res = run_one(
                &mut reused_out,
                args,
                check,
                &source,
                Some(stdout),
                &mut read_buf,
            );
            let need_path = matches!(&res, Ok(c) if c.other > 0);
            let path = if need_path {
                path_ref.to_os_string()
            } else {
                OsString::new()
            };
            let out = std::mem::replace(&mut reused_out, render::Output::new(0, args.format));
            let slot = finalize_slot(args, check, &source, path, listed, out, res);
            drop(source);
            let mut returned_out = None;
            let stop_now = match emit_batch_slot_reuse(
                args,
                check,
                stdout,
                &mut tally,
                envelope,
                sarif,
                &mut results_written,
                slot,
                &mut returned_out,
            ) {
                Ok(done) => done,
                Err(err) => {
                    stopped = Some(err);
                    true
                }
            };
            if let Some(o) = returned_out {
                reused_out = o;
            }
            if stop_now {
                break;
            }
        }
    }
    if envelope {
        let mut end = String::from("]");
        let _ = render::batch_totals(&mut end, args, &tally);
        if let Some(error) = &stopped {
            end.push(',');
            let _ = render::error_field(&mut end, error);
        }
        end.push_str("}\n");
        stdout
            .send(shown::guarded(args.format, &end).as_bytes())
            .map_err(fatal)?;
        if let Some(error) = stopped {
            return Err(CliError {
                message: String::new(),
                ..error
            });
        }
    } else if sarif {
        // The places left out on other lines, which the other formats count too.
        let mut end = String::new();
        let mut tally_line = String::new();
        let _ = render::changed_lines_tally(&mut tally_line, args, &tally);
        if let Some(message) = tally_line.strip_suffix('\n') {
            let mut note = String::new();
            let _ = diagnostic::sarif_result(&mut note, "", "note", None, "text-inspect", message);
            end.push_str(if results_written {
                &note
            } else {
                note.strip_prefix(',').unwrap_or(&note)
            });
        }
        let exit = stopped
            .as_ref()
            .map_or_else(|| tally.exit(), |error| error.exit);
        // The rules the results name, described, when they fit the cap a one-input log has.
        render::sarif_rule_ids(end.as_bytes(), &mut tally.sarif_rules);
        let mut ended = String::new();
        let _ = render::sarif_end(
            &mut ended,
            exit,
            stopped.as_ref().map(|error| error.message.as_str()),
            &tally.sarif_rules,
            Some(edition),
        );
        let mut plain = String::new();
        let _ = render::sarif_end(
            &mut plain,
            exit,
            stopped.as_ref().map(|error| error.message.as_str()),
            &[],
            Some(edition),
        );
        let fits =
            args.is_batch() || tally.sarif_bytes + end.len() + ended.len() <= args.report_bytes;
        end.push_str(if fits { &ended } else { &plain });
        stdout
            .send(shown::guarded(args.format, &end).as_bytes())
            .map_err(fatal)?;
        if let Some(error) = stopped {
            return Err(CliError {
                message: String::new(),
                ..error
            });
        }
    } else if let Some(error) = stopped {
        return Err(error);
    }
    if args.is_batch() && !args.quiet && matches!(args.format, Format::Text | Format::Github) {
        let mut line = String::new();
        let _ = render::changed_lines_tally(&mut line, args, &tally);
        let _ = render::batch_summary(&mut line, args, check.label(), &tally);
        let _ = render::missing_hint(&mut line, args, &tally);
        stdout
            .write_buffered(shown::guarded(args.format, &line).as_bytes())
            .map_err(fatal)?;
    }
    stdout.flush_all().map_err(fatal)?;
    Ok(tally.exit())
}

/// The diff's files with each rename and copy judged: one that carries content out of the
/// reach of one verdict source (a `skip` line, a path line or the file's policy line) into
/// another's has every line checked, with why, since the lines it brings were never judged
/// where they now stand; one within a verdict source keeps its added lines, and with none is
/// left out, as before.
fn judge_moves(
    check: &Check,
    files: Vec<changed_lines::ChangedFile>,
) -> Vec<changed_lines::ChangedFile> {
    let paths: &[PathPolicy] = match check {
        Check::Policy { paths, .. } => paths,
        _ => &[],
    };
    let judge = |name: &OsStr| path_policy(paths, name).map(|line| line.label.as_str());
    let words = |name: &OsStr| match path_policy(paths, name) {
        Some(line) if line.checked.is_none() => format!(
            "{} ({} skip) leaves out",
            line.label,
            String::from_utf8_lossy(&line.pattern)
        ),
        Some(line) => format!(
            "{} ({}) judges",
            line.label,
            String::from_utf8_lossy(&line.pattern)
        ),
        None => "the policy file's policy line judges".to_owned(),
    };
    files
        .into_iter()
        .filter_map(|mut file| {
            let Some((from, copy)) = &file.from else {
                return Some(file);
            };
            if judge(from) != judge(&file.path) {
                file.whole = Some(format!(
                    "{} from {}, which {}",
                    if *copy { "copied" } else { "renamed" },
                    quote(from),
                    words(from)
                ));
                return Some(file);
            }
            let kept = !file.added.is_empty() || file.left_out.is_some() || file.binary;
            kept.then_some(file)
        })
        .collect()
}

/// The command that checks `paths` whole with the policy and input options as given, to see
/// what a check of a change did not report.
fn whole_check(args: &Args, paths: &[&[u8]]) -> String {
    let mut words: Vec<Vec<u8>> = vec![b"text-inspect".to_vec()];
    words.extend(
        args.policy_args
            .iter()
            .map(|arg| arg.as_encoded_bytes().to_vec()),
    );
    words.extend(args.input_words());
    words.extend(paths.iter().map(|path| path_word(path)));
    let words: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    change_list::shell_line(&words)
}

/// The name a human report starts its headline with: the path as a reader sees it, or `<stdin>`.
fn display_of(path: &OsStr, args: &Args) -> String {
    if path == "-" {
        return "<stdin>".to_owned();
    }
    diagnostic::display_name(
        path.as_encoded_bytes(),
        shown::Shown {
            raw: args.raw_unicode,
        },
    )
}

/// A path as reports name it: `-`, standard input, as `<stdin>`, in every format.
fn json_name(path: &OsStr) -> &OsStr {
    if path == "-" {
        OsStr::new("<stdin>")
    } else {
        path
    }
}

/// A path as a word of a suggested command: with `./` before it when it starts with `-`, which
/// would read as an option or as standard input.
fn path_word(path: &[u8]) -> Vec<u8> {
    match path {
        [b'-', ..] => [&b"./"[..], path].concat(),
        _ => path.to_vec(),
    }
}

/// The input that standard output writes to, if any: a shell redirection such as
/// `text-inspect --write f > f` empties the file before the program starts, so there is nothing
/// left to check and the output would land on the input.
#[cfg(unix)]
fn output_onto_input(args: &Args, stdout: &Stdout) -> Option<String> {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    let output = stdout.file_identity()?;
    let same = |meta: std::fs::Metadata| (meta.dev(), meta.ino()) == output;
    let mut paths: Vec<&OsStr> = Vec::new();
    match &args.operation {
        Operation::Batch(_) => {
            paths.extend(args.inputs.paths.iter().map(OsString::as_os_str));
            paths.extend(args.inputs.list.as_ref().map(|(list, _)| list.as_os_str()));
        }
        Operation::Anatomy { path, .. } | Operation::Explain { path, .. } => paths.push(path),
        Operation::Compare(before, after) => paths.extend([before.as_os_str(), after.as_os_str()]),
        _ => return None,
    }
    let reads_stdin = paths.is_empty() || paths.iter().any(|path| *path == "-");
    if reads_stdin
        && let Ok(stdin) = io::stdin().as_fd().try_clone_to_owned()
        && File::from(stdin).metadata().is_ok_and(same)
    {
        return Some("the file standard input reads".to_owned());
    }
    paths
        .into_iter()
        .filter(|path| *path != "-")
        .find(|path| std::fs::metadata(path).is_ok_and(same))
        .map(|path| format!("the input {}", quote(path)))
}

#[cfg(not(unix))]
fn output_onto_input(_: &Args, _: &Stdout) -> Option<String> {
    None
}

fn run(args: &Args, stdout: &mut Stdout) -> Result<u8, CliError> {
    let fatal = |error: Failure| match error {
        Failure::Fatal(error) => error,
        Failure::Input(problem) => problem.into(),
        Failure::Skipped(message) => CliError::io(message),
        Failure::Name(message) => CliError::policy(message),
    };
    if let Some(input) = output_onto_input(args, stdout) {
        let write = if args.writing == Writing::Stdout {
            "write the accepted text with --in-place, or with -o PATH to another file"
        } else {
            "send the report to another file"
        };
        return Err(CliError::usage(format!(
            "standard output writes to {input}: a shell redirection empties the file before \
             text-inspect reads it, so it may already be empty; restore it, then {write}"
        )));
    }
    let mut out = render::Output::new(args.report_bytes, args.format);
    let status = match &args.operation {
        Operation::PrintPolicyString(policy_string) => {
            stdout
                .send(format!("{policy_string}\n").as_bytes())
                .map_err(fatal)?;
            return Ok(0);
        }
        Operation::Help(topic) => {
            help::write(stdout, *topic).map_err(|error| fatal(output_error(error)))?;
            return Ok(0);
        }
        Operation::Version => {
            let line = format!(
                "text-inspect {} ({})\n",
                env!("CARGO_PKG_VERSION"),
                env!("TEXT_INSPECT_SOURCE_REVISION")
            );
            stdout.send(line.as_bytes()).map_err(fatal)?;
            return Ok(0);
        }
        Operation::Batch(check) => return run_batch(args, check, stdout),
        Operation::Compare(before, after) => {
            run_compare(&mut out, args, before, after).map_err(fatal)?
        }
        Operation::Anatomy {
            path,
            edition,
            range,
        } => {
            shown::use_edition(*edition);
            anatomy::run_anatomy(&mut out, args, *edition, path, range.clone(), args.encoding)
                .map_err(fatal)?
        }
        Operation::Explain {
            policy,
            label,
            path,
            range,
        } => {
            shown::use_edition(policy.edition());
            explain::run_explain(
                &mut out,
                args,
                policy,
                label,
                path,
                range.clone(),
                args.encoding,
            )
            .map_err(fatal)?
        }
    };
    if !args.quiet {
        stdout.send(out.as_bytes()).map_err(fatal)?;
    }
    Ok(status.exit())
}

fn run_compare(
    out: &mut render::Output,
    args: &Args,
    before: &OsStr,
    after: &OsStr,
) -> Result<Status, Failure> {
    let caps = args.caps;
    // Every headline starts with what it is about, here both inputs.
    let display = format!("{}, {}", display_of(before, args), display_of(after, args));
    let head = Head::plain("compare", Status::Pass).with_display(&display);
    let paths = [("before", json_name(before)), ("after", json_name(after))];
    // The input cap bounds each input on its own.
    let a = read(before, input_cap(caps)).map_err(Failure::fatal)?;
    let b = if admit(a.len(), caps).is_ok() {
        read(after, input_cap(caps)).map_err(Failure::fatal)?
    } else {
        Vec::new()
    };
    let over = [(&a, paths[0]), (&b, paths[1])]
        .into_iter()
        .find_map(|(bytes, subject)| {
            let error = admit(bytes.len(), caps).err()?;
            Some((with_size(error, file_size(subject.1)), subject))
        });
    match over {
        None => {
            let common = a.len().min(b.len());
            let difference = a
                .iter()
                .zip(&b)
                .position(|(a, b)| a != b)
                .or((a.len() != b.len()).then_some(common));
            let status = match difference {
                Some(_) => Status::Different,
                None => Status::Pass,
            };
            let head = head.with_status(status);
            let aligned = difference.map(|_| diff::diff(&a, &b));
            Ok(render::compare(
                out,
                args,
                head,
                before,
                after,
                &a,
                &b,
                difference,
                aligned.as_ref(),
            )?)
        }
        Some((error, subject)) => stop(
            out,
            args,
            head.with_subject(subject),
            &paths,
            error,
            a.len().max(b.len()),
        ),
    }
}

/// Report `error` the way the requested format reports errors: a JSON document under a JSON
/// format, a GitHub `::error` command under `github`, a line on standard error otherwise.
/// `message` cut at [`ERROR_MESSAGE_BYTES`], at a character boundary: every format cuts an error
/// message alike, so a long argument cannot fill a log or an annotation.
fn cut_message(message: &str) -> &str {
    let mut end = message.len().min(ERROR_MESSAGE_BYTES);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message.get(..end).unwrap_or_default()
}

fn report_error(format: Format, error: &CliError, stdout: Option<&mut Stdout>) {
    if error.message.is_empty() {
        return;
    }
    let message = cut_message(&error.message);
    if format != Format::Text
        && let Some(stdout) = stdout
    {
        let mut doc = String::new();
        let _ = if format.json() {
            render::error_document(&mut doc, error)
        } else if format == Format::Sarif {
            render::sarif_head(&mut doc).and_then(|()| {
                render::sarif_end(
                    &mut doc,
                    error.exit,
                    Some(&error.message),
                    &[],
                    Edition::newest(),
                )
            })
        } else {
            diagnostic::github_error(&mut doc, None, &format!("text-inspect: {message}"))
        };
        if stdout.send(shown::guarded(format, &doc).as_bytes()).is_ok() {
            return;
        }
    }
    warn(format_args!("text-inspect: {message}"));
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let format = requested_format(&args);
    let mut stdout = match Stdout::open() {
        Ok(stdout) => stdout,
        Err(error) => {
            warn(format_args!(
                "text-inspect: cannot use standard output ({})",
                io_words(&error)
            ));
            return ExitCode::from(2);
        }
    };
    // These operations parse their own options, after their name.
    let own = match args.first().and_then(|first| first.to_str()) {
        Some("facts") => Some(facts::run(args.iter().skip(1).cloned(), &mut stdout)),
        Some("filter") => Some(filter::run(args.iter().skip(1).cloned(), &mut stdout)),
        _ => None,
    };
    if let Some(result) = own {
        return match result {
            Ok(code) => ExitCode::from(code),
            Err((code, message)) => {
                if !message.is_empty() {
                    warn(format_args!("text-inspect: {message}"));
                }
                ExitCode::from(code)
            }
        };
    }
    let result = parse(args).and_then(|args| {
        run(&args, &mut stdout)
            .map_err(|error| (error, args.format))
            .map_err(|(error, format)| {
                report_error(format, &error, Some(&mut stdout));
                CliError {
                    message: String::new(),
                    ..error
                }
            })
    });
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            report_error(format, &error, Some(&mut stdout));
            ExitCode::from(error.exit)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{InputEncoding, StreamLineStats};

    #[test]
    fn stream_line_stats_swar_handles_dense_newlines_and_chunk_splits() {
        let mut empty = StreamLineStats::new(InputEncoding::Utf8);
        empty.feed(b"");
        assert_eq!(empty.finish(), (0, false));

        let mut cr_only = StreamLineStats::new(InputEncoding::Utf8);
        cr_only.feed(b"abc\rdef");
        assert_eq!(cr_only.finish(), (1, true));

        let mut dense = StreamLineStats::new(InputEncoding::Utf8);
        let nl = vec![b'\n'; 10_000];
        dense.feed(&nl);
        assert_eq!(dense.finish(), (10_000, true));

        // Feed the same buffer in odd chunk sizes crossing super-block (2,040 B) and 8-byte borders.
        let mut chunked = StreamLineStats::new(InputEncoding::Utf8);
        for chunk in nl.chunks(257) {
            chunked.feed(chunk);
        }
        assert_eq!(chunked.finish(), (10_000, true));

        let mut mixed = StreamLineStats::new(InputEncoding::Utf8);
        let sample = b"line1\n\nline3\r\nlast";
        for chunk in sample.chunks(3) {
            mixed.feed(chunk);
        }
        assert_eq!(mixed.finish(), (4, true));
    }

    #[test]
    fn review_warning_free_ascii_tracks_crlf_and_rejects_controls() {
        use super::is_review_warning_free_ascii;
        let check = |parts: &[&[u8]]| {
            let mut prev_cr = false;
            for part in parts {
                if !is_review_warning_free_ascii(part, &mut prev_cr) {
                    return false;
                }
            }
            !prev_cr
        };
        assert!(check(&[b"hello\tworld\nline2\r\n"]));
        assert!(check(&[b"a".repeat(31).as_slice(), b"\r", b"\nb"]));
        assert!(!check(&[b"hello\r"]));
        assert!(!check(&[b"hello\rworld"]));
        assert!(!check(&[b"hello\x00world"]));
        assert!(!check(&[b"hello\x7fworld"]));
        assert!(!check(&["hello\u{00A0}world".as_bytes()]));
    }

    #[test]
    fn find_nul_byte_checks_every_offset_and_absence() {
        use super::find_nul_byte;
        for len in 0..=33 {
            let clean = vec![b'a'; len];
            assert_eq!(find_nul_byte(&clean), None, "len={len}");
            for pos in 0..len {
                let mut buf = vec![b'a'; len];
                if let Some(slot) = buf.get_mut(pos) {
                    *slot = 0;
                }
                assert_eq!(find_nul_byte(&buf), Some(pos), "len={len}, pos={pos}");
                if let Some(next) = buf.get_mut(pos + 1) {
                    *next = 0;
                    assert_eq!(
                        find_nul_byte(&buf),
                        Some(pos),
                        "first nul len={len}, pos={pos}"
                    );
                }
            }
        }
    }
}
