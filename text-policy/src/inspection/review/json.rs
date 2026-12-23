//! The JSON form of a review, which the command, the WebAssembly bridge and the extension read.
//! Keys are in JCS order; every writer streams into a `fmt::Write`.

use std::fmt::{self, Write};
use std::ops::Range;

use super::{
    CLASSIFICATION, OddLetter, PossibleBytes, Reasons, Review, ReviewClass, ReviewLocation,
    ReviewOutcome, ReviewRequest, TagText, Verdict, WordLetters,
};
use crate::admission::Detail;
use crate::inspection::INSPECTION_FORMAT;
use crate::location::OffsetUnit;
use crate::{Edition, EncodingErrorKind, OperationError, Resource, SourceEncoding};

/// Write the JSON of one review call's result, whatever its verdict.
///
/// Every result has `classification`, `edition` (`id` and `digest`), `format`, `medium` and
/// `outcome`: `clear`, `attention`, `invalid`, `not-evaluated` or `stopped`. A completed review
/// adds `classes`, `counts`, `ingress`, `locations`, `reasons`, `rules` and `warnings`; one that
/// gave no review adds `error` and `limit`, and an invalid input `location`. Locations are in
/// the input's offset units. With `ascii`, every non-ASCII character in a string is escaped.
///
/// # Errors
///
/// The error `out` returns.
pub fn write_json(
    out: &mut (impl Write + ?Sized),
    request: &ReviewRequest,
    result: &Result<ReviewOutcome, OperationError>,
    ascii: bool,
) -> fmt::Result {
    let edition = request.edition();
    let verdict = Verdict::of(result);
    match result {
        Ok(ReviewOutcome::Complete(review)) => complete(out, review, ascii),
        Ok(ReviewOutcome::InvalidEncoding(failure)) => {
            header(out, edition)?;
            write!(
                out,
                ",\"error\":\"{}\",\"format\":\"{INSPECTION_FORMAT}\",\"limit\":null,\"location\":{{\"kind\":\"exact\",\"span\":",
                encoding_error_id(failure.kind())
            )?;
            span(out, failure.location())?;
            out.write_char('}')?;
            footer(out, request, verdict)
        }
        Err(error) => {
            header(out, edition)?;
            let (id, limit) = match *error {
                OperationError::InputTooLarge { limit, .. } => ("input_too_large", Some(limit)),
                OperationError::Capacity {
                    resource: Resource::Output,
                    limit,
                } => ("output_capacity", Some(limit)),
                OperationError::Capacity { limit, .. } => ("storage_capacity", Some(limit)),
                OperationError::AllocationFailed => ("allocation_failed", None),
                _ => ("internal", None),
            };
            write!(
                out,
                ",\"error\":\"{id}\",\"format\":\"{INSPECTION_FORMAT}\",\"limit\":"
            )?;
            match limit {
                Some(limit) => write!(out, "{limit}")?,
                None => out.write_str("null")?,
            }
            out.write_str(",\"location\":null")?;
            footer(out, request, verdict)
        }
    }
}

/// `{"classification":"review@1","edition":{...}`
fn header(out: &mut (impl Write + ?Sized), edition: Edition) -> fmt::Result {
    write!(
        out,
        "{{\"classification\":\"{CLASSIFICATION}\",\"edition\":"
    )?;
    edition_json(out, edition)
}

/// `,"medium":"...","outcome":"..."}`
fn footer(
    out: &mut (impl Write + ?Sized),
    request: &ReviewRequest,
    verdict: Verdict,
) -> fmt::Result {
    write!(
        out,
        ",\"medium\":\"{}\",\"outcome\":\"{}\"}}",
        request.medium().id(),
        verdict.id()
    )
}

fn edition_json(out: &mut (impl Write + ?Sized), edition: Edition) -> fmt::Result {
    write!(
        out,
        "{{\"digest\":\"{}\",\"id\":\"{}\"}}",
        edition.digest(),
        edition.id()
    )
}

fn complete(out: &mut (impl Write + ?Sized), review: &Review, ascii: bool) -> fmt::Result {
    out.write_str("{\"classes\":[")?;
    for (i, class) in ReviewClass::ALL.into_iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(
            out,
            "{{\"class\":{},\"id\":\"{}\",\"locations\":{},\"warning\":{}}}",
            class.number(),
            class.id(),
            review.class_count(class),
            class.is_warning()
        )?;
    }
    write!(
        out,
        "],\"classification\":\"{CLASSIFICATION}\",\"counts\":{{\"bytes\":{},\"graphemes\":{},\"scalars\":{},\"utf16_units\":{}}},\"edition\":",
        review.counts.bytes,
        review.counts.graphemes,
        review.counts.scalars,
        review.counts.utf16_units
    )?;
    edition_json(out, review.edition())?;
    write!(
        out,
        ",\"format\":\"{INSPECTION_FORMAT}\",\"ingress\":{{\"consumed_signature\":"
    )?;
    match review.ingress().consumed_signature() {
        Some(range) => span(out, range)?,
        None => out.write_str("null")?,
    }
    write!(
        out,
        ",\"encoding\":\"{}\",\"offset_unit\":\"{}\"}},\"locations\":",
        encoding_id(review.ingress().encoding()),
        offset_unit_id(review.ingress().offset_unit())
    )?;
    detail(out, review.locations(), |out, item| {
        location(out, review.edition(), item, ascii)
    })?;
    write!(
        out,
        ",\"medium\":\"{}\",\"outcome\":\"{}\",\"reasons\":[",
        review.medium().id(),
        review.outcome().id()
    )?;
    for (i, (reason, count)) in review.reason_counts().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(
            out,
            "{{\"class\":{},\"label\":\"{}\",\"locations\":{count},\"reason\":\"{}\"}}",
            reason.class().number(),
            reason.label(),
            reason.id()
        )?;
    }
    out.write_str("],\"rules\":[")?;
    let matched = review.rule_counts().filter(|&(_, count)| count > 0);
    for (i, (rule, count)) in matched.enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(
            out,
            "{{\"matches\":{count},\"rule\":\"{}\"}}",
            rule.as_str()
        )?;
    }
    write!(out, "],\"warnings\":{}}}", review.warnings())
}

/// One location: `{"class":N,"column":C,"line":L,"possible_bytes":{...}|null,"reason":"...",
/// "rules":[...],"scalars":{...},"secondary":[...],"span":[S,E],"tags":{...}|null,
/// "word":{...}|null}`.
fn location(
    out: &mut (impl Write + ?Sized),
    edition: Edition,
    location: &ReviewLocation,
    ascii: bool,
) -> fmt::Result {
    write!(
        out,
        "{{\"class\":{},\"column\":{},\"line\":{},\"possible_bytes\":",
        location.class().number(),
        location.column(),
        location.line()
    )?;
    match location.possible_bytes() {
        Some(bytes) => possible_bytes(out, bytes, ascii)?,
        None => out.write_str("null")?,
    }
    write!(
        out,
        ",\"reason\":\"{}\",\"rules\":[",
        location.reason().id()
    )?;
    for (i, rule) in location.rules().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "\"{}\"", rule.as_str())?;
    }
    out.write_str("],\"scalars\":")?;
    detail(out, location.scalars(), |out, &scalar| {
        out.write_str("{\"name\":")?;
        name(out, edition, scalar)?;
        write!(out, ",\"scalar\":{}}}", u32::from(scalar))
    })?;
    out.write_str(",\"secondary\":")?;
    reasons(out, location.secondary())?;
    out.write_str(",\"span\":")?;
    span(out, location.location())?;
    out.write_str(",\"tags\":")?;
    match location.tags() {
        Some(tags) => tag_text(out, tags, ascii)?,
        None => out.write_str("null")?,
    }
    out.write_str(",\"word\":")?;
    match location.word() {
        Some(word) => word_letters(out, edition, word)?,
        None => out.write_str("null")?,
    }
    out.write_char('}')
}

/// `{"bytes":"68 69","length":N,"text":"..."|null}`: the bytes as hex.
fn possible_bytes(
    out: &mut (impl Write + ?Sized),
    bytes: &PossibleBytes,
    ascii: bool,
) -> fmt::Result {
    out.write_str("{\"bytes\":\"")?;
    for (i, byte) in bytes.bytes().iter().enumerate() {
        if i > 0 {
            out.write_char(' ')?;
        }
        write!(out, "{byte:02x}")?;
    }
    write!(out, "\",\"length\":{},\"text\":", bytes.length())?;
    match bytes.text() {
        Some(text) => string(out, text, ascii)?,
        None => out.write_str("null")?,
    }
    out.write_char('}')
}

/// `{"length":N,"text":"...","truncated":false}`
fn tag_text(out: &mut (impl Write + ?Sized), tags: &TagText, ascii: bool) -> fmt::Result {
    write!(out, "{{\"length\":{},\"text\":", tags.length())?;
    string(out, tags.text(), ascii)?;
    write!(out, ",\"truncated\":{}}}", tags.is_truncated())
}

/// `{"majority":{"code":"Latn","name":"Latin"}|null,"odd":{"items":[{"name":"...","scalar":N,
/// "scripts":[...],"span":[S,E]}],"total":N,"truncated":false}}`
fn word_letters(
    out: &mut (impl Write + ?Sized),
    edition: Edition,
    word: &WordLetters,
) -> fmt::Result {
    out.write_str("{\"majority\":")?;
    match word.majority() {
        Some(script) => write!(
            out,
            "{{\"code\":\"{}\",\"name\":\"{}\"}}",
            script.code(),
            script.name()
        )?,
        None => out.write_str("null")?,
    }
    out.write_str(",\"odd\":")?;
    detail(out, word.odd(), |out, letter: &OddLetter| {
        out.write_str("{\"name\":")?;
        name(out, edition, letter.scalar())?;
        write!(
            out,
            ",\"scalar\":{},\"scripts\":[",
            u32::from(letter.scalar())
        )?;
        for (i, script) in letter.scripts().iter().enumerate() {
            if i > 0 {
                out.write_char(',')?;
            }
            write!(
                out,
                "{{\"code\":\"{}\",\"name\":\"{}\"}}",
                script.code(),
                script.name()
            )?;
        }
        out.write_str("],\"span\":")?;
        span(out, letter.location())?;
        out.write_char('}')
    })?;
    out.write_char('}')
}

fn reasons(out: &mut (impl Write + ?Sized), reasons: Reasons) -> fmt::Result {
    out.write_char('[')?;
    for (i, reason) in reasons.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "\"{}\"", reason.id())?;
    }
    out.write_char(']')
}

/// A scalar's Unicode name, or its category label, or null.
fn name(out: &mut (impl Write + ?Sized), edition: Edition, scalar: char) -> fmt::Result {
    match edition.unicode().scalar_display_name(scalar) {
        Some(name) => string(out, &name, true),
        None => out.write_str("null"),
    }
}

fn span(out: &mut (impl Write + ?Sized), range: Range<usize>) -> fmt::Result {
    write!(out, "[{},{}]", range.start, range.end)
}

/// `{"items":[...],"total":N,"truncated":false}`
fn detail<T>(
    out: &mut (impl Write + ?Sized),
    items: &Detail<T>,
    mut item: impl FnMut(&mut dyn Write, &T) -> fmt::Result,
) -> fmt::Result {
    out.write_str("{\"items\":[")?;
    for (i, value) in items.items().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        item(&mut AsDyn(out), value)?;
    }
    write!(
        out,
        "],\"total\":{},\"truncated\":{}}}",
        items.total(),
        items.is_truncated()
    )
}

/// Passes an `impl Write` on as `&mut dyn Write`.
struct AsDyn<'a, W: ?Sized>(&'a mut W);

impl<W: Write + ?Sized> Write for AsDyn<'_, W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.write_str(s)
    }
}

fn string(out: &mut (impl Write + ?Sized), value: &str, ascii: bool) -> fmt::Result {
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

const fn encoding_id(encoding: SourceEncoding) -> &'static str {
    match encoding {
        SourceEncoding::Utf8 => "utf-8",
        SourceEncoding::Utf16Le => "utf-16le",
        SourceEncoding::Utf16Be => "utf-16be",
        SourceEncoding::Utf16Native => "utf-16",
    }
}

const fn offset_unit_id(unit: OffsetUnit) -> &'static str {
    match unit {
        OffsetUnit::Bytes => "bytes",
        OffsetUnit::Utf16Units => "utf16_units",
    }
}

const fn encoding_error_id(kind: EncodingErrorKind) -> &'static str {
    match kind {
        EncodingErrorKind::InvalidUtf8 => "invalid_utf8",
        EncodingErrorKind::UnpairedHighSurrogate => "unpaired_high_surrogate",
        EncodingErrorKind::UnpairedLowSurrogate => "unpaired_low_surrogate",
        EncodingErrorKind::OddUtf16ByteLength => "odd_utf16_byte_length",
    }
}
