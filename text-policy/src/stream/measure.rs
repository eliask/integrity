//! Single-pass zero-allocation streaming measurement with a 32-byte clean-ASCII fast path.

use std::ops::Range;

use bounded_unicode::grapheme;

use super::decoder::{StreamDecoder, StreamEncoding, StreamEncodingFailure};
use crate::matchers::is_regional_indicator;
use crate::{BomMode, Counts, Edition};

/// Exact measurements of a decoded stream.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeasureCounts {
    /// Decoded UTF-8 byte count.
    pub bytes: u64,
    /// Unicode scalar count.
    pub scalars: u64,
    /// UTF-16 code unit count.
    pub utf16_units: u64,
    /// Extended grapheme cluster count under the configured edition.
    pub graphemes: u64,
    /// Line count: line feeds plus one when text follows the last line feed (or starts empty
    /// with 0 lines).
    pub lines: u64,
    /// Whether the decoded text contains `U+000A` LF or `U+000D` CR.
    pub has_line_break: bool,
    /// Unicode version used to count grapheme clusters.
    pub unicode_version: &'static str,
    /// Consumed encoding signature byte range in original input coordinates, if any.
    pub consumed_signature: Option<Range<u64>>,
}

impl MeasureCounts {
    /// Convert to whole-text [`Counts`] when all counts fit in `usize`.
    pub fn to_counts(&self) -> Option<Counts> {
        Some(Counts {
            bytes: usize::try_from(self.bytes).ok()?,
            scalars: usize::try_from(self.scalars).ok()?,
            utf16_units: usize::try_from(self.utf16_units).ok()?,
            graphemes: usize::try_from(self.graphemes).ok()?,
            unicode_version: self.unicode_version,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MeasureCounter {
    boundaries: grapheme::Boundaries,
    fast_path_ready: bool,
    pending_sync_char: Option<char>,
    bytes: u64,
    scalars: u64,
    utf16_units: u64,
    graphemes: u64,
    lf_count: u64,
    open_line: bool,
    has_line_break: bool,
}

#[inline]
const fn is_clean_ascii(b: u8) -> bool {
    b.wrapping_sub(32) <= 94 || b == b'\n' || b == b'\t'
}

impl MeasureCounter {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            boundaries: edition.unicode().grapheme_boundaries(),
            fast_path_ready: true,
            pending_sync_char: None,
            bytes: 0,
            scalars: 0,
            utf16_units: 0,
            graphemes: 0,
            lf_count: 0,
            open_line: false,
            has_line_break: false,
        }
    }

    /// Sync counts after a skimmed boring run starting with `first_char` and ending in `last_char`
    /// (both guaranteed BMP, `last_char` non-mark).
    #[inline]
    pub(crate) fn sync_boring_run(
        &mut self,
        bytes: u64,
        scalars: u64,
        graphemes: u64,
        lf_count: u64,
        first_char: char,
        last_char: char,
    ) {
        if bytes == 0 {
            return;
        }
        let mut g = graphemes;
        if let Some(prev_ch) = self.pending_sync_char.take() {
            let _ = self.boundaries.starts_cluster(prev_ch);
        }
        if !self.fast_path_ready {
            if !self.boundaries.starts_cluster(first_char) {
                g = g.saturating_sub(1);
            }
            if scalars > 1 {
                self.pending_sync_char = Some(last_char);
            }
        } else {
            self.pending_sync_char = Some(last_char);
        }
        self.bytes = self.bytes.saturating_add(bytes);
        self.scalars = self.scalars.saturating_add(scalars);
        self.utf16_units = self.utf16_units.saturating_add(scalars);
        self.graphemes = self.graphemes.saturating_add(g);
        self.lf_count = self.lf_count.saturating_add(lf_count);
        self.has_line_break |= lf_count > 0;
        self.open_line = last_char != '\n';
        self.fast_path_ready = u8::try_from(u32::from(last_char)).is_ok_and(is_clean_ascii);
    }

    #[inline]
    pub(crate) fn feed_scalar(&mut self, ch: char) {
        if let Some(prev_ch) = self.pending_sync_char.take() {
            let _ = self.boundaries.starts_cluster(prev_ch);
        }
        self.bytes = self.bytes.saturating_add(ch.len_utf8() as u64);
        self.scalars = self.scalars.saturating_add(1);
        self.utf16_units = self
            .utf16_units
            .saturating_add(u64::from(1u8 + u8::from(u32::from(ch) >= 0x10000)));
        if self.boundaries.starts_cluster(ch) {
            self.graphemes = self.graphemes.saturating_add(1);
        }
        if ch == '\n' {
            self.lf_count = self.lf_count.saturating_add(1);
            self.open_line = false;
            self.has_line_break = true;
        } else {
            self.open_line = true;
            if ch == '\r' {
                self.has_line_break = true;
            }
        }
        self.fast_path_ready = u8::try_from(u32::from(ch)).is_ok_and(is_clean_ascii);
    }

    #[inline]
    pub(crate) fn feed_repeat(&mut self, ch: char, count: u64) {
        if count == 0 {
            return;
        }
        if count <= 3 || is_regional_indicator(ch) {
            for _ in 0..count {
                self.feed_scalar(ch);
            }
            return;
        }
        self.feed_scalar(ch);
        let mid_starts = self.boundaries.starts_cluster(ch);
        let mid_count = count - 2;
        let len_utf8 = ch.len_utf8() as u64;
        let len_utf16 = u64::from(1u8 + u8::from(u32::from(ch) >= 0x10000));
        self.bytes = self
            .bytes
            .saturating_add(mid_count.saturating_mul(len_utf8));
        self.scalars = self.scalars.saturating_add(mid_count);
        self.utf16_units = self
            .utf16_units
            .saturating_add(mid_count.saturating_mul(len_utf16));
        if mid_starts {
            self.graphemes = self.graphemes.saturating_add(mid_count);
        }
        if ch == '\n' {
            self.lf_count = self.lf_count.saturating_add(mid_count);
        }
        self.feed_scalar(ch);
    }

    #[inline]
    pub(crate) const fn bytes(&self) -> u64 {
        self.bytes
    }

    #[inline]
    pub(crate) const fn scalars(&self) -> u64 {
        self.scalars
    }

    #[inline]
    pub(crate) const fn utf16_units(&self) -> u64 {
        self.utf16_units
    }

    #[inline]
    pub(crate) const fn graphemes(&self) -> u64 {
        self.graphemes
    }

    pub(crate) fn feed_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.bytes = self
            .bytes
            .saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
        let mut rest = text;

        loop {
            if self.fast_path_ready {
                let bytes = rest.as_bytes();
                let (chunks, _) = bytes.as_chunks::<32>();
                let mut clean_chunks = 0usize;
                let mut lf_total = 0u64;

                // Process in blocks of up to 8 chunks (256 bytes) using lane-wise wrapping_add
                // so release overflow-checks never insert per-byte branches inside the SIMD loop.
                let mut block_start = 0usize;
                while block_start < chunks.len() {
                    let block_end = (block_start + 8).min(chunks.len());
                    let mut bad_acc = [0u8; 32];
                    let mut lf_acc = [0u8; 32];
                    let Some(block) = chunks.get(block_start..block_end) else {
                        break;
                    };
                    for chunk in block {
                        for ((b_dst, l_dst), &b) in
                            bad_acc.iter_mut().zip(lf_acc.iter_mut()).zip(chunk.iter())
                        {
                            let outside = u8::from(b.wrapping_sub(32) > 94)
                                & u8::from(b != b'\n')
                                & u8::from(b != b'\t');
                            *b_dst |= outside;
                            *l_dst = l_dst.wrapping_add(u8::from(b == b'\n'));
                        }
                    }
                    let mut block_bad = 0u8;
                    for &v in &bad_acc {
                        block_bad |= v;
                    }
                    if block_bad == 0 {
                        for &v in &lf_acc {
                            lf_total = lf_total.wrapping_add(u64::from(v));
                        }
                        clean_chunks = block_end;
                        block_start = block_end;
                    } else {
                        // Narrow down to the first clean chunks in this block (at most 7).
                        for chunk in block {
                            let mut chunk_bad = 0u8;
                            let mut chunk_lf = 0u8;
                            for &b in chunk {
                                chunk_bad |= u8::from(b.wrapping_sub(32) > 94)
                                    & u8::from(b != b'\n')
                                    & u8::from(b != b'\t');
                                chunk_lf = chunk_lf.wrapping_add(u8::from(b == b'\n'));
                            }
                            if chunk_bad != 0 {
                                break;
                            }
                            lf_total = lf_total.wrapping_add(u64::from(chunk_lf));
                            clean_chunks += 1;
                        }
                        break;
                    }
                }

                let mut consumed = clean_chunks * 32;
                if let Some(tail) = bytes.get(consumed..) {
                    for &b in tail {
                        if !is_clean_ascii(b) {
                            break;
                        }
                        consumed += 1;
                        lf_total = lf_total.wrapping_add(u64::from(b == b'\n'));
                    }
                }

                if consumed > 0 {
                    let count = u64::try_from(consumed).unwrap_or(u64::MAX);
                    self.scalars = self.scalars.saturating_add(count);
                    self.utf16_units = self.utf16_units.saturating_add(count);
                    self.graphemes = self.graphemes.saturating_add(count);
                    self.lf_count = self.lf_count.saturating_add(lf_total);
                    self.has_line_break |= lf_total > 0;
                    if let Some(&last) = bytes.get(consumed - 1) {
                        self.open_line = last != b'\n';
                        self.pending_sync_char = Some(char::from(last));
                    }
                    rest = rest.get(consumed..).unwrap_or("");
                    if rest.is_empty() {
                        return;
                    }
                }
            }

            if let Some(prev_ch) = self.pending_sync_char.take() {
                let _ = self.boundaries.starts_cluster(prev_ch);
            }

            let mut reenter: Option<&str> = None;
            let mut chars = rest.chars();
            while let Some(ch) = chars.next() {
                self.scalars = self.scalars.saturating_add(1);
                self.utf16_units = self
                    .utf16_units
                    .saturating_add(u64::from(1u8 + u8::from(u32::from(ch) >= 0x10000)));
                if self.boundaries.starts_cluster(ch) {
                    self.graphemes = self.graphemes.saturating_add(1);
                }
                if ch == '\n' {
                    self.lf_count = self.lf_count.saturating_add(1);
                    self.open_line = false;
                    self.has_line_break = true;
                } else {
                    self.open_line = true;
                    if ch == '\r' {
                        self.has_line_break = true;
                    }
                }
                if let Ok(b) = u8::try_from(u32::from(ch))
                    && is_clean_ascii(b)
                {
                    self.fast_path_ready = true;
                    let rem = chars.as_str();
                    if rem.len() >= 32
                        && rem.as_bytes().first().is_some_and(|&nb| is_clean_ascii(nb))
                    {
                        reenter = Some(rem);
                        break;
                    }
                } else {
                    self.fast_path_ready = false;
                }
            }

            match reenter {
                Some(rem) => rest = rem,
                None => return,
            }
        }
    }

    pub(crate) fn finish(
        self,
        edition: Edition,
        consumed_signature: Option<Range<u64>>,
    ) -> MeasureCounts {
        MeasureCounts {
            bytes: self.bytes,
            scalars: self.scalars,
            utf16_units: self.utf16_units,
            graphemes: self.graphemes,
            lines: self.lf_count.saturating_add(u64::from(self.open_line)),
            has_line_break: self.has_line_break,
            unicode_version: edition.unicode_version(),
            consumed_signature,
        }
    }
}

/// Single-pass zero-allocation streaming counter for bytes, scalars, UTF-16 units, graphemes,
/// and lines.
#[derive(Clone, Copy)]
pub struct MeasureStream {
    edition: Edition,
    decoder: StreamDecoder,
    counter: MeasureCounter,
}

impl MeasureStream {
    /// Construct a streaming measurer for `encoding` with `bom` signature handling.
    pub const fn new(edition: Edition, encoding: StreamEncoding, bom: BomMode) -> Self {
        Self {
            edition,
            decoder: StreamDecoder::new(encoding, bom),
            counter: MeasureCounter::new(edition),
        }
    }

    /// Construct a UTF-8 streaming measurer that preserves a leading `U+FEFF` as text.
    pub const fn utf8(edition: Edition) -> Self {
        Self::new(edition, StreamEncoding::Utf8, BomMode::Text)
    }

    /// Feed raw input bytes in the configured encoding.
    ///
    /// # Errors
    ///
    /// Returns the first [`StreamEncodingFailure`] in original stream byte coordinates.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), StreamEncodingFailure> {
        let counter = &mut self.counter;
        self.decoder.feed(bytes, |chunk| counter.feed_str(chunk))
    }

    /// Feed already-validated UTF-8 text directly, bypassing byte decoding.
    pub fn feed_str(&mut self, text: &str) {
        self.counter.feed_str(text);
    }

    /// Finish decoding and return the final [`MeasureCounts`].
    ///
    /// # Errors
    ///
    /// Returns [`StreamEncodingFailure`] if the stream ends with a malformed trailing sequence.
    pub fn finish(mut self) -> Result<MeasureCounts, StreamEncodingFailure> {
        let counter = &mut self.counter;
        let consumed_signature = self.decoder.finish(|chunk| counter.feed_str(chunk))?;
        Ok(self.counter.finish(self.edition, consumed_signature))
    }

    /// Finish a stream fed exclusively via [`Self::feed_str`].
    pub fn finish_str(self) -> MeasureCounts {
        self.counter.finish(self.edition, None)
    }
}
