//! Inspect bytes, measure text, apply a `core@1` publication policy, or compare originals.
#![forbid(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

use bounded_unicode::anatomy::RawSource;
use text_policy::{
    Action, BuildError, Edition, FindingKind, Input, LimitBounds, MeasureOutcome, OperationError,
    Options, Outcome, PackId, PackSet, Policy, PolicyBuilder, PolicyStringError, PresetId,
    Repertoire, ReportOptions, Resource, RuleId, SectionState, Unit, inspect_input, measure_input,
};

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
Report options: --detail, --json (schema 5).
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
Repairs run in fixed core@1 order: cr@1, paste-debris@1, space-variants@1, hyphen-variants@1,
line-end-whitespace@1, outer-whitespace@1, non-nfc@1. Rejected rules guard the candidate before NFC
and every selected rule must pass on the output.
--write writes passing accepted output bytes to stdout and a status headline to stderr.
Exit status: 0 pass, 1 refuse/invalid/different/attention, 2 usage or system error,
3 not evaluated or stopped at a cap.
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
storage than its cap stops with no result. JSON reports give the outcome \"not-evaluated\" or
\"stopped\", the \"error\" and the \"limit\"; a report longer than the output cap is shortened.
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Clear,
    Invalid,
    Refused,
    Attention,
    Different,
    /// The operation gave no result: its input was over the input cap, or it needed more output
    /// or storage than its cap, or it failed.
    Stopped(OperationError),
}

impl Status {
    const fn exit(self) -> u8 {
        match self {
            Self::Clear => 0,
            Self::Invalid | Self::Refused | Self::Attention | Self::Different => 1,
            Self::Stopped(_) => 3,
        }
    }

    const fn outcome_id(self) -> &'static str {
        match self {
            Self::Clear => "pass",
            Self::Invalid | Self::Refused | Self::Attention | Self::Different => "refuse",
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

struct Check {
    status: Status,
    deciding: Option<(String, Option<ByteSpan>)>,
    findings: Vec<Finding>,
    omitted: usize,
    cap: usize,
}

impl Check {
    fn new(cap: usize) -> Self {
        Self {
            status: Status::Clear,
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

/// Raw-byte diagnostics used only by the CLI when strict `inspect_input` reports
/// `InvalidEncoding`, so bytes after the first invalid UTF-8 sequence can still be escaped and
/// diagnosed without a second policy engine in `text-policy`. The input is within the input cap
/// and the observations kept within the findings cap.
struct RawDiagnostics {
    scanned_end: usize,
    observations: Vec<RawObservation>,
    omitted_observations: usize,
    observations_state: SectionState,
}

struct RawObservation {
    span: ByteSpan,
    kind: FindingKind,
}

fn raw_diagnostics(edition: Edition, bytes: &[u8], findings_cap: usize) -> RawDiagnostics {
    let mut observations = Vec::new();
    let mut omitted = 0usize;
    let mut keep = |observation: RawObservation| {
        if observations.len() < findings_cap {
            observations.push(observation);
        } else {
            omitted += 1;
        }
    };
    let mut at = 0usize;
    for chunk in bytes.utf8_chunks() {
        for (offset, scalar) in chunk.valid().char_indices() {
            let classes = edition.classes(scalar);
            if !classes.is_empty() {
                let start = at + offset;
                keep(RawObservation {
                    span: start..start + scalar.len_utf8(),
                    kind: FindingKind::Scalar { scalar, classes },
                });
            }
        }
        at += chunk.valid().len();
        let invalid = chunk.invalid().len();
        if invalid > 0 {
            keep(RawObservation {
                span: at..at + invalid,
                kind: FindingKind::MalformedUtf8,
            });
            at += invalid;
        }
    }
    RawDiagnostics {
        scanned_end: at,
        observations,
        omitted_observations: omitted,
        observations_state: SectionState::finished(omitted),
    }
}

fn read(path: &OsStr, limit: usize) -> Result<Vec<u8>, (u8, String)> {
    read_input(path, limit).map_err(|error| (2, format!("cannot read {} ({error})", quote(path))))
}

fn output_error(error: io::Error) -> (u8, String) {
    (2, format!("cannot write output ({error})"))
}

fn eval_report_options(args: &Args) -> ReportOptions {
    if args.write {
        ReportOptions::new()
            .counts(false)
            .findings(0)
            .observations(0)
            .refused_candidate(false)
            .edit_map(false)
    } else {
        ReportOptions::new()
            .counts(true)
            .findings(args.findings_cap)
            .observations(args.findings_cap)
            .refused_candidate(args.detail)
            .edit_map(false)
    }
}

/// Report an operation that gave no result, and return its exit status.
fn stop(
    out: &mut render::Output,
    args: &Args,
    op_name: &str,
    paths: &[(&str, &OsStr)],
    error: OperationError,
) -> Result<u8, (u8, String)> {
    let status = Status::Stopped(error);
    render::stopped(out, args, op_name, paths, status)?;
    Ok(status.exit())
}

fn run_policy_evaluation(
    out: &mut render::Output,
    args: &Args,
    op_name: &str,
    policy: &Policy,
    file: &OsStr,
) -> Result<u8, (u8, String)> {
    let input = read(file, input_cap(args.caps))?;
    let report_options = eval_report_options(args);
    let evaluation =
        match policy.evaluate_with_options(Input::utf8_bytes(&input), args.caps, &report_options) {
            Ok(evaluation) => evaluation,
            Err(error) => return stop(out, args, op_name, &[("path", file)], error),
        };

    let status = match evaluation.outcome() {
        Outcome::Pass(_) => Status::Clear,
        Outcome::Refuse(refused) => match refused.reason() {
            text_policy::RefusalReason::InvalidEncoding(_) => Status::Invalid,
            _ => Status::Refused,
        },
    };

    if let Some(accepted) = evaluation.accepted()
        && args.write
    {
        let bytes = accepted.as_str().as_bytes();
        let limit = args.caps.output_bytes();
        if u64::try_from(bytes.len()).map_or(true, |len| len > limit) {
            let error = OperationError::Capacity {
                resource: Resource::Output,
                limit,
            };
            return stop(out, args, op_name, &[("path", file)], error);
        }
        let mut stdout = io::stdout().lock();
        stdout
            .write_all(bytes)
            .and_then(|()| stdout.flush())
            .map_err(output_error)?;
        eprintln!(
            "{op_name}: pass | {} output byte{} | edition {}",
            bytes.len(),
            render::plural(bytes.len()),
            accepted.edition().id()
        );
        return Ok(status.exit());
    }

    render::evaluation(
        out,
        args,
        op_name,
        file,
        &input,
        policy,
        &evaluation,
        status,
    )?;
    Ok(status.exit())
}

fn run(args: Args) -> Result<u8, (u8, String)> {
    let caps = args.caps;
    let input_cap = input_cap(caps);
    let output_cap = usize::try_from(caps.output_bytes()).unwrap_or(usize::MAX);
    let mut out = render::Output::new(output_cap);
    if let Some(pinned) = &args.announce {
        writeln!(io::stderr().lock(), "policy: {pinned}").map_err(output_error)?;
    }

    let exit = match &args.operation {
        Operation::PrintPolicyString(policy_string) => {
            writeln!(io::stdout().lock(), "{policy_string}").map_err(output_error)?;
            return Ok(0);
        }
        Operation::Help => {
            let mut stdout = io::stdout().lock();
            write!(stdout, "{HELP}")
                .and_then(|()| write_caps_help(&mut stdout))
                .and_then(|()| {
                    writeln!(
                        stdout,
                        "{HELP_POLICY}Rules (asterisk marks a repairable rule)"
                    )
                })
                .map_err(output_error)?;
            for rule in RuleId::ALL {
                let mark = if rule.descriptor().is_repairable() {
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
                io::stdout().lock(),
                "text-inspect {} ({})",
                env!("CARGO_PKG_VERSION"),
                env!("TEXT_INSPECT_SOURCE_REVISION")
            )
            .map_err(output_error)?;
            return Ok(0);
        }
        Operation::Inspect(file, edition) => {
            let input = read(file, input_cap)?;
            let options = ReportOptions::new()
                .counts(true)
                .observations(args.findings_cap);
            match inspect_input(*edition, Input::utf8_bytes(&input), caps, &options) {
                Ok(MeasureOutcome::Complete(report)) => {
                    let status = Status::Clear;
                    render::measure_report(
                        &mut out,
                        &args,
                        *edition,
                        "inspect",
                        file,
                        &input,
                        Some(&report),
                        None,
                        None,
                        status,
                    )?;
                    status.exit()
                }
                Ok(MeasureOutcome::InvalidEncoding(failure)) => {
                    let status = Status::Invalid;
                    let raw = raw_diagnostics(*edition, &input, args.findings_cap);
                    render::measure_report(
                        &mut out,
                        &args,
                        *edition,
                        "inspect",
                        file,
                        &input,
                        None,
                        Some(&failure),
                        Some(&raw),
                        status,
                    )?;
                    status.exit()
                }
                Err(error) => stop(&mut out, &args, "inspect", &[("path", file)], error)?,
            }
        }
        Operation::Measure(file, edition) => {
            let input = read(file, input_cap)?;
            match measure_input(*edition, Input::utf8_bytes(&input), caps) {
                Ok(MeasureOutcome::Complete(report)) => {
                    let status = Status::Clear;
                    render::measure_report(
                        &mut out,
                        &args,
                        *edition,
                        "measure",
                        file,
                        &input,
                        Some(&report),
                        None,
                        None,
                        status,
                    )?;
                    status.exit()
                }
                Ok(MeasureOutcome::InvalidEncoding(failure)) => {
                    let status = Status::Invalid;
                    render::measure_report(
                        &mut out,
                        &args,
                        *edition,
                        "measure",
                        file,
                        &input,
                        None,
                        Some(&failure),
                        None,
                        status,
                    )?;
                    status.exit()
                }
                Err(error) => stop(&mut out, &args, "measure", &[("path", file)], error)?,
            }
        }
        Operation::Policy { policy, path } => {
            let op_name = render::policy_label(policy);
            return run_policy_evaluation(&mut out, &args, op_name, policy, path).and_then(
                |code| {
                    if !args.write {
                        let mut stdout = io::stdout().lock();
                        stdout
                            .write_all(out.bytes())
                            .and_then(|()| stdout.flush())
                            .map_err(output_error)?;
                    } else if !out.bytes().is_empty() {
                        io::stderr()
                            .lock()
                            .write_all(out.bytes())
                            .map_err(output_error)?;
                    }
                    Ok(code)
                },
            );
        }
        Operation::Compare(before, after) => {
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
                        None => Status::Clear,
                    };
                    render::compare(&mut out, &args, before, after, &a, &b, status, difference)?;
                    status.exit()
                }
                Err(error) => stop(
                    &mut out,
                    &args,
                    "compare",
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
            let code = run_policy_evaluation(&mut out, &args, "code-bidi", &policy, file)?;
            let mut stdout = io::stdout().lock();
            stdout
                .write_all(out.bytes())
                .and_then(|()| stdout.flush())
                .map_err(output_error)?;
            return Ok(code);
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
            let bytes = read(file, input_cap)?;
            match admit(bytes.len(), caps) {
                Ok(()) => {
                    let check = terminal::check(*edition, &bytes, args.findings_cap);
                    render::terminal(&mut out, &args, *edition, file, &bytes, &check)?;
                    check.status.exit()
                }
                Err(error) => stop(&mut out, &args, "terminal", &[("path", file)], error)?,
            }
        }
    };

    if args.write {
        io::stderr().lock().write_all(out.bytes())
    } else {
        let mut stdout = io::stdout().lock();
        stdout.write_all(out.bytes()).and_then(|()| stdout.flush())
    }
    .map_err(output_error)?;
    Ok(exit)
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let result = if args.peek().is_some_and(|first| first == "facts") {
        facts::run(args.skip(1))
    } else {
        parse(args).map_err(|message| (2, message)).and_then(run)
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err((code, message)) => {
            eprintln!("text-inspect: {message}");
            ExitCode::from(code)
        }
    }
}
