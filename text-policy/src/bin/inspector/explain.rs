//! `explain`: one admission with the original bytes behind each violation and repair, each
//! repair's path from the original input to the output, and a `--range` that marks and filters
//! them.

use std::ffi::OsStr;
use std::fmt::{self, Write};

use text_policy::{Admission, Attribution, Location, Policy, RepairRecord, Span, escape};

use super::anatomy::{format_hex, write_hex};
use super::records;
use super::render::{
    Cut, Head, Output, ReasonText, further, human_counts, human_diagnostic, human_first_violation,
    human_refusal_counts, json_admission, json_escaped, json_source, policy_label, report, s,
    write_policy_human,
};
use super::{Args, ByteSpan, InputEncoding, Status};

/// Whether `span` overlaps `range`. An empty span is in the range when it sits inside it.
fn overlaps(span: &Span, range: &ByteSpan) -> bool {
    let (Ok(start), Ok(end)) = (usize::try_from(span.start()), usize::try_from(span.end())) else {
        return false;
    };
    if range.start == range.end {
        false
    } else if start == end {
        start >= range.start && start < range.end
    } else {
        start < range.end && end > range.start
    }
}

/// Whether a violation is in `range`; `None` for one that covers the whole text.
fn location_in_range(location: &Location, range: &ByteSpan) -> Option<bool> {
    match location {
        Location::Exact(span) | Location::Covering(span) => Some(overlaps(span, range)),
        Location::Disjoint(set) => Some(set.spans().iter().any(|span| overlaps(span, range))),
        _ => None,
    }
}

/// Whether a repair's original source is in `range`.
fn attribution_in_range(source: &Attribution, range: &ByteSpan) -> Option<bool> {
    match source {
        Attribution::Exact(span) | Attribution::Covering(span) => Some(overlaps(span, range)),
        Attribution::Disjoint(set) => Some(set.spans().iter().any(|span| overlaps(span, range))),
        Attribution::Inserted(anchor) => {
            let offset = usize::try_from(anchor.offset()).ok()?;
            Some(range.start < range.end && offset >= range.start && offset <= range.end)
        }
        _ => None,
    }
}

/// The original bytes of `spans` in hex, spans separated by ` | `.
fn spans_hex(spans: &[Span], input: &[u8]) -> Option<String> {
    let mut joined = String::new();
    for (i, span) in spans.iter().enumerate() {
        if i > 0 {
            joined.push_str(" | ");
        }
        joined.push_str(&format_hex(input.get(span.as_usize_range()?)?));
    }
    Some(joined)
}

fn location_hex(location: &Location, input: &[u8]) -> Option<String> {
    match location {
        Location::Exact(span) | Location::Covering(span) => spans_hex(&[*span], input),
        Location::Disjoint(set) => spans_hex(set.spans(), input),
        _ => None,
    }
}

fn attribution_hex(source: &Attribution, input: &[u8]) -> Option<String> {
    match source {
        Attribution::Exact(span) | Attribution::Covering(span) => spans_hex(&[*span], input),
        Attribution::Disjoint(set) => spans_hex(set.spans(), input),
        _ => None,
    }
}

fn write_spans(out: &mut impl Write, spans: &[Span]) -> fmt::Result {
    for (i, span) in spans.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        write!(out, "[{}..{})", span.start(), span.end())?;
    }
    Ok(())
}

fn write_location(out: &mut impl Write, location: &Location) -> fmt::Result {
    match location {
        Location::Exact(span) => write_spans(out, &[*span]),
        Location::Covering(span) => {
            out.write_str("covering ")?;
            write_spans(out, &[*span])
        }
        Location::Disjoint(set) => write_spans(out, set.spans()),
        _ => out.write_str("whole text"),
    }
}

fn write_attribution(out: &mut impl Write, source: &Attribution) -> fmt::Result {
    match source {
        Attribution::Exact(span) => write_spans(out, &[*span]),
        Attribution::Covering(span) => {
            out.write_str("covering ")?;
            write_spans(out, &[*span])
        }
        Attribution::Disjoint(set) => write_spans(out, set.spans()),
        Attribution::Inserted(anchor) => write!(out, "inserted@{}", anchor.offset()),
        _ => out.write_str("unavailable"),
    }
}

fn range_mark(out: &mut impl Write, in_range: Option<bool>) -> fmt::Result {
    match in_range {
        Some(true) => out.write_str(" [in range]"),
        Some(false) => out.write_str(" [outside range]"),
        None => Ok(()),
    }
}

fn write_hex_or_empty(out: &mut impl Write, hex: Option<String>) -> fmt::Result {
    match hex {
        Some(hex) if hex.is_empty() => out.write_str("(empty)"),
        Some(hex) => out.write_str(&hex),
        None => out.write_str("unavailable"),
    }
}

fn write_repair(
    out: &mut impl Write,
    record: RepairRecord<'_>,
    input: &[u8],
    accepted: &[u8],
    range: Option<&ByteSpan>,
) -> fmt::Result {
    let pass = record.pass_input_range();
    let source = record.attribution();
    write!(
        out,
        "  repair   {} ({}) | orig ",
        record.rule().as_str(),
        records::impact_id(record.impact())
    )?;
    write_attribution(out, &source)?;
    write!(out, " -> pass [{}..{})", pass.start, pass.end)?;
    match record.final_span() {
        Some(span) => write!(out, " -> output [{}..{})", span.start(), span.end())?,
        None => out.write_str(" -> output no-single-interval")?,
    }
    if let Some(range) = range {
        range_mark(out, attribution_in_range(&source, range))?;
    }
    out.write_str("\n           original hex: ")?;
    write_hex_or_empty(out, attribution_hex(&source, input))?;
    out.write_str(" -> ")?;
    let surviving = record
        .final_span()
        .and_then(|span| accepted.get(span.as_usize_range()?));
    if let Some(slice) = surviving {
        out.write_str("accepted hex: ")?;
        if slice.is_empty() {
            out.write_str("(empty)")?;
        } else {
            write_hex(out, slice)?;
        }
    } else {
        let replacement = record.replacement().as_bytes();
        out.write_str("replacement hex: ")?;
        if replacement.is_empty() {
            out.write_str("(empty)")?;
        } else {
            write_hex(out, replacement)?;
        }
    }
    writeln!(
        out,
        " | replacement: \"{}\"",
        escape(record.replacement().as_bytes())
    )
}

pub(super) fn run_explain(
    out: &mut Output,
    args: &Args,
    policy: &Policy,
    file: &OsStr,
    range: Option<ByteSpan>,
    encoding: InputEncoding,
) -> Result<u8, (u8, String)> {
    let head = Head::explain(policy_label(policy), Status::Pass);
    let input = super::read(file, super::input_cap(args.caps))?;
    if let Err(error) = super::admit(input.len(), args.caps) {
        return super::stop(out, args, head, &[("path", file)], error);
    }
    if let Some(span) = &range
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
    let options = args.caps.with_diagnostic(args.detail);
    let admission = match policy.admit(encoding.to_input(&input), &options) {
        Ok(admission) => admission,
        Err(error) => return super::stop(out, args, head, &[("path", file)], error),
    };
    let status = match &admission {
        Admission::Pass(_) => Status::Pass,
        Admission::Refuse(_) => Status::Refuse,
    };
    let head = head.with_status(status);
    let explained = Explained {
        args,
        policy,
        input: &input,
        admission: &admission,
        range: range.as_ref(),
        encoding,
    };
    let status = report(out, args, head, &[("path", file)], |out, cut| {
        if args.json {
            explained.json(out, cut)
        } else {
            explained.human(out, cut, file)
        }
    })?;
    Ok(status.exit())
}

struct Explained<'a> {
    args: &'a Args,
    policy: &'a Policy,
    input: &'a [u8],
    admission: &'a Admission<'a>,
    range: Option<&'a ByteSpan>,
    encoding: InputEncoding,
}

impl Explained<'_> {
    fn json(&self, out: &mut Output, cut: Cut) -> fmt::Result {
        write!(out, ",\"encoding\":\"{}\",\"range\":", self.encoding.id())?;
        match self.range {
            Some(range) => write!(out, "[{},{}]", range.start, range.end)?,
            None => out.write_str("null")?,
        }
        json_admission(out, self.args, cut, self.policy, self.admission, true)?;
        if let Some(range) = self.range
            && let Some(slice) = self.input.get(range.clone())
            && cut.detail()
        {
            out.write_str(",\"range_excerpt\":{\"escaped\":")?;
            json_escaped(out, slice)?;
            write!(
                out,
                ",\"hex\":\"{}\",\"span\":[{},{}]}}",
                format_hex(slice),
                range.start,
                range.end
            )?;
        }
        if self.args.detail && cut.detail() {
            json_source(out, "source", self.input)?;
        }
        Ok(())
    }

    fn human(&self, out: &mut Output, cut: Cut, file: &OsStr) -> fmt::Result {
        let edition = self.policy.edition();
        if let Admission::Refuse(refused) = self.admission {
            human_first_violation(out, edition, refused)?;
        }
        write_policy_human(out, self.policy)?;
        out.write_char('\n')?;
        match self.admission {
            Admission::Pass(accepted) => {
                out.write_str("  counts   ")?;
                human_counts(out, accepted.counts())?;
                out.write_char('\n')?;
            }
            Admission::Refuse(refused) => {
                out.write_str("  refused  at ")?;
                human_refusal_counts(out, refused)?;
                out.write_char('\n')?;
            }
        }
        if let Some(range) = self.range {
            write!(out, "  range    [{}..{})", range.start, range.end)?;
            if let Some(slice) = self.input.get(range.clone()) {
                out.write_str("  hex: ")?;
                if slice.is_empty() {
                    out.write_str("(empty)")?;
                } else {
                    write_hex(out, slice)?;
                }
                write!(out, "  \"{}\"", escape(slice))?;
            }
            out.write_char('\n')?;
        }
        let range = self.range;
        let outside = |in_range: Option<bool>| range.is_some() && in_range == Some(false);
        match self.admission {
            Admission::Pass(accepted) => {
                let text = accepted.as_str().as_bytes();
                if cut.detail() {
                    writeln!(out, "  accepted [0..{})  \"{}\"", text.len(), escape(text))?;
                }
                let records = accepted.repairs();
                if records.is_empty() {
                    out.write_str("  repairs  none\n")?;
                }
                let kept = cut.keep(records.len(), self.args.findings_cap, 0);
                let mut skipped = 0usize;
                for record in records.iter().take(kept) {
                    if range
                        .is_some_and(|r| outside(attribution_in_range(&record.attribution(), r)))
                    {
                        skipped += 1;
                        continue;
                    }
                    write_repair(out, record, self.input, text, range)?;
                }
                if skipped > 0 {
                    writeln!(out, "  {skipped} repair{} outside --range", s(skipped))?;
                }
                let total = u64::try_from(records.len()).unwrap_or(u64::MAX);
                further(out, kept, total, "repair")?;
            }
            Admission::Refuse(refused) => {
                let violations = refused.violations();
                let kept = cut.keep(violations.len(), self.args.findings_cap, 0);
                let mut skipped = 0usize;
                for violation in violations.iter().take(kept) {
                    let in_range = range.and_then(|r| location_in_range(violation.location(), r));
                    if outside(in_range) {
                        skipped += 1;
                        continue;
                    }
                    out.write_str("  violation ")?;
                    write_location(out, violation.location())?;
                    write!(out, "  {}", ReasonText(violation.reason(), edition))?;
                    range_mark(out, in_range)?;
                    out.write_char('\n')?;
                    if let Some(hex) = location_hex(violation.location(), self.input) {
                        out.write_str("           original hex: ")?;
                        write_hex_or_empty(out, Some(hex))?;
                        out.write_char('\n')?;
                    }
                }
                if skipped > 0 {
                    writeln!(out, "  {skipped} violation{} outside --range", s(skipped))?;
                }
                further(out, kept, refused.total(), "violation")?;
                if self.args.detail && cut.detail() {
                    human_diagnostic(out, refused)?;
                }
            }
        }
        if self.args.detail && cut.detail() {
            writeln!(
                out,
                "  Source {}  {}",
                super::quote(file),
                escape(self.input)
            )?;
        }
        Ok(())
    }
}
