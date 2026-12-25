//! The JSON form of the admission and inspection records: counts, ingress, locations, match
//! kinds, violations, refusals, repairs, occurrences and characters.
//!
//! The inspector, the C library and the debugger include this file, so each record has one
//! definition; only the documents around them differ. Keys are in JCS order, and every writer
//! streams into a `fmt::Write` without allocating, so a bounded or fallible sink sees every
//! failure.

use std::fmt::{self, Write};
use std::ops::Range;

use text_policy::inspection::{
    CharacterInfo, Detail, INSPECTION_FORMAT, Inspection, Occurrence, ScalarFacts,
};
use text_policy::{
    Accepted, Attribution, Check, CheckPoint, Classes, ConflictCause, Counts, Diagnostic,
    Direction, Edition, EncodingErrorKind, IngressInfo, Location, MatchKind, OffsetUnit, Reason,
    Refused, Repair, RepairImpact, SourceEncoding, Spans, Subject, Violation, catalogue,
};

/// How strings are written: as JCS does, with non-ASCII text raw, or with every non-ASCII
/// character and DEL escaped as `\uXXXX`, for output read in a terminal. The admission records
/// are the first, whose bytes the conformance vectors fix; [`text`] writes the text the other
/// records take from the input.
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
            c if u32::from(c) < 0x20 || (ascii && c == '\x7F') => {
                write!(out, "\\u{:04x}", u32::from(c))?
            }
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

/// Text a record outside the admission contract takes from the input, so that printing the record
/// never shows a raw control, direction or invisible character: with `ascii`, every non-ASCII
/// character and DEL as `\uXXXX`; without it, the output-safety set of `edition` (every
/// character with a class, as [`Edition::classes`] gives them: controls, spaces other than
/// U+0020, format characters, joiners, every variation selector, tags, private use, noncharacters
/// and unassigned code points) as `\uXXXX`, and the rest, letters and emoji, raw.
pub(crate) fn text(out: &mut (impl Write + ?Sized), style: Style, value: &str) -> fmt::Result {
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
            c if (style.ascii && !c.is_ascii()) || safety_set(style.edition, c) => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{unit:04x}")?;
                }
            }
            c => out.write_char(c)?,
        }
    }
    out.write_char('"')
}

/// Whether `text` writes `c` as an escape: any but printable ASCII and the characters of no class,
/// which read as themselves.
fn safety_set(edition: Edition, c: char) -> bool {
    !(' '..='~').contains(&c) && !edition.classes(c).is_empty()
}

fn span_pair(out: &mut (impl Write + ?Sized), range: Range<usize>) -> fmt::Result {
    write!(out, "[{},{}]", range.start, range.end)
}

fn span_pairs(out: &mut (impl Write + ?Sized), spans: Spans<'_>) -> fmt::Result {
    out.write_char('[')?;
    for (i, range) in spans.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        span_pair(out, range)?;
    }
    out.write_char(']')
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
pub(crate) fn location(out: &mut (impl Write + ?Sized), location: &Location<'_>) -> fmt::Result {
    match location {
        Location::Exact(range) => {
            out.write_str("{\"kind\":\"exact\",\"span\":")?;
            span_pair(out, range.clone())?;
        }
        Location::Disjoint(spans) => {
            out.write_str("{\"kind\":\"disjoint\",\"spans\":")?;
            span_pairs(out, *spans)?;
        }
        Location::Covering(range) => {
            out.write_str("{\"kind\":\"covering\",\"span\":")?;
            span_pair(out, range.clone())?;
        }
        Location::WholeField => out.write_str("{\"kind\":\"whole_field\"")?,
    }
    out.write_char('}')
}

/// A repair's original source: `{"kind":"exact","span":[S,E]}`,
/// `{"kind":"disjoint","spans":[[S,E],...]}` or `{"kind":"covering","span":[S,E]}`.
pub(crate) fn attribution(
    out: &mut (impl Write + ?Sized),
    source: &Attribution<'_>,
) -> fmt::Result {
    match source {
        Attribution::Exact(range) => location(out, &Location::Exact(range.clone())),
        Attribution::Covering(range) => location(out, &Location::Covering(range.clone())),
        Attribution::Disjoint(spans) => location(out, &Location::Disjoint(*spans)),
    }
}

pub(crate) const fn match_kind_id(kind: MatchKind) -> &'static str {
    match kind {
        MatchKind::Scalar { .. } => "scalar",
        MatchKind::StyledCompatibility { .. } => "styled_compatibility",
        MatchKind::TagPayload => "tag_payload",
        MatchKind::Emoji => "emoji",
        MatchKind::NonNfc => "non_nfc",
        MatchKind::CrLf => "crlf",
        MatchKind::Cr => "cr",
        MatchKind::HardBreak { .. } => "hard_break",
        MatchKind::LineEndWhitespace => "line_end_whitespace",
        MatchKind::OuterWhitespace => "outer_whitespace",
        MatchKind::RepeatedSpaces => "repeated_spaces",
        MatchKind::OutsideRepertoire { .. } => "outside_repertoire",
        MatchKind::UnsupportedSpelling => "unsupported_spelling",
        MatchKind::InvalidMarkSequence => "invalid_mark_sequence",
        MatchKind::ExcessiveMarks => "excessive_marks",
        MatchKind::BlankField => "blank_field",
        MatchKind::IdeographicSpaceContext => "ideographic_space_context",
        MatchKind::MixedScriptWord => "mixed_script_word",
        MatchKind::RepeatedWordBreak { .. } => "repeated_word_break",
        MatchKind::MarkAfterJoiner { .. } => "mark_after_joiner",
        MatchKind::FinalViramaNonJoiner { .. } => "final_virama_non_joiner",
        MatchKind::ViramaJoinerPair => "virama_joiner_pair",
        MatchKind::ChilluNonJoiner { .. } => "chillu_non_joiner",
        MatchKind::ViramaZeroWidthSpace { .. } => "virama_zero_width_space",
        MatchKind::OlChikiNonJoiner { .. } => "ol_chiki_non_joiner",
        MatchKind::SinhalaVowelSignNonJoiner { .. } => "sinhala_vowel_sign_non_joiner",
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
    if !edition.unicode().write_scalar_display_name(scalar, out)? {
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
    location(out, &violation.location())?;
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

/// `{"at":{...},"counts":[{"count":N,"subject":{...}},...],"diagnostic":{...},"ingress":{...},
/// "violations":{"items":[...],"total":N,"truncated":false}}`. The counts are exact and list
/// each subject with a violation, in catalogue order; `diagnostic` is present only when kept;
/// `ingress` names the input's form, in whose units every violation's location counts, so a
/// stored refusal reads alone.
pub(crate) fn refusal(
    out: &mut (impl Write + ?Sized),
    style: Style,
    refused: &Refused,
) -> fmt::Result {
    refusal_kept(out, style, refused, refused.violations().len(), true)
}

/// The experimental findings of a refusal, one per location among the kept violations:
/// `{"at":{...},"checks_not_run":["limits",...],"ingress":{...},"items":[{"edited":{"location":
/// {...},"name":"...","scalar":N}|null,"location":{...},"name":"..."|null,"reasons":[{"id":"...",
/// "reason":{...}},...],"scalar":N|null},...],"total":N,"truncated":false}`. `checks_not_run`
/// lists the checks whose bit `1 << n` (the `n`th of `Check::ALL`) is set in `checks`; `ingress`
/// names the input's form, as in the refusal record; `total` counts every violation, and each
/// reason's `id` is its catalogue ID.
pub(crate) fn findings(
    out: &mut (impl Write + ?Sized),
    style: Style,
    refused: &Refused,
    checks: u32,
) -> fmt::Result {
    out.write_str("{\"at\":")?;
    checkpoint(out, refused.at())?;
    out.write_str(",\"checks_not_run\":[")?;
    let mut first = true;
    for (n, check) in Check::ALL.iter().enumerate() {
        if checks & (1 << n) != 0 {
            if !first {
                out.write_char(',')?;
            }
            first = false;
            write!(out, "\"{}\"", check.id())?;
        }
    }
    out.write_str("],\"ingress\":")?;
    ingress(out, refused.ingress())?;
    out.write_str(",\"items\":[")?;
    let found = refused.findings(style.edition);
    for (i, finding) in found.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"edited\":")?;
        match finding.edited() {
            Some((scalar, at)) => {
                out.write_str("{\"location\":")?;
                location(out, &at)?;
                out.write_str(",\"name\":")?;
                scalar_name(out, style.edition, scalar)?;
                write!(out, ",\"scalar\":{}}}", u32::from(scalar))?;
            }
            None => out.write_str("null")?,
        }
        out.write_str(",\"location\":")?;
        location(out, &finding.location())?;
        // A scalar's name is written from the tables, with no allocation; any other name is a
        // fixed label.
        out.write_str(",\"name\":")?;
        match finding.scalar() {
            Some(scalar) => scalar_name(out, style.edition, scalar)?,
            None => match finding.name() {
                Some(name) => string(out, &name, style.ascii)?,
                None => out.write_str("null")?,
            },
        }
        out.write_str(",\"reasons\":[")?;
        for (j, why) in finding.reasons().enumerate() {
            if j > 0 {
                out.write_char(',')?;
            }
            write!(
                out,
                "{{\"id\":\"{}\",\"reason\":",
                catalogue::reason_id(why)
            )?;
            reason(out, style, why)?;
            out.write_char('}')?;
        }
        out.write_str("],\"scalar\":")?;
        match finding.scalar() {
            Some(scalar) => write!(out, "{}}}", u32::from(scalar))?,
            None => out.write_str("null}")?,
        }
    }
    write!(
        out,
        "],\"total\":{},\"truncated\":{}}}",
        refused.total(),
        refused.is_truncated()
    )
}

/// `{"before":[S,E],"replacement":"...","rule":"id","source":{...},"surviving":[S,E]|null}`.
/// `before` counts UTF-8 bytes of the pass input, `surviving` UTF-8 bytes of the accepted text,
/// and `source` the original input's units.
pub(crate) fn repair(
    out: &mut (impl Write + ?Sized),
    style: Style,
    repair: Repair<'_>,
) -> fmt::Result {
    out.write_str("{\"before\":")?;
    span_pair(out, repair.before())?;
    out.write_str(",\"replacement\":")?;
    string(out, repair.replacement(), style.ascii)?;
    write!(out, ",\"rule\":\"{}\",\"source\":", repair.rule().as_str())?;
    attribution(out, &repair.source())?;
    out.write_str(",\"surviving\":")?;
    match repair.surviving() {
        Some(range) => span_pair(out, range)?,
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
/// "format":"inspection-experimental-3","ingress":{...},"occurrences":{...},"scalars":{...}|null,
/// "scripts":[{"scalars":N,"scripts":[{"code":"Arab","name":"Arabic"},...]},...]}`. Features with
/// a zero count are left out; `scalars` is null unless the request asked for the table.
pub(crate) fn inspection(
    out: &mut (impl Write + ?Sized),
    style: Style,
    inspection: &Inspection,
) -> fmt::Result {
    inspection_kept(out, style, inspection, usize::MAX)
}

/// `{"category":"Ll","scalar":97,"script_set":N|null,"white_space":false}`: `script_set` is the
/// index of the scalar's `Script_Extensions` value in the result's `scripts`, or null for a
/// scalar that counts under no script.
fn scalar_facts(
    out: &mut (impl Write + ?Sized),
    inspection: &Inspection,
    facts: &ScalarFacts,
) -> fmt::Result {
    write!(
        out,
        "{{\"category\":\"{}\",\"scalar\":{},\"script_set\":",
        facts.category().code(),
        u32::from(facts.scalar())
    )?;
    let entry = facts.scripts().and_then(|scripts| {
        inspection
            .scripts()
            .iter()
            .position(|entry| entry.scripts() == scripts)
    });
    match entry {
        Some(index) => write!(out, "{index}")?,
        None => out.write_str("null")?,
    }
    write!(out, ",\"white_space\":{}}}", facts.is_white_space())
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
    out.write_str(",\"ingress\":")?;
    ingress(out, refused.ingress())?;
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

/// [`inspection`] keeping only the first `kept` characters, occurrences and scalar facts, each
/// list marked truncated when that leaves some out.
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
    write!(out, "],\"format\":\"{INSPECTION_FORMAT}\",\"ingress\":")?;
    ingress(out, inspection.ingress())?;
    let (occurrences, total, truncated) = prefix(inspection.occurrences(), kept);
    out.write_str(",\"occurrences\":")?;
    detail(out, occurrences, total, truncated, |out, item| {
        occurrence(out, style, item)
    })?;
    out.write_str(",\"scalars\":")?;
    match inspection.scalars() {
        Some(table) => {
            let (items, total, truncated) = prefix(table, kept);
            detail(out, items, total, truncated, |out, item| {
                scalar_facts(out, inspection, item)
            })?;
        }
        None => out.write_str("null")?,
    }
    out.write_str(",\"scripts\":[")?;
    for (i, entry) in inspection.scripts().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "{{\"scalars\":{},\"scripts\":[", entry.scalars())?;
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

/// `{"may_stand_for_character":true?,"operations":[N,...],"original":[S,E],"output":[S,E],
/// "precision":"exact","removed":"...","replacement":"...","rules":["cr@1",...]}`: one net
/// change. Ranges are UTF-8 bytes of the original and of the result; `operations` are positions
/// in the recipe. `may_stand_for_character` is present, as `true`, only for a removed control
/// that may have stood for a character (`Change::may_stand_for_character`).
pub(crate) fn change(
    out: &mut (impl Write + ?Sized),
    style: Style,
    change: &text_policy::changes::Change<'_>,
) -> fmt::Result {
    change_in(out, style, change, change.original_range())
}

/// [`change`] with `original`, its original range in the units of the input as the caller passed
/// it, such as UTF-16 code units, which the C library converts.
pub(crate) fn change_in(
    out: &mut (impl Write + ?Sized),
    style: Style,
    change: &text_policy::changes::Change<'_>,
    original: Range<usize>,
) -> fmt::Result {
    out.write_char('{')?;
    if change.may_stand_for_character() {
        out.write_str("\"may_stand_for_character\":true,")?;
    }
    out.write_str("\"operations\":[")?;
    for (i, index) in change.operations().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "{index}")?;
    }
    out.write_str("],\"original\":")?;
    span_pair(out, original)?;
    out.write_str(",\"output\":")?;
    span_pair(out, change.output_range())?;
    write!(
        out,
        ",\"precision\":\"{}\",\"removed\":",
        change.precision().id()
    )?;
    text(out, style, change.removed())?;
    out.write_str(",\"replacement\":")?;
    text(out, style, change.replacement())?;
    out.write_str(",\"rules\":[")?;
    for (i, rule) in change.rules().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "\"{}\"", rule.as_str())?;
    }
    out.write_str("]}")
}

/// `{"items":[...],"total":N,"truncated":false}`: the first `kept` net changes, in position order.
pub(crate) fn changes_kept(
    out: &mut (impl Write + ?Sized),
    style: Style,
    changes: &text_policy::changes::Changes<'_>,
    kept: usize,
) -> fmt::Result {
    out.write_str("{\"items\":[")?;
    let mut shown = 0;
    for (i, item) in changes.iter().take(kept).enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        change(out, style, &item)?;
        shown += 1;
    }
    write!(
        out,
        "],\"total\":{},\"truncated\":{}}}",
        changes.len(),
        shown < changes.len()
    )
}

/// `{"recipe":"tx-experimental-1:...","steps":[{"edits":[{"after":[S,E],"before":[S,E],
/// "replacement":"..."},...],"index":N,"operation":"remove=U+0003"},...]}`: what each operation
/// changed, in the order they ran, with ranges in the text each operation was given and made.
pub(crate) fn transform_history(
    out: &mut (impl Write + ?Sized),
    style: Style,
    history: &text_policy::transform::TransformHistory,
) -> fmt::Result {
    out.write_str("{\"recipe\":")?;
    text(out, style, &history.recipe().to_string())?;
    out.write_str(",\"steps\":[")?;
    for (i, step) in history.steps().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"edits\":[")?;
        for (j, edit) in step.edits().enumerate() {
            if j > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"after\":")?;
            span_pair(out, edit.after())?;
            out.write_str(",\"before\":")?;
            span_pair(out, edit.before())?;
            out.write_str(",\"replacement\":")?;
            text(out, style, edit.replacement())?;
            out.write_char('}')?;
        }
        write!(out, "],\"index\":{},\"operation\":", step.index())?;
        text(out, style, &step.operation().to_string())?;
        out.write_char('}')?;
    }
    out.write_str("]}")
}

/// `{"bom":null,"in_line":[...],"manual":[...],"names":[...],"operations":[...],"recipe":"...",
/// "spelled":[...],"trial":"accepted"}`: what a refusal suggests. `operations` are the ones it
/// adds, each with its recipe `step`; `in_line` gives each control replaced with a space because
/// it stands inside a line, with its `first` place in UTF-8 bytes of the text the operations run
/// over and the character it often stands for as `example`; `names` names every scalar the
/// operations select. `trial` is `nothing`, `accepted`, `refused`, `not-tried` or `unchecked`.
pub(crate) fn suggestion(
    out: &mut (impl Write + ?Sized),
    style: Style,
    suggestion: &text_policy::transform::Suggestion,
) -> fmt::Result {
    use text_policy::transform::{Manual, Operation, Selector, Trial};
    out.write_str("{\"bom\":")?;
    out.write_str(match suggestion.ingress() {
        Some(text_policy::BomMode::StripEncodedSignature) => "\"strip-encoded-signature\"",
        Some(_) => "\"text\"",
        None => "null",
    })?;
    out.write_str(",\"in_line\":[")?;
    for (i, found) in suggestion.in_line().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "{{\"count\":{},\"example\":", found.count())?;
        match found.example() {
            Some(example) => write!(out, "{}", u32::from(example))?,
            None => out.write_str("null")?,
        }
        out.write_str(",\"first\":")?;
        span_pair(out, found.first())?;
        out.write_str(",\"name\":")?;
        scalar_name(out, style.edition, found.scalar())?;
        write!(out, ",\"scalar\":{}}}", u32::from(found.scalar()))?;
    }
    out.write_str("],\"manual\":[")?;
    for (i, manual) in suggestion.manual().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        match manual {
            Manual::DirectionMarks { action } => write!(
                out,
                "{{\"action\":\"{}\",\"kind\":\"direction-marks\"}}",
                action.as_str()
            )?,
            Manual::SignatureBeforeShebang => {
                out.write_str("{\"kind\":\"signature-before-shebang\"}")?;
            }
            Manual::ByteOrderMarkInText => {
                out.write_str("{\"kind\":\"byte-order-mark-in-text\"}")?;
            }
            Manual::UnresolvedSpelling => {
                out.write_str("{\"kind\":\"unresolved-spelling\"}")?;
            }
            _ => out.write_str("{\"kind\":\"other\"}")?,
        }
    }
    out.write_str("],\"names\":[")?;
    let mut named: Vec<char> = Vec::new();
    for operation in suggestion.added() {
        if let Operation::Remove(Selector::Scalars(scalars))
        | Operation::Replace(Selector::Scalars(scalars), _) = operation
        {
            named.extend(scalars);
        }
    }
    named.sort_unstable();
    named.dedup();
    for (i, &scalar) in named.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"name\":")?;
        scalar_name(out, style.edition, scalar)?;
        write!(out, ",\"scalar\":{}}}", u32::from(scalar))?;
    }
    out.write_str("],\"operations\":[")?;
    for (i, operation) in suggestion.added().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"op\":")?;
        text(out, style, operation.name())?;
        match operation {
            Operation::Remove(selector) => {
                out.write_str(",\"selector\":")?;
                text(out, style, &selector.to_string())?;
            }
            Operation::Replace(selector, replacement) => {
                out.write_str(",\"replacement\":")?;
                text(out, style, replacement)?;
                out.write_str(",\"selector\":")?;
                text(out, style, &selector.to_string())?;
            }
            _ => {}
        }
        out.write_str(",\"step\":")?;
        text(out, style, &operation.to_string())?;
        out.write_char('}')?;
    }
    out.write_str("],\"recipe\":")?;
    match suggestion.recipe() {
        Some(recipe) => text(out, style, &recipe.to_string())?,
        None => out.write_str("null")?,
    }
    out.write_str(",\"spelled\":[")?;
    for (i, c) in suggestion.spelled().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "{}", u32::from(*c))?;
    }
    out.write_str("],\"trial\":")?;
    out.write_str(match suggestion.trial() {
        Trial::Nothing => "\"nothing\"",
        Trial::Accepted => "\"accepted\"",
        Trial::Refused(_) => "\"refused\"",
        Trial::NotTried(_) => "\"not-tried\"",
        _ => "\"unchecked\"",
    })?;
    out.write_char('}')
}
