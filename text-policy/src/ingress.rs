//! Strict metered ingress decoding for UTF-8, UTF-16LE, UTF-16BE, and native UTF-16 inputs.

use std::borrow::Cow;
use std::fmt;

use bounded_unicode::Meter;

use crate::execution::{StorageAccount, StorageFail, grow_tracked_string};
use crate::location::{IngressMap, IngressMapBuildError, IngressMapBuilder, IngressTrackFail};
use crate::{
    BomMode, Budget, Exhaustion, IngressConfig, IngressMode, Offset, OffsetUnit, Resource,
    SourceEncoding, SourceId, SourceInfo, SourceStage, Span, Work,
};

/// Encoded text input supplied to strict policy ingress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub const fn source_info(&self, id: SourceId, stage: SourceStage) -> SourceInfo {
        SourceInfo::new(id, self.encoding(), self.offset_unit(), stage)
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EncodingFailure {
    span: Span,
    kind: EncodingErrorKind,
}

impl EncodingFailure {
    /// Construct an encoding failure at `span` with `kind`.
    pub const fn new(span: Span, kind: EncodingErrorKind) -> Self {
        Self { span, kind }
    }

    /// Original-coordinate span of the first failing code unit or maximal subpart.
    pub const fn span(&self) -> Span {
        self.span
    }

    /// Classification of the encoding failure.
    pub const fn kind(&self) -> EncodingErrorKind {
        self.kind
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

/// Validated, signature-normalized UTF-8 text and its ingress provenance map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedIngress<'a> {
    text: Cow<'a, str>,
    map: IngressMap,
    consumed_signature: Option<Span>,
}

impl<'a> DecodedIngress<'a> {
    /// Decoded UTF-8 text after any consumed encoded signature.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Correspondence map between original input coordinates and decoded UTF-8 bytes.
    pub const fn map(&self) -> &IngressMap {
        &self.map
    }

    /// Original-coordinate span of a consumed leading byte-order mark, if any.
    pub const fn consumed_signature(&self) -> Option<Span> {
        self.consumed_signature
    }

    /// Consume into `(text, map, consumed_signature)`.
    pub fn into_parts(self) -> (Cow<'a, str>, IngressMap, Option<Span>) {
        (self.text, self.map, self.consumed_signature)
    }
}

/// Outcome of strict metered ingress decoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IngressDecode<'a> {
    Decoded(DecodedIngress<'a>),
    InvalidEncoding(EncodingFailure),
    Incomplete(Resource),
}

/// Decode `input` strictly under `config` using `budget` limits and distinct `original_id` /
/// `decoded_id` source identifiers.
pub fn decode_ingress<'a>(
    input: Input<'a>,
    config: IngressConfig,
    original_id: SourceId,
    decoded_id: SourceId,
    budget: Budget,
) -> IngressDecode<'a> {
    let mut work = Work::new(budget.work());
    let input_limit = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
    let output_limit = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);
    decode_ingress_with_accounting(
        input,
        config,
        original_id,
        decoded_id,
        input_limit,
        output_limit,
        &mut work,
    )
}

/// Decode `input` strictly under `config` using explicit `input_limit`, `output_limit`, and
/// caller-supplied [`Meter`] work meter.
///
/// `original_id` and `decoded_id` must be distinct [`SourceId`]s.
pub fn decode_ingress_with_accounting<'a, M: Meter + ?Sized>(
    input: Input<'a>,
    config: IngressConfig,
    original_id: SourceId,
    decoded_id: SourceId,
    input_limit: usize,
    output_limit: usize,
    accounting: &mut M,
) -> IngressDecode<'a> {
    let mut sink = MeterOnlySink(accounting);
    decode_ingress_impl(
        input,
        config,
        original_id,
        decoded_id,
        input_limit,
        output_limit,
        &mut sink,
    )
}

pub(crate) fn decode_ingress_tracked<'a>(
    input: Input<'a>,
    config: IngressConfig,
    original_id: SourceId,
    decoded_id: SourceId,
    input_limit: usize,
    output_limit: usize,
    work: &mut Work<'_>,
) -> IngressDecode<'a> {
    let mut sink = WorkSink(work);
    decode_ingress_impl(
        input,
        config,
        original_id,
        decoded_id,
        input_limit,
        output_limit,
        &mut sink,
    )
}

trait IngressSink {
    fn charge_unit(&mut self) -> Result<(), ()>;
    fn storage(&mut self) -> Option<&mut StorageAccount>;
    fn note_storage_fail(&mut self, fail: StorageFail);
}

struct MeterOnlySink<'a, M: Meter + ?Sized>(&'a mut M);

impl<M: Meter + ?Sized> IngressSink for MeterOnlySink<'_, M> {
    fn charge_unit(&mut self) -> Result<(), ()> {
        self.0.charge(1).map_err(|_| ())
    }

    fn storage(&mut self) -> Option<&mut StorageAccount> {
        None
    }

    fn note_storage_fail(&mut self, _fail: StorageFail) {}
}

struct WorkSink<'a, 'w>(&'a mut Work<'w>);

impl IngressSink for WorkSink<'_, '_> {
    fn charge_unit(&mut self) -> Result<(), ()> {
        self.0.charge(1).map_err(|_| ())
    }

    fn storage(&mut self) -> Option<&mut StorageAccount> {
        self.0.mandatory_storage.as_deref_mut()
    }

    fn note_storage_fail(&mut self, fail: StorageFail) {
        self.0.exhaustion_override = Some(match fail {
            StorageFail::WorkingStorage => Exhaustion::WorkingStorage,
            StorageFail::AllocationFailed => Exhaustion::AllocationFailed,
        });
    }
}

fn decode_ingress_impl<'a, S: IngressSink + ?Sized>(
    input: Input<'a>,
    config: IngressConfig,
    original_id: SourceId,
    decoded_id: SourceId,
    input_limit: usize,
    output_limit: usize,
    accounting: &mut S,
) -> IngressDecode<'a> {
    match config.mode {
        IngressMode::Strict => {}
    }
    if original_id == decoded_id {
        return IngressDecode::Incomplete(Resource::Work);
    }

    let orig_info = input.source_info(original_id, SourceStage::Original);
    let dec_info = SourceInfo::new(
        decoded_id,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );

    match input {
        Input::Str(text) => decode_str(text, orig_info, dec_info, input_limit, accounting),
        Input::Utf8Bytes(bytes) => decode_utf8_bytes(
            bytes,
            config.bom,
            orig_info,
            dec_info,
            input_limit,
            accounting,
        ),
        Input::Utf16LeBytes(bytes) => decode_utf16_bytes(
            bytes,
            Utf16Endian::Little,
            config.bom,
            orig_info,
            dec_info,
            input_limit,
            output_limit,
            accounting,
        ),
        Input::Utf16BeBytes(bytes) => decode_utf16_bytes(
            bytes,
            Utf16Endian::Big,
            config.bom,
            orig_info,
            dec_info,
            input_limit,
            output_limit,
            accounting,
        ),
        Input::Utf16Units(units) => decode_utf16_units(
            units,
            orig_info,
            dec_info,
            input_limit,
            output_limit,
            accounting,
        ),
    }
}

fn decode_str<'a, S: IngressSink + ?Sized>(
    text: &'a str,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    input_limit: usize,
    accounting: &mut S,
) -> IngressDecode<'a> {
    if text.len() > input_limit {
        return IngressDecode::Incomplete(Resource::InputBytes);
    }
    if !text.is_empty() && accounting.charge_unit().is_err() {
        return IngressDecode::Incomplete(Resource::Work);
    }
    let Ok(len) = Offset::try_from(text.len()) else {
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    let Some(map) = IngressMap::utf8_identity(orig_info, dec_info, len) else {
        return IngressDecode::Incomplete(Resource::Work);
    };
    IngressDecode::Decoded(DecodedIngress {
        text: Cow::Borrowed(text),
        map,
        consumed_signature: None,
    })
}

fn decode_utf8_bytes<'a, S: IngressSink + ?Sized>(
    bytes: &'a [u8],
    bom: BomMode,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    input_limit: usize,
    accounting: &mut S,
) -> IngressDecode<'a> {
    let original_id = orig_info.id();
    let mut pos = 0usize;
    let mut text_start = 0usize;
    let mut consumed_signature: Option<Span> = None;

    while let Some(&b0) = bytes.get(pos) {
        if pos >= input_limit {
            return IngressDecode::Incomplete(Resource::InputBytes);
        }
        if accounting.charge_unit().is_err() {
            return IngressDecode::Incomplete(Resource::Work);
        }

        let (expected_cont, second_range) = match b0 {
            0x00..=0x7F => {
                pos += 1;
                continue;
            }
            0xC2..=0xDF => (1usize, 0x80u8..=0xBF),
            0xE0 => (2, 0xA0..=0xBF),
            0xE1..=0xEC | 0xEE..=0xEF => (2, 0x80..=0xBF),
            0xED => (2, 0x80..=0x9F),
            0xF0 => (3, 0x90..=0xBF),
            0xF1..=0xF3 => (3, 0x80..=0xBF),
            0xF4 => (3, 0x80..=0x8F),
            _ => {
                return utf8_failure(original_id, pos, pos + 1);
            }
        };

        for k in 1..=expected_cont {
            let cont_pos = pos + k;
            let Some(&bk) = bytes.get(cont_pos) else {
                return utf8_failure(original_id, pos, cont_pos);
            };
            if cont_pos >= input_limit {
                return IngressDecode::Incomplete(Resource::InputBytes);
            }
            if accounting.charge_unit().is_err() {
                return IngressDecode::Incomplete(Resource::Work);
            }

            let valid = if k == 1 {
                second_range.contains(&bk)
            } else {
                (0x80..=0xBF).contains(&bk)
            };
            if !valid {
                return utf8_failure(original_id, pos, cont_pos);
            }
        }

        let next_pos = pos + 1 + expected_cont;
        if pos == 0
            && bom == BomMode::StripEncodedSignature
            && bytes.get(0..3) == Some(&[0xEF, 0xBB, 0xBF])
        {
            text_start = 3;
            consumed_signature = Span::new(original_id, 0, 3);
        }
        pos = next_pos;
    }

    let Some(tail) = bytes.get(text_start..) else {
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    let Ok(text) = std::str::from_utf8(tail) else {
        return utf8_failure(original_id, text_start, bytes.len());
    };
    let Ok(decoded_len) = Offset::try_from(text.len()) else {
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    let Ok(signature_len) = Offset::try_from(text_start) else {
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    let Some(map) =
        IngressMap::utf8_with_signature(orig_info, dec_info, decoded_len, signature_len)
    else {
        return IngressDecode::Incomplete(Resource::Work);
    };

    IngressDecode::Decoded(DecodedIngress {
        text: Cow::Borrowed(text),
        map,
        consumed_signature,
    })
}

fn utf8_failure<'a>(original_id: SourceId, start: usize, end: usize) -> IngressDecode<'a> {
    let (Ok(start_off), Ok(end_off)) = (Offset::try_from(start), Offset::try_from(end)) else {
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    let Some(span) = Span::new(original_id, start_off, end_off) else {
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    IngressDecode::InvalidEncoding(EncodingFailure::new(span, EncodingErrorKind::InvalidUtf8))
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

fn decode_utf16_bytes<'a, S: IngressSink + ?Sized>(
    bytes: &'a [u8],
    endian: Utf16Endian,
    bom: BomMode,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    input_limit: usize,
    output_limit: usize,
    accounting: &mut S,
) -> IngressDecode<'a> {
    let original_id = orig_info.id();
    let mut pos = 0usize;
    let mut signature_len: Offset = 0;
    let mut consumed_signature: Option<Span> = None;
    let mut out = String::new();
    let mut out_cap = 0usize;
    let mut map_builder: Option<IngressMapBuilder> = None;

    while pos < bytes.len() {
        let Some(b0) = bytes.get(pos).copied() else {
            break;
        };
        let Some(b1) = bytes.get(pos + 1).copied() else {
            if pos >= input_limit {
                return IngressDecode::Incomplete(Resource::InputBytes);
            }
            if accounting.charge_unit().is_err() {
                return IngressDecode::Incomplete(Resource::Work);
            }
            return utf16_failure(
                original_id,
                pos,
                pos + 1,
                EncodingErrorKind::OddUtf16ByteLength,
            );
        };

        let Some(unit_end) = pos.checked_add(2) else {
            return IngressDecode::Incomplete(Resource::InputBytes);
        };
        if unit_end > input_limit {
            return IngressDecode::Incomplete(Resource::InputBytes);
        }
        if accounting.charge_unit().is_err() {
            return IngressDecode::Incomplete(Resource::Work);
        }

        let unit = endian.decode_unit([b0, b1]);
        if pos == 0 && bom == BomMode::StripEncodedSignature && unit == 0xFEFF {
            consumed_signature = Span::new(original_id, 0, 2);
            signature_len = 2;
            pos = 2;
            continue;
        }

        let builder = match map_builder.as_mut() {
            Some(builder) => builder,
            None => {
                let Some(created) =
                    IngressMap::builder(orig_info.clone(), dec_info.clone(), signature_len)
                else {
                    return IngressDecode::Incomplete(Resource::Work);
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
                if next_pos >= input_limit {
                    return IngressDecode::Incomplete(Resource::InputBytes);
                }
                if accounting.charge_unit().is_err() {
                    return IngressDecode::Incomplete(Resource::Work);
                }
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 2,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };
            let Some(pair_end) = next_pos.checked_add(2) else {
                return IngressDecode::Incomplete(Resource::InputBytes);
            };
            if pair_end > input_limit {
                return IngressDecode::Incomplete(Resource::InputBytes);
            }
            if accounting.charge_unit().is_err() {
                return IngressDecode::Incomplete(Resource::Work);
            }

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

        if let Err(resource) = push_decoded_char(
            &mut out,
            &mut out_cap,
            builder,
            ch,
            orig_step,
            output_limit,
            accounting,
        ) {
            return IngressDecode::Incomplete(resource);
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

fn decode_utf16_units<'a, S: IngressSink + ?Sized>(
    units: &'a [u16],
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    input_limit: usize,
    output_limit: usize,
    accounting: &mut S,
) -> IngressDecode<'a> {
    let original_id = orig_info.id();
    let mut pos = 0usize;
    let mut out = String::new();
    let mut out_cap = 0usize;
    let Some(mut builder) = IngressMap::builder(orig_info.clone(), dec_info.clone(), 0) else {
        return IngressDecode::Incomplete(Resource::Work);
    };

    while let Some(&unit) = units.get(pos) {
        let Some(unit_bytes_end) = pos.checked_add(1).and_then(|n| n.checked_mul(2)) else {
            return IngressDecode::Incomplete(Resource::InputBytes);
        };
        if unit_bytes_end > input_limit {
            return IngressDecode::Incomplete(Resource::InputBytes);
        }
        if accounting.charge_unit().is_err() {
            return IngressDecode::Incomplete(Resource::Work);
        }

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
            let Some(pair_bytes_end) = next_pos.checked_add(1).and_then(|n| n.checked_mul(2))
            else {
                return IngressDecode::Incomplete(Resource::InputBytes);
            };
            if pair_bytes_end > input_limit {
                return IngressDecode::Incomplete(Resource::InputBytes);
            }
            if accounting.charge_unit().is_err() {
                return IngressDecode::Incomplete(Resource::Work);
            }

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

        if let Err(resource) = push_decoded_char(
            &mut out,
            &mut out_cap,
            &mut builder,
            ch,
            orig_step,
            output_limit,
            accounting,
        ) {
            return IngressDecode::Incomplete(resource);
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

fn push_decoded_char<S: IngressSink + ?Sized>(
    out: &mut String,
    out_cap: &mut usize,
    builder: &mut IngressMapBuilder,
    ch: char,
    orig_step: Offset,
    output_limit: usize,
    accounting: &mut S,
) -> Result<(), Resource> {
    let utf8_len = ch.len_utf8();
    let Some(new_len) = out.len().checked_add(utf8_len) else {
        return Err(Resource::OutputBytes);
    };
    if new_len > output_limit {
        return Err(Resource::OutputBytes);
    }
    if new_len > *out_cap
        && let Err(sf) = grow_tracked_string(out, out_cap, new_len, true, accounting.storage())
    {
        accounting.note_storage_fail(sf);
        return Err(Resource::OutputBytes);
    }
    let dec_step = Offset::try_from(utf8_len).map_err(|_| Resource::OutputBytes)?;
    builder
        .try_push_scalar_tracked(dec_step, orig_step, accounting.storage())
        .map_err(|err| match err {
            IngressTrackFail::Build(IngressMapBuildError::AllocationFailed) => {
                accounting.note_storage_fail(StorageFail::AllocationFailed);
                Resource::OutputBytes
            }
            IngressTrackFail::Build(
                IngressMapBuildError::InvalidStep | IngressMapBuildError::Overflow,
            ) => Resource::InputBytes,
            IngressTrackFail::Storage(sf) => {
                accounting.note_storage_fail(sf);
                Resource::Work
            }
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
                return IngressDecode::Incomplete(Resource::Work);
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
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    let Some(span) = Span::new(original_id, start_off, end_off) else {
        return IngressDecode::Incomplete(Resource::InputBytes);
    };
    IngressDecode::InvalidEncoding(EncodingFailure::new(span, kind))
}
