//! `--final-newline`: how a file ends, a file convention rather than a property of text, so it
//! is checked beside a policy and never by one. LF and CRLF are conventional line endings; a
//! lone CR, VT, FF, NEL, U+2028 and U+2029 end a line unusually.

use std::ops::Range;

use text_policy::Edition;

use super::InputEncoding;

/// The convention `--final-newline=MODE` selects.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Exactly one conventional line ending.
    One,
    /// At most one, conventional when present.
    Optional,
    /// None at all.
    None,
}

impl Mode {
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "one" => Some(Self::One),
            "optional" => Some(Self::Optional),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::One => "one",
            Self::Optional => "optional",
            Self::None => "none",
        }
    }
}

/// What is wrong with the end of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// No line ending after the last line.
    Missing,
    /// Line endings beyond those the mode allows: blank lines at the end.
    Extra(u64),
    /// The last line ends with something other than LF or CRLF.
    Unusual(char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Finding {
    pub(super) kind: Kind,
    /// Where in the file, in its bytes: an empty range at its end for a missing ending.
    pub(super) span: Range<u64>,
}

impl Finding {
    pub(super) const fn id(&self) -> &'static str {
        match self.kind {
            Kind::Missing => "missing",
            Kind::Extra(_) => "extra",
            Kind::Unusual(_) => "unusual",
        }
    }

    /// What a reader is told, such as `missing final newline`.
    pub(super) fn message(&self, mode: Mode, edition: Edition) -> String {
        match self.kind {
            Kind::Missing => "missing final newline: the last line has no LF or CRLF".to_owned(),
            Kind::Extra(count) if mode == Mode::None => format!(
                "{count} line ending{} at the end of the file, which --final-newline=none forbids",
                super::render::s(count)
            ),
            Kind::Extra(count) => format!(
                "{count} extra line ending{} at the end of the file (blank lines)",
                super::render::s(count)
            ),
            Kind::Unusual(scalar) => format!(
                "the last line ends with {}, not LF or CRLF",
                text_policy::describe::scalar_label(edition, scalar)
            ),
        }
    }

    /// The byte span clamped to `usize` for whole-buffer helpers.
    pub(super) fn span_usize(&self) -> Range<usize> {
        let start = usize::try_from(self.span.start).unwrap_or(usize::MAX);
        let end = usize::try_from(self.span.end).unwrap_or(usize::MAX);
        start..end
    }
}

/// The line ending `scalar` is, and whether it is conventional.
const fn ending(scalar: char) -> Option<bool> {
    match scalar {
        '\n' => Some(true),
        '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some(false),
        _ => None,
    }
}

/// The finding for `input` under `mode`, if any. An empty file has none.
pub(super) fn check(mode: Mode, encoding: InputEncoding, input: &[u8]) -> Option<Finding> {
    let mut scanner = FinalNewlineScanner::new(encoding);
    scanner.feed(input);
    scanner.finish(mode)
}

/// Whether `b` is an ASCII byte that cannot start, continue, or end a line-ending sequence.
#[inline]
const fn is_non_ending_ascii(b: u8) -> bool {
    b < 0x80 && !matches!(b, b'\n' | b'\r' | 0x0B | 0x0C)
}

/// Constant-memory scanner for `--final-newline`.
pub(super) struct FinalNewlineScanner {
    encoding: InputEncoding,
    total_bytes: u64,
    decoded_at: u64,
    carry: [u8; 4],
    carry_len: usize,
    run_count: u64,
    first_start: Option<u64>,
    second_start: Option<u64>,
    last: Option<(Range<u64>, char)>,
}

impl FinalNewlineScanner {
    pub(super) const fn new(encoding: InputEncoding) -> Self {
        Self {
            encoding,
            total_bytes: 0,
            decoded_at: 0,
            carry: [0; 4],
            carry_len: 0,
            run_count: 0,
            first_start: None,
            second_start: None,
            last: None,
        }
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let chunk_start = self.total_bytes;
        self.total_bytes = self
            .total_bytes
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        match self.encoding {
            InputEncoding::Utf8 => self.feed_utf8(chunk_start, bytes, false),
            InputEncoding::Utf16Le | InputEncoding::Utf16Be => self.feed_utf16(bytes, false),
        }
    }

    pub(super) fn finish(mut self, mode: Mode) -> Option<Finding> {
        let total = self.total_bytes;
        match self.encoding {
            InputEncoding::Utf8 => self.feed_utf8(total, &[], true),
            InputEncoding::Utf16Le | InputEncoding::Utf16Be => self.feed_utf16(&[], true),
        }
        if total == 0 {
            return None;
        }
        let finding = |kind, span| Some(Finding { kind, span });
        match (self.last, self.first_start) {
            (Some((range, scalar)), _) if ending(scalar) == Some(false) => {
                finding(Kind::Unusual(scalar), range)
            }
            (Some(_), Some(start)) if mode == Mode::None => {
                finding(Kind::Extra(self.run_count), start..total)
            }
            (Some(_), _) if self.run_count > 1 => {
                let start = self.second_start.unwrap_or(total);
                finding(Kind::Extra(self.run_count - 1), start..total)
            }
            (None, _) if mode == Mode::One => finding(Kind::Missing, total..total),
            _ => None,
        }
    }

    #[inline]
    fn reset_run(&mut self) {
        self.run_count = 0;
        self.first_start = None;
        self.second_start = None;
        self.last = None;
    }

    fn push_scalar(&mut self, scalar: Option<char>, len: u64) {
        let start = self.decoded_at;
        let end = start.saturating_add(len);
        self.decoded_at = end;
        let merges = scalar == Some('\n')
            && self
                .last
                .as_ref()
                .is_some_and(|(last, c)| *c == '\r' && last.end == start);
        if merges {
            if let Some(last) = self.last.as_mut() {
                *last = (last.0.start..end, '\n');
            }
        } else if let Some(scalar) = scalar.filter(|&s| ending(s).is_some()) {
            if self.run_count == 0 {
                self.first_start = Some(start);
            } else if self.run_count == 1 {
                self.second_start = Some(start);
            }
            self.run_count = self.run_count.saturating_add(1);
            self.last = Some((start..end, scalar));
        } else {
            self.reset_run();
        }
    }

    fn feed_utf8(&mut self, chunk_start: u64, bytes: &[u8], eof: bool) {
        // Fast path: any ASCII byte outside LF/CR/VT/FF is self-synchronizing in UTF-8 and
        // resets the trailing line-ending run, so we only scan the tail after the last such byte.
        if !eof && let Some(idx) = bytes.iter().rposition(|&b| is_non_ending_ascii(b)) {
            self.carry_len = 0;
            self.reset_run();
            let tail_start = chunk_start
                .saturating_add(u64::try_from(idx).unwrap_or(u64::MAX))
                .saturating_add(1);
            self.decoded_at = tail_start;
            let tail = bytes.get(idx + 1..).unwrap_or(&[]);
            self.scan_utf8_slice(tail, false);
            return;
        }

        // Slow path: all bytes in this chunk are line endings or non-ASCII (or EOF flush).
        if self.carry_len == 0 {
            self.scan_utf8_slice(bytes, eof);
            return;
        }

        // Complete the carried sequence using at most the first 3 bytes of `bytes`.
        let mut head = [0u8; 7];
        let take = bytes.len().min(3);
        let c_len = self.carry_len;
        if let (Some(dst), Some(src)) = (head.get_mut(..c_len), self.carry.get(..c_len)) {
            dst.copy_from_slice(src);
        }
        if let (Some(dst), Some(src)) = (head.get_mut(c_len..c_len + take), bytes.get(..take)) {
            dst.copy_from_slice(src);
        }
        self.carry_len = 0;
        let combined_len = c_len + take;
        let rest = bytes.get(take..).unwrap_or(&[]);
        let rest_is_empty = rest.is_empty();
        let combined = head.get(..combined_len).unwrap_or(&[]);
        self.scan_utf8_slice(combined, eof && rest_is_empty);
        if !rest_is_empty {
            // If `scan_utf8_slice` carried bytes from the end of `combined`, `rest` continues them.
            if self.carry_len > 0 {
                let c2 = self.carry_len;
                let mut combined2 = [0u8; 7];
                let take2 = rest.len().min(3);
                if let (Some(dst), Some(src)) = (combined2.get_mut(..c2), self.carry.get(..c2)) {
                    dst.copy_from_slice(src);
                }
                if let (Some(dst), Some(src)) =
                    (combined2.get_mut(c2..c2 + take2), rest.get(..take2))
                {
                    dst.copy_from_slice(src);
                }
                self.carry_len = 0;
                let tail2 = rest.get(take2..).unwrap_or(&[]);
                let c2_slice = combined2.get(..c2 + take2).unwrap_or(&[]);
                self.scan_utf8_slice(c2_slice, eof && tail2.is_empty());
                if !tail2.is_empty() {
                    self.scan_utf8_slice(tail2, eof);
                }
            } else {
                self.scan_utf8_slice(rest, eof);
            }
        }
    }

    fn scan_utf8_slice(&mut self, mut slice: &[u8], eof: bool) {
        if !eof && !slice.is_empty() {
            // Hold back an incomplete UTF-8 sequence at the end of the chunk (up to 3 bytes).
            let max_tail = slice.len().min(3);
            let mut hold = 0usize;
            for back in 1..=max_tail {
                let start = slice.len() - back;
                let tail = slice.get(start..).unwrap_or(&[]);
                if let Err(err) = std::str::from_utf8(tail)
                    && err.valid_up_to() == 0
                    && err.error_len().is_none()
                {
                    hold = back;
                    break;
                }
            }
            if hold > 0 {
                let split = slice.len() - hold;
                let tail = slice.get(split..).unwrap_or(&[]);
                if let Some(dst) = self.carry.get_mut(..hold) {
                    dst.copy_from_slice(tail);
                }
                self.carry_len = hold;
                slice = slice.get(..split).unwrap_or(&[]);
            }
        }
        for chunk in slice.utf8_chunks() {
            for c in chunk.valid().chars() {
                self.push_scalar(Some(c), c.len_utf8() as u64);
            }
            for _ in chunk.invalid() {
                self.push_scalar(None, 1);
            }
        }
    }

    fn feed_utf16(&mut self, bytes: &[u8], eof: bool) {
        let le = self.encoding == InputEncoding::Utf16Le;
        let read_unit = |a: u8, b: u8| {
            if le {
                u16::from_le_bytes([a, b])
            } else {
                u16::from_be_bytes([a, b])
            }
        };

        let mut local = [0u8; 7];
        let mut rest = bytes;
        // First drain any carried bytes (1..=3) into at most 4 bytes for one scalar.
        if self.carry_len > 0 {
            let need = 4 - self.carry_len;
            let take = rest.len().min(need);
            let c_len = self.carry_len;
            if let (Some(dst), Some(src)) = (local.get_mut(..c_len), self.carry.get(..c_len)) {
                dst.copy_from_slice(src);
            }
            if let (Some(dst), Some(src)) = (local.get_mut(c_len..c_len + take), rest.get(..take)) {
                dst.copy_from_slice(src);
            }
            let total = c_len + take;
            rest = rest.get(take..).unwrap_or(&[]);
            if total < 4 && !eof {
                self.carry = [0; 4];
                if let (Some(dst), Some(src)) = (self.carry.get_mut(..total), local.get(..total)) {
                    dst.copy_from_slice(src);
                }
                self.carry_len = total;
                return;
            }
            self.carry_len = 0;
            let buf = local.get(..total).unwrap_or(&[]);
            let consumed = self.consume_utf16(buf, read_unit, eof && rest.is_empty());
            let leftover = buf.get(consumed..).unwrap_or(&[]);
            if !leftover.is_empty() {
                if rest.is_empty() {
                    if let Some(dst) = self.carry.get_mut(..leftover.len()) {
                        dst.copy_from_slice(leftover);
                    }
                    self.carry_len = leftover.len();
                    return;
                }
                let mut bridge = [0u8; 7];
                let blen = leftover.len();
                let btake = rest.len().min(4 - blen);
                if let Some(dst) = bridge.get_mut(..blen) {
                    dst.copy_from_slice(leftover);
                }
                if let (Some(dst), Some(src)) =
                    (bridge.get_mut(blen..blen + btake), rest.get(..btake))
                {
                    dst.copy_from_slice(src);
                }
                rest = rest.get(btake..).unwrap_or(&[]);
                let bslice = bridge.get(..blen + btake).unwrap_or(&[]);
                if bslice.len() < 4 && !eof {
                    if let Some(dst) = self.carry.get_mut(..bslice.len()) {
                        dst.copy_from_slice(bslice);
                    }
                    self.carry_len = bslice.len();
                    return;
                }
                let bconsumed = self.consume_utf16(bslice, read_unit, eof && rest.is_empty());
                let bleft = bslice.get(bconsumed..).unwrap_or(&[]);
                if !bleft.is_empty() {
                    if let Some(dst) = self.carry.get_mut(..bleft.len()) {
                        dst.copy_from_slice(bleft);
                    }
                    self.carry_len = bleft.len();
                }
            }
        }

        if !rest.is_empty() {
            let consumed = self.consume_utf16(rest, read_unit, eof);
            let leftover = rest.get(consumed..).unwrap_or(&[]);
            if !leftover.is_empty() {
                let len = leftover.len().min(self.carry.len());
                if let (Some(dst), Some(src)) = (self.carry.get_mut(..len), leftover.get(..len)) {
                    dst.copy_from_slice(src);
                }
                self.carry_len = len;
            }
        }
    }

    fn consume_utf16(
        &mut self,
        slice: &[u8],
        read_unit: impl Fn(u8, u8) -> u16,
        eof: bool,
    ) -> usize {
        let mut i = 0usize;
        while i < slice.len() {
            let avail = slice.len() - i;
            if avail < 2 {
                if !eof {
                    return i;
                }
                // Trailing odd byte matches `chunks(2)` yielding `0xDC00` -> `Err` -> len 2.
                self.push_scalar(None, 2);
                return slice.len();
            }
            let (a, b) = (
                slice.get(i).copied().unwrap_or(0),
                slice.get(i + 1).copied().unwrap_or(0),
            );
            let unit = read_unit(a, b);
            if (0xD800..=0xDBFF).contains(&unit) {
                if avail < 4 {
                    if !eof {
                        return i;
                    }
                    self.push_scalar(None, 2);
                    i += 2;
                    continue;
                }
                let (c, d) = (
                    slice.get(i + 2).copied().unwrap_or(0),
                    slice.get(i + 3).copied().unwrap_or(0),
                );
                let low = read_unit(c, d);
                if (0xDC00..=0xDFFF).contains(&low) {
                    let code =
                        0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                    self.push_scalar(char::from_u32(code), 4);
                    i += 4;
                } else {
                    self.push_scalar(None, 2);
                    i += 2;
                }
            } else if (0xDC00..=0xDFFF).contains(&unit) {
                self.push_scalar(None, 2);
                i += 2;
            } else {
                self.push_scalar(char::from_u32(u32::from(unit)), 2);
                i += 2;
            }
        }
        slice.len()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn kind(mode: Mode, input: &str) -> Option<(Kind, Range<u64>)> {
        check(mode, InputEncoding::Utf8, input.as_bytes()).map(|f| (f.kind, f.span))
    }

    fn streamed(
        mode: Mode,
        encoding: InputEncoding,
        input: &[u8],
        chunk: usize,
    ) -> Option<Finding> {
        let mut scanner = FinalNewlineScanner::new(encoding);
        for part in input.chunks(chunk) {
            scanner.feed(part);
        }
        scanner.finish(mode)
    }

    #[test]
    fn each_mode_reports_missing_extra_and_unusual_endings_apart() {
        assert_eq!(kind(Mode::One, ""), None);
        assert_eq!(kind(Mode::One, "a\n"), None);
        assert_eq!(kind(Mode::One, "a\r\n"), None);
        assert_eq!(kind(Mode::One, "a"), Some((Kind::Missing, 1..1)));
        assert_eq!(kind(Mode::Optional, "a"), None);
        assert_eq!(kind(Mode::One, "a\n\n\n"), Some((Kind::Extra(2), 2..4)));
        assert_eq!(
            kind(Mode::Optional, "a\r\n\r\n"),
            Some((Kind::Extra(1), 3..5))
        );
        assert_eq!(kind(Mode::One, "a\r"), Some((Kind::Unusual('\r'), 1..2)));
        assert_eq!(kind(Mode::One, "a\n\r"), Some((Kind::Unusual('\r'), 2..3)));
        assert_eq!(
            kind(Mode::Optional, "a\u{2028}"),
            Some((Kind::Unusual('\u{2028}'), 1..4))
        );
        assert_eq!(kind(Mode::None, "a"), None);
        assert_eq!(kind(Mode::None, "a\n"), Some((Kind::Extra(1), 1..2)));
        assert_eq!(kind(Mode::None, "a\r\n\n"), Some((Kind::Extra(2), 1..4)));
        // Text after a CR keeps it from ending the file.
        assert_eq!(kind(Mode::One, "a\rb\n"), None);
    }

    #[test]
    fn utf16_input_counts_bytes() {
        let input: Vec<u8> = "a\n\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let found = check(Mode::One, InputEncoding::Utf16Le, &input).unwrap();
        assert_eq!((found.kind, found.span), (Kind::Extra(1), 4..6));
    }

    #[test]
    fn chunk_invariance_utf8_and_utf16() {
        let utf8_cases: &[&[u8]] = &[
            b"",
            b"a",
            b"a\n",
            b"a\r\n",
            b"a\r\n\r\n",
            b"a\n\r",
            "a\u{2028}".as_bytes(),
            "a\u{2029}\u{0085}".as_bytes(),
            "a\u{0085}\r\n".as_bytes(),
            "hello world\n\n".as_bytes(),
            "e\u{0301}\n".as_bytes(),
            b"a\xff\n",
            b"a\r\xff\n",
            b"a\n\xe2\x80",
            b"\xe2\x80\xa8\xe2\x80\xa9",
        ];
        for &bytes in utf8_cases {
            for mode in [Mode::One, Mode::Optional, Mode::None] {
                let expected = check(mode, InputEncoding::Utf8, bytes);
                for chunk in [1, 2, 3, 5, 7, 16] {
                    assert_eq!(
                        streamed(mode, InputEncoding::Utf8, bytes, chunk),
                        expected,
                        "utf8 chunk={chunk} bytes={bytes:?}"
                    );
                }
            }
        }

        let utf16_samples = [
            "",
            "a",
            "a\n",
            "a\r\n\r\n",
            "a\u{2028}",
            "\u{1F600}\n\n",
            "a\r",
        ];
        for sample in utf16_samples {
            for (enc, to_bytes) in [
                (
                    InputEncoding::Utf16Le,
                    u16::to_le_bytes as fn(u16) -> [u8; 2],
                ),
                (
                    InputEncoding::Utf16Be,
                    u16::to_be_bytes as fn(u16) -> [u8; 2],
                ),
            ] {
                let raw: Vec<u8> = sample.encode_utf16().flat_map(to_bytes).collect();
                for mode in [Mode::One, Mode::Optional, Mode::None] {
                    let expected = check(mode, enc, &raw);
                    for chunk in [1, 2, 3, 4, 7] {
                        assert_eq!(
                            streamed(mode, enc, &raw, chunk),
                            expected,
                            "utf16 chunk={chunk} sample={sample:?}"
                        );
                    }
                }
                // Trailing odd byte.
                let mut odd = raw;
                odd.push(0x00);
                for mode in [Mode::One, Mode::Optional, Mode::None] {
                    let expected = check(mode, enc, &odd);
                    for chunk in [1, 2, 3, 4, 7] {
                        assert_eq!(
                            streamed(mode, enc, &odd, chunk),
                            expected,
                            "utf16 odd chunk={chunk}"
                        );
                    }
                }
            }
        }

        // Unpaired high surrogate followed by non-low surrogate.
        let bad_surrogates: Vec<u8> = [0xD800u16, 0x000Au16, 0x000Au16]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        for mode in [Mode::One, Mode::Optional, Mode::None] {
            let expected = check(mode, InputEncoding::Utf16Le, &bad_surrogates);
            for chunk in [1, 2, 3, 5] {
                assert_eq!(
                    streamed(mode, InputEncoding::Utf16Le, &bad_surrogates, chunk),
                    expected
                );
            }
        }
    }

    #[test]
    fn million_consecutive_lfs_constant_memory() {
        let mut scanner = FinalNewlineScanner::new(InputEncoding::Utf8);
        let block = vec![b'\n'; 64 * 1024];
        let mut total = 0u64;
        while total + block.len() as u64 <= 1_000_000 {
            scanner.feed(&block);
            total += block.len() as u64;
        }
        let rem = usize::try_from(1_000_000 - total).unwrap();
        scanner.feed(&block[..rem]);
        let found = scanner.finish(Mode::One).unwrap();
        assert_eq!(found.kind, Kind::Extra(999_999));
        assert_eq!(found.span, 1..1_000_000);
    }
}
