//! Inspect bytes, measure text, apply a `core@1` publication policy, or compare originals.
#![forbid(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

use bounded_unicode::anatomy::RawSource;
use text_policy::inspection::review::{Medium, ReviewOutcome, ReviewRequest, review};
use text_policy::inspection::{
    DetailRequest, FeatureSelection, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::{
    Action, Admission, BuildError, Edition, Input, LimitBounds, OperationError, Options, PackId,
    PackSet, Policy, PolicyBuilder, PolicyStringError, PolicyStringErrorKind, PresetId, Repertoire,
    Resource, RuleId, Unit,
};

use help::Topic;
use render::Head;

#[path = "inspector/anatomy.rs"]
mod anatomy;
#[path = "inspector/explain.rs"]
mod explain;
#[path = "inspector/facts.rs"]
mod facts;
#[path = "inspector/help.rs"]
mod help;
#[path = "inspector/inventory.rs"]
mod inventory;
// Shared with the library, which keeps them out of its public API.
#[allow(dead_code)]
#[path = "../json.rs"]
mod json;
#[path = "inspector/names.rs"]
mod names;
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
#[path = "inspector/terminal.rs"]
mod terminal;

type ByteSpan = Range<usize>;

const DEFAULT_FINDINGS: usize = 100;

/// The longest policy file read. A pinned string with every rule and limit set is under 1 KiB.
const POLICY_FILE_BYTES: usize = 65_536;

const DEFAULT_INPUT_BYTES: u64 = 131_072;
/// The default output cap per byte of the input cap: 2 MiB at the default input cap.
const OUTPUT_BYTES_PER_INPUT_BYTE: u64 = 16;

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

    const fn to_input(self, bytes: &[u8]) -> Input<'_> {
        match self {
            Self::Utf8 => Input::utf8_bytes(bytes),
            Self::Utf16Le => Input::utf16_le_bytes(bytes),
            Self::Utf16Be => Input::utf16_be_bytes(bytes),
        }
    }
}

struct Args {
    operation: Operation,
    caps: Options,
    findings_cap: usize,
    json: bool,
    detail: bool,
    write: bool,
    /// A policy check that repairs the input fails.
    require_unchanged: bool,
    /// The pinned `tp1:` string that a short `--policy-string` expanded to.
    announce: Option<String>,
}

enum Operation {
    Inspect(OsString, Edition),
    Measure(OsString, Edition),
    Anatomy {
        path: OsString,
        edition: Edition,
        range: Option<ByteSpan>,
        encoding: InputEncoding,
    },
    Explain {
        policy: Box<Policy>,
        label: String,
        path: OsString,
        range: Option<ByteSpan>,
        encoding: InputEncoding,
    },
    Policy {
        policy: Box<Policy>,
        label: String,
        path: OsString,
    },
    Compare(OsString, OsString),
    Target(terminal::Direction, OsString, Edition),
    PrintPolicyString(String),
    Help(Topic),
    Version,
}

fn quote(s: &OsStr) -> String {
    format!("\"{}\"", text_policy::escape(s.as_encoded_bytes()))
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

/// The edition named by `--edition`, or the newest edition this build installs. An edition the
/// build does not install is an error, never replaced by another.
fn select_edition(id: Option<&OsStr>) -> Result<Edition, String> {
    let Some(raw) = id else {
        return Edition::newest().ok_or_else(|| "this build installs no Unicode edition".into());
    };
    raw.to_str().and_then(Edition::from_id).ok_or_else(|| {
        let installed: Vec<&str> = Edition::installed().iter().map(|ed| ed.id()).collect();
        format!(
            "edition {} is not installed in this build (installed: {})",
            quote(raw),
            installed.join(", ")
        )
    })
}

/// Every option, and whether it takes a value.
const OPTIONS: &[(&str, bool)] = &[
    ("--json", false),
    ("--detail", false),
    ("--write", false),
    ("--require-unchanged", false),
    ("--unrestricted", false),
    ("--print-policy-string", false),
    ("--help", false),
    ("--version", false),
    ("--range", true),
    ("--encoding", true),
    ("--policy", true),
    ("--policy-string", true),
    ("--edition", true),
    ("--field", true),
    ("--allow", true),
    ("--reject", true),
    ("--repair", true),
    ("--limit", true),
    ("--input-bytes", true),
    ("--output-bytes", true),
    ("--storage-bytes", true),
    ("--findings", true),
];

/// The options that select a policy.
const POLICY_OPTIONS: &[&str] = &[
    "--policy",
    "--policy-string",
    "--field",
    "--allow",
    "--unrestricted",
    "--reject",
    "--repair",
    "--limit",
];

/// The operations a first word can name.
const OPERATIONS: &[&str] = &[
    "inspect", "measure", "anatomy", "explain", "compare", "target", "facts", "help",
];

fn takes_value(name: &str) -> bool {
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
            let distance = if letters >= 3 && candidate.starts_with(word.as_str()) {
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
    let suggestion = arg.to_str().map_or_else(String::new, |name| {
        let name = name.split_once('=').map_or(name, |(name, _)| name);
        did_you_mean(name, OPTIONS.iter().map(|&(option, _)| option))
    });
    format!(
        "unknown option {}{suggestion} (text-inspect --help lists the options)",
        quote(arg)
    )
}

/// What a value-taking `option` is missing.
fn missing_value(option: &str) -> String {
    let what = match option {
        "--range" => "START..END",
        "--encoding" => "utf8, utf16le or utf16be",
        "--policy" => "a path",
        "--policy-string" => "a policy string",
        "--edition" => "an edition ID",
        "--field" => "a preset ID",
        "--allow" => "a pack ID",
        "--reject" | "--repair" => "a rule ID",
        "--limit" => "UNIT=BOUND",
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

fn parse_rule(option: &str, value: &OsStr) -> Result<RuleId, String> {
    let id = value.to_str().unwrap_or_default();
    id.parse::<RuleId>().map_err(|_| {
        let suggestion = did_you_mean(id, RuleId::ALL.iter().map(RuleId::as_str));
        invalid_value(
            option,
            value,
            format!("not a rule ID{suggestion} (text-inspect --help lists the rules)"),
        )
    })
}

fn parse_preset(value: &OsStr) -> Result<PresetId, String> {
    value
        .to_str()
        .and_then(|id| id.parse::<PresetId>().ok())
        .ok_or_else(|| {
            let ids: Vec<&str> = PresetId::ALL.iter().map(PresetId::as_str).collect();
            invalid_value("--field", value, format!("expected {}", list_or(&ids)))
        })
}

fn parse_pack(value: &OsStr) -> Result<PackId, String> {
    value
        .to_str()
        .and_then(|id| id.parse::<PackId>().ok())
        .ok_or_else(|| {
            let ids: Vec<&str> = PackId::ALL.iter().map(PackId::as_str).collect();
            invalid_value("--allow", value, format!("expected {}", list_or(&ids)))
        })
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

/// The help or version page the arguments ask for: `-h`, `--help`, `-V` or `--version` anywhere
/// before `--`, or a first word `help`. A help page is about the operation the first word names,
/// or a policy check when a policy option is given.
fn requested_page(args: &[OsString]) -> Result<Option<Operation>, String> {
    let (mut help, mut version, mut policy) = (false, false, false);
    let mut words: Vec<&OsStr> = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--") => break,
            Some("-h" | "--help") => help = true,
            Some("-V" | "--version") => version = true,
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

/// The policy selected on the command line, before it is built or read.
struct PolicySelectors {
    policy_file: Option<OsString>,
    policy_string: Option<OsString>,
    actions: Vec<(RuleId, Action)>,
    field: Option<PresetId>,
    packs: Option<PackSet>,
    unrestricted: bool,
    limits: Vec<(Unit, LimitBounds)>,
    edition: Option<OsString>,
}

/// A policy, the label a reader sees for it and, for a short policy string, the pinned string
/// to report.
struct Selected {
    policy: Box<Policy>,
    label: String,
    announce: Option<String>,
}

/// A refused policy string, naming the bytes at fault and, where the parser's words leave it
/// unclear, the cause.
fn policy_string_error(what: &str, text: &[u8], error: &PolicyStringError) -> String {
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
    match error.kind() {
        _ if text.is_empty() => format!(
            "invalid {what}: it is empty; expected a pinned tp1: string or a short form such as \
             prose@1:any"
        ),
        PolicyStringErrorKind::UnsupportedEdition => {
            let installed: Vec<&str> = Edition::installed().iter().map(|ed| ed.id()).collect();
            format!(
                "invalid {what}: edition \"{}\" is not installed in this build (installed: {}) \
                 (bytes {}..{})",
                text_policy::escape(token),
                installed.join(", "),
                span.start,
                span.end
            )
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
        PolicyStringErrorKind::ChecksumMismatch => format!(
            "invalid {what}: its checksum \"{}\" (bytes {}..{}) does not match the rest of the \
             string, so the string or its checksum changed after it was pinned; pin the policy \
             again with --print-policy-string",
            text_policy::escape(token),
            span.start,
            span.end
        ),
        kind => format!("invalid {what}: {kind} {}", at(token)),
    }
}

/// The policy line of a policy file and its line number. The file holds one pinned `tp1:`
/// string on a line ending in LF, CRLF or nothing, and may add blank lines and lines whose
/// first character other than a space or tab is `#`.
fn policy_file_line(bytes: &[u8]) -> Result<(usize, &[u8]), String> {
    let blank = |b: &u8| matches!(b, b' ' | b'\t');
    let mut found: Option<(usize, &[u8])> = None;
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
        if let Some((first, _)) = found {
            return Err(format!(
                "line {number}: a second policy string; a policy file holds one, here on line \
                 {first}"
            ));
        }
        found = Some((number, line));
    }
    found.ok_or_else(|| "it holds no policy string".to_owned())
}

impl PolicySelectors {
    fn any(&self) -> bool {
        self.policy_file.is_some() || self.policy_string.is_some() || self.builder_flags()
    }

    fn builder_flags(&self) -> bool {
        !self.actions.is_empty()
            || self.field.is_some()
            || self.packs.is_some()
            || self.unrestricted
            || !self.limits.is_empty()
    }

    /// Build or read the selected policy. `input` is the path the policy will check, if any.
    fn build(self, input: Option<&OsStr>) -> Result<Selected, String> {
        let builder_flags = self.builder_flags();
        if self.edition.is_some() && (self.policy_string.is_some() || self.policy_file.is_some()) {
            return Err(
                "--edition cannot be combined with --policy or --policy-string, which name their edition"
                    .into(),
            );
        }
        if let Some(text) = self.policy_string {
            if self.policy_file.is_some() || builder_flags {
                return Err(
                    "--policy-string cannot be combined with --policy, --field, --allow, --unrestricted, --reject, --repair, or --limit"
                        .into(),
                );
            }
            let newest = select_edition(None)?;
            let policy =
                Policy::parse_or_expand(text.as_encoded_bytes(), newest).map_err(|error| {
                    policy_string_error("policy string", text.as_encoded_bytes(), &error)
                })?;
            let announce = (policy.as_str().as_bytes() != text.as_encoded_bytes())
                .then(|| policy.as_str().to_owned());
            return Ok(Selected {
                label: render::policy_label(&policy),
                policy: Box::new(policy),
                announce,
            });
        }
        if let Some(policy_path) = self.policy_file {
            if builder_flags {
                return Err(
                    "--policy cannot be combined with --field, --allow, --unrestricted, --reject, --repair, or --limit"
                        .into(),
                );
            }
            if policy_path == "-" && input.is_some_and(|path| path == "-") {
                return Err("only one input can be stdin".into());
            }
            let bytes = read_input(&policy_path, POLICY_FILE_BYTES)
                .map_err(|error| format!("cannot read {} ({error})", quote(&policy_path)))?;
            if bytes.len() > POLICY_FILE_BYTES {
                return Err(format!(
                    "policy file {} exceeds {POLICY_FILE_BYTES} bytes",
                    quote(&policy_path)
                ));
            }
            let what = |line: Option<usize>| {
                let file = quote(&policy_path);
                line.map_or_else(
                    || format!("policy file {file}"),
                    |line| format!("policy file {file}, line {line}"),
                )
            };
            let (number, pinned) = policy_file_line(&bytes)
                .map_err(|cause| format!("invalid {}: {cause}", what(None)))?;
            let policy = Policy::parse(pinned).map_err(|error| {
                let message = policy_string_error(&what(Some(number)), pinned, &error);
                if pinned.starts_with(b"tp") {
                    message
                } else {
                    format!(
                        "{message}; a policy file holds a pinned tp1: string, which \
                         --print-policy-string prints for a short form"
                    )
                }
            })?;
            return Ok(Selected {
                label: render::policy_label(&policy),
                policy: Box::new(policy),
                announce: None,
            });
        }
        if self.unrestricted && self.packs.is_some() {
            return Err("--unrestricted cannot be combined with --allow".into());
        }
        let edition = select_edition(self.edition.as_deref())?;
        let mut builder = PolicyBuilder::new(edition);
        let repertoire = if let Some(preset) = self.field {
            builder = builder.preset(preset);
            if self.unrestricted {
                Repertoire::unrestricted()
            } else {
                let missing = || BuildError::MissingRepertoire.to_string();
                Repertoire::packs(self.packs.ok_or_else(missing)?)
            }
        } else {
            if self.unrestricted {
                return Err("--unrestricted requires --field prose@1 or --field label@1".into());
            }
            self.packs
                .map_or_else(Repertoire::unrestricted, Repertoire::packs)
        };
        builder = builder.repertoire(repertoire);
        for (rule, action) in self.actions {
            builder = builder.action(rule, action);
        }
        for (unit, bounds) in self.limits {
            builder = builder.limit(unit, bounds);
        }
        let policy = builder.build().map_err(|error| error.to_string())?;
        Ok(Selected {
            label: render::policy_label(&policy),
            policy: Box::new(policy),
            announce: None,
        })
    }
}

/// The default output cap: [`OUTPUT_BYTES_PER_INPUT_BYTE`] per byte of the input cap, never less
/// than at the default input cap, so that raising the input cap raises it too.
const fn default_output_bytes(input_bytes: u64) -> u64 {
    let scaled = input_bytes.saturating_mul(OUTPUT_BYTES_PER_INPUT_BYTE);
    let floor = DEFAULT_INPUT_BYTES * OUTPUT_BYTES_PER_INPUT_BYTE;
    if scaled > floor { scaled } else { floor }
}

/// Why `operation`, which works without storage the engine counts, does not take
/// `--storage-bytes`.
fn no_storage(operation: &str, bounded_by: &str) -> String {
    format!(
        "{operation} does not take --storage-bytes: it uses none of the engine's working storage, \
         and {bounded_by} what it holds"
    )
}

fn parse(args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let args = split_option_values(args, takes_value);
    let mut options = Args {
        operation: Operation::Help(Topic::Reference),
        caps: Options::for_max_input(DEFAULT_INPUT_BYTES),
        findings_cap: DEFAULT_FINDINGS,
        json: false,
        detail: false,
        write: false,
        require_unchanged: false,
        announce: None,
    };
    if let Some(page) = requested_page(&args)? {
        options.operation = page;
        return Ok(options);
    }
    let mut actions: Vec<(RuleId, Action)> = Vec::new();
    let mut policy_file: Option<OsString> = None;
    let mut policy_string: Option<OsString> = None;
    let mut print_policy_string = false;
    let mut field: Option<PresetId> = None;
    let mut packs: Option<PackSet> = None;
    let mut unrestricted = false;
    let mut limits: Vec<(Unit, LimitBounds)> = Vec::new();
    let mut range: Option<ByteSpan> = None;
    let mut encoding: Option<InputEncoding> = None;
    let mut edition: Option<OsString> = None;
    let mut input_bytes = DEFAULT_INPUT_BYTES;
    let mut output_bytes: Option<u64> = None;
    let mut storage_bytes: Option<u64> = None;
    // The first policy option given, which an operation that takes no policy names.
    let mut policy_option: Option<&str> = None;
    let mut positional = false;
    let mut words = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if positional || arg == "-" || !arg.as_encoded_bytes().starts_with(b"-") {
            words.push((arg, positional));
            continue;
        }
        if arg == "--" {
            positional = true;
            continue;
        }
        let Some(&(option, needs_value)) = OPTIONS.iter().find(|&&(name, _)| arg == name) else {
            if let Some((name, _)) = arg.to_str().and_then(|s| s.split_once('='))
                && OPTIONS
                    .iter()
                    .any(|&(option, value)| !value && option == name)
            {
                return Err(format!("{name} takes no value"));
            }
            return Err(unknown_option(&arg));
        };
        let value = if needs_value {
            args.next().ok_or_else(|| missing_value(option))?
        } else {
            OsString::new()
        };
        if POLICY_OPTIONS.contains(&option) {
            policy_option.get_or_insert(option);
        }
        let once = |given: bool| {
            if given {
                Err(format!("{option} is given twice; give it once"))
            } else {
                Ok(())
            }
        };
        match option {
            "--json" => options.json = true,
            "--detail" => options.detail = true,
            "--write" => options.write = true,
            "--require-unchanged" => options.require_unchanged = true,
            "--unrestricted" => unrestricted = true,
            "--print-policy-string" => print_policy_string = true,
            "--range" => {
                once(range.is_some())?;
                range = Some(parse_range(&value)?);
            }
            "--encoding" => {
                once(encoding.is_some())?;
                let parsed = value.to_str().and_then(InputEncoding::parse);
                encoding = Some(parsed.ok_or_else(|| {
                    invalid_value(option, &value, "expected utf8, utf16le or utf16be")
                })?);
            }
            "--policy" => {
                once(policy_file.is_some())?;
                policy_file = Some(value);
            }
            "--policy-string" => {
                once(policy_string.is_some())?;
                policy_string = Some(value);
            }
            "--edition" => {
                once(edition.is_some())?;
                edition = Some(value);
            }
            "--field" => {
                once(field.is_some())?;
                field = Some(parse_preset(&value)?);
            }
            "--allow" => {
                let pack = parse_pack(&value)?;
                match &mut packs {
                    Some(set) => set.insert(pack),
                    None => packs = Some(PackSet::single(pack)),
                }
            }
            "--limit" => {
                let (unit, bounds) = parse_limit(&value)?;
                if limits.iter().any(|&(used, _)| used == unit) {
                    return Err(format!(
                        "repeated {} limit; give both bounds in one --limit {}=MIN..MAX",
                        unit.id(),
                        unit.id()
                    ));
                }
                limits.push((unit, bounds));
            }
            "--reject" | "--repair" => {
                let rule = parse_rule(option, &value)?;
                let action = if option == "--reject" {
                    Action::Reject
                } else {
                    Action::Repair
                };
                match actions.iter().find(|&&(used, _)| used == rule) {
                    Some(&(_, used)) if used == action => {}
                    Some(_) => {
                        return Err(format!("{rule} takes either --reject or --repair"));
                    }
                    None => actions.push((rule, action)),
                }
            }
            "--input-bytes" => input_bytes = parse_count(option, &value)?,
            "--output-bytes" => output_bytes = Some(parse_count(option, &value)?),
            "--storage-bytes" => storage_bytes = Some(parse_count(option, &value)?),
            _ => {
                let count = parse_count(option, &value)?;
                options.findings_cap = usize::try_from(count).unwrap_or(usize::MAX);
            }
        }
    }
    let caps = Options::for_max_input(input_bytes)
        .with_output_bytes(output_bytes.unwrap_or_else(|| default_output_bytes(input_bytes)));
    options.caps = match storage_bytes {
        Some(bytes) => caps.with_storage_bytes(bytes),
        None => caps,
    };
    if options.write {
        for (given, option) in [(options.json, "--json"), (options.detail, "--detail")] {
            if given {
                return Err(format!(
                    "--write cannot be combined with {option}: --write puts only the accepted \
                     bytes on standard output"
                ));
            }
        }
    }
    let selectors = PolicySelectors {
        policy_file,
        policy_string,
        actions,
        field,
        packs,
        unrestricted,
        limits,
        edition: edition.clone(),
    };
    if print_policy_string {
        if !words.is_empty() {
            return Err("--print-policy-string takes no input path or operation".into());
        }
        if options.json || options.detail || options.write || range.is_some() || encoding.is_some()
        {
            return Err(
                "--print-policy-string cannot be combined with --json, --detail, --write, --range, or --encoding"
                    .into(),
            );
        }
        if !selectors.any() {
            return Err(
                "--print-policy-string requires --policy, --policy-string, --field, --allow, --reject, --repair, or --limit"
                    .into(),
            );
        }
        let policy_string = selectors.build(None)?.policy.as_str().to_owned();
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
    let paths: Vec<&OsString> = paths.iter().map(|(path, _)| path).collect();
    let one_path = |name: &str| match paths.as_slice() {
        [] => Ok(OsString::from("-")),
        [path] => Ok((*path).clone()),
        more => Err(format!(
            "{name} takes one input path, but got {}; check one file per run",
            more.len()
        )),
    };
    let takes_policy = matches!(operation, "" | "explain");
    if !takes_policy && let Some(given) = policy_option {
        return Err(format!(
            "{operation} does not take a policy, but {given} was given; to check the input \
             against the policy, leave out \"{operation}\" (text-inspect help policy)"
        ));
    }
    if range.is_some() && !matches!(operation, "anatomy" | "explain") {
        return Err("--range is only supported with anatomy or explain".into());
    }
    if encoding.is_some() && !matches!(operation, "anatomy" | "explain") {
        return Err(
            "--encoding is only supported with anatomy or explain; other operations read UTF-8"
                .into(),
        );
    }
    if options.write && !(operation.is_empty() && policy_option.is_some()) {
        return Err(if operation.is_empty() {
            "--write requires a policy: --policy, --policy-string, --field, --allow, --reject, \
             --repair, or --limit (text-inspect help policy)"
                .to_owned()
        } else {
            format!(
                "--write cannot be used with {operation}; it writes the output of a policy check"
            )
        });
    }
    if options.require_unchanged && !(operation.is_empty() && policy_option.is_some()) {
        return Err(
            "--require-unchanged requires a policy check: --policy, --policy-string, --field, \
             --allow, --reject, --repair, or --limit (text-inspect help policy)"
                .into(),
        );
    }
    let selected_edition = || select_edition(edition.as_deref());
    options.operation = match operation {
        "anatomy" => {
            if storage_bytes.is_some() {
                return Err(no_storage("anatomy", "--input-bytes and --findings bound"));
            }
            Operation::Anatomy {
                path: one_path("anatomy")?,
                edition: selected_edition()?,
                range,
                encoding: encoding.unwrap_or(InputEncoding::Utf8),
            }
        }
        "explain" => {
            if policy_option.is_none() {
                return Err(
                    "explain requires a policy: --policy, --policy-string, --field, --allow, \
                     --reject, --repair, or --limit (text-inspect help policy)"
                        .into(),
                );
            }
            let path = one_path("explain")?;
            let Selected {
                policy,
                label,
                announce,
            } = selectors.build(Some(&path))?;
            options.announce = announce;
            Operation::Explain {
                policy,
                label,
                path,
                range,
                encoding: encoding.unwrap_or(InputEncoding::Utf8),
            }
        }
        "measure" => Operation::Measure(one_path("measure")?, selected_edition()?),
        "inspect" => Operation::Inspect(one_path("inspect")?, selected_edition()?),
        "compare" => {
            let [before, after] = paths.as_slice() else {
                return Err(format!(
                    "compare requires two paths, BEFORE and AFTER, but got {}",
                    paths.len()
                ));
            };
            if edition.is_some() {
                return Err("compare compares bytes and takes no --edition".into());
            }
            if storage_bytes.is_some() {
                return Err(no_storage("compare", "--input-bytes bounds"));
            }
            if *before == "-" && *after == "-" {
                return Err("only one comparison input can be stdin".into());
            }
            Operation::Compare((*before).clone(), (*after).clone())
        }
        "target" => {
            let (target, file) = match paths.as_slice() {
                [id, file] if *id == "terminal-output" => (terminal::Direction::Output, file),
                [id, file] if *id == "terminal-paste" => (terminal::Direction::Paste, file),
                [id, _] => {
                    return Err(format!(
                        "unknown target {} (targets: terminal-output, terminal-paste)",
                        quote(id)
                    ));
                }
                _ => {
                    return Err(
                        "target requires terminal-output or terminal-paste and a FILE \
                                (- for standard input)"
                            .into(),
                    );
                }
            };
            if storage_bytes.is_some() {
                return Err(no_storage(
                    &format!("target {}", target.id()),
                    "--input-bytes and --findings bound",
                ));
            }
            Operation::Target(target, (*file).clone(), selected_edition()?)
        }
        "facts" => {
            return Err("facts takes its options after it: text-inspect facts --help".into());
        }
        _ if policy_option.is_some() => {
            let path = one_path("a policy check")?;
            let Selected {
                policy,
                label,
                announce,
            } = selectors.build(Some(&path))?;
            options.announce = announce;
            Operation::Policy {
                policy,
                label,
                path,
            }
        }
        _ => match words.as_slice() {
            [] | [_] => Operation::Inspect(one_path("inspect")?, selected_edition()?),
            // A first word that names no file and looks like a word, not a path, was meant as an
            // operation.
            [(first, false), ..]
                if !Path::new(first).exists()
                    && first
                        .to_str()
                        .is_some_and(|word| !word.contains(['.', '/', '\\'])) =>
            {
                let suggestion = did_you_mean(
                    first.to_str().unwrap_or_default(),
                    OPERATIONS.iter().copied(),
                );
                return Err(format!(
                    "unknown operation {}{suggestion} (operations: {})",
                    quote(first),
                    OPERATIONS.join(", ")
                ));
            }
            more => {
                return Err(format!(
                    "expected one input path, but got {}; text-inspect checks one file per run",
                    more.len()
                ));
            }
        },
    };
    Ok(options)
}

fn read_input(path: &OsStr, limit: usize) -> io::Result<Vec<u8>> {
    fn read_bounded(reader: impl Read, limit: usize) -> io::Result<Vec<u8>> {
        let cap = u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX);
        let mut bytes = Vec::new();
        reader.take(cap).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    if path == "-" {
        read_bounded(io::stdin().lock(), limit)
    } else {
        read_bounded(File::open(Path::new(path))?, limit)
    }
}

/// What a report concludes. Each conclusion has its own JSON outcome and human verdict.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    /// The policy accepts the input, the inputs are equal, a terminal check found nothing, or
    /// measure or anatomy read valid input.
    Pass,
    /// `inspect` completed and found nothing that warns.
    Clear,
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
    /// needed more output or storage than its cap, or it failed.
    Stopped(OperationError),
}

impl Status {
    const fn exit(self) -> u8 {
        match self {
            Self::Pass | Self::Clear => 0,
            Self::Refuse | Self::Changed | Self::Different | Self::Attention | Self::Invalid => 1,
            Self::Stopped(_) => 3,
        }
    }

    const fn outcome_id(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Clear => "clear",
            Self::Changed => "changed",
            Self::Refuse => "refuse",
            Self::Different => "different",
            Self::Attention => "attention",
            Self::Invalid => "invalid",
            Self::Stopped(error) => render::stop_outcome(error),
        }
    }
}

/// `Err` when an input of `len` bytes is longer than the input cap. Operations the CLI runs
/// itself check this before they examine the input; library operations check it themselves.
fn admit(len: usize, caps: Options) -> Result<(), OperationError> {
    match u64::try_from(len) {
        Ok(len) if len <= caps.input_bytes() => Ok(()),
        _ => Err(OperationError::InputTooLarge {
            limit: caps.input_bytes(),
        }),
    }
}

/// The input cap as a read limit.
fn input_cap(caps: Options) -> usize {
    usize::try_from(caps.input_bytes()).unwrap_or(usize::MAX)
}

fn read(path: &OsStr, limit: usize) -> Result<Vec<u8>, (u8, String)> {
    read_input(path, limit).map_err(|error| (2, format!("cannot read {} ({error})", quote(path))))
}

fn output_error(error: io::Error) -> (u8, String) {
    (2, format!("cannot write output ({error})"))
}

/// Write `line` to standard error. A standard error that cannot be written has no reader to
/// tell, so the failure is ignored and the exit status still reports the outcome.
fn warn(line: impl std::fmt::Display) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}

/// Standard output, written through a descriptor of its own so that a closed or read-only
/// standard output is an error, which `io::stdout` hides. When the reader stops reading, as
/// `head -c1` does, the rest of the output is dropped quietly and `reader_left` is set.
pub(crate) struct Stdout {
    #[cfg(unix)]
    file: File,
    #[cfg(not(unix))]
    file: io::Stdout,
    reader_left: bool,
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
            reader_left: false,
        })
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
}

impl Write for Stdout {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.reader_left {
            return Ok(bytes.len());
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

/// Report an operation that gave no result, and return its exit status.
fn stop(
    out: &mut render::Output,
    args: &Args,
    head: Head<'_>,
    paths: &[(&str, &OsStr)],
    error: OperationError,
) -> Result<u8, (u8, String)> {
    // An input over its cap is the first path unless the caller named another.
    let head = match (head.subject, paths.first()) {
        (None, Some(&first)) => head.with_subject(first),
        _ => head,
    };
    let status = render::stopped(out, args, head.with_status(Status::Stopped(error)), paths)?;
    Ok(status.exit())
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

/// Check `file` against `policy`: write the accepted bytes for `--write`, else report.
fn run_admission(
    out: &mut render::Output,
    args: &Args,
    head: Head<'_>,
    policy: &Policy,
    file: &OsStr,
    stdout: &mut Stdout,
) -> Result<u8, (u8, String)> {
    let input = read(file, input_cap(args.caps))?;
    let options = args.caps.with_diagnostic(args.detail);
    let admission = match policy.admit(Input::utf8_bytes(&input), &options) {
        Ok(admission) => admission,
        Err(error) => return stop(out, args, head, &[("path", file)], error),
    };
    let status = match &admission {
        Admission::Pass(accepted) if args.require_unchanged && !accepted.repairs().is_empty() => {
            Status::Changed
        }
        Admission::Pass(_) => Status::Pass,
        Admission::Refuse(_) => Status::Refuse,
    };
    if args.write
        && status == Status::Pass
        && let Admission::Pass(accepted) = &admission
    {
        let bytes = accepted.as_str().as_bytes();
        let limit = args.caps.output_bytes();
        if u64::try_from(bytes.len()).map_or(true, |len| len > limit) {
            let error = OperationError::Capacity {
                resource: Resource::Output,
                limit,
            };
            return stop(out, args, head, &[("path", file)], error);
        }
        stdout
            .write_all(bytes)
            .and_then(|()| stdout.flush())
            .map_err(output_error)?;
        if stdout.reader_left() {
            // The accepted bytes were not delivered: an error, but the reader left, so quietly.
            return Err((2, String::new()));
        }
        let repairs = accepted.repairs().len();
        let mut line = format!("{}: ", head.name());
        let _ = render::pass_words(&mut line, head.name(), repairs);
        warn(format_args!(
            "{line} | {} output byte{} | edition {}",
            bytes.len(),
            render::s(bytes.len()),
            policy.edition().id()
        ));
        return Ok(status.exit());
    }
    let head = head.with_status(status);
    let status = render::admission(out, args, head, file, &input, policy, &admission)?;
    Ok(status.exit())
}

/// Review what in `file` deserves attention: `review@1` over the file as it is.
fn run_review(
    out: &mut render::Output,
    args: &Args,
    file: &OsStr,
    edition: Edition,
) -> Result<u8, (u8, String)> {
    let name = if file == "-" {
        "standard input".to_owned()
    } else {
        file.to_string_lossy().into_owned()
    };
    let head = Head::named("inspect", &name, Status::Clear);
    let input = read(file, input_cap(args.caps))?;
    let request = ReviewRequest::new(edition, Medium::File)
        .map_err(|error| (2, error.to_string()))?
        .shown(args.findings_cap);
    let status = match review(Input::utf8_bytes(&input), &request, &args.caps) {
        Ok(ReviewOutcome::Complete(review)) => {
            let status = match review.outcome() {
                text_policy::inspection::review::Outcome::Clear => Status::Clear,
                _ => Status::Attention,
            };
            render::review(
                out,
                args,
                head.with_status(status),
                file,
                &input,
                &request,
                Ok(&review),
            )?
        }
        Ok(ReviewOutcome::InvalidEncoding(failure)) => {
            let head = head.with_status(Status::Invalid);
            render::review(out, args, head, file, &input, &request, Err(&failure))?
        }
        Err(error) => return stop(out, args, head, &[("path", file)], error),
    };
    Ok(status.exit())
}

/// Check that `file` is valid UTF-8 and count it.
fn run_measure(
    out: &mut render::Output,
    args: &Args,
    file: &OsStr,
    edition: Edition,
) -> Result<u8, (u8, String)> {
    let head = Head::plain("measure", Status::Pass);
    let input = read(file, input_cap(args.caps))?;
    let request = InspectionRequest::new(edition)
        .map_err(|error| (2, error.to_string()))?
        .features(FeatureSelection::PROPERTIES)
        .detail(DetailRequest::NONE);
    let status = match inspect(Input::utf8_bytes(&input), &request, &args.caps) {
        Ok(InspectionOutcome::Complete(inspection)) => {
            render::measure(out, args, head, edition, file, &input, Ok(&inspection))?
        }
        Ok(InspectionOutcome::InvalidEncoding(failure)) => {
            let head = head.with_status(Status::Invalid);
            render::measure(out, args, head, edition, file, &input, Err(&failure))?
        }
        Err(error) => return stop(out, args, head, &[("path", file)], error),
    };
    Ok(status.exit())
}

fn run(args: Args, stdout: &mut Stdout) -> Result<u8, (u8, String)> {
    let caps = args.caps;
    let input_cap = input_cap(caps);
    let output_cap = usize::try_from(caps.output_bytes()).unwrap_or(usize::MAX);
    let mut out = render::Output::new(output_cap);
    if let Some(pinned) = &args.announce {
        warn(format_args!("policy: {pinned}"));
    }

    let exit = match &args.operation {
        Operation::PrintPolicyString(policy_string) => {
            writeln!(stdout, "{policy_string}").map_err(output_error)?;
            return Ok(0);
        }
        Operation::Help(topic) => {
            help::write(stdout, *topic).map_err(output_error)?;
            return Ok(0);
        }
        Operation::Version => {
            writeln!(
                stdout,
                "text-inspect {} ({})",
                env!("CARGO_PKG_VERSION"),
                env!("TEXT_INSPECT_SOURCE_REVISION")
            )
            .map_err(output_error)?;
            return Ok(0);
        }
        Operation::Inspect(file, edition) => run_review(&mut out, &args, file, *edition)?,
        Operation::Measure(file, edition) => run_measure(&mut out, &args, file, *edition)?,
        Operation::Policy {
            policy,
            label,
            path,
        } => {
            let head = Head::labelled("admit", label, Status::Pass);
            run_admission(&mut out, &args, head, policy, path, stdout)?
        }
        Operation::Compare(before, after) => {
            let head = Head::plain("compare", Status::Pass);
            let paths = [("before", before.as_os_str()), ("after", after.as_os_str())];
            // The input cap bounds each input on its own.
            let a = read(before, input_cap)?;
            let b = if admit(a.len(), caps).is_ok() {
                read(after, input_cap)?
            } else {
                Vec::new()
            };
            let over = [(&a, paths[0]), (&b, paths[1])]
                .into_iter()
                .find_map(|(bytes, subject)| Some((admit(bytes.len(), caps).err()?, subject)));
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
                    render::compare(&mut out, &args, head, before, after, &a, &b, difference)?
                        .exit()
                }
                Some((error, subject)) => {
                    stop(&mut out, &args, head.with_subject(subject), &paths, error)?
                }
            }
        }
        Operation::Anatomy {
            path,
            edition,
            range,
            encoding,
        } => anatomy::run_anatomy(&mut out, &args, *edition, path, range.clone(), *encoding)?,
        Operation::Explain {
            policy,
            label,
            path,
            range,
            encoding,
        } => explain::run_explain(
            &mut out,
            &args,
            policy,
            label,
            path,
            range.clone(),
            *encoding,
        )?,
        Operation::Target(direction, file, edition) => {
            let head = Head::labelled("target", direction.id(), Status::Pass);
            let bytes = read(file, input_cap)?;
            match admit(bytes.len(), caps) {
                Ok(()) => {
                    let check = terminal::check(*direction, *edition, &bytes, args.findings_cap);
                    let head = head.with_status(check.status);
                    render::terminal(&mut out, &args, head, *edition, file, &bytes, &check)?.exit()
                }
                Err(error) => stop(&mut out, &args, head, &[("path", file)], error)?,
            }
        }
    };

    if args.write {
        let _ = io::stderr().lock().write_all(out.as_bytes());
    } else {
        stdout
            .write_all(out.as_bytes())
            .and_then(|()| stdout.flush())
            .map_err(output_error)?;
    }
    Ok(exit)
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let result = Stdout::open()
        .map_err(|error| (2, format!("cannot use standard output ({error})")))
        .and_then(|mut stdout| {
            if args.peek().is_some_and(|first| first == "facts") {
                facts::run(args.skip(1), &mut stdout)
            } else {
                parse(args)
                    .map_err(|message| (2, message))
                    .and_then(|args| run(args, &mut stdout))
            }
        });
    match result {
        Ok(code) => ExitCode::from(code),
        Err((code, message)) => {
            // An empty message is an error already shown, or one with no reader to tell.
            if !message.is_empty() {
                warn(format_args!("text-inspect: {message}"));
            }
            ExitCode::from(code)
        }
    }
}
