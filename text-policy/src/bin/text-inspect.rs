//! Inspect bytes, apply a publication profile or compare originals.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

use text_policy::{
    Budget, BuildError, Class, Classes, Completeness, Error, Profile, ProfileInput, Resource, Rule,
    Unit, Utf8, Verdict,
};

#[path = "inspector/hn.rs"]
mod hn;
#[path = "inspector/render.rs"]
mod render;
#[path = "inspector/terminal.rs"]
mod terminal;

type Span = Range<usize>;

const DEFAULTS: Budget = Budget {
    input_bytes: 131_072,
    work: 8_388_608,
    findings: 100,
    output_bytes: 2_097_152,
};

const HELP: &str = "\
Inspect source bytes or run one named operation.

Usage:
  text-inspect [FILE|-]
  text-inspect [--reject ID]... [--repair ID]... [--limit UNIT=MAX] [--dest ID] [FILE|-]
  text-inspect compare BEFORE AFTER
  text-inspect target hn SURFACE FILE
  text-inspect target code-bidi FILE
  text-inspect target terminal FILE

Inspection reads stdin by default. Use - for stdin or -- before a literal path.
HN surfaces: title, show-body, ask-body, tell-body, comment, about, url.
Report options: --detail, --json (schema 2).
Incomplete JSON reports give the limit and omit detailed source strings.
Budgets: --input-bytes 131072, --work 8388608, --findings 100, --output-bytes 2097152.
Profile limits: bytes, scalars, utf16, graphemes. Repeat --limit for different units.
--dest ID accepts a dated destination ID or its latest alias.
The guard checks rejected rules after CR and emoji repairs, before NFC.
All selected rules must pass on the output.
--content-warning TEXT includes the warning in a Mastodon status check.
--mastodon-quote checks a Mastodon status that quotes another post.
The YouTube tags preset reads one tag per LF-delimited line.
--write writes passing profile output to stdout and a status headline to stderr.
Exit status: 0 success, 1 invalid, refused, different, or needs review, 2 usage or system error, 3 incomplete.
";

struct Args {
    operation: Operation,
    budget: Budget,
    json: bool,
    detail: bool,
    write: bool,
    custom_profile: bool,
}

impl Args {
    fn assurance_scope(&self) -> &'static str {
        if self.custom_profile {
            " for destination checks"
        } else {
            ""
        }
    }
}

enum Operation {
    Inspect(OsString),
    Profile(Profile, OsString, Option<String>, bool),
    Compare(OsString, OsString),
    Target(Target, OsString),
    Help,
    Version,
}

enum Target {
    Hn(hn::Surface),
    CodeBidi,
    Terminal,
}

impl Target {
    fn id(&self) -> &'static str {
        match self {
            Self::Hn(surface) => surface.id(),
            Self::CodeBidi => "code-bidi",
            Self::Terminal => "terminal",
        }
    }
}

fn quote(s: &OsStr) -> String {
    format!("\"{}\"", text_policy::escape(s.as_encoded_bytes()))
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut options = Args {
        operation: Operation::Help,
        budget: DEFAULTS,
        json: false,
        detail: false,
        write: false,
        custom_profile: false,
    };
    let mut builder = Profile::builder();
    let mut destination = None;
    let mut warning = None;
    let mut mastodon_quote = false;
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
            Some("--mastodon-quote") => mastodon_quote = true,
            Some("--content-warning") => {
                if warning.is_some() {
                    return Err("select one content warning".into());
                }
                warning = Some(
                    args.next()
                        .and_then(|value| value.into_string().ok())
                        .ok_or("--content-warning requires UTF-8 text")?,
                );
            }
            Some("--reject" | "--repair" | "--dest" | "--limit") => {
                let value = args
                    .next()
                    .ok_or_else(|| format!("{} requires a value", quote(&arg)))?;
                let invalid = || format!("invalid value {} for {}", quote(&value), quote(&arg));
                let id = value.to_str().ok_or_else(invalid)?;
                builder = if arg == "--dest" {
                    if destination.is_some() {
                        return Err("select one destination preset".into());
                    }
                    let builder = builder.destination(id);
                    destination = Some(value);
                    builder
                } else {
                    options.custom_profile = true;
                    if arg == "--limit" {
                        let (unit, max) = id.split_once('=').ok_or_else(invalid)?;
                        builder.limit(
                            unit.parse::<Unit>().map_err(|_| invalid())?,
                            max.parse::<usize>().map_err(|_| invalid())?,
                        )
                    } else {
                        let rule = id.parse::<Rule>().map_err(|_| invalid())?;
                        if arg == "--reject" {
                            builder.reject(rule)
                        } else {
                            builder.repair(rule)
                        }
                    }
                };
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
                    Some("--input-bytes") => options.budget.input_bytes = value,
                    Some("--work") => options.budget.work = value,
                    Some("--findings") => options.budget.findings = value,
                    _ => options.budget.output_bytes = value,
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
    if (warning.is_some() || mastodon_quote) && destination.is_none() {
        return Err("content warning and quote options require the Mastodon status preset".into());
    }
    if options.custom_profile || destination.is_some() {
        let path = match words.as_slice() {
            [] => "-".into(),
            [(path, _)] => path.clone(),
            _ => return Err("a profile takes one input path".into()),
        };
        let profile = builder.build().map_err(|error| {
            if let (BuildError::UnknownId, Some(id)) = (error, destination) {
                format!("invalid value {} for \"--dest\"", quote(&id))
            } else {
                error.to_string()
            }
        })?;
        options.operation = Operation::Profile(profile, path, warning, mastodon_quote);
        return Ok(options);
    }
    if options.write {
        return Err("--write requires --reject, --repair, --limit or --dest".into());
    }
    options.operation = match words.as_slice() {
        [(op, false), rest @ ..] if op == "compare" => {
            let [(before, _), (after, _)] = rest else {
                return Err("compare requires two paths".into());
            };
            if before == "-" && after == "-" {
                return Err("only one comparison input can be stdin".into());
            }
            Operation::Compare(before.clone(), after.clone())
        }
        [(op, false), rest @ ..] if op == "target" => {
            let (target, file) = match rest {
                [(id, false), (surface, false), (file, _)] if id == "hn" => {
                    let surface = hn::Surface::parse(surface)
                        .ok_or_else(|| format!("unknown Hacker News surface {}", quote(surface)))?;
                    (Target::Hn(surface), file)
                }
                [(id, false), (file, _)] if id == "terminal" => (Target::Terminal, file),
                [(id, false), (file, _)] if id == "code-bidi" => (Target::CodeBidi, file),
                _ => return Err("target requires a known destination and a file".into()),
            };
            Operation::Target(target, file.clone())
        }
        [] => Operation::Inspect("-".into()),
        [(path, _)] => Operation::Inspect(path.clone()),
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
    Source,
    Submission,
    Stored,
    Rendered,
}

impl Stage {
    fn id(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Source => "source",
            Self::Submission => "submission",
            Self::Stored => "storage",
            Self::Rendered => "display",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Clear,
    Invalid,
    Refused,
    Attention,
    Unknown,
    Different,
    Incomplete(Resource),
}

impl Status {
    fn exit(self) -> u8 {
        match self {
            Self::Clear => 0,
            Self::Invalid | Self::Refused | Self::Attention | Self::Unknown | Self::Different => 1,
            Self::Incomplete(_) => 3,
        }
    }

    fn from_scan(scan: &text_policy::Scan) -> Self {
        match (scan.completeness, scan.utf8) {
            (Completeness::Incomplete(limit), _) => Self::Incomplete(limit),
            (_, Utf8::Invalid) => Self::Invalid,
            _ => Self::Clear,
        }
    }
}

struct Finding {
    rule: String,
    stage: Stage,
    source: Option<Span>,
    message: String,
    detail: Detail,
}

enum Detail {
    None,
    Hn {
        basis: &'static str,
        evidence: hn::Evidence,
        outcome: hn::Outcome,
    },
}

impl Finding {
    fn new(
        rule: impl Into<String>,
        stage: Stage,
        source: Option<Span>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            rule: rule.into(),
            stage,
            source,
            message: message.into(),
            detail: Detail::None,
        }
    }
}

struct Check {
    status: Status,
    findings: Vec<Finding>,
    omitted: usize,
    cap: usize,
}

impl Check {
    fn new(cap: usize) -> Self {
        Self {
            status: Status::Clear,
            findings: Vec::new(),
            omitted: 0,
            cap,
        }
    }

    fn push(&mut self, finding: Finding) {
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

fn library_error(error: Error) -> (u8, String) {
    let status = match error {
        Error::Exhausted(_) => 3,
        _ => 2,
    };
    (status, error.to_string())
}

fn output_error(error: io::Error) -> (u8, String) {
    (2, format!("cannot write output ({error})"))
}

fn run(args: Args) -> Result<u8, (u8, String)> {
    let budget = args.budget;
    let mut out = render::Output::new(budget.output_bytes);
    let status = match args.operation {
        Operation::Help => {
            let mut stdout = io::stdout().lock();
            writeln!(stdout, "{HELP}Rules (asterisk marks a repairable rule)")
                .map_err(output_error)?;
            for rule in Rule::ALL {
                let mark = if rule.repairable() { " *" } else { "" };
                writeln!(stdout, "  {}{mark}", rule.id()).map_err(output_error)?;
            }
            writeln!(stdout, "Presets (alias and dated ID)").map_err(output_error)?;
            for (alias, preset) in Profile::presets() {
                writeln!(stdout, "  {alias:<25} {}", preset.id).map_err(output_error)?;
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
        Operation::Inspect(ref file) => {
            let input = read(file, budget.input_bytes)?;
            let report = text_policy::inspect(&input, budget).map_err(library_error)?;
            let status = Status::from_scan(&report.scan);
            out.render(|out| {
                render::scan(
                    out,
                    &args,
                    "inspect",
                    file,
                    report.input,
                    &report.scan,
                    status,
                    None,
                )
            })?;
            status
        }
        Operation::Profile(ref profile, ref file, ref warning, quote) => {
            let input = read(file, budget.input_bytes)?;
            let mut draft = ProfileInput::new(&input);
            if let Some(warning) = warning.as_deref() {
                draft = draft.mastodon_warning(warning);
            }
            if quote {
                draft = draft.mastodon_quote();
            }
            let result = profile.apply(draft, budget).map_err(library_error)?;
            let status = match result.verdict {
                Verdict::Pass => Status::Clear,
                Verdict::Refuse(_) => Status::Refused,
                Verdict::InvalidUtf8 => Status::Invalid,
                Verdict::Incomplete(limit) => Status::Incomplete(limit),
                _ => return Err((2, "unknown profile verdict".into())),
            };
            let id = result.preset.map_or("profile", |preset| preset.id);
            if args.write && status == Status::Clear {
                let output = result
                    .output
                    .as_deref()
                    .ok_or_else(|| library_error(Error::Internal))?;
                let mut stdout = io::stdout().lock();
                stdout
                    .write_all(output.as_bytes())
                    .and_then(|()| stdout.flush())
                    .map_err(output_error)?;
                if let Some(preset) = result.preset {
                    eprintln!(
                        "{id}: {} output bytes | {}{} | Unicode {}",
                        output.len(),
                        preset.assurance,
                        args.assurance_scope(),
                        result.unicode_version
                    );
                } else {
                    eprintln!(
                        "{id}: {} output bytes | Unicode {}",
                        output.len(),
                        result.unicode_version
                    );
                }
                return Ok(status.exit());
            }
            out.render(|out| {
                render::scan(
                    out,
                    &args,
                    id,
                    file,
                    &input,
                    &result.scan,
                    status,
                    Some((profile, &result)),
                )
            })?;
            status
        }
        Operation::Compare(ref before, ref after) => {
            let a = read(before, budget.input_bytes)?;
            let left = budget.input_bytes.saturating_sub(a.len());
            let b = read(after, left)?;
            let (status, difference) = if a.len() > budget.input_bytes || b.len() > left {
                (Status::Incomplete(Resource::InputBytes), None)
            } else if a.len().min(b.len()) > budget.work {
                (Status::Incomplete(Resource::Work), None)
            } else {
                let difference = a
                    .iter()
                    .zip(&b)
                    .position(|(a, b)| a != b)
                    .or_else(|| (a.len() != b.len()).then_some(a.len().min(b.len())));
                (
                    if difference.is_some() {
                        Status::Different
                    } else {
                        Status::Clear
                    },
                    difference,
                )
            };
            out.render(|out| {
                render::compare(out, &args, before, after, &a, &b, status, difference)
            })?;
            status
        }
        Operation::Target(ref target, ref file) => {
            let bytes = read(file, budget.input_bytes)?;
            let (check, counts, examined) = target_check(target, &bytes, budget)?;
            out.render(|out| {
                render::target(out, &args, target, file, &bytes, &check, counts, examined)
            })?;
            check.status
        }
    };
    if args.write {
        io::stderr().lock().write_all(out.bytes())
    } else {
        let mut stdout = io::stdout().lock();
        stdout.write_all(out.bytes()).and_then(|()| stdout.flush())
    }
    .map_err(output_error)?;
    Ok(status.exit())
}

fn target_check(
    target: &Target,
    bytes: &[u8],
    budget: Budget,
) -> Result<(Check, Option<text_policy::Counts>, usize), (u8, String)> {
    let mut check = Check::new(budget.findings);
    let cost = match target {
        Target::Hn(_) => 32,
        _ => 2,
    };
    let by_input = bytes.len().min(budget.input_bytes);
    let examined = by_input.min(budget.work / cost);
    if examined < bytes.len() {
        check.status = Status::Incomplete(if examined < by_input {
            Resource::Work
        } else {
            Resource::InputBytes
        });
        return Ok((check, None, 0));
    }
    if let Target::Terminal = target {
        return Ok((terminal::check(bytes, budget.findings), None, examined));
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        check.status = Status::Invalid;
        for chunk in bytes
            .utf8_chunks()
            .scan(0, |base, chunk| {
                let start = *base + chunk.valid().len();
                *base = start + chunk.invalid().len();
                Some(start..*base)
            })
            .filter(|span| !span.is_empty())
        {
            check.push(Finding::new(
                "malformed_utf8",
                Stage::Source,
                Some(chunk),
                "These bytes are malformed UTF-8.",
            ));
        }
        return Ok((check, None, examined));
    };
    if let Target::Hn(surface) = target {
        let counts = text_policy::measure(text, budget).map_err(library_error)?;
        return Ok((
            hn::check(*surface, text, counts, budget.findings),
            Some(counts),
            examined,
        ));
    }
    for (i, c) in text.char_indices() {
        let classes = Classes::of(c);
        if classes.contains(Class::BidiControl) {
            check.status = Status::Refused;
            check.push(Finding::new(
                "bidi_control",
                Stage::Source,
                Some(i..i + c.len_utf8()),
                format!(
                    "Escape literal U+{:04X} {}.",
                    u32::from(c),
                    text_policy::Kind::Scalar { scalar: c, classes }.name()
                ),
            ));
        }
    }
    Ok((check, None, examined))
}

fn main() -> ExitCode {
    let result = parse(std::env::args_os().skip(1))
        .map_err(|message| (2, message))
        .and_then(run);
    match result {
        Ok(code) => ExitCode::from(code),
        Err((code, message)) => {
            eprintln!("text-inspect: {message}");
            ExitCode::from(code)
        }
    }
}
