//! The JSON form of a review, which the command, the WebAssembly bridge and the extension read.
//! Keys are in JCS order; every writer streams into a `fmt::Write`.

use std::fmt::{self, Write};
use std::ops::Range;

use super::{
    CLASSIFICATION, LayoutConvention, OddLetter, PossibleBytes, Reasons, Review, ReviewClass,
    ReviewLocation, ReviewOutcome, ReviewRequest, TagText, Verdict, WordLetters,
};
use crate::admission::{Detail, IngressInfo};
use crate::describe::ScalarNameCache;
use crate::inspection::INSPECTION_FORMAT;
use crate::{Edition, OperationError, Resource};

/// Write the JSON of one review call's result, whatever its verdict.
///
/// Every result has `classification`, `edition` (`id` and `digest`), `format`, `medium` and
/// `outcome`: `clear`, `attention`, `invalid`, `not-evaluated` or `stopped`. A completed review
/// adds `classes`, `counts`, `ingress`, `layout_conventions`, `locations`, `reasons`, `rules` and
/// `warnings`; one that gave no review adds `error` and `limit`, and an invalid input `ingress`
/// and `location`. Locations are in the input's offset units. With `ascii`, every non-ASCII
/// character in a string is escaped.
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
        Ok(ReviewOutcome::InvalidEncoding(failure, ingress)) => {
            header(out, edition)?;
            write!(
                out,
                ",\"error\":\"{}\",\"format\":\"{INSPECTION_FORMAT}\",\"ingress\":",
                failure.kind().id()
            )?;
            ingress_json(out, ingress)?;
            out.write_str(",\"limit\":null,\"location\":{\"kind\":\"exact\",\"span\":")?;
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

fn ingress_json(out: &mut (impl Write + ?Sized), ingress: &IngressInfo) -> fmt::Result {
    out.write_str("{\"consumed_signature\":")?;
    match ingress.consumed_signature() {
        Some(range) => span(out, range)?,
        None => out.write_str("null")?,
    }
    write!(
        out,
        ",\"encoding\":\"{}\",\"offset_unit\":\"{}\"}}",
        ingress.encoding().id(),
        ingress.offset_unit().id()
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
    let items: Vec<&ReviewLocation> = review.locations().items().iter().collect();
    complete_locations(out, review, &items, ascii)
}

/// Write the JSON of a completed [`Review`] keeping only its first `kept` locations, sorted in
/// position order, without cloning the review or its locations.
///
/// # Errors
///
/// The error `out` returns.
pub fn write_complete_json_in_position_order(
    out: &mut (impl Write + ?Sized),
    review: &Review,
    kept: usize,
    ascii: bool,
) -> fmt::Result {
    let items = review.locations().items();
    let slice = items.get(..kept).unwrap_or(items);
    if slice.is_empty() {
        return complete_locations(out, review, &[], ascii);
    }
    if let [only] = slice {
        return complete_locations(out, review, &[only], ascii);
    }
    let mut ordered: Vec<&ReviewLocation> = slice.iter().collect();
    ordered.sort_by_key(|location| {
        let range = location.location();
        (range.start, range.end)
    });
    complete_locations(out, review, &ordered, ascii)
}

fn complete_locations(
    out: &mut (impl Write + ?Sized),
    review: &Review,
    items: &[&ReviewLocation],
    ascii: bool,
) -> fmt::Result {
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
    write!(out, ",\"format\":\"{INSPECTION_FORMAT}\",\"ingress\":")?;
    ingress_json(out, review.ingress())?;
    out.write_str(",\"layout_conventions\":[")?;
    for (i, conv) in review.layout_conventions().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        layout_convention(out, conv)?;
    }
    out.write_char(']')?;
    let total = review.locations().total();
    let truncated = u64::try_from(items.len()).map_or(true, |n| n < total);
    let mut name_cache = ScalarNameCache::new(review.edition());
    out.write_str(",\"locations\":{\"items\":[")?;
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        location(out, &mut name_cache, item, ascii)?;
    }
    write!(out, "],\"total\":{total},\"truncated\":{truncated}}}")?;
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

/// `{"departures":{...},"kind":"...","label":"...","locations":N,"matching_lines":M,
/// "reason":"...","total_lines":L,"uniform":B}` in JCS key order.
fn layout_convention(out: &mut (impl Write + ?Sized), conv: &LayoutConvention) -> fmt::Result {
    let dep = conv.departures();
    out.write_str("{\"departures\":{\"items\":[")?;
    for (i, range) in dep.items().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(
            out,
            "{{\"end_line\":{},\"start_line\":{}}}",
            range.end_line(),
            range.start_line()
        )?;
    }
    write!(
        out,
        "],\"total\":{},\"truncated\":{}}},\"kind\":\"{}\",\"label\":\"{}\",\"locations\":{},\"matching_lines\":{},\"reason\":\"{}\",\"total_lines\":{},\"uniform\":{}}}",
        dep.total(),
        dep.is_truncated(),
        conv.kind().id(),
        conv.kind().label(),
        conv.locations(),
        conv.matching_lines(),
        conv.reason().id(),
        conv.total_lines(),
        conv.is_uniform()
    )
}

/// One location: `{"class":N,"code_page_readings":{...}|null,"column":C,"line":L,
/// "possible_bytes":{...}|null,"reason":"...","rules":[...],"scalars":{...},"secondary":[...],
/// "span":[S,E],"tags":{...}|null,"word":{...}|null}`.
fn location(
    out: &mut (impl Write + ?Sized),
    name_cache: &mut ScalarNameCache,
    location: &ReviewLocation,
    ascii: bool,
) -> fmt::Result {
    write!(
        out,
        "{{\"class\":{},\"code_page_readings\":",
        location.class().number()
    )?;
    match location.code_page_readings() {
        Some(readings) => {
            out.write_str("{\"cp850\":")?;
            scalar_option(out, name_cache, readings.cp850())?;
            out.write_str(",\"windows_1252\":")?;
            scalar_option(out, name_cache, readings.windows_1252())?;
            out.write_char('}')?;
        }
        None => out.write_str("null")?,
    }
    write!(
        out,
        ",\"column\":{},\"line\":{},\"possible_bytes\":",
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
        name(out, name_cache, scalar)?;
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
        Some(word) => word_letters(out, name_cache, word)?,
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
    name_cache: &mut ScalarNameCache,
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
        name(out, name_cache, letter.scalar())?;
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

/// A `fmt::Write` adapter that JSON-escapes every scalar written as ASCII (`write_report_string`
/// with `ascii = true`) without allocating.
struct JsonAsciiBody<'a, W: ?Sized> {
    out: &'a mut W,
    opened: bool,
}

impl<W: Write + ?Sized> Write for JsonAsciiBody<'_, W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if !self.opened {
            self.out.write_char('"')?;
            self.opened = true;
        }
        let mut safe_start = 0usize;
        for (idx, c) in s.char_indices() {
            if c.is_ascii() && (0x20..=0x7E).contains(&(c as u8)) && c != '"' && c != '\\' {
                continue;
            }
            if let Some(prefix) = s.get(safe_start..idx)
                && !prefix.is_empty()
            {
                self.out.write_str(prefix)?;
            }
            match c {
                '"' => self.out.write_str("\\\"")?,
                '\\' => self.out.write_str("\\\\")?,
                '\x08' => self.out.write_str("\\b")?,
                '\t' => self.out.write_str("\\t")?,
                '\n' => self.out.write_str("\\n")?,
                '\x0C' => self.out.write_str("\\f")?,
                '\r' => self.out.write_str("\\r")?,
                '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}' => {
                    write!(self.out, "\\u{:04x}", u32::from(c))?
                }
                _ => {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        write!(self.out, "\\u{unit:04x}")?;
                    }
                }
            }
            safe_start = idx + c.len_utf8();
        }
        if let Some(tail) = s.get(safe_start..)
            && !tail.is_empty()
        {
            self.out.write_str(tail)?;
        }
        Ok(())
    }
}

/// A scalar's Unicode name, or its category label, or null, cached per distinct scalar.
fn name(
    out: &mut (impl Write + ?Sized),
    name_cache: &mut ScalarNameCache,
    scalar: char,
) -> fmt::Result {
    name_cache.with_display_name(scalar, |opt| match opt {
        Some(display) => {
            let mut writer = JsonAsciiBody { out, opened: false };
            writer.write_str(display)?;
            if !writer.opened {
                writer.out.write_char('"')?;
            }
            writer.out.write_char('"')
        }
        None => out.write_str("null"),
    })
}

fn scalar_option(
    out: &mut (impl Write + ?Sized),
    name_cache: &mut ScalarNameCache,
    scalar: Option<char>,
) -> fmt::Result {
    match scalar {
        Some(scalar) => {
            out.write_str("{\"name\":")?;
            name(out, name_cache, scalar)?;
            write!(out, ",\"scalar\":{}}}", u32::from(scalar))
        }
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
    crate::json::write_report_string(out, value, ascii)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic, clippy::unwrap_used)]

    use super::string;

    #[test]
    fn strings_escape_del_and_the_c1_controls_as_well_as_c0() {
        for ascii in [false, true] {
            let mut out = String::new();
            string(&mut out, "a\u{1B}\u{7F}\u{85}\u{9B}b", ascii).unwrap();
            assert_eq!(out, "\"a\\u001b\\u007f\\u0085\\u009bb\"");
        }
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "anatomy",
        feature = "emoji-data",
        feature = "ivd-data"
    ))]
    #[test]
    fn complete_json_in_position_order_matches_cloned_path() {
        use super::{write_complete_json_in_position_order, write_json};
        use crate::inspection::review::{Medium, ReviewOutcome, ReviewRequest, review};
        use crate::{Edition, Input, Options};

        let request = ReviewRequest::new(Edition::U18_0_2026, Medium::File).unwrap();
        let input = "a\u{200B}b\u{0007}c\u{202E}d\u{00A0}e\u{FFFD}f\u{0085}g";
        let ReviewOutcome::Complete(rev) =
            review(Input::str(input), &request, &Options::for_max_input(1024)).unwrap()
        else {
            panic!("expected complete review");
        };
        for kept in [0usize, 1, 2, 100] {
            for ascii in [false, true] {
                let mut direct = String::new();
                write_complete_json_in_position_order(&mut direct, &rev, kept, ascii).unwrap();
                let mut cloned = String::new();
                let outcome = Ok(ReviewOutcome::Complete(
                    rev.truncated(kept).in_position_order(),
                ));
                write_json(&mut cloned, &request, &outcome, ascii).unwrap();
                assert_eq!(direct, cloned, "kept={kept} ascii={ascii}");
            }
        }
    }
}
