//! Inspect bytes, apply a publication profile or compare originals.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

use text_policy::{
    Budget, BuildError, Class, Classes, Completeness, Context, Error, FieldId, Kind, OutputContext,
    PackId, PackSet, Profile, ProfileInput, Repertoire, Resource, Rule, Unit, Utf8, Verdict,
};

#[path = "inspector/hn.rs"]
mod hn;
#[path = "inspector/names.rs"]
mod names;
#[path = "inspector/render.rs"]
mod render;
#[path = "inspector/terminal.rs"]
mod terminal;

type Span = Range<usize>;

const DEFAULTS: Budget = Budget::new()
    .with_input_bytes(131_072)
    .with_work(8_388_608)
    .with_findings(100)
    .with_output_bytes(2_097_152);

const HELP: &str = "\
Inspect source bytes or run one named operation.

Usage:
  text-inspect [FILE|-]
  text-inspect --field ID --allow PACK [--limit UNIT=MAX] [FILE|-]
  text-inspect [--reject ID]... [--repair ID]... [--allow PACK]... [--limit UNIT=MAX] [--dest ID] [FILE|-]
  text-inspect compare BEFORE AFTER
  text-inspect target hn SURFACE FILE
  text-inspect target code-bidi FILE
  text-inspect target terminal FILE

Inspection reads stdin by default. Use - for stdin or -- before a literal path.
HN surfaces: title, show-body, ask-body, tell-body, comment, about, url.
Report options: --detail, --json (schema 3).
Detail uses remaining work and marks unavailable text.
Incomplete JSON reports give the limit and omit detailed source strings.
Budgets: --input-bytes 131072 (intake to EOF or cap), --work 8388608 (processing),
         --findings 100, --output-bytes 2097152.
Profile limits: bytes, scalars, utf16, graphemes. Repeat --limit for different units.
--field ID selects prose@1 or label@1 and requires at least one --allow PACK.
Packs: latin@1, greek-limited@1, cyrillic-limited@1, cjk-limited@1.
Repeat --allow to select a union of writing-system packs.
--dest ID accepts a dated destination ID or its latest alias.
Repairs run in order from CR through paste debris, space variants, hyphen variants,
emoji, line-end whitespace and outer whitespace. Rejected rules are checked before NFC.
All selected rules must pass on the output.
--content-warning TEXT includes the warning in a Mastodon status check.
--mastodon-quote checks a Mastodon status that quotes another post.
The YouTube tags preset reads one tag per LF-delimited line.
--write writes passing profile output to stdout and a status headline to stderr.
Use --detail when a warning was repaired or the output bytes would reparse as a different tag list.
Exit status: 0 success, 1 invalid, refused, different, or needs review, 2 usage or system error, 3 incomplete.
";

struct Args {
    operation: Operation,
    budget: Budget,
    json: bool,
    detail: bool,
    write: bool,
}

enum Operation {
    Inspect(OsString),
    Profile(Box<Profile>, OsString, Option<OsString>, bool),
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

fn mastodon_context(warning: Option<&OsStr>, quote: bool) -> Option<Context<'_>> {
    if let Some(warning) = warning {
        Some(Context::MastodonStatusBytes {
            warning: warning.as_encoded_bytes(),
            quote,
        })
    } else {
        quote.then_some(Context::MastodonStatus {
            warning: None,
            quote,
        })
    }
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut options = Args {
        operation: Operation::Help,
        budget: DEFAULTS,
        json: false,
        detail: false,
        write: false,
    };
    let mut custom_rules = false;
    let mut builder = Profile::builder();
    let mut destination = None;
    let mut field = None;
    let mut packs: Option<PackSet> = None;
    let mut limits = Vec::new();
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
                warning = Some(args.next().ok_or("--content-warning requires UTF-8 text")?);
            }
            Some("--reject" | "--repair" | "--dest" | "--field" | "--allow" | "--limit") => {
                let value = args
                    .next()
                    .ok_or_else(|| format!("{} requires a value", quote(&arg)))?;
                let invalid = || format!("invalid value {} for {}", quote(&value), quote(&arg));
                let id = value.to_str().ok_or_else(invalid)?;
                match arg.to_str() {
                    Some("--dest") => {
                        if destination.is_some() {
                            return Err("select one destination preset".into());
                        }
                        builder = builder.destination(id);
                        destination = Some(value);
                    }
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
                        let max = max.parse::<usize>().map_err(|_| invalid())?;
                        if limits.iter().any(|&(used, _)| used == unit) {
                            return Err(BuildError::DuplicateLimit(unit).to_string());
                        }
                        limits.push((unit, max));
                    }
                    _ => {
                        custom_rules = true;
                        let rule = id.parse::<Rule>().map_err(|_| invalid())?;
                        builder = if arg == "--reject" {
                            builder.reject(rule)
                        } else {
                            builder.repair(rule)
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
                    Some("--findings") => options.budget = options.budget.with_findings(value),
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
    let context = mastodon_context(warning.as_deref(), mastodon_quote);
    if custom_rules
        || destination.is_some()
        || context.is_some()
        || field.is_some()
        || packs.is_some()
        || !limits.is_empty()
    {
        let path = match words.as_slice() {
            [] => "-".into(),
            [(path, _)] => path.clone(),
            _ => return Err("a profile takes one input path".into()),
        };
        let profile = if let Some(field) = field {
            if custom_rules || destination.is_some() {
                return Err("--field accepts only --allow and --limit profile options".into());
            }
            let invalid = || format!("invalid value {} for \"--field\"", quote(&field));
            let id = field.to_str().ok_or_else(invalid)?;
            let field_id = id.parse::<FieldId>().map_err(|_| invalid())?;
            let packs = packs.ok_or_else(|| BuildError::EmptyPacks.to_string())?;
            let profile =
                Profile::field(field_id.as_str(), packs).map_err(|error| error.to_string())?;
            limits
                .into_iter()
                .fold(profile, |profile, (unit, max)| profile.limit(unit, max))
        } else {
            if let Some(packs) = packs {
                builder = builder.repertoire(Repertoire::packs(packs));
            }
            for (unit, max) in limits {
                builder = builder.limit(unit, max);
            }
            builder.build().map_err(|error| {
                if let (BuildError::UnknownId, Some(id)) = (error, destination) {
                    format!("invalid value {} for \"--dest\"", quote(&id))
                } else {
                    error.to_string()
                }
            })?
        };
        profile
            .validate_context(context)
            .map_err(|error| error.to_string())?;
        options.operation = Operation::Profile(Box::new(profile), path, warning, mastodon_quote);
        return Ok(options);
    }
    if options.write {
        return Err(
            "--write requires --field, --allow, --reject, --repair, --limit or --dest".into(),
        );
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
            (_, Utf8::Invalid) => Self::Invalid,
            (Completeness::Incomplete(limit), _) => Self::Incomplete(limit),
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
    character: Option<Kind>,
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
            character: None,
        }
    }
}

struct Check {
    status: Status,
    deciding: Option<(String, Option<Span>, Option<Kind>)>,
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
            self.deciding = Some((
                finding.rule.clone(),
                finding.source.clone(),
                finding.character,
            ));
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

fn library_error(error: Error) -> (u8, String) {
    if matches!(error, Error::InvalidMastodonWarning) {
        return (2, "--content-warning requires UTF-8 text".into());
    }
    let status = match error {
        Error::Exhausted(_) => 3,
        _ => 2,
    };
    (status, error.to_string())
}

fn output_error(error: io::Error) -> (u8, String) {
    (2, format!("cannot write output ({error})"))
}

fn repaired_warning<'a>(context: Option<&'a OutputContext<'_>>) -> Option<&'a str> {
    match context {
        Some(OutputContext::MastodonStatus {
            warning: Some(Cow::Owned(warning)),
            ..
        }) => Some(warning),
        _ => None,
    }
}

fn run(args: Args) -> Result<u8, (u8, String)> {
    let budget = args.budget;
    let input_cap = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    let work_cap = usize::try_from(budget.work()).unwrap_or(usize::MAX);
    let output_cap = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);
    let mut out = render::Output::new(output_cap);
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
            let input = read(file, input_cap)?;
            let report = text_policy::inspect(&input, budget).map_err(library_error)?;
            let status = Status::from_scan(&report.scan);
            render::scan(
                &mut out,
                &args,
                "inspect",
                file,
                report.input,
                &report.scan,
                status,
                None,
                None,
                report.work_remaining(),
                report.malformed_source().map(render::Decision::malformed),
                report.scan.completeness != Completeness::Complete,
            )?;
            status
        }
        Operation::Profile(ref profile, ref file, ref warning, quote) => {
            let warning_bytes = warning.as_deref().map_or(0, OsStr::len);
            let input = match input_cap.checked_sub(warning_bytes) {
                Some(remaining) => read(file, remaining)?,
                None => Vec::new(),
            };
            let mut draft = ProfileInput::new(&input);
            if let Some(context) = mastodon_context(warning.as_deref(), quote) {
                draft = draft.with_context(context);
            }
            let result = if args.write {
                profile.apply_for_output(draft, budget)
            } else {
                profile.apply(draft, budget)
            }
            .map_err(library_error)?;
            let mut status = match result.verdict {
                Verdict::Pass => Status::Clear,
                Verdict::Refuse(_) => Status::Refused,
                Verdict::InvalidUtf8 => Status::Invalid,
                Verdict::Incomplete(limit) => Status::Incomplete(limit),
                _ => return Err((2, "unknown profile verdict".into())),
            };
            let id = result
                .preset
                .map(|preset| preset.id)
                .or_else(|| profile.field_id().map(|id| id.as_str()))
                .unwrap_or("profile");
            if args.write && status == Status::Clear {
                let output = result
                    .output
                    .as_deref()
                    .ok_or_else(|| library_error(Error::Internal))?;
                if repaired_warning(result.output_context.as_ref()).is_some() {
                    return Err((
                        2,
                        "--write cannot return a repaired content warning. Use --detail.".into(),
                    ));
                }
                if result.youtube_tags_preserve_lf_boundaries() == Some(false) {
                    return Err((2, "--write cannot preserve the repaired YouTube tag boundaries. Use --detail.".into()));
                }
                if output.len() > result.work_remaining() {
                    status = Status::Incomplete(Resource::Work);
                } else {
                    let mut stdout = io::stdout().lock();
                    stdout
                        .write_all(output.as_bytes())
                        .and_then(|()| stdout.flush())
                        .map_err(output_error)?;
                    if let Some(preset) = result.preset {
                        eprintln!(
                            "{id}: {} output byte{} | {} for destination checks | Unicode {}",
                            output.len(),
                            render::plural(output.len()),
                            preset.destination_assurance,
                            result.unicode_version
                        );
                    } else {
                        eprintln!(
                            "{id}: {} output byte{} | Unicode {}",
                            output.len(),
                            render::plural(output.len()),
                            result.unicode_version
                        );
                    }
                    return Ok(status.exit());
                }
            }
            render::scan(
                &mut out,
                &args,
                id,
                file,
                &input,
                &result.scan,
                status,
                Some((profile, &result)),
                warning.as_deref().map(OsStr::as_encoded_bytes),
                result.work_remaining(),
                render::Decision::profile(&result),
                !result.findings_complete(),
            )?;
            status
        }
        Operation::Compare(ref before, ref after) => {
            let a = read(before, input_cap)?;
            let left = input_cap.saturating_sub(a.len());
            let b = read(after, left)?;
            let (status, difference, remaining) = if a.len() > input_cap || b.len() > left {
                (Status::Incomplete(Resource::InputBytes), None, work_cap)
            } else {
                let common = a.len().min(b.len());
                let compared = common.min(work_cap);
                let mismatch = a.iter().zip(&b).take(compared).position(|(a, b)| a != b);
                if let Some(offset) = mismatch {
                    (Status::Different, Some(offset), work_cap - offset - 1)
                } else if compared < common {
                    (Status::Incomplete(Resource::Work), None, 0)
                } else if a.len() != b.len() {
                    (Status::Different, Some(common), work_cap - common)
                } else {
                    (Status::Clear, None, work_cap - common)
                }
            };
            out.render(
                &args,
                "compare",
                status,
                difference.map(render::Decision::Difference),
                false,
                |out| render::compare(out, &args, before, after, &a, &b, status, remaining),
            )?;
            status
        }
        Operation::Target(ref target, ref file) => {
            let bytes = read(file, input_cap)?;
            // Reserve all target passes, including HN's measurement, before checking.
            let cost = if matches!(target, Target::Hn(_)) {
                32
            } else {
                2
            };
            let reserved = bytes.len().min(input_cap).min(work_cap / cost);
            let (check, counts, examined) = target_check(target, &bytes, budget, reserved)?;
            let remaining = work_cap - reserved * cost;
            out.render(
                &args,
                target.id(),
                check.status,
                render::Decision::target(&check),
                examined != bytes.len(),
                |out| {
                    render::target(
                        out, &args, target, file, &bytes, &check, counts, examined, remaining,
                    )
                },
            )?;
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
    reserved: usize,
) -> Result<(Check, Option<text_policy::Counts>, usize), (u8, String)> {
    let complete = reserved == bytes.len();
    if complete && matches!(target, Target::Terminal) {
        return Ok((terminal::check(bytes, budget.findings()), None, reserved));
    }
    let mut check = Check::new(budget.findings());
    let prefix = bytes
        .get(..reserved)
        .ok_or_else(|| library_error(Error::Internal))?;
    let stage = if matches!(target, Target::Terminal) {
        Stage::Terminal
    } else {
        Stage::Source
    };
    let mut tail = prefix;
    let (text, examined) = loop {
        let error = match std::str::from_utf8(tail) {
            Ok(text) => break (text, reserved),
            Err(error) => error,
        };
        let start = reserved - tail.len() + error.valid_up_to();
        let end = match error.error_len() {
            Some(len) => start + len,
            None if complete => reserved,
            None => break ("", start),
        };
        check.push(
            Finding::new(
                "malformed_utf8",
                stage,
                Some(start..end),
                "These bytes are malformed UTF-8.",
            ),
            Status::Invalid,
        );
        tail = prefix
            .get(end..)
            .ok_or_else(|| library_error(Error::Internal))?;
    };
    let input_cap = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    if !complete && check.status == Status::Clear {
        check.status = Status::Incomplete(if reserved < bytes.len().min(input_cap) {
            Resource::Work
        } else {
            Resource::InputBytes
        });
    }
    if check.status != Status::Clear {
        return Ok((check, None, examined));
    }
    if let Target::Hn(surface) = target {
        let counts = text_policy::measure(text, budget).map_err(library_error)?;
        return Ok((
            hn::check(*surface, text, counts, budget.findings()),
            Some(counts),
            examined,
        ));
    }
    for (i, c) in text.char_indices() {
        let classes = Classes::of(c);
        if classes.contains(Class::BidiControl) {
            let kind = Kind::Scalar { scalar: c, classes };
            let finding = Finding {
                character: Some(kind),
                ..Finding::new(
                    "bidi_control",
                    Stage::Source,
                    Some(i..i + c.len_utf8()),
                    format!("Escape literal U+{:04X} {}.", u32::from(c), names::name(c)),
                )
            };
            check.push(finding, Status::Refused);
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
