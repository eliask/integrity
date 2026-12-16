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
    Budget, BuildError, Edition, Exhaustion, FieldId, FindingKind, Input, MeasureOutcome, Outcome,
    PackId, PackSet, ParseLimits, PolicyBuilder, PolicySpec, Profile, Repertoire, ReportOptions,
    ResolvedPolicy, RuleId, SectionState, Unit, inspect_input, measure_input,
};

#[path = "inspector/anatomy.rs"]
mod anatomy;
#[path = "inspector/explain.rs"]
mod explain;
#[path = "inspector/facts.rs"]
mod facts;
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

const DEFAULTS: Budget = Budget::new()
    .with_input_bytes(131_072)
    .with_work(8_388_608)
    .with_output_bytes(2_097_152);

const HELP: &str = "\
Inspect source bytes or run one named operation.

Usage:
  text-inspect [--edition ID] [FILE|-]
  text-inspect measure [--edition ID] [FILE|-]
  text-inspect anatomy [--edition ID] [--range START..END] [--encoding utf8|utf16le|utf16be] [FILE|-]
  text-inspect explain [--range START..END] [--encoding utf8|utf16le|utf16be]
                       (--policy POLICY_FILE | --policy-string STRING | --field ID (--allow PACK... | --unrestricted) | --reject ID... --repair ID...) [--limit UNIT=MAX] [FILE|-]
  text-inspect --policy POLICY_FILE [FILE|-]
  text-inspect --policy-string STRING [FILE|-]
  text-inspect --field ID (--allow PACK... | --unrestricted) [--limit UNIT=MAX] [--edition ID] [FILE|-]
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
--repair, or --limit) and emits compiler-diagnostic admission evidence, repairs/provenance, and
resource accounting.
--range START..END restricts anatomy display or highlights/filters explain output using half-open
original byte coordinates (validated against the input length).
--encoding selects input decoding for anatomy or explain: utf8 (default), utf16le, utf16be.
Report options: --detail, --json (schema 5).
Detail uses remaining optional/work allowance and marks unavailable text.
Incomplete JSON reports give the exhaustion reason and omit detailed source strings.
Budgets: --input-bytes 131072 (intake to EOF or cap), --work 8388608 (processing),
         --findings 100, --output-bytes 2097152.
Profile limits: bytes, scalars, utf16, graphemes. Repeat --limit for different units.
--policy FILE loads a canonical or compact schema-1 JSON policy document.
--policy-string STRING loads a tp1: policy string, or a short policy such as label@1:any, which
           uses this build's newest edition and prints the tp1: string it resolved to on stderr.
--edition ID selects the Unicode edition for a policy built from --field, --allow, --reject,
           --repair or --limit, and for inspect, measure, anatomy and target. It defaults to the
           newest edition this build installs. A policy file or string names its own edition.
--print-policy-string prints the selected policy's tp1: string instead of checking input.
--field ID selects a catalogue field profile (prose@1 or label@1,
           accepting --allow PACK or --unrestricted).
--unrestricted selects an unrestricted repertoire for --field prose@1 or --field label@1.
Packs: latin@1, greek-limited@1, cyrillic-limited@1, cjk-limited@1.
Repeat --allow to select a union of writing-system packs (defaults to unrestricted when no --field is given).
Repairs run in fixed core@1 order: cr@1, paste-debris@1, space-variants@1, hyphen-variants@1,
line-end-whitespace@1, outer-whitespace@1, non-nfc@1. Rejected rules guard the candidate before NFC
and every selected rule must pass on the output.
--write writes passing accepted output bytes to stdout and a status headline to stderr.
Exit status: 0 pass, 1 refuse/invalid/different/attention, 2 usage or system error, 3 incomplete.
";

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
    budget: Budget,
    findings_cap: usize,
    json: bool,
    detail: bool,
    write: bool,
    /// The pinned `tp1:` string that a short `--policy-string` resolved to.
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
        profile: Box<Profile>,
        resolved: ResolvedPolicy,
        path: OsString,
        range: Option<ByteSpan>,
        encoding: InputEncoding,
    },
    Profile {
        profile: Box<Profile>,
        resolved: ResolvedPolicy,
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

impl Target {
    const fn id(self) -> &'static str {
        match self {
            Self::CodeBidi => "code-bidi",
            Self::Terminal => "terminal",
        }
    }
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

/// The policy selected on the command line, before resolution.
struct PolicySelectors {
    policy_file: Option<OsString>,
    policy_string: Option<OsString>,
    custom_rules: bool,
    policy_builder: PolicyBuilder,
    field: Option<OsString>,
    packs: Option<PackSet>,
    unrestricted: bool,
    limits: Vec<(Unit, u64)>,
    edition: Option<OsString>,
}

/// A resolved policy and, for a short policy string, the pinned string to report.
struct Selected {
    profile: Box<Profile>,
    resolved: ResolvedPolicy,
    announce: Option<String>,
}

impl PolicySelectors {
    fn any(&self) -> bool {
        self.policy_file.is_some() || self.policy_string.is_some() || self.builder_flags()
    }

    fn builder_flags(&self) -> bool {
        self.custom_rules
            || self.field.is_some()
            || self.packs.is_some()
            || self.unrestricted
            || !self.limits.is_empty()
    }

    /// Resolve the selected policy. `input` is the path the policy will check, if any.
    fn build(self, input: Option<&OsStr>) -> Result<Selected, String> {
        let selected = |resolved: ResolvedPolicy, announce| {
            let profile =
                Profile::from_resolved_policy(resolved.clone()).map_err(|e| e.to_string())?;
            Ok(Selected {
                profile: Box::new(profile),
                resolved,
                announce,
            })
        };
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
            let invalid = || format!("invalid policy string {}", quote(&text));
            let text = text.to_str().ok_or_else(invalid)?;
            let resolved = ResolvedPolicy::from_policy_string(text).map_err(|error| {
                let span = error.span();
                match text.get(span.clone()).filter(|token| !token.is_empty()) {
                    Some(token) => format!(
                        "invalid policy string: {} at {} (bytes {}..{})",
                        error.kind(),
                        quote(OsStr::new(token)),
                        span.start,
                        span.end
                    ),
                    None => format!("invalid policy string: {}", error.kind()),
                }
            })?;
            let pinned = resolved.to_policy_string().map_err(|e| e.to_string())?;
            let announce = (pinned != text).then_some(pinned);
            return selected(resolved, announce);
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
            let parse_limits = ParseLimits::default();
            let bytes = read_input(&policy_path, parse_limits.max_input_bytes)
                .map_err(|error| format!("cannot read {} ({error})", quote(&policy_path)))?;
            let spec =
                PolicySpec::parse_with_limits(&bytes, parse_limits).map_err(|e| e.to_string())?;
            return selected(spec.resolve().map_err(|e| e.to_string())?, None);
        }
        if self.unrestricted && self.packs.is_some() {
            return Err("--unrestricted cannot be combined with --allow".into());
        }
        let edition = select_edition(self.edition.as_deref())?;
        let resolved = if let Some(field) = self.field {
            if self.custom_rules {
                return Err(
                    "--field accepts only --allow, --unrestricted, and --limit profile options"
                        .into(),
                );
            }
            let invalid = || format!("invalid value {} for \"--field\"", quote(&field));
            let id = field.to_str().ok_or_else(invalid)?;
            let field_id = id.parse::<FieldId>().map_err(|_| invalid())?;
            let repertoire = if self.unrestricted {
                Repertoire::unrestricted()
            } else {
                let missing = || BuildError::MissingRepertoire.to_string();
                Repertoire::packs(self.packs.ok_or_else(missing)?)
            };
            let mut builder = PolicyBuilder::new()
                .edition(edition)
                .field(field_id)
                .repertoire(repertoire);
            for (unit, max) in self.limits {
                builder = builder.max_limit(unit, max);
            }
            builder.build().map_err(|error| error.to_string())?
        } else {
            if self.unrestricted {
                return Err("--unrestricted requires --field prose@1 or --field label@1".into());
            }
            let repertoire = match self.packs {
                Some(packs) => Repertoire::packs(packs),
                None => Repertoire::unrestricted(),
            };
            let mut builder = self.policy_builder.edition(edition).repertoire(repertoire);
            for (unit, max) in self.limits {
                builder = builder.max_limit(unit, max);
            }
            builder.build().map_err(|error| error.to_string())?
        };
        selected(resolved, None)
    }
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut options = Args {
        operation: Operation::Help,
        budget: DEFAULTS,
        findings_cap: DEFAULT_FINDINGS,
        json: false,
        detail: false,
        write: false,
        announce: None,
    };
    let mut custom_rules = false;
    let mut policy_builder = PolicyBuilder::new();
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
                            return Err("select one field profile".into());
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
                            return Err(BuildError::DuplicateLimit(unit).to_string());
                        }
                        limits.push((unit, max));
                    }
                    _ => {
                        custom_rules = true;
                        let rule = id.parse::<RuleId>().map_err(|_| invalid())?;
                        policy_builder = if arg == "--reject" {
                            policy_builder.reject(rule)
                        } else {
                            policy_builder.repair(rule)
                        };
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
            Some("--input-bytes" | "--work" | "--findings" | "--output-bytes") => {
                let value = args
                    .next()
                    .and_then(|value| value.to_str()?.parse::<usize>().ok())
                    .ok_or_else(|| format!("{} requires a nonnegative integer", quote(&arg)))?;
                match arg.to_str() {
                    Some("--input-bytes") => {
                        options.budget = options.budget.with_input_bytes(value as u64);
                    }
                    Some("--work") => options.budget = options.budget.with_work(value as u64),
                    Some("--findings") => options.findings_cap = value,
                    _ => options.budget = options.budget.with_output_bytes(value as u64),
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
    if options.write && (options.json || options.detail) {
        return Err("--write requires stdout for the result bytes".into());
    }
    let selectors = PolicySelectors {
        policy_file,
        policy_string,
        custom_rules,
        policy_builder,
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
        let policy_string = selectors
            .build(None)?
            .resolved
            .to_policy_string()
            .map_err(|e| e.to_string())?;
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
            let Selected {
                profile,
                resolved,
                announce,
            } = selectors.build(Some(&path))?;
            options.announce = announce;
            options.operation = Operation::Explain {
                profile,
                resolved,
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
            _ => return Err("a profile takes one input path".into()),
        };
        let Selected {
            profile,
            resolved,
            announce,
        } = selectors.build(Some(&path))?;
        options.announce = announce;
        options.operation = Operation::Profile {
            profile,
            resolved,
            path,
        };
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
    Incomplete(Exhaustion),
}

impl Status {
    const fn exit(self) -> u8 {
        match self {
            Self::Clear => 0,
            Self::Invalid | Self::Refused | Self::Attention | Self::Different => 1,
            Self::Incomplete(_) => 3,
        }
    }

    const fn outcome_id(self) -> &'static str {
        match self {
            Self::Clear => "pass",
            Self::Invalid | Self::Refused | Self::Attention | Self::Different => "refuse",
            Self::Incomplete(_) => "incomplete",
        }
    }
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

/// Bounded raw-byte diagnostic recovery used only by the CLI when strict `inspect_input`
/// reports `InvalidEncoding` so bytes after the first invalid UTF-8 sequence can still be
/// escaped and diagnosed without retaining a second policy engine in `text-policy`.
struct RawDiagnostics {
    scanned_end: usize,
    observations: Vec<RawObservation>,
    omitted_observations: usize,
    observations_state: SectionState,
    work_remaining: usize,
}

struct RawObservation {
    span: ByteSpan,
    kind: FindingKind,
}

fn raw_diagnostics(
    edition: Edition,
    bytes: &[u8],
    input_cap: usize,
    work_cap: usize,
    findings_cap: usize,
) -> RawDiagnostics {
    let limit = bytes.len().min(input_cap);
    let mut work_remaining = work_cap;
    let mut observations = Vec::new();
    let mut omitted = 0usize;
    let mut at = 0usize;
    let mut incomplete: Option<Exhaustion> = None;

    for chunk in bytes.get(..limit).unwrap_or_default().utf8_chunks() {
        let base = at;
        let valid = chunk.valid();
        for (offset, scalar) in valid.char_indices() {
            let len = scalar.len_utf8();
            if work_remaining < len {
                incomplete = Some(Exhaustion::Work);
                break;
            }
            work_remaining -= len;
            let span_start = base + offset;
            let span_end = span_start + len;
            at = span_end;
            let classes = edition.classes(scalar);
            if !classes.is_empty() {
                if observations.len() < findings_cap {
                    observations.push(RawObservation {
                        span: span_start..span_end,
                        kind: FindingKind::Scalar { scalar, classes },
                    });
                } else {
                    omitted += 1;
                }
            }
        }
        if incomplete.is_some() {
            break;
        }
        let invalid = chunk.invalid();
        if !invalid.is_empty() {
            if work_remaining < invalid.len() {
                let take = work_remaining;
                at += take;
                work_remaining = 0;
                incomplete = Some(Exhaustion::Work);
                break;
            }
            work_remaining -= invalid.len();
            let span_start = at;
            let span_end = span_start + invalid.len();
            at = span_end;
            if observations.len() < findings_cap {
                observations.push(RawObservation {
                    span: span_start..span_end,
                    kind: FindingKind::MalformedUtf8,
                });
            } else {
                omitted += 1;
            }
        }
    }

    if incomplete.is_none() && limit < bytes.len() {
        incomplete = Some(Exhaustion::InputBytes);
    }
    let observations_state = match incomplete {
        Some(ex) => SectionState::Incomplete(ex),
        None => SectionState::finished(omitted),
    };

    RawDiagnostics {
        scanned_end: at,
        observations,
        omitted_observations: omitted,
        observations_state,
        work_remaining,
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

fn remaining_detail_budget(budget: Budget, usage: text_policy::ExecutionUsage) -> usize {
    let raw = match budget.optional_work() {
        Some(opt) => opt.saturating_sub(usage.optional_work()),
        None => budget
            .work()
            .saturating_sub(usage.work())
            .saturating_sub(usage.optional_work()),
    };
    usize::try_from(raw).unwrap_or(usize::MAX)
}

fn remaining_write_budget(budget: Budget, usage: text_policy::ExecutionUsage) -> usize {
    let raw = budget
        .work()
        .saturating_sub(usage.work())
        .saturating_sub(usage.optional_work());
    usize::try_from(raw).unwrap_or(usize::MAX)
}

fn run_policy_evaluation(
    out: &mut render::Output,
    args: &Args,
    op_name: &str,
    profile: &Profile,
    resolved: &ResolvedPolicy,
    file: &OsStr,
) -> Result<u8, (u8, String)> {
    let budget = args.budget;
    let input_cap = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    let output_cap = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);
    let input = read(file, input_cap)?;
    let report_options = eval_report_options(args);
    let evaluation =
        profile.evaluate_with_options(Input::utf8_bytes(&input), budget, &report_options);

    let mut status = match evaluation.outcome() {
        Outcome::Pass(_) => Status::Clear,
        Outcome::Refuse(refused) => match refused.reason() {
            text_policy::RefusalReason::InvalidEncoding(_) => Status::Invalid,
            _ => Status::Refused,
        },
        Outcome::Incomplete(ex) => Status::Incomplete(*ex),
    };

    if let Some(accepted) = evaluation.accepted()
        && args.write
        && status == Status::Clear
    {
        let bytes = accepted.as_str().as_bytes();
        let write_work_cap = remaining_write_budget(budget, evaluation.report().usage());
        if bytes.len() > output_cap {
            status = Status::Incomplete(Exhaustion::OutputBytes);
        } else if bytes.len() > write_work_cap {
            status = Status::Incomplete(Exhaustion::Work);
        } else {
            let mut stdout = io::stdout().lock();
            stdout
                .write_all(bytes)
                .and_then(|()| stdout.flush())
                .map_err(output_error)?;
            eprintln!(
                "{op_name}: pass | {} output byte{} | edition {}",
                bytes.len(),
                render::plural(bytes.len()),
                accepted.policy().edition().id()
            );
            return Ok(status.exit());
        }
    }

    render::evaluation(
        out,
        args,
        op_name,
        file,
        &input,
        resolved,
        &evaluation,
        status,
        remaining_detail_budget(budget, evaluation.report().usage()),
    )?;
    Ok(status.exit())
}

fn run(args: Args) -> Result<u8, (u8, String)> {
    let budget = args.budget;
    let input_cap = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    let work_cap = usize::try_from(budget.work()).unwrap_or(usize::MAX);
    let output_cap = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);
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
            writeln!(stdout, "{HELP}Rules (asterisk marks a repairable rule)")
                .map_err(output_error)?;
            for rule in RuleId::ALL {
                let mark = if rule.descriptor().is_repairable() {
                    " *"
                } else {
                    ""
                };
                writeln!(stdout, "  {}{mark}", rule.as_str()).map_err(output_error)?;
            }
            writeln!(stdout, "Field profiles").map_err(output_error)?;
            for field in FieldId::ALL {
                writeln!(stdout, "  {}", field.as_str()).map_err(output_error)?;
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
            match inspect_input(*edition, Input::utf8_bytes(&input), budget, &options) {
                MeasureOutcome::Complete(report) => {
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
                        remaining_detail_budget(budget, report.usage()),
                    )?;
                    status.exit()
                }
                MeasureOutcome::InvalidEncoding(failure) => {
                    let status = Status::Invalid;
                    let raw =
                        raw_diagnostics(*edition, &input, input_cap, work_cap, args.findings_cap);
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
                        raw.work_remaining,
                    )?;
                    status.exit()
                }
                MeasureOutcome::Incomplete(ex) => {
                    let status = Status::Incomplete(ex);
                    render::measure_report(
                        &mut out, &args, *edition, "inspect", file, &input, None, None, None,
                        status, 0,
                    )?;
                    status.exit()
                }
            }
        }
        Operation::Measure(file, edition) => {
            let input = read(file, input_cap)?;
            match measure_input(*edition, Input::utf8_bytes(&input), budget) {
                MeasureOutcome::Complete(report) => {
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
                        remaining_detail_budget(budget, report.usage()),
                    )?;
                    status.exit()
                }
                MeasureOutcome::InvalidEncoding(failure) => {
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
                        0,
                    )?;
                    status.exit()
                }
                MeasureOutcome::Incomplete(ex) => {
                    let status = Status::Incomplete(ex);
                    render::measure_report(
                        &mut out, &args, *edition, "measure", file, &input, None, None, None,
                        status, 0,
                    )?;
                    status.exit()
                }
            }
        }
        Operation::Profile {
            profile,
            resolved,
            path,
        } => {
            let op_name = resolved
                .field_id()
                .as_ref()
                .map_or("profile", FieldId::as_str);
            return run_policy_evaluation(&mut out, &args, op_name, profile, resolved, path)
                .and_then(|code| {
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
                });
        }
        Operation::Compare(before, after) => {
            let a = read(before, input_cap)?;
            let left = input_cap.saturating_sub(a.len());
            let b = read(after, left)?;
            let (status, difference, remaining) = if a.len() > input_cap || b.len() > left {
                (Status::Incomplete(Exhaustion::InputBytes), None, work_cap)
            } else {
                let common = a.len().min(b.len());
                let compared = common.min(work_cap);
                let mismatch = a.iter().zip(&b).take(compared).position(|(a, b)| a != b);
                if let Some(offset) = mismatch {
                    (Status::Different, Some(offset), work_cap - offset - 1)
                } else if compared < common {
                    (Status::Incomplete(Exhaustion::Work), None, 0)
                } else if a.len() != b.len() {
                    (Status::Different, Some(common), work_cap - common)
                } else {
                    (Status::Clear, None, work_cap - common)
                }
            };
            render::compare(
                &mut out, &args, before, after, &a, &b, status, difference, remaining,
            )?;
            status.exit()
        }
        Operation::Target(Target::CodeBidi, file, edition) => {
            let resolved = PolicyBuilder::new()
                .edition(*edition)
                .repertoire(Repertoire::unrestricted())
                .reject(RuleId::BIDI_CONTROLS_V1)
                .build()
                .map_err(|e| (2, e.to_string()))?;
            let profile =
                Profile::from_resolved_policy(resolved.clone()).map_err(|e| (2, e.to_string()))?;
            let code =
                run_policy_evaluation(&mut out, &args, "code-bidi", &profile, &resolved, file)?;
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
            profile,
            resolved,
            path,
            range,
            encoding,
        } => explain::run_explain(
            &mut out,
            &args,
            profile,
            resolved,
            path,
            range.clone(),
            *encoding,
        )?,
        Operation::Target(Target::Terminal, file, edition) => {
            let bytes = read(file, input_cap)?;
            let cost = 2usize;
            let reserved = bytes.len().min(input_cap).min(work_cap / cost);
            let check = terminal_check(*edition, &bytes, budget, args.findings_cap, reserved)?;
            let remaining = work_cap - reserved * cost;
            render::terminal(
                &mut out,
                &args,
                Target::Terminal,
                *edition,
                file,
                &bytes,
                &check,
                reserved,
                remaining,
            )?;
            check.status.exit()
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

fn terminal_check(
    edition: Edition,
    bytes: &[u8],
    budget: Budget,
    findings_cap: usize,
    reserved: usize,
) -> Result<Check, (u8, String)> {
    let complete = reserved == bytes.len();
    if complete {
        return Ok(terminal::check(edition, bytes, findings_cap));
    }
    let mut check = Check::new(findings_cap);
    let prefix = bytes
        .get(..reserved)
        .ok_or_else(|| (2, "internal bounds failure".into()))?;
    let mut tail = prefix;
    loop {
        let error = match std::str::from_utf8(tail) {
            Ok(_) => break,
            Err(error) => error,
        };
        let start = reserved - tail.len() + error.valid_up_to();
        let end = match error.error_len() {
            Some(len) => start + len,
            None => break,
        };
        check.push(
            Finding::new(
                "malformed_utf8",
                Stage::Terminal,
                Some(start..end),
                "These bytes are malformed UTF-8.",
            ),
            Status::Invalid,
        );
        tail = prefix
            .get(end..)
            .ok_or_else(|| (2, "internal bounds failure".into()))?;
    }
    let input_cap = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    if check.status == Status::Clear {
        check.status = Status::Incomplete(if reserved < bytes.len().min(input_cap) {
            Exhaustion::Work
        } else {
            Exhaustion::InputBytes
        });
    }
    Ok(check)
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
