//! The JSON form of the admission and inspection records: counts, ingress, locations, match
//! kinds, violations, refusals, repairs, occurrences and characters.
//!
//! The inspector, the C library and the debugger include this file, so each record has one
//! definition; only the documents around them differ. Keys are in JCS order, and every writer
//! streams into a `fmt::Write` without allocating, so a bounded or fallible sink sees every
//! failure.

use std::fmt::{self, Write};

use text_policy::inspection::{CharacterInfo, Inspection, Occurrence};
use text_policy::{
    Accepted, Affinity, Attribution, CheckPoint, Classes, ConflictCause, Counts, Detail,
    Diagnostic, Direction, Edition, EncodingErrorKind, IngressInfo, Location, MatchKind,
    OffsetUnit, Reason, Refused, RepairImpact, RepairRecord, SourceEncoding, Span, Subject,
    Violation,
};

/// How strings are written: as JCS does, with non-ASCII text raw, or with every non-ASCII
/// character escaped as `\uXXXX`, for output read in a terminal.
#[derive(Clone, Copy)]
pub(crate) struct Style {
    pub(crate) edition: Edition,
    pub(crate) ascii: bool,
}

pub(crate) fn string(out: &mut (impl Write + ?Sized), value: &str, ascii: bool) -> fmt::Result {
    out.write_char('"')?;
    for c in value.chars() {
        match c {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            '\x08' => out.write_str("\\b")?,
            '\t' => out.write_str("\\t")?,
            '\n' => out.write_str("\\n")?,
            '\x0C' => out.write_str("\\f")?,
            '\r' => out.write_str("\\r")?,
            c if u32::from(c) < 0x20 => write!(out, "\\u{:04x}", u32::from(c))?,
            c if ascii && !c.is_ascii() => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{unit:04x}")?;
                }
            }
            c => out.write_char(c)?,
        }
    }
    out.write_char('"')
}

fn span_pair(out: &mut (impl Write + ?Sized), span: Span) -> fmt::Result {
    write!(out, "[{},{}]", span.start(), span.end())
}

/// `{"bytes":B,"graphemes":G,"scalars":S,"utf16_units":U}`
pub(crate) fn counts(out: &mut (impl Write + ?Sized), counts: &Counts) -> fmt::Result {
    write!(
        out,
        "{{\"bytes\":{},\"graphemes\":{},\"scalars\":{},\"utf16_units\":{}}}",
        counts.bytes, counts.graphemes, counts.scalars, counts.utf16_units
    )
}

pub(crate) const fn encoding_id(encoding: SourceEncoding) -> &'static str {
    match encoding {
        SourceEncoding::Utf8 => "utf-8",
        SourceEncoding::Utf16Le => "utf-16le",
        SourceEncoding::Utf16Be => "utf-16be",
        SourceEncoding::Utf16Native => "utf-16",
        _ => "unknown",
    }
}

pub(crate) const fn offset_unit_id(unit: OffsetUnit) -> &'static str {
    match unit {
        OffsetUnit::Bytes => "bytes",
        OffsetUnit::Utf16Units => "utf16_units",
        _ => "unknown",
    }
}

/// `{"consumed_signature":[S,E]|null,"encoding":"utf-8","offset_unit":"bytes"}`: the input's
/// form, in whose units every original location counts.
pub(crate) fn ingress(out: &mut (impl Write + ?Sized), ingress: &IngressInfo) -> fmt::Result {
    out.write_str("{\"consumed_signature\":")?;
    match ingress.consumed_signature() {
        Some(span) => span_pair(out, span)?,
        None => out.write_str("null")?,
    }
    write!(
        out,
        ",\"encoding\":\"{}\",\"offset_unit\":\"{}\"}}",
        encoding_id(ingress.encoding()),
        offset_unit_id(ingress.offset_unit())
    )
}

/// `{"kind":"exact","span":[S,E]}`, `{"kind":"disjoint","spans":[[S,E],...]}`,
/// `{"kind":"covering","span":[S,E]}` or `{"kind":"whole_field"}`, in original input units.
pub(crate) fn location(out: &mut (impl Write + ?Sized), location: &Location) -> fmt::Result {
    match location {
        Location::Exact(span) => {
            out.write_str("{\"kind\":\"exact\",\"span\":")?;
            span_pair(out, *span)?;
        }
        Location::Disjoint(set) => {
            out.write_str("{\"kind\":\"disjoint\",\"spans\":[")?;
            for (i, span) in set.spans().iter().enumerate() {
                if i > 0 {
                    out.write_char(',')?;
                }
                span_pair(out, *span)?;
            }
            out.write_char(']')?;
        }
        Location::Covering(span) => {
            out.write_str("{\"kind\":\"covering\",\"span\":")?;
            span_pair(out, *span)?;
        }
        Location::WholeField => out.write_str("{\"kind\":\"whole_field\"")?,
        _ => out.write_str("{\"kind\":\"unknown\"")?,
    }
    out.write_char('}')
}

/// A repair's original source: the location kinds, plus `{"affinity":"left","kind":"inserted",
/// "offset":O}` for a pure insertion and `{"kind":"unavailable"}`.
pub(crate) fn attribution(out: &mut (impl Write + ?Sized), source: &Attribution) -> fmt::Result {
    match source {
        Attribution::Exact(span) => location(out, &Location::Exact(*span)),
        Attribution::Covering(span) => location(out, &Location::Covering(*span)),
        Attribution::Disjoint(set) => {
            out.write_str("{\"kind\":\"disjoint\",\"spans\":[")?;
            for (i, span) in set.spans().iter().enumerate() {
                if i > 0 {
                    out.write_char(',')?;
                }
                span_pair(out, *span)?;
            }
            out.write_str("]}")
        }
        Attribution::Inserted(anchor) => {
            let affinity = match anchor.affinity() {
                Affinity::Left => "left",
                Affinity::Right => "right",
            };
            write!(
                out,
                "{{\"affinity\":\"{affinity}\",\"kind\":\"inserted\",\"offset\":{}}}",
                anchor.offset()
            )
        }
        _ => out.write_str("{\"kind\":\"unavailable\"}"),
    }
}

pub(crate) const fn match_kind_id(kind: MatchKind) -> &'static str {
    match kind {
        MatchKind::Scalar { .. } => "scalar",
        MatchKind::StyledCompatibility { .. } => "styled_compatibility",
        MatchKind::MalformedUtf8 => "malformed_utf8",
        MatchKind::TagPayload => "tag_payload",
        MatchKind::FlagTagSequence => "flag_tag_sequence",
        MatchKind::LegacyLanguageTag => "legacy_language_tag",
        MatchKind::Emoji => "emoji",
        MatchKind::NonNfc => "non_nfc",
        MatchKind::CrLf => "crlf",
        MatchKind::Cr => "cr",
        MatchKind::HardBreak { .. } => "hard_break",
        MatchKind::LineEndWhitespace => "line_end_whitespace",
        MatchKind::OuterWhitespace => "outer_whitespace",
        MatchKind::RepeatedSpaces => "repeated_spaces",
        MatchKind::OutsideRepertoire { .. } => "outside_repertoire",
        MatchKind::InvalidMarkSequence => "invalid_mark_sequence",
        MatchKind::ExcessiveMarks => "excessive_marks",
        MatchKind::BlankField => "blank_field",
        MatchKind::IdeographicSpaceContext => "ideographic_space_context",
        MatchKind::MixedScriptWord => "mixed_script_word",
        _ => "unknown",
    }
}

/// The scalar's name under `edition`, a label such as `PRIVATE USE`, or `U+XXXX`.
pub(crate) fn scalar_name(
    out: &mut (impl Write + ?Sized),
    edition: Edition,
    scalar: char,
) -> fmt::Result {
    out.write_char('"')?;
    // Names are uppercase ASCII letters, digits, spaces, hyphens and parentheses.
    if !edition.write_scalar_display_name(scalar, out)? {
        write!(out, "U+{:04X}", u32::from(scalar))?;
    }
    out.write_char('"')
}

fn classes(out: &mut (impl Write + ?Sized), classes: Classes) -> fmt::Result {
    out.write_char('[')?;
    for (i, class) in classes.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "\"{}\"", class.name())?;
    }
    out.write_char(']')
}

/// `{"classes":[...],"kind":"scalar","name":"...","scalar":N}`: what a match found. `name` is
/// the scalar's name when the match names one scalar, else the kind's description; `classes`
/// comes with a scalar match and `tag` with a styled compatibility character.
pub(crate) fn match_kind(
    out: &mut (impl Write + ?Sized),
    style: Style,
    kind: MatchKind,
) -> fmt::Result {
    out.write_char('{')?;
    if let MatchKind::Scalar { classes: set, .. } = kind {
        out.write_str("\"classes\":")?;
        classes(out, set)?;
        out.write_char(',')?;
    }
    write!(out, "\"kind\":\"{}\",\"name\":", match_kind_id(kind))?;
    match kind.scalar() {
        Some(scalar) => {
            scalar_name(out, style.edition, scalar)?;
            write!(out, ",\"scalar\":{}", u32::from(scalar))?;
        }
        None => string(out, &kind.label(style.edition), style.ascii)?,
    }
    if let MatchKind::StyledCompatibility { tag, .. } = kind {
        write!(out, ",\"tag\":\"{}\"", tag.name())?;
    }
    out.write_char('}')
}

pub(crate) const fn direction_id(direction: Direction) -> &'static str {
    match direction {
        Direction::Max => "max",
        Direction::Min => "min",
        _ => "unknown",
    }
}

pub(crate) const fn encoding_error_id(kind: EncodingErrorKind) -> &'static str {
    match kind {
        EncodingErrorKind::InvalidUtf8 => "invalid_utf8",
        EncodingErrorKind::UnpairedHighSurrogate => "unpaired_high_surrogate",
        EncodingErrorKind::UnpairedLowSurrogate => "unpaired_low_surrogate",
        EncodingErrorKind::OddUtf16ByteLength => "odd_utf16_byte_length",
        _ => "unknown",
    }
}

pub(crate) const fn cause_id(cause: ConflictCause) -> &'static str {
    match cause {
        ConflictCause::StillMatches => "still_matches",
        ConflictCause::ChangesGraphemeSegmentation => "changes_grapheme_segmentation",
        _ => "unknown",
    }
}

pub(crate) const fn impact_id(impact: RepairImpact) -> &'static str {
    match impact {
        RepairImpact::Spelling => "spelling",
        RepairImpact::Layout => "layout",
        RepairImpact::DiscardedWhitespace => "discarded_whitespace",
        _ => "unknown",
    }
}

/// `{"kind":"rule","match":{...},"rule":"id"}`, `{"kind":"repertoire","match":{...}}`,
/// `{"cause":"...","kind":"repair_conflict","rule":"id"}`,
/// `{"actual":A,"bound":B,"direction":"max","kind":"limit","unit":"bytes"}` or
/// `{"error":"invalid_utf8","kind":"invalid_encoding"}`.
pub(crate) fn reason(
    out: &mut (impl Write + ?Sized),
    style: Style,
    reason: &Reason,
) -> fmt::Result {
    match *reason {
        Reason::Rule { id, kind } => {
            out.write_str("{\"kind\":\"rule\",\"match\":")?;
            match_kind(out, style, kind)?;
            write!(out, ",\"rule\":\"{}\"}}", id.as_str())
        }
        Reason::OutsideRepertoire { kind } => {
            out.write_str("{\"kind\":\"repertoire\",\"match\":")?;
            match_kind(out, style, kind)?;
            out.write_char('}')
        }
        Reason::RepairConflict { id, cause } => write!(
            out,
            "{{\"cause\":\"{}\",\"kind\":\"repair_conflict\",\"rule\":\"{}\"}}",
            cause_id(cause),
            id.as_str()
        ),
        Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        } => write!(
            out,
            "{{\"actual\":{actual},\"bound\":{bound},\"direction\":\"{}\",\"kind\":\"limit\",\"unit\":\"{}\"}}",
            direction_id(direction),
            unit.id()
        ),
        Reason::InvalidEncoding(kind) => write!(
            out,
            "{{\"error\":\"{}\",\"kind\":\"invalid_encoding\"}}",
            encoding_error_id(kind)
        ),
        _ => out.write_str("{\"kind\":\"unknown\"}"),
    }
}

/// `{"stage":"candidate"}`, or `{"rule":"id","stage":"repair"}` for a preliminary repair.
pub(crate) fn checkpoint(out: &mut (impl Write + ?Sized), at: CheckPoint) -> fmt::Result {
    match at {
        CheckPoint::Repair(rule) => {
            write!(
                out,
                "{{\"rule\":\"{}\",\"stage\":\"repair\"}}",
                rule.as_str()
            )
        }
        other => write!(out, "{{\"stage\":\"{}\"}}", other.id()),
    }
}

/// `{"at":{...},"location":{...},"reason":{...}}`
pub(crate) fn violation(
    out: &mut (impl Write + ?Sized),
    style: Style,
    violation: &Violation,
) -> fmt::Result {
    out.write_str("{\"at\":")?;
    checkpoint(out, violation.at())?;
    out.write_str(",\"location\":")?;
    location(out, violation.location())?;
    out.write_str(",\"reason\":")?;
    reason(out, style, violation.reason())?;
    out.write_char('}')
}

/// `{"kind":"rule","rule":"id"}`, `{"kind":"repertoire"}`,
/// `{"direction":"max","kind":"limit","unit":"bytes"}` or `{"kind":"encoding"}`.
pub(crate) fn subject(out: &mut (impl Write + ?Sized), subject: Subject) -> fmt::Result {
    match subject {
        Subject::Rule(rule) => write!(out, "{{\"kind\":\"rule\",\"rule\":\"{}\"}}", rule.as_str()),
        Subject::Repertoire => out.write_str("{\"kind\":\"repertoire\"}"),
        Subject::Limit { unit, direction } => write!(
            out,
            "{{\"direction\":\"{}\",\"kind\":\"limit\",\"unit\":\"{}\"}}",
            direction_id(direction),
            unit.id()
        ),
        Subject::Encoding => out.write_str("{\"kind\":\"encoding\"}"),
        _ => out.write_str("{\"kind\":\"unknown\"}"),
    }
}

/// `{"items":[...],"total":N,"truncated":false}`: the detail kept, how many there are in all,
/// and whether some were left out.
pub(crate) fn detail<T>(
    out: &mut (impl Write + ?Sized),
    items: &[T],
    total: u64,
    truncated: bool,
    mut item: impl FnMut(&mut dyn Write, &T) -> fmt::Result,
) -> fmt::Result {
    out.write_str("{\"items\":[")?;
    for (i, value) in items.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        item(&mut AsDyn(out), value)?;
    }
    write!(out, "],\"total\":{total},\"truncated\":{truncated}}}")
}

/// Passes an `impl Write` on as `&mut dyn Write`.
struct AsDyn<'a, W: ?Sized>(&'a mut W);

impl<W: Write + ?Sized> Write for AsDyn<'_, W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.write_str(s)
    }
}

/// `{"at":{...},"text":"..."}`: the refused value at the failing stage, never accepted text.
pub(crate) fn diagnostic(
    out: &mut (impl Write + ?Sized),
    style: Style,
    diagnostic: &Diagnostic,
) -> fmt::Result {
    out.write_str("{\"at\":")?;
    checkpoint(out, diagnostic.at())?;
    out.write_str(",\"text\":")?;
    string(out, diagnostic.text(), style.ascii)?;
    out.write_char('}')
}

/// `{"at":{...},"counts":[{"count":N,"subject":{...}},...],"diagnostic":{...},
/// "violations":{"items":[...],"total":N,"truncated":false}}`. The counts are exact and list
/// each subject with a violation, in catalogue order; `diagnostic` is present only when kept.
pub(crate) fn refusal(
    out: &mut (impl Write + ?Sized),
    style: Style,
    refused: &Refused,
) -> fmt::Result {
    refusal_kept(out, style, refused, refused.violations().len(), true)
}

/// `{"before":[S,E],"impact":"layout","replacement":"...","rule":"id","source":{...},
/// "surviving":[S,E]|null}`. `before` counts UTF-8 bytes of the pass input, `surviving` UTF-8
/// bytes of the accepted text, and `source` the original input's units.
pub(crate) fn repair(
    out: &mut (impl Write + ?Sized),
    style: Style,
    record: RepairRecord<'_>,
) -> fmt::Result {
    let before = record.pass_input_range();
    write!(
        out,
        "{{\"before\":[{},{}],\"impact\":\"{}\",\"replacement\":",
        before.start,
        before.end,
        impact_id(record.impact())
    )?;
    string(out, record.replacement(), style.ascii)?;
    write!(out, ",\"rule\":\"{}\",\"source\":", record.rule().as_str())?;
    attribution(out, &record.attribution())?;
    out.write_str(",\"surviving\":")?;
    match record.final_span() {
        Some(span) => span_pair(out, span)?,
        None => out.write_str("null")?,
    }
    out.write_char('}')
}

/// `{"counts":{...},"ingress":{...},"repairs":[...]}`: a pass, without its text.
pub(crate) fn accepted(
    out: &mut (impl Write + ?Sized),
    style: Style,
    accepted: &Accepted<'_>,
) -> fmt::Result {
    accepted_kept(out, style, accepted, usize::MAX)
}

/// `{"feature":"rule/id","location":{...},"match":{...}|null}`
pub(crate) fn occurrence(
    out: &mut (impl Write + ?Sized),
    style: Style,
    occurrence: &Occurrence,
) -> fmt::Result {
    write!(
        out,
        "{{\"feature\":\"{}\",\"location\":",
        occurrence.feature()
    )?;
    location(out, &Location::Exact(occurrence.location()))?;
    out.write_str(",\"match\":")?;
    match occurrence.kind() {
        Some(kind) => match_kind(out, style, kind)?,
        None => out.write_str("null")?,
    }
    out.write_char('}')
}

/// `{"classes":[...],"location":{...},"name":"...","scalar":N}`
pub(crate) fn character(
    out: &mut (impl Write + ?Sized),
    style: Style,
    character: &CharacterInfo,
) -> fmt::Result {
    out.write_str("{\"classes\":")?;
    classes(out, character.classes())?;
    out.write_str(",\"location\":")?;
    location(out, &Location::Exact(character.location()))?;
    out.write_str(",\"name\":")?;
    scalar_name(out, style.edition, character.scalar())?;
    write!(out, ",\"scalar\":{}}}", u32::from(character.scalar()))
}

/// `{"characters":{...},"counts":{...},"features":[{"count":N,"feature":"id"},...],
/// "ingress":{...},"occurrences":{...},
/// "scripts":[{"characters":{...},"scalars":N,"scripts":[{"code":"Arab","name":"Arabic"},...]},...]}`.
/// Features with a zero count are left out, and `characters`, the distinct scalars with that
/// value as code points, unless the request listed them.
pub(crate) fn inspection(
    out: &mut (impl Write + ?Sized),
    style: Style,
    inspection: &Inspection,
) -> fmt::Result {
    inspection_kept(out, style, inspection, usize::MAX)
}

/// [`refusal`] listing only the first `kept` violations, marked truncated when that leaves some
/// out, and the diagnostic only when `diagnostic` is true: for a report bounded more tightly
/// than the refusal.
pub(crate) fn refusal_kept(
    out: &mut (impl Write + ?Sized),
    style: Style,
    refused: &Refused,
    kept: usize,
    diagnostic: bool,
) -> fmt::Result {
    let violations = refused.violations();
    let violations = violations.get(..kept).unwrap_or(violations);
    out.write_str("{\"at\":")?;
    checkpoint(out, refused.at())?;
    out.write_str(",\"counts\":[")?;
    for (i, (which, count)) in refused.counts().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "{{\"count\":{count},\"subject\":")?;
        subject(out, which)?;
        out.write_char('}')?;
    }
    out.write_char(']')?;
    if let Some(kept) = refused.diagnostic().filter(|_| diagnostic) {
        out.write_str(",\"diagnostic\":")?;
        self::diagnostic(out, style, kept)?;
    }
    out.write_str(",\"violations\":")?;
    let truncated = u64::try_from(violations.len()).map_or(true, |len| len < refused.total());
    detail(out, violations, refused.total(), truncated, |out, item| {
        violation(out, style, item)
    })?;
    out.write_char('}')
}

/// [`accepted`] listing only the first `kept` repairs.
pub(crate) fn accepted_kept(
    out: &mut (impl Write + ?Sized),
    style: Style,
    accepted: &Accepted<'_>,
    kept: usize,
) -> fmt::Result {
    out.write_str("{\"counts\":")?;
    counts(out, accepted.counts())?;
    out.write_str(",\"ingress\":")?;
    ingress(out, accepted.ingress())?;
    out.write_str(",\"repairs\":[")?;
    for (i, record) in accepted.repairs().iter().take(kept).enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        repair(out, style, record)?;
    }
    out.write_str("]}")
}

/// [`inspection`] keeping only the first `kept` characters, the first `kept` occurrences and the
/// first `kept` scalars of each script value, each list marked truncated when that leaves some
/// out.
pub(crate) fn inspection_kept(
    out: &mut (impl Write + ?Sized),
    style: Style,
    inspection: &Inspection,
    kept: usize,
) -> fmt::Result {
    fn prefix<T>(items: &Detail<T>, kept: usize) -> (&[T], u64, bool) {
        let shown = items.items().get(..kept).unwrap_or(items.items());
        let truncated = u64::try_from(shown.len()).map_or(true, |len| len < items.total());
        (shown, items.total(), truncated)
    }
    let (characters, total, truncated) = prefix(inspection.characters(), kept);
    out.write_str("{\"characters\":")?;
    detail(out, characters, total, truncated, |out, item| {
        character(out, style, item)
    })?;
    out.write_str(",\"counts\":")?;
    counts(out, inspection.counts())?;
    out.write_str(",\"features\":[")?;
    let mut first = true;
    for feature in inspection.features().iter().filter(|f| f.count() > 0) {
        if !first {
            out.write_char(',')?;
        }
        first = false;
        write!(
            out,
            "{{\"count\":{},\"feature\":\"{}\"}}",
            feature.count(),
            feature.kind()
        )?;
    }
    out.write_str("],\"ingress\":")?;
    ingress(out, inspection.ingress())?;
    let (occurrences, total, truncated) = prefix(inspection.occurrences(), kept);
    out.write_str(",\"occurrences\":")?;
    detail(out, occurrences, total, truncated, |out, item| {
        occurrence(out, style, item)
    })?;
    out.write_str(",\"scripts\":[")?;
    for (i, entry) in inspection.scripts().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_char('{')?;
        if let Some(listed) = entry.characters() {
            let (characters, total, truncated) = prefix(listed, kept);
            out.write_str("\"characters\":")?;
            detail(out, characters, total, truncated, |out, scalar| {
                write!(out, "{}", u32::from(*scalar))
            })?;
            out.write_char(',')?;
        }
        write!(out, "\"scalars\":{},\"scripts\":[", entry.scalars())?;
        for (j, script) in entry.scripts().iter().enumerate() {
            if j > 0 {
                out.write_char(',')?;
            }
            write!(
                out,
                "{{\"code\":\"{}\",\"name\":\"{}\"}}",
                script.code(),
                script.name()
            )?;
        }
        out.write_str("]}")?;
    }
    out.write_str("]}")
}
