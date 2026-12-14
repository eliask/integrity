//! Strict metered ingress decoding for UTF-8, UTF-16LE, UTF-16BE, and native UTF-16 inputs.

use std::borrow::Cow;
use std::fmt;

use bounded_unicode::Meter;

use crate::accounting::{Accounting, WorkMeter};
use crate::execution::{StorageAccount, grow_tracked_string};
use crate::location::{IngressMap, IngressMapBuildError, IngressMapBuilder, IngressTrackFail};
use crate::{
    BomMode, Budget, Exhaustion, IngressConfig, IngressMode, Offset, OffsetUnit, Resource,
    SourceEncoding, SourceId, SourceInfo, SourceStage, Span,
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

/// Outcome of internal tracked strict ingress decoding preserving exact [`Exhaustion`].
pub(crate) enum TrackedIngressDecode<'a> {
    Decoded(DecodedIngress<'a>),
    InvalidEncoding(EncodingFailure),
    Incomplete(Exhaustion),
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
    let mut work = WorkMeter::with_cancel(budget.work(), None);
    let mut sink = MeterOnlySink(&mut work);
    map_public_decode(decode_ingress_impl(
        input,
        config,
        original_id,
        decoded_id,
        budget.input_bytes(),
        budget.output_bytes(),
        &mut sink,
    ))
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
    map_public_decode(decode_ingress_impl(
        input,
        config,
        original_id,
        decoded_id,
        u64::try_from(input_limit).unwrap_or(u64::MAX),
        u64::try_from(output_limit).unwrap_or(u64::MAX),
        &mut sink,
    ))
}

pub(crate) fn decode_ingress_tracked<'a>(
    input: Input<'a>,
    config: IngressConfig,
    original_id: SourceId,
    decoded_id: SourceId,
    input_limit: u64,
    output_limit: u64,
    acct: &mut Accounting<'_>,
) -> TrackedIngressDecode<'a> {
    let mut sink = AccountingSink(acct);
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

fn map_public_decode(res: TrackedIngressDecode<'_>) -> IngressDecode<'_> {
    match res {
        TrackedIngressDecode::Decoded(d) => IngressDecode::Decoded(d),
        TrackedIngressDecode::InvalidEncoding(f) => IngressDecode::InvalidEncoding(f),
        TrackedIngressDecode::Incomplete(ex) => IngressDecode::Incomplete(match ex {
            Exhaustion::InputBytes => Resource::InputBytes,
            Exhaustion::OutputBytes => Resource::OutputBytes,
            _ => Resource::Work,
        }),
    }
}

trait IngressSink {
    fn charge_unit(&mut self) -> Result<(), Exhaustion>;
    fn storage(&mut self) -> Option<&mut StorageAccount>;
}

struct MeterOnlySink<'a, M: Meter + ?Sized>(&'a mut M);

impl<M: Meter + ?Sized> IngressSink for MeterOnlySink<'_, M> {
    fn charge_unit(&mut self) -> Result<(), Exhaustion> {
        self.0.charge(1).map_err(|_| Exhaustion::Work)
    }

    fn storage(&mut self) -> Option<&mut StorageAccount> {
        None
    }
}

struct AccountingSink<'a, 'b>(&'a mut Accounting<'b>);

impl IngressSink for AccountingSink<'_, '_> {
    fn charge_unit(&mut self) -> Result<(), Exhaustion> {
        self.0.work.charge_u64(1)
    }

    fn storage(&mut self) -> Option<&mut StorageAccount> {
        self.0.storage.as_deref_mut()
    }
}

fn decode_ingress_impl<'a, S: IngressSink + ?Sized>(
    input: Input<'a>,
    config: IngressConfig,
    original_id: SourceId,
    decoded_id: SourceId,
    input_limit: u64,
    output_limit: u64,
    accounting: &mut S,
) -> TrackedIngressDecode<'a> {
    match config.mode {
        IngressMode::Strict => {}
    }
    if original_id == decoded_id {
        return TrackedIngressDecode::Incomplete(Exhaustion::Internal);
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
    input_limit: u64,
    accounting: &mut S,
) -> TrackedIngressDecode<'a> {
    let text_len = u64::try_from(text.len()).unwrap_or(u64::MAX);
    if text_len > input_limit {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    }
    if !text.is_empty()
        && let Err(ex) = accounting.charge_unit()
    {
        return TrackedIngressDecode::Incomplete(ex);
    }
    let Ok(len) = Offset::try_from(text.len()) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    let Some(map) = IngressMap::utf8_identity(orig_info, dec_info, len) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::Internal);
    };
    TrackedIngressDecode::Decoded(DecodedIngress {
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
    input_limit: u64,
    accounting: &mut S,
) -> TrackedIngressDecode<'a> {
    let original_id = orig_info.id();
    let mut pos = 0usize;
    let mut text_start = 0usize;
    let mut consumed_signature: Option<Span> = None;

    while let Some(&b0) = bytes.get(pos) {
        if u64::try_from(pos).unwrap_or(u64::MAX) >= input_limit {
            return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
        }
        if let Err(ex) = accounting.charge_unit() {
            return TrackedIngressDecode::Incomplete(ex);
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
            if u64::try_from(cont_pos).unwrap_or(u64::MAX) >= input_limit {
                return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
            }
            if let Err(ex) = accounting.charge_unit() {
                return TrackedIngressDecode::Incomplete(ex);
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
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    let Ok(text) = std::str::from_utf8(tail) else {
        return utf8_failure(original_id, text_start, bytes.len());
    };
    let Ok(decoded_len) = Offset::try_from(text.len()) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    let Ok(signature_len) = Offset::try_from(text_start) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    let Some(map) =
        IngressMap::utf8_with_signature(orig_info, dec_info, decoded_len, signature_len)
    else {
        return TrackedIngressDecode::Incomplete(Exhaustion::Internal);
    };

    TrackedIngressDecode::Decoded(DecodedIngress {
        text: Cow::Borrowed(text),
        map,
        consumed_signature,
    })
}

fn utf8_failure<'a>(original_id: SourceId, start: usize, end: usize) -> TrackedIngressDecode<'a> {
    let (Ok(start_off), Ok(end_off)) = (Offset::try_from(start), Offset::try_from(end)) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    let Some(span) = Span::new(original_id, start_off, end_off) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    TrackedIngressDecode::InvalidEncoding(EncodingFailure::new(
        span,
        EncodingErrorKind::InvalidUtf8,
    ))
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
fn decode_utf16_bytes<'a, S: IngressSink + ?Sized>(
    bytes: &'a [u8],
    endian: Utf16Endian,
    bom: BomMode,
    orig_info: SourceInfo,
    dec_info: SourceInfo,
    input_limit: u64,
    output_limit: u64,
    accounting: &mut S,
) -> TrackedIngressDecode<'a> {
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
            if u64::try_from(pos).unwrap_or(u64::MAX) >= input_limit {
                return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
            }
            if let Err(ex) = accounting.charge_unit() {
                return TrackedIngressDecode::Incomplete(ex);
            }
            return utf16_failure(
                original_id,
                pos,
                pos + 1,
                EncodingErrorKind::OddUtf16ByteLength,
            );
        };

        let Some(unit_end) = pos.checked_add(2) else {
            return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
        };
        if u64::try_from(unit_end).unwrap_or(u64::MAX) > input_limit {
            return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
        }
        if let Err(ex) = accounting.charge_unit() {
            return TrackedIngressDecode::Incomplete(ex);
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
                    return TrackedIngressDecode::Incomplete(Exhaustion::Internal);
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
                if u64::try_from(next_pos).unwrap_or(u64::MAX) >= input_limit {
                    return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
                }
                if let Err(ex) = accounting.charge_unit() {
                    return TrackedIngressDecode::Incomplete(ex);
                }
                return utf16_failure(
                    original_id,
                    pos,
                    pos + 2,
                    EncodingErrorKind::UnpairedHighSurrogate,
                );
            };
            let Some(pair_end) = next_pos.checked_add(2) else {
                return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
            };
            if u64::try_from(pair_end).unwrap_or(u64::MAX) > input_limit {
                return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
            }
            if let Err(ex) = accounting.charge_unit() {
                return TrackedIngressDecode::Incomplete(ex);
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

        if let Err(ex) = push_decoded_char(
            &mut out,
            &mut out_cap,
            builder,
            ch,
            orig_step,
            output_limit,
            accounting,
        ) {
            return TrackedIngressDecode::Incomplete(ex);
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
    input_limit: u64,
    output_limit: u64,
    accounting: &mut S,
) -> TrackedIngressDecode<'a> {
    let original_id = orig_info.id();
    let mut pos = 0usize;
    let mut out = String::new();
    let mut out_cap = 0usize;
    let Some(mut builder) = IngressMap::builder(orig_info.clone(), dec_info.clone(), 0) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::Internal);
    };

    while let Some(&unit) = units.get(pos) {
        let Some(unit_bytes_end) = u64::try_from(pos)
            .ok()
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_mul(2))
        else {
            return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
        };
        if unit_bytes_end > input_limit {
            return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
        }
        if let Err(ex) = accounting.charge_unit() {
            return TrackedIngressDecode::Incomplete(ex);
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
            let Some(pair_bytes_end) = u64::try_from(next_pos)
                .ok()
                .and_then(|n| n.checked_add(1))
                .and_then(|n| n.checked_mul(2))
            else {
                return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
            };
            if pair_bytes_end > input_limit {
                return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
            }
            if let Err(ex) = accounting.charge_unit() {
                return TrackedIngressDecode::Incomplete(ex);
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

        if let Err(ex) = push_decoded_char(
            &mut out,
            &mut out_cap,
            &mut builder,
            ch,
            orig_step,
            output_limit,
            accounting,
        ) {
            return TrackedIngressDecode::Incomplete(ex);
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
    output_limit: u64,
    accounting: &mut S,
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
        grow_tracked_string(out, out_cap, new_len, true, accounting.storage())
            .map_err(Accounting::map_storage_fail)?;
    }
    let dec_step = Offset::try_from(utf8_len).map_err(|_| Exhaustion::OutputBytes)?;
    builder
        .try_push_scalar_tracked(dec_step, orig_step, accounting.storage())
        .map_err(|err| match err {
            IngressTrackFail::Build(IngressMapBuildError::AllocationFailed) => {
                Exhaustion::AllocationFailed
            }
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
) -> TrackedIngressDecode<'a> {
    let map = match map_builder {
        Some(builder) => builder.finish(),
        None => {
            let Some(builder) = IngressMap::builder(orig_info, dec_info, signature_len) else {
                return TrackedIngressDecode::Incomplete(Exhaustion::Internal);
            };
            builder.finish()
        }
    };
    let text = if out.is_empty() {
        Cow::Borrowed("")
    } else {
        Cow::Owned(out)
    };
    TrackedIngressDecode::Decoded(DecodedIngress {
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
) -> TrackedIngressDecode<'a> {
    let (Ok(start_off), Ok(end_off)) = (Offset::try_from(start), Offset::try_from(end)) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    let Some(span) = Span::new(original_id, start_off, end_off) else {
        return TrackedIngressDecode::Incomplete(Exhaustion::InputBytes);
    };
    TrackedIngressDecode::InvalidEncoding(EncodingFailure::new(span, kind))
}
