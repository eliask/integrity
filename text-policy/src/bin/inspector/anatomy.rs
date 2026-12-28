use std::borrow::Cow;
use std::ffi::OsStr;
use std::fmt::{self, Write};

use bounded_unicode::anatomy::{
    DecodeFailure, DecodePrefixOutcome, GeneralCategory, RawScript, ScriptExtensions,
    observe_verified_prefix,
};
use bounded_unicode::{Edition, ScalarName};
use text_policy::{OperationError, escape};

use super::records;
use super::render::{Cut, Head, Output, comma, json_source, report, s};
use super::{Args, ByteSpan, CliError, Failure, InputEncoding, Status};

const GRAPHEME_EXCERPT_CAP: usize = 256;

/// What the property columns of a scalar line mean.
const LEGEND: &str = "  key      gc General_Category, ccc Canonical_Combining_Class, sc Script, \
                      scx Script_Extensions, G3:start the first scalar of grapheme cluster 3 \
                      (cont: a later one)\n";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DecodeStatus {
    Complete,
    Failed,
}

impl DecodeStatus {
    const fn id(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Failed => "failed",
        }
    }

    const fn cli_status(self) -> Status {
        match self {
            Self::Complete => Status::Pass,
            Self::Failed => Status::Invalid,
        }
    }
}

enum ScalarNameInfo {
    Formal(Cow<'static, str>),
    Control(Option<Cow<'static, str>>),
    PrivateUse,
    Noncharacter,
    Unassigned,
    Unavailable,
}

impl ScalarNameInfo {
    fn from_edition(edition: Edition, scalar: char) -> Self {
        match edition.classify_scalar_name(scalar) {
            ScalarName::Formal(name) => Self::Formal(name),
            ScalarName::Control(name) => Self::Control(name),
            ScalarName::PrivateUse => Self::PrivateUse,
            ScalarName::Noncharacter => Self::Noncharacter,
            ScalarName::Unassigned => Self::Unassigned,
            ScalarName::Unavailable => Self::Unavailable,
        }
    }

    fn kind_id(&self) -> &'static str {
        match self {
            Self::Formal(_) => "formal",
            Self::Control(_) => "control",
            Self::PrivateUse => "private_use",
            Self::Noncharacter => "noncharacter",
            Self::Unassigned => "unassigned",
            Self::Unavailable => "unavailable",
        }
    }

    fn display_str(&self) -> &str {
        match self {
            Self::Formal(name) => name.as_ref(),
            Self::Control(Some(name)) => name.as_ref(),
            Self::Control(None) => "CONTROL",
            Self::PrivateUse => "PRIVATE USE",
            Self::Noncharacter => "NONCHARACTER",
            Self::Unassigned => "UNASSIGNED",
            Self::Unavailable => "unavailable",
        }
    }
}

struct AnatomyScalar {
    index: usize,
    scalar: char,
    start: usize,
    end: usize,
    utf16_start: usize,
    utf16_end: usize,
    general_category: Option<GeneralCategory>,
    ccc: u8,
    raw_script: Option<RawScript>,
    script_extensions: Option<ScriptExtensions>,
    name: ScalarNameInfo,
    grapheme_index: usize,
    grapheme_boundary_before: bool,
}

struct AnatomyGrapheme {
    index: usize,
    byte_start: usize,
    byte_end: usize,
    utf16_start: usize,
    utf16_end: usize,
    scalar_start: usize,
    scalar_end: usize,
    escaped: String,
    escaped_truncated: bool,
    overlaps_range: bool,
}

pub(super) struct AnatomyReport {
    decode_status: DecodeStatus,
    encoding: InputEncoding,
    range: Option<ByteSpan>,
    edition: Edition,
    has_anatomy: bool,
    has_scalar_names: bool,
    valid_prefix_end: usize,
    total_scalars: usize,
    total_utf16_units: usize,
    total_graphemes: usize,
    failure: Option<DecodeFailure>,
    scalars: Vec<AnatomyScalar>,
    omitted_scalars: usize,
    graphemes: Vec<AnatomyGrapheme>,
    omitted_graphemes: usize,
}

/// An allocation for the retained scalars or clusters failed.
struct AllocationFailed;

fn overlaps_byte_range(span: ByteSpan, range: &ByteSpan) -> bool {
    range.start < range.end && span.start < range.end && span.end > range.start
}

fn try_push_escaped_scalar(
    out: &mut String,
    truncated: &mut bool,
    scalar: char,
    retain_text: bool,
) -> Result<(), AllocationFailed> {
    if !retain_text || *truncated {
        return Ok(());
    }
    let mut utf8 = [0u8; 4];
    let encoded = scalar.encode_utf8(&mut utf8);
    let piece = format!("{}", escape(encoded.as_bytes()));
    if out.len().saturating_add(piece.len()) > GRAPHEME_EXCERPT_CAP {
        *truncated = true;
        out.try_reserve(3).map_err(|_| AllocationFailed)?;
        out.push_str("...");
        return Ok(());
    }
    out.try_reserve(piece.len()).map_err(|_| AllocationFailed)?;
    out.push_str(&piece);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn start_grapheme(
    index: usize,
    byte_start: usize,
    byte_end: usize,
    utf16_start: usize,
    utf16_end: usize,
    scalar_idx: usize,
    scalar: char,
    overlaps_range: bool,
    retain_text: bool,
) -> Result<AnatomyGrapheme, AllocationFailed> {
    let mut escaped = String::new();
    let mut escaped_truncated = false;
    try_push_escaped_scalar(&mut escaped, &mut escaped_truncated, scalar, retain_text)?;
    Ok(AnatomyGrapheme {
        index,
        byte_start,
        byte_end,
        utf16_start,
        utf16_end,
        scalar_start: scalar_idx,
        scalar_end: scalar_idx + 1,
        escaped,
        escaped_truncated,
        overlaps_range,
    })
}

fn push_grapheme_if_in_range(
    graphemes: &mut Vec<AnatomyGrapheme>,
    omitted: &mut usize,
    cap: usize,
    cluster: AnatomyGrapheme,
) -> Result<(), AllocationFailed> {
    if !cluster.overlaps_range {
        return Ok(());
    }
    if graphemes.len() < cap {
        graphemes.try_reserve(1).map_err(|_| AllocationFailed)?;
        graphemes.push(cluster);
    } else {
        *omitted += 1;
    }
    Ok(())
}

pub(super) fn run_anatomy(
    out: &mut Output,
    args: &Args,
    edition: text_policy::Edition,
    file: &OsStr,
    range: Option<ByteSpan>,
    encoding: InputEncoding,
) -> Result<Status, Failure> {
    let tp_edition = edition;
    let input = super::read(file, super::input_cap(args.caps)).map_err(Failure::fatal)?;
    if let Err(error) = super::admit(input.len(), args.caps) {
        return super::stop(
            out,
            args,
            Head::plain("anatomy", Status::Pass)
                .with_edition(tp_edition)
                .with_display(&super::display_of(file, args)),
            &[("path", super::json_name(file))],
            super::with_size(error, super::file_size(file)),
            input.len(),
        );
    }
    let edition = edition.unicode();

    if let Some(ref span) = range
        && span.end > input.len()
    {
        return Err(Failure::Fatal(CliError::usage(format!(
            "range {}..{} exceeds input length {}",
            span.start,
            span.end,
            input.len()
        ))));
    }

    let mut boundaries = edition.grapheme_boundaries();
    let mut valid_prefix_end = 0usize;
    let mut total_scalars = 0usize;
    let mut total_utf16_units = 0usize;
    let mut total_graphemes = 0usize;
    let mut scalars = Vec::new();
    let mut omitted_scalars = 0usize;
    let mut graphemes = Vec::new();
    let mut omitted_graphemes = 0usize;
    let mut current_grapheme: Option<AnatomyGrapheme> = None;

    let outcome = observe_verified_prefix(encoding.to_raw_source(&input), |item| {
        let scalar = item.scalar;
        let utf16_len = scalar.len_utf16();
        let utf16_start = total_utf16_units;
        let utf16_end = utf16_start.saturating_add(utf16_len);
        total_utf16_units = utf16_end;
        let scalar_idx = total_scalars;
        total_scalars += 1;
        valid_prefix_end = item.end;

        let in_range = range
            .as_ref()
            .is_none_or(|r| overlaps_byte_range(item.start..item.end, r));

        let (grapheme_index, grapheme_boundary_before) = {
            let starts = boundaries.starts_cluster(scalar);
            let can_store = graphemes.len() < args.findings_cap;
            if starts {
                if let Some(prev) = current_grapheme.take() {
                    push_grapheme_if_in_range(
                        &mut graphemes,
                        &mut omitted_graphemes,
                        args.findings_cap,
                        prev,
                    )?;
                }
                let g_idx = total_graphemes;
                total_graphemes += 1;
                let retain_text = graphemes.len() < args.findings_cap;
                current_grapheme = Some(start_grapheme(
                    g_idx,
                    item.start,
                    item.end,
                    utf16_start,
                    utf16_end,
                    scalar_idx,
                    scalar,
                    in_range,
                    retain_text,
                )?);
                (g_idx, true)
            } else if let Some(active) = current_grapheme.as_mut() {
                active.byte_end = item.end;
                active.utf16_end = utf16_end;
                active.scalar_end = scalar_idx + 1;
                active.overlaps_range |= in_range;
                try_push_escaped_scalar(
                    &mut active.escaped,
                    &mut active.escaped_truncated,
                    scalar,
                    can_store,
                )?;
                (active.index, false)
            } else {
                let g_idx = total_graphemes;
                total_graphemes += 1;
                current_grapheme = Some(start_grapheme(
                    g_idx,
                    item.start,
                    item.end,
                    utf16_start,
                    utf16_end,
                    scalar_idx,
                    scalar,
                    in_range,
                    can_store,
                )?);
                (g_idx, true)
            }
        };

        if in_range {
            if scalars.len() < args.findings_cap {
                scalars.try_reserve(1).map_err(|_| AllocationFailed)?;
                scalars.push(AnatomyScalar {
                    index: scalar_idx,
                    scalar,
                    start: item.start,
                    end: item.end,
                    utf16_start,
                    utf16_end,
                    general_category: edition.general_category(scalar),
                    ccc: edition.combining_class(scalar),
                    raw_script: edition.raw_script(scalar),
                    script_extensions: edition.script_extensions(scalar),
                    name: ScalarNameInfo::from_edition(edition, scalar),
                    grapheme_index,
                    grapheme_boundary_before,
                });
            } else {
                omitted_scalars += 1;
            }
        }
        Ok(())
    });

    let (decode_status, failure) = match outcome.and_then(|outcome| {
        if let Some(last) = current_grapheme.take() {
            push_grapheme_if_in_range(
                &mut graphemes,
                &mut omitted_graphemes,
                args.findings_cap,
                last,
            )?;
        }
        Ok(outcome)
    }) {
        Ok(DecodePrefixOutcome::Complete { consumed }) => {
            valid_prefix_end = consumed;
            (DecodeStatus::Complete, None)
        }
        Ok(DecodePrefixOutcome::Invalid {
            valid_prefix_end: prefix_end,
            failure,
        }) => {
            valid_prefix_end = prefix_end;
            (DecodeStatus::Failed, Some(failure))
        }
        Err(AllocationFailed) => {
            let error = OperationError::AllocationFailed;
            return super::stop(
                out,
                args,
                Head::plain("anatomy", Status::Pass)
                    .with_edition(tp_edition)
                    .with_display(&super::display_of(file, args)),
                &[("path", super::json_name(file))],
                error,
                input.len(),
            );
        }
    };

    let report = AnatomyReport {
        decode_status,
        encoding,
        range,
        edition,
        has_anatomy: edition.has_anatomy(),
        has_scalar_names: edition.has_scalar_names(),
        valid_prefix_end,
        total_scalars,
        total_utf16_units,
        total_graphemes,
        failure,
        scalars,
        omitted_scalars,
        graphemes,
        omitted_graphemes,
    };
    Ok(render_anatomy(
        out, args, tp_edition, file, &input, &report,
    )?)
}

pub(super) fn write_hex(out: &mut impl Write, bytes: &[u8]) -> fmt::Result {
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 {
            out.write_char(' ')?;
        }
        write!(out, "{b:02X}")?;
    }
    Ok(())
}

pub(super) fn format_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len().saturating_mul(3));
    let _ = write_hex(&mut hex, bytes);
    hex
}

fn format_escaped_scalar(scalar: char) -> String {
    let mut utf8 = [0u8; 4];
    let encoded = scalar.encode_utf8(&mut utf8);
    format!("{}", escape(encoded.as_bytes()))
}

fn render_anatomy(
    out: &mut Output,
    args: &Args,
    tp_edition: text_policy::Edition,
    file: &OsStr,
    input: &[u8],
    anatomy: &AnatomyReport,
) -> Result<Status, (u8, String)> {
    let display = super::display_of(file, args);
    let head = Head::plain("anatomy", anatomy.decode_status.cli_status())
        .with_edition(tp_edition)
        .with_display(&display);
    report(
        out,
        args,
        head,
        &[("path", super::json_name(file))],
        |out, args, cut| {
            let scalars = cut.keep(anatomy.scalars.len(), usize::MAX, 0);
            let graphemes = cut.keep(anatomy.graphemes.len(), usize::MAX, 0);
            let omitted_scalars = anatomy.omitted_scalars + (anatomy.scalars.len() - scalars);
            let omitted_graphemes =
                anatomy.omitted_graphemes + (anatomy.graphemes.len() - graphemes);
            if args.format.json() {
                json_anatomy(
                    out,
                    cut,
                    input,
                    anatomy,
                    (scalars, omitted_scalars),
                    (graphemes, omitted_graphemes),
                )?;
                if args.full_source && cut.detail() {
                    json_source(out, "source", input)?;
                }
                return Ok(());
            }
            human_anatomy(
                out,
                args,
                input,
                anatomy,
                (scalars, omitted_scalars),
                (graphemes, omitted_graphemes),
            )?;
            if args.full_source && cut.detail() {
                writeln!(out, "  Source {}  {}", super::quote(file), escape(input))?;
            }
            Ok(())
        },
    )
}

/// The JSON fields of an anatomy report, with the first `scalars.0` scalars and `graphemes.0`
/// clusters and the number of each left out.
fn json_anatomy(
    out: &mut Output,
    cut: Cut,
    input: &[u8],
    report: &AnatomyReport,
    scalars: (usize, usize),
    graphemes: (usize, usize),
) -> fmt::Result {
    write!(
        out,
        ",\"decode_status\":\"{}\",\"encoding\":\"{}\",\"range\":",
        report.decode_status.id(),
        report.encoding.id(),
    )?;
    if let Some(ref span) = report.range {
        write!(out, "[{},{}]", span.start, span.end)?;
    } else {
        out.write_str("null")?;
    }
    if cut.detail() {
        write!(
            out,
            ",\"availability\":{{\"anatomy\":{},\"scalar_names\":{}}}",
            report.has_anatomy, report.has_scalar_names
        )?;
    }
    if cut.detail() {
        write!(
            out,
            ",\"edition_digest\":\"{}\",\"unicode\":\"{}\"",
            report.edition.digest(),
            report.edition.unicode_version()
        )?;
    }
    write!(
        out,
        ",\"valid_prefix_end\":{},\"counts\":{{\"bytes\":{},\"scalars\":{},\"utf16_units\":{},\"graphemes\":{}}},\"failure\":",
        report.valid_prefix_end,
        report.valid_prefix_end,
        report.total_scalars,
        report.total_utf16_units,
        report.total_graphemes
    )?;
    if let Some(ref f) = report.failure {
        write!(out, "{{\"start\":{},\"end\":{},\"reason\":", f.start, f.end)?;
        records::string(out, f.reason.as_str(), true)?;
        let raw = input.get(f.start..f.end).unwrap_or(&[]);
        write!(out, ",\"raw_hex\":\"{}\"}}", format_hex(raw))?;
    } else {
        out.write_str("null")?;
    }
    write!(out, ",\"omitted_scalars\":{},\"scalars\":[", scalars.1)?;
    for (i, s) in report.scalars.iter().take(scalars.0).enumerate() {
        comma(out, i)?;
        let cp = u32::from(s.scalar);
        let raw = input.get(s.start..s.end).unwrap_or(&[]);
        write!(
            out,
            "{{\"index\":{},\"byte_span\":[{},{}],\"utf16_span\":[{},{}],\"scalar\":{},\"codepoint\":\"U+{cp:04X}\",\"escaped\":",
            s.index, s.start, s.end, s.utf16_start, s.utf16_end, cp
        )?;
        records::string(out, &format_escaped_scalar(s.scalar), true)?;
        write!(
            out,
            ",\"raw_hex\":\"{}\",\"general_category\":",
            format_hex(raw)
        )?;
        match s.general_category {
            Some(gc) => write!(out, "\"{}\"", gc.code())?,
            None => out.write_str("\"unavailable\"")?,
        }
        out.write_str(",\"general_category_name\":")?;
        match s.general_category {
            Some(gc) => records::string(out, gc.full_name(), true)?,
            None => out.write_str("\"unavailable\"")?,
        }
        write!(out, ",\"ccc\":{},\"raw_script\":", s.ccc)?;
        match s.raw_script {
            Some(sc) => records::string(out, sc.code(), true)?,
            None => out.write_str("\"unavailable\"")?,
        }
        out.write_str(",\"raw_script_name\":")?;
        match s.raw_script {
            Some(sc) => records::string(out, sc.name(), true)?,
            None => out.write_str("\"unavailable\"")?,
        }
        out.write_str(",\"script_extensions\":")?;
        match s.script_extensions {
            Some(scx) => {
                out.write_char('[')?;
                for (j, sc) in scx.iter().enumerate() {
                    comma(out, j)?;
                    records::string(out, sc.code(), true)?;
                }
                out.write_char(']')?;
            }
            None => out.write_str("null")?,
        }
        out.write_str(",\"name\":")?;
        records::string(out, s.name.display_str(), true)?;
        write!(
            out,
            ",\"name_kind\":\"{}\",\"grapheme_index\":{},\"grapheme_boundary_before\":{}}}",
            s.name.kind_id(),
            s.grapheme_index,
            s.grapheme_boundary_before
        )?;
    }
    write!(
        out,
        "],\"omitted_graphemes\":{},\"graphemes\":[",
        graphemes.1
    )?;
    for (i, g) in report.graphemes.iter().take(graphemes.0).enumerate() {
        comma(out, i)?;
        write!(
            out,
            "{{\"index\":{},\"byte_span\":[{},{}],\"utf16_span\":[{},{}],\"scalar_span\":[{},{}],\"escaped\":",
            g.index,
            g.byte_start,
            g.byte_end,
            g.utf16_start,
            g.utf16_end,
            g.scalar_start,
            g.scalar_end
        )?;
        records::string(out, &g.escaped, true)?;
        out.write_char('}')?;
    }
    out.write_char(']')
}

/// The human anatomy report after its verdict, with the first `scalars.0` scalars and
/// `graphemes.0` clusters and the number of each left out.
fn human_anatomy(
    out: &mut Output,
    args: &Args,
    input: &[u8],
    report: &AnatomyReport,
    scalars: (usize, usize),
    graphemes: (usize, usize),
) -> fmt::Result {
    if let Some(ref f) = report.failure {
        write!(out, " ({} at bytes {}..{})", f.reason, f.start, f.end)?;
    }
    // A failed decode counts what it decoded before the failure, not the whole input.
    let counted = if report.failure.is_some() {
        format!("input {} bytes; decoded before the failure", input.len())
    } else {
        "input".to_owned()
    };
    write!(
        out,
        " | {counted} {} byte{}, {} scalar{}, {} UTF-16 unit{}, {} grapheme cluster{} | {}",
        report.valid_prefix_end,
        s(report.valid_prefix_end),
        report.total_scalars,
        s(report.total_scalars),
        report.total_utf16_units,
        s(report.total_utf16_units),
        report.total_graphemes,
        s(report.total_graphemes),
        report.encoding.id(),
    )?;
    if args.detail {
        write!(out, " | edition {}", report.edition.id())?;
    }
    out.write_char('\n')?;
    if let Some(conflict) = super::render::bom_conflict(input, args.encoding) {
        writeln!(out, "  {conflict}")?;
    }
    if let Some(ref span) = report.range {
        write!(out, "  range    [{}..{})", span.start, span.end)?;
        if let Some(edge) = super::range_inside_scalar(report.encoding, input, span) {
            write!(
                out,
                "  ({edge} inside a scalar; the scalars it overlaps are listed whole)"
            )?;
        }
        out.write_char('\n')?;
    }
    if scalars.0 > 0 {
        out.write_str(LEGEND)?;
    }
    if !report.has_anatomy || !report.has_scalar_names {
        let avail = |flag: bool| if flag { "available" } else { "unavailable" };
        writeln!(
            out,
            "  availability  anatomy={} scalar-names={}",
            avail(report.has_anatomy),
            avail(report.has_scalar_names),
        )?;
    }
    if let Some(ref f) = report.failure {
        let raw = input.get(f.start..f.end).unwrap_or(&[]);
        write!(
            out,
            "  failure  [{}..{}) {} | hex: ",
            f.start, f.end, f.reason
        )?;
        write_hex(out, raw)?;
        out.write_char('\n')?;
    }
    for scalar in report.scalars.iter().take(scalars.0) {
        let cp = u32::from(scalar.scalar);
        let raw = input.get(scalar.start..scalar.end).unwrap_or(&[]);
        let escaped = format_escaped_scalar(scalar.scalar);
        write!(
            out,
            "  [{}..{}) u16[{}..{})  U+{cp:04X}  \"{escaped}\"  hex: ",
            scalar.start, scalar.end, scalar.utf16_start, scalar.utf16_end
        )?;
        write_hex(out, raw)?;
        match scalar.general_category {
            Some(gc) if args.detail => write!(out, "  gc={} ({})", gc.code(), gc.full_name())?,
            Some(gc) => write!(out, "  gc={}", gc.code())?,
            None => out.write_str("  gc=unavailable")?,
        }
        write!(out, "  ccc={}", scalar.ccc)?;
        match scalar.raw_script {
            Some(sc) if args.detail => write!(out, "  sc={} ({})", sc.code(), sc.name())?,
            Some(sc) => write!(out, "  sc={}", sc.code())?,
            None => out.write_str("  sc=unavailable")?,
        }
        match scalar.script_extensions {
            Some(scx) => {
                out.write_str("  scx=[")?;
                for (j, sc) in scx.iter().enumerate() {
                    if j > 0 {
                        out.write_str(", ")?;
                    }
                    out.write_str(sc.code())?;
                }
                out.write_char(']')?;
            }
            None => out.write_str("  scx=unavailable")?,
        }
        let position = if scalar.grapheme_boundary_before {
            "start"
        } else {
            "cont"
        };
        write!(out, "  G{}:{position}", scalar.grapheme_index)?;
        writeln!(out, "  {}", scalar.name.display_str())?;
    }
    if scalars.1 > 0 {
        writeln!(
            out,
            "  {} further scalar{} not listed",
            scalars.1,
            s(scalars.1)
        )?;
    }
    // Each scalar line names its cluster, so the cluster list adds only the clusters of several
    // scalars, unless --detail asks for every one.
    for g in report
        .graphemes
        .iter()
        .take(graphemes.0)
        .filter(|g| args.detail || g.scalar_end - g.scalar_start > 1)
    {
        writeln!(
            out,
            "  grapheme #{}  [{}..{}) u16[{}..{})  scalars {}..{}  \"{}\"",
            g.index,
            g.byte_start,
            g.byte_end,
            g.utf16_start,
            g.utf16_end,
            g.scalar_start,
            g.scalar_end,
            g.escaped
        )?;
    }
    if graphemes.1 > 0 {
        writeln!(
            out,
            "  {} further grapheme cluster{} not listed",
            graphemes.1,
            s(graphemes.1)
        )?;
    }
    Ok(())
}
