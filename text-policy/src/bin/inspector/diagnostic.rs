//! Diagnostics: where a finding is, as `PATH:LINE:COL` with one-based lines and columns counted
//! in Unicode scalars, a bounded excerpt around it, and the line a reader or a CI system reads:
//! `PATH:LINE:COL: warning[ID]: MESSAGE`, or a GitHub workflow command.
//!
//! LF ends a line, so CRLF is one line boundary and a lone CR is not; TAB counts as one column.

use std::collections::VecDeque;
use std::fmt::{self, Write};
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
        self.marked = ranges
            .into_iter()
            .filter(|range| !range.is_empty())
            .collect();
        self.marked.sort_by_key(|range| (range.start, range.end));
    }

    /// Whether byte `offset` is inside a finding's range.
    fn is_marked(&self, offset: usize) -> bool {
        self.marked
            .iter()
            .take_while(|range| range.start <= offset)
            .any(|range| offset < range.end)
    }

    const fn scalars(&self, at: usize) -> Scalars<'a> {
        Scalars {
            encoding: self.encoding,
            input: self.input,
            at,
        }
    }

    /// How many lines the input has: its line feeds, and one more for text after the last.
    pub(super) fn lines(&self) -> usize {
        let (mut feeds, mut open) = (0, false);
        for item in self.scalars(0) {
            open = item.scalar != Some('\n');
            feeds += usize::from(!open);
        }
        feeds + usize::from(open)
    }

    /// Whether the input holds a line break, LF or CR.
    pub(super) fn has_line_break(&self) -> bool {
        self.scalars(0)
            .any(|item| matches!(item.scalar, Some('\n' | '\r')))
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

/// A file name as a reader sees it: as it is when every character of it prints raw for that
/// reader, and in the escaped notation otherwise, so a name can never act on a terminal or hide
/// what it is. A space other than U+0020 in a name counts as hiding, but U+0020 is itself.
pub(super) fn display_name(name: &[u8], shown: Shown) -> String {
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
            writeln!(out, "[{id}]: {message}")
        }
        Style::Sarif => sarif_result(out, name, severity, position, id, message),
        Style::Github => {
            write!(out, "::{severity} file=")?;
            github_property(out, name)?;
            if let Some(Position { line, column }) = position {
                write!(out, ",line={line},col={column}")?;
            }
            out.write_str(",title=")?;
            github_property(out, id)?;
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
            "bidi-controls@1",
            "50% done\nnext",
        )
        .unwrap();
        assert_eq!(
            out,
            "::warning file=a%2Cb%3Ac%25.txt,line=2,col=3,title=bidi-controls@1::50%25 done%0Anext\n"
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
