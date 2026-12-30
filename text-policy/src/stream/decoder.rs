//! Chunk-invariant strict streaming decoder for UTF-8, UTF-16LE, and UTF-16BE inputs.

use std::fmt;
use std::ops::{ControlFlow, Range};

use crate::admission::ORIGINAL_SOURCE;
use crate::ingress::classify_utf8_error_at;
use crate::{BomMode, EncodingErrorKind, EncodingFailure, SourceEncoding, Span};

const UTF8_PREFIX: [u8; 5] = [0xEF, 0xBB, 0xBF, b'#', b'!'];
const UTF16LE_PREFIX: [u8; 6] = [0xFF, 0xFE, 0x23, 0x00, 0x21, 0x00];
const UTF16BE_PREFIX: [u8; 6] = [0xFE, 0xFF, 0x00, 0x23, 0x00, 0x21];
const UTF16_BATCH_BYTES: usize = 512;

/// Input byte encoding accepted by [`StreamDecoder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StreamEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl StreamEncoding {
    /// Corresponding [`SourceEncoding`] value.
    pub const fn source_encoding(self) -> SourceEncoding {
        match self {
            Self::Utf8 => SourceEncoding::Utf8,
            Self::Utf16Le => SourceEncoding::Utf16Le,
            Self::Utf16Be => SourceEncoding::Utf16Be,
        }
    }

    const fn bom_prefix(self) -> (&'static [u8], usize) {
        match self {
            Self::Utf8 => (&UTF8_PREFIX, 3),
            Self::Utf16Le => (&UTF16LE_PREFIX, 2),
            Self::Utf16Be => (&UTF16BE_PREFIX, 2),
        }
    }
}

/// First strict encoding failure observed by [`StreamDecoder`], using 64-bit byte offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StreamEncodingFailure {
    start: u64,
    end: u64,
    kind: EncodingErrorKind,
}

impl StreamEncodingFailure {
    pub(crate) const fn new(start: u64, end: u64, kind: EncodingErrorKind) -> Self {
        Self { start, end, kind }
    }

    /// Inclusive start byte offset in the original stream.
    pub const fn start(&self) -> u64 {
        self.start
    }

    /// Exclusive end byte offset in the original stream.
    pub const fn end(&self) -> u64 {
        self.end
    }

    /// Failing byte range in the original stream.
    pub const fn range(&self) -> Range<u64> {
        self.start..self.end
    }

    /// Classification of the encoding failure.
    pub const fn kind(&self) -> EncodingErrorKind {
        self.kind
    }

    /// Convert to [`EncodingFailure`] when the byte offsets fit within [`Span`].
    pub fn to_encoding_failure(self) -> Option<EncodingFailure> {
        let span = Span::new(ORIGINAL_SOURCE, self.start, self.end)?;
        Some(EncodingFailure::new(span, self.kind))
    }
}

impl fmt::Display for StreamEncodingFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{} at [{}..{})", self.kind, self.start, self.end)
    }
}

impl std::error::Error for StreamEncodingFailure {}

#[derive(Clone, Copy)]
enum BomState {
    Pending { buf: [u8; 6], len: u8 },
    Done,
}

/// Error returned by internal fallible [`StreamDecoder`] feeding methods.
pub(crate) enum DecodeError<E> {
    Encoding(StreamEncodingFailure),
    Sink(E),
}

impl<E> From<StreamEncodingFailure> for DecodeError<E> {
    fn from(err: StreamEncodingFailure) -> Self {
        Self::Encoding(err)
    }
}

/// A chunk sink without its error type, so the decoding loops compile once rather than once per
/// caller. `Break` stops decoding; the typed wrapper keeps the sink's error.
type Sink<'a> = dyn FnMut(&str, u64) -> ControlFlow<()> + 'a;

/// Run `decode` with `emit` behind a [`Sink`], returning `emit`'s error if it stopped decoding.
fn with_sink<T, E>(
    mut emit: impl FnMut(&str, u64) -> Result<(), E>,
    decode: impl FnOnce(&mut Sink<'_>) -> Result<T, StreamEncodingFailure>,
) -> Result<T, DecodeError<E>> {
    let mut stopped = None;
    let result = decode(&mut |chunk, sig_len| match emit(chunk, sig_len) {
        Ok(()) => ControlFlow::Continue(()),
        Err(err) => {
            stopped = Some(err);
            ControlFlow::Break(())
        }
    });
    match stopped {
        Some(err) => Err(DecodeError::Sink(err)),
        None => result.map_err(DecodeError::Encoding),
    }
}

/// Zero-allocation strict streaming decoder for UTF-8, UTF-16LE, and UTF-16BE.
#[derive(Clone, Copy)]
pub struct StreamDecoder {
    encoding: StreamEncoding,
    bom: BomState,
    consumed_signature: Option<u8>,
    input_offset: u64,
    // UTF-8 incomplete trailing scalar (at most 3 bytes carried across chunks; 4 when completing).
    carry: [u8; 4],
    carry_len: u8,
    // UTF-16 cross-chunk state.
    odd_byte: Option<u8>,
    pending_high: Option<(u16, u64)>,
}

impl StreamDecoder {
    /// Construct a decoder for `encoding` with `bom` signature handling.
    pub const fn new(encoding: StreamEncoding, bom: BomMode) -> Self {
        let bom_state = match bom {
            BomMode::Text => BomState::Done,
            BomMode::StripEncodedSignature => BomState::Pending {
                buf: [0; 6],
                len: 0,
            },
        };
        Self {
            encoding,
            bom: bom_state,
            consumed_signature: None,
            input_offset: 0,
            carry: [0; 4],
            carry_len: 0,
            odd_byte: None,
            pending_high: None,
        }
    }

    /// Construct a UTF-8 streaming decoder.
    pub const fn utf8(bom: BomMode) -> Self {
        Self::new(StreamEncoding::Utf8, bom)
    }

    /// Construct a UTF-16LE streaming decoder.
    pub const fn utf16_le(bom: BomMode) -> Self {
        Self::new(StreamEncoding::Utf16Le, bom)
    }

    /// Construct a UTF-16BE streaming decoder.
    pub const fn utf16_be(bom: BomMode) -> Self {
        Self::new(StreamEncoding::Utf16Be, bom)
    }

    /// Configured input encoding.
    pub const fn encoding(&self) -> StreamEncoding {
        self.encoding
    }

    /// Leading byte-order mark consumed as the encoding signature, if determined.
    pub fn consumed_signature(&self) -> Option<Range<u64>> {
        self.consumed_signature.map(|len| 0..u64::from(len))
    }

    /// Feed raw input bytes and invoke `emit` with each valid decoded UTF-8 chunk.
    ///
    /// # Errors
    ///
    /// Returns the first [`StreamEncodingFailure`] in original stream byte coordinates.
    pub fn feed(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(&str),
    ) -> Result<(), StreamEncodingFailure> {
        match self.try_feed(bytes, |chunk| {
            emit(chunk);
            Ok::<(), std::convert::Infallible>(())
        }) {
            Ok(()) => Ok(()),
            Err(DecodeError::Encoding(err)) => Err(err),
            Err(DecodeError::Sink(never)) => match never {},
        }
    }

    /// Resolve a leading BOM (never stripping one directly before `#!`) for the single-slice fast
    /// path when `self.bom` is `Pending { len: 0 }` and either `bytes.len() >= prefix.len()` or
    /// `bytes[0] != prefix[0]`. Returns `Some(body)` if resolved without copying into `buf`.
    fn resolve_bom_slice<'a>(&mut self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        let BomState::Pending { len: 0, .. } = self.bom else {
            return None;
        };
        let (prefix, sig_len) = self.encoding.bom_prefix();
        if bytes.first().copied() != prefix.first().copied() {
            self.bom = BomState::Done;
            return Some(bytes);
        }
        if bytes.len() >= prefix.len() {
            self.bom = BomState::Done;
            if bytes.starts_with(prefix) {
                // Full BOM + "#!" prefix matched: keep the BOM as text.
                return Some(bytes);
            }
            if let Some(sig) = prefix.get(..sig_len)
                && bytes.starts_with(sig)
            {
                self.consumed_signature = u8::try_from(sig_len).ok();
                self.input_offset = u64::try_from(sig_len).unwrap_or(0);
                return Some(bytes.get(sig_len..).unwrap_or(&[]));
            }
            return Some(bytes);
        }
        None
    }

    /// Resolve a UTF-8 slice for externally-validated SIMD/skim consumption when `self.carry_len == 0`.
    /// Returns `Some(body)` if BOM state is already `Done` or resolved in-place without buffering.
    #[inline]
    pub(crate) fn resolve_bom_slice_utf8<'a>(&mut self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        if self.encoding != StreamEncoding::Utf8 || self.carry_len != 0 {
            return None;
        }
        match self.bom {
            BomState::Done => Some(bytes),
            BomState::Pending { len: 0, .. } => self.resolve_bom_slice(bytes),
            BomState::Pending { .. } => None,
        }
    }

    /// Advance the input byte offset past `len` bytes that have already been strictly validated
    /// as RFC 3629 UTF-8 by an external SIMD/skim classifier.
    #[inline]
    pub(crate) fn advance_valid_utf8(&mut self, len: usize) {
        self.input_offset = self
            .input_offset
            .saturating_add(u64::try_from(len).unwrap_or(u64::MAX));
    }

    /// Check whether `bytes` contains an immediate RFC 3629 UTF-8 encoding error under the same
    /// rules as [`Self::decode_utf8`], without advancing decoder state. Used on cold error paths
    /// so `InvalidEncoding` takes precedence over a tight storage cap when a fast prefix fails
    /// before reaching the invalid byte.
    pub(crate) fn check_utf8_error(&self, bytes: &[u8]) -> Option<StreamEncodingFailure> {
        if self.encoding != StreamEncoding::Utf8 || self.carry_len != 0 || bytes.is_empty() {
            return None;
        }
        crate::scan_meter::examined!(bytes.len());
        let split = utf8_trailing_split(bytes);
        let head = bytes.get(..split).unwrap_or(&[]);
        if !head.is_empty()
            && let Err(err) = std::str::from_utf8(head)
        {
            let (start, end) = classify_utf8_error_at(bytes, err.valid_up_to());
            return Some(StreamEncodingFailure::new(
                self.input_offset.saturating_add(start as u64),
                self.input_offset.saturating_add(end as u64),
                EncodingErrorKind::InvalidUtf8,
            ));
        }
        let tail = bytes.get(split..).unwrap_or(&[]);
        if !tail.is_empty() && !is_valid_utf8_prefix(tail) {
            let (start, end) = classify_utf8_error_at(tail, 0);
            let base = self.input_offset.saturating_add(split as u64);
            return Some(StreamEncodingFailure::new(
                base.saturating_add(start as u64),
                base.saturating_add(end as u64),
                EncodingErrorKind::InvalidUtf8,
            ));
        }
        None
    }

    /// Fallible variant of [`Self::feed`] shared by both streaming and whole-text ingress.
    pub(crate) fn try_feed<E>(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(&str) -> Result<(), E>,
    ) -> Result<(), DecodeError<E>> {
        self.try_feed_with_sig(bytes, |chunk, _| emit(chunk))
    }

    pub(crate) fn try_feed_with_sig<E>(
        &mut self,
        bytes: &[u8],
        emit: impl FnMut(&str, u64) -> Result<(), E>,
    ) -> Result<(), DecodeError<E>> {
        with_sink(emit, |sink| self.feed_sink(bytes, sink))
    }

    fn feed_sink(
        &mut self,
        mut bytes: &[u8],
        emit: &mut Sink<'_>,
    ) -> Result<(), StreamEncodingFailure> {
        if bytes.is_empty() {
            return Ok(());
        }
        if let Some(body) = self.resolve_bom_slice(bytes) {
            bytes = body;
        } else if let BomState::Pending { mut buf, mut len } = self.bom {
            let (prefix, sig_len) = self.encoding.bom_prefix();
            let mut resolved = false;
            while let Some(&b) = bytes.first() {
                let idx = usize::from(len);
                if prefix.get(idx).copied() == Some(b) {
                    if let Some(slot) = buf.get_mut(idx) {
                        *slot = b;
                    }
                    len += 1;
                    bytes = bytes.get(1..).unwrap_or(&[]);
                    if usize::from(len) == prefix.len() {
                        // Full BOM + "#!" prefix matched: keep the BOM as text.
                        self.bom = BomState::Done;
                        resolved = true;
                        if let Some(buffered) = buf.get(..usize::from(len))
                            && self.decode_body(buffered, emit)?.is_break()
                        {
                            return Ok(());
                        }
                        break;
                    }
                } else {
                    // Mismatch before full BOM + "#!".
                    self.bom = BomState::Done;
                    resolved = true;
                    let buffered_len = usize::from(len);
                    let body_start = if buffered_len >= sig_len {
                        self.consumed_signature = u8::try_from(sig_len).ok();
                        self.input_offset = u64::try_from(sig_len).unwrap_or(0);
                        sig_len
                    } else {
                        0
                    };
                    if let Some(buffered) = buf.get(body_start..buffered_len)
                        && !buffered.is_empty()
                        && self.decode_body(buffered, emit)?.is_break()
                    {
                        return Ok(());
                    }
                    break;
                }
            }
            if !resolved {
                self.bom = BomState::Pending { buf, len };
                return Ok(());
            }
        }
        if !bytes.is_empty() {
            // A stopped sink ends decoding here as well; `with_sink` returns its error.
            let _ = self.decode_body(bytes, emit)?;
        }
        Ok(())
    }

    /// Finish the stream, flushing any buffered BOM prefix and checking for truncated trailing
    /// sequences. Returns the consumed signature range if one was stripped.
    ///
    /// # Errors
    ///
    /// Returns [`StreamEncodingFailure`] if the stream ends in a truncated UTF-8 sequence, an
    /// unpaired UTF-16 high surrogate, or an odd UTF-16 byte count.
    pub fn finish(
        mut self,
        mut emit: impl FnMut(&str),
    ) -> Result<Option<Range<u64>>, StreamEncodingFailure> {
        match self.try_finish_ref(|chunk| {
            emit(chunk);
            Ok::<(), std::convert::Infallible>(())
        }) {
            Ok(sig) => Ok(sig),
            Err(DecodeError::Encoding(err)) => Err(err),
            Err(DecodeError::Sink(never)) => match never {},
        }
    }

    /// Fallible finish borrowing `&mut self` so callers can still inspect
    /// [`Self::consumed_signature`] after an encoding failure.
    pub(crate) fn try_finish_ref<E>(
        &mut self,
        mut emit: impl FnMut(&str) -> Result<(), E>,
    ) -> Result<Option<Range<u64>>, DecodeError<E>> {
        self.try_finish_ref_with_sig(|chunk, _| emit(chunk))
    }

    pub(crate) fn try_finish_ref_with_sig<E>(
        &mut self,
        emit: impl FnMut(&str, u64) -> Result<(), E>,
    ) -> Result<Option<Range<u64>>, DecodeError<E>> {
        with_sink(emit, |sink| self.finish_sink(sink))
    }

    fn finish_sink(
        &mut self,
        emit: &mut Sink<'_>,
    ) -> Result<Option<Range<u64>>, StreamEncodingFailure> {
        if let BomState::Pending { buf, len } = self.bom {
            self.bom = BomState::Done;
            let (_, sig_len) = self.encoding.bom_prefix();
            let buffered_len = usize::from(len);
            let body_start = if buffered_len >= sig_len {
                self.consumed_signature = u8::try_from(sig_len).ok();
                self.input_offset = u64::try_from(sig_len).unwrap_or(0);
                sig_len
            } else {
                0
            };
            if let Some(buffered) = buf.get(body_start..buffered_len)
                && !buffered.is_empty()
                && self.decode_body(buffered, emit)?.is_break()
            {
                return Ok(None);
            }
        }
        match self.encoding {
            StreamEncoding::Utf8 => {
                if self.carry_len > 0 {
                    let end = self.input_offset.saturating_add(u64::from(self.carry_len));
                    return Err(StreamEncodingFailure::new(
                        self.input_offset,
                        end,
                        EncodingErrorKind::InvalidUtf8,
                    ));
                }
            }
            StreamEncoding::Utf16Le | StreamEncoding::Utf16Be => {
                // Report an unpaired high surrogate before a trailing odd byte, matching whole-text
                // decode order (e.g. FE FF D8 00 DC -> UnpairedHighSurrogate at [2, 4)).
                if let Some((_, hi_off)) = self.pending_high {
                    return Err(StreamEncodingFailure::new(
                        hi_off,
                        hi_off.saturating_add(2),
                        EncodingErrorKind::UnpairedHighSurrogate,
                    ));
                }
                if self.odd_byte.is_some() {
                    return Err(StreamEncodingFailure::new(
                        self.input_offset,
                        self.input_offset.saturating_add(1),
                        EncodingErrorKind::OddUtf16ByteLength,
                    ));
                }
            }
        }
        Ok(self.consumed_signature())
    }

    /// Decode a complete UTF-8 slice through [`StreamDecoder`] as one chunk, returning a borrowed
    /// `&str` and any consumed signature range with a single UTF-8 validation pass on the fast
    /// path. On error, also returns any consumed signature determined before the failure.
    #[allow(clippy::type_complexity)]
    pub(crate) fn decode_utf8_single(
        bytes: &[u8],
        bom: BomMode,
    ) -> Result<(&str, Option<Range<u64>>), (StreamEncodingFailure, Option<Range<u64>>)> {
        let mut decoder = Self::utf8(bom);
        if bom == BomMode::Text {
            crate::scan_meter::examined!(bytes.len());
            return match std::str::from_utf8(bytes) {
                Ok(text) => Ok((text, None)),
                Err(err) => {
                    let (start, end) = classify_utf8_error_at(bytes, err.valid_up_to());
                    Err((
                        StreamEncodingFailure::new(
                            start as u64,
                            end as u64,
                            EncodingErrorKind::InvalidUtf8,
                        ),
                        None,
                    ))
                }
            };
        }
        if let Some(body) = decoder.resolve_bom_slice(bytes) {
            let sig = decoder.consumed_signature();
            crate::scan_meter::examined!(body.len());
            return match std::str::from_utf8(body) {
                Ok(text) => Ok((text, sig)),
                Err(err) => {
                    let (start, end) = classify_utf8_error_at(body, err.valid_up_to());
                    Err((
                        StreamEncodingFailure::new(
                            decoder.input_offset.saturating_add(start as u64),
                            decoder.input_offset.saturating_add(end as u64),
                            EncodingErrorKind::InvalidUtf8,
                        ),
                        sig,
                    ))
                }
            };
        }
        // Short input starting with UTF-8 BOM lead byte (< 5 bytes): run the streaming BOM logic.
        let mut fail: Option<StreamEncodingFailure> = None;
        if let Err(DecodeError::Encoding(err)) =
            decoder.try_feed(bytes, |_| Ok::<(), std::convert::Infallible>(()))
        {
            fail = Some(err);
        }
        if fail.is_none()
            && let Err(DecodeError::Encoding(err)) =
                decoder.try_finish_ref(|_| Ok::<(), std::convert::Infallible>(()))
        {
            fail = Some(err);
        }
        let sig = decoder.consumed_signature();
        if let Some(err) = fail {
            return Err((err, sig));
        }
        let start = sig
            .as_ref()
            .map_or(0, |r| usize::try_from(r.end).unwrap_or(0));
        let body = bytes.get(start..).unwrap_or(&[]);
        crate::scan_meter::examined!(body.len());
        match std::str::from_utf8(body) {
            Ok(text) => Ok((text, sig)),
            Err(err) => {
                let (s, e) = classify_utf8_error_at(body, err.valid_up_to());
                Err((
                    StreamEncodingFailure::new(
                        decoder.input_offset.saturating_add(s as u64),
                        decoder.input_offset.saturating_add(e as u64),
                        EncodingErrorKind::InvalidUtf8,
                    ),
                    sig,
                ))
            }
        }
    }

    /// Decode `bytes` into `emit`, returning `Break` if `emit` stopped decoding.
    fn decode_body(
        &mut self,
        bytes: &[u8],
        emit: &mut Sink<'_>,
    ) -> Result<ControlFlow<()>, StreamEncodingFailure> {
        match self.encoding {
            StreamEncoding::Utf8 => self.decode_utf8(bytes, emit),
            StreamEncoding::Utf16Le => self.decode_utf16(bytes, false, emit),
            StreamEncoding::Utf16Be => self.decode_utf16(bytes, true, emit),
        }
    }

    fn decode_utf8(
        &mut self,
        mut bytes: &[u8],
        emit: &mut Sink<'_>,
    ) -> Result<ControlFlow<()>, StreamEncodingFailure> {
        let sig_len = self.consumed_signature.map_or(0, u64::from);
        if self.carry_len > 0 {
            let expected = self.carry.first().copied().map_or(0, utf8_expected_len);
            if expected == 0 {
                return Err(StreamEncodingFailure::new(
                    self.input_offset,
                    self.input_offset.saturating_add(1),
                    EncodingErrorKind::InvalidUtf8,
                ));
            }
            while usize::from(self.carry_len) < expected {
                let Some(&b) = bytes.first() else {
                    return Ok(ControlFlow::Continue(()));
                };
                let idx = usize::from(self.carry_len);
                if let Some(slot) = self.carry.get_mut(idx) {
                    *slot = b;
                }
                let next_len = idx + 1;
                if let Some(prefix) = self.carry.get(..next_len)
                    && !is_valid_utf8_prefix(prefix)
                {
                    let (start, end) = classify_utf8_error_at(prefix, 0);
                    return Err(StreamEncodingFailure::new(
                        self.input_offset.saturating_add(start as u64),
                        self.input_offset.saturating_add(end as u64),
                        EncodingErrorKind::InvalidUtf8,
                    ));
                }
                self.carry_len += 1;
                bytes = bytes.get(1..).unwrap_or(&[]);
            }
            let seq = self.carry.get(..expected).unwrap_or(&[]);
            crate::scan_meter::examined!(seq.len());
            let s = std::str::from_utf8(seq).map_err(|_| {
                let (start, end) = classify_utf8_error_at(seq, 0);
                StreamEncodingFailure::new(
                    self.input_offset.saturating_add(start as u64),
                    self.input_offset.saturating_add(end as u64),
                    EncodingErrorKind::InvalidUtf8,
                )
            })?;
            if emit(s, sig_len).is_break() {
                return Ok(ControlFlow::Break(()));
            }
            self.input_offset = self.input_offset.saturating_add(expected as u64);
            self.carry_len = 0;
        }

        if bytes.is_empty() {
            return Ok(ControlFlow::Continue(()));
        }

        let split = utf8_trailing_split(bytes);
        let head = bytes.get(..split).unwrap_or(&[]);
        crate::scan_meter::examined!(bytes.len());
        if !head.is_empty() {
            match std::str::from_utf8(head) {
                Ok(text) => {
                    if emit(text, sig_len).is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                    self.input_offset = self.input_offset.saturating_add(split as u64);
                }
                Err(err) => {
                    let (start, end) = classify_utf8_error_at(bytes, err.valid_up_to());
                    return Err(StreamEncodingFailure::new(
                        self.input_offset.saturating_add(start as u64),
                        self.input_offset.saturating_add(end as u64),
                        EncodingErrorKind::InvalidUtf8,
                    ));
                }
            }
        }

        let tail = bytes.get(split..).unwrap_or(&[]);
        if !tail.is_empty() {
            if !is_valid_utf8_prefix(tail) {
                let (start, end) = classify_utf8_error_at(tail, 0);
                return Err(StreamEncodingFailure::new(
                    self.input_offset.saturating_add(start as u64),
                    self.input_offset.saturating_add(end as u64),
                    EncodingErrorKind::InvalidUtf8,
                ));
            }
            for (dst, &src) in self.carry.iter_mut().zip(tail.iter()) {
                *dst = src;
            }
            self.carry_len = u8::try_from(tail.len()).unwrap_or(0);
        }
        Ok(ControlFlow::Continue(()))
    }

    fn decode_utf16(
        &mut self,
        mut bytes: &[u8],
        big_endian: bool,
        emit: &mut Sink<'_>,
    ) -> Result<ControlFlow<()>, StreamEncodingFailure> {
        let sig_len = self.consumed_signature.map_or(0, u64::from);
        let mut batch = [0u8; UTF16_BATCH_BYTES];
        let mut batch_len = 0usize;
        fn flush(
            batch: &[u8; UTF16_BATCH_BYTES],
            batch_len: &mut usize,
            sig_len: u64,
            emit: &mut Sink<'_>,
        ) -> ControlFlow<()> {
            if *batch_len > 0 {
                if let Some(s) = batch
                    .get(..*batch_len)
                    .and_then(|slice| std::str::from_utf8(slice).ok())
                {
                    emit(s, sig_len)?;
                }
                *batch_len = 0;
            }
            ControlFlow::Continue(())
        }

        while !bytes.is_empty() {
            crate::scan_meter::examined!(2);
            let (b0, b1) = match self.odd_byte {
                Some(prev) => {
                    let Some(&next) = bytes.first() else {
                        break;
                    };
                    self.odd_byte = None;
                    bytes = bytes.get(1..).unwrap_or(&[]);
                    (prev, next)
                }
                None => {
                    let Some(&first) = bytes.first() else {
                        break;
                    };
                    let Some(&second) = bytes.get(1) else {
                        self.odd_byte = Some(first);
                        break;
                    };
                    bytes = bytes.get(2..).unwrap_or(&[]);
                    (first, second)
                }
            };
            let unit = if big_endian {
                u16::from_be_bytes([b0, b1])
            } else {
                u16::from_le_bytes([b0, b1])
            };
            let unit_off = self.input_offset;
            self.input_offset = self.input_offset.saturating_add(2);

            let ch = if let Some((hi, hi_off)) = self.pending_high.take() {
                if !(0xDC00..=0xDFFF).contains(&unit) {
                    if flush(&batch, &mut batch_len, sig_len, emit).is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                    return Err(StreamEncodingFailure::new(
                        hi_off,
                        hi_off.saturating_add(2),
                        EncodingErrorKind::UnpairedHighSurrogate,
                    ));
                }
                let hi_bits = u32::from(hi - 0xD800);
                let lo_bits = u32::from(unit - 0xDC00);
                let Some(ch) = char::from_u32(0x10000 + ((hi_bits << 10) | lo_bits)) else {
                    if flush(&batch, &mut batch_len, sig_len, emit).is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                    return Err(StreamEncodingFailure::new(
                        hi_off,
                        hi_off.saturating_add(2),
                        EncodingErrorKind::UnpairedHighSurrogate,
                    ));
                };
                ch
            } else if (0xD800..=0xDBFF).contains(&unit) {
                self.pending_high = Some((unit, unit_off));
                continue;
            } else if (0xDC00..=0xDFFF).contains(&unit) {
                if flush(&batch, &mut batch_len, sig_len, emit).is_break() {
                    return Ok(ControlFlow::Break(()));
                }
                return Err(StreamEncodingFailure::new(
                    unit_off,
                    unit_off.saturating_add(2),
                    EncodingErrorKind::UnpairedLowSurrogate,
                ));
            } else {
                let Some(ch) = char::from_u32(u32::from(unit)) else {
                    if flush(&batch, &mut batch_len, sig_len, emit).is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                    return Err(StreamEncodingFailure::new(
                        unit_off,
                        unit_off.saturating_add(2),
                        EncodingErrorKind::UnpairedHighSurrogate,
                    ));
                };
                ch
            };

            if batch_len + 4 > UTF16_BATCH_BYTES
                && flush(&batch, &mut batch_len, sig_len, emit).is_break()
            {
                return Ok(ControlFlow::Break(()));
            }
            if let Some(dst) = batch.get_mut(batch_len..) {
                let encoded = ch.encode_utf8(dst);
                batch_len += encoded.len();
            }
        }

        Ok(flush(&batch, &mut batch_len, sig_len, emit))
    }
}

const fn utf8_expected_len(lead: u8) -> usize {
    match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

/// Whether `prefix` (length 1..=3) is a valid incomplete UTF-8 sequence prefix.
fn is_valid_utf8_prefix(prefix: &[u8]) -> bool {
    let Some(&b0) = prefix.first() else {
        return true;
    };
    let (expected_len, second_lo, second_hi) = match b0 {
        0xC2..=0xDF => (2, 0x80u8, 0xBFu8),
        0xE0 => (3, 0xA0, 0xBF),
        0xE1..=0xEC | 0xEE..=0xEF => (3, 0x80, 0xBF),
        0xED => (3, 0x80, 0x9F),
        0xF0 => (4, 0x90, 0xBF),
        0xF1..=0xF3 => (4, 0x80, 0xBF),
        0xF4 => (4, 0x80, 0x8F),
        _ => return false,
    };
    if prefix.len() > expected_len {
        return false;
    }
    if let Some(&b1) = prefix.get(1)
        && !(second_lo..=second_hi).contains(&b1)
    {
        return false;
    }
    if let Some(&b2) = prefix.get(2)
        && !(0x80..=0xBF).contains(&b2)
    {
        return false;
    }
    true
}

/// Return the split index separating the complete body from a trailing incomplete UTF-8 sequence
/// of 1..=3 bytes in `bytes`.
fn utf8_trailing_split(bytes: &[u8]) -> usize {
    let len = bytes.len();
    if bytes.last().is_none_or(|&b| b < 0x80) {
        return len;
    }
    let back = len.min(4);
    for offset in 1..=back {
        let idx = len - offset;
        let Some(&b) = bytes.get(idx) else {
            break;
        };
        if (b & 0xC0) != 0x80 {
            let expected = utf8_expected_len(b);
            if expected > 0 && offset < expected {
                return idx;
            }
            return len;
        }
    }
    len
}
