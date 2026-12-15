use std::borrow::Cow;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{self, Write};

use bounded_unicode::anatomy::{
    DecodeFailure, DecodePrefixOutcome, GeneralCategory, RawScript, observe_verified_prefix,
};
use bounded_unicode::{Edition, ScalarName, WorkBudget, WorkExhausted};
use text_policy::{Exhaustion, escape};

use super::render::{
    Decision, DetailWork, Output, comma, json_escaped, json_source, json_string, plural,
    show_complete_source,
};
use super::{Args, ByteSpan, InputEncoding, Status};

const GRAPHEME_EXCERPT_CAP: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DecodeStatus {
    Complete,
    Failed,
    Incomplete(Exhaustion),
}

impl DecodeStatus {
    const fn id(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Failed => "failed",
            Self::Incomplete(_) => "incomplete",
        }
    }

    const fn cli_status(self) -> Status {
        match self {
            Self::Complete => Status::Clear,
            Self::Failed => Status::Invalid,
            Self::Incomplete(ex) => Status::Incomplete(ex),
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
    fn from_edition(edition: Option<Edition>, scalar: char) -> Self {
        let Some(ed) = edition else {
            return Self::Unavailable;
        };
        match ed.classify_scalar_name(scalar) {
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
    ccc: Option<u8>,
    raw_script: Option<RawScript>,
    script_extensions: Option<&'static [RawScript]>,
    name: ScalarNameInfo,
    grapheme_index: Option<usize>,
    grapheme_boundary_before: Option<bool>,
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
    edition: Option<Edition>,
    has_anatomy: bool,
    has_scalar_names: bool,
    valid_prefix_end: usize,
    total_scalars: usize,
    total_utf16_units: usize,
    total_graphemes: Option<usize>,
    failure: Option<DecodeFailure>,
    scalars: Vec<AnatomyScalar>,
    omitted_scalars: usize,
    graphemes: Vec<AnatomyGrapheme>,
    omitted_graphemes: usize,
}

enum AnatomyBreak {
    Exhausted(Exhaustion),
}

impl From<WorkExhausted> for AnatomyBreak {
    fn from(_: WorkExhausted) -> Self {
        Self::Exhausted(Exhaustion::Work)
    }
}

fn overlaps_byte_range(span: ByteSpan, range: &ByteSpan) -> bool {
    range.start < range.end && span.start < range.end && span.end > range.start
}

fn try_push_escaped_scalar(
    out: &mut String,
    truncated: &mut bool,
    scalar: char,
    retain_text: bool,
) -> Result<(), AnatomyBreak> {
    if !retain_text || *truncated {
        return Ok(());
    }
    let mut utf8 = [0u8; 4];
    let encoded = scalar.encode_utf8(&mut utf8);
    let piece = format!("{}", escape(encoded.as_bytes()));
    if out.len().saturating_add(piece.len()) > GRAPHEME_EXCERPT_CAP {
        *truncated = true;
        out.try_reserve(3)
            .map_err(|_| AnatomyBreak::Exhausted(Exhaustion::AllocationFailed))?;
        out.push_str("...");
        return Ok(());
    }
    out.try_reserve(piece.len())
        .map_err(|_| AnatomyBreak::Exhausted(Exhaustion::AllocationFailed))?;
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
) -> Result<AnatomyGrapheme, AnatomyBreak> {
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
) -> Result<(), AnatomyBreak> {
    if !cluster.overlaps_range {
        return Ok(());
    }
    if graphemes.len() < cap {
        graphemes
            .try_reserve(1)
            .map_err(|_| AnatomyBreak::Exhausted(Exhaustion::AllocationFailed))?;
        graphemes.push(cluster);
    } else {
        *omitted += 1;
    }
    Ok(())
}

pub(super) fn run_anatomy(
    out: &mut Output,
    args: &Args,
    file: &OsStr,
    range: Option<ByteSpan>,
    encoding: InputEncoding,
) -> Result<u8, (u8, String)> {
    let input_cap = usize::try_from(args.budget.input_bytes()).unwrap_or(usize::MAX);
    let input = super::read(file, input_cap)?;
    let edition = Edition::latest();
    let has_anatomy = edition.is_some_and(|ed| ed.has_anatomy());
    let has_scalar_names = edition.is_some_and(|ed| ed.has_scalar_names());

    if input.len() > input_cap {
        let report = AnatomyReport {
            decode_status: DecodeStatus::Incomplete(Exhaustion::InputBytes),
            encoding,
            range,
            edition,
            has_anatomy,
            has_scalar_names,
            valid_prefix_end: 0,
            total_scalars: 0,
            total_utf16_units: 0,
            total_graphemes: None,
            failure: None,
            scalars: Vec::new(),
            omitted_scalars: 0,
            graphemes: Vec::new(),
            omitted_graphemes: 0,
        };
        render_anatomy(out, args, file, &input, &report, 0)?;
        return Ok(report.decode_status.cli_status().exit());
    }

    if let Some(ref span) = range
        && span.end > input.len()
    {
        return Err((
            2,
            format!(
                "range {}..{} exceeds input length {}",
                span.start,
                span.end,
                input.len()
            ),
        ));
    }

    let mut meter = WorkBudget::new(args.budget.work());
    let mut boundaries = edition.map(|ed| ed.grapheme_boundaries());
    let mut valid_prefix_end = 0usize;
    let mut total_scalars = 0usize;
    let mut total_utf16_units = 0usize;
    let mut total_graphemes = 0usize;
    let mut scalars = Vec::new();
    let mut omitted_scalars = 0usize;
    let mut graphemes = Vec::new();
    let mut omitted_graphemes = 0usize;
    let mut current_grapheme: Option<AnatomyGrapheme> = None;

    let outcome = observe_verified_prefix(encoding.to_raw_source(&input), &mut meter, |item, _| {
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

        let (grapheme_index, grapheme_boundary_before) = if let Some(b) = boundaries.as_mut() {
            let starts = b.starts_cluster(scalar);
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
                (Some(g_idx), Some(true))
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
                (Some(active.index), Some(false))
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
                (Some(g_idx), Some(true))
            }
        } else {
            (None, None)
        };

        if in_range {
            if scalars.len() < args.findings_cap {
                scalars
                    .try_reserve(1)
                    .map_err(|_| AnatomyBreak::Exhausted(Exhaustion::AllocationFailed))?;
                scalars.push(AnatomyScalar {
                    index: scalar_idx,
                    scalar,
                    start: item.start,
                    end: item.end,
                    utf16_start,
                    utf16_end,
                    general_category: edition.and_then(|ed| ed.general_category(scalar)),
                    ccc: edition.map(|ed| ed.combining_class(scalar)),
                    raw_script: edition.and_then(|ed| ed.raw_script(scalar)),
                    script_extensions: edition.and_then(|ed| ed.script_extensions(scalar)),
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

    let (decode_status, failure, detail_allowance) = match outcome {
        Ok(DecodePrefixOutcome::Complete { consumed }) => {
            valid_prefix_end = consumed;
            if let Some(last) = current_grapheme.take()
                && let Err(AnatomyBreak::Exhausted(ex)) = push_grapheme_if_in_range(
                    &mut graphemes,
                    &mut omitted_graphemes,
                    args.findings_cap,
                    last,
                )
            {
                (DecodeStatus::Incomplete(ex), None, 0)
            } else {
                let rem = match args.budget.optional_work() {
                    Some(opt) => usize::try_from(opt).unwrap_or(usize::MAX),
                    None => usize::try_from(meter.remaining()).unwrap_or(usize::MAX),
                };
                (DecodeStatus::Complete, None, rem)
            }
        }
        Ok(DecodePrefixOutcome::Invalid {
            valid_prefix_end: prefix_end,
            failure,
        }) => {
            valid_prefix_end = prefix_end;
            if let Some(last) = current_grapheme.take()
                && let Err(AnatomyBreak::Exhausted(ex)) = push_grapheme_if_in_range(
                    &mut graphemes,
                    &mut omitted_graphemes,
                    args.findings_cap,
                    last,
                )
            {
                (DecodeStatus::Incomplete(ex), None, 0)
            } else {
                let rem = match args.budget.optional_work() {
                    Some(opt) => usize::try_from(opt).unwrap_or(usize::MAX),
                    None => usize::try_from(meter.remaining()).unwrap_or(usize::MAX),
                };
                (DecodeStatus::Failed, Some(failure), rem)
            }
        }
        Err(AnatomyBreak::Exhausted(ex)) => (DecodeStatus::Incomplete(ex), None, 0),
    };

    let report = AnatomyReport {
        decode_status,
        encoding,
        range,
        edition,
        has_anatomy,
        has_scalar_names,
        valid_prefix_end,
        total_scalars,
        total_utf16_units,
        total_graphemes: edition.map(|_| total_graphemes),
        failure,
        scalars,
        omitted_scalars,
        graphemes,
        omitted_graphemes,
    };
    render_anatomy(out, args, file, &input, &report, detail_allowance)?;
    Ok(report.decode_status.cli_status().exit())
}

pub(super) fn write_hex(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 {
            out.write_all(b" ")?;
        }
        write!(out, "{b:02X}")?;
    }
    Ok(())
}

pub(super) fn format_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len().saturating_mul(3));
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 {
            hex.push(' ');
        }
        let _ = write!(hex, "{b:02X}");
    }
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
    file: &OsStr,
    input: &[u8],
    report: &AnatomyReport,
    detail_allowance: usize,
) -> Result<(), (u8, String)> {
    let status = report.decode_status.cli_status();
    let decision = report
        .failure
        .as_ref()
        .map(|failure| Decision::AnatomyFailure { failure });
    let findings_incomplete = matches!(report.decode_status, DecodeStatus::Incomplete(_))
        || report.omitted_scalars > 0
        || report.omitted_graphemes > 0;

    let mut detail = DetailWork::new(detail_allowance);
    let complete_detail = show_complete_source(args, status);
    let source = if args.detail {
        detail.source(complete_detail.then_some(input))
    } else {
        None
    };

    out.render_doc(
        args,
        "anatomy",
        status,
        decision,
        findings_incomplete,
        |fields| {
            fields.full(|out| {
                if args.json {
                    write!(
                        out,
                        ",\"decode_status\":\"{}\",\"encoding\":\"{}\",\"path\":",
                        report.decode_status.id(),
                        report.encoding.id(),
                    )?;
                    json_escaped(out, file.as_encoded_bytes())?;
                    write!(out, ",\"range\":")?;
                    if let Some(ref span) = report.range {
                        write!(out, "[{},{}]", span.start, span.end)?;
                    } else {
                        write!(out, "null")?;
                    }
                    write!(
                        out,
                        ",\"availability\":{{\"edition\":{},\"anatomy\":{},\"scalar_names\":{}}}",
                        report.edition.is_some(),
                        report.has_anatomy,
                        report.has_scalar_names
                    )?;
                    if let Some(ed) = report.edition {
                        write!(out, ",\"edition\":")?;
                        json_string(out, ed.id())?;
                        write!(out, ",\"edition_digest\":")?;
                        json_string(out, ed.digest())?;
                        write!(out, ",\"unicode\":\"{}\"", ed.unicode_version())?;
                    } else {
                        write!(
                            out,
                            ",\"edition\":null,\"edition_digest\":null,\"unicode\":\"unavailable\""
                        )?;
                    }
                    write!(
                        out,
                        ",\"valid_prefix_end\":{},\"counts\":{{\"bytes\":{},\"scalars\":{},\"utf16_units\":{},\"graphemes\":",
                        report.valid_prefix_end,
                        report.valid_prefix_end,
                        report.total_scalars,
                        report.total_utf16_units
                    )?;
                    if let Some(g) = report.total_graphemes {
                        write!(out, "{g}")?;
                    } else {
                        write!(out, "null")?;
                    }
                    write!(out, "}},\"failure\":")?;
                    if let Some(ref f) = report.failure {
                        write!(out, "{{\"start\":{},\"end\":{},\"reason\":", f.start, f.end)?;
                        json_string(out, f.reason.as_str())?;
                        write!(out, ",\"raw_hex\":")?;
                        let raw = input.get(f.start..f.end).unwrap_or(&[]);
                        json_string(out, &format_hex(raw))?;
                        write!(out, "}}")?;
                    } else {
                        write!(out, "null")?;
                    }
                    write!(
                        out,
                        ",\"omitted_scalars\":{},\"scalars\":[",
                        report.omitted_scalars
                    )?;
                    for (i, s) in report.scalars.iter().enumerate() {
                        comma(out, i)?;
                        let cp = u32::from(s.scalar);
                        let raw = input.get(s.start..s.end).unwrap_or(&[]);
                        write!(
                            out,
                            "{{\"index\":{},\"byte_span\":[{},{}],\"utf16_span\":[{},{}],\"scalar\":{},\"codepoint\":\"U+{cp:04X}\",\"escaped\":",
                            s.index, s.start, s.end, s.utf16_start, s.utf16_end, cp
                        )?;
                        json_string(out, &format_escaped_scalar(s.scalar))?;
                        write!(out, ",\"raw_hex\":")?;
                        json_string(out, &format_hex(raw))?;
                        write!(out, ",\"general_category\":")?;
                        match s.general_category {
                            Some(gc) => write!(out, "\"{}\"", gc.code())?,
                            None => write!(out, "\"unavailable\"")?,
                        }
                        write!(out, ",\"general_category_name\":")?;
                        match s.general_category {
                            Some(gc) => json_string(out, gc.full_name())?,
                            None => write!(out, "\"unavailable\"")?,
                        }
                        write!(out, ",\"ccc\":")?;
                        match s.ccc {
                            Some(ccc) => write!(out, "{ccc}")?,
                            None => write!(out, "null")?,
                        }
                        write!(out, ",\"raw_script\":")?;
                        match s.raw_script {
                            Some(sc) => json_string(out, sc.code())?,
                            None => write!(out, "\"unavailable\"")?,
                        }
                        write!(out, ",\"raw_script_name\":")?;
                        match s.raw_script {
                            Some(sc) => json_string(out, sc.name())?,
                            None => write!(out, "\"unavailable\"")?,
                        }
                        write!(out, ",\"script_extensions\":")?;
                        match s.script_extensions {
                            Some(scx) => {
                                write!(out, "[")?;
                                for (j, sc) in scx.iter().enumerate() {
                                    comma(out, j)?;
                                    json_string(out, sc.code())?;
                                }
                                write!(out, "]")?;
                            }
                            None => write!(out, "null")?,
                        }
                        write!(out, ",\"name\":")?;
                        json_string(out, s.name.display_str())?;
                        write!(out, ",\"name_kind\":\"{}\",\"grapheme_index\":", s.name.kind_id())?;
                        match s.grapheme_index {
                            Some(gi) => write!(out, "{gi}")?,
                            None => write!(out, "null")?,
                        }
                        write!(out, ",\"grapheme_boundary_before\":")?;
                        match s.grapheme_boundary_before {
                            Some(b) => write!(out, "{b}")?,
                            None => write!(out, "null")?,
                        }
                        write!(out, "}}")?;
                    }
                    write!(
                        out,
                        "],\"omitted_graphemes\":{},\"graphemes\":[",
                        report.omitted_graphemes
                    )?;
                    for (i, g) in report.graphemes.iter().enumerate() {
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
                        json_string(out, &g.escaped)?;
                        write!(out, "}}")?;
                    }
                    write!(out, "]")?;
                    if let Some(source) = source {
                        json_source(out, "source", source)?;
                    }
                    return Ok(());
                }

                // Human output headline suffix
                write!(
                    out,
                    " | {} byte{}, {} scalar{}, {} UTF-16 unit{}",
                    report.valid_prefix_end,
                    plural(report.valid_prefix_end),
                    report.total_scalars,
                    plural(report.total_scalars),
                    report.total_utf16_units,
                    plural(report.total_utf16_units),
                )?;
                if let Some(g) = report.total_graphemes {
                    write!(out, ", {g} grapheme cluster{}", plural(g))?;
                } else {
                    write!(out, ", graphemes unavailable")?;
                }
                write!(out, " | {}", report.encoding.id())?;
                if let Some(ed) = report.edition {
                    writeln!(out, " | Unicode {}", ed.unicode_version())?;
                } else {
                    writeln!(out, " | Unicode unavailable")?;
                }

                if let Some(ref span) = report.range {
                    writeln!(out, "  range    [{}..{})", span.start, span.end)?;
                }
                if report.edition.is_none() || !report.has_anatomy || !report.has_scalar_names {
                    let avail = |flag: bool| if flag { "available" } else { "unavailable" };
                    writeln!(
                        out,
                        "  availability  edition={} anatomy={} scalar-names={}",
                        avail(report.edition.is_some()),
                        avail(report.has_anatomy),
                        avail(report.has_scalar_names),
                    )?;
                }
                if let Some(ref f) = report.failure {
                    let raw = input.get(f.start..f.end).unwrap_or(&[]);
                    write!(out, "  failure  [{}..{}) {} | hex: ", f.start, f.end, f.reason)?;
                    write_hex(out, raw)?;
                    writeln!(out)?;
                }

                for s in &report.scalars {
                    let cp = u32::from(s.scalar);
                    let raw = input.get(s.start..s.end).unwrap_or(&[]);
                    let escaped = format_escaped_scalar(s.scalar);
                    write!(
                        out,
                        "  [{}..{}) u16[{}..{})  U+{cp:04X}  \"{escaped}\"  hex: ",
                        s.start, s.end, s.utf16_start, s.utf16_end
                    )?;
                    write_hex(out, raw)?;
                    match s.general_category {
                        Some(gc) if args.detail => {
                            write!(out, "  gc={} ({})", gc.code(), gc.full_name())?;
                        }
                        Some(gc) => write!(out, "  gc={}", gc.code())?,
                        None => write!(out, "  gc=unavailable")?,
                    }
                    match s.ccc {
                        Some(ccc) => write!(out, "  ccc={ccc}")?,
                        None => write!(out, "  ccc=unavailable")?,
                    }
                    match s.raw_script {
                        Some(sc) if args.detail => {
                            write!(out, "  sc={} ({})", sc.code(), sc.name())?;
                        }
                        Some(sc) => write!(out, "  sc={}", sc.code())?,
                        None => write!(out, "  sc=unavailable")?,
                    }
                    match s.script_extensions {
                        Some(scx) => {
                            write!(out, "  scx=[")?;
                            for (j, sc) in scx.iter().enumerate() {
                                if j > 0 {
                                    write!(out, ", ")?;
                                }
                                write!(out, "{}", sc.code())?;
                            }
                            write!(out, "]")?;
                        }
                        None => write!(out, "  scx=unavailable")?,
                    }
                    match (s.grapheme_index, s.grapheme_boundary_before) {
                        (Some(gi), Some(true)) => write!(out, "  G{gi}:start")?,
                        (Some(gi), Some(false)) => write!(out, "  G{gi}:cont")?,
                        _ => write!(out, "  G:unavailable")?,
                    }
                    writeln!(out, "  {}", s.name.display_str())?;
                }
                if report.omitted_scalars > 0 {
                    writeln!(
                        out,
                        "  {} scalar{} omitted by the findings budget",
                        report.omitted_scalars,
                        plural(report.omitted_scalars)
                    )?;
                }

                for g in &report.graphemes {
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
                if report.omitted_graphemes > 0 {
                    writeln!(
                        out,
                        "  {} grapheme cluster{} omitted by the findings budget",
                        report.omitted_graphemes,
                        plural(report.omitted_graphemes)
                    )?;
                }

                if let Some(source) = source {
                    writeln!(out, "  Source {}  {}", super::quote(file), escape(source))?;
                }
                Ok(())
            })?;
            detail.finish(fields, args.json)
        },
    )?;

    if !args.json && !out.bytes().is_empty() {
        let _ = detail_allowance;
    }
    Ok(())
}

pub(super) fn exhaustion_hyphen_id(ex: Exhaustion) -> &'static str {
    match ex {
        Exhaustion::InputBytes => "input-bytes",
        Exhaustion::OutputBytes => "output-bytes",
        Exhaustion::WorkingStorage => "working-storage",
        Exhaustion::Work => "work",
        Exhaustion::Cancelled => "cancelled",
        Exhaustion::AllocationFailed => "allocation-failed",
        Exhaustion::Internal => "internal",
        _ => "unknown",
    }
}
