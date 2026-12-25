//! Strict ingress decoding for UTF-8, UTF-16LE, UTF-16BE, and native UTF-16 inputs.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::accounting::Accounting;
use crate::coordinates::range_of;
use crate::execution::grow_tracked_string;
use crate::location::{IngressMap, IngressMapBuildError, IngressMapBuilder, IngressTrackFail};
use crate::{
    BomMode, Exhaustion, IngressConfig, Offset, OffsetUnit, SourceEncoding, SourceId, SourceInfo,
    Span,
};

/// Encoded text input supplied to strict policy ingress.
///
/// A later release can add an encoding, so a `match` outside this crate needs a wildcard arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Input<'a> {
    Utf8Bytes(&'a [u8]),
    Str(&'a str),
    Utf16LeBytes(&'a [u8]),
    Utf16BeBytes(&'a [u8]),
    Utf16Units(&'a [u16]),
}

impl<'a> Input<'a> {
    /// Wrap raw UTF-8 bytes.
    pub const fn utf8_bytes(bytes: &'a [u8]) -> Self {
        Self::Utf8Bytes(bytes)
    }

    /// Wrap an already-validated Rust string slice.
    pub const fn str(text: &'a str) -> Self {
        Self::Str(text)
    }

    /// Wrap raw UTF-16 little-endian bytes.
    pub const fn utf16_le_bytes(bytes: &'a [u8]) -> Self {
        Self::Utf16LeBytes(bytes)
    }

    /// Wrap raw UTF-16 big-endian bytes.
    pub const fn utf16_be_bytes(bytes: &'a [u8]) -> Self {
        Self::Utf16BeBytes(bytes)
    }

    /// Wrap native-endian UTF-16 code units.
    pub const fn utf16_units(units: &'a [u16]) -> Self {
        Self::Utf16Units(units)
    }

    /// Character encoding of this input.
    pub const fn encoding(&self) -> SourceEncoding {
        match self {
            Self::Utf8Bytes(_) | Self::Str(_) => SourceEncoding::Utf8,
            Self::Utf16LeBytes(_) => SourceEncoding::Utf16Le,
            Self::Utf16BeBytes(_) => SourceEncoding::Utf16Be,
            Self::Utf16Units(_) => SourceEncoding::Utf16Native,
        }
    }

    /// Coordinate unit used by offsets and spans referencing this input.
    pub const fn offset_unit(&self) -> OffsetUnit {
        match self {
            Self::Utf8Bytes(_) | Self::Str(_) | Self::Utf16LeBytes(_) | Self::Utf16BeBytes(_) => {
                OffsetUnit::Bytes
            }
            Self::Utf16Units(_) => OffsetUnit::Utf16Units,
        }
    }

    /// Whether the input contains zero bytes or code units.
    pub const fn is_empty(&self) -> bool {
        match self {
            Self::Utf8Bytes(bytes) | Self::Utf16LeBytes(bytes) | Self::Utf16BeBytes(bytes) => {
                bytes.is_empty()
            }
            Self::Str(text) => text.is_empty(),
            Self::Utf16Units(units) => units.is_empty(),
        }
    }

    /// Metadata describing this input at `stage` with identifier `id`.
    pub(crate) const fn source_info(&self, id: SourceId) -> SourceInfo {
        SourceInfo::new(id, self.encoding(), self.offset_unit())
    }
}

impl<'a> From<&'a str> for Input<'a> {
    fn from(text: &'a str) -> Self {
        Self::Str(text)
    }
}

impl<'a> From<&'a [u8]> for Input<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        Self::Utf8Bytes(bytes)
    }
}

impl<'a, const N: usize> From<&'a [u8; N]> for Input<'a> {
    fn from(bytes: &'a [u8; N]) -> Self {
        Self::Utf8Bytes(bytes.as_slice())
    }
}

impl<'a> From<&'a [u16]> for Input<'a> {
    fn from(units: &'a [u16]) -> Self {
        Self::Utf16Units(units)
    }
}

impl<'a, const N: usize> From<&'a [u16; N]> for Input<'a> {
    fn from(units: &'a [u16; N]) -> Self {
        Self::Utf16Units(units.as_slice())
    }
}

/// Classification of a strict ingress encoding failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EncodingErrorKind {
    InvalidUtf8,
    UnpairedHighSurrogate,
    UnpairedLowSurrogate,
    OddUtf16ByteLength,
}

impl EncodingErrorKind {
    /// `invalid_utf8`, `unpaired_high_surrogate`, `unpaired_low_surrogate` or
    /// `odd_utf16_byte_length`, as records name the failure.
    pub const fn id(self) -> &'static str {
        match self {
            Self::InvalidUtf8 => "invalid_utf8",
            Self::UnpairedHighSurrogate => "unpaired_high_surrogate",
            Self::UnpairedLowSurrogate => "unpaired_low_surrogate",
            Self::OddUtf16ByteLength => "odd_utf16_byte_length",
        }
    }
}

impl fmt::Display for EncodingErrorKind {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InvalidUtf8 => "invalid UTF-8",
            Self::UnpairedHighSurrogate => "unpaired UTF-16 high surrogate",
            Self::UnpairedLowSurrogate => "unpaired UTF-16 low surrogate",
            Self::OddUtf16ByteLength => "odd UTF-16 byte length",
        })
    }
}

/// First strict encoding failure encountered in source order.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct EncodingFailure {
    span: Span,
    kind: EncodingErrorKind,
}

impl EncodingFailure {
    pub(crate) const fn new(span: Span, kind: EncodingErrorKind) -> Self {
        Self { span, kind }
    }

    pub(crate) const fn span(&self) -> Span {
        self.span
    }

    /// Where the first malformed code unit or maximal ill-formed subsequence is, in the original
    /// input's units: bytes, or UTF-16 code units for native UTF-16 input.
    pub fn location(&self) -> Range<usize> {
        range_of(self.span)
    }

    /// Classification of the encoding failure.
    pub const fn kind(&self) -> EncodingErrorKind {
        self.kind
    }
}

impl fmt::Debug for EncodingFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("EncodingFailure")
            .field("kind", &self.kind)
            .field("location", &self.location())
            .finish()
    }
}

impl fmt::Display for EncodingFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{} at [{}..{})",
            self.kind,
            self.span.start(),
            self.span.end()
        )
    }
}

impl std::error::Error for EncodingFailure {}

/// Validated, signature-normalized UTF-8 text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecodedIngress<'a> {
    text: Cow<'a, str>,
    map: IngressMap,
    consumed_signature: Option<Span>,
}

impl<'a> DecodedIngress<'a> {
    /// Consume into `(text, map, consumed_signature)`.
    pub(crate) fn into_parts(self) -> (Cow<'a, str>, IngressMap, Option<Span>) {
        (self.text, self.map, self.consumed_signature)
    }
}

/// Outcome of strict ingress decoding, keeping the exact [`Exhaustion`] of a failure.
pub(crate) enum IngressDecode<'a> {
    Decoded(DecodedIngress<'a>),
    InvalidEncoding(EncodingFailure),
    Failed(Exhaustion),
}

/// Where a leading byte-order mark that `bom` consumes is in `input`, if any. A signature
/// directly before `#!` is never consumed: the system runs a script with the interpreter it names
/// only when its first bytes are `#!`, so the policy judges such a U+FEFF as text.
pub(crate) fn consumed_signature(
    input: Input<'_>,
    bom: BomMode,
    original_id: SourceId,
) -> Option<Span> {
    if bom != BomMode::StripEncodedSignature {
        return None;
    }
    match input {
        Input::Utf8Bytes(bytes)
            if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) && bytes.get(3..5) != Some(b"#!") =>
        {
            Span::new(original_id, 0, 3)
        }
        Input::Utf16LeBytes(bytes)
            if bytes.starts_with(&[0xFF, 0xFE])
                && !before_shebang(bytes.get(2..6), Utf16Endian::Little) =>
        {
            Span::new(original_id, 0, 2)
        }
        Input::Utf16BeBytes(bytes)
            if bytes.starts_with(&[0xFE, 0xFF])
                && !before_shebang(bytes.get(2..6), Utf16Endian::Big) =>
        {
            Span::new(original_id, 0, 2)
        }
        _ => None,
    }
}

/// Decode `input`, which the caller has checked against its input cap.
pub(crate) fn decode_ingress<'a>(
    input: Input<'a>,
    config: IngressConfig,
    original_id: SourceId,
    decoded_id: SourceId,
    output_limit: u64,
    accounting: &mut Accounting<'_>,
) -> IngressDecode<'a> {
    if original_id == decoded_id {
        return IngressDecode::Failed(Exhaustion::Internal);
    }

    let orig_info = input.source_info(original_id);
    let dec_info = SourceInfo::new(decoded_id, SourceEncoding::Utf8, OffsetUnit::Bytes);
    let signature = consumed_signature(input, config.bom, original_id);

    match input {
        Input::Str(text) => decode_str(text, orig_info, dec_info),
        Input::Utf8Bytes(bytes) => decode_utf8_bytes(bytes, signature, orig_info, dec_info),
        Input::Utf16LeBytes(bytes) => decode_utf16_bytes(
            bytes,
            Utf16Endian::Little,
            signature,
            orig_info,
            dec_info,
            output_limit,
            accounting,
        ),
        Input::Utf16BeBytes(bytes) => decode_utf16_bytes(
            bytes,
            Utf16Endian::Big,
            signature,
            orig_info,
            dec_info,
            output_limit,
            accounting,
        ),
        Input::Utf16Units(units) => {
            decode_utf16_units(units, orig_info, dec_info, output_limit, accounting)
        }
    }
}

fn decode_str<'a>(text: &'a str, orig_info: SourceInfo, dec_info: SourceInfo) -> IngressDecode<'a> {
    let Ok(len) = Offset::try_from(text.len()) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    let Some(map) = IngressMap::utf8_identity(orig_info, dec_info, len) else {
        return IngressDecode::Failed(Exhaustion::Internal);
    };
    IngressDecode::Decoded(DecodedIngress {
        text: Cow::Borrowed(text),
        map,
        consumed_signature: None,
    })
}

/// Classify the maximal ill-formed UTF-8 subsequence starting at `pos` in `bytes`.
///
/// Called only after `std::str::from_utf8` fails at `err.valid_up_to() == pos`.
pub(crate) fn classify_utf8_error_at(bytes: &[u8], pos: usize) -> (usize, usize) {
    let Some(&b0) = bytes.get(pos) else {
        return (pos, pos);
    };
    let (expected_cont, second_range) = match b0 {
        0xC2..=0xDF => (1usize, 0x80u8..=0xBF),
        0xE0 => (2, 0xA0..=0xBF),
        0xE1..=0xEC | 0xEE..=0xEF => (2, 0x80..=0xBF),
        0xED => (2, 0x80..=0x9F),
        0xF0 => (3, 0x90..=0xBF),
        0xF1..=0xF3 => (3, 0x80..=0xBF),
        0xF4 => (3, 0x80..=0x8F),
        _ => return (pos, pos + 1),
    };
    for k in 1..=expected_cont {
        let cont_pos = pos + k;
        let Some(&bk) = bytes.get(cont_pos) else {
            return (pos, cont_pos);
        };
        let valid = if k == 1 {
            second_range.contains(&bk)
        } else {
            (0x80..=0xBF).contains(&bk)
        };
        if !valid {
            return (pos, cont_pos);
        }
    }
    (pos, (pos + 1).min(bytes.len()))
}

fn decode_utf8_bytes<'a>(
    bytes: &'a [u8],
    consumed_signature: Option<Span>,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
) -> IngressDecode<'a> {
    let original_id = orig_info.id();
    let full = match std::str::from_utf8(bytes) {
        Ok(full) => full,
        Err(err) => {
            let (start, end) = classify_utf8_error_at(bytes, err.valid_up_to());
            return utf8_failure(original_id, start, end);
        }
    };
    let text_start = if consumed_signature.is_some() { 3 } else { 0 };
    let Some(text) = full.get(text_start..) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    let Ok(decoded_len) = Offset::try_from(text.len()) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    let Ok(signature_len) = Offset::try_from(text_start) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    let Some(map) =
        IngressMap::utf8_with_signature(orig_info, dec_info, decoded_len, signature_len)
    else {
        return IngressDecode::Failed(Exhaustion::Internal);
    };

    IngressDecode::Decoded(DecodedIngress {
        text: Cow::Borrowed(text),
        map,
        consumed_signature,
    })
}

fn utf8_failure<'a>(original_id: SourceId, start: usize, end: usize) -> IngressDecode<'a> {
    let (Ok(start_off), Ok(end_off)) = (Offset::try_from(start), Offset::try_from(end)) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    let Some(span) = Span::new(original_id, start_off, end_off) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    IngressDecode::InvalidEncoding(EncodingFailure::new(span, EncodingErrorKind::InvalidUtf8))
}

/// Whether the two UTF-16 code units in `next` spell `#!`. A signature directly before them is
/// never consumed, as in UTF-8: the system runs a script with the interpreter it names only when
/// its first bytes are `#!`, so the policy judges such a U+FEFF as text.
fn before_shebang(next: Option<&[u8]>, endian: Utf16Endian) -> bool {
    match next {
        Some(&[a, b, c, d]) => {
            endian.decode_unit([a, b]) == u16::from(b'#')
                && endian.decode_unit([c, d]) == u16::from(b'!')
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum Utf16Endian {
    Little,
    Big,
}

impl Utf16Endian {
    const fn decode_unit(self, bytes: [u8; 2]) -> u16 {
        match self {
            Self::Little => u16::from_le_bytes(bytes),
            Self::Big => u16::from_be_bytes(bytes),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_utf16_bytes<'a>(
    bytes: &'a [u8],
    endian: Utf16Endian,
    consumed_signature: Option<Span>,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    output_limit: u64,
    accounting: &mut Accounting<'_>,
) -> IngressDecode<'a> {
    let original_id = orig_info.id();
    let (signature_len, mut pos): (Offset, usize) = if consumed_signature.is_some() {
        (2, 2)
    } else {
        (0, 0)
    };
    let mut out = String::new();
    let mut out_cap = 0usize;
    let mut map_builder: Option<IngressMapBuilder> = None;

    while pos < bytes.len() {
        let Some(b0) = bytes.get(pos).copied() else {
            break;
        };
        let Some(b1) = bytes.get(pos + 1).copied() else {
            return utf16_failure(
                original_id,
                pos,
                pos + 1,
                EncodingErrorKind::OddUtf16ByteLength,
            );
        };

        let unit = endian.decode_unit([b0, b1]);
        let builder = match map_builder.as_mut() {
            Some(builder) => builder,
            None => {
                let Some(created) = IngressMap::builder(orig_info, dec_info, signature_len) else {
                    return IngressDecode::Failed(Exhaustion::Internal);
                };
                map_builder.insert(created)
            }
        };

        if (0xDC00..=0xDFFF).contains(&unit) {
            return utf16_failure(
                original_id,
                pos,
                pos + 2,
                EncodingErrorKind::UnpairedLowSurrogate,
            );
        }

        let (ch, orig_step) = if (0xD800..=0xDBFF).contains(&unit) {
            let next_pos = pos + 2;
            let Some(lo_b0) = bytes.get(next_pos).copied() else {
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 2,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };
            let Some(lo_b1) = bytes.get(next_pos + 1).copied() else {
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 2,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };

            let lo = endian.decode_unit([lo_b0, lo_b1]);
            let Some(ch) = decode_surrogate_pair(unit, lo) else {
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 2,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };
            pos += 4;
            (ch, 4u64)
        } else {
            let Some(ch) = char::from_u32(u32::from(unit)) else {
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 2,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };
            pos += 2;
            (ch, 2u64)
        };

        if let Err(ex) = push_decoded_char(
            &mut out,
            &mut out_cap,
            builder,
            ch,
            orig_step,
            output_limit,
            accounting,
        ) {
            return IngressDecode::Failed(ex);
        }
    }

    finalize_utf16(
        out,
        map_builder,
        orig_info,
        dec_info,
        signature_len,
        consumed_signature,
    )
}

fn decode_utf16_units<'a>(
    units: &'a [u16],
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    output_limit: u64,
    accounting: &mut Accounting<'_>,
) -> IngressDecode<'a> {
    let original_id = orig_info.id();
    let mut pos = 0usize;
    let mut out = String::new();
    let mut out_cap = 0usize;
    let Some(mut builder) = IngressMap::builder(orig_info, dec_info, 0) else {
        return IngressDecode::Failed(Exhaustion::Internal);
    };

    while let Some(&unit) = units.get(pos) {
        if (0xDC00..=0xDFFF).contains(&unit) {
            return utf16_failure(
                original_id,
                pos,
                pos + 1,
                EncodingErrorKind::UnpairedLowSurrogate,
            );
        }

        let (ch, orig_step) = if (0xD800..=0xDBFF).contains(&unit) {
            let next_pos = pos + 1;
            let Some(&lo) = units.get(next_pos) else {
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 1,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };

            let Some(ch) = decode_surrogate_pair(unit, lo) else {
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 1,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };
            pos += 2;
            (ch, 2u64)
        } else {
            let Some(ch) = char::from_u32(u32::from(unit)) else {
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 1,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };
            pos += 1;
            (ch, 1u64)
        };

        if let Err(ex) = push_decoded_char(
            &mut out,
            &mut out_cap,
            &mut builder,
            ch,
            orig_step,
            output_limit,
            accounting,
        ) {
            return IngressDecode::Failed(ex);
        }
    }

    finalize_utf16(out, Some(builder), orig_info, dec_info, 0, None)
}

fn decode_surrogate_pair(hi: u16, lo: u16) -> Option<char> {
    if !(0xD800..=0xDBFF).contains(&hi) || !(0xDC00..=0xDFFF).contains(&lo) {
        return None;
    }
    let hi_bits = u32::from(hi - 0xD800);
    let lo_bits = u32::from(lo - 0xDC00);
    char::from_u32(0x10000 + ((hi_bits << 10) | lo_bits))
}

fn push_decoded_char(
    out: &mut String,
    out_cap: &mut usize,
    builder: &mut IngressMapBuilder,
    ch: char,
    orig_step: Offset,
    output_limit: u64,
    accounting: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let utf8_len = ch.len_utf8();
    let new_len = out
        .len()
        .checked_add(utf8_len)
        .ok_or(Exhaustion::OutputBytes)?;
    if u64::try_from(new_len).unwrap_or(u64::MAX) > output_limit {
        return Err(Exhaustion::OutputBytes);
    }
    if new_len > *out_cap {
        grow_tracked_string(
            out,
            out_cap,
            new_len,
            true,
            accounting.storage.as_deref_mut(),
        )
        .map_err(Accounting::map_storage_fail)?;
    }
    let dec_step = Offset::try_from(utf8_len).map_err(|_| Exhaustion::OutputBytes)?;
    builder
        .try_push_scalar_tracked(dec_step, orig_step, accounting.storage.as_deref_mut())
        .map_err(|err| match err {
            IngressTrackFail::Build(
                IngressMapBuildError::InvalidStep | IngressMapBuildError::Overflow,
            ) => Exhaustion::InputBytes,
            IngressTrackFail::Storage(sf) => Accounting::map_storage_fail(sf),
        })?;
    out.push(ch);
    Ok(())
}

fn finalize_utf16<'a>(
    out: String,
    map_builder: Option<IngressMapBuilder>,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    signature_len: Offset,
    consumed_signature: Option<Span>,
) -> IngressDecode<'a> {
    let map = match map_builder {
        Some(builder) => builder.finish(),
        None => {
            let Some(builder) = IngressMap::builder(orig_info, dec_info, signature_len) else {
                return IngressDecode::Failed(Exhaustion::Internal);
            };
            builder.finish()
        }
    };
    let text = if out.is_empty() {
        Cow::Borrowed("")
    } else {
        Cow::Owned(out)
    };
    IngressDecode::Decoded(DecodedIngress {
        text,
        map,
        consumed_signature,
    })
}

fn utf16_failure<'a>(
    original_id: SourceId,
    start: usize,
    end: usize,
    kind: EncodingErrorKind,
) -> IngressDecode<'a> {
    let (Ok(start_off), Ok(end_off)) = (Offset::try_from(start), Offset::try_from(end)) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    let Some(span) = Span::new(original_id, start_off, end_off) else {
        return IngressDecode::Failed(Exhaustion::InputBytes);
    };
    IngressDecode::InvalidEncoding(EncodingFailure::new(span, kind))
}
