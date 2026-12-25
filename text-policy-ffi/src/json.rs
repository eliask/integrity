//! Bounded writers for what the C library writes into a caller's buffer, and the few documents
//! it writes around the shared records.

use std::fmt::{self, Write as _};
#[cfg(feature = "experimental")]
use std::ops::Range;

#[cfg(feature = "experimental")]
use text_policy::changes::Changes;
#[cfg(feature = "experimental")]
use text_policy::check::Checked;
#[cfg(feature = "experimental")]
use text_policy::inspection::INSPECTION_FORMAT;
#[cfg(feature = "experimental")]
use text_policy::transform::TransformHistory;
use text_policy::{BomMode, Edition, LimitBounds, Policy, Unit};
#[cfg(feature = "experimental")]
use text_policy::{EncodingFailure, IngressInfo, Input, Location, OffsetUnit, SourceEncoding};

use crate::records;
#[cfg(feature = "experimental")]
use crate::records::Style;

/// Where a JSON writer puts its bytes: nowhere, only counting them, or a caller's buffer, which
/// it never writes past.
pub(crate) struct Sink<'a> {
    buf: Option<&'a mut [u8]>,
    len: usize,
}

impl<'a> Sink<'a> {
    pub(crate) const fn counter() -> Self {
        Self { buf: None, len: 0 }
    }

    pub(crate) const fn buffer(buf: &'a mut [u8]) -> Self {
        Self {
            buf: Some(buf),
            len: 0,
        }
    }

    pub(crate) const fn len(&self) -> usize {
        self.len
    }
}

impl fmt::Write for Sink<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len.checked_add(s.len()).ok_or(fmt::Error)?;
        if let Some(buf) = &mut self.buf {
            buf.get_mut(self.len..end)
                .ok_or(fmt::Error)?
                .copy_from_slice(s.as_bytes());
        }
        self.len = end;
        Ok(())
    }
}

/// `[{"digest":"...","id":"..."},...]`: the installed editions, oldest first.
pub(crate) fn editions(out: &mut Sink<'_>) -> fmt::Result {
    out.write_char('[')?;
    for (idx, edition) in Edition::installed().iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"digest\":")?;
        records::string(out, edition.digest(), false)?;
        out.write_str(",\"id\":")?;
        records::string(out, edition.id(), false)?;
        out.write_char('}')?;
    }
    out.write_char(']')
}

/// `{"error":"invalid_utf8","format":"inspection-experimental-3","ingress":{...},"location":{...}}`:
/// where an inspected input stops being well formed, in the units `ingress` names.
#[cfg(feature = "experimental")]
pub(crate) fn encoding_failure(
    out: &mut Sink<'_>,
    failure: &EncodingFailure,
    ingress: &IngressInfo,
) -> fmt::Result {
    write!(
        out,
        "{{\"error\":\"{}\",\"format\":\"{INSPECTION_FORMAT}\",\"ingress\":",
        failure.kind().id()
    )?;
    records::ingress(out, ingress)?;
    out.write_str(",\"location\":")?;
    records::location(out, &Location::Exact(failure.location()))?;
    out.write_char('}')
}

/// `{"error":"invalid_utf8","ingress":{...},"location":{...}}`: where the input of a transform or
/// cleaning stops being well formed, in the units `ingress` names.
#[cfg(feature = "experimental")]
pub(crate) fn malformed_input(
    out: &mut Sink<'_>,
    failure: &EncodingFailure,
    ingress: &IngressInfo,
) -> fmt::Result {
    write!(out, "{{\"error\":\"{}\",\"ingress\":", failure.kind().id())?;
    records::ingress(out, ingress)?;
    out.write_str(",\"location\":")?;
    records::location(out, &Location::Exact(failure.location()))?;
    out.write_char('}')
}

/// The unit an input's locations count, as the caller passed it.
#[cfg(feature = "experimental")]
#[derive(Clone, Copy)]
pub(crate) enum InputUnit {
    /// Bytes of UTF-8.
    Utf8Bytes,
    /// Bytes of UTF-16LE or UTF-16BE, two per code unit.
    Utf16Bytes,
    /// Native UTF-16 code units.
    Utf16Units,
}

#[cfg(feature = "experimental")]
impl InputUnit {
    pub(crate) const fn of(input: &Input<'_>) -> Self {
        match input {
            Input::Utf16LeBytes(_) | Input::Utf16BeBytes(_) => Self::Utf16Bytes,
            Input::Utf16Units(_) => Self::Utf16Units,
            _ => Self::Utf8Bytes,
        }
    }
}

/// Offsets into a decoded text, given as its UTF-8 bytes, in the units of the input it was decoded
/// from: `base` units of a consumed byte-order mark, then the units of the text before the offset.
/// Offsets asked for in ascending order take one pass over the text in all.
#[cfg(feature = "experimental")]
pub(crate) struct InputOffsets<'t> {
    text: &'t str,
    unit: InputUnit,
    base: usize,
    byte: usize,
    units: usize,
}

#[cfg(feature = "experimental")]
impl<'t> InputOffsets<'t> {
    pub(crate) const fn new(text: &'t str, unit: InputUnit, base: usize) -> Self {
        Self {
            text,
            unit,
            base,
            byte: 0,
            units: 0,
        }
    }

    /// The input offset of UTF-8 byte `byte` of the text, which must start a character.
    fn at(&mut self, byte: usize) -> Result<usize, fmt::Error> {
        if byte < self.byte {
            (self.byte, self.units) = (0, 0);
        }
        let piece = self.text.get(self.byte..byte).ok_or(fmt::Error)?;
        self.units += match self.unit {
            InputUnit::Utf8Bytes => piece.len(),
            InputUnit::Utf16Bytes => 2 * piece.encode_utf16().count(),
            InputUnit::Utf16Units => piece.encode_utf16().count(),
        };
        self.byte = byte;
        self.base.checked_add(self.units).ok_or(fmt::Error)
    }
}

/// The form of an inspected or transformed input, as a record's `ingress` names it: the encoding,
/// the unit its original ranges count in and the byte-order mark decoding consumed, if any.
#[cfg(feature = "experimental")]
#[derive(Clone)]
pub(crate) struct Ingress {
    pub(crate) encoding: SourceEncoding,
    pub(crate) unit: OffsetUnit,
    pub(crate) signature: Option<Range<usize>>,
}

#[cfg(feature = "experimental")]
impl Ingress {
    /// The form of `input` with no byte-order mark consumed, as inspection and a transform without
    /// a policy decode it: they read a byte-order mark as text.
    pub(crate) const fn of(input: &Input<'_>) -> Self {
        Self {
            encoding: input.encoding(),
            unit: input.offset_unit(),
            signature: None,
        }
    }

    /// The record's `ingress`, as every record writes it.
    fn write(&self, out: &mut Sink<'_>) -> fmt::Result {
        records::ingress_of(out, self.signature.clone(), self.encoding, self.unit)
    }
}

/// `{"changes":[{...},...]|null,"history":{...},"ingress":{...}}`: the net changes of a transform
/// or cleaning, each original range in the input's units by `offsets`, null for a refused
/// cleaning, the transform history, and the input's form, which names those units.
#[cfg(feature = "experimental")]
pub(crate) fn cleaning(
    out: &mut Sink<'_>,
    style: Style,
    changes: Option<&Changes<'_>>,
    mut offsets: InputOffsets<'_>,
    history: &TransformHistory,
    ingress: &Ingress,
) -> fmt::Result {
    out.write_str("{\"changes\":")?;
    match changes {
        None => out.write_str("null")?,
        Some(changes) => {
            out.write_char('[')?;
            for (i, change) in changes.iter().enumerate() {
                if i > 0 {
                    out.write_char(',')?;
                }
                let range = change.original_range();
                let original = offsets.at(range.start)?..offsets.at(range.end)?;
                records::change_in(out, style, &change, original)?;
            }
            out.write_char(']')?;
        }
    }
    out.write_str(",\"history\":")?;
    records::transform_history(out, style, history)?;
    out.write_str(",\"ingress\":")?;
    ingress.write(out)?;
    out.write_char('}')
}

/// `{"accepted":B,"changes":[{...},...],"checks_not_run":["limits",...],"ingress":{...},
/// "messages":[{"id":"...","next_step":"...","span":[S,E]|null,"text":"..."},...],
/// "text":"..."|null}`: a check, with each change's original range in the input's units by
/// `offsets`, and the input's form, which names those units.
#[cfg(feature = "experimental")]
pub(crate) fn check(
    out: &mut Sink<'_>,
    style: Style,
    checked: &Checked<'_>,
    changes: Option<&Changes<'_>>,
    mut offsets: InputOffsets<'_>,
) -> fmt::Result {
    write!(
        out,
        "{{\"accepted\":{},\"changes\":[",
        checked.is_accepted()
    )?;
    for (i, change) in changes
        .iter()
        .flat_map(|changes| changes.iter())
        .enumerate()
    {
        if i > 0 {
            out.write_char(',')?;
        }
        let range = change.original_range();
        let original = offsets.at(range.start)?..offsets.at(range.end)?;
        records::change_in(out, style, &change, original)?;
    }
    out.write_str("],\"checks_not_run\":[")?;
    for (i, check) in checked.checks_not_run().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "\"{}\"", check.id())?;
    }
    out.write_str("],\"ingress\":")?;
    records::ingress(out, checked.ingress())?;
    out.write_str(",\"messages\":[")?;
    for (i, message) in checked.messages().iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"id\":")?;
        records::text(out, style, message.id)?;
        out.write_str(",\"next_step\":")?;
        records::text(out, style, message.next_step)?;
        out.write_str(",\"span\":")?;
        match &message.span {
            Some(span) => write!(out, "[{},{}]", span.start, span.end)?,
            None => out.write_str("null")?,
        }
        out.write_str(",\"text\":")?;
        records::text(out, style, &message.text)?;
        out.write_char('}')?;
    }
    out.write_str("],\"text\":")?;
    match checked.text() {
        Some(text) => records::text(out, style, text)?,
        None => out.write_str("null")?,
    }
    out.write_char('}')
}

/// `{"actions":{...},"bom":"text","edition":"...","limits":{...},"repertoire":"any"|[...]}`: what
/// a policy is made of, in the form the bindings' builders take, with every key in sorted order.
pub(crate) fn settings(out: &mut Sink<'_>, policy: &Policy) -> fmt::Result {
    out.write_str("{\"actions\":{")?;
    // `rules()` lists the rules that reject or repair in ASCII ID order.
    for (idx, (rule, action)) in policy.rules().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        write!(out, "\"{}\":\"{}\"", rule.as_str(), action.as_str())?;
    }
    let bom = match policy.bom() {
        BomMode::Text => "text",
        BomMode::StripEncodedSignature => "strip",
        _ => return Err(fmt::Error),
    };
    write!(out, "}},\"bom\":\"{bom}\",\"edition\":")?;
    records::string(out, policy.edition().id(), false)?;
    out.write_str(",\"limits\":{")?;
    // Units in ASCII order of their IDs, as canonical JSON sorts keys.
    let mut first = true;
    for unit in [
        Unit::Bytes,
        Unit::Graphemes,
        Unit::Scalars,
        Unit::Utf16Units,
    ] {
        let LimitBounds { min, max } = policy.limit(unit);
        if min.is_none() && max.is_none() {
            continue;
        }
        if !first {
            out.write_char(',')?;
        }
        first = false;
        write!(out, "\"{}\":{{", unit.id())?;
        if let Some(max) = max {
            write!(out, "\"max\":{max}")?;
        }
        if let Some(min) = min {
            if max.is_some() {
                out.write_char(',')?;
            }
            write!(out, "\"min\":{min}")?;
        }
        out.write_char('}')?;
    }
    out.write_str("},\"repertoire\":")?;
    let rep = policy.repertoire();
    if rep.is_unrestricted() {
        out.write_str("\"any\"")?;
    } else {
        out.write_char('[')?;
        let mut first_item = true;
        if let Some(packs) = rep.pack_set() {
            // Packs in ASCII order of their IDs, as the pinned string lists them.
            let mut last: Option<&str> = None;
            for _ in 0..packs.iter().count() {
                let next = packs
                    .iter()
                    .map(|pack| pack.as_str())
                    .filter(|id| last.is_none_or(|last| *id > last))
                    .min()
                    .ok_or(fmt::Error)?;
                if !first_item {
                    out.write_char(',')?;
                }
                first_item = false;
                records::string(out, next, false)?;
                last = Some(next);
            }
        }
        for span in rep.scalar_set().iter() {
            if !first_item {
                out.write_char(',')?;
            }
            first_item = false;
            write!(out, "\"{span}\"")?;
        }
        out.write_char(']')?;
    }
    out.write_char('}')
}
