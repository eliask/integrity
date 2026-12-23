//! Bounded writers for what the C library writes into a caller's buffer, and the few documents
//! it writes around the shared records.

use std::fmt::{self, Write as _};

use text_policy::inspection::INSPECTION_FORMAT;
use text_policy::{BomMode, Edition, EncodingFailure, LimitBounds, Location, Policy, Unit};

use crate::records;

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

/// A diagnostic for a caller's buffer: as much as fits is written, and all of it is counted.
pub(crate) struct Clipped<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl<'a> Clipped<'a> {
    pub(crate) const fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, len: 0 }
    }

    pub(crate) const fn len(&self) -> usize {
        self.len
    }
}

impl fmt::Write for Clipped<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if let Some(room) = self.buf.get_mut(self.len..) {
            let fits = room.len().min(s.len());
            if let (Some(to), Some(from)) = (room.get_mut(..fits), s.as_bytes().get(..fits)) {
                to.copy_from_slice(from);
            }
        }
        self.len = self.len.checked_add(s.len()).ok_or(fmt::Error)?;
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

/// `{"error":"invalid_utf8","format":"inspection-experimental-2","location":{...}}`: where an
/// inspected input stops being well formed.
pub(crate) fn encoding_failure(out: &mut Sink<'_>, failure: &EncodingFailure) -> fmt::Result {
    write!(
        out,
        "{{\"error\":\"{}\",\"format\":\"{INSPECTION_FORMAT}\",\"location\":",
        records::encoding_error_id(failure.kind())
    )?;
    records::location(out, &Location::Exact(failure.location()))?;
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
    match policy.repertoire().pack_set() {
        None => out.write_str("\"any\"")?,
        Some(packs) => {
            out.write_char('[')?;
            // Packs in ASCII order of their IDs, as the pinned string lists them.
            let mut last: Option<&str> = None;
            for idx in 0..packs.iter().count() {
                let next = packs
                    .iter()
                    .map(|pack| pack.as_str())
                    .filter(|id| last.is_none_or(|last| *id > last))
                    .min()
                    .ok_or(fmt::Error)?;
                if idx > 0 {
                    out.write_char(',')?;
                }
                records::string(out, next, false)?;
                last = Some(next);
            }
            out.write_char(']')?;
        }
    }
    out.write_char('}')
}
