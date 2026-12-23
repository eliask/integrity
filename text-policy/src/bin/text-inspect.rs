//! Inspect bytes, measure text, apply a `core@1` publication policy, or compare originals.
#![forbid(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

use bounded_unicode::anatomy::RawSource;
use text_policy::inspection::{
    DetailRequest, FeatureSelection, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::{
    Action, Admission, BuildError, Edition, Input, LimitBounds, OperationError, Options, PackId,
    PackSet, Policy, PolicyBuilder, PolicyStringError, PresetId, Repertoire, Resource, RuleId,
    Unit,
};

use render::Head;

#[path = "inspector/anatomy.rs"]
mod anatomy;
#[path = "inspector/explain.rs"]
mod explain;
#[path = "inspector/facts.rs"]
mod facts;
#[path = "inspector/inventory.rs"]
mod inventory;
// Shared with the library, which keeps them out of its public API.
#[allow(dead_code)]
#[path = "../json.rs"]
mod json;
#[path = "inspector/names.rs"]
mod names;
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
const DEFAULT_OUTPUT_BYTES: u64 = 2_097_152;

const HELP: &str = "\
Inspect source bytes or run one named operation.

Usage:
  text-inspect [--edition ID] [FILE|-]
  text-inspect measure [--edition ID] [FILE|-]
  text-inspect anatomy [--edition ID] [--range START..END] [--encoding utf8|utf16le|utf16be] [FILE|-]
  text-inspect explain [--range START..END] [--encoding utf8|utf16le|utf16be]
                       (--policy POLICY_FILE | --policy-string STRING | --field ID ... | --reject ID ...) [FILE|-]
  text-inspect --policy POLICY_FILE [FILE|-]
  text-inspect --policy-string STRING [FILE|-]
  text-inspect --field ID (--allow PACK... | --unrestricted) [--reject ID]... [--repair ID]... [--limit UNIT=MAX] [--edition ID] [FILE|-]
  text-inspect [--reject ID]... [--repair ID]... [--allow PACK]... [--limit UNIT=MAX] [--edition ID] [FILE|-]
  text-inspect --print-policy-string (--policy POLICY_FILE | --policy-string STRING | --field ID ... | --reject ID ...)
  text-inspect compare BEFORE AFTER
  text-inspect target code-bidi [--edition ID] FILE
  text-inspect target terminal [--edition ID] FILE
  text-inspect facts --help   (experimental: count what texts contain, in JSON)

Inspection reads stdin by default. Use - for stdin or -- before a literal path.
anatomy decodes the verified scalar prefix (stopping cleanly at malformed UTF-8 or unpaired
UTF-16 surrogates) and prints per-scalar spans, hex, UCD properties, raw scripts, and graphemes.
explain requires a policy selector (--policy, --policy-string, --field, --allow, --reject,
--repair, or --limit) and emits compiler-diagnostic admission evidence and repairs/provenance.
--range START..END restricts anatomy display or highlights/filters explain output using half-open
original byte coordinates (validated against the input length).
--encoding selects input decoding for anatomy or explain: utf8 (default), utf16le, utf16be.
Report options: --detail, --json (schema 6).
";

const HELP_POLICY: &str = "\
Length limits: bytes, scalars, utf16, graphemes. Repeat --limit for different units.
--policy FILE loads a pinned tp1: policy string from a file, optionally followed by one newline.
--policy-string STRING loads a pinned tp1: string, or a short form such as label@1:any or
           prose@1:any:line-end-whitespace@1=reject, which uses this build's newest edition and
           prints the tp1: string it expands to on stderr.
--edition ID selects the Unicode edition for a policy built from --field, --allow, --reject,
           --repair or --limit, and for inspect, measure, anatomy and target. It defaults to the
           newest edition this build installs. A pinned policy names its own edition.
--print-policy-string prints the selected policy's tp1: string instead of checking input.
--field ID starts from the rules of a preset (prose@1 or label@1) and takes --allow PACK or
           --unrestricted; --reject and --repair then change single rules.
--unrestricted selects an unrestricted repertoire for --field prose@1 or --field label@1.
Packs: latin@1, greek-limited@1, cyrillic-limited@1, cjk-limited@1.
Repeat --allow to select a union of writing-system packs (defaults to unrestricted when no --field is given).
Repairs run in fixed core@1 order: cr@1, soft-hyphens@1, paste-debris@1, space-variants@1,
hyphen-variants@1, line-end-whitespace@1, outer-whitespace@1, non-nfc@1. Rejected rules guard the
candidate before NFC and every selected rule must pass on the output.
--write writes passing accepted output bytes to stdout and a status headline to stderr.
A refusal names its first violation, the check that failed and the exact count per rule, limit
or repertoire; --detail lists the violations kept and the refused value at that check.
Outcomes (JSON \"outcome\" and exit status):
  pass           0  valid input, accepted text, identical bytes or nothing to flag
  refuse         1  the policy refuses the input, including malformed input at ingress
  invalid        1  inspect, measure, anatomy or target terminal read malformed input
  different      1  compare found a differing byte
  attention      1  target terminal found bytes that can act on a terminal or its reader
  not-evaluated  3  an input is longer than --input-bytes
  stopped        3  the operation or its report needs more output or storage than its cap
Usage, I/O and internal errors exit 2. When the reader of standard output stops early, as
head does, a report ends quietly with its outcome's exit status, and --write exits 2 quietly,
since the accepted bytes were not all delivered.
";

/// The caps paragraph of the help, which names the default storage cap this build computes.
fn write_caps_help(out: &mut impl Write) -> io::Result<()> {
    let storage = Options::for_max_input(DEFAULT_INPUT_BYTES).storage_bytes();
    write!(
        out,
        "\
Caps: --input-bytes {DEFAULT_INPUT_BYTES} (each input; both together for compare),
      --output-bytes {DEFAULT_OUTPUT_BYTES} (text an operation produces, and the whole report),
      --storage-bytes {storage} (working storage; the default scales with --input-bytes),
      --findings {DEFAULT_FINDINGS} (entries listed per report section).
An input longer than the input cap is not evaluated. An operation that needs more output or
storage than its cap stops with no result; JSON reports give the \"error\" and the \"limit\".
A report longer than the output cap leaves out optional detail (texts, further list entries)
and says it was cut. It always keeps the outcome, operation, label, path, policy and edition,
a refusal's check, counts and first violation, and a pass's counts and number of repairs; when
even those do not fit, the report stops with the error \"output_capacity\".
"
    )
}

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
        path: OsString,
        range: Option<ByteSpan>,
        encoding: InputEncoding,
    },
    Policy {
        policy: Box<Policy>,
        path: OsString,
    },
    Compare(OsString, OsString),
    Target(Target, OsString, Edition),
    PrintPolicyString(String),
    Help,
    Version,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    CodeBidi,
    Terminal,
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

/// The policy selected on the command line, before it is built or read.
struct PolicySelectors {
    policy_file: Option<OsString>,
    policy_string: Option<OsString>,
    actions: Vec<(RuleId, Action)>,
    field: Option<OsString>,
    packs: Option<PackSet>,
    unrestricted: bool,
    limits: Vec<(Unit, u64)>,
    edition: Option<OsString>,
}

/// A policy and, for a short policy string, the pinned string to report.
struct Selected {
    policy: Box<Policy>,
    announce: Option<String>,
}

/// A refused policy string, naming the bytes at fault.
fn policy_string_error(what: &str, text: &[u8], error: &PolicyStringError) -> String {
    let span = error.span();
    match text.get(span.clone()).filter(|token| !token.is_empty()) {
        Some(token) => format!(
            "invalid {what}: {} at \"{}\" (bytes {}..{})",
            error.kind(),
            text_policy::escape(token),
            span.start,
            span.end
        ),
        None => format!("invalid {what}: {}", error.kind()),
    }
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
            // A policy file is the pinned string, optionally followed by one newline.
            let pinned = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
            let policy = Policy::parse(pinned)
                .map_err(|error| policy_string_error("policy file", pinned, &error))?;
            return Ok(Selected {
                policy: Box::new(policy),
                announce: None,
            });
        }
        if self.unrestricted && self.packs.is_some() {
            return Err("--unrestricted cannot be combined with --allow".into());
        }
        let edition = select_edition(self.edition.as_deref())?;
        let mut builder = PolicyBuilder::new(edition);
        let repertoire = if let Some(field) = self.field {
            let invalid = || format!("invalid value {} for \"--field\"", quote(&field));
            let id = field.to_str().ok_or_else(invalid)?;
            builder = builder.preset(id.parse::<PresetId>().map_err(|_| invalid())?);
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
        for (unit, max) in self.limits {
            builder = builder.limit(
                unit,
                LimitBounds {
                    min: None,
                    max: Some(max),
                },
            );
        }
        let policy = builder.build().map_err(|error| error.to_string())?;
        Ok(Selected {
            policy: Box::new(policy),
            announce: None,
        })
    }
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut options = Args {
        operation: Operation::Help,
        caps: Options::for_max_input(DEFAULT_INPUT_BYTES),
        findings_cap: DEFAULT_FINDINGS,
        json: false,
        detail: false,
        write: false,
        announce: None,
    };
    let mut actions: Vec<(RuleId, Action)> = Vec::new();
    let mut policy_file: Option<OsString> = None;
    let mut policy_string: Option<OsString> = None;
    let mut print_policy_string = false;
    let mut field: Option<OsString> = None;
    let mut packs: Option<PackSet> = None;
    let mut unrestricted = false;
    let mut limits = Vec::new();
    let mut range: Option<ByteSpan> = None;
    let mut encoding: Option<InputEncoding> = None;
    let mut edition: Option<OsString> = None;
    let mut input_bytes = DEFAULT_INPUT_BYTES;
    let mut output_bytes = DEFAULT_OUTPUT_BYTES;
    let mut storage_bytes: Option<u64> = None;
    let mut positional = false;
    let mut words = Vec::new();
    while let Some(arg) = args.next() {
        if positional {
            words.push((arg, true));
            continue;
        }
        match arg.to_str() {
            Some("--") => positional = true,
            Some("--json") => options.json = true,
            Some("--detail") => options.detail = true,
            Some("--write") => options.write = true,
            Some("--unrestricted") => unrestricted = true,
            Some("--print-policy-string") => print_policy_string = true,
            Some("--range") => {
                if range.is_some() {
                    return Err("specify at most one --range".into());
                }
                let value = args
                    .next()
                    .ok_or_else(|| format!("{} requires START..END", quote(&arg)))?;
                range = Some(parse_range(&value)?);
            }
            Some("--encoding") => {
                if encoding.is_some() {
                    return Err("specify at most one --encoding".into());
                }
                let value = args
                    .next()
                    .ok_or_else(|| format!("{} requires utf8, utf16le, or utf16be", quote(&arg)))?;
                let invalid = || {
                    format!(
                        "invalid value {} for \"--encoding\" (expected utf8, utf16le, or utf16be)",
                        quote(&value)
                    )
                };
                let enc = value
                    .to_str()
                    .and_then(InputEncoding::parse)
                    .ok_or_else(invalid)?;
                encoding = Some(enc);
            }
            Some("--policy") => {
                if policy_file.is_some() {
                    return Err("select one policy file".into());
                }
                let value = args
                    .next()
                    .ok_or_else(|| format!("{} requires a path", quote(&arg)))?;
                policy_file = Some(value);
            }
            Some("--edition") => {
                let value = args.next().ok_or("--edition requires a value")?;
                if edition.replace(value).is_some() {
                    return Err("specify at most one --edition".into());
                }
            }
            Some("--policy-string") => {
                if policy_string.is_some() {
                    return Err("select one policy string".into());
                }
                let value = args
                    .next()
                    .ok_or_else(|| format!("{} requires a policy string", quote(&arg)))?;
                policy_string = Some(value);
            }
            Some("--reject" | "--repair" | "--field" | "--allow" | "--limit") => {
                let value = args
                    .next()
                    .ok_or_else(|| format!("{} requires a value", quote(&arg)))?;
                let invalid = || format!("invalid value {} for {}", quote(&value), quote(&arg));
                let id = value.to_str().ok_or_else(invalid)?;
                match arg.to_str() {
                    Some("--field") => {
                        if field.replace(value).is_some() {
                            return Err("select one --field preset".into());
                        }
                    }
                    Some("--allow") => {
                        let pack = id.parse::<PackId>().map_err(|_| invalid())?;
                        match &mut packs {
                            Some(set) => set.insert(pack),
                            None => packs = Some(PackSet::single(pack)),
                        }
                    }
                    Some("--limit") => {
                        let (unit, max) = id.split_once('=').ok_or_else(invalid)?;
                        let unit = unit.parse::<Unit>().map_err(|_| invalid())?;
                        let max = max.parse::<u64>().map_err(|_| invalid())?;
                        if limits.iter().any(|&(used, _)| used == unit) {
                            return Err(format!("repeated {} limit", unit.id()));
                        }
                        limits.push((unit, max));
                    }
                    _ => {
                        let rule = id.parse::<RuleId>().map_err(|_| invalid())?;
                        let action = if arg == "--reject" {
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
                }
            }
            Some("--help" | "--version") => {
                options.operation = if arg == "--help" {
                    Operation::Help
                } else {
                    Operation::Version
                };
                return Ok(options);
            }
            Some("--input-bytes" | "--output-bytes" | "--storage-bytes" | "--findings") => {
                let value = args
                    .next()
                    .and_then(|value| value.to_str()?.parse::<u64>().ok())
                    .ok_or_else(|| format!("{} requires a nonnegative integer", quote(&arg)))?;
                match arg.to_str() {
                    Some("--input-bytes") => input_bytes = value,
                    Some("--output-bytes") => output_bytes = value,
                    Some("--storage-bytes") => storage_bytes = Some(value),
                    _ => options.findings_cap = usize::try_from(value).unwrap_or(usize::MAX),
                }
            }
            _ if arg != "-" && arg.as_encoded_bytes().starts_with(b"-") => {
                return Err(format!("unknown option {}", quote(&arg)));
            }
            _ => words.push((arg, false)),
        }
        if words.len() > 4 {
            return Err("too many arguments".into());
        }
    }
    let caps = Options::for_max_input(input_bytes).with_output_bytes(output_bytes);
    options.caps = match storage_bytes {
        Some(bytes) => caps.with_storage_bytes(bytes),
        None => caps,
    };
    if options.write && (options.json || options.detail) {
        return Err("--write requires stdout for the result bytes".into());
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
    let has_policy_selector = selectors.any();

    if let [(op, false), rest @ ..] = words.as_slice() {
        if op == "anatomy" {
            if options.write {
                return Err("--write cannot be used with anatomy".into());
            }
            if has_policy_selector {
                return Err(
                    "anatomy does not accept --policy, --policy-string, --field, --allow, --unrestricted, --reject, --repair, or --limit"
                        .into(),
                );
            }
            let path = match rest {
                [] => "-".into(),
                [(path, _)] => path.clone(),
                _ => return Err("anatomy takes at most one input path".into()),
            };
            options.operation = Operation::Anatomy {
                path,
                edition: select_edition(edition.as_deref())?,
                range,
                encoding: encoding.unwrap_or(InputEncoding::Utf8),
            };
            return Ok(options);
        }
        if op == "explain" {
            if options.write {
                return Err("--write cannot be used with explain".into());
            }
            if !has_policy_selector {
                return Err(
                    "explain requires a policy selector (--policy, --policy-string, --field, --allow, --reject, --repair, or --limit)"
                        .into(),
                );
            }
            let path = match rest {
                [] => "-".into(),
                [(path, _)] => path.clone(),
                _ => return Err("explain takes at most one input path".into()),
            };
            let Selected { policy, announce } = selectors.build(Some(&path))?;
            options.announce = announce;
            options.operation = Operation::Explain {
                policy,
                path,
                range,
                encoding: encoding.unwrap_or(InputEncoding::Utf8),
            };
            return Ok(options);
        }
    }

    if range.is_some() {
        return Err("--range is only supported with anatomy or explain".into());
    }
    if encoding.is_some() {
        return Err("--encoding is only supported with anatomy or explain".into());
    }

    if has_policy_selector {
        let path = match words.as_slice() {
            [] => "-".into(),
            [(path, _)] => path.clone(),
            _ => return Err("a policy takes one input path".into()),
        };
        let Selected { policy, announce } = selectors.build(Some(&path))?;
        options.announce = announce;
        options.operation = Operation::Policy { policy, path };
        return Ok(options);
    }
    if options.write {
        return Err(
            "--write requires --policy, --policy-string, --field, --allow, --reject, --repair, or --limit"
                .into(),
        );
    }
    let selected_edition = || select_edition(edition.as_deref());
    options.operation = match words.as_slice() {
        [(op, false), rest @ ..] if op == "measure" => match rest {
            [] => Operation::Measure("-".into(), selected_edition()?),
            [(path, _)] => Operation::Measure(path.clone(), selected_edition()?),
            _ => return Err("measure takes at most one input path".into()),
        },
        [(op, false), rest @ ..] if op == "compare" => {
            let [(before, _), (after, _)] = rest else {
                return Err("compare requires two paths".into());
            };
            if edition.is_some() {
                return Err("compare compares bytes and takes no --edition".into());
            }
            if before == "-" && after == "-" {
                return Err("only one comparison input can be stdin".into());
            }
            Operation::Compare(before.clone(), after.clone())
        }
        [(op, false), rest @ ..] if op == "target" => {
            let (target, file) = match rest {
                [(id, false), (file, _)] if id == "terminal" => (Target::Terminal, file),
                [(id, false), (file, _)] if id == "code-bidi" => (Target::CodeBidi, file),
                _ => return Err("target requires `code-bidi` or `terminal` and a file".into()),
            };
            Operation::Target(target, file.clone(), selected_edition()?)
        }
        [] => Operation::Inspect("-".into(), selected_edition()?),
        [(path, _)] => Operation::Inspect(path.clone(), selected_edition()?),
        _ => return Err("expected one operation".into()),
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Terminal,
}

impl Stage {
    const fn id(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
        }
    }
}

/// What a report concludes. Each conclusion has its own JSON outcome and human verdict.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    /// The input is valid, the policy accepts it, the inputs are equal or the terminal check
    /// found nothing.
    Pass,
    /// The policy refuses the input, including malformed input it refuses at ingress.
    Refuse,
    /// `compare` found a differing byte.
    Different,
    /// `target terminal` found bytes that can act on a terminal or its reader.
    Attention,
    /// `inspect`, `measure`, `anatomy` or `target terminal` read malformed input.
    Invalid,
    /// The operation gave no result: its input was over the input cap, or it or its report
    /// needed more output or storage than its cap, or it failed.
    Stopped(OperationError),
}

impl Status {
    const fn exit(self) -> u8 {
        match self {
            Self::Pass => 0,
            Self::Refuse | Self::Different | Self::Attention | Self::Invalid => 1,
            Self::Stopped(_) => 3,
        }
    }

    const fn outcome_id(self) -> &'static str {
        match self {
            Self::Pass => "pass",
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

struct Finding {
    rule: String,
    stage: Stage,
    source: Option<ByteSpan>,
    message: String,
}

impl Finding {
    fn new(
        rule: impl Into<String>,
        stage: Stage,
        source: Option<ByteSpan>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            rule: rule.into(),
            stage,
            source,
            message: message.into(),
        }
    }
}

/// The findings of `target terminal`, the first `cap` kept, and the finding that set its status.
struct Check {
    status: Status,
    deciding: Option<(String, Option<ByteSpan>)>,
    findings: Vec<Finding>,
    omitted: usize,
    cap: usize,
}

impl Check {
    const fn new(cap: usize) -> Self {
        Self {
            status: Status::Pass,
            deciding: None,
            findings: Vec::new(),
            omitted: 0,
            cap,
        }
    }

    fn push(&mut self, finding: Finding, status: Status) {
        if status != self.status {
            self.status = status;
            self.deciding = Some((finding.rule.clone(), finding.source.clone()));
        }
        if self.findings.len() < self.cap {
            self.findings.push(finding);
        } else {
            self.omitted += 1;
        }
    }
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
    let status = render::stopped(out, args, head.with_status(Status::Stopped(error)), paths)?;
    Ok(status.exit())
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
        Admission::Pass(_) => Status::Pass,
        Admission::Refuse(_) => Status::Refuse,
    };
    if args.write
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
        warn(format_args!(
            "{}: pass | {} output byte{} | {repairs} repair{} | edition {}",
            head.name(),
            bytes.len(),
            render::s(bytes.len()),
            render::s(repairs),
            policy.edition().id()
        ));
        return Ok(status.exit());
    }
    let head = head.with_status(status);
    let status = render::admission(out, args, head, file, &input, policy, &admission)?;
    Ok(status.exit())
}

/// Count what `file` contains: characters as its detail for `inspect`, counts alone for
/// `measure`.
fn run_inspection(
    out: &mut render::Output,
    args: &Args,
    operation: &'static str,
    file: &OsStr,
    edition: Edition,
) -> Result<u8, (u8, String)> {
    let head = Head::plain(operation, Status::Pass);
    let input = read(file, input_cap(args.caps))?;
    let detail = if operation == "measure" {
        DetailRequest::NONE
    } else {
        DetailRequest::NONE
            .characters(args.findings_cap)
            .skip_plain_whitespace(true)
    };
    let request = InspectionRequest::new(edition)
        .map_err(|error| (2, error.to_string()))?
        .features(FeatureSelection::PROPERTIES)
        .detail(detail);
    let status = match inspect(Input::utf8_bytes(&input), &request, &args.caps) {
        Ok(InspectionOutcome::Complete(inspection)) => {
            render::inspection(out, args, head, edition, file, &input, Ok(&inspection))?
        }
        Ok(InspectionOutcome::InvalidEncoding(failure)) => {
            let head = head.with_status(Status::Invalid);
            render::inspection(out, args, head, edition, file, &input, Err(&failure))?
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
        Operation::Help => {
            write!(stdout, "{HELP}")
                .and_then(|()| write_caps_help(stdout))
                .and_then(|()| {
                    writeln!(
                        stdout,
                        "{HELP_POLICY}Rules (asterisk marks a repairable rule)"
                    )
                })
                .map_err(output_error)?;
            for rule in RuleId::ALL {
                let mark = if rule.repair_impact().is_some() {
                    " *"
                } else {
                    ""
                };
                writeln!(stdout, "  {}{mark}", rule.as_str()).map_err(output_error)?;
            }
            writeln!(stdout, "Presets").map_err(output_error)?;
            for preset in PresetId::ALL {
                writeln!(stdout, "  {}", preset.as_str()).map_err(output_error)?;
            }
            writeln!(stdout, "Writing-system packs").map_err(output_error)?;
            for pack in PackId::ALL {
                writeln!(stdout, "  {}", pack.as_str()).map_err(output_error)?;
            }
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
        Operation::Inspect(file, edition) => {
            run_inspection(&mut out, &args, "inspect", file, *edition)?
        }
        Operation::Measure(file, edition) => {
            run_inspection(&mut out, &args, "measure", file, *edition)?
        }
        Operation::Policy { policy, path } => {
            let head = Head::labelled("admit", render::policy_label(policy), Status::Pass);
            run_admission(&mut out, &args, head, policy, path, stdout)?
        }
        Operation::Compare(before, after) => {
            let head = Head::plain("compare", Status::Pass);
            // The input cap bounds both inputs together.
            let a = read(before, input_cap)?;
            let b = match input_cap.checked_sub(a.len()) {
                Some(left) => read(after, left)?,
                None => Vec::new(),
            };
            match admit(a.len().saturating_add(b.len()), caps) {
                Ok(()) => {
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
                Err(error) => stop(
                    &mut out,
                    &args,
                    head,
                    &[("before", before), ("after", after)],
                    error,
                )?,
            }
        }
        Operation::Target(Target::CodeBidi, file, edition) => {
            let policy = PolicyBuilder::new(*edition)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
                .build()
                .map_err(|e| (2, e.to_string()))?;
            let head = Head::labelled("target", "code-bidi", Status::Pass);
            run_admission(&mut out, &args, head, &policy, file, stdout)?
        }
        Operation::Anatomy {
            path,
            edition,
            range,
            encoding,
        } => anatomy::run_anatomy(&mut out, &args, *edition, path, range.clone(), *encoding)?,
        Operation::Explain {
            policy,
            path,
            range,
            encoding,
        } => explain::run_explain(&mut out, &args, policy, path, range.clone(), *encoding)?,
        Operation::Target(Target::Terminal, file, edition) => {
            let head = Head::labelled("target", "terminal", Status::Pass);
            let bytes = read(file, input_cap)?;
            match admit(bytes.len(), caps) {
                Ok(()) => {
                    let check = terminal::check(*edition, &bytes, args.findings_cap);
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
