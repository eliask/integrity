//! `text-inspect facts`: experimental inspection facts for one text or a batch of samples, a
//! mergeable summary, and the scalar inventory of the edition.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

use text_policy::inspection::{
    DetailRequest, Feature, FeatureCount, FeatureSelection, INSPECTION_FORMAT, Inspection,
    InspectionOutcome, InspectionRequest, Vocabulary, inspect,
};
use text_policy::{BuildError, Class, Edition, Input, OperationError, Options};

use crate::inventory::{Population, scalar_inventory};
use crate::write::check_destination;
use crate::{Stdout, parse_count, quote, split_option_values};

use crate::json::{JcsValue, ParseLimits};
use crate::records;
use crate::render::to_io;
use crate::sha256::{Sha256, hex_digest, sha256};

const SUMMARY_FORMAT: &str = "inspection-summary-experimental-1";
const RESULT_FORMAT: &str = "inspection-result-experimental-1";
const INVENTORY_FORMAT: &str = "inspection-inventory-experimental-1";
const DEFAULT_SPANS: usize = 4;
const DEFAULT_WITNESSES: usize = 5;
const HISTOGRAM_BOUNDS: [u64; 5] = [16, 64, 256, 1024, 4096];
const DEFAULT_INPUT_BYTES: u64 = 131_072;

/// The `outcome` of a text that gave no result: `not-evaluated` for one over its cap, otherwise
/// `stopped`.
const fn stop_outcome(error: OperationError) -> &'static str {
    match error {
        OperationError::InputTooLarge { .. } => "not-evaluated",
        _ => "stopped",
    }
}

/// The identifier of an operation error in this format.
const fn error_id(error: OperationError) -> &'static str {
    match error {
        OperationError::InputTooLarge { .. } => "input_too_large",
        OperationError::Capacity {
            resource: text_policy::Resource::Output,
            ..
        } => "output_capacity",
        OperationError::Capacity {
            resource: text_policy::Resource::Storage,
            ..
        } => "storage_capacity",
        OperationError::AllocationFailed => "allocation_failed",
        OperationError::Internal => "internal",
        _ => "unknown",
    }
}

/// The `"error"` and `"limit"` fields of a result that gave no counts. A text over its cap needs
/// no error: its outcome is `not-evaluated`.
fn json_error(
    out: &mut (impl std::fmt::Write + ?Sized),
    error: OperationError,
) -> std::fmt::Result {
    if !matches!(error, OperationError::InputTooLarge { .. }) {
        write!(out, ",\"error\":\"{}\"", error_id(error))?;
    }
    match error {
        OperationError::InputTooLarge { limit, .. } | OperationError::Capacity { limit, .. } => {
            write!(out, ",\"limit\":{limit}")
        }
        _ => Ok(()),
    }
}

/// The vocabulary of one edition and how many occurrences `facts` keeps per feature.
pub(crate) struct Plan {
    vocabulary: Vocabulary,
    spans: usize,
}

impl Plan {
    pub(crate) fn new(edition: Edition, spans: usize) -> Result<Self, BuildError> {
        Ok(Self {
            vocabulary: Vocabulary::new(edition)?,
            spans,
        })
    }

    pub(crate) const fn edition(&self) -> Edition {
        self.vocabulary.edition()
    }

    pub(crate) fn features(&self) -> &[Feature] {
        self.vocabulary.features()
    }

    pub(crate) fn feature_index(&self, id: &str) -> Option<usize> {
        self.vocabulary.feature_index(id)
    }

    fn manifest_json(&self) -> &str {
        self.vocabulary.manifest_json()
    }

    pub(crate) fn feature_digest(&self) -> &str {
        self.vocabulary.feature_digest()
    }

    const fn spans_per_feature(&self) -> usize {
        self.spans
    }

    /// Count every feature of `input`, keeping up to `spans` occurrences of each.
    pub(crate) fn inspect<'a>(
        &self,
        input: impl Into<Input<'a>>,
        caps: Options,
    ) -> Result<InspectionOutcome, OperationError> {
        // The vocabulary was built, so the edition has the anatomy tables a request needs.
        let request = InspectionRequest::new(self.edition())
            .map_err(|_| OperationError::Internal)?
            .features(FeatureSelection::ALL)
            .detail(DetailRequest::NONE.occurrences(usize::MAX, self.spans));
        inspect(input, &request, &caps)
    }
}

/// Each feature's count, in vocabulary order.
pub(crate) fn counts(inspection: &Inspection) -> impl Iterator<Item = u64> + '_ {
    inspection.features().iter().map(FeatureCount::count)
}

fn to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// Aggregate bounds on what a run over samples retains, far above the corpus in
/// `text-policy/tools/corpus` (7,976 records in 13 strata).
#[derive(Clone, Copy)]
struct Bounds {
    /// Sample IDs, kept to refuse duplicates.
    ids: usize,
    /// Bytes of those sample IDs.
    id_bytes: usize,
    /// Strata in one summary.
    strata: usize,
}

const DEFAULT_BOUNDS: Bounds = Bounds {
    ids: 1_000_000,
    id_bytes: 67_108_864,
    strata: 4_096,
};

pub(crate) const HELP: &str = "\
Count what texts contain under one edition. The format is experimental.

Usage:
  text-inspect facts [--spans N] [FILE|-]
  text-inspect facts --samples FILE [--by FIELD] [--spans N] [--witnesses K]
                     [--results OUT [--overwrite]]
  text-inspect facts --merge SUMMARY...
  text-inspect facts --manifest
  text-inspect facts --inventory
  text-inspect facts --ranges ID
Each form also takes --edition ID; the default is the newest edition this build installs.

FILE prints one JSON result. --samples reads JSON Lines records, each an object with a
string \"id\" and a string \"text\", and prints a summary per value of the string field
FIELD (one stratum, \"all\", without --by). --results also writes one result per sample, to a new file (--overwrite replaces an existing
one, never the samples file or a symbolic link).
--merge combines summaries of disjoint samples made with the same edition, vocabulary and
options.
Counts are complete for every completed text; --spans (default 4) bounds the spans kept per
feature and --witnesses (default 5) the lowest-hash spans a summary keeps per feature.
--inventory counts every Unicode scalar value; --ranges lists one population's ranges.
Caps per text: --input-bytes 131072 (a longer text is not inspected) and --storage-bytes
(working storage; the default scales with --input-bytes).
Bounds per run: --max-ids 1000000 and --max-id-bytes 67108864 (sample IDs kept), --max-strata
4096 (strata in a summary, also when merging). Exceeding a bound is an error.
A match is not a refusal. Exit status: 0 complete, 1 invalid encoding of FILE,
2 usage, input or output error or an exceeded bound, 3 a text not inspected or stopped at a
cap, 4 an edition this build does not install.
";

type CliResult<T> = Result<T, (u8, String)>;

/// Refuse `--results PATH` before the samples are read: a symbolic link, the samples file under
/// any name, or an existing file without `--overwrite`.
fn check_results(path: &OsStr, samples: &OsStr, overwrite: bool) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(format!(
            "--results does not follow the symbolic link {}; give the path of a new file",
            quote(path)
        ));
    }
    check_destination("--results", path, overwrite, samples, "is the samples file")
}

fn usage(message: impl Into<String>) -> (u8, String) {
    (2, message.into())
}

fn unavailable_edition(message: impl Into<String>) -> (u8, String) {
    (4, message.into())
}

fn output_error(error: io::Error) -> (u8, String) {
    (
        2,
        format!("cannot write output ({})", super::io_words(&error)),
    )
}

/// A JSON string with every non-ASCII character escaped, and the `[` of a `##[`, so that no line
/// reads as a workflow command in a CI log.
fn json_string(out: &mut impl Write, value: &str) -> io::Result<()> {
    let mut escaped = String::new();
    let _ = records::string(&mut escaped, value, true);
    out.write_all(super::shown::guarded(super::Format::Json, &escaped).as_bytes())
}

enum Mode {
    Text(OsString),
    Samples {
        path: OsString,
        by: Option<String>,
        results: Option<OsString>,
        overwrite: bool,
    },
    Merge(Vec<OsString>),
    Manifest,
    Inventory,
    Ranges(String),
}

struct Args {
    mode: Mode,
    edition: Edition,
    spans: usize,
    witnesses: usize,
    caps: Options,
    bounds: Bounds,
}

/// The options that take a value, which may also be written `--option=value`.
const VALUE_OPTIONS: &[&str] = &[
    "--ranges",
    "--samples",
    "--by",
    "--results",
    "--spans",
    "--witnesses",
    "--input-bytes",
    "--storage-bytes",
    "--max-ids",
    "--max-id-bytes",
    "--max-strata",
    "--edition",
];

fn parse(args: impl Iterator<Item = OsString>) -> CliResult<Option<Args>> {
    let args = split_option_values(args, |name| VALUE_OPTIONS.contains(&name));
    // --help anywhere before -- prints the help, whatever else the line holds, as it does for
    // every other operation.
    let mut scan = args.iter();
    while let Some(arg) = scan.next().filter(|arg| *arg != "--") {
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(None),
            Some(name) if VALUE_OPTIONS.contains(&name) => {
                scan.next();
            }
            _ => {}
        }
    }
    let mut args = args.into_iter();
    let mut text: Option<OsString> = None;
    let mut samples = None;
    let mut by = None;
    let mut results = None;
    let mut overwrite = false;
    let mut merge: Option<Vec<OsString>> = None;
    let mut manifest = false;
    let mut inventory = false;
    let mut ranges = None;
    let mut spans = DEFAULT_SPANS;
    let mut witnesses = DEFAULT_WITNESSES;
    let mut input_bytes = DEFAULT_INPUT_BYTES;
    let mut storage_bytes = None;
    let mut bounds = DEFAULT_BOUNDS;
    let mut edition: Option<OsString> = None;
    let mut positional = false;
    let mut words = 0usize;
    while let Some(arg) = args.next() {
        let flag = if positional { None } else { arg.to_str() };
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| usage(format!("{name} requires a value")))
        };
        let number = |raw: OsString, name: &str| parse_count(name, &raw).map_err(usage);
        match flag {
            Some("--help" | "-h") => return Ok(None),
            Some("--") => positional = true,
            Some("--manifest") => manifest = true,
            Some("--inventory") => inventory = true,
            Some("--ranges") => ranges = Some(utf8(value("--ranges")?, "--ranges")?),
            Some("--samples") => samples = Some(value("--samples")?),
            Some("--by") => by = Some(utf8(value("--by")?, "--by")?),
            Some("--results") => results = Some(value("--results")?),
            Some("--overwrite") => overwrite = true,
            Some("--spans") => spans = to_usize(number(value("--spans")?, "--spans")?),
            Some("--witnesses") => {
                witnesses = to_usize(number(value("--witnesses")?, "--witnesses")?);
            }
            Some("--input-bytes") => {
                input_bytes = number(value("--input-bytes")?, "--input-bytes")?
            }
            Some("--storage-bytes") => {
                storage_bytes = Some(number(value("--storage-bytes")?, "--storage-bytes")?);
            }
            Some("--max-ids") => bounds.ids = to_usize(number(value("--max-ids")?, "--max-ids")?),
            Some("--max-id-bytes") => {
                bounds.id_bytes = to_usize(number(value("--max-id-bytes")?, "--max-id-bytes")?);
            }
            Some("--max-strata") => {
                bounds.strata = to_usize(number(value("--max-strata")?, "--max-strata")?);
            }
            Some("--merge") => merge = Some(Vec::new()),
            Some("--edition") => {
                if edition.replace(value("--edition")?).is_some() {
                    return Err(usage("specify at most one --edition"));
                }
            }
            Some(other) if other != "-" && other.starts_with('-') => {
                return Err(usage(format!(
                    "unknown facts option {}",
                    quote(arg.as_os_str())
                )));
            }
            _ => {
                words += 1;
                match &mut merge {
                    Some(paths) => paths.push(arg),
                    None => text = Some(arg),
                }
            }
        }
    }
    let selected = [
        manifest,
        inventory,
        ranges.is_some(),
        samples.is_some(),
        merge.is_some(),
    ]
    .into_iter()
    .filter(|&on| on)
    .count();
    if selected > 1 {
        return Err(usage(
            "choose one of --manifest, --inventory, --ranges, --samples and --merge",
        ));
    }
    if (by.is_some() || results.is_some()) && samples.is_none() {
        return Err(usage("--by and --results need --samples"));
    }
    if overwrite && results.is_none() {
        return Err(usage("--overwrite applies only to --results"));
    }
    if let (Some(results), Some(samples)) = (&results, &samples) {
        check_results(results, samples, overwrite).map_err(usage)?;
    }
    let takes_text = selected == 0;
    if (takes_text && words > 1) || (!takes_text && merge.is_none() && words > 0) {
        return Err(usage("too many arguments"));
    }
    let mode = if manifest {
        Mode::Manifest
    } else if inventory {
        Mode::Inventory
    } else if let Some(id) = ranges {
        Mode::Ranges(id)
    } else if let Some(path) = samples {
        Mode::Samples {
            path,
            by,
            results,
            overwrite,
        }
    } else if let Some(paths) = merge {
        if paths.is_empty() {
            return Err(usage("--merge needs at least one summary"));
        }
        Mode::Merge(paths)
    } else {
        Mode::Text(text.unwrap_or_else(|| "-".into()))
    };
    let caps = Options::for_max_input(input_bytes);
    let caps = match storage_bytes {
        Some(bytes) => caps.with_storage_bytes(bytes),
        None => caps,
    };
    let edition = match edition {
        None => Edition::newest()
            .ok_or_else(|| unavailable_edition("this build installs no Unicode edition"))?,
        Some(raw) => raw.to_str().and_then(Edition::from_id).ok_or_else(|| {
            let installed: Vec<&str> = Edition::installed().iter().map(|ed| ed.id()).collect();
            unavailable_edition(format!(
                "edition {} is not installed in this build (installed: {})",
                quote(&raw),
                installed.join(", ")
            ))
        })?,
    };
    Ok(Some(Args {
        mode,
        edition,
        spans,
        witnesses,
        caps,
        bounds,
    }))
}

fn utf8(raw: OsString, name: &str) -> CliResult<String> {
    raw.into_string()
        .map_err(|_| usage(format!("{name} requires UTF-8")))
}

fn to_usize(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

pub(crate) fn run(args: impl Iterator<Item = OsString>, stdout: &mut Stdout) -> CliResult<u8> {
    let Some(options) = parse(args)? else {
        stdout.write_all(HELP.as_bytes()).map_err(output_error)?;
        return Ok(0);
    };
    let plan = Plan::new(options.edition, options.spans).map_err(|error| (2, error.to_string()))?;
    let mut out = BufWriter::new(stdout);
    let code = match &options.mode {
        Mode::Manifest => {
            writeln!(out, "{}", plan.manifest_json()).map_err(output_error)?;
            0
        }
        Mode::Text(path) => {
            let bytes = read_file(path, to_usize(options.caps.input_bytes()))?;
            let outcome = plan.inspect(Input::utf8_bytes(&bytes), options.caps);
            let name = path.to_string_lossy();
            write_result(&mut out, &plan, Some(&name), None, None, &outcome)
                .map_err(output_error)?;
            match outcome {
                Ok(InspectionOutcome::Complete(_)) => 0,
                Ok(InspectionOutcome::InvalidEncoding(..)) => 1,
                Err(_) => 3,
            }
        }
        Mode::Samples {
            path,
            by,
            results,
            overwrite,
        } => {
            let mut summary = Summary::new(&plan, by.clone(), options.witnesses);
            let mut results = match results {
                Some(path) => {
                    let file = std::fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(true)
                        .create_new(!overwrite)
                        .open(path)
                        .map_err(|error| {
                            (
                                2,
                                format!(
                                    "cannot create {} ({})",
                                    quote(path),
                                    super::io_words(&error)
                                ),
                            )
                        })?;
                    Some(BufWriter::new(file))
                }
                None => None,
            };
            let incomplete = run_samples(
                &plan,
                path,
                by.as_deref(),
                &options,
                &mut summary,
                results.as_mut(),
            )?;
            if let Some(mut results) = results {
                results.flush().map_err(output_error)?;
            }
            summary.write(&mut out, &plan).map_err(output_error)?;
            if incomplete { 3 } else { 0 }
        }
        Mode::Merge(paths) => {
            let mut merged: Option<Summary> = None;
            for path in paths {
                let bytes = read_file(path, usize::MAX)?;
                let summary = Summary::parse(&bytes, &plan)
                    .map_err(|message| (2, format!("{}: {message}", quote(path))))?;
                let at = |message: String| (2, format!("{}: {message}", quote(path)));
                let summary = match merged {
                    None => summary,
                    Some(mut merged) => {
                        merged.merge(summary).map_err(at)?;
                        merged
                    }
                };
                if summary.strata.len() > options.bounds.strata {
                    return Err(at(format!(
                        "more strata than --max-strata {}",
                        options.bounds.strata
                    )));
                }
                merged = Some(summary);
            }
            if let Some(merged) = merged {
                merged.write(&mut out, &plan).map_err(output_error)?;
            }
            0
        }
        Mode::Inventory => {
            write_inventory(&mut out, &plan)?;
            0
        }
        Mode::Ranges(id) => {
            let inventory =
                scalar_inventory(&plan).map_err(|error| (2, format!("inventory: {error}")))?;
            let population = plan
                .feature_index(id)
                .and_then(|index| inventory.features().get(index))
                .or_else(|| {
                    inventory
                        .classes()
                        .iter()
                        .find(|(class, _)| class_id(*class) == *id)
                        .map(|(_, population)| population)
                })
                .ok_or_else(|| usage(format!("unknown population {}", quote(id.as_ref()))))?;
            out.write_all(population.listing().as_bytes())
                .map_err(output_error)?;
            0
        }
    };
    out.flush().map_err(output_error)?;
    Ok(code)
}

fn read_file(path: &OsString, limit: usize) -> CliResult<Vec<u8>> {
    let read = |reader: &mut dyn Read| {
        let mut bytes = Vec::new();
        reader
            .take(u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX))
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    };
    let result = if path == "-" {
        read(&mut io::stdin().lock())
    } else {
        File::open(Path::new(path)).and_then(|mut file| read(&mut file))
    };
    result.map_err(|error| {
        (
            2,
            format!("cannot read {} ({})", quote(path), super::io_words(&error)),
        )
    })
}

/// Inspect each record of a JSON Lines file. Returns whether any text was not inspected or
/// stopped at a cap.
fn run_samples(
    plan: &Plan,
    path: &OsString,
    by: Option<&str>,
    options: &Args,
    summary: &mut Summary,
    mut results: Option<&mut BufWriter<File>>,
) -> CliResult<bool> {
    let file = File::open(Path::new(path)).map_err(|error| {
        (
            2,
            format!("cannot read {} ({})", quote(path), super::io_words(&error)),
        )
    })?;
    let mut reader = BufReader::new(file);
    // A JSON escape spells a scalar in at most 12 bytes.
    let bounds = options.bounds;
    let max_line = to_usize(options.caps.input_bytes())
        .saturating_mul(12)
        .saturating_add(65_536);
    let limits = ParseLimits::new(max_line, 8, 256, 4096);
    let mut seen = BTreeSet::new();
    let mut id_bytes = 0usize;
    let mut line = Vec::new();
    let mut number = 0usize;
    let mut incomplete = false;
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;
    loop {
        line.clear();
        let read = (&mut reader)
            .take(u64::try_from(max_line.saturating_add(2)).unwrap_or(u64::MAX))
            .read_until(b'\n', &mut line)
            .map_err(|error| {
                (
                    2,
                    format!("cannot read samples ({})", super::io_words(&error)),
                )
            })?;
        if read == 0 {
            break;
        }
        hasher.update(&line);
        bytes += u64::try_from(read).unwrap_or(u64::MAX);
        number += 1;
        let at = |message: &str| usage(format!("samples line {number}: {message}"));
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > max_line {
            return Err(at(&format!(
                "record too long for --input-bytes {}",
                options.caps.input_bytes()
            )));
        }
        let record = JcsValue::parse_with_limits(&line, limits)
            .map_err(|error| at(&format!("invalid JSON record ({error})")))?;
        let record = record
            .as_object()
            .ok_or_else(|| at("a record must be a JSON object"))?;
        let string = |key: &str| {
            record
                .get(key)
                .and_then(JcsValue::as_str)
                .ok_or_else(|| at(&format!("a record needs a string {}", quote(key.as_ref()))))
        };
        let id = string("id")?;
        let text = string("text")?;
        let stratum = match by {
            Some(field) => string(field)?,
            None => "all",
        };
        if seen.contains(id) {
            return Err(at(&format!("duplicate sample id {}", quote(id.as_ref()))));
        }
        if seen.len() >= bounds.ids {
            return Err(at(&format!(
                "more sample IDs than --max-ids {}",
                bounds.ids
            )));
        }
        id_bytes = id_bytes
            .checked_add(id.len())
            .filter(|&total| total <= bounds.id_bytes)
            .ok_or_else(|| {
                at(&format!(
                    "sample IDs longer in total than --max-id-bytes {}",
                    bounds.id_bytes
                ))
            })?;
        if !summary.strata.contains_key(stratum) && summary.strata.len() >= bounds.strata {
            return Err(at(&format!(
                "more strata than --max-strata {}",
                bounds.strata
            )));
        }
        seen.insert(id.to_owned());
        let outcome = plan.inspect(text, options.caps);
        incomplete |= outcome.is_err();
        if let Some(results) = results.as_deref_mut() {
            write_result(results, plan, None, Some(id), Some(stratum), &outcome)
                .map_err(output_error)?;
        }
        summary.observe(plan, id, stratum, &outcome);
    }
    summary.inputs.push(SampleStream {
        sha256: hex_digest(&hasher.finalize()),
        bytes,
        records: u64::try_from(number).unwrap_or(u64::MAX),
    });
    Ok(incomplete)
}

/// One text's result; `path` names the file `facts FILE` read, every outcome included.
fn write_result(
    out: &mut impl Write,
    plan: &Plan,
    path: Option<&str>,
    id: Option<&str>,
    stratum: Option<&str>,
    outcome: &Result<InspectionOutcome, OperationError>,
) -> io::Result<()> {
    write!(out, "{{\"format\":")?;
    json_string(out, RESULT_FORMAT)?;
    write!(out, ",\"feature_digest\":")?;
    json_string(out, plan.feature_digest())?;
    if let Some(path) = path {
        write!(out, ",\"path\":")?;
        json_string(out, path)?;
    }
    if let Some(id) = id {
        write!(out, ",\"id\":")?;
        json_string(out, id)?;
    }
    if let Some(stratum) = stratum {
        write!(out, ",\"stratum\":")?;
        json_string(out, stratum)?;
    }
    match outcome {
        Ok(InspectionOutcome::Complete(inspection)) => {
            write!(
                out,
                ",\"outcome\":\"complete\",\"length\":{{\"utf8_bytes\":{},\"scalars\":{},\"utf16_units\":{}}},\"counts\":{{",
                inspection.counts().bytes,
                inspection.counts().scalars,
                inspection.counts().utf16_units
            )?;
            let mut first = true;
            for (feature, count) in plan.features().iter().zip(counts(inspection)) {
                if count == 0 {
                    continue;
                }
                if !first {
                    write!(out, ",")?;
                }
                first = false;
                json_string(out, feature.id())?;
                write!(out, ":{count}")?;
            }
            write!(out, "}},\"spans\":[")?;
            for (i, occurrence) in inspection.occurrences().items().iter().enumerate() {
                if i > 0 {
                    write!(out, ",")?;
                }
                write!(out, "[")?;
                json_string(out, &occurrence.feature().to_string())?;
                let location = occurrence.location();
                write!(out, ",{},{}]", location.start, location.end)?;
            }
            write!(
                out,
                "],\"span_unit\":\"utf8-bytes\",\"counts_complete\":true,\"detail_complete\":{}}}",
                !inspection.occurrences().is_truncated()
            )?;
        }
        Ok(InspectionOutcome::InvalidEncoding(failure, _)) => {
            write!(out, ",\"outcome\":\"invalid-encoding\",\"reason\":")?;
            json_string(out, &failure.to_string())?;
            write!(out, ",\"counts_complete\":false}}")?;
        }
        Err(error) => {
            write!(out, ",\"outcome\":\"{}\"", stop_outcome(*error))?;
            to_io(out, |out| json_error(out, *error))?;
            write!(out, ",\"counts_complete\":false}}")?;
        }
    }
    writeln!(out)
}

/// A witness: one retained span, ordered by a hash of sample, feature and span.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Witness {
    key: String,
    sample: String,
    start: u64,
    end: u64,
}

impl Witness {
    fn new(sample: &str, feature: &str, start: u64, end: u64) -> Self {
        let mut hashed = Vec::new();
        for part in [sample, feature, &start.to_string(), &end.to_string()] {
            hashed.extend_from_slice(part.as_bytes());
            hashed.push(0);
        }
        let mut key = hex_digest(&sha256(&hashed));
        key.truncate(16);
        Self {
            key,
            sample: sample.to_owned(),
            start,
            end,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FeatureStat {
    occurrences: u64,
    samples: u64,
    max: u64,
    max_sample: String,
    witnesses: Vec<Witness>,
}

impl FeatureStat {
    fn add_witnesses(&mut self, witnesses: impl IntoIterator<Item = Witness>, keep: usize) {
        self.witnesses.extend(witnesses);
        self.witnesses.sort();
        self.witnesses.dedup();
        self.witnesses.truncate(keep);
    }

    fn take_max(&mut self, max: u64, sample: &str) {
        if max > self.max
            || (max == self.max && (self.max_sample.is_empty() || *sample < *self.max_sample))
        {
            self.max = max;
            self.max_sample = sample.to_owned();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LengthStat {
    total: u64,
    min: Option<u64>,
    max: u64,
}

impl LengthStat {
    fn add(&mut self, value: u64) {
        self.total = self.total.saturating_add(value);
        self.min = Some(self.min.map_or(value, |min| min.min(value)));
        self.max = self.max.max(value);
    }

    fn merge(&mut self, other: Self) {
        self.total = self.total.saturating_add(other.total);
        self.min = match (self.min, other.min) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.max = self.max.max(other.max);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Stratum {
    attempted: u64,
    completed: u64,
    incomplete: BTreeMap<String, u64>,
    lengths: [LengthStat; 3],
    histogram: [u64; HISTOGRAM_BOUNDS.len() + 1],
    /// Keyed by feature index, so features keep the vocabulary order.
    features: BTreeMap<usize, FeatureStat>,
}

/// The exact bytes of one samples file, so a summary names what it measured.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SampleStream {
    sha256: String,
    bytes: u64,
    records: u64,
}

/// Integer sufficient statistics per stratum, mergeable across disjoint sample sets.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Summary {
    digest: String,
    by: Option<String>,
    spans: usize,
    witnesses: usize,
    inputs: Vec<SampleStream>,
    strata: BTreeMap<String, Stratum>,
}

const LENGTH_UNITS: [&str; 3] = ["utf8_bytes", "scalars", "utf16_units"];

impl Summary {
    fn new(plan: &Plan, by: Option<String>, witnesses: usize) -> Self {
        Self {
            digest: plan.feature_digest().to_owned(),
            by,
            spans: plan.spans_per_feature(),
            witnesses,
            inputs: Vec::new(),
            strata: BTreeMap::new(),
        }
    }

    fn observe(
        &mut self,
        plan: &Plan,
        id: &str,
        stratum: &str,
        outcome: &Result<InspectionOutcome, OperationError>,
    ) {
        let keep = self.witnesses;
        let entry = self.strata.entry(stratum.to_owned()).or_default();
        entry.attempted += 1;
        let inspection: &Inspection = match outcome {
            Ok(InspectionOutcome::Complete(inspection)) => inspection,
            Err(error) => {
                *entry
                    .incomplete
                    .entry(error_id(*error).to_owned())
                    .or_default() += 1;
                return;
            }
            Ok(InspectionOutcome::InvalidEncoding(..)) => {
                *entry
                    .incomplete
                    .entry("invalid_encoding".to_owned())
                    .or_default() += 1;
                return;
            }
        };
        entry.completed += 1;
        let length = inspection.counts();
        let lengths = [length.bytes, length.scalars, length.utf16_units].map(to_u64);
        for (stat, value) in entry.lengths.iter_mut().zip(lengths) {
            stat.add(value);
        }
        let bucket = HISTOGRAM_BOUNDS
            .iter()
            .position(|&bound| to_u64(length.scalars) < bound)
            .unwrap_or(HISTOGRAM_BOUNDS.len());
        if let Some(slot) = entry.histogram.get_mut(bucket) {
            *slot += 1;
        }
        for (index, (feature, count)) in plan.features().iter().zip(counts(inspection)).enumerate()
        {
            if count == 0 {
                continue;
            }
            let stat = entry.features.entry(index).or_default();
            stat.occurrences = stat.occurrences.saturating_add(count);
            stat.samples += 1;
            stat.take_max(count, id);
            let witnesses = inspection
                .occurrences()
                .items()
                .iter()
                .filter(|occurrence| occurrence.feature() == feature.kind())
                .map(|occurrence| {
                    let location = occurrence.location();
                    Witness::new(id, feature.id(), location.start as u64, location.end as u64)
                });
            stat.add_witnesses(witnesses, keep);
        }
    }

    fn merge(&mut self, other: Self) -> Result<(), String> {
        if (&self.digest, &self.by, self.spans, self.witnesses)
            != (&other.digest, &other.by, other.spans, other.witnesses)
        {
            return Err("summaries differ in vocabulary, --by, --spans or --witnesses".into());
        }
        for input in other.inputs {
            if self.inputs.iter().any(|ours| ours.sha256 == input.sha256) {
                return Err(format!(
                    "samples {} were already counted; merge summaries of disjoint samples",
                    input.sha256
                ));
            }
            self.inputs.push(input);
        }
        self.inputs.sort();
        let keep = self.witnesses;
        for (name, theirs) in other.strata {
            let ours = self.strata.entry(name).or_default();
            ours.attempted += theirs.attempted;
            ours.completed += theirs.completed;
            for (reason, n) in theirs.incomplete {
                *ours.incomplete.entry(reason).or_default() += n;
            }
            for (stat, other) in ours.lengths.iter_mut().zip(theirs.lengths) {
                stat.merge(other);
            }
            for (slot, n) in ours.histogram.iter_mut().zip(theirs.histogram) {
                *slot += n;
            }
            for (index, theirs) in theirs.features {
                let stat = ours.features.entry(index).or_default();
                stat.occurrences = stat.occurrences.saturating_add(theirs.occurrences);
                stat.samples += theirs.samples;
                stat.take_max(theirs.max, &theirs.max_sample);
                stat.add_witnesses(theirs.witnesses, keep);
            }
        }
        Ok(())
    }

    fn write(&self, out: &mut impl Write, plan: &Plan) -> io::Result<()> {
        write!(out, "{{\"format\":")?;
        json_string(out, SUMMARY_FORMAT)?;
        write!(out, ",\n\"edition\":")?;
        json_string(out, plan.edition().id())?;
        write!(out, ",\n\"feature_digest\":")?;
        json_string(out, &self.digest)?;
        write!(out, ",\n\"by\":")?;
        match &self.by {
            Some(by) => json_string(out, by)?,
            None => write!(out, "null")?,
        }
        write!(out, ",\n\"inputs\":[")?;
        for (i, input) in self.inputs.iter().enumerate() {
            write!(
                out,
                "{}{{\"sha256\":\"{}\",\"bytes\":\"{}\",\"records\":\"{}\"}}",
                if i > 0 { "," } else { "" },
                input.sha256,
                input.bytes,
                input.records
            )?;
        }
        write!(
            out,
            "],\n\"spans_per_feature\":{},\n\"witnesses_per_feature\":{},\n\"scalars_histogram_bounds\":[",
            self.spans, self.witnesses
        )?;
        for (i, bound) in HISTOGRAM_BOUNDS.iter().enumerate() {
            write!(out, "{}{bound}", if i > 0 { "," } else { "" })?;
        }
        write!(out, "],\n\"strata\":[")?;
        for (s, (name, stratum)) in self.strata.iter().enumerate() {
            write!(out, "{}\n{{\"stratum\":", if s > 0 { "," } else { "" })?;
            json_string(out, name)?;
            write!(
                out,
                ",\"attempted\":\"{}\",\"completed\":\"{}\",\"incomplete\":{{",
                stratum.attempted, stratum.completed
            )?;
            for (i, (reason, n)) in stratum.incomplete.iter().enumerate() {
                if i > 0 {
                    write!(out, ",")?;
                }
                json_string(out, reason)?;
                write!(out, ":\"{n}\"")?;
            }
            write!(out, "}},\"length\":{{")?;
            for (i, (unit, stat)) in LENGTH_UNITS.iter().zip(&stratum.lengths).enumerate() {
                write!(
                    out,
                    "{}\"{unit}\":{{\"total\":\"{}\",\"min\":",
                    if i > 0 { "," } else { "" },
                    stat.total
                )?;
                match stat.min {
                    Some(min) => write!(out, "\"{min}\"")?,
                    None => write!(out, "null")?,
                }
                write!(out, ",\"max\":\"{}\"}}", stat.max)?;
            }
            write!(out, "}},\"scalars_histogram\":[")?;
            for (i, n) in stratum.histogram.iter().enumerate() {
                write!(out, "{}\"{n}\"", if i > 0 { "," } else { "" })?;
            }
            write!(out, "],\"features\":[")?;
            for (f, (&index, stat)) in stratum.features.iter().enumerate() {
                let id = plan
                    .features()
                    .get(index)
                    .map_or("", |feature| feature.id());
                write!(out, "{}\n{{\"id\":", if f > 0 { "," } else { "" })?;
                json_string(out, id)?;
                write!(
                    out,
                    ",\"occurrences\":\"{}\",\"samples\":\"{}\",\"max\":\"{}\",\"max_sample\":",
                    stat.occurrences, stat.samples, stat.max
                )?;
                json_string(out, &stat.max_sample)?;
                if !stat.witnesses.is_empty() {
                    write!(out, ",\"witnesses\":[")?;
                    for (w, witness) in stat.witnesses.iter().enumerate() {
                        write!(out, "{}{{\"key\":", if w > 0 { "," } else { "" })?;
                        json_string(out, &witness.key)?;
                        write!(out, ",\"sample\":")?;
                        json_string(out, &witness.sample)?;
                        write!(out, ",\"span\":[{},{}]}}", witness.start, witness.end)?;
                    }
                    write!(out, "]")?;
                }
                write!(out, "}}")?;
            }
            write!(out, "]}}")?;
        }
        writeln!(out, "\n]}}")
    }

    fn parse(bytes: &[u8], plan: &Plan) -> Result<Self, String> {
        let limits = ParseLimits::new(bytes.len(), 8, usize::MAX, usize::MAX);
        let value = JcsValue::parse_with_limits(bytes, limits)
            .map_err(|error| format!("invalid summary JSON ({error})"))?;
        let object = value.as_object().ok_or("a summary is a JSON object")?;
        let field = |key: &str| {
            object
                .get(key)
                .ok_or(format!("missing {}", quote(key.as_ref())))
        };
        let string = |value: &JcsValue, what: &str| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or(format!("{what} must be a string"))
        };
        let counter = |value: Option<&JcsValue>, what: &str| -> Result<u64, String> {
            value
                .and_then(JcsValue::as_str)
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(format!("{what} must be a decimal string"))
        };
        let integer = |value: &JcsValue, what: &str| {
            value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or(format!("{what} must be an integer"))
        };
        if string(field("format")?, "format")? != SUMMARY_FORMAT {
            return Err(format!("not an {SUMMARY_FORMAT} summary"));
        }
        let edition = string(field("edition")?, "edition")?;
        if edition != plan.edition().id() {
            return Err(format!(
                "made under edition {edition}, not {}; select it with --edition",
                plan.edition().id()
            ));
        }
        let digest = string(field("feature_digest")?, "feature_digest")?;
        if digest != plan.feature_digest() {
            return Err("made with a different feature vocabulary".into());
        }
        let by = match field("by")? {
            JcsValue::Null => None,
            other => Some(string(other, "by")?),
        };
        let mut summary = Self {
            digest,
            by,
            spans: integer(field("spans_per_feature")?, "spans_per_feature")?,
            witnesses: integer(field("witnesses_per_feature")?, "witnesses_per_feature")?,
            inputs: Vec::new(),
            strata: BTreeMap::new(),
        };
        for input in field("inputs")?
            .as_array()
            .ok_or("inputs must be an array")?
        {
            let input = input.as_object().ok_or("an input is an object")?;
            summary.inputs.push(SampleStream {
                sha256: string(input.get("sha256").ok_or("input sha256")?, "sha256")?,
                bytes: counter(input.get("bytes"), "bytes")?,
                records: counter(input.get("records"), "records")?,
            });
        }
        let strata = field("strata")?
            .as_array()
            .ok_or("strata must be an array")?;
        for stratum in strata {
            let stratum = stratum.as_object().ok_or("a stratum is an object")?;
            let name = string(stratum.get("stratum").ok_or("stratum name")?, "stratum")?;
            let mut parsed = Stratum {
                attempted: counter(stratum.get("attempted"), "attempted")?,
                completed: counter(stratum.get("completed"), "completed")?,
                ..Stratum::default()
            };
            for (reason, n) in stratum
                .get("incomplete")
                .and_then(JcsValue::as_object)
                .ok_or("incomplete must be an object")?
                .iter()
            {
                parsed
                    .incomplete
                    .insert(reason.clone(), counter(Some(n), "incomplete")?);
            }
            let lengths = stratum
                .get("length")
                .and_then(JcsValue::as_object)
                .ok_or("length must be an object")?;
            for (stat, unit) in parsed.lengths.iter_mut().zip(LENGTH_UNITS) {
                let entry = lengths
                    .get(unit)
                    .and_then(JcsValue::as_object)
                    .ok_or(format!("length.{unit}"))?;
                stat.total = counter(entry.get("total"), "total")?;
                stat.max = counter(entry.get("max"), "max")?;
                stat.min = match entry.get("min") {
                    Some(JcsValue::Null) => None,
                    other => Some(counter(other, "min")?),
                };
            }
            let histogram = stratum
                .get("scalars_histogram")
                .and_then(JcsValue::as_array)
                .ok_or("scalars_histogram must be an array")?;
            if histogram.len() != parsed.histogram.len() {
                return Err("scalars_histogram has the wrong length".into());
            }
            for (slot, n) in parsed.histogram.iter_mut().zip(histogram) {
                *slot = counter(Some(n), "scalars_histogram")?;
            }
            for feature in stratum
                .get("features")
                .and_then(JcsValue::as_array)
                .ok_or("features must be an array")?
            {
                let feature = feature.as_object().ok_or("a feature is an object")?;
                let id = string(feature.get("id").ok_or("feature id")?, "id")?;
                let index = plan
                    .feature_index(&id)
                    .ok_or(format!("unknown feature {}", quote(id.as_ref())))?;
                let mut stat = FeatureStat {
                    occurrences: counter(feature.get("occurrences"), "occurrences")?,
                    samples: counter(feature.get("samples"), "samples")?,
                    max: counter(feature.get("max"), "max")?,
                    max_sample: string(
                        feature.get("max_sample").ok_or("max_sample")?,
                        "max_sample",
                    )?,
                    witnesses: Vec::new(),
                };
                if let Some(witnesses) = feature.get("witnesses") {
                    for witness in witnesses.as_array().ok_or("witnesses must be an array")? {
                        let witness = witness.as_object().ok_or("a witness is an object")?;
                        let span = witness
                            .get("span")
                            .and_then(JcsValue::as_array)
                            .ok_or("witness span")?;
                        let [start, end] = span else {
                            return Err("a witness span has two offsets".into());
                        };
                        let sample =
                            string(witness.get("sample").ok_or("witness sample")?, "sample")?;
                        let (start, end) = (
                            start.as_u64().ok_or("span offset")?,
                            end.as_u64().ok_or("span offset")?,
                        );
                        let rebuilt = Witness::new(&sample, &id, start, end);
                        if Some(rebuilt.key.as_str())
                            != witness.get("key").and_then(JcsValue::as_str)
                        {
                            return Err(format!(
                                "witness key of {} does not match",
                                quote(sample.as_ref())
                            ));
                        }
                        stat.witnesses.push(rebuilt);
                    }
                }
                parsed.features.insert(index, stat);
            }
            if summary.strata.insert(name.clone(), parsed).is_some() {
                return Err(format!("stratum {} appears twice", quote(name.as_ref())));
            }
        }
        Ok(summary)
    }
}

fn class_id(class: Class) -> String {
    format!("class/{class:?}")
}

fn write_population(out: &mut impl Write, population: &Population) -> io::Result<()> {
    write!(
        out,
        ",\"scalars\":{},\"ranges\":{},\"fingerprint\":\"{}\"",
        population.count(),
        population.ranges().len(),
        population.fingerprint()
    )
}

fn write_inventory(out: &mut impl Write, plan: &Plan) -> CliResult<()> {
    let inventory = scalar_inventory(plan).map_err(|error| (2, format!("inventory: {error}")))?;
    inventory_json(out, plan, &inventory).map_err(output_error)
}

fn inventory_json(
    out: &mut impl Write,
    plan: &Plan,
    inventory: &crate::inventory::ScalarInventory,
) -> io::Result<()> {
    let edition = plan.edition();
    {
        write!(out, "{{\"format\":")?;
        json_string(out, INVENTORY_FORMAT)?;
        write!(out, ",\n\"inspection_format\":")?;
        json_string(out, INSPECTION_FORMAT)?;
        write!(out, ",\n\"edition\":")?;
        json_string(out, edition.id())?;
        write!(out, ",\n\"edition_digest\":")?;
        json_string(out, edition.digest())?;
        write!(out, ",\n\"feature_digest\":")?;
        json_string(out, plan.feature_digest())?;
        write!(
            out,
            ",\n\"scalars\":{},\n\"features\":[",
            inventory.scalars()
        )?;
        let singletons: BTreeMap<usize, _> = inventory
            .singletons()
            .iter()
            .map(|singleton| (singleton.feature(), singleton))
            .collect();
        for (i, (feature, population)) in
            plan.features().iter().zip(inventory.features()).enumerate()
        {
            write!(out, "{}\n{{\"id\":", if i > 0 { "," } else { "" })?;
            json_string(out, feature.id())?;
            if let Some(singleton) = singletons.get(&i) {
                write!(out, ",\"population\":\"singleton\"")?;
                write_population(out, population)?;
                write!(out, ",\"by_category\":{{")?;
                for (c, (category, n)) in singleton.by_category().iter().enumerate() {
                    write!(
                        out,
                        "{}\"{}\":{n}",
                        if c > 0 { "," } else { "" },
                        category.code()
                    )?;
                }
                write!(out, "}},\"by_class\":{{")?;
                for (c, (class, n)) in singleton.by_class().iter().enumerate() {
                    write!(out, "{}", if c > 0 { "," } else { "" })?;
                    json_string(out, &class_id(*class))?;
                    write!(out, ":{n}")?;
                }
                write!(out, "}}")?;
            } else {
                write_population(out, population)?;
            }
            write!(out, "}}")?;
        }
        write!(out, "\n],\n\"classes\":[")?;
        for (i, (class, population)) in inventory.classes().iter().enumerate() {
            write!(out, "{}\n{{\"id\":", if i > 0 { "," } else { "" })?;
            json_string(out, &class_id(*class))?;
            write!(out, ",\"name\":")?;
            json_string(out, class.name())?;
            write_population(out, population)?;
            write!(out, "}}")?;
        }
        writeln!(out, "\n]}}")
    }
}
