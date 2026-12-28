//! `explain`: one admission with the original bytes behind each violation and repair, each
//! repair's path from the original input to the output, and a `--range` that marks and filters
//! them.

use std::ffi::OsStr;
use std::fmt::{self, Write};

use std::ops::Range;

use text_policy::{
    Admission, Attribution, CheckPoint, Location, Policy, Repair, Violation, escape,
};

use super::anatomy::{format_hex, write_hex};
use super::render::{
    AdmissionData, Context, Cut, Head, Output, ReasonText, encoding_hint, further,
    further_violations, human_counts, human_diagnostic, human_first_violation,
    human_refusal_counts, json_admission, json_escaped, json_source, report, s, write_policy_human,
};
use super::{Args, ByteSpan, CliError, Failure, InputEncoding, Status};

/// Whether `span` overlaps `range`. An empty span is in the range when it sits inside it.
fn overlaps(span: &Range<usize>, range: &ByteSpan) -> bool {
    let (start, end) = (span.start, span.end);
    if range.start == range.end {
        false
    } else if start == end {
        start >= range.start && start < range.end
    } else {
        start < range.end && end > range.start
    }
}

/// The ranges of a location or source, in order; none for one that covers the whole text.
fn location_ranges(location: &Location<'_>) -> Option<Vec<Range<usize>>> {
    match location {
        Location::Exact(span) | Location::Covering(span) => Some(vec![span.clone()]),
        Location::Disjoint(spans) => Some(spans.iter().collect()),
        Location::WholeField => None,
    }
}

fn attribution_ranges(source: &Attribution<'_>) -> Vec<Range<usize>> {
    match source {
        Attribution::Exact(span) | Attribution::Covering(span) => vec![span.clone()],
        Attribution::Disjoint(spans) => spans.iter().collect(),
    }
}

/// Whether any of `ranges` is in `range`; `None` for a location that covers the whole text.
fn ranges_in_range(ranges: Option<Vec<Range<usize>>>, range: &ByteSpan) -> Option<bool> {
    ranges.map(|ranges| ranges.iter().any(|span| overlaps(span, range)))
}

/// The original bytes of `spans` in hex, spans separated by ` | `.
fn spans_hex(spans: &[Range<usize>], input: &[u8]) -> Option<String> {
    let mut joined = String::new();
    for (i, span) in spans.iter().enumerate() {
        if i > 0 {
            joined.push_str(" | ");
        }
        joined.push_str(&format_hex(input.get(span.clone())?));
    }
    Some(joined)
}

fn write_spans(out: &mut impl Write, spans: &[Range<usize>]) -> fmt::Result {
    for (i, span) in spans.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        write!(out, "[{}..{})", span.start, span.end)?;
    }
    Ok(())
}

fn write_location(out: &mut impl Write, location: &Location<'_>) -> fmt::Result {
    match (location, location_ranges(location)) {
        (Location::Covering(_), Some(ranges)) => {
            out.write_str("covering ")?;
            write_spans(out, &ranges)
        }
        (_, Some(ranges)) => write_spans(out, &ranges),
        (_, None) => out.write_str("whole text"),
    }
}

fn write_attribution(out: &mut impl Write, source: &Attribution<'_>) -> fmt::Result {
    if let Attribution::Covering(_) = source {
        out.write_str("covering ")?;
    }
    write_spans(out, &attribution_ranges(source))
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
    record: Repair<'_>,
    (input, encoding): (&[u8], InputEncoding),
    accepted: &[u8],
    range: Option<&ByteSpan>,
    edition: text_policy::Edition,
) -> fmt::Result {
    let pass = record.before();
    let source = record.source();
    write!(out, "  repair   {} | orig ", record.rule().as_str())?;
    write_attribution(out, &source)?;
    write!(out, " -> pass [{}..{})", pass.start, pass.end)?;
    match record.surviving() {
        Some(span) => write!(out, " -> output [{}..{})", span.start, span.end)?,
        None => out.write_str(" -> output no-single-interval")?,
    }
    if let Some(range) = range {
        range_mark(
            out,
            ranges_in_range(Some(attribution_ranges(&source)), range),
        )?;
    }
    out.write_str("\n           original hex: ")?;
    write_hex_or_empty(out, spans_hex(&attribution_ranges(&source), input))?;
    // The characters by name, as every other surface names them; hex alone is not a name.
    let original: String = attribution_ranges(&source)
        .iter()
        .filter_map(|span| input.get(span.clone()))
        .filter_map(|slice| super::change_list::decode(encoding, slice, None))
        .collect();
    if !original.is_empty() {
        let named = super::change_list::describe(edition, &original, "");
        write!(out, " ({})", named.trim_start_matches("removed "))?;
    }
    out.write_str(" -> ")?;
    let surviving = record.surviving().and_then(|span| accepted.get(span));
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
    label: &str,
    file: &OsStr,
    range: Option<ByteSpan>,
    encoding: InputEncoding,
) -> Result<Status, Failure> {
    let display = super::display_of(file, args);
    let head = Head::explain(label, Status::Pass)
        .with_edition(policy.edition())
        .with_display(&display);
    let input = super::read(file, super::input_cap(args.caps)).map_err(Failure::fatal)?;
    if let Err(error) = super::admit(input.len(), args.caps) {
        let error = super::with_size(error, super::file_size(file));
        return super::stop(
            out,
            args,
            head,
            &[("path", super::json_name(file))],
            error,
            input.len(),
        );
    }
    if let Some(span) = &range
        && span.end > input.len()
    {
        return Err(Failure::Fatal(CliError::usage(format!(
            "range {}..{} exceeds input length {}",
            span.start,
            span.end,
            input.len()
        ))));
    }
    let options = args.caps.with_diagnostic(args.detail || args.full_source);
    let admission = match policy.admit(encoding.to_input(&input), &options) {
        Ok(admission) => admission,
        Err(error) => {
            return super::stop(
                out,
                args,
                head,
                &[("path", super::json_name(file))],
                error,
                input.len(),
            );
        }
    };
    let status = match &admission {
        Admission::Pass(_) => Status::Pass,
        Admission::Refuse(_) => Status::Refuse,
    };
    let head = head.with_status(status);
    let explained = Explained {
        args,
        policy,
        label,
        input: &input,
        admission: &admission,
        range: range.as_ref(),
        encoding,
    };
    let status = report(
        out,
        args,
        head,
        &[("path", super::json_name(file))],
        |out, args, cut| {
            if args.format.json() {
                explained.json(out, cut)
            } else {
                explained.human(out, cut, file)
            }
        },
    )?;
    Ok(status)
}

struct Explained<'a> {
    args: &'a Args,
    policy: &'a Policy,
    label: &'a str,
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
        let empty_snippets = std::collections::BTreeMap::new();
        let mut ctx = Context::Window(super::diagnostic::Locator::new(
            self.args.encoding,
            self.input,
        ));
        json_admission(
            out,
            self.args,
            cut,
            self.policy,
            AdmissionData::Whole(self.admission),
            Some(self.input),
            &empty_snippets,
            true,
            Some(None),
            &mut ctx,
        )?;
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
        if self.args.full_source && cut.detail() {
            json_source(out, "source", self.input)?;
        }
        Ok(())
    }

    fn human(&self, out: &mut Output, cut: Cut, file: &OsStr) -> fmt::Result {
        let edition = self.policy.edition();
        if let Admission::Refuse(refused) = self.admission {
            human_first_violation(out, edition, refused)?;
        }
        write_policy_human(out, self.args, self.policy, self.label)?;
        out.write_char('\n')?;
        if self.encoding != InputEncoding::Utf8 {
            writeln!(
                out,
                "  units    orig ranges count bytes of the {} file; counts and pass and output \
                 ranges count UTF-8 bytes of the decoded text",
                self.encoding.id()
            )?;
        }
        match self.admission {
            Admission::Pass(accepted) => {
                out.write_str("  counts   output ")?;
                human_counts(out, accepted.counts())?;
                out.write_char('\n')?;
            }
            Admission::Refuse(refused) => {
                let malformed = refused.at() == CheckPoint::Ingress;
                if let Some(line) = encoding_hint(self.input, self.encoding, malformed) {
                    writeln!(out, "  {line}")?;
                }
                out.write_str("  refused")?;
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
            if let Some(edge) = super::range_inside_scalar(self.encoding, self.input, range) {
                write!(out, "  ({edge} inside a scalar)")?;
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
                    if range.is_some_and(|r| {
                        outside(ranges_in_range(
                            Some(attribution_ranges(&record.source())),
                            r,
                        ))
                    }) {
                        skipped += 1;
                        continue;
                    }
                    write_repair(
                        out,
                        record,
                        (self.input, self.encoding),
                        text,
                        range,
                        edition,
                    )?;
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
                // One block per place, naming every rule that matched there, as the policy
                // check counts places.
                let mut places: Vec<(Location<'_>, Vec<&Violation>)> = Vec::new();
                for violation in violations.iter().take(kept) {
                    let location = violation.location();
                    match places.iter_mut().find(|(known, _)| *known == location) {
                        Some((_, members)) => members.push(violation),
                        None => places.push((location, vec![violation])),
                    }
                }
                let mut skipped = 0usize;
                for (location, members) in &places {
                    let in_range =
                        range.and_then(|r| ranges_in_range(location_ranges(location), r));
                    if outside(in_range) {
                        skipped += 1;
                        continue;
                    }
                    out.write_str("  place    ")?;
                    write_location(out, location)?;
                    let first = members.first().map(|violation| violation.reason());
                    if let Some(first) = first {
                        write!(out, "  {}", ReasonText(first, edition))?;
                    }
                    let also: Vec<String> = members
                        .iter()
                        .skip(1)
                        .map(|violation| ReasonText(violation.reason(), edition).to_string())
                        .map(|text| {
                            text.split(" matched ")
                                .next()
                                .unwrap_or_default()
                                .to_owned()
                        })
                        .collect();
                    if !also.is_empty() {
                        write!(out, "; also {}", also.join(", "))?;
                    }
                    range_mark(out, in_range)?;
                    out.write_char('\n')?;
                    if let Some(hex) =
                        location_ranges(location).and_then(|ranges| spans_hex(&ranges, self.input))
                    {
                        out.write_str("           original hex: ")?;
                        write_hex_or_empty(out, Some(hex))?;
                        out.write_char('\n')?;
                    }
                }
                if skipped > 0 {
                    writeln!(out, "  {skipped} place{} outside --range", s(skipped))?;
                }
                further_violations(out, kept, refused, self.args.findings_cap)?;
                if self.args.full_source && cut.detail() {
                    human_diagnostic(out, self.args, refused)?;
                }
            }
        }
        if self.args.full_source && cut.detail() {
            writeln!(
                out,
                "  Source {}  {}",
                super::quote(super::json_name(file)),
                escape(self.input)
            )?;
        }
        Ok(())
    }
}
