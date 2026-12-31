//! Diagnostics: where a finding is, as `PATH:LINE:COL` with one-based lines and columns counted
//! in Unicode scalars, a bounded excerpt around it, and the line a reader or a CI system reads:
//! `PATH:LINE:COL: warning[ID]: MESSAGE`, or a GitHub workflow command.
//!
//! LF ends a line, so CRLF is one line boundary and a lone CR is not; TAB counts as one column.

use std::collections::VecDeque;
use std::fmt::{self, Write};
use std::io::Read;
use std::ops::Range;

use super::InputEncoding;
use super::shown::{self, Shown};

/// A one-based line and a one-based column in scalars from the start of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) line: u64,
    pub(super) column: u64,
}

/// One scalar of the input and its range there, or a malformed sequence, which counts as one.
#[derive(Clone)]
struct Item {
    range: Range<usize>,
    scalar: Option<char>,
}

/// The scalars of `input` in `encoding`, from byte `at`.
struct Scalars<'a> {
    encoding: InputEncoding,
    input: &'a [u8],
    at: usize,
}

impl Iterator for Scalars<'_> {
    type Item = Item;

    fn next(&mut self) -> Option<Item> {
        let rest = self.input.get(self.at..).filter(|rest| !rest.is_empty())?;
        let start = self.at;
        let (len, scalar) = match self.encoding {
            InputEncoding::Utf8 => {
                let width = match rest.first().copied().unwrap_or(0) {
                    0x00..=0x7F => 1,
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    0xF0..=0xF4 => 4,
                    _ => 0,
                };
                match rest.get(..width).map(std::str::from_utf8) {
                    Some(Ok(text)) if width > 0 => (width, text.chars().next()),
                    _ => (1, None),
                }
            }
            InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
                let unit = |i: usize| match (rest.get(i), rest.get(i + 1)) {
                    (Some(&a), Some(&b)) if self.encoding == InputEncoding::Utf16Le => {
                        Some(u16::from_le_bytes([a, b]))
                    }
                    (Some(&a), Some(&b)) => Some(u16::from_be_bytes([a, b])),
                    _ => None,
                };
                match (unit(0), unit(2)) {
                    (None, _) => (rest.len(), None),
                    (Some(high @ 0xD800..=0xDBFF), Some(low @ 0xDC00..=0xDFFF)) => {
                        let code = 0x10000
                            + ((u32::from(high) - 0xD800) << 10)
                            + (u32::from(low) - 0xDC00);
                        (4, char::from_u32(code))
                    }
                    (Some(unit), _) => (2, char::from_u32(u32::from(unit))),
                }
            }
        };
        self.at = start + len;
        Some(Item {
            range: start..self.at,
            scalar,
        })
    }
}

/// Finds the line and column of offsets of one input, walking forward from the last offset
/// asked for, so findings in order cost one pass.
pub(super) struct Locator<'a> {
    encoding: InputEncoding,
    input: &'a [u8],
    at: usize,
    line: u64,
    column: u64,
    line_start: usize,
    /// The ranges of every finding in the report, sorted: a character in one is escaped in any
    /// excerpt, so another finding's characters never read as ordinary text.
    marked: Vec<Range<usize>>,
}

/// The most bytes of escaped text an excerpt shows on each side of its finding.
const EXCERPT_SIDE: usize = 60;
/// The most bytes of escaped text an excerpt shows of the finding itself.
const EXCERPT_SPAN: usize = 120;

impl<'a> Locator<'a> {
    pub(super) const fn new(encoding: InputEncoding, input: &'a [u8]) -> Self {
        Self {
            encoding,
            input,
            at: 0,
            line: 1,
            column: 1,
            line_start: 0,
            marked: Vec::new(),
        }
    }

    /// Escape the characters of each of `ranges` in every excerpt: the ranges of every finding
    /// the report lists.
    pub(super) fn mark(&mut self, ranges: impl IntoIterator<Item = Range<usize>>) {
        let mut sorted: Vec<Range<usize>> = ranges
            .into_iter()
            .filter(|range| !range.is_empty())
            .collect();
        sorted.sort_by_key(|range| (range.start, range.end));
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(sorted.len());
        for range in sorted {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        self.marked = merged;
    }

    /// Whether byte `offset` is inside a finding's range.
    fn is_marked(&self, offset: usize) -> bool {
        let idx = self.marked.partition_point(|range| range.end <= offset);
        self.marked
            .get(idx)
            .is_some_and(|range| range.start <= offset)
    }

    const fn scalars(&self, at: usize) -> Scalars<'a> {
        Scalars {
            encoding: self.encoding,
            input: self.input,
            at,
        }
    }

    /// How many lines the input has: its line feeds, and one more for text after the last.
    #[cfg(test)]
    pub(super) fn lines(&self) -> usize {
        let (mut feeds, mut open) = (0, false);
        for item in self.scalars(0) {
            open = item.scalar != Some('\n');
            feeds += usize::from(!open);
        }
        feeds + usize::from(open)
    }

    /// The position of byte `offset`.
    pub(super) fn at(&mut self, offset: usize) -> Position {
        if offset < self.at {
            let marked = std::mem::take(&mut self.marked);
            *self = Self::new(self.encoding, self.input);
            self.marked = marked;
        }
        let mut scalars = self.scalars(self.at);
        while self.at < offset {
            let Some(item) = scalars.next() else { break };
            if item.scalar == Some('\n') {
                self.line += 1;
                self.column = 1;
                self.line_start = item.range.end;
            } else {
                self.column += 1;
            }
            self.at = item.range.end;
        }
        Position {
            line: self.line,
            column: self.column,
        }
    }

    /// One line: the text of the line `span` starts on, at most [`EXCERPT_SIDE`] bytes of it on
    /// each side of the span and [`EXCERPT_SPAN`] of the span, after `indent`. The span is marked
    /// inline as `[[...]]` and escaped whole, so no display width can move the mark off the
    /// character; the text around it is shown as `shown` reads it. An excerpt cut short says so
    /// with `...`.
    pub(super) fn excerpt(
        &mut self,
        out: &mut impl Write,
        indent: &str,
        span: &Range<usize>,
        shown: Shown,
    ) -> fmt::Result {
        self.excerpt_within(out, indent, span, shown, EXCERPT_SIDE)?;
        out.write_char('\n')
    }

    /// The excerpt of [`Self::excerpt`] with at most `side` bytes on each side, without its line
    /// ending, to quote inside a line.
    pub(super) fn excerpt_within(
        &mut self,
        out: &mut impl Write,
        indent: &str,
        span: &Range<usize>,
        shown: Shown,
        side: usize,
    ) -> fmt::Result {
        self.at(span.start);
        let mut before: VecDeque<String> = VecDeque::new();
        let (mut before_len, mut before_cut) = (0, false);
        let (mut inside, mut inside_cut) = (String::new(), false);
        let (mut after, mut after_cut) = (String::new(), false);
        for item in self.scalars(self.line_start) {
            let finding = item.range.start >= span.start && item.range.start < span.end;
            // The line ends at its LF, which is shown only when it is the finding.
            if item.scalar == Some('\n') && item.range.start >= span.start {
                if finding && inside.is_empty() {
                    inside.push_str(&self.escaped(&item, None));
                }
                break;
            }
            let escape = finding || self.is_marked(item.range.start);
            let piece = self.escaped(&item, if escape { None } else { Some(shown) });
            if item.range.start < span.start {
                before_len += piece.len();
                before.push_back(piece);
                while before_len > side {
                    before_len -= before.pop_front().map_or(0, |dropped| dropped.len());
                    before_cut = true;
                }
            } else if finding {
                if inside_cut || inside.len() + piece.len() > EXCERPT_SPAN {
                    inside_cut = true;
                } else {
                    inside.push_str(&piece);
                }
            } else if after.len() + piece.len() <= side {
                after.push_str(&piece);
            } else {
                after_cut = true;
                break;
            }
        }
        let ellipsis = |cut: bool| if cut { "..." } else { "" };
        write!(
            out,
            "{indent}{}{}[[{inside}{}]]{after}{}",
            ellipsis(before_cut),
            before.iter().map(String::as_str).collect::<String>(),
            ellipsis(inside_cut),
            ellipsis(after_cut)
        )
    }

    /// `item` as `shown` reads it, or escaped whole for `None`.
    fn escaped(&self, item: &Item, shown: Option<Shown>) -> String {
        let mut text = String::new();
        match (item.scalar, shown) {
            (Some(scalar), Some(shown)) => {
                let _ = shown.char(&mut text, scalar);
            }
            (Some(scalar), None) => {
                let _ = shown::escaped(&mut text, scalar);
            }
            (None, _) => {
                for byte in self.input.get(item.range.clone()).unwrap_or_default() {
                    let _ = write!(text, "\\x{byte:02X}");
                }
            }
        }
        text
    }
}

/// Bounded window resolved from a regular file on disk without loading the whole file.
#[derive(Clone, Debug)]
pub(super) struct BoundedSnippet {
    pub(super) start_pos: Position,
    pub(super) end_line: u64,
    pub(super) span_bytes: Vec<u8>,
    pub(super) span_truncated: bool,
    pub(super) excerpt: Option<String>,
    pub(super) after_override: Option<String>,
}

/// Maximum raw span bytes captured per target in [`resolve_snippets`].
const MAX_SNIPPET_SPAN_BYTES: usize = 256;
/// Maximum scalars captured after a direction override for the `displays as` line.
const MAX_OVERRIDE_AFTER_SCALARS: usize = 256;

struct PreEntry {
    raw_len: usize,
    shown: String,
    is_marked: bool,
}

struct ActiveSnippet {
    start: u64,
    end: u64,
    want_excerpt: bool,
    want_after: bool,
    snippet: BoundedSnippet,
    before: String,
    before_cut: bool,
    inside: String,
    inside_cut: bool,
    after: String,
    after_cut: bool,
    after_done: bool,
    override_buf: String,
    override_done: bool,
    override_scalars: usize,
}

impl ActiveSnippet {
    fn is_done(&self) -> bool {
        (!self.want_excerpt || self.after_done) && (!self.want_after || self.override_done)
    }

    fn finish_span_if_started(&mut self, s_start: u64) -> bool {
        s_start >= self.end
    }

    fn finalize(mut self) -> BoundedSnippet {
        if self.want_excerpt {
            let ellipsis = |cut: bool| if cut { "..." } else { "" };
            self.snippet.excerpt = Some(format!(
                "{}{}[[{}{}]]{}{}",
                ellipsis(self.before_cut),
                self.before,
                self.inside,
                ellipsis(self.inside_cut),
                self.after,
                ellipsis(self.after_cut)
            ));
        }
        if self.want_after {
            self.snippet.after_override = Some(self.override_buf);
        }
        self.snippet
    }
}

/// Resolve positions, bounded span bytes, bounded `[[...]]` excerpts, and optional post-override
/// text for `targets` on a regular file by streaming forward once in `read_buf`, stopping as soon
/// as every target is finished.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_snippets(
    path: &std::ffi::OsStr,
    encoding: InputEncoding,
    targets: &[Range<u64>],
    marked_ranges: &[Range<u64>],
    want_excerpt: bool,
    after_override_starts: &[u64],
    shown: Shown,
    read_buf: &mut [u8],
) -> std::collections::BTreeMap<u64, BoundedSnippet> {
    let mut out = std::collections::BTreeMap::new();
    if targets.is_empty() {
        return out;
    }
    let path_os = if path == "-" {
        std::ffi::OsStr::new("./-")
    } else {
        path
    };
    let Ok(mut file) = std::fs::File::open(std::path::Path::new(path_os)) else {
        return out;
    };

    let mut sorted: Vec<Range<u64>> = targets.to_vec();
    sorted.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    sorted.dedup_by(|b, a| {
        if a.start == b.start {
            a.end = a.end.max(b.end);
            true
        } else {
            false
        }
    });
    let mut marked: Vec<Range<u64>> = marked_ranges
        .iter()
        .filter(|r| !r.is_empty())
        .cloned()
        .collect();
    marked.sort_by_key(|r| (r.start, r.end));
    let mut mark_idx = 0usize;
    let is_marked = |offset: u64, idx: &mut usize| -> bool {
        while let Some(r) = marked.get(*idx) {
            if r.end <= offset {
                *idx += 1;
            } else {
                break;
            }
        }
        marked
            .get(*idx)
            .is_some_and(|r| r.start <= offset && offset < r.end)
    };

    let mut next_target = 0usize;
    let mut active: Vec<ActiveSnippet> = Vec::new();
    let mut pre: VecDeque<PreEntry> = VecDeque::new();
    let mut pre_shown_bytes = 0usize;
    let mut pre_dropped = false;
    let mut line = 1u64;
    let mut column = 1u64;
    let mut at = 0u64;
    let mut carry = [0u8; 4];
    let mut carry_len = 0usize;
    let mut stage = Vec::<u8>::with_capacity(read_buf.len() + 4);

    let snapshot_pre = |pre: &VecDeque<PreEntry>, pre_dropped: bool| -> (String, bool) {
        let mut s = String::new();
        for entry in pre {
            s.push_str(&entry.shown);
        }
        (s, pre_dropped)
    };

    let format_shown = |raw: &[u8], scalar: Option<char>, item_marked: bool| -> String {
        let mut text = String::new();
        match scalar {
            Some(ch) if item_marked => {
                let _ = shown::escaped(&mut text, ch);
            }
            Some(ch) => {
                let _ = shown.char(&mut text, ch);
            }
            None => {
                for &b in raw {
                    let _ = write!(text, "\\x{b:02X}");
                }
            }
        }
        text
    };
    let format_escaped = |raw: &[u8], scalar: Option<char>| -> String {
        let mut text = String::new();
        match scalar {
            Some(ch) => {
                let _ = shown::escaped(&mut text, ch);
            }
            None => {
                for &b in raw {
                    let _ = write!(text, "\\x{b:02X}");
                }
            }
        }
        text
    };

    let mut process_item =
        |raw: &[u8], s_start: u64, s_end: u64, scalar: Option<char>, is_eof: bool| -> bool {
            let mut m = mark_idx;
            let item_marked = is_marked(s_start, &mut m);
            mark_idx = m;
            // Format escaped/shown pieces lazily: when `want_excerpt` is false (the common case
            // without `--detail`), zero per-scalar Strings are allocated.
            let mut piece_shown_cache: Option<String> = None;
            let mut piece_escaped_cache: Option<String> = None;

            // Start any targets whose start offset lies within this scalar (or at EOF).
            while let Some(t) = sorted.get(next_target) {
                let hits = if is_eof {
                    t.start >= s_start
                } else {
                    t.start < s_end
                };
                if !hits {
                    break;
                }
                let (before, before_cut) = if want_excerpt {
                    snapshot_pre(&pre, pre_dropped)
                } else {
                    (String::new(), false)
                };
                let want_after = after_override_starts.contains(&t.start);
                let a = ActiveSnippet {
                    start: t.start,
                    end: t.end,
                    want_excerpt,
                    want_after,
                    snippet: BoundedSnippet {
                        start_pos: Position { line, column },
                        end_line: line,
                        span_bytes: Vec::new(),
                        span_truncated: false,
                        excerpt: None,
                        after_override: None,
                    },
                    before,
                    before_cut,
                    inside: String::new(),
                    inside_cut: false,
                    after: String::new(),
                    after_cut: false,
                    after_done: !want_excerpt || is_eof,
                    override_buf: String::new(),
                    override_done: !want_after || is_eof,
                    override_scalars: 0,
                };
                active.push(a);
                next_target += 1;
            }

            // Update all active targets.
            let mut i = 0usize;
            while i < active.len() {
                let finished = if let Some(a) = active.get_mut(i) {
                    if is_eof {
                        true
                    } else {
                        let in_span = s_start >= a.start && s_start < a.end;
                        if in_span {
                            a.snippet.end_line = line;
                            let room =
                                MAX_SNIPPET_SPAN_BYTES.saturating_sub(a.snippet.span_bytes.len());
                            if raw.len() <= room {
                                a.snippet.span_bytes.extend_from_slice(raw);
                            } else {
                                if let Some(head) = raw.get(..room) {
                                    a.snippet.span_bytes.extend_from_slice(head);
                                }
                                a.snippet.span_truncated = true;
                            }
                            if a.want_excerpt {
                                if scalar == Some('\n') && a.inside.is_empty() {
                                    let esc = piece_escaped_cache
                                        .get_or_insert_with(|| format_escaped(raw, scalar));
                                    a.inside.push_str(esc);
                                    a.after_done = true;
                                } else if !a.inside_cut {
                                    let esc = piece_escaped_cache
                                        .get_or_insert_with(|| format_escaped(raw, scalar));
                                    if a.inside.len().saturating_add(esc.len()) > EXCERPT_SPAN {
                                        a.inside_cut = true;
                                    } else {
                                        a.inside.push_str(esc);
                                    }
                                }
                            }
                        } else if a.finish_span_if_started(s_start) {
                            if a.want_excerpt && !a.after_done {
                                if scalar == Some('\n') {
                                    a.after_done = true;
                                } else {
                                    let sh = piece_shown_cache.get_or_insert_with(|| {
                                        format_shown(raw, scalar, item_marked)
                                    });
                                    if a.after.len().saturating_add(sh.len()) <= EXCERPT_SIDE {
                                        a.after.push_str(sh);
                                    } else {
                                        a.after_cut = true;
                                        a.after_done = true;
                                    }
                                }
                            }
                            if a.want_after && !a.override_done {
                                match scalar {
                                    Some('\n' | '\r') | None => {
                                        a.override_done = true;
                                    }
                                    Some(ch) => {
                                        a.override_buf.push(ch);
                                        a.override_scalars += 1;
                                        if a.override_scalars >= MAX_OVERRIDE_AFTER_SCALARS {
                                            a.override_done = true;
                                        }
                                    }
                                }
                            }
                        }
                        a.is_done() && s_start >= a.end
                    }
                } else {
                    false
                };
                if finished {
                    let done = active.swap_remove(i);
                    out.insert(done.start, done.finalize());
                } else {
                    i += 1;
                }
            }

            if !is_eof {
                if scalar == Some('\n') {
                    line = line.saturating_add(1);
                    column = 1;
                    pre.clear();
                    pre_shown_bytes = 0;
                    pre_dropped = false;
                } else {
                    column = column.saturating_add(1);
                    if want_excerpt {
                        let sh = piece_shown_cache
                            .take()
                            .unwrap_or_else(|| format_shown(raw, scalar, item_marked));
                        let len = sh.len();
                        pre_shown_bytes = pre_shown_bytes.saturating_add(len);
                        pre.push_back(PreEntry {
                            raw_len: raw.len(),
                            shown: sh,
                            is_marked: item_marked,
                        });
                        while pre_shown_bytes > EXCERPT_SIDE {
                            if let Some(old) = pre.pop_front() {
                                let _ = (old.raw_len, old.is_marked);
                                pre_shown_bytes = pre_shown_bytes.saturating_sub(old.shown.len());
                                pre_dropped = true;
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
            next_target >= sorted.len() && active.is_empty()
        };

    loop {
        let n = match file.read(read_buf) {
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let eof = n == 0;
        stage.clear();
        if let Some(c) = carry.get(..carry_len) {
            stage.extend_from_slice(c);
        }
        if let Some(chunk) = read_buf.get(..n) {
            stage.extend_from_slice(chunk);
        }
        carry_len = 0;

        let mut pos = 0usize;
        match encoding {
            InputEncoding::Utf8 => {
                while pos < stage.len() {
                    let rest = stage.get(pos..).unwrap_or(&[]);
                    let first = rest.first().copied().unwrap_or(0);
                    let width = match first {
                        0x00..=0x7F => 1,
                        0xC2..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF4 => 4,
                        _ => 0,
                    };
                    if width > 0
                        && rest.len() < width
                        && !eof
                        && let Err(err) = std::str::from_utf8(rest)
                        && err.valid_up_to() == 0
                        && err.error_len().is_none()
                    {
                        let len = rest.len().min(carry.len());
                        if let (Some(dst), Some(src)) = (carry.get_mut(..len), rest.get(..len)) {
                            dst.copy_from_slice(src);
                        }
                        carry_len = len;
                        break;
                    }
                    let (len, scalar) = if width > 0
                        && let Some(Ok(text)) = rest.get(..width).map(std::str::from_utf8)
                    {
                        (width, text.chars().next())
                    } else {
                        (1, None)
                    };
                    let raw = rest.get(..len).unwrap_or(&[]);
                    let s_start = at;
                    let s_end = at.saturating_add(len as u64);
                    if process_item(raw, s_start, s_end, scalar, false) {
                        return out;
                    }
                    at = s_end;
                    pos += len;
                }
            }
            InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
                let le = encoding == InputEncoding::Utf16Le;
                let unit = |slice: &[u8], i: usize| match (slice.get(i), slice.get(i + 1)) {
                    (Some(&a), Some(&b)) if le => Some(u16::from_le_bytes([a, b])),
                    (Some(&a), Some(&b)) => Some(u16::from_be_bytes([a, b])),
                    _ => None,
                };
                while pos < stage.len() {
                    let rest = stage.get(pos..).unwrap_or(&[]);
                    if rest.len() < 2 {
                        if !eof {
                            let len = rest.len().min(carry.len());
                            if let (Some(dst), Some(src)) = (carry.get_mut(..len), rest.get(..len))
                            {
                                dst.copy_from_slice(src);
                            }
                            carry_len = len;
                            break;
                        }
                        let s_start = at;
                        let s_end = at.saturating_add(rest.len() as u64);
                        if process_item(rest, s_start, s_end, None, false) {
                            return out;
                        }
                        at = s_end;
                        break;
                    }
                    let u1 = unit(rest, 0).unwrap_or(0);
                    if (0xD800..=0xDBFF).contains(&u1) && rest.len() < 4 && !eof {
                        let len = rest.len().min(carry.len());
                        if let (Some(dst), Some(src)) = (carry.get_mut(..len), rest.get(..len)) {
                            dst.copy_from_slice(src);
                        }
                        carry_len = len;
                        break;
                    }
                    let (len, scalar) = match (Some(u1), unit(rest, 2)) {
                        (Some(high @ 0xD800..=0xDBFF), Some(low @ 0xDC00..=0xDFFF)) => {
                            let code = 0x10000
                                + ((u32::from(high) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            (4, char::from_u32(code))
                        }
                        _ => (2, char::from_u32(u32::from(u1))),
                    };
                    let raw = rest.get(..len).unwrap_or(&[]);
                    let s_start = at;
                    let s_end = at.saturating_add(len as u64);
                    if process_item(raw, s_start, s_end, scalar, false) {
                        return out;
                    }
                    at = s_end;
                    pos += len;
                }
            }
        }
        if eof {
            let _ = process_item(&[], at, at, None, true);
            break;
        }
    }
    out
}

/// Lightweight rolling position tracker for non-seekable stdin `measure` streams.
pub(super) struct StdinLineTracker {
    encoding: InputEncoding,
    line: u64,
    column: u64,
    carry: [u8; 4],
    carry_len: usize,
}

impl StdinLineTracker {
    pub(super) const fn new(encoding: InputEncoding) -> Self {
        Self {
            encoding,
            line: 1,
            column: 1,
            carry: [0; 4],
            carry_len: 0,
        }
    }

    pub(super) fn feed_up_to(&mut self, bytes: &[u8]) {
        if self.encoding == InputEncoding::Utf8
            && self.carry_len == 0
            && let Some(last_lf) = bytes.iter().rposition(|&b| b == b'\n')
        {
            let feeds = bytes
                .get(..=last_lf)
                .unwrap_or(&[])
                .iter()
                .filter(|&&b| b == b'\n')
                .count() as u64;
            self.line = self.line.saturating_add(feeds);
            self.column = 1;
            let tail = bytes.get(last_lf + 1..).unwrap_or(&[]);
            for chunk in tail.utf8_chunks() {
                self.column = self
                    .column
                    .saturating_add(chunk.valid().chars().count() as u64);
                self.column = self.column.saturating_add(chunk.invalid().len() as u64);
            }
            return;
        }
        let mut buf = Vec::with_capacity(self.carry_len + bytes.len());
        if let Some(c) = self.carry.get(..self.carry_len) {
            buf.extend_from_slice(c);
        }
        buf.extend_from_slice(bytes);
        self.carry_len = 0;
        let mut pos = 0usize;
        match self.encoding {
            InputEncoding::Utf8 => {
                while pos < buf.len() {
                    let rest = buf.get(pos..).unwrap_or(&[]);
                    let first = rest.first().copied().unwrap_or(0);
                    let width = match first {
                        0x00..=0x7F => 1,
                        0xC2..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF4 => 4,
                        _ => 0,
                    };
                    if width > 0 && rest.len() < width {
                        let len = rest.len().min(self.carry.len());
                        if let (Some(dst), Some(src)) = (self.carry.get_mut(..len), rest.get(..len))
                        {
                            dst.copy_from_slice(src);
                        }
                        self.carry_len = len;
                        break;
                    }
                    let (len, ch) = if width > 0
                        && let Some(Ok(s)) = rest.get(..width).map(std::str::from_utf8)
                    {
                        (width, s.chars().next())
                    } else {
                        (1, None)
                    };
                    if ch == Some('\n') {
                        self.line = self.line.saturating_add(1);
                        self.column = 1;
                    } else {
                        self.column = self.column.saturating_add(1);
                    }
                    pos += len;
                }
            }
            InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
                let le = self.encoding == InputEncoding::Utf16Le;
                let unit = |slice: &[u8], i: usize| match (slice.get(i), slice.get(i + 1)) {
                    (Some(&a), Some(&b)) if le => Some(u16::from_le_bytes([a, b])),
                    (Some(&a), Some(&b)) => Some(u16::from_be_bytes([a, b])),
                    _ => None,
                };
                while pos < buf.len() {
                    let rest = buf.get(pos..).unwrap_or(&[]);
                    if rest.len() < 2 {
                        let len = rest.len().min(self.carry.len());
                        if let (Some(dst), Some(src)) = (self.carry.get_mut(..len), rest.get(..len))
                        {
                            dst.copy_from_slice(src);
                        }
                        self.carry_len = len;
                        break;
                    }
                    let u1 = unit(rest, 0).unwrap_or(0);
                    if (0xD800..=0xDBFF).contains(&u1) && rest.len() < 4 {
                        let len = rest.len().min(self.carry.len());
                        if let (Some(dst), Some(src)) = (self.carry.get_mut(..len), rest.get(..len))
                        {
                            dst.copy_from_slice(src);
                        }
                        self.carry_len = len;
                        break;
                    }
                    let (len, ch) = match (Some(u1), unit(rest, 2)) {
                        (Some(high @ 0xD800..=0xDBFF), Some(low @ 0xDC00..=0xDFFF)) => {
                            let code = 0x10000
                                + ((u32::from(high) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            (4, char::from_u32(code))
                        }
                        _ => (2, char::from_u32(u32::from(u1))),
                    };
                    if ch == Some('\n') {
                        self.line = self.line.saturating_add(1);
                        self.column = 1;
                    } else {
                        self.column = self.column.saturating_add(1);
                    }
                    pos += len;
                }
            }
        }
    }

    pub(super) const fn position(&self) -> Position {
        Position {
            line: self.line,
            column: self.column,
        }
    }
}

/// A file name as a reader sees it: as it is when every character of it prints raw for that
/// reader, and in the escaped notation otherwise, so a name can never act on a terminal or hide
/// what it is. A space other than U+0020 in a name counts as hiding, but U+0020 is itself.
pub(super) fn display_name(name: &[u8], shown: Shown) -> String {
    if !name.is_empty()
        && name
            .iter()
            .all(|&b| (0x20..=0x7E).contains(&b) && b != b'\\')
        && let Ok(text) = std::str::from_utf8(name)
    {
        return text.to_owned();
    }
    match std::str::from_utf8(name) {
        Ok(text) if !text.is_empty() && text.chars().all(|c| c != '\\' && shown.shows(c)) => {
            text.to_owned()
        }
        _ => shown.bytes(name),
    }
}

/// A file name for the `file=` property of a GitHub annotation: as [`display_name`] shows it to
/// a browser, except that CR and LF stay, since the property's percent escapes carry them, so an
/// annotation names the real file.
pub(super) fn github_name(name: &[u8]) -> String {
    let mut out = String::new();
    for chunk in name.utf8_chunks() {
        for c in chunk.valid().chars() {
            let _ = match c {
                '\r' | '\n' => out.write_char(c),
                _ => Shown::BROWSER.char(&mut out, c),
            };
        }
        for byte in chunk.invalid() {
            let _ = write!(out, "\\x{byte:02X}");
        }
    }
    out
}

/// An ID as a person reads it: the family name, without the `review:` namespace or an `@N`
/// version. A report holds one version per family, so the bare name is unambiguous; machine
/// output (JSON, JSONL, a SARIF `ruleId`) keeps the exact ID.
pub(super) fn shown_id(id: &str) -> &str {
    let id = id.strip_prefix("review:").unwrap_or(id);
    match id.rsplit_once('@') {
        Some((family, version))
            if !family.is_empty()
                && !version.is_empty()
                && version.bytes().all(|b| b.is_ascii_digit()) =>
        {
            family
        }
        _ => id,
    }
}

/// [`shown_id`] for each ID of a list separated by `, ` or ` `.
pub(super) fn shown_ids(ids: &str) -> String {
    let mut out = String::with_capacity(ids.len());
    let mut word = String::new();
    for c in ids.chars() {
        if c == ' ' || c == ',' {
            out.push_str(shown_id(&word));
            word.clear();
            out.push(c);
        } else {
            word.push(c);
        }
    }
    out.push_str(shown_id(&word));
    out
}

/// How a diagnostic line is written.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Style {
    /// `PATH:LINE:COL: warning[ID]: MESSAGE`
    Text,
    /// The text style with the severity in colour, from [`SGR`].
    Colour,
    /// `::warning file=PATH,line=LINE,col=COL,title=ID::MESSAGE`
    Github,
    /// A SARIF 2.1.0 result object, after a comma, on a line of its own: `PATH` is the
    /// artifact's URI.
    Sarif,
}

/// One diagnostic line, with `severity` `warning` or `note`. `position` is absent for a finding about the whole text.
pub(super) fn line(
    out: &mut impl Write,
    style: Style,
    name: &str,
    severity: &str,
    position: Option<Position>,
    id: &str,
    message: &str,
) -> fmt::Result {
    match style {
        Style::Text | Style::Colour => {
            out.write_str(name)?;
            if let Some(Position { line, column }) = position {
                write!(out, ":{line}:{column}")?;
            }
            out.write_str(": ")?;
            paint(out, style == Style::Colour, colour(severity), severity)?;
            writeln!(out, "[{}]: {message}", shown_ids(id))
        }
        Style::Sarif => sarif_result(out, name, severity, position, id, message),
        Style::Github => {
            write!(out, "::{severity} file=")?;
            github_property(out, name)?;
            if let Some(Position { line, column }) = position {
                write!(out, ",line={line},col={column}")?;
            }
            out.write_str(",title=")?;
            github_property(out, &shown_ids(id))?;
            out.write_str("::")?;
            github_data(out, message)?;
            out.write_char('\n')
        }
    }
}

/// Every escape sequence a report writes: SGR colours, from this fixed table only, and only
/// around words the report itself chose, never around bytes of the input.
pub(super) const SGR: [&str; 5] = ["\x1b[1;31m", "\x1b[33m", "\x1b[36m", "\x1b[32m", "\x1b[0m"];

/// The colour of a severity or verdict: red for an error or a refusal, yellow for a warning,
/// cyan for a note, green for a change or a pass.
pub(super) fn colour(word: &str) -> &'static str {
    let [red, yellow, cyan, green, _] = SGR;
    match word {
        "error" | "refused" | "stopped" | "not evaluated" => red,
        "warning" | "review recommended" | "attention needed" => yellow,
        "note" => cyan,
        "change" | "no inspection warnings" | "nothing to flag" => green,
        _ if word.starts_with("refused") || word.starts_with("malformed") => red,
        _ if word.starts_with("stopped") || word.starts_with("not evaluated") => red,
        _ => "",
    }
}

/// `text`, wrapped in `code` and the reset when `on` and the code is not empty.
pub(super) fn paint(out: &mut impl Write, on: bool, code: &str, text: &str) -> fmt::Result {
    if on && !code.is_empty() {
        write!(out, "{code}{text}{}", SGR[4])
    } else {
        out.write_str(text)
    }
}

/// `,{"level":...,"locations":[...],"message":{"text":...},"ruleId":...}`: one SARIF result,
/// with `severity` `error`, `warning` or `note` as its level, and the place as a region whose
/// columns count Unicode scalars, as the run's `columnKind` says. An empty `uri` gives a result
/// about the whole run, with no location.
pub(super) fn sarif_result(
    out: &mut impl Write,
    uri: &str,
    severity: &str,
    position: Option<Position>,
    id: &str,
    message: &str,
) -> fmt::Result {
    sarif_result_with_properties(out, uri, severity, position, id, message, None)
}

/// One text diagnostic line for a 1-based line or inclusive line range without a column.
pub(super) fn text_line_range(
    out: &mut impl Write,
    style: Style,
    name: &str,
    severity: &str,
    start_line: u64,
    end_line: u64,
    id: &str,
    message: &str,
) -> fmt::Result {
    out.write_str(name)?;
    if start_line == end_line {
        write!(out, ":{start_line}: ")?;
    } else {
        write!(out, ":{start_line}-{end_line}: ")?;
    }
    paint(out, style == Style::Colour, colour(severity), severity)?;
    writeln!(out, "[{}]: {message}", shown_ids(id))
}

/// One GitHub workflow command line for a 1-based line or inclusive line range without a column.
pub(super) fn github_line_range(
    out: &mut impl Write,
    name: &str,
    severity: &str,
    start_line: u64,
    end_line: u64,
    id: &str,
    message: &str,
) -> fmt::Result {
    write!(out, "::{severity} file=")?;
    github_property(out, name)?;
    write!(out, ",line={start_line}")?;
    if start_line < end_line {
        write!(out, ",endLine={end_line}")?;
    }
    out.write_str(",title=")?;
    github_property(out, &shown_ids(id))?;
    out.write_str("::")?;
    github_data(out, message)?;
    out.write_char('\n')
}

/// One SARIF result for a 1-based line or inclusive line range without a column.
pub(super) fn sarif_result_lines(
    out: &mut impl Write,
    uri: &str,
    severity: &str,
    start_line: u64,
    end_line: u64,
    id: &str,
    message: &str,
) -> fmt::Result {
    write!(out, ",{{\"level\":\"{severity}\",")?;
    if !uri.is_empty() {
        out.write_str("\"locations\":[{\"physicalLocation\":{\"artifactLocation\":{\"uri\":")?;
        super::records::string(out, uri, true)?;
        if start_line == end_line {
            write!(out, "}},\"region\":{{\"startLine\":{start_line}}}}}}}],")?;
        } else {
            write!(
                out,
                "}},\"region\":{{\"endLine\":{end_line},\"startLine\":{start_line}}}}}}}],",
            )?;
        }
    }
    out.write_str("\"message\":{\"text\":")?;
    super::records::string(out, message, true)?;
    out.write_str("},\"ruleId\":")?;
    super::records::string(out, id, true)?;
    out.write_str("}\n")
}

/// Like [`sarif_result`], with an optional pre-serialized canonical JSON object for `properties`.
pub(super) fn sarif_result_with_properties(
    out: &mut impl Write,
    uri: &str,
    severity: &str,
    position: Option<Position>,
    id: &str,
    message: &str,
    properties_json: Option<&str>,
) -> fmt::Result {
    write!(out, ",{{\"level\":\"{severity}\",")?;
    if !uri.is_empty() {
        out.write_str("\"locations\":[{\"physicalLocation\":{\"artifactLocation\":{\"uri\":")?;
        super::records::string(out, uri, true)?;
        out.write_char('}')?;
        if let Some(Position { line, column }) = position {
            write!(
                out,
                ",\"region\":{{\"startColumn\":{column},\"startLine\":{line}}}"
            )?;
        }
        out.write_str("}}],")?;
    }
    out.write_str("\"message\":{\"text\":")?;
    super::records::string(out, message, true)?;
    out.write_char('}')?;
    if let Some(properties) = properties_json {
        out.write_str(",\"properties\":")?;
        out.write_str(properties)?;
    }
    out.write_str(",\"ruleId\":")?;
    super::records::string(out, id, true)?;
    out.write_str("}\n")
}

/// A file name as a SARIF artifact URI: a relative reference with every byte outside the
/// unreserved characters and `/` percent-encoded, so any name, even one that is not UTF-8, is a
/// valid URI that names it.
pub(super) fn sarif_uri(name: &[u8]) -> String {
    let mut out = String::new();
    for &byte in name {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A GitHub `::error` line for an input that has no result, such as one that cannot be read.
pub(super) fn github_error(out: &mut impl Write, name: Option<&str>, message: &str) -> fmt::Result {
    out.write_str("::error")?;
    if let Some(name) = name {
        out.write_str(" file=")?;
        github_property(out, name)?;
    }
    out.write_str("::")?;
    github_data(out, message)?;
    out.write_char('\n')
}

/// A GitHub `::notice` about the run, such as an annotation that may not attach to its file.
pub(super) fn github_notice(out: &mut impl Write, message: &str) -> fmt::Result {
    out.write_str("::notice title=text-inspect::")?;
    github_data(out, message)?;
    out.write_char('\n')
}

/// The message of a workflow command, with the characters GitHub decodes percent-encoded.
fn github_data(out: &mut impl Write, text: &str) -> fmt::Result {
    for c in text.chars() {
        match c {
            '%' => out.write_str("%25")?,
            '\r' => out.write_str("%0D")?,
            '\n' => out.write_str("%0A")?,
            _ => out.write_char(c)?,
        }
    }
    Ok(())
}

/// A property value of a workflow command, which also encodes its separators.
fn github_property(out: &mut impl Write, text: &str) -> fmt::Result {
    for c in text.chars() {
        match c {
            ':' => out.write_str("%3A")?,
            ',' => out.write_str("%2C")?,
            _ => github_data(out, c.encode_utf8(&mut [0; 4]))?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn lines_end_at_lf_and_columns_count_scalars() {
        let input = "a\tb\r\n\u{00E9}\u{202E}x\rz".as_bytes();
        let mut at = Locator::new(InputEncoding::Utf8, input);
        assert_eq!(at.at(2), Position { line: 1, column: 3 });
        assert_eq!(at.at(5), Position { line: 2, column: 1 });
        // After a two-byte scalar.
        assert_eq!(at.at(7), Position { line: 2, column: 2 });
        // A lone CR is not a line boundary.
        assert_eq!(at.at(12), Position { line: 2, column: 5 });
        // Backwards restarts.
        assert_eq!(at.at(1), Position { line: 1, column: 2 });
        assert_eq!(at.lines(), 2);
        assert_eq!(Locator::new(InputEncoding::Utf8, b"a\n").lines(), 1);
        assert_eq!(Locator::new(InputEncoding::Utf8, b"").lines(), 0);
    }

    #[test]
    fn malformed_bytes_count_one_column_each() {
        let mut at = Locator::new(InputEncoding::Utf8, b"\xFF\xFFa\xE2\x80");
        assert_eq!(at.at(2), Position { line: 1, column: 3 });
        let mut out = String::new();
        at.excerpt(&mut out, "", &(1..2), Shown::TERMINAL).unwrap();
        assert_eq!(out, "\\xFF[[\\xFF]]a\\xE2\\x80\n");
    }

    #[test]
    fn utf16_columns_count_a_surrogate_pair_once() {
        let text = "\u{1F600}x\ny";
        let input: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut at = Locator::new(InputEncoding::Utf16Le, &input);
        assert_eq!(at.lines(), 2);
        assert_eq!(at.at(4), Position { line: 1, column: 2 });
        assert_eq!(at.at(8), Position { line: 2, column: 1 });
    }

    #[test]
    fn excerpts_mark_the_span_and_stay_bounded() {
        let input = "let s = \"abc\u{202E}def\";\nnext".as_bytes();
        let mut out = String::new();
        Locator::new(InputEncoding::Utf8, input)
            .excerpt(&mut out, "  ", &(12..15), Shown::TERMINAL)
            .unwrap();
        assert_eq!(out, "  let s = \"abc[[\\u{202E}]]def\";\n");
        let long = format!("{}\u{200B}{}", "a".repeat(100), "b".repeat(100));
        let mut out = String::new();
        Locator::new(InputEncoding::Utf8, long.as_bytes())
            .excerpt(&mut out, "", &(100..103), Shown::TERMINAL)
            .unwrap();
        assert_eq!(
            out.trim_end(),
            format!("...{}[[\\u{{200B}}]]{}...", "a".repeat(60), "b".repeat(60))
        );
        // CJK before the finding prints raw, and a mixed-script word's odd letter is escaped.
        let mut out = String::new();
        Locator::new(
            InputEncoding::Utf8,
            "\u{4E2D}\u{6587} p\u{0430}ypal".as_bytes(),
        )
        .excerpt(&mut out, "", &(8..10), Shown::TERMINAL)
        .unwrap();
        assert_eq!(out, "\u{4E2D}\u{6587} p[[\\u{0430}]]ypal\n");
    }

    #[test]
    fn github_commands_encode_their_syntax() {
        let mut out = String::new();
        line(
            &mut out,
            Style::Github,
            "a,b:c%.txt",
            "warning",
            Some(Position { line: 2, column: 3 }),
            "direction-overrides",
            "50% done\nnext",
        )
        .unwrap();
        assert_eq!(
            out,
            "::warning file=a%2Cb%3Ac%25.txt,line=2,col=3,title=direction-overrides::50%25 done%0Anext\n"
        );
    }

    #[test]
    fn names_with_controls_or_bad_bytes_are_escaped() {
        assert_eq!(display_name(b"src/main.rs", Shown::TERMINAL), "src/main.rs");
        assert_eq!(
            display_name(b"a\x1b[31m", Shown::TERMINAL),
            "a\\u{001B}[31m"
        );
        assert_eq!(display_name(b"bad\xFF", Shown::TERMINAL), "bad\\xFF");
        let hebrew = "\u{05E9}\u{05DC}\u{05D5}\u{05DD}.txt";
        assert_eq!(display_name(hebrew.as_bytes(), Shown::BROWSER), hebrew);
        assert_eq!(
            display_name(hebrew.as_bytes(), Shown::TERMINAL),
            "\\u{05E9}\\u{05DC}\\u{05D5}\\u{05DD}.txt"
        );
        assert_eq!(github_name(b"new\nline,x.txt"), "new\nline,x.txt");
    }
}
