//! How a report shows the input's own characters: what must never reach a reader raw, what the
//! reader's display decides, and everything else, which prints as it is.
//!
//! - The safety set is always escaped, in every format: characters that act or hide, such as
//!   controls and ESC, direction controls, format and other invisible characters, tag
//!   characters, variation selectors, noncharacters, private-use and unassigned code points,
//!   spaces other than U+0020, and malformed bytes. A finding's own characters are escaped too.
//! - The readability set: combining marks, emoji and letters of right-to-left scripts. A
//!   terminal draws them with widths and an order that its width table, the program's and a
//!   multiplexer's own grid may each disagree on, and one disagreement corrupts the screen beyond
//!   the line. The text format escapes them unless `--raw-unicode` is given; GitHub annotations,
//!   read in a browser, show them raw. This default reverses when common terminals and
//!   multiplexers agree on grapheme widths.
//! - Every other letter, digit, punctuation mark and symbol prints raw, so Latin, Greek,
//!   Cyrillic and CJK text reads normally.
//!
//! The escaped notation is the library's: `\\` for a backslash, `\u{202E}` for a character and
//! `\xFF` for a malformed byte.

use std::borrow::Cow;
use std::fmt::{self, Write};

use bounded_unicode::ScalarClasses;
use text_policy::Edition;

use super::Format;

/// The ISO 15924 codes of the right-to-left scripts, from the script metadata of CLDR, whose
/// letters a terminal may reorder.
const RIGHT_TO_LEFT: &[&str] = &[
    "Adlm", "Arab", "Armi", "Avst", "Chrs", "Cprt", "Elym", "Gara", "Hatr", "Hebr", "Hung", "Khar",
    "Lydi", "Mand", "Mani", "Mend", "Merc", "Mero", "Narb", "Nbat", "Nkoo", "Orkh", "Ougr", "Palm",
    "Phli", "Phlp", "Phnx", "Prti", "Rohg", "Samr", "Sarb", "Sidt", "Sogd", "Sogo", "Syrc", "Thaa",
    "Yezi",
];

/// Whether `c` is in the safety set: it acts on a terminal or hides what it is.
fn unsafe_char(edition: Option<Edition>, c: char) -> bool {
    if (' '..='~').contains(&c) {
        return false;
    }
    let Some(edition) = edition else {
        return true;
    };
    let data = edition.unicode();
    let classes = data.scalar_classes(c);
    let hiding = [
        ScalarClasses::DEFAULT_IGNORABLE,
        ScalarClasses::VARIATION_SELECTOR,
        ScalarClasses::NONCHARACTER,
        ScalarClasses::TAG_PAYLOAD,
        ScalarClasses::LANGUAGE_TAG,
        ScalarClasses::CANCEL_TAG,
    ];
    hiding.into_iter().any(|class| classes.contains(class))
        || data
            .general_category(c)
            .is_none_or(|gc| gc.code().starts_with(['C', 'Z']))
}

/// Whether `c` is in the readability set: a combining mark, the start of an emoji or a letter of
/// a right-to-left script.
fn display_dependent(edition: Option<Edition>, c: char) -> bool {
    if c.is_ascii() {
        return false;
    }
    let Some(edition) = edition else {
        return true;
    };
    let data = edition.unicode();
    data.is_mark(c)
        || data
            .emoji_cursor()
            .step(c)
            .is_some_and(|next| !next.facts().is_empty() || !next.continuation_facts().is_empty())
        || data
            .raw_script(c)
            .is_some_and(|script| RIGHT_TO_LEFT.contains(&script.code()))
}

thread_local! {
    /// The edition of the report being written, whose data decides what a character is, so a
    /// report reads the same in every build that installs that edition.
    static EDITION: std::cell::Cell<Option<Edition>> = const { std::cell::Cell::new(None) };
}

/// Show characters by `edition`'s data in the reports that follow: the edition of the check.
pub(super) fn use_edition(edition: Edition) {
    EDITION.with(|cell| cell.set(Some(edition)));
}

/// The edition characters are shown by: the report's, or before any report, the newest.
fn edition() -> Option<Edition> {
    EDITION.with(std::cell::Cell::get).or_else(Edition::newest)
}

/// How a report shows input text: whether the readability set prints raw.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Shown {
    pub(super) raw: bool,
}

impl Shown {
    /// For a terminal: the readability set escaped unless `--raw-unicode`.
    pub(super) const TERMINAL: Self = Self { raw: false };
    /// For a browser: the readability set raw.
    pub(super) const BROWSER: Self = Self { raw: true };

    /// Whether `c` prints as it is.
    pub(super) fn shows(self, c: char) -> bool {
        let edition = edition();
        c != '\\' && !unsafe_char(edition, c) && (self.raw || !display_dependent(edition, c))
    }

    /// `bytes` in the escaped notation, keeping raw what this reader can read raw.
    pub(super) fn bytes(self, bytes: &[u8]) -> String {
        let mut out = String::new();
        let _ = self.write(&mut out, bytes);
        out
    }

    pub(super) fn write(self, out: &mut impl Write, bytes: &[u8]) -> fmt::Result {
        for chunk in bytes.utf8_chunks() {
            for c in chunk.valid().chars() {
                self.char(out, c)?;
            }
            for byte in chunk.invalid() {
                write!(out, "\\x{byte:02X}")?;
            }
        }
        Ok(())
    }

    pub(super) fn char(self, out: &mut impl Write, c: char) -> fmt::Result {
        match c {
            '\\' => out.write_str("\\\\"),
            _ if self.shows(c) => out.write_char(c),
            _ => escaped(out, c),
        }
    }
}

/// `c` escaped whatever it is, as a finding's own characters are.
pub(super) fn escaped(out: &mut impl Write, c: char) -> fmt::Result {
    match c {
        '\\' => out.write_str("\\\\"),
        ' '..='~' => out.write_char(c),
        _ => {
            // `\u{XXXX}`, at least four uppercase hex digits, written without the formatting
            // machinery, since text in a right-to-left script is all escapes.
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            let code = u32::from(c);
            let digits = (32 - code.leading_zeros()).div_ceil(4).max(4);
            let mut buf = *b"\\u{000000}";
            for i in 0..digits {
                let nibble = (code >> (4 * (digits - 1 - i))) & 0xF;
                if let (Some(slot), Some(&digit)) =
                    (buf.get_mut(3 + i as usize), HEX.get(nibble as usize))
                {
                    *slot = digit;
                }
            }
            if let Some(end) = buf.get_mut(3 + digits as usize) {
                *end = b'}';
            }
            out.write_str(
                std::str::from_utf8(buf.get(..4 + digits as usize).unwrap_or_default())
                    .unwrap_or_default(),
            )
        }
    }
}

/// Keeps every line of a report from reading as a workflow command in a GitHub Actions log,
/// which acts on any line of a job's output that starts with `::` after white space, and on a
/// legacy `##[` anywhere in a line (`ActionCommand.TryParseV2` and `ActionCommand.TryParse` in
/// actions/runner), so a file name or a line of a file could add annotations, mask the log or
/// stop command processing. The `[` of a `##[` is written escaped, and in the text format, whose
/// lines can start with a name or an excerpt, so is a `:` that starts a line, each in the
/// format's notation: `\u{005B}` where a report shows input escaped, `\u005b` in a JSON string,
/// the only place JSON can hold `##[`. JSON, JSON Lines and SARIF records always start with `{`
/// (or JSON structure), so a `::` line-start command is impossible there and only `##[` is
/// guarded. The annotations' own commands are the only lines that start with `::`, and the runner
/// reads them before it looks for `##[`, so they keep theirs and a `file=` name still names the
/// file.
#[derive(Clone, Copy)]
pub(super) struct CommandGuard {
    format: Format,
    /// The `#` characters that end what was written, up to two.
    hashes: u8,
    /// Whether the line written so far holds nothing but spaces and tabs.
    blank: bool,
    /// How the line starts: 0 and 1 count the `:` that start it, 2 is a workflow command, 3 is
    /// any other line.
    head: u8,
}

impl CommandGuard {
    pub(super) const fn new(format: Format) -> Self {
        Self {
            format,
            hashes: 0,
            blank: true,
            head: 0,
        }
    }

    /// `text` as it may follow what was written: unchanged unless it holds a `[` after `##` or,
    /// in the text format, a `:` that starts a line.
    #[inline]
    pub(super) fn guard<'t>(&mut self, text: &'t str) -> Cow<'t, str> {
        if matches!(self.format, Format::Json | Format::Jsonl | Format::Sarif) {
            return self.guard_json(text);
        }
        self.guard_non_json(text)
    }

    /// JSON, JSON Lines and SARIF cannot begin a line with `::` after whitespace (each record
    /// starts with JSON syntax such as `{`), so only legacy `##[` anywhere in a line needs
    /// escaping. Constant structural fragments without `#` skip all scanning.
    #[inline]
    fn guard_json<'t>(&mut self, text: &'t str) -> Cow<'t, str> {
        let bytes = text.as_bytes();
        if bytes.is_empty() {
            return Cow::Borrowed(text);
        }
        if (self.hashes < 2 || bytes.first() != Some(&b'[')) && !bytes.contains(&b'#') {
            self.hashes = 0;
            return Cow::Borrowed(text);
        }
        self.guard_json_slow(text)
    }

    #[cold]
    #[inline(never)]
    fn guard_json_slow<'t>(&mut self, text: &'t str) -> Cow<'t, str> {
        let bytes = text.as_bytes();
        let mut guarded: Option<String> = None;
        let mut copied = 0usize;
        // `#` (0x23) and `[` (0x5B) are ASCII and never occur inside multibyte UTF-8 sequences.
        for (at, &b) in bytes.iter().enumerate() {
            if b == b'[' && self.hashes >= 2 {
                let owned = guarded
                    .get_or_insert_with(|| String::with_capacity(text.len() + "\\u005b".len()));
                owned.push_str(text.get(copied..at).unwrap_or_default());
                owned.push_str("\\u005b");
                copied = at + 1;
                self.hashes = 0;
            } else if b == b'#' {
                self.hashes = (self.hashes + 1).min(2);
            } else {
                self.hashes = 0;
            }
        }
        if let Some(mut owned) = guarded {
            owned.push_str(text.get(copied..).unwrap_or_default());
            Cow::Owned(owned)
        } else {
            Cow::Borrowed(text)
        }
    }

    fn guard_non_json<'t>(&mut self, text: &'t str) -> Cow<'t, str> {
        let text_format = self.format == Format::Text;
        let bytes = text.as_bytes();
        let escapes = bytes.contains(&b'[') || (text_format && bytes.contains(&b':'));
        if !escapes {
            self.skip(bytes);
            return Cow::Borrowed(text);
        }
        let mut guarded: Option<String> = None;
        for (at, c) in text.char_indices() {
            let command = self.format == Format::Github && self.head == 2;
            let escape = match c {
                '[' if self.hashes >= 2 && !command => Some("\\u{005B}"),
                ':' if text_format && self.blank => Some("\\u{003A}"),
                _ => None,
            };
            self.step(c);
            match (escape, &mut guarded) {
                (Some(escape), None) => {
                    let mut owned = String::with_capacity(text.len() + escape.len());
                    owned.push_str(text.get(..at).unwrap_or_default());
                    owned.push_str(escape);
                    guarded = Some(owned);
                }
                (Some(escape), Some(owned)) => owned.push_str(escape),
                (None, Some(owned)) => owned.push(c),
                (None, None) => {}
            }
        }
        guarded.map_or(Cow::Borrowed(text), Cow::Owned)
    }

    fn step(&mut self, c: char) {
        self.hashes = if c == '#' {
            (self.hashes + 1).min(2)
        } else {
            0
        };
        self.blank = match c {
            '\n' => true,
            ' ' | '\t' => self.blank,
            _ => false,
        };
        self.head = match (self.head, c) {
            (_, '\n') => 0,
            (0, ':') => 1,
            (1, ':') => 2,
            (0 | 1, _) => 3,
            (head, _) => head,
        };
    }

    /// What `bytes`, which hold no character the guard escapes, leave behind: only the end of
    /// what was written and the start of its last line matter.
    fn skip(&mut self, bytes: &[u8]) {
        let line = match bytes.iter().rposition(|&b| b == b'\n') {
            Some(at) => {
                self.step('\n');
                bytes.get(at + 1..).unwrap_or_default()
            }
            None => bytes,
        };
        for &b in line.iter().take(2) {
            if self.head >= 2 {
                break;
            }
            self.head = match (self.head, b) {
                (0, b':') => 1,
                (1, b':') => 2,
                _ => 3,
            };
        }
        self.blank = self.blank && line.iter().all(|&b| b == b' ' || b == b'\t');
        let trailing = line.iter().rev().take_while(|&&b| b == b'#').count();
        let carried = if trailing == line.len() {
            usize::from(self.hashes)
        } else {
            0
        };
        self.hashes = u8::try_from((carried + trailing).min(2)).unwrap_or(2);
    }

    /// Start again at the start of a line, as a new report does.
    pub(super) const fn restart(&mut self) {
        self.hashes = 0;
        self.blank = true;
        self.head = 0;
    }
}

/// `text`, starting a line of output in `format`, as [`CommandGuard`] writes it.
pub(super) fn guarded(format: Format, text: &str) -> Cow<'_, str> {
    CommandGuard::new(format).guard(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_safety_set_is_always_escaped_and_the_readability_set_by_reader() {
        let text = "a\u{1B}[31m \u{202E}\u{200B}\u{00A0}\u{FE0F}\u{E0041}\u{E000}\u{FFFF}\\";
        assert_eq!(
            Shown::BROWSER.bytes(text.as_bytes()),
            "a\\u{001B}[31m \\u{202E}\\u{200B}\\u{00A0}\\u{FE0F}\\u{E0041}\\u{E000}\\u{FFFF}\\\\"
        );
        let readable =
            "e\u{0301} \u{1F600} \u{05D0}\u{0627} \u{201C}\u{03B1}\u{0436}\u{4E2D}\u{2014}";
        assert_eq!(
            Shown::TERMINAL.bytes(readable.as_bytes()),
            "e\\u{0301} \\u{1F600} \\u{05D0}\\u{0627} \u{201C}\u{03B1}\u{0436}\u{4E2D}\u{2014}"
        );
        assert_eq!(Shown::BROWSER.bytes(readable.as_bytes()), readable);
        assert_eq!(Shown::TERMINAL.bytes(b"ok\xFF"), "ok\\xFF");
    }

    /// Writes `pieces` one after another, as a report does, and gives what reached the output.
    fn guard_all(format: Format, pieces: &[&str]) -> String {
        let mut guard = CommandGuard::new(format);
        pieces.iter().map(|piece| guard.guard(piece)).collect()
    }

    #[test]
    fn no_line_reads_as_a_workflow_command_however_it_is_written() {
        let cases = [
            (
                Format::Text,
                &["::error::x: ok"][..],
                "\\u{003A}:error::x: ok",
            ),
            (Format::Text, &["a\n  ", ":", ":x"], "a\n  \\u{003A}:x"),
            (
                Format::Text,
                &["a #", "#", "[error]"],
                "a ##\\u{005B}error]",
            ),
            (Format::Text, &["a: b [c] #[d]"], "a: b [c] #[d]"),
            (
                Format::Json,
                &["{\"path\":\"##[x::\"}"],
                "{\"path\":\"##\\u005bx::\"}",
            ),
            (
                Format::Jsonl,
                &["{\"a\":\"##[x\",\"b\":[1,2],\"c\":\"#[y\"}\n"],
                "{\"a\":\"##\\u005bx\",\"b\":[1,2],\"c\":\"#[y\"}\n",
            ),
            (
                Format::Jsonl,
                &[
                    "{\"a\":\"##",
                    "[",
                    "\",\"b\":\"#",
                    "#[",
                    "\",\"c\":\"##x[y\"}\n",
                ],
                "{\"a\":\"##\\u005b\",\"b\":\"##\\u005b\",\"c\":\"##x[y\"}\n",
            ),
            (
                Format::Jsonl,
                &["{\"a\":\"#", "", "#[x\",\"b\":\"\u{00E4}##[z\"}\n"],
                "{\"a\":\"##\\u005bx\",\"b\":\"\u{00E4}##\\u005bz\"}\n",
            ),
            (Format::Sarif, &["##", "[", "##["], "##\\u005b##\\u005b"),
            // The annotations' commands keep their syntax and their names; the summary does not.
            (
                Format::Github,
                &["::warning file=##[x::m ##[y\n", "- refused: `##[x`\n"],
                "::warning file=##[x::m ##[y\n- refused: `##\\u{005B}x`\n",
            ),
            (Format::Github, &[":", ":error::##[x"], "::error::##[x"),
        ];
        for (format, pieces, expected) in cases {
            assert_eq!(guard_all(format, pieces), expected, "{pieces:?}");
        }
    }
}
